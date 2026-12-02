//! The flow rail: where work sits between a captured thought and a landed PR, as the six main states
//! (`inbox`, `agent backlog`, `up next`, `running`, `on a PR`, `done today`) with a link per stage
//! between them (`intake`, `promote`, `dispatch`, `land`). Both come from the stage registry
//! (`stage_switch::Stages`): a state with a `chip` in `flow.json` is a main state, in registry order,
//! and a state with none (`waiting`) is a part of the state the first loop into it leaves
//! (`running`), said under it as `N waiting`. The Flow tab draws it on agent-web (`flow.js`) and the
//! hub TUI (`flowline.rs`), and the bar's chain (`chain.rs`) counts each state from it, so no two
//! surfaces word or count a state differently (plan we-ned-to-sclen-lexical-rossum P1).
//!
//! Where each number comes from: up next, running, on a PR and waiting are the live queue; done is
//! the items shipped since local midnight (`Queue::done_today`); inbox is fleet-bench's snapshot
//! (`pipeline`); the agent backlog is the dispatch candidates' agent rows
//! (`Candidates::backlog`, the count the Candidates heading shows too); a link's count is the
//! snapshot's 24h moves of its stage. A number its source did not give reads `-`, never 0.
//!
//! A state shows its stock: one count and the sublines that need action (`past bound`, `N ready`,
//! `N stuck`, `N waiting`). A link shows its flow: its 24h moves and whether it runs (`on`), a hold
//! stops it (`held`, red) or a gate paused it with no hold (`paused`, amber). Each loop and exit is
//! seated on the state it leaves. The head names the one worst thing, red over amber.

use serde::Serialize;
use std::collections::BTreeMap;

use crate::pipeline::{Pipeline, Problem, Step};
use crate::queue::{Queue, Recent, Section, State};
use crate::settings_live::HoldRow;
use crate::stage_switch::Stages;
use crate::vocab::Level;
use agent_core::stages::{MoveDef, StateDef};

/// The tab a click opens, as a tab or `tab/inner` (`projects/all`, the agent backlog's Board),
/// and the state chip it filters to (`""` for none: the Queue's on the hub TUI, Board's `agents`
/// on agent-web) and the section agent-web opens it at (`queue::Section::id`, `""` for none).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Target {
    pub tab: &'static str,
    pub state: &'static str,
    pub section: &'static str,
}

/// The tab the states open: the Flow tab, whose sections hold the queue's items.
const QUEUE: &str = "flow";

/// The stage the flow verdict's gate pauses: the verdict reads fleet-dispatch's last pass
/// (`queue_verdict::Verdict::paused`), so its gate is dispatch's.
const GATED: &str = "dispatch";

fn target(tab: &'static str, state: &'static str, section: &'static str) -> Option<Target> {
    Some(Target {
        tab,
        state,
        section,
    })
}

fn queue_to(state: &'static str) -> Option<Target> {
    target(
        QUEUE,
        state,
        Section::of_chip(state).map_or("", Section::id),
    )
}

/// Added against finished over the last 6 hours, and whether the queue shrinks or grows. This is
/// the one drain rule: the waybar queue chip hover shows it from `hub bar --json` (`bar.rs`).
pub fn drain(r: &Recent) -> String {
    let verdict = match r.added_6h.cmp(&r.done_6h) {
        std::cmp::Ordering::Less => "shrinking",
        std::cmp::Ordering::Greater => "growing",
        std::cmp::Ordering::Equal => "steady",
    };
    format!("6h +{}/-{} {verdict}", r.added_6h, r.done_6h)
}

/// A pipeline step in the rail's own words, the registry's: the record's `queued` is "up next" and
/// `waiting` "waiting". With no registry the step's own name.
pub fn step_label(step: &str) -> String {
    crate::stage_switch::registry().map_or(step.to_string(), |r| r.label(step).to_string())
}

/// The step's score is 1 or more: past its bound.
fn past_bound(s: &Step) -> bool {
    s.score.is_some_and(|x| x >= 1.0)
}

/// The snapshot calls the step stopped: nothing can leave it (dispatch, while a gate holds it).
fn stopped(s: &Step) -> bool {
    s.verdict.as_deref() == Some("stopped")
}

/// How old the snapshot may be before the line says so: three missed 10-minute ticks.
const STALE_SECS: i64 = 30 * 60;

/// One thing that went wrong at a step, worded once for both surfaces.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Trouble {
    /// `01:16  ucp-412  failed  session ended before it closed the item`.
    pub text: String,
    /// The Queue item it opens; None for an inbox line, which has no item.
    pub item: Option<String>,
}

impl From<&Problem> for Trouble {
    fn from(p: &Problem) -> Trouble {
        let time = p.ts.get(11..16).unwrap_or("-");
        let times = if p.n > 1 {
            format!(" {}x", p.n)
        } else {
            String::new()
        };
        let why = if p.why.is_empty() {
            "no cause recorded"
        } else {
            &p.why
        };
        Trouble {
            text: format!("{time}  {}  {}{times}  {why}", p.subject, p.kind),
            // A land failure before its item was known names the PR, which no Queue row can open.
            item: (matches!(p.kind.as_str(), "failed" | "reaped" | "land failed")
                && !p.subject.contains('#'))
            .then(|| p.subject.clone()),
        }
    }
}

/// A line under a state's count that needs action: `past bound, +752 in 24h`, `23 ready`,
/// `3 stuck`, `7 waiting`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sub {
    pub text: String,
    /// Where it opens, when somewhere else owns it: `N waiting` opens Home's Needs you.
    pub to: Option<Target>,
    /// Amber: past a bound, or stuck.
    pub hot: bool,
}

/// A loop or exit, seated on the state it leaves (the first of its `from`; a move from the point
/// `want` sits on the first state), with its 24h count.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Move {
    pub id: String,
    /// `loop` or `exit`.
    pub kind: &'static str,
    pub label: String,
    /// The snapshot's 24h moves; None reads `-`.
    pub count: Option<u64>,
    /// `running -> up next`, or `leaves from up next or running or on a PR or waiting`.
    pub path: String,
    /// The main state a loop feeds, for its link; None for an exit.
    pub to: Option<String>,
}

/// One main state.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Node {
    /// The registry's state id.
    pub key: String,
    pub label: String,
    /// The live count; None reads `-`.
    pub count: Option<String>,
    /// The lines under the count that need action, in order.
    pub subs: Vec<Sub>,
    /// Past its age bound: amber.
    pub hot: bool,
    /// The snapshot calls the state stopped: red.
    pub stopped: bool,
    /// Where a click on the count goes (the chain's view): None for a count with no view of its own.
    pub to: Option<Target>,
    /// The table its panel opens, or the tab that owns it (inbox to Daily, done to Log).
    pub table: Option<Target>,
    /// Why nothing can leave it.
    pub stop: Option<String>,
    /// The panel's lines: the ages against the limit, then what is particular to the state.
    pub facts: Vec<String>,
    pub problems_n: usize,
    /// The newest problems, newest first.
    pub problems: Vec<Trouble>,
    /// The loops and exits that leave it, in registry order.
    pub moves: Vec<Move>,
    /// The flow verdict's lines about this state (`queue_verdict`), each with its Do.
    pub said: Vec<Said>,
}

/// One stage between two main states, drawn before the state it feeds.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Link {
    /// The registry's arrow id.
    pub key: String,
    pub label: String,
    /// The main state it takes work from, or the point (`want`) for the first.
    pub from: String,
    /// The main state it feeds.
    pub to: String,
    /// `agent backlog -> up next`.
    pub path: String,
    pub owner: String,
    /// The snapshot's 24h moves; None reads `-`.
    pub count: Option<u64>,
    /// `on`, `held` (a hold stops it, red) or `paused` (a gate stopped its last pass, amber).
    pub state: &'static str,
    /// Why it does not run: the hold, or the gate.
    pub stop: Option<String>,
    /// The hold in force, for the switch (`can_release`) and the held detail.
    pub held: Option<HoldRow>,
    /// Past its bound: amber.
    pub hot: bool,
    pub facts: Vec<String>,
    pub problems_n: usize,
    pub problems: Vec<Trouble>,
    pub said: Vec<Said>,
}

/// One line of the flow verdict as a surface draws it: a sentence with its Do, its tone, the page
/// that shows its cause and the runner whose Run now answers it (`queue_verdict::Line`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Said {
    pub line: String,
    pub tone: Level,
    pub to: String,
    pub run: &'static str,
}

/// The one worst thing on the rail: a held link or a red verdict line over a paused link, a state
/// past its bound or an amber line.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Head {
    /// `Bottleneck: inbox, 1467 waiting, the slowest 10% over 2.1d (limit 2.0d).`
    pub text: String,
    pub tone: Level,
    /// The state or link it names, which starts open.
    pub key: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Rail {
    /// The main states in flow order.
    pub nodes: Vec<Node>,
    /// The stages in registry order; each is drawn before the node its `to` names.
    pub links: Vec<Link>,
    /// The verdict lines that name no node: the verdict could not be read. Nothing wrong says nothing.
    pub unplaced: Vec<Said>,
    /// Why the moves' counts read `-`: the snapshot has none, or could not count them.
    pub moves_note: Option<String>,
    /// The worst thing on the rail; None while nothing is wrong.
    pub head: Option<Head>,
    /// The key of the node or link that starts open: the head's, else the state with the most
    /// problems, else the first.
    pub open: String,
    pub as_of: Option<String>,
    /// The snapshot is past `STALE_SECS` old, or says nothing of its age.
    pub stale: bool,
    /// The snapshot has not been read yet.
    pub reading: bool,
    pub error: Option<String>,
    pub absent: bool,
    /// Why the stage registry or the holds could not be read, or that no state has a chip.
    pub stages_error: Option<String>,
}

/// One entry of the rail in drawing order.
#[derive(Clone, Copy, Debug)]
pub enum Pick<'a> {
    Node(&'a Node),
    Link(&'a Link),
}

impl Pick<'_> {
    pub fn key(&self) -> &str {
        match self {
            Pick::Node(n) => &n.key,
            Pick::Link(l) => &l.key,
        }
    }
}

/// The main states: those with a chip; with none marked, every state, and the rail says why.
fn mains(stages: &Stages) -> Vec<&StateDef> {
    let chipped: Vec<_> = stages
        .states
        .iter()
        .filter(|s| !s.chip.is_empty())
        .collect();
    if chipped.is_empty() {
        stages.states.iter().collect()
    } else {
        chipped
    }
}

/// The main state `id` is said under: itself when main; else the state the first loop into it
/// leaves (waiting: ask, from running); else the main state before it. A point (`want`) is the
/// first main state.
fn seat(stages: &Stages, mains: &[&StateDef], id: &str) -> Option<String> {
    let is_main = |i: &str| mains.iter().any(|s| s.id == i);
    if is_main(id) {
        return Some(id.to_string());
    }
    let Some(at) = stages.states.iter().position(|s| s.id == id) else {
        return mains.first().map(|s| s.id.clone());
    };
    let fed = stages
        .loops
        .iter()
        .find(|m| m.to.as_ref().is_some_and(|t| t.iter().any(|t| t == id)))
        .and_then(|m| m.from.first())
        .filter(|f| is_main(f));
    fed.cloned().or_else(|| {
        stages.states[..at]
            .iter()
            .rev()
            .find(|s| is_main(&s.id))
            .map(|s| s.id.clone())
    })
}

/// What each step's `why` counts, named once for the line that lists it.
fn why_head(key: &str) -> &'static str {
    match key {
        "backlog" => "Not picked",
        "dispatch" => "Passes, last hour",
        _ => "Why",
    }
}

/// The step's reasons as one line, `Passes, last hour: 14 held by slots, 4 started on a floor`.
fn why_line(key: &str, s: &Step) -> Option<String> {
    let parts: Vec<String> = s
        .why
        .iter()
        .map(|r| match r.n {
            0 => r.reason.clone(),
            n => format!("{n} {}", r.reason),
        })
        .collect();
    (!parts.is_empty()).then(|| format!("{}: {}", why_head(key), parts.join(", ")))
}

/// `p90 2.8d, oldest 3.8d, limit 12h00m`: the state's ages against its limit.
fn ages(s: &Step) -> Option<String> {
    let dur = agent_core::fmt::age_min;
    let mut line = vec![];
    line.extend(s.age_p90_min.map(|m| format!("p90 {}", dur(m))));
    line.extend(s.oldest_min.map(|m| format!("oldest {}", dur(m))));
    line.extend(s.bound.map(|b| format!("limit {}", dur(b))));
    (!line.is_empty()).then(|| line.join(", "))
}

/// Up next's holds in words, the runnable ones left out (they are its `N ready`):
/// `Held: 20 after another item, 12 on an ask`.
fn held_line(s: &Step) -> Option<String> {
    let parts: Vec<String> = s
        .why
        .iter()
        .filter(|r| r.reason != "runnable" && r.n > 0)
        .map(|r| match r.reason.as_str() {
            "after" => format!("{} after another item", r.n),
            "ask" => format!("{} on an ask", r.n),
            other => format!("{} {other}", r.n),
        })
        .collect();
    (!parts.is_empty()).then(|| format!("Held: {}", parts.join(", ")))
}

/// Land's failures, from the review step's reasons (`land failed, checks: gate`), as one line:
/// `Failed, 24h: 80 (checks: gate 31, queue doc 25, fast tier 24)`.
fn failed_line(s: &Step) -> Option<String> {
    let parts: Vec<(String, u64)> = s
        .why
        .iter()
        .filter(|r| r.n > 0)
        .map(|r| {
            let why = r.reason.strip_prefix("land failed, ").unwrap_or(&r.reason);
            (why.to_string(), r.n)
        })
        .collect();
    let total: u64 = parts.iter().map(|(_, n)| n).sum();
    let each: Vec<String> = parts.iter().map(|(w, n)| format!("{w} {n}")).collect();
    (total > 0).then(|| format!("Failed, 24h: {total} ({})", each.join(", ")))
}

/// Why the items in `state` sit there, most common first. None when none does.
fn why(queue: &Queue, state: State, head: &str) -> Option<String> {
    let mut by = BTreeMap::new();
    for i in queue.in_state(state) {
        if let Some(w) = i.waits_on() {
            *by.entry(w.phrase()).or_insert(0_usize) += 1;
        }
    }
    let mut by: Vec<_> = by.into_iter().collect();
    by.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let parts: Vec<String> = by.iter().map(|(why, n)| format!("{n} {why}")).collect();
    (!parts.is_empty()).then(|| format!("{head}: {}", parts.join(", ")))
}

/// A state id as the registry's word for it; a point (`want`) stays as it is.
fn state_word(stages: &Stages, id: &str) -> String {
    stages
        .states
        .iter()
        .find(|s| s.id == id)
        .map_or(id, |s| s.label.as_str())
        .to_string()
}

/// `running or on a PR -> up next`, or `leaves from inbox` for an exit, in the states' words.
fn move_path(stages: &Stages, m: &MoveDef) -> String {
    let words = |ids: &[String]| {
        ids.iter()
            .map(|i| state_word(stages, i))
            .collect::<Vec<_>>()
            .join(" or ")
    };
    match &m.to {
        Some(to) => format!("{} -> {}", words(&m.from), words(to)),
        None => format!("leaves from {}", words(&m.from)),
    }
}

/// The note under the moves when the snapshot could not count them.
fn moves_note(p: Option<&Pipeline>, has_moves: bool) -> Option<String> {
    p.filter(|p| (p.loops.is_none() || p.exits.is_none()) && has_moves)?;
    Some(
        "Moves, 24h: the snapshot has no counts for them (fleet-bench has not counted them, or could not read the ledger)"
            .to_string(),
    )
}

/// A state's count and the views it opens, by its registry id: (count, click, table).
fn sourced(
    id: &str,
    queue: Option<&Queue>,
    p: Option<&Pipeline>,
    backlog: Option<usize>,
    now: i64,
) -> (Option<String>, Option<Target>, Option<Target>) {
    let n = |s: State| {
        queue
            .filter(|q| q.list_read())
            .map(|q| q.count(s).to_string())
    };
    match id {
        "inbox" => (
            p.and_then(|p| p.step(id))
                .and_then(|s| s.wip)
                .map(|n| n.to_string()),
            None,
            target("daily", "", ""),
        ),
        // Agent rows no item has picked up yet: a slice of Board on its `agents` chip.
        "backlog" => (
            backlog.map(|n| n.to_string()),
            target("projects/all", "agents", ""),
            target(QUEUE, "", "candidates"),
        ),
        "queued" => (n(State::Queued), queue_to("ready"), queue_to("ready")),
        "running" => (n(State::Running), queue_to("running"), queue_to("running")),
        "review" => (n(State::Review), queue_to("on a PR"), queue_to("on a PR")),
        // What waits on the human is Home's Needs you, the one place that lists and answers it.
        "waiting" => (n(State::Waiting), target("home", "", ""), None),
        // Finished work is Log's. The count is the items shipped since local midnight
        // (`Queue::done_today`), never the runs agent-queue's rolling `done_24h` counts.
        "done" => (
            queue
                .and_then(|q| q.done_today(now))
                .map(|d| d.shipped.to_string()),
            target("log", "", ""),
            target("log", "", ""),
        ),
        _ => (None, None, None),
    }
}

/// A state's own panel lines past its ages: the inbox's arrivals by source, the backlog's reasons,
/// up next's holds, why on a PR, done's checks, then what clears it.
fn state_facts(
    id: &str,
    first: bool,
    s: Option<&Step>,
    q: Option<&Queue>,
    loops_in: &[(String, Option<u64>)],
    now: i64,
) -> Vec<String> {
    let mut facts = vec![];
    facts.extend(s.and_then(ages));
    if let (true, Some(arrived)) = (first, s.and_then(|s| s.in_24h)) {
        // Work enters the line here from outside it (captures), or comes back by a loop.
        let looped: Vec<_> = loops_in
            .iter()
            .filter_map(|(l, n)| n.map(|n| (l, n)))
            .collect();
        let back: u64 = looped.iter().map(|(_, n)| n).sum();
        let mut parts: Vec<String> = looped.iter().map(|(l, n)| format!("{l} {n}")).collect();
        parts.push(format!("captures {}", arrived.saturating_sub(back)));
        facts.push(format!("Arrived, 24h: {}", parts.join(", ")));
    }
    match id {
        "queued" => facts.extend(s.and_then(held_line)),
        "review" => facts.extend(q.and_then(|q| why(q, State::Review, "Why on a PR"))),
        "done" => {
            let checks = q.and_then(|q| q.done_today(now)).map_or(0, |d| d.checks);
            if checks > 0 {
                let noun = if checks == 1 { "check" } else { "checks" };
                facts.push(format!("{checks} {noun} closed with no merge"));
            }
        }
        // Running's ended reasons and the inbox's exits are its moves; the rest say their reasons.
        "running" | "inbox" => {}
        _ => facts.extend(s.and_then(|s| why_line(id, s))),
    }
    facts.extend(s.and_then(|s| s.clears.clone()));
    facts
}

/// A link's panel lines: what binds it against its bound, why its passes went as they did, and
/// what clears it. A line that says zero says nothing.
fn link_facts(key: &str, s: Option<&Step>, review: Option<&Step>) -> Vec<String> {
    let mut facts = vec![];
    let dur = agent_core::fmt::age_min;
    if let Some(s) = s {
        match (key, s.measure.filter(|m| *m > 0.0), s.measure_bound) {
            ("promote", Some(m), Some(b)) => {
                facts.push(format!("{m} held by the cap in 24h (limit {b})"))
            }
            ("dispatch", Some(m), Some(b)) => facts.push(format!(
                "main lane held {}, starved after {}",
                dur(m),
                dur(b)
            )),
            _ => {}
        }
        // Promote's reasons are the held line above; the rest say theirs.
        if key != "promote" {
            facts.extend(why_line(key, s));
        }
    }
    // Land is the move that fails, so its failures are said on it, from the review step's count.
    if key == "land" {
        facts.extend(review.and_then(failed_line));
    }
    facts.extend(s.and_then(|s| s.clears.clone()));
    facts
}

fn problems(s: Option<&Step>) -> (usize, Vec<Trouble>) {
    (
        s.and_then(|s| s.problems_n).unwrap_or(0),
        s.map_or(vec![], |s| s.problems.iter().map(Trouble::from).collect()),
    )
}

/// The snapshot's 24h counts of one kind of move, by registry id.
type Counts = fn(&Pipeline) -> Option<&BTreeMap<String, u64>>;

fn loop_counts(p: &Pipeline) -> Option<&BTreeMap<String, u64>> {
    p.loops.as_ref()
}

fn exit_counts(p: &Pipeline) -> Option<&BTreeMap<String, u64>> {
    p.exits.as_ref()
}

/// One candidate for the head: its rank (red 2, amber 1), its order within the rank, and the head.
type Ranked = (u8, f64, Head);

fn head(text: String, tone: Level, key: &str) -> Head {
    Head {
        text,
        tone,
        key: key.to_string(),
    }
}

/// `Bottleneck: inbox, 1467 waiting, the slowest 10% over 2.1d (limit 2.0d).`
fn past_line(label: &str, count: Option<&str>, s: &Step) -> String {
    let dur = agent_core::fmt::age_min;
    let mut parts = vec![label.to_string()];
    parts.extend(count.map(|n| format!("{n} waiting")));
    match (s.age_p90_min, s.bound) {
        (Some(p), Some(b)) => parts.push(format!(
            "the slowest 10% over {} (limit {})",
            dur(p),
            dur(b)
        )),
        _ => parts.push("past its bound".to_string()),
    }
    format!("Bottleneck: {}.", parts.join(", "))
}

/// The worst by level: red (a held link, a stopped state, a red verdict line) over amber (a paused
/// link, a state or link past its bound, furthest first, then an amber verdict line); within a
/// level, in that order and then flow order.
fn worst(nodes: &[Node], links: &[Link], parts: &[Ranked], p: Option<&Pipeline>) -> Option<Head> {
    let score = |k: &str| {
        p.and_then(|p| p.step(k))
            .and_then(|s| s.score)
            .unwrap_or(0.0)
    };
    let mut all: Vec<Ranked> = vec![];
    let said = |key: &str, label: &str, s: &[Said], all: &mut Vec<Ranked>| {
        for l in s {
            let (rank, order) = match l.tone {
                Level::Bad => (2, 3.0),
                Level::Warn => (1, -1.0),
                _ => continue,
            };
            let text = format!("Bottleneck: {label}, {}", l.line);
            all.push((rank, order, head(text, l.tone, key)));
        }
    };
    for l in links {
        let stop = l.stop.as_deref().unwrap_or_default();
        match l.state {
            "held" => all.push((
                2,
                f64::MAX,
                head(
                    format!("Bottleneck: {}, {stop}.", l.label),
                    Level::Bad,
                    &l.key,
                ),
            )),
            "paused" => all.push((
                1,
                f64::MAX,
                head(
                    format!("Bottleneck: {} paused: {stop}.", l.label),
                    Level::Warn,
                    &l.key,
                ),
            )),
            _ if l.hot => all.push((
                1,
                score(&l.key),
                head(
                    format!("Bottleneck: {}, past its bound.", l.label),
                    Level::Warn,
                    &l.key,
                ),
            )),
            _ => {}
        }
        said(&l.key, &l.label, &l.said, &mut all);
    }
    for n in nodes {
        if let Some(stop) = &n.stop {
            let text = format!("Bottleneck: {}, {stop}.", n.label);
            all.push((2, 5.0, head(text, Level::Bad, &n.key)));
        } else if let Some(s) = p.and_then(|p| p.step(&n.key)).filter(|_| n.hot) {
            let text = past_line(&n.label, n.count.as_deref(), s);
            all.push((1, score(&n.key), head(text, Level::Warn, &n.key)));
        }
        said(&n.key, &n.label, &n.said, &mut all);
    }
    all.extend(parts.iter().cloned());
    // The first of the highest rank and order wins, so flow order breaks a tie.
    let mut best: Option<Ranked> = None;
    for c in all {
        if best.as_ref().is_none_or(|b| {
            (c.0, c.1).partial_cmp(&(b.0, b.1)) == Some(std::cmp::Ordering::Greater)
        }) {
            best = Some(c);
        }
    }
    best.map(|b| b.2)
}

impl Rail {
    /// Every entry in drawing order: each node with the links that feed it before it, then any
    /// link whose state is not on the rail.
    pub fn walk(&self) -> Vec<Pick<'_>> {
        let mut out = vec![];
        for n in &self.nodes {
            out.extend(self.links.iter().filter(|l| l.to == n.key).map(Pick::Link));
            out.push(Pick::Node(n));
        }
        let placed = |l: &&Link| self.nodes.iter().any(|n| n.key == l.to);
        out.extend(self.links.iter().filter(|l| !placed(l)).map(Pick::Link));
        out
    }

    pub fn node(&self, key: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.key == key)
    }

    pub fn link(&self, key: &str) -> Option<&Link> {
        self.links.iter().find(|l| l.key == key)
    }

    /// The rail from the live queue, the snapshot's read (None until it answers), the stage
    /// registry with its holds, and the dispatch candidates' agent rows (`Candidates::backlog`,
    /// None while they are unread).
    pub fn build(
        queue: Option<&Queue>,
        read: Option<&Result<Option<Pipeline>, String>>,
        stages: &Stages,
        backlog: Option<usize>,
        now: i64,
    ) -> Rail {
        let p = read.and_then(|r| r.as_ref().ok()).and_then(|o| o.as_ref());
        let step = |k: &str| p.and_then(|p| p.step(k));
        let mains = mains(stages);
        let at = |id: &str| seat(stages, &mains, id);
        let first = mains.first().map(|s| s.id.clone());
        let counts = |pick: Counts, id: &str| p.and_then(pick).and_then(|c| c.get(id)).copied();

        let mut nodes: Vec<Node> = mains
            .iter()
            .map(|st| {
                let s = step(&st.id);
                let (count, to, table) = sourced(&st.id, queue, p, backlog, now);
                // The loops that bring work back into this state, for its arrivals.
                let loops_in: Vec<(String, Option<u64>)> = stages
                    .loops
                    .iter()
                    .filter(|m| {
                        m.to.as_ref()
                            .is_some_and(|t| t.iter().any(|t| at(t).as_deref() == Some(&st.id)))
                    })
                    .map(|m| (m.label(), counts(loop_counts, &m.id)))
                    .collect();
                let q = queue.filter(|q| q.list_read());
                let is_first = first.as_deref() == Some(st.id.as_str());
                let (problems_n, problems) = problems(s);
                let stop = s
                    .filter(|s| stopped(s))
                    .map(|s| s.held.clone().unwrap_or_else(|| "stopped".to_string()));
                Node {
                    key: st.id.clone(),
                    label: st.label.clone(),
                    count,
                    subs: vec![],
                    hot: s.is_some_and(past_bound),
                    stopped: stop.is_some(),
                    to,
                    table,
                    stop,
                    facts: state_facts(&st.id, is_first, s, q, &loops_in, now),
                    problems_n,
                    problems,
                    moves: vec![],
                    said: vec![],
                }
            })
            .collect();

        // The sublines: past bound (and the growth while it grows), then each state's own part.
        let at_time = chrono::DateTime::from_timestamp(now, 0).unwrap_or_default();
        let q = queue.filter(|q| q.list_read());
        for n in nodes.iter_mut() {
            if n.hot {
                let grew = step(&n.key)
                    .and_then(|s| Some(s.in_24h?.saturating_sub(s.out_24h?)))
                    .filter(|g| *g > 0);
                let text = match grew {
                    Some(g) => format!("past bound, +{g} in 24h"),
                    None => "past bound".to_string(),
                };
                n.subs.push(Sub {
                    text,
                    to: None,
                    hot: true,
                });
            }
            let Some(q) = q else { continue };
            let part = match n.key.as_str() {
                "queued" => q.queued_counts().ready.map(|r| (r, "ready", false)),
                "running" => Some((q.stuck_running(at_time) as u64, "stuck", true)),
                _ => None,
            };
            if let Some((c, word, hot)) = part.filter(|(c, ..)| *c > 0) {
                n.subs.push(Sub {
                    text: format!("{c} {word}"),
                    to: None,
                    hot,
                });
            }
        }

        // A state with no chip is a part of the state it is said under: its count is a subline
        // there, and its problems are that state's.
        let mut parts: Vec<Ranked> = vec![];
        for st in stages
            .states
            .iter()
            .filter(|s| !mains.iter().any(|m| m.id == s.id))
        {
            let Some(n) = at(&st.id).and_then(|k| nodes.iter_mut().find(|n| n.key == k)) else {
                continue;
            };
            let s = step(&st.id);
            let (count, to, _) = sourced(&st.id, queue, p, backlog, now);
            let hot = s.is_some_and(past_bound);
            if let Some(c) = count.filter(|c| c != "0") {
                n.subs.push(Sub {
                    text: format!("{c} {}", st.label),
                    to,
                    hot,
                });
            }
            if let (true, Some(s)) = (hot, s) {
                let score = s.score.unwrap_or(0.0);
                let text = past_line(&st.label, None, s);
                parts.push((1, score, head(text, Level::Warn, &n.key)));
            }
            let (pn, pr) = problems(s);
            n.problems_n += pn;
            n.problems.extend(pr);
        }

        // Each loop and exit on the state it leaves.
        for (kind, defs, pick) in [
            ("loop", &stages.loops, loop_counts as Counts),
            ("exit", &stages.exits, exit_counts),
        ] {
            for m in defs {
                let from = m.from.first().map_or(String::new(), |f| f.clone());
                let Some(k) = at(&from) else { continue };
                let Some(n) = nodes.iter_mut().find(|n| n.key == k) else {
                    continue;
                };
                n.moves.push(Move {
                    id: m.id.clone(),
                    kind,
                    label: m.label(),
                    count: counts(pick, &m.id),
                    path: move_path(stages, m),
                    to: m.to.as_ref().and_then(|t| t.first()).and_then(|t| at(t)),
                });
            }
        }

        // A link per stage: held while its hold stands, paused while a gate stopped its last pass.
        let verdict = queue.and_then(|q| q.verdict.as_ref());
        let gate = verdict.and_then(|v| v.paused.clone());
        let mut links: Vec<Link> = stages
            .rows
            .iter()
            .map(|r| {
                let s = step(&r.stage);
                let hold = stages.stop(&r.stage);
                let paused = if hold.is_some() {
                    None
                } else if r.stage == GATED && gate.is_some() {
                    gate.clone()
                } else {
                    s.filter(|s| stopped(s))
                        .map(|s| s.held.clone().unwrap_or_else(|| "stopped".to_string()))
                };
                let state = match (&hold, &paused) {
                    (Some(_), _) => "held",
                    (None, Some(_)) => "paused",
                    _ => "on",
                };
                let (problems_n, problems) = problems(s);
                Link {
                    key: r.stage.clone(),
                    label: r.stage.clone(),
                    from: if stages.states.iter().any(|s| s.id == r.from) {
                        at(&r.from).unwrap_or_else(|| r.from.clone())
                    } else {
                        r.from.clone()
                    },
                    to: at(&r.to).unwrap_or_else(|| r.to.clone()),
                    path: r.path.clone(),
                    owner: r.owner.clone(),
                    count: s.and_then(|s| s.moves_24h),
                    state,
                    stop: hold.or(paused),
                    held: r.held.clone(),
                    hot: s.is_some_and(past_bound),
                    facts: link_facts(&r.stage, s, step("review")),
                    problems_n,
                    problems,
                    said: vec![],
                }
            })
            .collect();

        // Each verdict line under the node or link it names; the gate's own Paused line is the
        // paused link's stop already, so it is not said twice.
        let mut unplaced = vec![];
        if let (Some(q), Some(v)) = (queue, verdict) {
            for l in v.lines(|| crate::bar::ready(q, now)) {
                let said = Said {
                    line: l.said(),
                    tone: Level::from(l.level),
                    to: l.to,
                    run: l.run,
                };
                if let Some(k) = links.iter_mut().find(|k| k.key == l.node) {
                    let gate_line = gate
                        .as_deref()
                        .is_some_and(|g| k.state == "paused" && l.text == format!("Paused: {g}"));
                    if !gate_line {
                        k.said.push(said);
                    }
                    continue;
                }
                // Only a state the registry has is seated; a name it lacks is still said, unplaced.
                let known = stages.states.iter().any(|s| s.id == l.node);
                let seated = known.then(|| at(l.node)).flatten();
                match seated.and_then(|k| nodes.iter_mut().find(|n| n.key == k)) {
                    Some(n) => n.said.push(said),
                    None if l.level != crate::home::Level::Ok => unplaced.push(said),
                    None => {}
                }
            }
        }

        let has_moves = !(stages.loops.is_empty() && stages.exits.is_empty());
        let head = worst(&nodes, &links, &parts, p);
        let open = head.as_ref().map(|h| h.key.clone()).unwrap_or_else(|| {
            let most = nodes
                .iter()
                .filter(|n| n.problems_n > 0)
                .max_by_key(|n| n.problems_n);
            most.or(nodes.first())
                .map_or(String::new(), |n| n.key.clone())
        });
        let no_chip = (!stages.states.is_empty()
            && stages.states.iter().all(|s| s.chip.is_empty()))
        .then(|| "no state in flow.json has a chip".to_string());
        Rail {
            nodes,
            links,
            unplaced,
            moves_note: moves_note(p, has_moves),
            head,
            open,
            as_of: p.and_then(|p| p.as_of_label()),
            stale: p.is_some_and(|p| p.as_of.is_none_or(|t| now - t > STALE_SECS)),
            reading: read.is_none(),
            error: read.and_then(|r| r.as_ref().err()).cloned(),
            absent: matches!(read, Some(Ok(None))),
            stages_error: stages.error.clone().or(no_chip),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pipeline::tests::snapshot;
    use crate::pipeline::Reason;
    use crate::queue::{Item, Stats, LIST_FAILED};
    use crate::queue_verdict::{Line, Verdict};
    use crate::settings_live::Holds;

    /// The fixture registry with nothing held.
    pub(crate) fn stages() -> Stages {
        Stages::of(Ok(agent_core::stages::fixture()), &Holds::default())
    }

    pub(crate) fn pipe(ratio: f64) -> Pipeline {
        snapshot(&[
            ("inbox", 4, 1.0, 0.1),
            ("backlog", 312, 1.0, 0.1),
            ("promote", 0, 1.0, 0.1),
            ("queued", 3, 1.0, 0.1),
            ("dispatch", 21, 1.0, 0.1),
            ("waiting", 2, 540.0, ratio),
        ])
    }

    pub(crate) fn queue() -> Queue {
        let item = |slug: &str, state| Item {
            slug: slug.into(),
            state,
            ..Item::default()
        };
        // A `hold` line from an older agent-queue rides in `extra` and splits nothing.
        let mut old_hold = item("c", State::Queued);
        old_hold.extra.insert("hold".into(), "after b".into());
        Queue {
            items: vec![
                item("a", State::Running),
                item("b", State::Queued),
                old_hold,
                item("d", State::Waiting),
                item("e", State::Review),
            ],
            stats: Some(Stats {
                recent: Some(Recent {
                    added_6h: 41,
                    done_6h: 52,
                    done_24h: 280,
                    ..Recent::default()
                }),
                ..Stats::default()
            }),
            ..Queue::default()
        }
    }

    /// `q` plus three runs of one item (cancelled, failed, shipped) and a check that closed with no
    /// merge, all finished at `at`: shipped 1 and checks 1, against the 280 runs `recent.done_24h`
    /// counts, so a read of the rolling count fails every assert on the done node.
    pub(crate) fn shipped(mut q: Queue, at: i64) -> Queue {
        let stamp = chrono::DateTime::from_timestamp(at, 0)
            .unwrap()
            .to_rfc3339();
        let run = |slug: &str, status: &str, outcome: Option<&str>| Item {
            slug: slug.into(),
            state: State::Done,
            status: Some(status.into()),
            outcome: outcome.map(Into::into),
            finished: Some(stamp.clone()),
            ..Item::default()
        };
        q.items.extend([
            run("s", "cancelled", None),
            run("s", "failed", None),
            run("s", "ok", Some("landed")),
            run("chk", "ok", Some("no-pr")),
        ]);
        q
    }

    /// Three agent rows and two of the human's: the agent backlog is 3, never the 5 rows.
    pub(crate) fn candidates() -> crate::queue::Candidates {
        let row = |key: &str, lane: &str| format!(r#"{{"key":"{key}","lane":"{lane}"}}"#);
        let lines = [
            row("a1", "agent"),
            row("h1", "human"),
            row("a2", "agent"),
            row("h2", "human"),
            row("a3", "agent"),
        ];
        crate::queue::parse_candidates(&lines.join("\n"))
    }

    /// The mockup's snapshot: dispatch stopped by the slots gate, up next far past its bound, and
    /// three problems at the inbox.
    fn stuck() -> Pipeline {
        let mut p = pipe(2.25);
        let q = p.steps.iter_mut().find(|s| s.step == "queued").unwrap();
        (q.oldest_min, q.in_24h, q.out_24h) = (Some(5472.0), Some(110), Some(220));
        (q.age_p90_min, q.bound, q.ratio, q.score) =
            (Some(4080.0), Some(720.0), Some(5.67), Some(5.67));
        let d = p.stages.iter_mut().find(|s| s.step == "dispatch").unwrap();
        // Dispatch has no age, only a hold measured against its starved bound.
        (d.age_p90_min, d.bound, d.ratio) = (None, None, None);
        d.verdict = Some("stopped".into());
        d.moves_24h = Some(1068);
        (d.score, d.measure, d.measure_bound) = (Some(1.06), Some(64.0), Some(60.0));
        d.held = Some("slots, 41 live sessions over the target of 40".into());
        d.held_kind = Some("slots".into());
        d.clears = Some("Clears when a session ends".into());
        d.why = vec![
            Reason {
                reason: "held by slots".into(),
                n: 14,
            },
            Reason {
                reason: "started on a floor".into(),
                n: 4,
            },
        ];
        let i = p.steps.iter_mut().find(|s| s.step == "inbox").unwrap();
        i.problems_n = Some(3);
        for (n, why, kind) in [(1, "", "failed"), (4, "no project", "refused")] {
            i.problems.push(Problem {
                ts: "2026-11-09T01:16:00-08:00".into(),
                subject: "ucp-412".into(),
                kind: kind.into(),
                why: why.into(),
                n,
            });
        }
        p
    }

    fn build(q: Option<&Queue>, p: Option<Pipeline>, st: &Stages) -> Rail {
        Rail::build(q, p.map(|p| Ok(Some(p))).as_ref(), st, Some(312), 0)
    }

    fn node_at<'a>(r: &'a Rail, key: &str) -> &'a Node {
        r.node(key).unwrap()
    }

    fn link_at<'a>(r: &'a Rail, key: &str) -> &'a Link {
        r.link(key).unwrap()
    }

    fn subs(n: &Node) -> Vec<&str> {
        n.subs.iter().map(|s| s.text.as_str()).collect()
    }

    /// A snapshot's loop and exit counts, by registry id.
    fn counted(p: &mut Pipeline) {
        let reg = agent_core::stages::fixture();
        p.loops = Some(reg.loops.iter().map(|m| (m.id.clone(), 3)).collect());
        p.exits = Some(reg.exits.iter().map(|m| (m.id.clone(), 5)).collect());
        p.loops.as_mut().unwrap().insert("back-to-queue".into(), 41);
    }

    #[test]
    fn six_states_and_four_links_in_flow_order_each_with_its_count_and_view() {
        let now = 1_794_010_893;
        let mut p = pipe(0.5);
        p.as_of = Some(now - 60);
        let r = Rail::build(
            Some(&shipped(queue(), now)),
            Some(&Ok(Some(p))),
            &stages(),
            Some(312),
            now,
        );
        let walk: Vec<_> = r.walk().iter().map(|e| e.key().to_string()).collect();
        assert_eq!(
            walk,
            [
                "inbox", "intake", "backlog", "promote", "queued", "dispatch", "running", "review",
                "land", "done"
            ]
        );
        assert_eq!(r.nodes.len(), 6, "waiting is running's part, not a state");
        let counts: Vec<_> = r.nodes.iter().map(|n| n.count.as_deref()).collect();
        assert_eq!(
            counts,
            [
                Some("4"),
                Some("312"),
                Some("2"),
                Some("1"),
                Some("1"),
                Some("1")
            ]
        );
        let labels: Vec<_> = r.nodes.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "inbox",
                "agent backlog",
                "up next",
                "running",
                "on a PR",
                "done today"
            ]
        );
        let tables: Vec<_> = r
            .nodes
            .iter()
            .map(|n| n.table.map(|t| (t.tab, t.section)))
            .collect();
        assert_eq!(
            tables,
            [
                Some(("daily", "")),
                Some(("flow", "candidates")),
                Some(("flow", "next")),
                Some(("flow", "running")),
                Some(("flow", "pr")),
                Some(("log", ""))
            ]
        );
        let running = node_at(&r, "running");
        assert_eq!(subs(running), ["1 waiting"]);
        assert_eq!(running.subs[0].to.map(|t| t.tab), Some("home"));
        let paths: Vec<_> = r
            .links
            .iter()
            .map(|l| (l.from.as_str(), l.to.as_str()))
            .collect();
        assert_eq!(
            paths,
            [
                ("want", "backlog"),
                ("backlog", "queued"),
                ("queued", "running"),
                ("review", "done")
            ]
        );
        assert!(r.links.iter().all(|l| l.state == "on" && l.stop.is_none()));
        assert_eq!((r.head.clone(), r.open.as_str()), (None, "inbox"));
        assert!(!r.stale);
        // Done is the items shipped since midnight (3 runs of one item and a check make 1), not the
        // 280 runs the rolling `recent.done_24h` counts.
        assert_eq!(node_at(&r, "done").facts, ["1 check closed with no merge"]);
    }

    /// A fact as the old rail wrote it: the count again, the 24h in and out, or the drain.
    fn old_style(f: &str) -> bool {
        f.contains(" items") || f.contains("/-") || f.contains("drain") || f.contains("switch:")
    }

    #[test]
    fn no_fact_repeats_the_count_or_the_in_and_out() {
        let mut p = stuck();
        counted(&mut p);
        let r = build(Some(&shipped(queue(), 0)), Some(p), &stages());
        let facts: Vec<&String> = r
            .nodes
            .iter()
            .flat_map(|n| &n.facts)
            .chain(r.links.iter().flat_map(|l| &l.facts))
            .collect();
        assert!(!facts.is_empty());
        for f in &facts {
            assert!(!old_style(f), "{f}");
        }
        assert_eq!(
            node_at(&r, "queued").facts,
            ["p90 2.8d, oldest 3.8d, limit 12h00m"]
        );
        // NEGATIVE CONTROL: the old rail's line trips the check.
        assert!(old_style(
            "2 items, p90 2.8d, oldest 3.8d, bound 12h00m (5.7x), 24h +110/-220"
        ));
    }

    #[test]
    fn a_loop_sits_on_the_state_it_leaves_only() {
        let mut p = pipe(0.5);
        counted(&mut p);
        p.loops.as_mut().unwrap().insert("requeue".into(), 64);
        let r = build(Some(&queue()), Some(p), &stages());
        let on = |id: &str| -> Vec<&str> {
            r.nodes
                .iter()
                .filter(|n| n.moves.iter().any(|m| m.id == id))
                .map(|n| n.key.as_str())
                .collect()
        };
        assert_eq!(on("requeue"), ["running"]);
        let requeue = node_at(&r, "running")
            .moves
            .iter()
            .find(|m| m.id == "requeue")
            .unwrap();
        assert_eq!(
            (
                requeue.kind,
                requeue.count,
                requeue.path.as_str(),
                requeue.to.as_deref()
            ),
            ("loop", Some(64), "running -> up next", Some("queued"))
        );
        // The wait for the human leaves running, its parent; an exit from `want` sits on the inbox.
        assert_eq!(on("resume"), ["running"]);
        assert_eq!(on("refused"), ["inbox"]);
        let cancelled = r
            .nodes
            .iter()
            .flat_map(|n| &n.moves)
            .find(|m| m.id == "cancelled");
        assert_eq!(
            cancelled.map(|m| (m.kind, m.path.as_str(), m.to.clone())),
            Some((
                "exit",
                "leaves from up next or running or on a PR or waiting",
                None
            ))
        );
        let all: usize = r.nodes.iter().map(|n| n.moves.len()).sum();
        let reg = agent_core::stages::fixture();
        assert_eq!(all, reg.loops.len() + reg.exits.len(), "each once");
        assert_eq!(r.moves_note, None);
    }

    #[test]
    fn the_inbox_says_its_arrivals_by_source_and_its_growth_while_past_bound() {
        let mut p = pipe(0.5);
        counted(&mut p);
        let i = p.steps.iter_mut().find(|s| s.step == "inbox").unwrap();
        (i.in_24h, i.out_24h, i.score) = (Some(800), Some(48), Some(1.2));
        let r = build(Some(&queue()), Some(p), &stages());
        let inbox = node_at(&r, "inbox");
        assert_eq!(subs(inbox), ["past bound, +752 in 24h"]);
        assert!(inbox
            .facts
            .contains(&"Arrived, 24h: follow up 3, captures 797".to_string()));
        // NEGATIVE CONTROL: within its bound the inbox says no growth.
        let calm = build(Some(&queue()), Some(pipe(0.5)), &stages());
        assert!(node_at(&calm, "inbox").subs.is_empty());
    }

    #[test]
    fn a_gate_with_no_hold_pauses_dispatch_amber_and_says_it_once() {
        let mut q = queue();
        q.verdict = Some(Verdict {
            paused: Some("no account has room".into()),
            ..Verdict::default()
        });
        let r = build(Some(&q), Some(pipe(0.5)), &stages());
        let d = link_at(&r, "dispatch");
        assert_eq!(
            (d.state, d.stop.as_deref(), d.held.is_none()),
            ("paused", Some("no account has room"), true)
        );
        assert!(
            d.said.iter().all(|s| !s.line.starts_with("Paused")),
            "{:?}",
            d.said
        );
        let h = r.head.as_ref().unwrap();
        assert_eq!(
            (h.text.as_str(), h.tone, h.key.as_str()),
            (
                "Bottleneck: dispatch paused: no account has room.",
                Level::Warn,
                "dispatch"
            )
        );
        assert_eq!(r.open, "dispatch");
        // A snapshot that calls dispatch stopped pauses it too, with the gate's words.
        let r = build(Some(&queue()), Some(stuck()), &stages());
        let d = link_at(&r, "dispatch");
        assert_eq!(
            (d.state, d.stop.as_deref()),
            (
                "paused",
                Some("slots, 41 live sessions over the target of 40")
            )
        );
        assert_eq!(
            d.facts,
            [
                "main lane held 1h04m, starved after 1h00m",
                "Passes, last hour: 14 held by slots, 4 started on a floor",
                "Clears when a session ends",
            ]
        );
        assert_eq!(d.count, Some(1068));
        // NEGATIVE CONTROL: no gate and no stop, dispatch is on.
        let on = build(Some(&queue()), Some(pipe(0.5)), &stages());
        assert_eq!(link_at(&on, "dispatch").state, "on");
    }

    #[test]
    fn a_held_stage_is_held_red_with_its_hold_and_no_other_is() {
        let hold = crate::settings_live::HoldRow {
            resource: "promote".into(),
            by: "human".into(),
            reason: crate::display::Shown::note("verify"),
            ..Default::default()
        };
        let holds = Holds {
            rows: vec![hold],
            ..Holds::default()
        };
        let held = Stages::of(Ok(agent_core::stages::fixture()), &holds);
        let r = build(Some(&queue()), None, &held);
        let promote = link_at(&r, "promote");
        assert_eq!(promote.state, "held");
        assert!(promote.held.is_some());
        let stop = promote.stop.as_deref().unwrap();
        assert!(stop.contains("agent-hold release promote"), "{stop}");
        assert_eq!(r.links.iter().filter(|l| l.state != "on").count(), 1);
        let h = r.head.as_ref().unwrap();
        assert_eq!((h.tone, h.key.as_str()), (Level::Bad, "promote"));
        assert_eq!(h.text, format!("Bottleneck: promote, {stop}."));
        // A gate on dispatch is amber, so the hold still heads the rail.
        let mut q = queue();
        q.verdict = Some(Verdict {
            paused: Some("no account has room".into()),
            ..Verdict::default()
        });
        let r = build(Some(&q), None, &held);
        assert_eq!(r.head.unwrap().key, "promote");
    }

    #[test]
    fn unread_holds_hold_every_link_and_an_unread_registry_says_why() {
        let holds = Holds {
            error: Some("denied".into()),
            ..Holds::default()
        };
        let unread = Stages::of(Ok(agent_core::stages::fixture()), &holds);
        let r = build(None, None, &unread);
        assert!(r
            .links
            .iter()
            .all(|l| l.state == "held" && l.stop.is_some()));
        let none = Stages::of(Err("gone".into()), &Holds::default());
        let r = build(None, None, &none);
        assert!(r.nodes.is_empty() && r.links.is_empty());
        assert_eq!(r.stages_error.as_deref(), Some("gone"));
        // A registry that marks no state with a chip draws every state and says why.
        let mut reg = agent_core::stages::fixture();
        reg.states.iter_mut().for_each(|s| s.chip.clear());
        let bare = Stages::of(Ok(reg), &Holds::default());
        let r = build(Some(&queue()), None, &bare);
        assert_eq!(r.nodes.len(), 7);
        assert_eq!(
            r.stages_error.as_deref(),
            Some("no state in flow.json has a chip")
        );
    }

    #[test]
    fn a_red_line_heads_the_rail_over_a_state_past_its_bound() {
        let line = |level, text: &str, node: &'static str| Line {
            level,
            text: text.into(),
            act: String::new(),
            to: String::new(),
            run: "",
            node,
        };
        let mut p = pipe(0.5);
        let i = p.steps.iter_mut().find(|s| s.step == "inbox").unwrap();
        (i.age_p90_min, i.bound, i.score) = (Some(3024.0), Some(2880.0), Some(1.05));
        let calm = build(Some(&queue()), Some(p.clone()), &stages());
        assert_eq!(
            calm.head.as_ref().map(|h| (h.text.as_str(), h.tone)),
            Some((
                "Bottleneck: inbox, 4 waiting, the slowest 10% over 2.1d (limit 2.0d).",
                Level::Warn
            ))
        );
        let mut q = queue();
        q.verdict = Some(Verdict {
            exceptions: vec![line(crate::home::Level::Red, "No pass in 40m", "dispatch")],
            ..Verdict::default()
        });
        let r = build(Some(&q), Some(p), &stages());
        let h = r.head.as_ref().unwrap();
        assert_eq!(
            (h.text.as_str(), h.tone, h.key.as_str()),
            (
                "Bottleneck: dispatch, No pass in 40m.",
                Level::Bad,
                "dispatch"
            )
        );
    }

    #[test]
    fn waiting_past_its_bound_heads_the_rail_under_running() {
        let r = build(Some(&queue()), Some(pipe(2.25)), &stages());
        let running = node_at(&r, "running");
        assert_eq!(subs(running), ["1 waiting"]);
        assert!(running.subs[0].hot);
        let h = r.head.as_ref().unwrap();
        assert_eq!(h.key, "running");
        assert!(h.text.starts_with("Bottleneck: waiting, "), "{}", h.text);
    }

    #[test]
    fn the_backlog_is_the_candidates_agent_rows_one_count_for_both() {
        let c = candidates();
        assert_eq!((c.rows.len(), c.backlog()), (5, 3));
        let r = Rail::build(Some(&queue()), None, &stages(), Some(c.backlog()), 0);
        assert_eq!(
            node_at(&r, "backlog").count,
            Some(c.backlog().to_string()),
            "never the {} rows the human's lane adds",
            c.rows.len()
        );
        let unread = Rail::build(Some(&queue()), None, &stages(), None, 0);
        assert_eq!(node_at(&unread, "backlog").count, None);
    }

    #[test]
    fn the_promote_link_counts_the_rows_the_queue_cap_held_and_land_its_failures() {
        let mut p = pipe(0.5);
        let a = p.stages.iter_mut().find(|s| s.step == "promote").unwrap();
        (a.age_p90_min, a.bound, a.ratio) = (None, None, None);
        (a.measure, a.measure_bound, a.score) = (Some(7.0), Some(50.0), Some(0.14));
        a.moves_24h = Some(12);
        a.why = vec![Reason {
            reason: "cap".into(),
            n: 7,
        }];
        let review = p.steps.iter_mut().find(|s| s.step == "review");
        if let Some(rv) = review {
            rv.why = vec![
                Reason {
                    reason: "land failed, checks: gate".into(),
                    n: 31,
                },
                Reason {
                    reason: "land failed, queue doc".into(),
                    n: 25,
                },
            ];
        } else {
            let mut rv = p.steps[0].clone();
            rv.step = "review".into();
            rv.why = vec![
                Reason {
                    reason: "land failed, checks: gate".into(),
                    n: 31,
                },
                Reason {
                    reason: "land failed, queue doc".into(),
                    n: 25,
                },
            ];
            rv.problems.clear();
            p.steps.push(rv);
        }
        let r = build(Some(&queue()), Some(p), &stages());
        let n = link_at(&r, "promote");
        assert_eq!(n.count, Some(12));
        assert_eq!(n.facts, ["7 held by the cap in 24h (limit 50)"]);
        assert!(!n.hot && n.state == "on");
        assert_eq!(
            link_at(&r, "land").facts,
            ["Failed, 24h: 56 (checks: gate 31, queue doc 25)"]
        );
        // NEGATIVE CONTROL: a cap that held nothing says nothing.
        let r = build(Some(&queue()), Some(pipe(0.5)), &stages());
        assert!(link_at(&r, "promote").facts.is_empty());
        assert_eq!(
            link_at(&r, "intake").count,
            None,
            "an uncounted link reads -"
        );
    }

    #[test]
    fn up_next_says_its_holds_in_words_and_leaves_the_ready_ones_to_its_subline() {
        let mut p = pipe(0.5);
        let q = p.steps.iter_mut().find(|s| s.step == "queued").unwrap();
        q.why = ["runnable", "after", "ask", "held"]
            .iter()
            .zip([3, 20, 12, 0])
            .map(|(r, n)| Reason {
                reason: (*r).into(),
                n,
            })
            .collect();
        let r = build(Some(&queue()), Some(p), &stages());
        let facts = &node_at(&r, "queued").facts;
        assert!(
            facts.contains(&"Held: 20 after another item, 12 on an ask".to_string()),
            "{facts:?}"
        );
    }

    #[test]
    fn a_problem_says_when_what_and_why_and_only_an_item_opens() {
        let r = build(Some(&queue()), Some(stuck()), &stages());
        let i = node_at(&r, "inbox");
        assert_eq!(i.problems_n, 3);
        assert_eq!(
            i.problems[0].text,
            "01:16  ucp-412  failed  no cause recorded"
        );
        assert_eq!(i.problems[0].item.as_deref(), Some("ucp-412"));
        assert_eq!(i.problems[1].text, "01:16  ucp-412  refused 4x  no project");
        assert_eq!(i.problems[1].item, None);
        assert_eq!(r.open, "dispatch", "the paused gate starts open");
        // Nothing wrong opens the state with the most problems.
        let mut p = pipe(0.5);
        p.steps
            .iter_mut()
            .find(|s| s.step == "inbox")
            .unwrap()
            .problems_n = Some(2);
        let r = build(Some(&queue()), Some(p), &stages());
        assert_eq!((r.head.is_none(), r.open.as_str()), (true, "inbox"));
    }

    #[test]
    fn a_parts_problems_are_its_parents() {
        let mut p = pipe(0.5);
        let w = p.steps.iter_mut().find(|s| s.step == "waiting").unwrap();
        w.problems_n = Some(2);
        w.problems.push(Problem {
            ts: "2026-11-09T01:16:00-08:00".into(),
            subject: "ucp-9".into(),
            kind: "failed".into(),
            why: "asked twice".into(),
            n: 1,
        });
        let r = build(Some(&queue()), Some(p), &stages());
        let running = node_at(&r, "running");
        assert_eq!(running.problems_n, 2);
        assert_eq!(running.problems[0].item.as_deref(), Some("ucp-9"));
    }

    #[test]
    fn negative_control_nothing_read_is_dash_never_zero() {
        let now = 1_794_010_893;
        let none = Rail::build(None, None, &stages(), None, now);
        assert!(none.reading);
        assert!(none.nodes.iter().all(|n| n.count.is_none()));
        assert!(none.links.iter().all(|l| l.count.is_none()));
        let mut p = pipe(0.5);
        p.as_of = Some(now - STALE_SECS - 1);
        assert!(Rail::build(None, Some(&Ok(Some(p.clone()))), &stages(), None, now).stale);
        p.as_of = None;
        assert!(Rail::build(None, Some(&Ok(Some(p))), &stages(), None, now).stale);
        let bad = Rail::build(
            Some(&queue()),
            Some(&Err("broken".into())),
            &stages(),
            None,
            now,
        );
        assert_eq!(bad.error.as_deref(), Some("broken"));
        assert_eq!(node_at(&bad, "inbox").count, None);
        assert_eq!(node_at(&bad, "queued").count.as_deref(), Some("2"));
        assert!(Rail::build(None, Some(&Ok(None)), &stages(), None, now).absent);
    }

    #[test]
    fn a_queue_that_could_not_be_listed_reads_dash_never_zero() {
        let q = Queue {
            errors: vec![format!("{LIST_FAILED}: boom")],
            ..Queue::default()
        };
        let r = build(Some(&q), None, &stages());
        for key in ["queued", "running", "review"] {
            assert_eq!(node_at(&r, key).count, None, "{key}");
        }
        assert!(node_at(&r, "running").subs.is_empty());
        // The control: the same empty queue, read, is a real zero, and no `0 waiting` is said.
        let read = build(Some(&Queue::default()), None, &stages());
        assert_eq!(node_at(&read, "running").count.as_deref(), Some("0"));
        assert!(node_at(&read, "running").subs.is_empty());
    }

    #[test]
    fn on_a_pr_says_why_its_items_wait() {
        let item = |slug: &str, set: fn(&mut Item)| {
            let mut i = Item {
                slug: slug.into(),
                state: State::Review,
                ..Item::default()
            };
            set(&mut i);
            i
        };
        let q = Queue {
            items: vec![
                item("a", |i| i.pr = Some("o/r#1".into())),
                item("b", |i| i.pr = Some("o/r#2".into())),
                item("c", |i| {
                    i.pr = Some("o/r#3".into());
                    i.partial = Some("yes".into());
                }),
            ],
            ..Queue::default()
        };
        let r = build(Some(&q), None, &stages());
        let review = node_at(&r, "review");
        assert_eq!(review.count.as_deref(), Some("3"));
        assert_eq!(
            review.facts.last().map(String::as_str),
            Some("Why on a PR: 2 on its merge, 1 on a final landing")
        );
    }

    #[test]
    fn up_next_says_its_ready_part_and_running_its_stuck_part() {
        use crate::queue::Sitting;
        let mut q = queue();
        q.stats = Some(Stats {
            sitting: Some(Sitting {
                queued: 2,
                runnable: 1,
                ..Sitting::default()
            }),
            ..Stats::default()
        });
        q.items[0].started = Some("2026-11-06T10:00:00Z".into());
        let now = chrono::DateTime::parse_from_rfc3339("2026-11-06T12:00:00Z")
            .unwrap()
            .timestamp();
        let at_rest = Rail::build(Some(&q), None, &stages(), None, now);
        assert_eq!(subs(node_at(&at_rest, "running")), ["1 waiting"]);
        q.sessions = Some(std::collections::HashMap::from([(
            "a".to_string(),
            crate::queue::Health {
                bucket: "STALLED".into(),
                ..Default::default()
            },
        )]));
        let r = Rail::build(Some(&q), None, &stages(), None, now);
        assert_eq!(subs(node_at(&r, "queued")), ["1 ready"]);
        let running = node_at(&r, "running");
        assert_eq!(subs(running), ["1 stuck", "1 waiting"]);
        assert!(running.subs[0].hot);
        // NEGATIVE CONTROL: a queue with no stats has no ready part to say.
        let r = build(Some(&queue()), None, &stages());
        assert!(node_at(&r, "queued").subs.is_empty());
    }

    #[test]
    fn each_verdict_line_rides_its_node_or_link_and_a_verdict_about_itself_rides_the_rail() {
        let line = |level, text: &str, node: &'static str| Line {
            level,
            text: text.into(),
            act: String::new(),
            to: "#flow/next".into(),
            run: "",
            node,
        };
        let mut q = queue();
        q.verdict = Some(Verdict {
            exceptions: vec![
                line(crate::home::Level::Warn, "Dispatch slow 10m", "dispatch"),
                line(
                    crate::home::Level::Warn,
                    "1 shepherd due line(s) unhandled",
                    "running",
                ),
                line(crate::home::Level::Warn, "2 asks unanswered", "waiting"),
            ],
            ..Verdict::default()
        });
        let r = build(Some(&q), Some(pipe(0.5)), &stages());
        let said = |s: &[Said]| -> Vec<String> { s.iter().map(|s| s.line.clone()).collect() };
        assert_eq!(said(&link_at(&r, "dispatch").said), ["Dispatch slow 10m."]);
        assert_eq!(
            said(&node_at(&r, "running").said),
            ["1 shepherd due line(s) unhandled.", "2 asks unanswered."]
        );
        assert_eq!(link_at(&r, "dispatch").said[0].to, "#flow/next");
        assert!(r.unplaced.is_empty());
        // NEGATIVE CONTROL: a flowing verdict says nothing anywhere, and one that could not be read
        // rides the rail as a line of its own, under no node.
        q.verdict = Some(Verdict::default());
        let r = build(Some(&q), Some(pipe(0.5)), &stages());
        assert!(r.nodes.iter().all(|n| n.said.is_empty()) && r.unplaced.is_empty());
        q.verdict = Some(Verdict {
            error: Some("prometheus is down".into()),
            ..Verdict::default()
        });
        let r = build(Some(&q), Some(pipe(0.5)), &stages());
        assert!(r.nodes.iter().all(|n| n.said.is_empty()));
        assert_eq!(r.unplaced.len(), 1);
        assert!(r.unplaced[0]
            .line
            .starts_with("No flow verdict: prometheus is down"));
        // A line for a node the registry lacks is still said, never dropped.
        q.verdict = Some(Verdict {
            exceptions: vec![line(
                crate::home::Level::Warn,
                "Dispatch slow 10m",
                "nowhere",
            )],
            ..Verdict::default()
        });
        let r = build(Some(&q), Some(pipe(0.5)), &stages());
        assert_eq!(r.unplaced.len(), 1);
    }

    #[test]
    fn negative_control_a_snapshot_that_could_not_count_says_so_and_never_zero() {
        // fleet-bench writes null loops and exits when the ledger cannot be read.
        let r = build(Some(&queue()), Some(pipe(0.5)), &stages());
        assert!(r
            .nodes
            .iter()
            .flat_map(|n| &n.moves)
            .all(|m| m.count.is_none()));
        assert!(r
            .moves_note
            .as_deref()
            .unwrap()
            .contains("no counts for them"));
        let none = Rail::build(Some(&queue()), Some(&Ok(None)), &stages(), None, 0);
        assert!(none.moves_note.is_none());
        // A planted loop the snapshot did not count lands on its state and reads `-`.
        let mut reg = agent_core::stages::fixture();
        reg.loops.push(agent_core::stages::MoveDef {
            id: "planted-loop".into(),
            from: vec!["review".into()],
            to: Some(vec!["queued".into()]),
            ..Default::default()
        });
        let planted = Stages::of(Ok(reg), &Holds::default());
        let mut p = pipe(0.5);
        counted(&mut p);
        let r = build(Some(&queue()), Some(p), &planted);
        let l = node_at(&r, "review").moves.last().unwrap();
        assert_eq!((l.label.as_str(), l.count), ("planted loop", None));
    }

    #[test]
    fn a_land_failure_opens_its_item_unless_it_only_knows_the_pr() {
        let p = |subject: &str| Problem {
            ts: "2026-11-09T10:00:00Z".into(),
            subject: subject.into(),
            kind: "land failed".into(),
            why: "checks: Checks".into(),
            n: 1,
        };
        assert_eq!(Trouble::from(&p("ship")).item.as_deref(), Some("ship"));
        assert_eq!(Trouble::from(&p("o/r#42")).item, None);
    }

    #[test]
    fn drain_is_added_against_finished_over_six_hours() {
        let r = |a, d| Recent {
            added_6h: a,
            done_6h: d,
            ..Recent::default()
        };
        assert_eq!(drain(&r(41, 52)), "6h +41/-52 shrinking");
        assert_eq!(drain(&r(60, 10)), "6h +60/-10 growing");
        assert_eq!(drain(&r(5, 5)), "6h +5/-5 steady");
    }
}
