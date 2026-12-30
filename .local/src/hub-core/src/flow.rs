//! The flow rail: where work sits between a captured thought and a landed PR, as the six main states
//! (`inbox`, `agent board`, `up next`, `running`, `on a PR`, `done today`) with a link per stage
//! between them (`intake`, `promote`, `dispatch`, `land`). Both come from the stage registry
//! (`stage_switch::Stages`): a state with a `chip` in the pipeline is a main state, in registry order,
//! and a state with none is a part of the state the first loop into it leaves (else the main state
//! before it), said under it as `N <label>`. The Flow tab draws it on agent-web (`flow.js`) and the
//! hub TUI (`flowline.rs`), and the bar's chain (`chain.rs`) counts each state from it, so no two
//! surfaces word or count a state differently (plan we-ned-to-sclen-lexical-rossum P1).
//!
//! Where each number comes from: up next, running and on a PR are the live queue; done is
//! the items shipped since local midnight (`Queue::done_today`); inbox and the agent board are
//! the board feed's `inbox.total` and `totals.board` ([`Board`], notes-cli's one count each),
//! read by the caller at draw time, never fleet-bench's 10-minute snapshot of them, so the bar
//! and the inbox page cannot disagree; a link's count is the snapshot's 24h moves of its stage.
//! A number its source did not give reads `-`, never 0. agent-web's Flow tab hands its own
//! counts instead (`Rail::build_counted`): a queue state's is its table's total, the stage's
//! preset over the task list (`tasks::stage_counts`); done, the inbox and the agent board stay
//! the one figure every surface reads (the shipped count, the feed's two), their tables listing
//! every close, every live line and every open agent row.
//!
//! A state shows its stock: one count and the sublines that need action (`past bound`, `N ready`,
//! `N stuck`). A link shows its flow: its 24h moves and whether it runs (`on`), a hold
//! stops it (`held`, red) or a gate paused it with no hold (`paused`, amber). Each loop and exit is
//! seated on the state it leaves. The head names the one worst thing, red over amber.

use serde::Serialize;
use std::collections::BTreeMap;

pub use crate::display::Fact;
use crate::display::Shown;
use crate::pass_health::Held;
use crate::pipeline::{Pipeline, Problem, Step};
use crate::queue::{Queue, Recent, State, Stats};
use crate::reading::NOT_READ;
use crate::settings_live::HoldRow;
use crate::stage_switch::Stages;
use crate::tasks::SOURCED;
use crate::view::Tone;
use crate::vocab::Level;
use agent_core::board_count::BoardCount;
use agent_core::stages::{MoveDef, StateDef};

/// The tab a click opens, as a tab or `tab/inner` (`tasks`, the agent board on Tasks),
/// and the state chip it filters to (`""` for none: the Queue's on the hub TUI, Tasks' `agents`
/// on both) and the section agent-web opens it at (`state`, the Flow tab's one table under
/// that chip; `candidates`; `""` for none).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Target {
    pub tab: &'static str,
    pub state: &'static str,
    pub section: &'static str,
}

/// The tab the states open: the Flow tab, whose one table holds the queue's items.
const QUEUE: &str = "flow";

/// The Flow tab's section that is its one table, opened under the picked state's chip.
pub const STATE_TABLE: &str = "state";

/// The Flow tab's section that lists every waiting line, the inbox state's own table
/// (`intake_review`, with the triage actions).
pub const INBOX_TABLE: &str = "inbox";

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
    target(QUEUE, state, STATE_TABLE)
}

/// Added against finished over the last 6 hours, and whether the queue shrinks or grows. This is
/// the one drain rule, published in `hub bar --json` (`bar.rs`).
pub fn drain(r: &Recent) -> String {
    let verdict = match r.added_6h.cmp(&r.done_6h) {
        std::cmp::Ordering::Less => "shrinking",
        std::cmp::Ordering::Greater => "growing",
        std::cmp::Ordering::Equal => "steady",
    };
    format!("6h +{}/-{} {verdict}", r.added_6h, r.done_6h)
}

/// A pipeline step in the rail's own words, the registry's: the record's `queued` is "up next".
/// With no registry the step's own name.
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

/// Why a stopped step does not move: its hold's words, else `stopped`.
fn stop_text(s: &Step) -> String {
    s.held
        .as_ref()
        .map_or_else(|| "stopped".to_string(), |h| h.full().to_string())
}

/// How old the snapshot may be before the line says so: three missed 10-minute ticks.
const STALE_SECS: i64 = 30 * 60;

/// How many causes a node shows as sublines (up next's holds, on a PR's land failures); the panel
/// lists them all.
const CAUSE_SUBS: usize = 3; // mechanism: the node's shape on the rail, as cards' ROWS_SHOWN, not a per-host choice

/// The snapshot's age in words: minutes, then hours, then days; a fresh one is `under 1m`.
fn snapshot_age(secs: i64) -> Shown {
    if secs < 60 {
        Shown::chip("under 1m")
    } else {
        Shown::chip(&agent_core::fmt::age(secs))
    }
}

/// One thing that went wrong at a step, worded once for both surfaces.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Trouble {
    /// `HH:MM` of the record, `-` when it has none.
    #[serde(rename = "time")]
    pub at: String,
    /// The item, line or PR it is about.
    pub subject: Shown,
    /// `failed`, `refused`, `land failed`.
    pub kind: String,
    /// How many times it happened.
    pub n: usize,
    /// The cause, `no cause recorded` when the record holds none.
    pub why: Shown,
    /// The whole line: `01:16 ucp-412 failed session ended before it closed the item`.
    pub text: Shown,
    /// The Queue item it opens; None for an inbox line, which has no item.
    #[serde(rename = "item")]
    pub queue_item: Option<String>,
}

impl From<&Problem> for Trouble {
    fn from(p: &Problem) -> Trouble {
        let time = p.ts.get(11..16).unwrap_or("-");
        let times = if p.n > 1 {
            format!(" {}x", p.n)
        } else {
            String::new()
        };
        // p.why was cleaned when it was read: re-cleaning it could take a leading slash word.
        let why = if p.why.is_empty() {
            Shown::note("no cause recorded")
        } else {
            p.why.clone()
        };
        Trouble {
            at: time.to_string(),
            subject: Shown::name(&p.target),
            kind: p.kind.clone(),
            n: p.n,
            text: Shown::note(&format!(
                "{time}  {}  {}{times}  {}",
                p.target,
                p.kind,
                why.full()
            )),
            why,
            // A land failure before its item was known names the PR, which no Queue row can open.
            queue_item: (matches!(p.kind.as_str(), "failed" | "reaped" | "land failed")
                && !p.target.contains('#'))
            .then(|| p.target.clone()),
        }
    }
}

/// One panel line as a label and its value: `Age`, `p90 2.8d, oldest 3.8d, limit 12h00m`.
fn fact(label: impl AsRef<str>, value: impl AsRef<str>) -> Fact {
    Fact {
        label: Shown::chip(label.as_ref()),
        value: Shown::note(value.as_ref()),
    }
}

/// A line under a state's count that needs action: `past bound, +752 in 24h`, `23 ready`,
/// `3 stuck`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sub {
    pub text: Shown,
    /// Where it opens, when it has a place of its own: a part's count opens its own state's table.
    pub to: Option<Target>,
    /// A page off the Flow tab it links to: the oldest PR's on "on a PR".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
    /// Amber: past a bound, or stuck.
    pub hot: bool,
}

impl Sub {
    /// A subline that opens nothing.
    fn note(text: &str, hot: bool) -> Self {
        Sub {
            text: Shown::note(text),
            to: None,
            href: None,
            hot,
        }
    }
}

/// A loop or exit, seated on the state it leaves (the first of its `from`; a move from the point
/// `want` sits on the first state), with its 24h count.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Move {
    pub id: String,
    /// `loop` or `exit`.
    pub kind: &'static str,
    pub label: Shown,
    /// The snapshot's 24h moves; None reads `-`.
    pub count: Option<u64>,
    /// `running -> up next`, or `leaves from up next or running or on a PR`.
    pub path: String,
    /// The main state a loop feeds, for its link; None for an exit.
    pub to: Option<String>,
    /// The arrow whose switch governs it (pipeline `governed_by`); None for a move no arrow owns.
    pub switch: Option<String>,
    /// That arrow's hold stands.
    pub held: bool,
}

/// One main state.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Node {
    /// The registry's state id.
    pub key: String,
    pub label: Shown,
    /// The live count; None reads `-`.
    pub count: Option<String>,
    /// The lines under the count that need action, in order.
    pub subs: Vec<Sub>,
    /// Past its age bound: amber.
    pub hot: bool,
    /// The snapshot calls the state stopped, and no deliberate hold on the arrow leaving it is why:
    /// red.
    pub stopped: bool,
    /// The snapshot calls the state stopped and a deliberate hold is why (`Stages::calm`): held, off
    /// and not broken.
    pub calm: bool,
    /// Where a click on the count goes (the chain's view): None for a count with no view of its own.
    pub to: Option<Target>,
    /// The table its panel opens: every state is a Flow section (the inbox `#flow/inbox`).
    pub table: Option<Target>,
    /// Why nothing can leave it.
    pub stop: Option<Shown>,
    /// What the state is for, in a sentence (pipeline `states[].question`).
    pub question: Option<Shown>,
    /// The panel's lines: the ages against the limit, then what is particular to the state.
    pub facts: Vec<Fact>,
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
    pub label: Shown,
    /// The main state it takes work from, or the point (`want`) for the first.
    pub from: String,
    /// The main state it feeds.
    pub to: String,
    /// `agent board -> up next`.
    pub path: String,
    /// Who moves work along it: what its hold stops.
    pub owner: String,
    /// What goes through while it is held (pipeline `passes`), when anything does.
    pub passes: Option<Shown>,
    /// The snapshot's 24h moves; None reads `-`.
    pub count: Option<u64>,
    pub state: LinkState,
    /// The agent-hold resource its switch writes (`hold-set`, `hold-release`); empty when it has no switch.
    #[serde(rename = "hold")]
    pub resource: String,
    /// What a click on its switch does.
    pub switch: Toggle,
    /// Why it does not run: the hold, or the gate.
    pub stop: Option<Shown>,
    /// The hold is one somebody set on purpose (`Stages::calm`): off, not broken, so never red.
    pub calm: bool,
    /// The hold in force, for the switch (`can_release`) and the held detail.
    pub held: Option<HoldRow>,
    /// Past its bound: amber.
    pub hot: bool,
    /// What the stage is for, in a sentence (pipeline `arrows[].question`).
    pub question: Option<Shown>,
    pub facts: Vec<Fact>,
    pub problems_n: usize,
    pub problems: Vec<Trouble>,
    pub said: Vec<Said>,
}

/// Whether a link runs: `held` while a hold stops it (red, or neutral for a
/// deliberate one, `Link::calm`), `paused` while a gate stopped its last
/// pass (amber). Serialized lowercase, the word every surface shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkState {
    #[default]
    On,
    Held,
    Paused,
}

impl LinkState {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkState::On => "on",
            LinkState::Held => "held",
            LinkState::Paused => "paused",
        }
    }
}

/// A link's switch: `hold` while it runs or a gate paused it (the gate lifts on its own, a hold
/// stops the stage until released), `release` while a hold the human may lift stops it, `locked`
/// while a session's claim stops it (its holder releases it), and `none` while its holds cannot be
/// read or it names no hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Toggle {
    #[default]
    Hold,
    Release,
    Locked,
    None,
}

/// One line of the flow verdict as a surface draws it: a sentence with its Do, its tone, the page
/// that shows its cause and the runner whose Run now answers it (`queue_verdict::Line`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Said {
    pub line: Shown,
    pub tone: Level,
    pub to: String,
    pub run: &'static str,
}

/// Where work stops or piles up on the rail: a held link or a stopped state, then a paused link,
/// then the pile ([`pile_rank`]). A verdict line or a bound is said on its entry, never here.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Head {
    /// `Bottleneck: up next, 9 held on hold. Owner: fleet-dispatch run, kick, start.` A held
    /// or paused link and a stopped state read `Bottleneck: intake held.`: their whole stop
    /// sentence is the open entry's panel line, so the head does not say it again.
    pub text: Shown,
    pub tone: Level,
    /// The state or link it names, which starts open.
    pub key: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Rail {
    /// The main states in flow order, each sent with its tone and state word (`marked`).
    #[serde(serialize_with = "marked_nodes")]
    pub nodes: Vec<Node>,
    /// The stages in registry order; each is drawn before the node its `to` names.
    #[serde(serialize_with = "marked_links")]
    pub links: Vec<Link>,
    /// Every node's and link's key in drawing order (`walk`), so a surface that draws from the
    /// JSON (agent-web) does not work the order out again.
    pub order: Vec<String>,
    /// The verdict lines that name no node: the verdict could not be read. Nothing wrong says nothing.
    pub unplaced: Vec<Said>,
    /// Why the moves' counts read `-`: the snapshot has none, or could not count them.
    pub moves_note: Option<Shown>,
    /// The worst thing on the rail; None while nothing is wrong.
    pub head: Option<Head>,
    /// The key of the node or link that starts open: the head's, else the state with the most
    /// problems, else the first.
    #[serde(rename = "open")]
    pub open_key: String,
    pub as_of: Option<String>,
    /// How old the snapshot is, `under 1m` / `10m` / `3h`: every panel line drawn from it says so.
    pub age: Option<Shown>,
    /// The snapshot is past `STALE_SECS` old, or says nothing of its age.
    pub stale: bool,
    /// The snapshot has not been read yet.
    pub reading: bool,
    pub error: Option<Shown>,
    pub absent: bool,
    /// Why the stage registry or the holds could not be read, or that no state has a chip.
    pub stages_error: Option<Shown>,
    /// The registry's actions on a row in each state (pipeline `actions`), by state id, which
    /// the Flow table's opened row draws. Every state with any, a part with no node too.
    pub actions: BTreeMap<String, Vec<String>>,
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

    /// Its tone: red for a stopped state or a link a hold stops (a deliberate hold, `calm`, is
    /// plain), amber for one past its bound or a link a gate paused.
    pub fn tone(&self) -> Tone {
        match self {
            Pick::Node(n) if n.stopped => Tone::Bad,
            Pick::Node(n) if n.hot => Tone::Warn,
            Pick::Link(l) if l.state == LinkState::Held && !l.calm => Tone::Bad,
            Pick::Link(l) if l.hot || l.state == LinkState::Paused => Tone::Warn,
            _ => Tone::Plain,
        }
    }

    /// Its state word: a link's own, a state's stopped, past bound, held on purpose or ok.
    pub fn word(&self) -> &'static str {
        match self {
            Pick::Link(l) if l.state == LinkState::On && l.hot => "past bound",
            Pick::Link(l) => l.state.as_str(),
            Pick::Node(n) if n.stopped => "stopped",
            Pick::Node(n) if n.hot => "past bound",
            Pick::Node(n) if n.calm => "held",
            Pick::Node(_) => "ok",
        }
    }
}

/// A rail entry as it is sent: its own fields with its tone and state word, so a drawer that
/// reads the JSON (agent-web `flow.js`) never works them out again.
#[derive(Serialize)]
struct Marked<'a, T: Serialize> {
    #[serde(flatten)]
    entry: &'a T,
    tone: Tone,
    word: &'static str,
}

fn marked<'a, T: Serialize, S: serde::Serializer>(
    v: &'a [T],
    pick: fn(&'a T) -> Pick<'a>,
    s: S,
) -> Result<S::Ok, S::Error> {
    s.collect_seq(v.iter().map(|entry| {
        let p = pick(entry);
        Marked {
            entry,
            tone: p.tone(),
            word: p.word(),
        }
    }))
}

fn marked_nodes<S: serde::Serializer>(v: &[Node], s: S) -> Result<S::Ok, S::Error> {
    marked(v, Pick::Node, s)
}

fn marked_links<S: serde::Serializer>(v: &[Link], s: S) -> Result<S::Ok, S::Error> {
    marked(v, Pick::Link, s)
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
/// leaves; else the main state before it. A point (`want`) is the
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
        // A pass is one run of the inbox runners, not a line: what came in is the hours table.
        "intake" => "Inbox runner runs, 24h",
        _ => "Why",
    }
}

/// The step's reasons, `Passes, last hour` / `14 held by slots, 4 started on a floor`.
fn why_line(key: &str, s: &Step) -> Option<Fact> {
    let parts: Vec<String> = s
        .why
        .iter()
        .map(|r| match r.n {
            0 => r.reason.full().to_string(),
            n => format!("{n} {}", r.reason.full()),
        })
        .collect();
    (!parts.is_empty()).then(|| fact(why_head(key), parts.join(", ")))
}

/// `Age` / `p90 2.8d, oldest 3.8d, limit 12h00m`: the state's ages against its limit.
fn ages(s: &Step) -> Option<Fact> {
    let dur = agent_core::fmt::age_min;
    let mut line = vec![];
    line.extend(s.age_p90_min.map(|m| format!("p90 {}", dur(m))));
    line.extend(s.oldest_min.map(|m| format!("oldest {}", dur(m))));
    line.extend(s.bound.map(|b| format!("limit {}", dur(b))));
    (!line.is_empty()).then(|| fact("Age", line.join(", ")))
}

/// Up next's holds in words, the runnable ones left out (they are its `N ready`):
/// `Held` / `20 after another item, 12 on an ask`.
fn held_line(s: &Step) -> Option<Fact> {
    let parts: Vec<String> = s
        .why
        .iter()
        .filter(|r| r.reason != "runnable" && r.n > 0)
        .map(|r| match r.reason.full() {
            "after" => format!("{} after another item", r.n),
            "ask" => format!("{} on an ask", r.n),
            other => format!("{} {other}", r.n),
        })
        .collect();
    (!parts.is_empty()).then(|| fact("Held", parts.join(", ")))
}

/// Land's failures by cause, the review step's reasons (`land failed, checks: gate`) with their
/// counts, the most first: `(checks: gate, 31)`.
fn land_causes(s: &Step) -> impl Iterator<Item = (&str, u64)> {
    (s.why.iter().filter(|r| r.n > 0)).filter_map(|r| Some((land_cause(r.reason.full())?, r.n)))
}

/// A land failure's cause, `checks: gate` of `land failed, checks: gate` (fleet-bench
/// `review_step`); None for any other reason, which the Stats table says instead.
fn land_cause(reason: &str) -> Option<&str> {
    reason.strip_prefix("land failed, ")
}

/// Land's failures: `Failed, 24h` / `80 (checks: gate 31, queue doc 25, fast tier 24)`.
fn failed_line(s: &Step) -> Option<Fact> {
    let parts: Vec<(&str, u64)> = land_causes(s).collect();
    let total: u64 = parts.iter().map(|(_, n)| n).sum();
    let each: Vec<String> = parts.iter().map(|(w, n)| format!("{w} {n}")).collect();
    (total > 0).then(|| fact("Failed, 24h", format!("{total} ({})", each.join(", "))))
}

/// On a PR's land failures over 24h by cause, each whole: `failed checks: gate 31`.
fn land_failed_subs(s: &Step) -> Vec<Sub> {
    (land_causes(s).take(CAUSE_SUBS))
        .map(|(why, n)| Sub::note(&format!("failed {why} {n}"), false))
        .collect()
}

/// The item that has sat on a PR longest, by its own PR (the first it names), linked when the ref
/// names a repo: `oldest .dotfiles#6012, 2.3d`; one that names none is said by its slug,
/// `oldest ar-1, 5.0d, no PR`. None with no item on a PR.
fn oldest_pr(q: &Queue, at: chrono::DateTime<chrono::Utc>) -> Option<Sub> {
    let (mins, i) = (q.in_state(State::Review))
        .filter_map(|i| Some((i.timing(at).in_state?, i)))
        .max_by_key(|(m, _)| *m)?;
    let age = agent_core::fmt::age_min(mins as f64);
    let Some((label, href)) = i.pr_refs().next().and_then(crate::queue::pr_link_of) else {
        return Some(Sub::note(
            &format!("oldest {}, {age}, no PR", i.slug),
            false,
        ));
    };
    Some(Sub {
        href,
        ..Sub::note(&format!("oldest {label}, {age}"), false)
    })
}

/// Why the items in `state` sit there, most common first, under `head`. None when none does.
fn why(queue: &Queue, state: State, head: &str) -> Option<Fact> {
    let mut by = BTreeMap::new();
    for i in queue.in_state(state) {
        if let Some(w) = i.waits_on() {
            *by.entry(w.phrase()).or_insert(0_usize) += 1;
        }
    }
    let mut by: Vec<_> = by.into_iter().collect();
    by.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let parts: Vec<String> = by.iter().map(|(why, n)| format!("{n} {why}")).collect();
    (!parts.is_empty()).then(|| fact(head, parts.join(", ")))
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
fn moves_note(p: Option<&Pipeline>, has_moves: bool) -> Option<Shown> {
    p.filter(|p| (p.loops.is_none() || p.exits.is_none()) && has_moves)?;
    Some(Shown::note(
        "Moves, 24h: the snapshot has no counts for them (fleet-bench has not counted them, or could not read the ledger)",
    ))
}

/// The line under the rail when the stage registry is short: its read error, a registry with no
/// state chip, or a move no state could seat.
fn stages_error(stages: &Stages, unseated: Option<String>) -> Option<Shown> {
    let no_chip = (!stages.states.is_empty() && stages.states.iter().all(|s| s.chip.is_empty()))
        .then(|| "no state in the pipeline has a chip".to_string());
    (stages.error.clone()).or_else(|| no_chip.or(unseated).map(|e| Shown::note(&e)))
}

/// A state's count and the views it opens, by its registry id: (count, click, table).
fn sourced(
    id: &str,
    queue: Option<&Queue>,
    board: &Board,
    now: i64,
) -> (Option<String>, Option<Target>, Option<Target>) {
    let n = |s: State| {
        queue
            .filter(|q| q.list_read())
            .map(|q| q.count(s).to_string())
    };
    match id {
        // Every waiting line across projects, with the triage actions: the Flow tab's inbox section.
        "inbox" => (
            board.inbox.map(|n| n.to_string()),
            target(QUEUE, "", INBOX_TABLE),
            target(QUEUE, "", INBOX_TABLE),
        ),
        // Agent rows not started (the board feed's `Totals::board`): the Tasks table on its
        // `agents` chip.
        "backlog" => (
            board.agents.as_ref().map(|b| b.not_started.to_string()),
            target("tasks", "agents", ""),
            target(QUEUE, "", "candidates"),
        ),
        // The items that can start now, the rows its click lists; a held one is the subline's.
        "queued" => (
            queue
                .and_then(|q| q.queued_counts())
                .map(|c| c.ready.to_string()),
            queue_to("ready"),
            queue_to("ready"),
        ),
        "running" => (n(State::Running), queue_to("running"), queue_to("running")),
        "review" => (n(State::Review), queue_to("on a PR"), queue_to("on a PR")),
        // Today's finished items are the queue table's `done` chip, where Reopen is; Log keeps the
        // days before. The count is the items shipped since local midnight (`Queue::done_today`),
        // never the runs agent-queue's rolling `done_24h` counts.
        "done" => (
            queue
                .and_then(|q| q.done_today(now))
                .map(|d| d.shipped.to_string()),
            queue_to("done"),
            queue_to("done"),
        ),
        _ => (None, None, None),
    }
}

/// The two counts notes-cli owns that the rail draws: `inbox` is what waits on the human (the
/// board feed's `inbox.total`, the outbox plus every sheet's `## Inbox`, the inbox page's `N
/// waiting`) and `agents` the agent board's one count (`Totals::board`), whose rows not started are
/// the Board count. The chain, Home, tmux, the phone, agent-web's cards and the bar's Projects chip
/// all draw these, read from the feed when they draw, so no surface recounts them or shows
/// fleet-bench's older copy. Each is None when the feed is unread or carries no `inbox` or
/// `totals` object, which every surface draws as `-` or `?`, never 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Board {
    pub inbox: Option<u64>,
    pub agents: Option<BoardCount>,
}

impl Board {
    /// `feed` as the caller read it, None when the read failed.
    pub fn of(feed: Option<&crate::tasks::Feed>) -> Board {
        Board {
            inbox: feed
                .and_then(|f| f.waiting.as_ref())
                .map(|w| w.total as u64),
            agents: (feed.and_then(|f| f.totals.as_ref())).and_then(|t| t.board.clone()),
        }
    }
}

/// A state's own panel lines past its ages: the inbox's arrivals by source, the backlog's reasons,
/// up next's holds, why on a PR, done's checks, then what clears it.
fn state_facts(
    id: &str,
    first: bool,
    s: Option<&Step>,
    q: Option<&Queue>,
    board: Option<&BoardCount>,
    loops_in: &[(String, Option<u64>)],
    now: i64,
) -> Vec<Fact> {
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
        facts.push(fact("Arrived, 24h", parts.join(", ")));
    }
    // The window's medians, each on the state it measures: the wait on up next, the time to a
    // PR on running (agent-queue stats).
    let median = |label: &str, m: fn(&Stats) -> Option<i64>| {
        q.and_then(|q| q.stats.as_ref())
            .and_then(m)
            .map(|m| fact(format!("{label} median"), agent_core::fmt::dur_min(Some(m))))
    };
    match id {
        "queued" => {
            facts.extend(s.and_then(held_line));
            facts.extend(median("Wait", |s| s.wait_minutes_median));
        }
        "running" => facts.extend(median("To PR", |s| s.to_pr_minutes_median)),
        "review" => facts.extend(q.and_then(|q| why(q, State::Review, "Why on a PR"))),
        "done" => {
            let checks = q.and_then(|q| q.done_today(now)).map_or(0, |d| d.checks);
            if checks > 0 {
                let noun = if checks == 1 { "check" } else { "checks" };
                facts.push(fact("Closed with no merge", format!("{checks} {noun}")));
            }
        }
        "backlog" => {
            facts.extend(board.map(board_facts).unwrap_or_default());
            facts.extend(s.and_then(|s| why_line(id, s)));
        }
        // Running's ended reasons and the inbox's exits are its moves; the rest say their reasons.
        "inbox" => {}
        _ => facts.extend(s.and_then(|s| why_line(id, s))),
    }
    facts.extend(s.and_then(clears));
    facts
}

/// The rows not started by group (`0 ready, 79 blocked, 18 scheduled`) and why the blocked ones
/// are, or why the groups are not known.
fn board_facts(b: &BoardCount) -> Vec<Fact> {
    let Some(words) = b.words() else {
        let why = b.why.as_deref().unwrap_or("dispatch's row record");
        return vec![fact("Groups", format!("{NOT_READ} ({why})"))];
    };
    let mut facts = vec![fact("Groups", words)];
    facts.extend(b.reasons().map(|r| fact("Blocked", r)));
    facts
}

/// What clears a stop, `Clears` / `when a session ends`, from the snapshot's sentence.
fn clears(s: &Step) -> Option<Fact> {
    let c = s.clears.as_ref()?.full();
    Some(fact("Clears", c.strip_prefix("Clears ").unwrap_or(c)))
}

/// A link's panel lines: what binds it against its bound, why its passes went as they did, and
/// what clears it. A line that says zero says nothing.
fn link_facts(key: &str, s: Option<&Step>, review: Option<&Step>, held: &[Held]) -> Vec<Fact> {
    let mut facts = vec![];
    let dur = agent_core::fmt::age_min;
    if let Some(s) = s {
        match (key, s.measure.filter(|m| *m > 0.0), s.measure_bound) {
            ("dispatch", Some(m), Some(b)) => facts.push(fact(
                "Main lane",
                format!("held {}, starved after {}", dur(m), dur(b)),
            )),
            ("intake", Some(m), Some(b)) => {
                facts.push(fact("Stopped", format!("{}, limit {}", dur(m), dur(b))))
            }
            _ => {}
        }
        facts.extend(why_line(key, s));
        match key {
            "dispatch" => facts.extend(gate_lines(s, held)),
            "promote" => facts.extend(promote_lines(s)),
            _ => {}
        }
    }
    // Land is the move that fails, so its failures are said on it, from the review step's count.
    if key == "land" {
        facts.extend(review.and_then(failed_line));
    }
    facts.extend(s.and_then(clears));
    facts
}

/// The dispatch gates in words. `Held at gates now` / `hold 9, memory on razer-laptop 3` is
/// what the newest pass held by cause (`Verdict::held_by`, the pass's own count), and
/// `Gate waits, 24h` / `load 30 (p50 12m, p90 1h05m)` is how long the waits that ended took, from
/// the snapshot's `gates`. Nothing held or ended says nothing; an unread log says so.
fn gate_lines(s: &Step, held: &[Held]) -> Vec<Fact> {
    let mut out = vec![];
    if !held.is_empty() {
        out.push(fact("Held at gates now", held_words(held, held.len())));
    }
    let dur = agent_core::fmt::age_min;
    let opt = |m: Option<f64>| m.map_or("-".to_string(), dur);
    let Some(gates) = s.gates.as_deref() else {
        out.push(fact(
            "Gate waits",
            format!("{NOT_READ} (the chain event log)"),
        ));
        return out;
    };
    let mut ended: Vec<_> = gates.iter().filter(|g| g.ended_24h > 0).collect();
    ended.sort_by(|a, b| {
        (std::cmp::Reverse(a.ended_24h), &a.gate).cmp(&(std::cmp::Reverse(b.ended_24h), &b.gate))
    });
    let ended: Vec<String> = ended
        .iter()
        .map(|g| {
            let (p50, p90) = (opt(g.wait_p50_min), opt(g.wait_p90_min));
            format!("{} {} (p50 {p50}, p90 {p90})", g.gate, g.ended_24h)
        })
        .collect();
    if !ended.is_empty() {
        out.push(fact("Gate waits, 24h", ended.join(", ")));
    }
    out
}

/// The first `top` causes the pass held, `hold 9`, in the pass's order (most first).
fn held_words(held: &[Held], top: usize) -> String {
    let words: Vec<String> = held
        .iter()
        .take(top)
        .map(|h| format!("{} {}", h.cause.full(), h.n))
        .collect();
    words.join(", ")
}

/// The promote stage over 24h, from the snapshot's `promote_24h`: what it promoted, the rows it held
/// and refused, when it last promoted, the lease holder that runs it, the boards it took from, the
/// queued count, and the top reasons it held or refused rows.
/// A missing block says so, never a blank box.
fn promote_lines(s: &Step) -> Vec<Fact> {
    let Some(p) = s.promote_24h.as_ref() else {
        return vec![fact(
            "Promote counts",
            format!("{NOT_READ} (fleet-bench promote_24h)"),
        )];
    };
    let mut facts = vec![fact(
        "Promoted 24h",
        if p.promoted + p.held + p.refused == 0 {
            "none".to_string()
        } else {
            format!(
                "{}, rows held {}, refused {}",
                p.promoted, p.held, p.refused
            )
        },
    )];
    if let Some(m) = p.last_min {
        facts.push(fact(
            "Last promoted",
            format!("{} ago", agent_core::fmt::age_min(m)),
        ));
    }
    if let Some(h) = &p.lease_holder {
        facts.push(fact("Runs on the lease holder", h.as_str()));
    }
    if !p.by_board.is_empty() {
        let boards: Vec<String> = p
            .by_board
            .iter()
            .map(|b| format!("{} {}", b.project, b.n))
            .collect();
        facts.push(fact("By board", boards.join(", ")));
    }
    if let Some(q) = p.queued {
        facts.push(fact("Queued", q.to_string()));
    }
    facts.extend(p.why_top.iter().map(|w| {
        let mut a = w.state.clone();
        if let Some(c) = a.get_mut(0..1) {
            c.make_ascii_uppercase();
        }
        fact(format!("{a} {}", w.n), w.why.full())
    }));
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

fn head(text: String, tone: Level, key: &str) -> Head {
    Head {
        text: Shown::note(&text),
        tone,
        key: key.to_string(),
    }
}

/// Why work piles at a step: its first reason, `land failed, checks: gate (31)`. A runnable item
/// is not held, so it is no reason.
fn first_reason(s: &Step) -> Option<String> {
    let r = s.why.iter().find(|r| r.reason != "runnable")?;
    Some(format!("{} ({})", r.reason.full(), r.n))
}

/// The head's sentence, its cause after a colon and its owner last, each when known:
/// `Bottleneck: up next, 9 held: hold. Owner: fleet-dispatch run, kick, start.`
fn bottleneck(parts: &str, reason: Option<String>, owner: Option<&str>) -> String {
    let mut out = match reason {
        Some(r) => format!("Bottleneck: {parts}: {r}."),
        None => format!("Bottleneck: {parts}."),
    };
    if let Some(o) = owner.filter(|o| !o.is_empty()) {
        out.push_str(&format!(" Owner: {o}."));
    }
    out
}

/// A link's claim on the head when it is in `state`: held is red (neutral when
/// deliberate), paused amber. The head names
/// the link and its state only: why is its `stop`, which its panel says, and the head's entry
/// starts open, so the sentence is said once (dashboards.md rule 2).
fn link_head(l: &Link, state: LinkState) -> Option<Head> {
    let (word, tone) = match state {
        LinkState::Held if l.calm => ("held", Level::Neutral),
        LinkState::Held => ("held", Level::Bad),
        LinkState::Paused => ("paused", Level::Warn),
        _ => return None,
    };
    let text = format!("Bottleneck: {} {word}.", l.label);
    (l.state == state).then(|| head(text, tone, &l.key))
}

/// A stopped state's claim, red under a held link: why is the state's panel line, as a held
/// link's.
fn node_head(n: &Node) -> Option<Head> {
    n.stopped.then_some(())?;
    let text = format!("Bottleneck: {} stopped.", n.label.full());
    Some(head(text, Level::Bad, &n.key))
}

/// The head: a held link or a stopped state (red), then a deliberately held link, a paused link, then where work piles up
/// ([`Ctx::pile_rank`]); within a level the first in flow order. A verdict line is said under its
/// entry and a bound on its node, never as the head (ar-10157: a fixed exception wording headed
/// the rail while 9 items sat held on hold and 20 PRs failed to land).
fn worst(nodes: &[Node], links: &[Link], pile: Option<Head>) -> Option<Head> {
    let link_in = |state| links.iter().find_map(|l| link_head(l, state));
    (links
        .iter()
        .filter(|l| !l.calm)
        .find_map(|l| link_head(l, LinkState::Held)))
    .or_else(|| nodes.iter().find_map(node_head))
    .or_else(|| link_in(LinkState::Held))
    .or_else(|| link_in(LinkState::Paused))
    .or(pile)
}

/// The entry that starts open: the head's, else a link, then a state, with a red verdict line,
/// else the state with the most problems, else the first.
fn open_key(head: Option<&Head>, nodes: &[Node], links: &[Link]) -> String {
    if let Some(h) = head {
        return h.key.clone();
    }
    let red = |said: &[Said]| said.iter().any(|l| l.tone == Level::Bad);
    let red_link = links.iter().find(|l| red(&l.said)).map(|l| &l.key);
    if let Some(k) = red_link.or(nodes.iter().find(|n| red(&n.said)).map(|n| &n.key)) {
        return k.clone();
    }
    let most = nodes
        .iter()
        .filter(|n| n.problems_n > 0)
        .max_by_key(|n| n.problems_n);
    most.or(nodes.first())
        .map_or(String::new(), |n| n.key.clone())
}

/// What one build reads: the live queue, the snapshot, the registry and its main states.
struct Ctx<'a> {
    queue: Option<&'a Queue>,
    p: Option<&'a Pipeline>,
    board: Board,
    stages: &'a Stages,
    mains: Vec<&'a StateDef>,
    now: i64,
    /// Each queue stage's count off the task list (`tasks::stage_counts`), which wins over the
    /// queue's for every state but done, the inbox and the backlog: the rail then says what the
    /// list it opens holds.
    counts: Option<&'a BTreeMap<String, u64>>,
}

impl Ctx<'_> {
    /// A state's count and links ([`sourced`]), its count from `counts` when the rail has them,
    /// but done's, the inbox's and the backlog's: done is the items shipped today, the inbox and
    /// the backlog are the board feed's two counts ([`Board`]), each the bar's, Home's, the hub's
    /// and tmux's one figure, while a table lists every close (failed, checks, closed rows) or
    /// every live line and row (ar-8396, ar-8423).
    fn sourced(&self, id: &str) -> (Option<String>, Option<Target>, Option<Target>) {
        let (count, to, table) = sourced(id, self.queue, &self.board, self.now);
        let count = match self.counts {
            Some(c) if !SOURCED.contains(&id) => c.get(id).map(u64::to_string),
            _ => count,
        };
        (count, to, table)
    }

    fn step(&self, k: &str) -> Option<&Step> {
        self.p.and_then(|p| p.step(k))
    }

    fn at(&self, id: &str) -> Option<String> {
        seat(self.stages, &self.mains, id)
    }

    fn counts(&self, pick: Counts, id: &str) -> Option<u64> {
        self.p.and_then(pick).and_then(|c| c.get(id)).copied()
    }

    fn listed(&self) -> Option<&Queue> {
        self.queue.filter(|q| q.list_read())
    }

    /// What the newest pass held by cause, from the flow verdict; none when it was not read.
    fn held_by(&self) -> &[Held] {
        self.queue
            .and_then(|q| q.verdict.as_ref())
            .map_or(&[], |v| &v.held_by)
    }

    fn node(&self, st: &StateDef, is_first: bool) -> Node {
        let s = self.step(&st.id);
        let (count, to, table) = self.sourced(&st.id);
        // The loops that bring work back into this state, for its arrivals.
        let feeds = |m: &&MoveDef| {
            m.to.as_ref()
                .is_some_and(|t| t.iter().any(|t| self.at(t).as_deref() == Some(&st.id)))
        };
        let loops_in: Vec<(String, Option<u64>)> = (self.stages.loops.iter().filter(feeds))
            .map(|m| (m.label(), self.counts(loop_counts, &m.id)))
            .collect();
        let (problems_n, problems) = problems(s);
        let stop = s.filter(|s| stopped(s)).map(stop_text);
        let calm = stop.is_some()
            && crate::chain::leaving(self.stages, &st.id).is_some_and(|a| self.stages.calm(a));
        Node {
            key: st.id.clone(),
            label: Shown::name(&st.label),
            count,
            subs: vec![],
            hot: s.is_some_and(past_bound),
            stopped: stop.is_some() && !calm,
            calm,
            to,
            table,
            stop: stop.map(|s| Shown::note(&s)),
            question: st.question.as_deref().map(Shown::note),
            facts: state_facts(
                &st.id,
                is_first,
                s,
                self.listed(),
                self.board.agents.as_ref(),
                &loops_in,
                self.now,
            ),
            problems_n,
            problems,
            moves: vec![],
            said: vec![],
        }
    }

    /// A state's sublines: past bound (and the growth while it grows), then its own part; up
    /// next adds the top 3 causes the newest pass held its work by (`hold 9`), on a PR its
    /// top 3 land failures by cause and its oldest PR, linked.
    fn subs(&self, n: &mut Node) {
        if n.hot {
            let grew = (self.step(&n.key))
                .and_then(|s| Some(s.in_24h?.saturating_sub(s.out_24h?)))
                .filter(|g| *g > 0);
            let text = match grew {
                Some(g) => format!("past bound, +{g} in 24h"),
                None => "past bound".to_string(),
            };
            n.subs.push(Sub::note(&text, true));
        }
        if let Some(s) = self.step("review").filter(|_| n.key == "review") {
            n.subs.extend(land_failed_subs(s));
        }
        if let Some(b) = self.board.agents.as_ref().filter(|_| n.key == "backlog") {
            n.subs.push(match &b.sorted {
                Some(s) => Sub::note(&format!("{} ready", s.ready), false),
                None => Sub::note("? ready", true),
            });
        }
        let Some(q) = self.listed() else { return };
        let at_time = chrono::DateTime::from_timestamp(self.now, 0).unwrap_or_default();
        if n.key == "review" {
            n.subs.extend(oldest_pr(q, at_time));
        }
        let part = match n.key.as_str() {
            "queued" => q.queued_counts().map(|c| (c.held as u64, "held", false)),
            "running" => Some((q.stuck_running(at_time) as u64, "stuck", true)),
            _ => None,
        };
        if let Some((c, word, hot)) = part.filter(|(c, ..)| *c > 0) {
            let text = format!("{c} {word}");
            n.subs.push(Sub::note(&text, hot));
        }
        if n.key == "queued" {
            for h in self.held_by().iter().take(CAUSE_SUBS) {
                n.subs
                    .push(Sub::note(&held_words(std::slice::from_ref(h), 1), false));
            }
        }
    }

    /// A state with no chip is a part of the state it is said under: its count is a subline
    /// there, and its problems are that state's.
    fn fold_parts(&self, nodes: &mut [Node]) {
        let not_main = |s: &&StateDef| !self.mains.iter().any(|m| m.id == s.id);
        for st in self.stages.states.iter().filter(not_main) {
            let Some(n) = self
                .at(&st.id)
                .and_then(|k| nodes.iter_mut().find(|n| n.key == k))
            else {
                continue;
            };
            let s = self.step(&st.id);
            let (count, to, _) = self.sourced(&st.id);
            let hot = s.is_some_and(past_bound);
            if let Some(c) = count.filter(|c| c != "0") {
                let text = format!("{c} {}", st.label);
                n.subs.push(Sub {
                    to,
                    ..Sub::note(&text, hot)
                });
            }
            let (pn, pr) = problems(s);
            n.problems_n += pn;
            n.problems.extend(pr);
        }
    }

    /// Where work piles up (ar-10157): the most items the newest pass held on one cause, on up
    /// next, or the in-flight step past its bound whose 24h out fell furthest below its in, so a
    /// day's ordinary growth is no pile; whichever is more items, a tie to the held cause, which
    /// names its gate. Its owner is the `owner` of the arrow that drains the state (the pipeline).
    /// Amber, under a hold or a stop. None when no pass held an item and no step past its bound
    /// let out less than came in.
    /// `Bottleneck: up next, 9 held: hold. Owner: fleet-dispatch run, kick, start.`
    /// `Bottleneck: on a PR, 24h in 20, out 2: land failed, checks: fast tier (19). Owner: agent-land.`
    fn pile_rank(&self, links: &[Link]) -> Option<Head> {
        let owner = |k: &str| {
            let at = self.at(k).unwrap_or_else(|| k.to_string());
            (links.iter().find(|l| l.from == at)).map(|l| l.owner.as_str())
        };
        // The first of the most wins, so flow order (and the pass's own order) breaks a tie.
        let held = self.held_by();
        let top = (held.iter().filter(|h| h.n > 0)).reduce(|a, b| if b.n > a.n { b } else { a });
        let gap = (strip::IN_FLIGHT.iter())
            .filter_map(|k| {
                let s = self.step(k)?;
                let (i, o) = (s.in_24h?, s.out_24h?);
                Some((*k, s, i, o, i.saturating_sub(o)))
            })
            .filter(|c| c.4 > 0 && past_bound(c.1))
            .reduce(|a, b| if b.4 > a.4 { b } else { a });
        let (text, key) = match (gap, top) {
            (Some((k, s, i, o, g)), t) if t.is_none_or(|h| g > h.n) => {
                let parts = format!("{}, 24h in {i}, out {o}", state_word(self.stages, k));
                (bottleneck(&parts, first_reason(s), owner(k)), k)
            }
            (_, Some(h)) => {
                let parts = format!("{}, {} held", state_word(self.stages, "queued"), h.n);
                let cause = Some(h.cause.full().to_string());
                (bottleneck(&parts, cause, owner("queued")), "queued")
            }
            _ => return None,
        };
        Some(head(text, Level::Warn, key))
    }

    /// Each loop and exit on the state it leaves; one that names no state it leaves is not drawn,
    /// and the words returned name it.
    fn seat_moves(&self, nodes: &mut [Node]) -> Option<String> {
        let mut unseated = vec![];
        let kinds = [
            ("loop", &self.stages.loops, loop_counts as Counts),
            ("exit", &self.stages.exits, exit_counts),
        ];
        for (kind, defs, pick) in kinds {
            for m in defs {
                let Some(k) = m.from.first().and_then(|f| self.at(f)) else {
                    unseated.push(m.id.as_str());
                    continue;
                };
                let Some(n) = nodes.iter_mut().find(|n| n.key == k) else {
                    continue;
                };
                n.moves.push(Move {
                    id: m.id.clone(),
                    kind,
                    label: Shown::name(&m.label()),
                    count: self.counts(pick, &m.id),
                    path: move_path(self.stages, m),
                    to: m
                        .to
                        .as_ref()
                        .and_then(|t| t.first())
                        .and_then(|t| self.at(t)),
                    switch: m.governed_by.clone(),
                    held: m
                        .governed_by
                        .as_deref()
                        .is_some_and(|g| self.stages.stop(g).is_some()),
                });
            }
        }
        (!unseated.is_empty()).then(|| format!("no from in the pipeline: {}", unseated.join(", ")))
    }

    /// A link per stage: held while its hold stands, paused while a gate stopped its last pass.
    fn link(&self, r: &crate::stage_switch::Switch, gate: Option<&String>) -> Link {
        let s = self.step(&r.stage);
        let hold = self.stages.stop(&r.stage);
        let paused = if hold.is_some() {
            None
        } else if r.stage == GATED && gate.is_some() {
            gate.cloned()
        } else {
            s.filter(|s| stopped(s)).map(stop_text)
        };
        let state = match (&hold, &paused) {
            (Some(_), _) => LinkState::Held,
            (None, Some(_)) => LinkState::Paused,
            _ => LinkState::On,
        };
        let from = match self.stages.states.iter().any(|s| s.id == r.from) {
            true => self.at(&r.from).unwrap_or_else(|| r.from.clone()),
            false => r.from.clone(),
        };
        let switch = match (&self.stages.error, &r.held, state) {
            _ if r.resource.is_empty() => Toggle::None,
            (Some(_), _, _) => Toggle::None,
            (None, Some(h), _) if h.can_release => Toggle::Release,
            (None, Some(_), _) => Toggle::Locked,
            _ => Toggle::Hold,
        };
        let (problems_n, problems) = problems(s);
        Link {
            key: r.stage.clone(),
            label: Shown::name(&r.stage),
            from,
            to: self.at(&r.to).unwrap_or_else(|| r.to.clone()),
            path: r.path.clone(),
            owner: r.owner.clone(),
            passes: r.passes.clone(),
            count: s.and_then(|s| s.moves_24h),
            state,
            resource: r.resource.clone(),
            switch,
            stop: hold.or(paused).map(|s| Shown::note(&s)),
            calm: self.stages.calm(&r.stage),
            held: r.held.clone(),
            hot: s.is_some_and(past_bound),
            question: r.question.clone(),
            facts: link_facts(&r.stage, s, self.step("review"), self.held_by()),
            problems_n,
            problems,
            said: vec![],
        }
    }

    /// Each verdict line under the node or link it names; the gate's own Paused line is the
    /// paused link's stop already, so it is not said twice. Returns the lines that name neither.
    fn seat_said(&self, nodes: &mut [Node], links: &mut [Link], gate: Option<&str>) -> Vec<Said> {
        let mut unplaced = vec![];
        let gate = gate.map(|g| Shown::note(&format!("Paused: {g}")));
        let (Some(q), Some(v)) = (self.queue, self.queue.and_then(|q| q.verdict.as_ref())) else {
            return unplaced;
        };
        for l in v.lines(|| crate::bar::ready(q, self.now)) {
            let said = Said {
                line: Shown::note_kept(&l.said()),
                tone: Level::from(l.level),
                to: l.to,
                run: l.run,
            };
            if let Some(k) = links.iter_mut().find(|k| k.key == l.node) {
                let gate_line = k.state == LinkState::Paused && gate.as_ref() == Some(&l.text);
                if !gate_line {
                    k.said.push(said);
                }
                continue;
            }
            // Only a state the registry has is seated; a name it lacks is still said, unplaced.
            let known = self.stages.states.iter().any(|s| s.id == l.node);
            let seated = known.then(|| self.at(l.node)).flatten();
            match seated.and_then(|k| nodes.iter_mut().find(|n| n.key == k)) {
                Some(n) => n.said.push(said),
                None if l.level != crate::home::Level::Ok => unplaced.push(said),
                None => {}
            }
        }
        unplaced
    }
}

/// Each state's registry actions (pipeline `actions`), by state id; a state with none is left out.
fn state_actions(stages: &Stages) -> BTreeMap<String, Vec<String>> {
    (stages.states.iter())
        .filter(|s| !s.actions.is_empty())
        .map(|s| (s.id.clone(), s.actions.clone()))
        .collect()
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

    /// The rail from the live queue, the snapshot's read (None until it answers), the board
    /// feed's two counts ([`Board::of`] over the caller's feed read), the stage registry with its
    /// holds.
    pub fn build(
        queue: Option<&Queue>,
        read: Option<&Result<Option<Pipeline>, String>>,
        board: Board,
        stages: &Stages,
        now: i64,
    ) -> Rail {
        Rail::build_counted(queue, read, board, stages, now, None)
    }

    /// [`Rail::build`] with each queue state's count taken from `counts` (agent-web passes
    /// `tasks::stage_counts` over the list its Flow tables read); a queue state `counts` lacks
    /// has none. Done, the inbox and the backlog ignore `counts` and keep their sourced figure
    /// (`tasks::SOURCED`).
    pub fn build_counted(
        queue: Option<&Queue>,
        read: Option<&Result<Option<Pipeline>, String>>,
        board: Board,
        stages: &Stages,
        now: i64,
        counts: Option<&BTreeMap<String, u64>>,
    ) -> Rail {
        let p = read.and_then(|r| r.as_ref().ok()).and_then(|o| o.as_ref());
        let cx = Ctx {
            queue,
            p,
            board,
            stages,
            mains: mains(stages),
            now,
            counts,
        };
        let mut nodes: Vec<Node> = (cx.mains.iter().enumerate())
            .map(|(i, st)| cx.node(st, i == 0))
            .collect();
        nodes.iter_mut().for_each(|n| cx.subs(n));
        cx.fold_parts(&mut nodes);
        let unseated = cx.seat_moves(&mut nodes);
        let gate = queue
            .and_then(|q| q.verdict.as_ref())
            .and_then(|v| v.paused.as_ref().map(|p| p.full().to_string()));
        let mut links: Vec<Link> = stages
            .rows
            .iter()
            .map(|r| cx.link(r, gate.as_ref()))
            .collect();
        let unplaced = cx.seat_said(&mut nodes, &mut links, gate.as_deref());
        let has_moves = !(stages.loops.is_empty() && stages.exits.is_empty());
        let head = worst(&nodes, &links, cx.pile_rank(&links));
        let open = open_key(head.as_ref(), &nodes, &links);
        let mut rail = Rail {
            nodes,
            links,
            unplaced,
            moves_note: moves_note(p, has_moves),
            head,
            open_key: open,
            as_of: p.and_then(|p| p.as_of_label()),
            age: p.and_then(|p| p.as_of).map(|t| snapshot_age(now - t)),
            stale: p.is_some_and(|p| p.as_of.is_none_or(|t| now - t > STALE_SECS)),
            reading: read.is_none(),
            error: read.and_then(|r| r.as_ref().err()).map(|e| Shown::note(e)),
            absent: matches!(read, Some(Ok(None))),
            stages_error: stages_error(stages, unseated),
            actions: state_actions(stages),
            ..Rail::default()
        };
        rail.order = rail.walk().iter().map(|e| e.key().to_string()).collect();
        rail
    }
}

#[cfg(test)]
mod action_tests;
#[cfg(test)]
mod age_tests;
pub mod figures;
pub mod lanes;
mod strip;
pub use strip::{stats, StageRow};
#[cfg(test)]
pub(crate) mod tests;
#[cfg(test)]
mod work_tests;
