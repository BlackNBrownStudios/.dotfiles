//! The work chain as one document: a node per stage of the flow (inbox, board, queue, session, CI,
//! done), each with its count, sub-count, tone, the rows its dropdown holds and the view a click opens
//! (plan jsut-vectorized-crown P2, ar-7303). It is built on `flow::Rail`, so the Flow tab and the bar
//! cannot count a state differently, and it rides in `hub bar --json` as `.chain` (MQTT `summary/bar`).
//! A chip script draws one node and counts nothing (dashboards.md rule 8).
//!
//! Which states are on the chain is the registry's: a state with a `chip` in the pipeline is a node, in
//! registry order, so `waiting` (the Needs chip's) has none. A count its source did not give is None
//! and its node is red, never 0 (dashboards rules 5 and 6). A node is amber past its age bound and red
//! when its state is stopped or the switch of the arrow leaving it cannot be read; a deliberate hold on
//! that arrow is neutral, off and not broken (`Stages::calm`). A node's rows are worst first and at most `ROWS_MAX`; the rest are `more`.

use serde::Serialize;

use crate::bar::{BarCandidate, BarHost, BarSession, Count, Ready};
use crate::display::Shown;
use crate::flow::{Board, Node, Rail, Target};
use crate::queue::{Closed, Queue, State};
use crate::stage_switch::Stages;
use crate::vocab::Level;

/// The most rows a node carries; the rest are counted in `more`.
pub const ROWS_MAX: usize = 8; // mechanism: the dropdown's height, dashboards.md "at most 8 rows"

/// The board candidates the Board dropdown names.
const NEXT_SHOWN: usize = 3; // mechanism: the bar sends CANDIDATES_SENT of them, so this is that many

/// One stage of the chain.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChainNode {
    /// The registry's state id (`backlog`, `running`).
    pub key: String,
    /// The short bar word, the pipeline's `chip`.
    #[serde(serialize_with = "crate::display::as_text")]
    pub chip: Shown,
    #[serde(serialize_with = "crate::display::as_text")]
    pub label: Shown,
    /// The live count as text; None reads `-`.
    pub count: Option<String>,
    /// A part of the count in words: `12 ready` under queue, `2 stuck` under session.
    #[serde(serialize_with = "crate::display::as_text_opt")]
    pub sub: Option<Shown>,
    /// `ok`, `warn` past the age bound, `bad` when stopped or unread, `neutral` under a
    /// deliberate hold.
    pub tone: Level,
    /// Why the tone is not ok, in words.
    #[serde(serialize_with = "crate::display::as_text_opt")]
    pub why: Option<Shown>,
    /// The lines above the rows that sum the whole stage up, outside the `ROWS_MAX` cap (a surface
    /// still fits them to its own line cap): the Running node's machine lines, each followed by
    /// its indented host note when present. Empty on every other node.
    #[serde(serialize_with = "crate::display::as_texts")]
    pub summary: Vec<Shown>,
    /// The dropdown rows, worst first, at most `ROWS_MAX`.
    #[serde(serialize_with = "crate::display::as_texts")]
    pub rows: Vec<Shown>,
    /// Rows past the cap: the `+N more`.
    pub more: usize,
    /// The list rows among `rows` as table cells under `head`, for a dropdown that lines them up
    /// in columns: `table[i]` is `rows[table_at + i]`. Empty when the node's list has no columns.
    #[serde(serialize_with = "crate::display::as_texts")]
    pub head: Vec<Shown>,
    pub table: Vec<Vec<String>>,
    pub table_at: usize,
    /// The Flow section or tab a click opens.
    pub to: Option<Target>,
}

impl ChainNode {
    /// The count as a strip says it: `-` when unread, `1.4k` past 999.
    pub fn said(&self) -> String {
        self.count.as_deref().map_or("-".to_string(), compact)
    }

    /// The node's word where no icon font draws: the chip when it is plain text, else the state's
    /// label with a capital (`Running`).
    pub fn plain(&self) -> String {
        if self.chip.full().is_ascii() {
            return self.chip.full().to_string();
        }
        let mut cs = self.label.full().chars();
        cs.next()
            .map(|c| c.to_uppercase().chain(cs).collect())
            .unwrap_or_default()
    }
}

/// A whole count past 999 as `1.4k`; any other text as it is.
fn compact(count: &str) -> String {
    match count.parse::<u64>() {
        Ok(n) if n > 999 => {
            let k = format!("{:.1}", n as f64 / 1000.0);
            format!("{}k", k.strip_suffix(".0").unwrap_or(&k))
        }
        _ => count.to_string(),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Chain {
    pub nodes: Vec<ChainNode>,
    /// The snapshot is past its age or says nothing of it: inbox and board are as old as it is.
    pub stale: bool,
    /// When fleet-bench last wrote the snapshot inbox and board read.
    pub as_of: Option<String>,
    /// Why the stage registry or the holds could not be read: with no registry there are no nodes;
    /// with no holds every node with an arrow leaving it is red.
    #[serde(serialize_with = "crate::display::as_text_opt")]
    pub error: Option<Shown>,
    /// The one-line form, `In 1.4k Board 13 Q 49 <icon> 27 CI 18 Done 10`: what the tmux status
    /// line reads. A surface with no icon font joins `Chain::joined(true)` instead.
    #[serde(serialize_with = "crate::display::as_text")]
    pub line: Shown,
}

/// What the rows read besides the Rail: the bar's own session, ready, candidate and machine lists
/// and the project of each PR merged today.
pub struct Feeds<'a> {
    pub queue: &'a Queue,
    pub sessions: &'a [BarSession],
    pub hosts: &'a [BarHost],
    /// What the sessions say of the running items (`Bar::unheld`).
    pub unheld: Unheld,
    pub ready: &'a Ready,
    pub candidates: &'a [BarCandidate],
    pub merged: Option<&'a [String]>,
    pub now: i64,
}

/// The running items no live session holds, which the Running count leaves out: a task whose
/// session ended is not running, and dispatch's reap returns it to the queue (ar-11644).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Unheld {
    /// The surface reads no sessions (the strip): the queue's running count stands.
    #[default]
    Unasked,
    /// The sessions were asked for and could not be read: the count is unknown, never 0.
    Unread,
    /// This many running items have no live session: the count is the rest.
    Ended(usize),
}

/// The Running node's count over `Unheld`, or None (unknown) with why; every other node keeps the Rail's.
fn live_count(key: &str, rail: &Node, unheld: Unheld) -> (Option<String>, Option<String>) {
    let n = |c: &str| c.parse::<usize>().ok();
    match (key, unheld, rail.count.as_deref()) {
        ("running", Unheld::Unread, Some(_)) => (
            None,
            Some("the sessions were not read, so the live count is unknown".to_string()),
        ),
        ("running", Unheld::Ended(e), Some(c)) => match n(c) {
            Some(c) => (Some(c.saturating_sub(e).to_string()), None),
            None => (None, Some(format!("the running count {c} is not a number"))),
        },
        _ => (rail.count.clone(), None),
    }
}

/// A state's outgoing arrow: the stage whose `from` is the state, and for the first state the one
/// that leaves the point `want`, which is the inbox's intake.
pub(crate) fn leaving<'a>(stages: &'a Stages, id: &str) -> Option<&'a str> {
    let first = stages.states.first().map(|s| s.id.as_str());
    stages
        .rows
        .iter()
        .find(|r| {
            r.from == id || (Some(id) == first && !stages.states.iter().any(|s| s.id == r.from))
        })
        .map(|r| r.stage.as_str())
}

/// The first `ROWS_MAX` of `rows`, and how many were left out.
fn capped(mut rows: Vec<String>) -> (Vec<String>, usize) {
    let more = rows.len().saturating_sub(ROWS_MAX);
    rows.truncate(ROWS_MAX);
    (rows, more)
}

fn no_dash(s: &str) -> bool {
    !s.is_empty() && s != "-" && s != "none"
}

fn project_counts<'a>(names: impl Iterator<Item = &'a str>) -> Vec<(String, usize)> {
    let mut by: Vec<(String, usize)> = vec![];
    for n in names {
        match by.iter_mut().find(|(p, _)| p == n) {
            Some((_, c)) => *c += 1,
            None => by.push((n.to_string(), 1)),
        }
    }
    by.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    by
}

/// A node's dropdown before the cap: `lead` rows say why the node is as it is (held, ready to close)
/// and are never cut by a long `list`; `omitted` counts list rows the bar did not send at all.
#[derive(Default)]
struct Rows {
    /// The lines above the rows, outside the cap (`ChainNode::summary`).
    summary: Vec<Shown>,
    lead: Vec<String>,
    /// Each list row as its one-line form and its cells under `head`.
    list: Vec<(String, Vec<String>)>,
    head: &'static [&'static str],
    /// The Rail's own lines about the node, after the list.
    facts: Vec<String>,
    omitted: usize,
}

/// A list row: its one-line form and its cells.
fn cells(line: String, cells: &[&str]) -> (String, Vec<String>) {
    (line, cells.iter().map(|c| c.to_string()).collect())
}

fn backlog_rows(f: &Feeds) -> Rows {
    let next = |c: &BarCandidate| {
        let title = c.title.full();
        let line = format!("Next to promote: {} {title} ({})", c.project, c.priority);
        cells(line, &[&c.priority, &c.project, title])
    };
    Rows {
        list: f.candidates.iter().take(NEXT_SHOWN).map(next).collect(),
        head: &["NEXT", "PROJECT", "TASK"],
        ..Rows::default()
    }
}

fn queued_rows(f: &Feeds) -> Rows {
    let held = f.queue.queued_counts().map(|c| c.held).filter(|h| *h > 0);
    let item = |i: &crate::bar::BarItem| {
        let title = i.title.full();
        let line = format!("{} {}: {title}", i.priority, i.project);
        cells(line, &[&i.priority, &i.project, title])
    };
    Rows {
        lead: held.map(|h| format!("{h} held")).into_iter().collect(),
        list: f.ready.items.iter().map(item).collect(),
        head: &["PRI", "PROJECT", "TASK"],
        omitted: f.ready.total.saturating_sub(f.ready.items.len()),
        ..Rows::default()
    }
}

fn running_rows(f: &Feeds) -> Rows {
    // Only the work this stage counts: a hand session or one whose item is done is not running.
    let live = |s: &&BarSession| {
        s.running && !s.done && matches!(s.bucket.as_str(), "STALLED" | "WORKING")
    };
    let row = |s: &BarSession| {
        let idle = s
            .idle_min
            .map(|m| agent_core::fmt::age_min(m as f64))
            .unwrap_or_default();
        let said = if idle.is_empty() {
            String::new()
        } else {
            format!(", idle {idle}")
        };
        let pr = pr_cell(s);
        let on_pr = if pr.is_empty() {
            String::new()
        } else {
            format!(", PR {pr}")
        };
        let line = format!(
            "{} {}{said}, {}{on_pr}",
            s.project,
            s.task.full(),
            s.runs_on
        );
        let state = if s.bucket == "STALLED" {
            "stuck"
        } else {
            "working"
        };
        cells(
            line,
            &[&s.project, state, &pr, &idle, &s.runs_on, s.task.full()],
        )
    };
    let closing = f.sessions.iter().filter(|s| s.done).count();
    // Stuck first, as the old Agents dropdown led with them, then a red PR's session.
    let mut live_rows: Vec<&BarSession> = f.sessions.iter().filter(live).collect();
    live_rows.sort_by_key(|s| (s.bucket != "STALLED", !pr_cell(s).ends_with(" fail")));
    Rows {
        summary: f
            .hosts
            .iter()
            .flat_map(|h| {
                std::iter::once(Shown::sub(&machine_line(h)))
                    .chain(h.note.as_ref().map(Shown::indented))
            })
            .collect(),
        lead: (closing > 0)
            .then(|| format!("ready to close {closing}"))
            .into_iter()
            .collect(),
        list: live_rows.into_iter().map(row).collect(),
        head: &["PROJECT", "STATE", "PR", "IDLE", "ON", "TASK"],
        ..Rows::default()
    }
}

/// A machine's Machines line from hub-core's `BarHost` figures (counted in `bar::hosts`, not here):
/// its running sessions, the stuck ones, a worker's free slots or else its tmux spaces, the count per
/// model. `cachyos-x8664-main 17 running, 1 stuck, 3 free (opus 12, sonnet 5)`.
fn machine_line(h: &BarHost) -> String {
    let named = |cs: &[Count]| {
        cs.iter()
            .map(|c| format!("{} {}", c.part, c.n))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut line = format!("{} {} running", h.host, h.running);
    if h.stuck > 0 {
        line += &format!(", {} stuck", h.stuck);
    }
    match h.free {
        Some(free) => line += &format!(", {free} free"),
        None if !h.spaces.is_empty() => line += &format!(" on {}", named(&h.spaces)),
        None => {}
    }
    if !h.models.is_empty() {
        line += &format!(" ({})", named(&h.models));
    }
    line
}

/// A session's check state as one spelling, `fail`, whatever case the feed sent.
fn checks(s: &BarSession) -> String {
    s.ci.to_ascii_lowercase()
}

/// A session's PR and its check state, `#13 fail`; `#13` with no checks read, empty with no PR.
/// The bar has no review chip: a PR is the work of the session that opened it.
fn pr_cell(s: &BarSession) -> String {
    match s.pr.as_deref().filter(|p| no_dash(p)) {
        Some(pr) if no_dash(&s.ci) => format!("#{pr} {}", checks(s)),
        Some(pr) => format!("#{pr}"),
        None => String::new(),
    }
}

fn review_rows(f: &Feeds) -> Rows {
    let mut prs: Vec<&BarSession> = f
        .sessions
        .iter()
        .filter(|s| !s.done && s.pr.as_deref().is_some_and(no_dash))
        .collect();
    // Red first, then running, then green waiting to land.
    prs.sort_by_key(|s| match checks(s).as_str() {
        "fail" => 0,
        "pending" => 1,
        _ => 2,
    });
    let row = |s: &&BarSession| {
        let ci = if no_dash(&s.ci) {
            checks(s)
        } else {
            "no checks".to_string()
        };
        let pr = s.pr.as_deref().unwrap_or_default();
        let line = format!("PR #{pr} {ci}: {} {}", s.project, s.task.full());
        cells(line, &[&format!("#{pr}"), &ci, &s.project, s.task.full()])
    };
    Rows {
        list: prs.iter().map(row).collect(),
        head: &["PR", "CI", "PROJECT", "TASK"],
        ..Rows::default()
    }
}

fn done_rows(f: &Feeds) -> Rows {
    let midnight = crate::text::local_day_start(f.now);
    let shipped = f
        .queue
        .items
        .iter()
        .filter(|i| i.state == State::Done && i.closed_as() == Some(Closed::Shipped))
        .filter(|i| i.finished_at().is_some_and(|t| t.timestamp() >= midnight))
        .map(|i| i.project.as_str());
    Rows {
        lead: f
            .merged
            .map(|m| format!("PRs merged today: {}", m.len()))
            .into_iter()
            .collect(),
        list: project_counts(shipped)
            .iter()
            .map(|(p, n)| cells(format!("Shipped {p}: {n}"), &[p, &n.to_string()]))
            .collect(),
        head: &["PROJECT", "SHIPPED"],
        ..Rows::default()
    }
}

/// The rows of a state's node: the lead, the list worst first, then the Rail's own lines about the
/// node (counts against the bound, why waiting, what clears it), which the cap cuts first.
fn rows_of(key: &str, rail: &Node, f: &Feeds) -> Rows {
    let mut r = match key {
        "backlog" => backlog_rows(f),
        "queued" => queued_rows(f),
        "running" => running_rows(f),
        "review" => review_rows(f),
        "done" => done_rows(f),
        _ => Rows::default(),
    };
    r.facts = rail.facts.iter().map(ToString::to_string).collect();
    r
}

/// The sub-count of a state, in words.
fn sub_of(key: &str, f: &Feeds) -> Option<String> {
    match key {
        "queued" => (f.queue.queued_counts())
            .map(|c| c.held)
            .filter(|n| *n > 0)
            .map(|n| format!("{n} held")),
        "running" => {
            if let Unheld::Ended(e @ 1..) = f.unheld {
                return Some(format!("{e} ended, returning to queue"));
            }
            let at = chrono::DateTime::from_timestamp(f.now, 0).unwrap_or_default();
            let n = f.queue.stuck_running(at);
            (n > 0).then(|| format!("{n} stuck"))
        }
        "done" => f.queue.done_today(f.now).map(|d| {
            let noun = if d.checks == 1 { "check" } else { "checks" };
            format!("{} {noun}", d.checks)
        }),
        _ => None,
    }
}

impl Chain {
    /// The chain's nodes over the Rail alone, for a surface that draws the six counts and no
    /// dropdown (the Home head, the phone line): the bar's session, ready and candidate lists are
    /// not read, so each node's rows are only its hold and the Rail's own lines.
    pub fn strip(rail: &Rail, stages: &Stages, queue: &Queue, now: i64) -> Chain {
        let ready = Ready::default();
        Chain::build(
            rail,
            stages,
            &Feeds {
                queue,
                sessions: &[],
                hosts: &[],
                unheld: Unheld::Unasked,
                ready: &ready,
                candidates: &[],
                merged: None,
                now,
            },
        )
    }

    /// The strip over the live registry, fleet-bench's snapshot and the caller's board feed read
    /// (the inbox and Board counts), for a surface that holds no Rail (`hub phone`). A surface
    /// that already holds one (the hub's Flow line) builds the Rail once and calls `strip`.
    pub fn live(queue: &Queue, feed: Option<&crate::tasks::Feed>, now: i64) -> Chain {
        let pipeline = crate::pipeline::read();
        let stages = Stages::read();
        let rail = Rail::build(Some(queue), Some(&pipeline), Board::of(feed), &stages, now);
        Chain::strip(&rail, &stages, queue, now)
    }

    /// The nodes as one line, `In 1.4k Board 13 Q 49 S 27 CI 18 Done 10`; `plain` names a node
    /// with no plain-text chip by its label (`Running 27`) for a surface with no icon font.
    pub fn joined(&self, plain: bool) -> String {
        self.nodes
            .iter()
            .map(|n| {
                let name = if plain {
                    n.plain()
                } else {
                    n.chip.full().to_string()
                };
                format!("{name} {}", n.said())
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Why the worst node is not plain, in one line: `inbox: past its age bound. age p90 2d2h
    /// (105% of 2d0h)`. A red node outranks an amber one, then registry order. None when every
    /// node is ok.
    pub fn notice(&self) -> Option<String> {
        let worst = self
            .nodes
            .iter()
            .filter(|n| matches!(n.tone, Level::Bad | Level::Warn))
            .min_by_key(|n| n.tone)?;
        let said = [worst.why.as_ref(), worst.rows.first()];
        let said: Vec<&str> = said.into_iter().flatten().map(Shown::full).collect();
        Some(format!("{}: {}", worst.label.full(), said.join(". ")))
    }

    /// The chain from the Rail (the one count of each state) and the bar's feeds. A registry that
    /// could not be read gives no node and says why.
    pub fn build(rail: &Rail, stages: &Stages, f: &Feeds) -> Chain {
        let mut nodes = vec![];
        for st in stages.states.iter().filter(|s| !s.chip.is_empty()) {
            let Some(r) = rail.nodes.iter().find(|n| n.key == st.id) else {
                continue;
            };
            let arrow = leaving(stages, &st.id);
            let held = arrow.and_then(|a| stages.stop(a));
            let calm = arrow.is_some_and(|a| stages.calm(a));
            let (count, unknown) = live_count(&st.id, r, f.unheld);
            let (tone, why) = match unknown {
                Some(w) => (Level::Bad, Some(w)),
                None => tone_of(r, held.clone(), calm),
            };
            let mut rows = rows_of(&st.id, r, f);
            // The hold leads the dropdown unless the node's why already says it (its own stop is
            // that hold, or it has none and the hold is the why), so a line of why and first row
            // never says one hold twice.
            if let Some(h) = held.filter(|h| Some(h) != why.as_ref()) {
                rows.lead.insert(0, h);
            }
            let l = rows.laid();
            nodes.push(ChainNode {
                key: st.id.clone(),
                chip: Shown::chip(&st.chip),
                label: Shown::name(&st.label),
                count,
                sub: sub_of(&st.id, f).map(|s| Shown::sub(&s)),
                tone,
                why: why.map(|w| Shown::note_kept(&w)),
                summary: l.summary,
                rows: l.rows.iter().map(|r| Shown::note_kept(r)).collect(),
                more: l.more,
                head: l.head.iter().map(|h| Shown::chip(h)).collect(),
                table: l.table,
                table_at: l.table_at,
                to: r.to,
            });
        }
        // A registry that loads but marks no state with a chip is a registry the bar cannot draw.
        let error = stages
            .error
            .as_ref()
            .map(|e| e.full().to_string())
            .or_else(|| {
                nodes
                    .is_empty()
                    .then(|| "no state in the pipeline has a chip".to_string())
            });
        let mut c = Chain {
            nodes,
            stale: rail.stale,
            as_of: rail.as_of.clone(),
            error: error.map(|e| Shown::note_kept(&e)),
            line: Shown::default(),
        };
        c.line = Shown::note_kept(&c.joined(false));
        c
    }
}

/// The hold on the arrow leaving state `id` and whether it is a deliberate one (`Link::calm`), read off the Rail's links (`leaving` over the
/// registry, for a reader with no `Stages`: the phone's Inbox card).
pub(crate) fn rail_hold(rail: &Rail, id: &str) -> Option<(String, bool)> {
    let first = rail.nodes.first().map(|n| n.key.as_str());
    rail.links
        .iter()
        .find(|l| {
            l.from == id || (Some(id) == first && !rail.nodes.iter().any(|n| n.key == l.from))
        })
        .and_then(|l| Some((l.stop.as_ref()?.full().to_string(), l.calm)))
}

/// A node's tone and why: unread, stopped or held, past its age bound, else ok. `calm` is a
/// deliberate hold on the arrow leaving it (`Stages::calm`): off, so neutral and never red. No count is the
/// snapshot's (the inbox and the backlog are the board feed's, `flow::Board`), so its age tints none.
/// The chain's chips and the phone's Inbox card.
pub(crate) fn tone_of(r: &Node, held: Option<String>, calm: bool) -> (Level, Option<String>) {
    if r.count.is_none() {
        (Level::Bad, Some(crate::reading::NOT_READ.to_string()))
    } else if let Some(s) = r.stop.as_ref().map(|s| s.full().to_string()).or(held) {
        (if calm { Level::Neutral } else { Level::Bad }, Some(s))
    } else if r.hot {
        (Level::Warn, Some("past its age bound".to_string()))
    } else {
        (Level::Ok, None)
    }
}

/// A node's dropdown as drawn: the capped lines with what the cap and the feed left out, and the
/// table cells of the list's lines kept, from `table_at`, under `head` (empty with no table).
struct Laid {
    summary: Vec<Shown>,
    rows: Vec<String>,
    more: usize,
    head: Vec<String>,
    table: Vec<Vec<String>>,
    table_at: usize,
}

impl Rows {
    fn laid(self) -> Laid {
        let table_at = self.lead.len();
        let (lines, mut table): (Vec<String>, Vec<Vec<String>>) = self.list.into_iter().unzip();
        let (rows, more) = capped([self.lead, lines, self.facts].concat());
        table.truncate(rows.len().saturating_sub(table_at));
        let head = if table.is_empty() {
            vec![]
        } else {
            self.head.iter().map(|h| h.to_string()).collect()
        };
        Laid {
            summary: self.summary,
            rows,
            more: more + self.omitted,
            head,
            table,
            table_at,
        }
    }
}

#[cfg(test)]
mod tests;
