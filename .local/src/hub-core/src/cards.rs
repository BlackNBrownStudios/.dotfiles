//! The status grid: one card per tab, each the tab's own reader worded as a tile (docs/
//! dashboards.md, Tile pattern). A card counts nothing itself: each `fn` here maps what its tab's
//! reader already counted, so the card and the tab cannot disagree (rule 8), and every number
//! links to the tab that owns it (rule 2). The Overview draws it on both surfaces, each `Card` as
//! it is sent.

use std::collections::HashSet;

use serde::Serialize;

use crate::display::Shown;
use crate::home::Level;
use crate::links::Link;
use crate::reading::NO_DATA;

mod bar_card;
mod cap;
mod ci_unread;
mod flow_card;
mod health;
mod need_card;
mod provider_card;
mod trader_card;
pub use bar_card::{bar, strip, with_bar};
pub use flow_card::{flow, inbox};
pub use health::health;
use health::with_fleet;
pub use need_card::needs;
pub use provider_card::providers;
pub use trader_card::trader;

/// How many "where to look first" rows a card shows; the rest are on its tab.
pub const SHOWN_FIRST: usize = 3;

/// One run of the card's bar: how many of the counted things sit at `level`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Seg {
    #[serde(flatten, serialize_with = "crate::home::toned")]
    pub level: Level,
    pub n: usize,
}

/// A labelled count under the bar (`Offline 43`), coloured by its own level, and the rows it
/// counts when they have a view of their own (else a tap opens the card's tab).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Part {
    pub label: Shown,
    pub value: Shown,
    #[serde(flatten, serialize_with = "crate::home::toned")]
    pub level: Level,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub link: Option<Link>,
}

impl Part {
    /// A counted zero: a surface draws no chip for it (`Card::drawn`). A part whose source was
    /// not read says so in `reading` words at `Level::Nodata` and is never a zero (rule 6).
    pub fn is_zero(&self) -> bool {
        self.value == "0" && self.level != Level::Nodata
    }
}

/// A "where to look first" row: what it is, a line under it, and the record it opens.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct First {
    pub text: Shown,
    pub sub: Shown,
    #[serde(flatten, serialize_with = "crate::home::toned")]
    pub level: Level,
    pub link: Option<Link>,
}

/// One headed list of rows on a card.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Rows {
    pub head: Shown,
    pub rows: Vec<First>,
}

/// The heading over a card's one list when it has nothing more particular to say.
pub const FIRST_HEAD: &str = "Where to look first";

/// The rows a drawn card keeps across all its lists (`Card::drawn`), so every card in a grid is
/// about the same height and the rest are one click away on its tab.
pub const ROWS_SHOWN: usize = 3; // mechanism: the card's shape on every surface, not a per-host choice

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Card {
    /// The card's id: the `hub_core::layout` tab it opens, or for a card with no tab of its own
    /// what it counts (`opens` says where each leads). A widget's `?cards=` names cards by it.
    pub tab: &'static str,
    pub title: &'static str,
    /// The one big number or word, and what it counts: a fixed word of 16 characters or fewer,
    /// the widget's cap (`widget_doc` tests every card's), so a count beside it is a part.
    pub big: Shown,
    pub unit: String,
    /// The card's worst level: the big number wears it.
    #[serde(flatten, serialize_with = "crate::home::toned")]
    pub level: Level,
    pub bar: Vec<Seg>,
    pub parts: Vec<Part>,
    /// The row lists under the parts, each under its own heading, in order ("Where to look
    /// first", "Flow"). A list with no rows draws nothing.
    pub lists: Vec<Rows>,
    /// What was counted, the card's (i) (rule 6).
    pub counted: Shown,
    /// Why the reader could not answer; the card then says NO DATA, never green.
    pub error: Option<Shown>,
    pub link: Link,
    /// The rows `drawn` left off, which its tab lists; 0 on a card not drawn.
    pub more: usize,
}

impl Card {
    fn new(tab: &'static str, title: &'static str, counted: impl AsRef<str>) -> Card {
        Card {
            tab,
            title,
            big: Shown::default(),
            unit: String::new(),
            level: Level::Nodata,
            bar: vec![],
            parts: vec![],
            lists: vec![],
            counted: Shown::note(counted.as_ref()),
            error: None,
            link: Link::tab(opens(tab)),
            more: 0,
        }
    }

    /// The card as a grid draws it: a chip counting none is left out, since a count of zero
    /// says nothing is there, and only the headline (`big`) stays when it is zero; its lists keep
    /// `ROWS_SHOWN` rows (`cap::cap`) and `more` counts the rest. Every reader that looks a part
    /// up by its label or wants every row (the widget, the phone, the waybar chips) takes the
    /// whole card, so this is applied only where the grid is drawn, the Overview, each card's
    /// tab listing the rest.
    pub fn drawn(mut self) -> Card {
        self.parts.retain(|p| !p.is_zero());
        self.more = cap::cap(&mut self.lists, ROWS_SHOWN);
        self
    }

    /// The card of a reader that did not answer.
    pub fn failed(
        tab: &'static str,
        title: &'static str,
        counted: &str,
        why: impl AsRef<str>,
    ) -> Card {
        Card {
            big: Shown::note(&NO_DATA.to_uppercase()),
            error: Some(Shown::note(why.as_ref())),
            ..Card::new(tab, title, counted)
        }
    }

    /// The card of a reader that has not answered yet: a dash, never a number or a green bar.
    pub fn reading(tab: &'static str, title: &'static str) -> Card {
        Card {
            big: Shown::note("-"),
            unit: "reading".into(),
            ..Card::new(tab, title, "")
        }
    }

    fn bar(mut self, ok: usize, warn: usize, red: usize) -> Card {
        self.bar = [(Level::Ok, ok), (Level::Warn, warn), (Level::Red, red)]
            .into_iter()
            .filter(|(_, n)| *n > 0)
            .map(|(level, n)| Seg { level, n })
            .collect();
        self.level = worst(red, warn, ok + warn + red);
        self
    }

    fn part(self, label: &str, value: impl ToString, level: Level) -> Card {
        self.part_to(label, value, level, None)
    }

    /// A part that opens the rows it counts.
    fn part_to(
        mut self,
        label: &str,
        value: impl ToString,
        level: Level,
        link: Option<Link>,
    ) -> Card {
        self.parts.push(Part {
            label: Shown::name(label),
            value: Shown::note(&value.to_string()),
            level,
            link,
        });
        self
    }

    /// The card's list of the first `SHOWN_FIRST` of `rows` under `head`.
    fn list(self, head: impl AsRef<str>, rows: impl IntoIterator<Item = First>) -> Card {
        self.rows(head, rows.into_iter().take(SHOWN_FIRST).collect())
    }

    /// A list of exactly `rows`, for one that must not be cut.
    fn rows(mut self, head: impl AsRef<str>, rows: Vec<First>) -> Card {
        self.lists.push(Rows {
            head: Shown::name(head.as_ref()),
            rows,
        });
        self
    }

    fn first(self, rows: impl IntoIterator<Item = First>) -> Card {
        self.list(FIRST_HEAD, rows)
    }
}

/// The tab a card id opens, always on the card's own site (`an_overview_card_opens_a_tab_on_its_own_site`):
/// Needs you is Home's own list, Done today is the queue's done items (the Flow tab), Health the
/// Infra tab; CI and Main red are `ci`, the retired tab name that lands on Infra's CI runners tab
/// (`layout::RETIRED`, `layout::section`); every other card is its tab's.
fn opens(id: &str) -> &str {
    match id {
        "needs" => "home",
        // A red nightly is CI's, on the ops site, like the CI card.
        "red" => "ci",
        "done" | "queue" | "inbox" => "flow",
        "health" | "providers" => "infra",
        // The paper accounts have no tab of their own: the widget's tap opens the Overview's Agents
        // section (`agents` is a retired name that lands there, `layout::section`).
        "trader" | "bar" => "agents",
        tab => tab,
    }
}

/// Red if any is red, amber if any is amber, green when something was counted, else no data.
fn worst(red: usize, warn: usize, total: usize) -> Level {
    if red > 0 {
        Level::Red
    } else if warn > 0 {
        Level::Warn
    } else if total > 0 {
        Level::Ok
    } else {
        Level::Nodata
    }
}

/// A count's own level: `bad` when above zero, else ok.
fn lvl(n: usize, bad: Level) -> Level {
    if n > 0 {
        bad
    } else {
        Level::Ok
    }
}

fn row(text: impl AsRef<str>, sub: impl AsRef<str>, level: Level, link: Option<Link>) -> First {
    First {
        text: Shown::name(text.as_ref()),
        sub: Shown::sub(sub.as_ref()),
        level,
        link,
    }
}

/// The Sessions card with the state document's unread machines (`session_table::silent`) named
/// first: their sessions are in no row, so with no live row at all it has no count to show, never
/// a 0 (dashboards.md rule 6). A list and not `error`, which would drop the count of every machine
/// that did answer from the figures (`widget_doc::figures`) while one laptop sleeps.
fn with_unread(mut c: Card, silent: &[String]) -> Card {
    if silent.is_empty() {
        return c;
    }
    let rows = silent.iter().map(|s| row(s, "", Level::Warn, None));
    c = warn_first(c, "Missing machines", rows.collect());
    if c.big == "0" {
        c.big = Shown::note("-");
        c.parts.clear();
    }
    c
}

/// `c` with a warning list put first and its level raised to Warn, never lowered from Red: what a
/// card that could read only part of its inputs shows instead of `error`.
fn warn_first(mut c: Card, head: &str, rows: Vec<First>) -> Card {
    let head = Shown::name(head);
    c.lists.insert(0, Rows { head, rows });
    if c.level != Level::Red {
        c.level = Level::Warn;
    }
    c
}

/// A Sessions row to look at first: a session Home says needs you (Red, "need you") or a stalled
/// one (Warn, its bucket), linked to its session page.
fn session_first(r: &crate::session_table::SessionRow, waiting: bool) -> First {
    let level = if waiting { Level::Red } else { Level::Warn };
    let idle = r
        .idle_min
        .map(|m| format!(", idle {m}m"))
        .unwrap_or_default();
    let id = if r.target.is_empty() {
        &r.session_id
    } else {
        &r.target
    };
    row(
        if r.task.is_empty() {
            r.key.clone()
        } else {
            r.task.full().to_string()
        },
        format!(
            "{} - {}{idle}",
            r.project,
            if waiting {
                "need you".into()
            } else {
                r.bucket.to_lowercase()
            }
        ),
        level,
        Some(Link::to(crate::links::Kind::Session, id.clone())),
    )
}

/// Sessions: the live sessions by fleet-sessions bucket, need-you first. Need you is Home's: the
/// live rows whose target a Needs you row stands for (`Home::waiting_sessions`, `waits`), so it
/// reads what the Needs you card's Sessions part reads, never the raw NEEDS bucket, which keeps a
/// session Home has seen answered or parked (ar-8059). A Home that could not be read leaves Need
/// you unknown: its part reads NOT_READ and the card says why.
pub fn sessions(
    rows: &[crate::session_table::SessionRow],
    waits: Result<&HashSet<&str>, &str>,
) -> Card {
    use crate::session_table::{live_bucket, Source};
    // The fleet's own sessions (the shepherd) are no one's task: fleet-sessions' `.counts`, which
    // Home's "need you" header reads, leave them out, so this card does too (one number per fact).
    // A parked session (held by the budget, or a window fleet-sessions has no row for yet) is in
    // the table but not at work, so the headline leaves it out like every other `is_live` count.
    let live: Vec<_> = rows
        .iter()
        .filter(|r| r.source == Source::Live && !r.machine && live_bucket(&r.bucket))
        .collect();
    // The parts split the live rows with no overlap, so they always sum to the big number: a row
    // Home lists is Need you whatever its bucket, a finished row is Ready to close, every other
    // row is its bucket's part, and a bucket no part names is Other (a NEEDS row Home does not
    // list included), never left out of every part. The parts are disjoint, so Other is what the
    // rest leave of the ok segment. With Home unread a NEEDS row is unknown: in no part and no
    // segment, never green, so the parts are only what is known.
    let (wait, rest): (Vec<_>, Vec<_>) = (live.iter().copied()).partition(|r| match waits {
        Ok(w) => w.contains(r.target.as_str()),
        Err(_) => r.bucket == "NEEDS",
    });
    let n = |b: &str| rest.iter().filter(|r| !r.done && r.bucket == b).count();
    let needs = wait.len();
    let stalled = n("STALLED");
    let ready = rest.iter().filter(|r| r.done).count();
    // the ok segment: live rows neither finished nor waiting
    let ok = rest.len() - ready - stalled;
    let need_you = match waits {
        Ok(_) => (needs.to_string(), lvl(needs, Level::Red), needs),
        Err(_) => (crate::reading::NOT_READ.to_string(), Level::Nodata, 0),
    };
    // What got done today is the Done today card's, so this card counts no ended sessions.
    let mut c = Card::new(
        "sessions",
        "Sessions",
        "live tmux sessions by fleet-sessions bucket",
    )
    .bar(ok, stalled, need_you.2)
    .part("Working", n("WORKING"), Level::Ok)
    .part("Need you", need_you.0, need_you.1)
    .part("Stalled", stalled, lvl(stalled, Level::Warn))
    // Ready to close: live rows in a finished bucket (DONE, LANDED), the chip's check count. The
    // chip reads it as `sessions_ready_to_close`, so no surface counts the vocabulary itself.
    .part("Ready to close", ready, Level::Ok)
    // Chat: the human's own idle conversations (no task, clean tree); a window, not an agent at work.
    .part("Chat", n("CHAT"), Level::Ok)
    .part("Other", ok - n("WORKING") - n("CHAT"), Level::Ok);
    c.big = Shown::note(&live.len().to_string());
    c.unit = "live sessions".into();
    let look = (wait.iter().filter(|_| waits.is_ok()).map(|r| (r, true))).chain(
        (rest.iter())
            .filter(|r| !r.done && r.bucket == "STALLED")
            .map(|r| (r, false)),
    );
    let c = c.first(look.map(|(r, waiting)| session_first(r, waiting)));
    // Not `error`, which would drop every figure of the card (`widget_doc::figures`) while only
    // Need you is unknown; its NOT_READ part is no figure already.
    match waits {
        Ok(_) => c,
        Err(e) => {
            let why = format!("Need you {}: {e}", crate::reading::NOT_READ);
            warn_first(c, "Need you", vec![row(why, "", Level::Warn, None)])
        }
    }
}

/// Queue: the work, then whether it flows. The big number is what runs now; the lists name the
/// running items, the ones parked on a PR and the next to start (`bar::ready`, in start order), each
/// `SHOWN_FIRST` rows, then Flow (`queue_verdict`): the head verdict, then the item a hold keeps
/// waiting and each other exception, each with its Do, worst first, uncapped; the card wears the
/// worst. The hub and web Queue tabs draw these lines, so they agree.
pub fn queue(
    q: &crate::queue::Queue,
    pipeline: Option<&Result<Option<crate::pipeline::Pipeline>, String>>,
    now: i64,
) -> Card {
    use crate::queue::State;
    let (running, review) = (q.count(State::Running), q.count(State::Review));
    // On deck is the queued items nothing holds; the rest are held.
    let queued = q.queued_counts();
    let on_deck = queued.map_or(0, |c| c.ready);
    let mut c = Card::new(
        "queue",
        "Queue",
        "agent-queue items by state (agent-queue list)",
    )
    .bar(running + review + on_deck, 0, 0);
    // Running and On a PR are the Home head's (chain `running` and `review`): the card keeps the
    // rows behind them (the Running and On a PR lists), not the count a second time.
    // The On deck and Held parts are what waybar's Q: reads, so for a list that was not read they
    // are absent and Q: says -, never 0.
    if let Some(n) = queued {
        c = c
            .part("On deck", n.ready, Level::Ok)
            .part("Held", n.held, Level::Ok);
    }
    c.big = Shown::note(&running.to_string());
    c.unit = "running".into();
    // Items that only wait on someone are Needs you's to say: the card is read and fine, not empty.
    if c.level == Level::Nodata && !q.items.is_empty() {
        c.level = Level::Ok;
    }
    let at = chrono::DateTime::from_timestamp(now, 0).unwrap_or_default();
    let ready = crate::bar::ready(q, now);
    c = c
        .part("Urgent", ready.urgent, Level::Ok)
        .part("High", ready.high, Level::Ok);
    if let Some(r) = q.stats.as_ref().and_then(|s| s.recent.as_ref()) {
        let n = r.failed_24h as usize;
        c = c.part("Failed 24h", n, lvl(n, Level::Warn));
    }
    let item_link =
        |i: &crate::queue::Item| Some(Link::to(crate::links::Kind::Queue, i.slug.clone()));
    let said = |rows: Vec<First>, empty: &str| {
        if rows.is_empty() {
            vec![row(empty, String::new(), Level::Ok, None)]
        } else {
            rows
        }
    };
    let working = q.in_state(State::Running).map(|i| {
        let sub = format!(
            "{} - {}",
            i.project.trim(),
            agent_core::fmt::dur_min(i.timing(at).in_state)
        );
        row(i.title(), sub, Level::Ok, item_link(i))
    });
    let parked = q.in_state(State::Review).map(|i| {
        let pr = i.pr_refs().next().and_then(crate::queue::pr_link_of);
        let (sub, link) = match pr {
            Some((label, Some(url))) => (label, Some(Link::Url(url))),
            Some((label, None)) => (label, item_link(i)),
            None => (i.project.trim().to_string(), item_link(i)),
        };
        row(i.title(), sub, Level::Ok, link)
    });
    let next = ready.items.iter().map(|i| {
        let sub = format!(
            "{} - {} - {}",
            i.priority,
            i.project.trim(),
            agent_core::fmt::dur_min(i.ready_min)
        );
        let link = Link::to(crate::links::Kind::Queue, i.slug.clone());
        let what = match (i.kind.as_str(), i.area.as_str()) {
            ("", _) => i.title.full().to_string(),
            (k, "") => format!("{k}: {}", i.title.full()),
            (k, a) => format!("{k}({a}): {}", i.title.full()),
        };
        row(what, sub, Level::Ok, Some(link))
    });
    c = c
        .list(
            "Running",
            said(working.take(SHOWN_FIRST).collect(), "Nothing running"),
        )
        .list(
            "On a PR",
            said(parked.take(SHOWN_FIRST).collect(), "Nothing on a PR"),
        )
        .rows(
            format!(
                "Up next: {} ready, {} urgent, {} high",
                queued.map_or("?".into(), |c| c.ready.to_string()),
                ready.urgent,
                ready.high
            ),
            said(
                next.take(SHOWN_FIRST).collect(),
                queued.map_or("The queue list was not read", |_| "Nothing ready"),
            ),
        );
    if let Some(v) = &q.verdict {
        c = room(c, v);
        let verdict = v.level();
        let rank = crate::queue_verdict::rank;
        if c.level == Level::Nodata || rank(verdict) > rank(c.level) {
            c.level = verdict;
        }
    }
    let read = pipeline.map(Result::as_ref);
    let flow = flow_rows(q.verdict.as_ref(), &ready, read);
    c = c.rows("Flow", flow);
    // A pipeline that could not be read is said, so it never reads as no bottleneck.
    let pipe_err = match read {
        Some(Err(e)) => Some(Shown::note(&format!("pipeline: {e}"))),
        _ => None,
    };
    let errors: Vec<_> = q.errors.iter().cloned().chain(pipe_err).collect();
    if !errors.is_empty() {
        c.error = Some(Shown::note(&Shown::joined(&errors, "; ")));
    }
    c
}

/// The card's Flow rows: the snapshot's headline when it names one, and how many of the verdict's
/// lines are not fine. The lines themselves are drawn under the rail node each names
/// (`flow::Rail`), so a card says only that they exist and where; a verdict with none and no
/// headline reads Flowing, and one that could not be read says so.
fn flow_rows(
    verdict: Option<&crate::queue_verdict::Verdict>,
    ready: &crate::bar::Ready,
    read: Option<Result<&Option<crate::pipeline::Pipeline>, &String>>,
) -> Vec<First> {
    let mut flow = vec![];
    if let Some(Ok(Some(p))) = read {
        // The snapshot's headline, its step in the rail's words; its text carries the age and cause.
        if let Some(text) = p.headline_line(crate::flow::step_label) {
            let stopped = p.headline.as_ref().is_some_and(|h| h.verdict == "stopped");
            let level = if stopped { Level::Red } else { Level::Warn };
            flow.push(row(text, String::new(), level, None));
        }
    }
    let Some(v) = verdict else {
        return flow;
    };
    let rank = crate::queue_verdict::rank;
    let lines = v.lines(|| ready);
    let wrong: Vec<_> = lines.iter().filter(|l| l.level != Level::Ok).collect();
    let worst = wrong.iter().map(|l| l.level).max_by_key(|l| rank(*l));
    match (worst, &v.error) {
        (Some(level), None) => flow.push(row(
            format!("{} exception(s), drawn on the Flow tab", wrong.len()),
            String::new(),
            level,
            None,
        )),
        (Some(level), Some(e)) => flow.push(row(
            format!("No flow verdict: {e}"),
            String::new(),
            level,
            None,
        )),
        (None, _) if flow.is_empty() => flow.push(row("Flowing", String::new(), Level::Ok, None)),
        (None, _) => {}
    }
    flow
}

/// The room the last dispatch pass had, as parts: run units in use of the ones its memory holds
/// (amber once full) and load against its cap (amber from 80%, red past it; none when the pass sent no load; held on load, the load the gate
/// judged), and how many projects are on focus (each runs its release windows as sprints). None
/// without a pass.
fn room(mut c: Card, v: &crate::queue_verdict::Verdict) -> Card {
    let d = |k: &str| v.get(&format!("dispatch.{k}"));
    if let Some(cap) = d("room_units_max") {
        let units = d("room_live_runs").unwrap_or(0);
        let ul = if units >= cap { Level::Warn } else { Level::Ok };
        c = c.part("Run units", format!("{units} of {cap}"), ul);
        let f = |k: &str| v.fact(&format!("dispatch.{k}"));
        // Held on load, the load is the one the gate judged, as the pause line says it: the
        // feed carries room_load_at_hold only when the machine gate held on load.
        let load = f("room_load_at_hold").or_else(|| f("room_load"));
        if let (Some(load), Some(lcap)) = (load, f("room_load_cap")) {
            let ll = if load > lcap {
                Level::Red
            } else if load >= lcap * 0.8 {
                Level::Warn
            } else {
                Level::Ok
            };
            c = c.part("Load", format!("{} of {}", load.floor(), lcap.floor()), ll);
        }
    }
    match d("focus_projects") {
        Some(n) if n > 0 => c.part("On focus", n, Level::Warn),
        _ => c,
    }
}

/// Alerts: what fires now that needs the human (no owner, a fix that did not hold, a fix that
/// waits or is past its due), by the hue the Alerts tab gives each row; a red with its fix in
/// hand on time counts as being fixed, in the bar's green and as its own part, never as red.
/// A count, or `reading::NOT_READ` when the join's errors say its source (by the error's prefix)
/// was not read.
fn read_or(a: &crate::alerts::Alerts, source: &str, n: usize) -> String {
    if a.unread(source).is_some() {
        crate::reading::NOT_READ.to_string()
    } else {
        n.to_string()
    }
}

pub fn alerts(a: &crate::alerts::Alerts) -> Card {
    let by = |l: Level| {
        a.firing
            .iter()
            .filter(|x| x.unfixed() && x.hue() == l)
            .count()
    };
    let k = &a.counts;
    let (red, warn) = (by(Level::Red), by(Level::Warn));
    let need = if red > 0 {
        Level::Red
    } else {
        lvl(warn, Level::Warn)
    };
    let mut c = Card::new(
        "alerts",
        "Alerts",
        "tripped watches (urgent and high red, normal amber), cc:red_now, the machinery and Alertmanager; a red whose fix item is in hand and not past its due is being fixed",
    )
    .bar(k.being_fixed, warn, red)
    .part("Unfixed", k.unfixed, need)
    .part("Being fixed", k.being_fixed, Level::Ok)
    .part("No owner", k.no_owner, lvl(k.no_owner, Level::Warn))
    .part("Fixes open", k.fixes_open, Level::Ok)
    .part("Firing", k.firing, Level::Nodata)
    // Uncoloured like Firing: Unfixed and Being fixed say whether a red waits on the human. A
    // source that did not answer reads not read, never 0 (rule 6).
    .part("Red now", read_or(a, "prometheus:", k.red_now), Level::Nodata)
    .part(
        "Watches tripped",
        read_or(a, "watches:", k.watches_tripped),
        Level::Nodata,
    );
    // Nothing needing the human is green when every source answered; the tab's own level says
    // which, and a tab that is red only for rows being fixed is green here.
    c.level = if need == Level::Ok && a.level == Level::Nodata {
        Level::Nodata
    } else {
        need
    };
    c.big = Shown::note(&k.unfixed.to_string());
    c.unit = "unfixed".into();
    if a.firing.is_empty() && a.level == Level::Ok {
        c.bar = vec![Seg {
            level: Level::Ok,
            n: k.watches.max(1),
        }];
    }
    if !a.errors.is_empty() {
        c.error = Some(Shown::note(&Shown::joined(&a.errors, "; ")));
    }
    // The rows that need the human lead, in the tab's order; a row being fixed says by whom.
    let mut rows: Vec<_> = a.firing.iter().collect();
    rows.sort_by_key(|x| !x.fixer.is_empty());
    c.first(rows.into_iter().map(|x| {
        let (sub, hue) = match x.fixer.as_str() {
            // An unowned row's state already says so; "-" is the tab's blank owner, not a name.
            "" => match x.owner.as_str() {
                "" | "-" => (x.state.clone(), x.hue()),
                owner => (format!("{owner} - {}", x.state), x.hue()),
            },
            by => (format!("being fixed by {by}"), Level::Ok),
        };
        row(x.what.full(), sub, hue, None)
    }))
}

/// Done today: the queue items shipped since local midnight, the one done (`queue::done_today`),
/// with the PRs merged, the checks closed and the deploys made as its detail, by project, from the
/// one count the phone's Done section shows (`phone::Done`). `deploys` is each app's deploys today
/// (`Releases::deploys_today`), None while the releases are unread. A source that could not be read
/// is a dash and its reason, never a zero.
pub fn done(
    d: Option<&crate::phone::Done>,
    deploys: Option<Result<Vec<(String, usize)>, &str>>,
) -> Card {
    const COUNTED: &str = "agent-queue items shipped since local midnight (closed ok with a \
         merge, one per slug); the detail is the PRs merged (the day-log record), the checks \
         closed with no merge and the deploys made (release-state)";
    let Some(d) = d else {
        return Card::failed(
            "done",
            "Done today",
            COUNTED,
            "neither agent-queue list nor today's day-log record could be read",
        );
    };
    let mut c = Card::new("done", "Done today", COUNTED);
    c.unit = "shipped".into();
    let mut unread = vec![];
    let dash = || crate::reading::NOT_READ.to_string();
    let (big, checks, level) = match d.items {
        Some(t) => (t.shipped.to_string(), t.checks.to_string(), Level::Ok),
        None => {
            unread.push("agent-queue list could not be read");
            ("-".to_string(), dash(), Level::Nodata)
        }
    };
    let (prs, prs_level) = match d.prs {
        Some(n) => (n.to_string(), Level::Ok),
        None => {
            unread.push("no day-log record for today yet");
            (dash(), Level::Nodata)
        }
    };
    c.big = Shown::note(&big);
    c.level = match (level, prs_level) {
        (Level::Ok, Level::Nodata) => Level::Warn,
        (l, _) => l,
    };
    // PRs merged leads: a small widget has room for one part, and the headline is already shipped.
    c = c
        .part("PRs merged", prs, prs_level)
        .part("Checks", checks, level);
    let (mut c, deployed) = done_deploys(c, deploys);
    if !unread.is_empty() {
        c.error = Some(Shown::note(&unread.join("; ")));
    }
    let by = d.by.iter().map(|(name, t, prs)| {
        row(
            name.clone(),
            crate::phone::Done::said(t, *prs),
            Level::Ok,
            None,
        )
    });
    c.list("By project", by.collect::<Vec<_>>())
        .list("Deploys today", deployed)
}

/// The Deploys part and the "Deploys today" rows. A failed releases read is a dash on its own
/// part, never the card's `error`, which would blank the shipped and checks figures the queue
/// read fine; still reading (None) adds nothing.
fn done_deploys(
    c: Card,
    deploys: Option<Result<Vec<(String, usize)>, &str>>,
) -> (Card, Vec<First>) {
    match deploys {
        Some(Ok(by)) => {
            let total: usize = by.iter().map(|(_, n)| n).sum();
            let rows = by
                .iter()
                .map(|(app, n)| {
                    let noun = if *n == 1 { "deploy" } else { "deploys" };
                    row(app.clone(), format!("{n} {noun}"), Level::Ok, None)
                })
                .collect();
            (c.part("Deploys", total, Level::Ok), rows)
        }
        Some(Err(_)) => (
            c.part("Deploys", crate::reading::NOT_READ, Level::Nodata),
            vec![],
        ),
        None => (c, vec![]),
    }
}

/// CI: the jobs running now and the ones waiting, from the CI glance the bar's `CI run N wait N`
/// and the phone's CI row read, the runners up of the roster, the queued jobs no runner takes
/// and what is stuck. Red only on a runner down, a job no runner takes or a stuck run
/// (`Glance::alert`'s rule plus Alerts' stuck runs), never queue depth. It opens Infra's CI runners tab.
pub fn ci(i: &crate::infra::Infra) -> Card {
    const COUNTED: &str = "CI running is the jobs on a runner now, Queued the jobs waiting and \
         Runners up the runners up of the roster, all from the CI glance; No runner is the \
         queued jobs no online runner can take and Stuck the runs Alerts lists; only a runner \
         down, a job with no runner or a stuck run turns the card red, and a failed GitHub read shows \
         NOT READ in amber in place of the counts";
    if !i.ok {
        return Card::failed(
            "ci",
            "CI",
            COUNTED,
            i.error_text().unwrap_or("Prometheus did not answer"),
        );
    }
    let down = i.runners_down();
    // Alerts' stuck runs, the one list its rows read: one number for one fact.
    let runs = crate::alerts::stuck_runs(i);
    let g = &i.ci.glance;
    let mut c = Card::new("ci", "CI", COUNTED)
        .bar(g.up as usize, 0, down.len())
        .part("Queued", g.queued, Level::Ok)
        .part(
            "Runners up",
            g.up_line(),
            match g.expected {
                0 => Level::Nodata,
                _ => lvl(down.len(), Level::Red),
            },
        )
        .part("No runner", i.ci.red.len(), lvl(i.ci.red.len(), Level::Red))
        .part("Stuck", runs.len(), lvl(runs.len(), Level::Red));
    if down.len() + runs.len() + i.ci.red.len() > 0 {
        c.level = Level::Red;
    }
    c = ci_unread::headline(c, g);
    let red =
        i.ci.red
            .iter()
            .map(|r| row(r.full(), "no runner takes it", Level::Red, None));
    let runners = down.iter().map(|s| {
        row(
            format!("{} down", s.label("runner")),
            "CI runner",
            Level::Red,
            None,
        )
    });
    let stuck = runs.iter().map(|s| {
        row(
            s.name(),
            format!("stuck run, {}", s.age_text()),
            Level::Red,
            None,
        )
    });
    let oldest = g.next.first().filter(|_| g.unread.is_none()).map(|q| {
        row(
            format!("{} {}", q.repo, q.job).trim(),
            format!("oldest queued, {} x{}", agent_core::fmt::age(q.wait), q.n),
            Level::Ok,
            None,
        )
    });
    c.first(
        red.chain(runners)
            .chain(stuck)
            .chain(oldest)
            .collect::<Vec<_>>(),
    )
}

/// Costs: the fleet's 24h figure, this month's bill and the burn pace.
pub fn costs(k: &crate::costs::Costs) -> Card {
    let burn = match &*k.burn.level {
        "bad" => Level::Red,
        "warn" => Level::Warn,
        "ok" => Level::Ok,
        _ => Level::Nodata,
    };
    let fc = &k.fleet_cost;
    let mut c = Card::new(
        "costs",
        "Costs",
        "agent-usage fleet-cost (24h), this month's bills, claude-acct burn pace",
    );
    c.level = match burn {
        Level::Ok | Level::Nodata if !k.budget.needs.is_empty() => Level::Warn,
        l => l,
    };
    (c.big, c.unit) = if fc.why.is_some() {
        (Shown::note("-"), NO_DATA.into())
    } else {
        (Shown::note(fc.usd.full()), "estimated, 24h".into())
    };
    c = c
        .part("Month", &k.budget.spent, Level::Ok)
        .part(
            "Projected",
            &k.budget.projected,
            lvl(k.budget.needs.len(), Level::Warn),
        )
        .part("API cash", &fc.cash, Level::Ok)
        .part("Sub burn", &fc.burn, Level::Ok);
    let needs = k
        .budget
        .needs
        .iter()
        .map(|n| row(n.full(), "budget", Level::Warn, None));
    let head = (!k.burn.head.is_empty()).then(|| {
        row(
            k.burn.head.full(),
            k.burn.stale.as_ref().map_or("", Shown::full),
            burn,
            None,
        )
    });
    c.error = costs_error(k, fc).map(|e| Shown::note(&e));
    // A cost that could not be read is no data, and a partial read is never green.
    if fc.why.is_some() {
        c.level = Level::Nodata;
    } else if !k.card_errors.is_empty() && c.level == Level::Ok {
        c.level = Level::Warn;
    }
    c.list(
        "Burn",
        // The top session comes last, so it never pushes a budget need off the card.
        head.into_iter()
            .chain(needs)
            .chain(top_session(k))
            .collect::<Vec<_>>(),
    )
}

/// What the Costs card names as unread: its own sources' errors (`card_errors`) and a fleet cost
/// that could not be read. A `fleet-bench models` parse error belongs to the tab, not here.
fn costs_error(k: &crate::costs::Costs, fc: &crate::fleet_cost::FleetCost) -> Option<String> {
    let errors: Vec<_> = k
        .card_errors
        .iter()
        .map(Shown::full)
        .chain(fc.why.as_ref().map(Shown::full))
        .collect();
    (!errors.is_empty()).then(|| errors.join("; "))
}

/// The session that spent the most in the last 24h, from the live fleet-cost session rows: burn
/// per session, on a card with room for one line.
fn top_session(k: &crate::costs::Costs) -> Option<First> {
    let s = k
        .live
        .as_ref()?
        .sessions
        .iter()
        .filter(|s| s.usd > 0.0)
        .max_by(|a, b| a.usd.total_cmp(&b.usd))?;
    let title = s.title.as_ref().map(|t| t.full());
    let name = [title, s.queue_item.as_deref(), s.project.as_deref()]
        .into_iter()
        .flatten()
        .find(|t| !t.is_empty())
        .unwrap_or(s.sid.as_str());
    Some(row(
        format!("${:.2} {}", s.usd, crate::text::cap(name, 40)),
        "top session of the last 24h",
        Level::Ok,
        Some(Link::to(crate::links::Kind::Session, s.sid.clone())),
    ))
}

/// What an app's row says: its status word and, for a channel the collector could not read, which
/// one and why, so "ok" never sits under an amber hue unexplained.
fn app_says(a: &crate::releases::App) -> String {
    let unread: Vec<String> = a
        .channels
        .iter()
        .filter(|c| c.unread())
        .map(|c| format!("{} not read: {}", c.label.full(), c.why_unread()))
        .collect();
    if unread.is_empty() {
        a.status_text.full().to_string()
    } else {
        format!("{}; {}", a.status_text.full(), unread.join("; "))
    }
}

/// Releases: each app's worst channel, as release-state judged it.
pub fn releases(r: &crate::releases::Releases) -> Card {
    use crate::releases::Level as R;
    let n = |l: R| r.apps.iter().filter(|a| a.level == l).count();
    let unread: usize = r.apps.iter().map(|a| a.unread).sum();
    let mut c = Card::new(
        "releases",
        "Releases",
        "release-state show: each app's channels",
    )
    .bar(n(R::Ok), n(R::Warn), n(R::Bad))
    .part("Drift", n(R::Bad), lvl(n(R::Bad), Level::Red))
    .part("To check", n(R::Warn), lvl(n(R::Warn), Level::Warn))
    .part("Unread", unread, lvl(unread, Level::Warn));
    // A legacy app (no release through the flow yet) is a grey segment, never a look.
    let legacy = n(R::Neutral);
    if legacy > 0 {
        c.bar.push(Seg {
            level: Level::Nodata,
            n: legacy,
        });
        c = c.part("Legacy", legacy, Level::Nodata);
    }
    c.big = Shown::note(&r.apps.len().to_string());
    c.unit = "apps tracked".into();
    c.counted = Shown::note(&format!("release-state show: {}", r.says()));
    if !r.errors.is_empty() {
        c.error = Some(Shown::note(&crate::display::Shown::joined(&r.errors, "; ")));
    }
    let hue = |l: R| match l {
        R::Bad => Level::Red,
        R::Warn => Level::Warn,
        R::Ok => Level::Ok,
        R::Neutral => Level::Nodata,
    };
    c.first(r.apps.iter().filter(|a| !a.level.calm()).map(|a| {
        row(
            a.project.clone(),
            app_says(a),
            hue(a.level),
            Some(Link::to(crate::links::Kind::App, a.project.clone())),
        )
    }))
}

/// Schedules: everything that runs on its own, by its job state.
pub fn schedules(s: &crate::schedules::Schedules) -> Card {
    use crate::reading::JobState;
    let n = |st: JobState| s.rows.iter().filter(|r| r.state == st).count();
    let (failing, stale, never) = (n(JobState::Failing), n(JobState::Stale), n(JobState::Never));
    // A row with no purpose is the tab's lint, not a fault: it joins no level here (its count is in
    // the line `counted` says).
    let look = stale + never;
    let mut c = Card::new("schedules", "Schedules", "")
        .bar(s.rows.len() - failing - look, look, failing)
        .part("Failing", failing, lvl(failing, Level::Red))
        .part("Stale", stale, lvl(stale, Level::Warn))
        .part("Never ran", never, lvl(never, Level::Warn));
    c.big = Shown::note(&s.rows.len().to_string());
    c.unit = "scheduled things".into();
    c.counted = Shown::note(&s.says());
    // The fleet-bench red is Alerts' fact (dashboards rule 2): here it is a count that opens
    // Alerts, never the card's error line.
    let (reds, own): (Vec<&Shown>, Vec<&Shown>) = s
        .errors
        .iter()
        .partition(|e| e.full().starts_with(crate::reds::SOURCE));
    if !reds.is_empty() {
        c = c.part_to(
            "Reds not read",
            reds.len(),
            Level::Warn,
            Some(Link::tab("alerts")),
        );
    }
    if !own.is_empty() {
        c.error = Some(Shown::note(
            &own.iter().map(|e| e.full()).collect::<Vec<_>>().join("; "),
        ));
    }
    // The rows come ranked failing, stale, never, then no purpose (schedules::rank); the last are
    // not listed.
    c.first(s.rows.iter().filter_map(|r| {
        let (sub, level) = match r.state {
            JobState::Failing if r.streak < 0 => (
                format!("{} - failed {} in a row", r.kind, -r.streak),
                Level::Red,
            ),
            JobState::Failing => (format!("{} - {}", r.kind, r.status), Level::Red),
            JobState::Stale | JobState::Never => {
                (format!("{} - {}", r.kind, r.status), Level::Warn)
            }
            _ => return None,
        };
        Some(row(r.id.clone(), sub, level, None))
    }))
}

/// Projects: the agent rows not started and the groups they fall in, the bar's Projects chip
/// (`agent_core::board_count::BoardCount`, counted once by notes), then the lab projects and which
/// have work in flight. What the human must do is Needs you's fact; On you here is the rows held
/// up by it. The per-project hot count is the Projects tab's.
pub fn projects(p: &crate::projects::Projects) -> Card {
    let cards = &p.cards;
    let mut c = Card::new(
        "projects",
        "Projects",
        "agent rows not started, by why they wait (the board feed), and the lab projects (notes \
         projects --stats); growing is the projects whose board filed more points than it closed \
         in the last 7 days (day-log)",
    );
    if let Some(s) = p.board.as_ref().and_then(|b| b.sorted.as_ref()) {
        c = c
            .part("Next", s.next, Level::Ok)
            .part("Planned", s.planned, Level::Ok)
            .part("Scheduled", s.scheduled, Level::Ok)
            .part("On you", s.human, Level::Ok);
        if s.stuck > 0 {
            c = c.part("Stuck", s.stuck, Level::Warn);
        }
    }
    c = c
        .part("Lab projects", cards.len(), Level::Ok)
        .part(
            "In flight",
            cards.iter().filter(|c| c.in_flight()).count(),
            Level::Ok,
        )
        .part(
            "Sprints",
            cards
                .iter()
                .filter(|c| crate::projects::sprint_says(c).is_some())
                .count(),
            Level::Ok,
        );
    // The board's growth, per project (`board_flow`): left out when no day-log record carries
    // points, since a count of none read is not a count of zero.
    if cards.iter().any(|c| c.board_7d.is_some()) {
        let n = cards.iter().filter(|c| c.growing()).count();
        c = c.part("Growing", n, lvl(n, Level::Warn));
    }
    // Every project counted is one green: a bar of one segment would repeat the big number.
    c.level = worst(0, 0, cards.len());
    // A board not read, or its groups not sorted, is unknown at warn, never 0 (the chip's rule).
    c.big = Shown::note(&p.board.as_ref().map_or("?".into(), |b| b.open.to_string()));
    c.unit = "not started".into();
    let sorted = p.board.as_ref().is_some_and(|b| b.sorted.is_some());
    if !sorted && c.level == Level::Ok {
        c.level = Level::Warn;
    }
    if !p.errors.is_empty() {
        c.error = Some(Shown::note(&crate::display::Shown::joined(&p.errors, "; ")));
        if c.level == Level::Ok {
            c.level = Level::Warn;
        }
    }
    let mut look: Vec<_> = cards.iter().filter(|c| c.in_flight()).collect();
    look.sort_by_key(|a| std::cmp::Reverse(a.running.len()));
    c.list(
        "In flight",
        look.into_iter().map(|p| {
            let sub = match p.running.len() {
                0 => "none running".to_string(),
                n => format!("{n} running"),
            };
            row(
                p.project.clone(),
                sub,
                Level::Ok,
                Some(Link::to(crate::links::Kind::Project, p.project.clone())),
            )
        }),
    )
}

/// The `board` card's title: the tab it counts and opens.
const BOARD_TITLE: &str = "Tasks";

/// Where a row ranks among the places to look: late (started or not, it is still late), then asked
/// for and not started, then Now and Next not started; None is not a place to look, which a row held
/// to a date or parked is not: it counts as open, and nobody can work on it yet.
fn look_at(r: &crate::tasks::Row, today: &str) -> Option<Level> {
    if r.held() || r.parked {
        None
    } else if r.due.as_deref().is_some_and(|d| d < today) {
        Some(Level::Red)
    } else if r.doing() {
        None
    } else if r.requested {
        Some(Level::Warn)
    } else if matches!(r.section_id.as_deref(), Some("now" | "next")) {
        Some(Level::Ok)
    } else {
        None
    }
}

/// Tasks: every open row on the boards, an agent row that cannot start yet included, the feed's `totals.open`
/// (`tasks::Totals`), the rows the Tasks table lists. Its id stays `board`, which saved `?cards=`
/// lists name; Board is the chain's word for the agent rows alone (`Totals::board`). Late rows (past
/// their `#due`) and rows the human asked for that nothing has started come first.
pub fn board(f: &crate::tasks::Feed) -> Card {
    let today = f.day.as_str();
    let open = f.counted_rows();
    let looked: Vec<_> = open.iter().map(|r| (*r, look_at(r, today))).collect();
    let at = |l: Level| looked.iter().filter(|(_, x)| *x == Some(l)).count();
    let Some(t) = &f.totals else {
        return Card::failed(
            "board",
            BOARD_TITLE,
            "",
            "notes board --json has no totals: rebuild notes",
        );
    };
    let (n_open, n_doing) = (t.open, t.doing);
    let (n_late, n_asked) = (at(Level::Red), at(Level::Warn));
    let mut c = Card::new(
        "board",
        BOARD_TITLE,
        "open tasks on every sheet, human and agent (notes board), never an epic; an agent row that waits for a date or is parked counts here, and is never called late or requested; the chain's Board is a smaller count, the agent rows alone; requested is asked \
         for and not started, late is past its due day; sprint is the \
         release windows' rows still open of the rows they hold, left out when none is recorded",
    )
    .bar(n_open.saturating_sub(n_late + n_asked), n_asked, n_late)
    .part("Doing", n_doing, Level::Ok)
    .part("Requested", n_asked, lvl(n_asked, Level::Warn))
    .part("Late", n_late, lvl(n_late, Level::Red));
    // The tiers line's Sprint (tasks::Tiers::words), on the same rule; last, so a narrow TUI
    // card clips it before the counts it always had.
    if t.sprint.committed > 0 {
        let s = format!("{}/{}", t.sprint.open, t.sprint.committed);
        c = c.part("Sprint", s, Level::Ok);
    }
    // The windows by project, one line each in the CLI's words, in the card's (i): the Sprint
    // part above is their sum.
    let windows = f.sprint_lines(None);
    if !windows.is_empty() {
        c.counted = c.counted.with_lines("Sprint by project:", &windows);
    }
    c.big = Shown::note(&n_open.to_string());
    c.unit = "open".into();
    // No `f.errors` here: they are the stats and queue joins `sheet_view` adds, which the hub's
    // feed carries and the web's does not, and no count on this card uses them.
    // Up next fills the list only when nothing is late or asked for, under its own head.
    let urgent = n_late + n_asked > 0;
    let head = if urgent { FIRST_HEAD } else { "Up next" };
    let mut look: Vec<_> = looked
        .into_iter()
        .filter_map(|(r, l)| l.map(|l| (r, l)))
        .filter(|(_, l)| !urgent || *l != Level::Ok)
        .collect();
    // Stable, so each level keeps the sheet's order.
    look.sort_by_key(|(_, l)| match l {
        Level::Red => 0,
        Level::Warn => 1,
        _ => 2,
    });
    c.list(
        head,
        look.into_iter().map(|(r, level)| {
            let place = r.project.as_deref().unwrap_or(&r.profile);
            let section = crate::tasks::section_title(r.section_id.as_deref()).to_lowercase();
            let due = r
                .due
                .as_deref()
                .map(|d| format!(", due {}", crate::text::short_day(d)))
                .unwrap_or_default();
            let link = match (&r.id, &r.project) {
                (Some(id), _) => Some(Link::to(crate::links::Kind::Row, id.clone())),
                (None, Some(p)) => Some(Link::to(crate::links::Kind::Project, p.clone())),
                _ => None,
            };
            row(
                r.title.full(),
                format!("{place} - {section}{due}"),
                level,
                link,
            )
        }),
    )
}

/// One tab's read as the grid gets it: None while it has not answered, else its answer.
pub type Got<'a, T> = Option<Result<&'a T, &'a str>>;

/// Every read the grid maps, as each surface holds it.
#[derive(Default)]
pub struct Reads<'a> {
    pub sessions: Got<'a, [crate::session_table::SessionRow]>,
    /// The sessions Home's Needs you stands for (`Home::waiting_sessions`), the Sessions card's
    /// Need you; None or an error leaves that part unknown.
    pub waits: Got<'a, HashSet<&'a str>>,
    /// The machines `sessions` has no rows of (`session_table::silent`).
    pub silent: &'a [String],
    pub board: Got<'a, crate::tasks::Feed>,
    pub queue: Got<'a, crate::queue::Queue>,
    /// The project of each PR merged today (`phone::merged_today`); None with no day-log record.
    pub merged: Option<&'a [String]>,
    /// When the grid is read, for the Done card's local midnight.
    pub now: i64,
    pub pipeline: Option<&'a Result<Option<crate::pipeline::Pipeline>, String>>,
    pub alerts: Got<'a, crate::alerts::Alerts>,
    pub infra: Got<'a, crate::infra::Infra>,
    pub providers: Got<'a, crate::providers::Providers>,
    /// Whether the fleet is on (`fleet_switch`), the Health card's Fleet part; None leaves it out.
    pub fleet: Option<&'a crate::fleet_switch::FleetSwitch>,
    pub costs: Got<'a, crate::costs::Costs>,
    pub releases: Got<'a, crate::releases::Releases>,
    pub schedules: Got<'a, crate::schedules::Schedules>,
    pub projects: Got<'a, crate::projects::Projects>,
    /// The Flow rail (`flow::Rail`), the Flow card's parts; None until it is built.
    pub rail: Option<&'a crate::flow::Rail>,
    /// Home's Needs you count (`Home::waiting`), the Flow card's big number; None when Home was not read.
    pub needs: Option<usize>,
    /// The trader's accounts since local midnight (`money::trader_today`).
    pub trader: Got<'a, Vec<crate::money::Source>>,
}

/// Main red: the repos whose nightly on main is red.
pub fn main_red(home: &crate::home::Home) -> Card {
    let red = crate::phone::red_repos(home);
    let mut c = Card::new(
        "red",
        "Main red",
        "Home's routed agent work: repos whose nightly on main is red",
    );
    c.big = Shown::note(&red.len().to_string());
    c.unit = "red on main".into();
    c.level = lvl(red.len(), Level::Red);
    // Home's nightly reds come from reads that can fail: a zero then is unknown, never green.
    if !home.errors.is_empty() {
        c.error = Some(Shown::note(&Shown::joined(&home.errors, "; ")));
        if c.level == Level::Ok {
            c.level = Level::Warn;
        }
    }
    c.list(
        "Red",
        red.iter().map(|r| row(*r, "nightly", Level::Red, None)),
    )
}

/// The card order on every surface: the widgets take it whole, the Overview by section. The desktop
/// bar's figures lead in the bar's order (`strip`, then Trader), each on its own card, Up next and
/// Running both on Queue; the cards the bar has no figure for follow (`tests/bar.rs` holds the two
/// together).
pub const ORDER: &[&str] = &[
    "health",
    "providers",
    "needs",
    "inbox",
    "projects",
    "queue",
    "ci",
    "done",
    "trader",
    "flow",
    "board",
    "sessions",
    "red",
    "alerts",
    "costs",
    "releases",
    "schedules",
    "bar",
];

/// `cards` in `ORDER`, whatever order their readers built them in; an id `ORDER` lacks goes last.
pub fn ordered(mut cards: Vec<Card>) -> Vec<Card> {
    cards.sort_by_key(|c| {
        ORDER
            .iter()
            .position(|o| *o == c.tab)
            .unwrap_or(ORDER.len())
    });
    cards
}

/// The Overview section each card sits in, a site id from `layout::SITES` (the Overview shows each
/// site's headline cards as that site's section, linking down to it). One row per `ORDER` card,
/// so a section is a filter of the one order and never a second list; the hostnames stay in
/// home-config `config/sites.yaml`. A `WIDGET_ONLY` card has no row.
pub const SECTION: &[(&str, &str)] = &[
    ("health", "ops"),
    ("providers", "ops"),
    ("needs", "work"),
    ("projects", "work"),
    ("queue", "agents"),
    ("ci", "ops"),
    ("done", "agents"),
    ("flow", "agents"),
    ("board", "work"),
    ("sessions", "agents"),
    ("red", "ops"),
    ("alerts", "ops"),
    ("costs", "agents"),
    ("releases", "ops"),
    ("schedules", "ops"),
];

/// Cards only the phone widget draws: Bar's status pills, Trader's paper P&L (ar-7320 P4) and
/// Inbox, the Chain view's card (the web and TUI show the inbox count on the Flow card).
pub const WIDGET_ONLY: &[&str] = &["inbox", "trader", "bar"];

/// The Overview section `card` sits in, or none for an id no card has.
pub fn section(card: &str) -> Option<&'static str> {
    SECTION
        .iter()
        .find(|(c, _)| *c == id(card))
        .map(|(_, s)| *s)
}

/// The cards in Overview section `site`, in `ORDER`.
pub fn in_section(site: &str) -> impl Iterator<Item = &'static str> + '_ {
    ORDER
        .iter()
        .copied()
        .filter(move |c| section(c) == Some(site))
}

/// The Overview's sections, in page order: Work, Agents, Ops, each its site's headline cards, every
/// card opening its tab on its own host.
pub const OVERVIEW: [&str; 3] = ["work", "agents", "ops"];

/// One Overview section: its site id from `layout::SITES`, its title and its cards.
#[derive(Clone, Debug, Serialize)]
pub struct Section {
    pub site: &'static str,
    pub title: &'static str,
    pub cards: Vec<Card>,
}

/// The Overview's sections over `all` (every card, any order): each `OVERVIEW` site's cards
/// (`site`), under its title.
pub fn overview(all: Vec<Card>) -> Vec<Section> {
    OVERVIEW
        .iter()
        .map(|id| Section {
            site: id,
            title: crate::layout::site(id).map_or(id, |s| s.title),
            cards: site(&all, id),
        })
        .collect()
}

/// The headline cards of the site `id` from `all` (every card, any order): its Overview section's
/// cards (`SECTION`), red first, then amber and no data, then green (dashboards rule 4), `ORDER`
/// within a level. A card `all` lacks is left out, never drawn empty.
fn site(all: &[Card], id: &str) -> Vec<Card> {
    let rank = |l: &Level| match l {
        Level::Red => 0,
        Level::Warn | Level::Nodata => 1,
        Level::Ok => 2,
    };
    let mut cards: Vec<Card> = in_section(id)
        .filter_map(|c| all.iter().find(|x| x.tab == c).cloned())
        .collect();
    cards.sort_by_key(|c| rank(&c.level));
    cards
}

/// Old card ids and the card each now names, so a saved `?cards=` list keeps its card
/// (`layout.rs` holds the retired tab names beside this).
pub const ALIASES: &[(&str, &str)] = &[("infra", "health")];

/// The card id `name` stands for: itself, or the card an old id was renamed to.
pub fn id(name: &str) -> &str {
    ALIASES
        .iter()
        .find(|(old, _)| *old == name)
        .map_or(name, |(_, new)| new)
}

/// The cards `names` lists, in its order, an old id (`ALIASES`) naming its new card; a name no
/// card has is skipped.
pub fn pick(cards: Vec<Card>, names: &[&str]) -> Vec<Card> {
    let mut cards: Vec<Option<Card>> = cards.into_iter().map(Some).collect();
    names
        .iter()
        .filter_map(|n| {
            cards
                .iter_mut()
                .find(|c| c.as_ref().is_some_and(|c| c.tab == id(n)))
                .and_then(Option::take)
        })
        .collect()
}

/// The grid, in `ORDER`, without Needs you and Main red (Home's read draws them): a card per tab,
/// `reading` until its read answers and `failed` when it could not.
pub fn grid(r: &Reads) -> Vec<Card> {
    fn one<T: ?Sized>(
        g: Got<'_, T>,
        tab: &'static str,
        title: &'static str,
        f: impl FnOnce(&T) -> Card,
    ) -> Card {
        match g {
            None => Card::reading(tab, title),
            Some(Err(e)) => Card::failed(tab, title, "", e),
            Some(Ok(v)) => f(v),
        }
    }
    // Done counts the queue and the day-log record: reading until the queue answers, and a
    // queue that failed leaves the PRs.
    let done_today = match r.queue {
        None => Card::reading("done", "Done today"),
        Some(q) => done(
            crate::phone::Done::read(q.ok(), r.merged, r.now).as_ref(),
            r.releases
                .map(|g| g.map(|rel| rel.deploys_today(crate::text::local_day_start(r.now)))),
        ),
    };
    ordered(vec![
        one(r.infra, "health", "Health", |i| {
            with_fleet(health(i), r.fleet)
        }),
        one(r.providers, "providers", "Providers", providers),
        match r.rail {
            None => Card::reading("flow", "Flow"),
            Some(rail) => flow(rail, r.needs),
        },
        match r.rail {
            None => Card::reading("inbox", "Inbox"),
            Some(rail) => inbox(rail),
        },
        one(r.board, "board", BOARD_TITLE, board),
        one(r.queue, "queue", "Queue", |q| queue(q, r.pipeline, r.now)),
        one(r.sessions, "sessions", "Sessions", |s| {
            let waits = r.waits.unwrap_or(Err("Home not read"));
            with_unread(sessions(s, waits), r.silent)
        }),
        one(r.infra, "ci", "CI", ci),
        done_today,
        one(r.alerts, "alerts", "Alerts", alerts),
        one(r.costs, "costs", "Costs", costs),
        one(r.trader, "trader", "Trader", |t| trader(t)),
        one(r.releases, "releases", "Releases", releases),
        one(r.schedules, "schedules", "Schedules", schedules),
        one(r.projects, "projects", "Projects", projects),
    ])
}

#[cfg(test)]
mod tests;
