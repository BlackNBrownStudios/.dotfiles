//! A queue row as the Queue page shows it: its state word, stuck reasons and table columns.

use super::*;

/// One Queue table row: an item and its stage times at the `now` the view was read at, so the
/// table filters, sorts and draws one set of numbers (P1's `table::Row`; there is no
/// queue-only filter).
#[derive(Clone, Copy, Debug)]
pub struct QueueRow<'a> {
    pub item: &'a Item,
    pub timing: Timing,
    /// Its place among the queued items in agent-queue's start order (1 starts next); None for
    /// every other row.
    pub start: Option<usize>,
    /// Its own session in the fleet state: `Seen::NotRead` when that state was not read fresh.
    pub session: Seen<'a>,
    /// What its state cell says is stuck, if anything (`stuck_on`, set by `Queue::rows`).
    pub stuck: Option<Stuck>,
    /// It finished since local midnight: the `done` chip is done today, on every surface.
    pub today: bool,
    /// A review row's PR as the PR store has it now (`pr_live`); None for any other row, or when
    /// the store was not read or holds none of its refs.
    pub pr: Option<&'a pr_live::Live>,
    /// The `now` the view was read at (epoch seconds), what its `lands` cell is worded at.
    pub now: i64,
}

/// A running or review row that needs a look: the state cell's amber words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stuck {
    /// Its own session is STALLED.
    Stalled,
    /// No session of a fresh, full fleet pass works it, `NO_SESSION_GRACE_MIN` after it started.
    NoSession,
    /// fleet-dispatch spent its fix-ci tries on the PR and asked the human about it (ask_stuck, ar-9811)
    /// (`fix_human`, a name from when a row went to the human).
    PrRed,
    /// As `PrRed`, but the tries were a lander's (`pr_owner: land`): green, and not merging.
    PrGreen,
}

impl Stuck {
    pub fn word(self) -> &'static str {
        match self {
            Stuck::Stalled => "stalled",
            Stuck::NoSession => "no session",
            Stuck::PrRed => "PR red, escalated",
            Stuck::PrGreen => "PR green, escalated",
        }
    }
}

/// What is stuck about `item` with its fleet `session` and stage `timing`, if anything.
pub fn stuck_on(item: &Item, session: Seen<'_>, timing: &Timing) -> Option<Stuck> {
    match item.state {
        State::Running => match session {
            Seen::Own(h) if h.bucket == "STALLED" => Some(Stuck::Stalled),
            Seen::Missing if timing.run.unwrap_or(0) >= NO_SESSION_GRACE_MIN => {
                Some(Stuck::NoSession)
            }
            _ => None,
        },
        // The hub reads no PR head: the stamp's own stands for it, and dispatch clears a stamp
        // whose head a push moved.
        State::Review => {
            let owner = item.extra_str("pr_owner").unwrap_or("fix");
            if !fix_human_escalated(item.extra_str("fix_human").unwrap_or(""), owner, None) {
                return None;
            }
            match owner {
                "land" => Some(Stuck::PrGreen),
                _ => Some(Stuck::PrRed),
            }
        }
        _ => None,
    }
}

/// Whether the `fix_human: <head> <owner>...` stamp (fleet-dispatch writes it when an owner's tries
/// are spent) quiets `owner` (fix or land) at PR `head`, None meaning the stamp's own head. A stamp
/// naming others (fix-ci's row, then a green head's lander) is still dispatch's to work, and one
/// from before it named its owners (the head alone) was a fix-ci row. fleet-dispatch's
/// fix_human_escalated is the same rule; tests/fixtures/fix-human-stamp.tsv is the case table both
/// read.
pub fn fix_human_escalated(stamp: &str, owner: &str, head: Option<&str>) -> bool {
    let mut words = stamp.split_whitespace();
    let Some(at) = words.next() else {
        return false;
    };
    if head.is_some_and(|h| h != at) {
        return false;
    }
    let mut owners = words.peekable();
    if owners.peek().is_none() {
        return owner == "fix";
    }
    owners.any(|o| o == owner)
}

/// Whether a row's item has its own session in the fleet state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seen<'a> {
    NotRead,
    Missing,
    Own(&'a Health),
}

impl Queue {
    /// Every item as a table row, timed at `now`, in the table's own order: what needs the human,
    /// then running by the longest run, then the queued (agent-queue's order; the held ones last), then done, the
    /// newest finish first.
    pub fn rows(&self, now: chrono::DateTime<chrono::Utc>) -> Vec<QueueRow<'_>> {
        let midnight = crate::text::local_day_start(now.timestamp());
        let mut rows: Vec<QueueRow<'_>> = self
            .items
            .iter()
            .map(|item| {
                let timing = item.timing(now);
                let session = match &self.sessions {
                    None => Seen::NotRead,
                    Some(m) => m.get(&item.slug).map_or(Seen::Missing, Seen::Own),
                };
                QueueRow {
                    item,
                    timing,
                    start: None,
                    session,
                    stuck: stuck_on(item, session, &timing),
                    today: item
                        .finished_at()
                        .is_some_and(|f| f.timestamp() >= midnight),
                    pr: self.prs.as_ref().and_then(|p| p.of(item)),
                    now: now.timestamp(),
                }
            })
            .collect();
        rows.sort_by(|a, b| a.rank().cmp(&b.rank()).then_with(|| a.within(b)));
        // The sort keeps agent-queue's order among the ready (`within`), the order `next` starts from.
        for (n, r) in rows.iter_mut().filter(|r| r.rank() == 3).enumerate() {
            r.start = Some(n + 1);
        }
        rows
    }
}

impl QueueRow<'_> {
    /// Its own session in the fleet state, when one was read.
    fn own(&self) -> Option<&Health> {
        match self.session {
            Seen::Own(h) => Some(h),
            _ => None,
        }
    }

    /// The state cell: the item's state, or what is stuck about a running or review row
    /// (`Stuck`).
    pub fn state_word(&self) -> &'static str {
        if let Some(st) = self.stuck {
            return st.word();
        }
        if self.item.cancelled() {
            return "cancelled";
        }
        if self.needs() {
            return "needs";
        }
        match self.item.state {
            State::Running => "running",
            State::Review => "on a PR",
            State::Queued if self.item.held_by().is_some() => "held",
            State::Queued => "ready",
            State::Done => "done",
        }
    }

    /// A queued item held on an unanswered ask: the human's answer, not a slot, starts it.
    pub fn needs(&self) -> bool {
        self.item.waits_on() == Some(Wait::Ask)
    }

    /// True when the state cell names something stuck, which the table draws amber and sorts
    /// first within its state.
    pub fn stuck(&self) -> bool {
        self.stuck.is_some()
    }

    /// Why the state cell says what it does, its hover: a running row's session bucket, idle and
    /// reason; a sessionless run's recorded session; a handed-back PR's note.
    pub fn state_why(&self) -> Option<String> {
        match (self.stuck, self.session) {
            (_, Seen::Own(h)) if self.item.state == State::Running => Some(h.line()),
            (Some(Stuck::NoSession), _) => Some(format!(
                "no session of fleet-sessions' last pass works this item (session: {})",
                self.item.session.as_deref().unwrap_or("none recorded")
            )),
            (Some(Stuck::PrRed | Stuck::PrGreen), _) => {
                self.item.note.as_ref().map(|n| n.full().to_string())
            }
            _ if self.item.cancelled() => Some(self.item.cancel_words()),
            _ => None,
        }
    }

    /// Where the row sits in the table's own order.
    fn rank(&self) -> u8 {
        if self.needs() {
            return 0;
        }
        match self.item.state {
            State::Running => 1,
            State::Review => 2,
            State::Queued if self.item.held_by().is_none() => 3,
            State::Queued => 4,
            State::Done => 5,
        }
    }

    /// The order inside one rank; equal rows keep agent-queue's order (the sort is stable).
    fn within(&self, o: &QueueRow<'_>) -> std::cmp::Ordering {
        // Stuck first: a stalled or sessionless run, a PR handed back to the human.
        o.stuck()
            .cmp(&self.stuck())
            .then_with(|| self.within_state(o))
    }

    fn within_state(&self, o: &QueueRow<'_>) -> std::cmp::Ordering {
        use std::cmp::Ordering::Equal;
        match self.item.state {
            State::Review => o.timing.in_state.cmp(&self.timing.in_state),
            State::Running => o.timing.run.cmp(&self.timing.run),
            State::Done => {
                // Newest finish first; a stamp that does not parse sorts last.
                let at = |r: &QueueRow<'_>| r.item.finished.as_deref().and_then(stamp);
                match (at(o), at(self)) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => std::cmp::Ordering::Greater,
                    (None, Some(_)) => std::cmp::Ordering::Less,
                    (None, None) => Equal,
                }
            }
            State::Queued => Equal,
        }
    }
}

impl crate::table::Row for QueueRow<'_> {
    /// The title leads; `#` is the start order, so a sort on it reads what starts next.
    const COLUMNS: &'static [&'static str] = &[
        "#", "title", "project", "priority", "state", "hold", "from", "in", "wait", "run", "pr",
        "row", "kind", "size", "pts", "acct", "mode", "plan", "session", "ci", "lands",
    ];
    /// `active` first, the view the table opens on: every item not done. Then the states in the
    /// table's own order, `stuck` (the running and on a PR rows the state cell names stuck: a
    /// filter within those two, not a state), done, and `all`.
    const STATES: &'static [&'static str] = &[
        "active",
        "needs you",
        "running",
        "on a PR",
        "ready",
        "held",
        "stuck",
        "done",
        "cancelled",
        "all",
    ];
    /// The dropdowns: the rest (`kind:fix`, `hold:ask`, `-acct:k1`) are search keys over
    /// `COLUMNS`, and the state is the chip (the rail's pick on agent-web).
    const FACETS: &'static [&'static str] = &["project", "priority"];
    const LEAD: &'static str = "title";
    const GLANCE: &'static [&'static str] = &["project", "state", "hold"];
    const STATUS: &'static str = "state";
    const LEGEND: &'static [(&'static str, &'static str)] = crate::vocab::QUEUE;

    fn val(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        let text = |s: Option<&str>| s.map_or(Val::None, |s| Val::Text(s.to_string()));
        let num = |m: Option<i64>| m.map_or(Val::None, |m| Val::Num(m as f64));
        let i = self.item;
        match col {
            "#" => self.start.map_or(Val::None, |n| Val::Num(n as f64)),
            "state" => Val::Text(self.state_word().into()),
            "in" => num(self.timing.in_state),
            "wait" => num(self.timing.wait),
            "run" => num(self.timing.run),
            "project" => text(Some(i.project.trim()).filter(|p| !p.is_empty())),
            "priority" => text(Some(i.priority.trim()).filter(|p| !p.is_empty())),
            "hold" => text(i.waits_for().as_deref()),
            "from" => text(i.source()),
            "row" => text(i.board_row().map(|(_, id)| id)),
            "kind" => text(said(&i.kind)),
            "size" => text(said(&i.size)),
            "pts" => i.points.map_or(Val::None, |n| Val::Num(f64::from(n))),
            "acct" => text(said(&i.account)),
            "mode" => text(Some(i.mode.trim()).filter(|m| !m.is_empty())),
            "pr" => text(said(&i.pr)),
            "lands" => text(i.lands_word(self.now).as_deref()),
            // A review row's PR when it is merged, closed or a draft; else its own session's CI
            // word, fresher than the store's (a 10-minute sync), which is the fallback.
            "ci" => text(
                self.pr
                    .and_then(pr_live::Live::settled)
                    .or_else(|| {
                        self.own()
                            .and_then(|h| h.ci.as_deref())
                            .map(str::to_lowercase)
                    })
                    .or_else(|| self.pr.and_then(pr_live::Live::ci_word))
                    .as_deref(),
            ),
            "session" => text(
                self.own()
                    .map(|h| session_name(&h.target))
                    .filter(|t| !t.is_empty()),
            ),
            "plan" => text(i.plan_label.as_ref().map(Shown::full)),
            "title" => Val::Text(i.title()),
            _ => Val::None,
        }
    }

    /// A hold filters by its kind (`hold:ask`), so the dropdown lists the few kinds, not each
    /// blocking item; the cell still has the whole of it.
    fn vals(&self, col: &str) -> Vec<crate::table::Val> {
        match col {
            "hold" => vec![self
                .item
                .waits_for()
                .and_then(|h| h.split_whitespace().next().map(str::to_string))
                .map_or(crate::table::Val::None, crate::table::Val::Text)],
            _ => vec![self.val(col)],
        }
    }

    /// `#` sorts 1 first on the first click, and priority urgent first, not by spelling.
    fn rank(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        match col {
            "#" => self.start.map_or(Val::None, |n| Val::Num(-(n as f64))),
            "priority" => match self.item.priority.trim() {
                "" => Val::None,
                p => Val::Num(agent_core::priority::rank(p).map_or(0.5, |i| {
                    (agent_core::priority::words().len() - 1 - i) as f64
                })),
            },
            c => self.val(c),
        }
    }

    /// The project opens its page and the row its board row (queue.js draws the PR cell from
    /// the item's own link).
    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "project" => Some(self.item.project.trim())
                .filter(|p| !p.is_empty())
                .map(|p| Link::to(Kind::Project, p)),
            "row" => self.item.board_row().map(|(_, id)| Link::to(Kind::Row, id)),
            "session" => self
                .val("session")
                .shown()
                .map(|_| Link::to(Kind::Session, self.item.slug.clone())),
            _ => None,
        }
    }

    fn in_default(&self) -> bool {
        self.item.state != State::Done
    }

    fn in_state(&self, s: &str) -> bool {
        let i = self.item;
        match s {
            "needs you" => self.needs(),
            "running" => i.state == State::Running,
            "on a PR" => i.state == State::Review,
            "ready" => i.state == State::Queued && i.held_by().is_none(),
            "held" => i.held_by().is_some(),
            "stuck" => matches!(i.state, State::Running | State::Review) && self.stuck(),
            "done" => i.state == State::Done && self.today,
            "cancelled" => i.cancelled(),
            "all" => true,
            _ => false,
        }
    }

    /// A bare word also finds the slug, the tags and the task the title was cut from.
    fn text(&self) -> String {
        let i = self.item;
        [i.title.full(), &i.slug, &i.project, &i.tags, &i.item_text]
            .join("\n")
            .to_lowercase()
    }
}
