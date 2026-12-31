//! A queue row as the Queue page shows it: its state word, stuck reasons and table columns.

use super::*;

/// One queue item as the hubs read it: the item and its stage times at the `now` the view was read
/// at, its live session and PR. Its table row is `tasks::queue_row`'s, so every table filters,
/// sorts and draws one row type.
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
            Stuck::PrRed => "PR red",
            Stuck::PrGreen => "PR green",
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

    /// What the item waits on (`Item::waits_for`), its task row's `hold`.
    pub fn hold(&self) -> Option<String> {
        self.item.waits_for()
    }

    /// Its CI word: a review row's PR when it is merged, closed or a draft; else its own session's
    /// CI word, fresher than the store's (a 10-minute sync), which is the fallback.
    pub fn ci(&self) -> Option<String> {
        self.pr
            .and_then(pr_live::Live::settled)
            .or_else(|| {
                self.own()
                    .and_then(|h| h.ci.as_deref())
                    .map(str::to_lowercase)
            })
            .or_else(|| self.pr.and_then(pr_live::Live::ci_word))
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
