//! The flow strip: where work sits between a captured thought and a landed PR, as one row of
//! chips (`inbox | intake | agent backlog | promote | up next | dispatch | running | on a PR | waiting | land | done today | drain`).
//! The chips are the stage registry's (`stage_switch::Stages`): a chip per state in its order and
//! words, and a chip per stage just before the state it moves work to, which reads stopped while its
//! hold stands (plan lib-caller-sh-69-caller-hand-breezy-prism P4). Only the drain is the strip's own.
//! The Flow tab (the Queue tab until plan expressive-conjuring-twilight P4) leads with it as a `Rail`, and Home's
//! Queue card takes its bottleneck (`cards::queue`), from this one builder, so the hub TUI and agent-web cannot
//! word or count it differently.
//!
//! Where each number comes from: the queue's own chips (up next, running, on a PR, waiting) are the live
//! queue, the count of the state (the Home and waybar number), so the section under running or on a PR can hold fewer: its stuck rows sit under Stuck (done is the items shipped since local midnight, `Queue::done_today`,
//! and its chip opens Log, which owns finished work); inbox and agent backlog are fleet-bench's
//! snapshot (`pipeline`), the only owner of those two; the drain is
//! agent-queue's `stats.recent`; a stage's count is the snapshot's stage of that id (promote, dispatch),
//! the same registry ids as the chips. A number
//! its source did not give reads `-`, never 0. A step past its bound is amber (`hot`); a held stage, and
//! a step the snapshot calls stopped, is red; the snapshot's headline names the worst one.
//!
//! The Flow tab leads with the same chips as a `Rail`: one point per step with its score, why it
//! is stuck, what clears it and what went wrong there, and under it a line of the loops back up the
//! line and a line of the exits out of it, each counted over 24h by the snapshot, from this one
//! builder for both surfaces.

use serde::Serialize;
use std::collections::BTreeMap;

use crate::pipeline::{Pipeline, Problem, Step};
use crate::queue::{Queue, Recent, Section, State};
use crate::stage_switch::Stages;
use agent_core::stages::MoveDef;

/// The tab a chip opens, as a tab or `tab/inner` (`projects/all`, the agent backlog chip's Board),
/// and the state chip it filters to (`""` for none: the Queue's on the hub TUI, Board's `agents`
/// on agent-web) and the section agent-web opens it at (`queue::Section::id`, `""` for none).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Target {
    pub tab: &'static str,
    pub state: &'static str,
    pub section: &'static str,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Chip {
    /// The registry's id of the state or stage (`drain` for the drain).
    pub key: String,
    pub label: String,
    /// The number as worded (`27`, `6h +41/-52 shrinking`); None reads `-`.
    pub value: Option<String>,
    /// The step is past its age bound.
    pub hot: bool,
    /// Where a click goes; None for a count with no view of its own.
    pub to: Option<Target>,
    /// A stage (an arrow between two states), not a state.
    pub stage: bool,
    /// Why the stage cannot run now: its hold, or that its switch cannot be read.
    pub stop: Option<String>,
}

impl Chip {
    pub fn text(&self) -> String {
        format!("{} {}", self.label, self.value.as_deref().unwrap_or("-"))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Strip {
    pub chips: Vec<Chip>,
    /// `Bottleneck: waiting, age p90 9h (225% of 4h): ...`, the snapshot's headline.
    pub headline: Option<String>,
    /// When fleet-bench last wrote the snapshot the inbox and agent backlog chips read.
    pub as_of: Option<String>,
    /// Why the snapshot could not be read, if it could not.
    pub error: Option<String>,
    /// The read answered but fleet-bench has written no snapshot, so inbox and agent backlog are `-`.
    pub absent: bool,
}

/// The tab the chips open: the Flow tab, whose sections hold the queue's items.
const QUEUE: &str = "flow";
const PROMOTE: &str = "promote";

fn chip(key: &str, label: &str, value: Option<String>, to: Option<Target>) -> Chip {
    Chip {
        key: key.into(),
        label: label.into(),
        value,
        hot: false,
        to,
        stage: false,
        stop: None,
    }
}

fn queue_to(state: &'static str) -> Option<Target> {
    Some(Target {
        tab: QUEUE,
        state,
        section: Section::of_chip(state).map_or("", Section::id),
    })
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

/// A state's live count and the view it opens, by its registry id. inbox and agent backlog wait for
/// the snapshot (`set_pipeline`); a state this strip has no source for reads `-` and opens nothing.
fn state_chip(id: &str, label: &str, queue: Option<&Queue>, now: i64) -> Chip {
    let n = |s: State| {
        queue
            .filter(|q| q.list_read())
            .map(|q| q.count(s).to_string())
    };
    let (value, to) = match id {
        // Agent rows no item has picked up yet: a slice of Board, not Board's count, on
        // its `agents` chip (Board opens on `mine`).
        "backlog" => (
            None,
            Some(Target {
                tab: "projects/all",
                state: "agents",
                section: "",
            }),
        ),
        // Every queued item can start: work with a gate is a board row.
        "queued" => (n(State::Queued), queue_to("ready")),
        "running" => (n(State::Running), queue_to("running")),
        "review" => (n(State::Review), queue_to("on a PR")),
        // What waits on the human is Home's Needs you, the one place that lists and answers it
        // (dashboards rule 2): the box keeps the queue's count and opens Home.
        "waiting" => (
            n(State::Waiting),
            Some(Target {
                tab: "home",
                state: "",
                section: "",
            }),
        ),
        // Finished work is Log's, not a section of the Queue tab. The count is the items shipped
        // since local midnight (`Queue::done_today`), the one done everywhere, never the runs
        // agent-queue's rolling `done_24h` counts.
        "done" => (
            queue
                .and_then(|q| q.done_today(now))
                .map(|d| d.shipped.to_string()),
            Some(Target {
                tab: "log",
                state: "",
                section: "",
            }),
        ),
        _ => (None, None),
    };
    chip(id, label, value, to)
}

impl Strip {
    /// The strip from the registry and the queue; inbox, agent backlog and the stages' counts wait for
    /// `set_pipeline`. With no queue read the queue chips read `-`.
    pub fn build(queue: Option<&Queue>, stages: &Stages, now: i64) -> Strip {
        let recent = queue
            .and_then(|q| q.stats.as_ref())
            .and_then(|s| s.recent.as_ref());
        let mut chips = vec![];
        for st in &stages.states {
            for sw in stages.rows.iter().filter(|r| r.to == st.id) {
                let mut c = chip(&sw.stage, &sw.stage, None, None);
                // Queue to session: the count is what dispatch could start now.
                if sw.stage == "dispatch" {
                    c.to = queue_to("");
                }
                c.stage = true;
                c.stop = stages.stop(&sw.stage);
                chips.push(c);
            }
            chips.push(state_chip(&st.id, &st.label, queue, now));
        }
        chips.push(chip("drain", "drain", recent.map(drain), queue_to("")));
        Strip {
            chips,
            ..Strip::default()
        }
    }

    /// The snapshot's read: the counts of the steps only it knows (inbox, agent backlog, promote,
    /// dispatch), the amber and red steps, the headline and the stamp. No snapshot or a failed read
    /// leaves those chips `-`; the failure is kept.
    pub fn set_pipeline(&mut self, read: &Result<Option<Pipeline>, String>) {
        let p = match read {
            Ok(Some(p)) => p,
            Ok(None) => {
                self.absent = true;
                return;
            }
            Err(e) => {
                self.error = Some(e.clone());
                return;
            }
        };
        for c in &mut self.chips {
            let step = step_of(Some(p), &c.key);
            if c.stage || matches!(c.key.as_str(), "inbox" | "backlog") {
                c.value = step.and_then(|s| s.wip).map(|n| n.to_string());
            }
            c.hot = step.is_some_and(|s| past_bound(s) || stopped(s));
        }
        // The step in the strip's own words: the record's `queued` is the up next chip.
        let chips = &self.chips;
        self.headline = p.headline_line(|step| {
            chips
                .iter()
                .find(|c| c.key == step)
                .map_or(step.to_string(), |c| c.label.clone())
        });
        self.as_of = p.as_of_label();
    }

    /// `inbox 4 | agent backlog 312 | up next 27 | ...`, the plain words of the chips.
    pub fn line(&self) -> String {
        self.chips
            .iter()
            .map(Chip::text)
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

/// A pipeline step in the strip's own words, the registry's: the record's `queued` is "up next" and
/// `waiting` "waiting". With no registry the step's own name.
pub fn step_label(step: &str) -> String {
    crate::stage_switch::registry().map_or(step.to_string(), |r| r.label(step).to_string())
}

/// The step's score is 1 or more: past its bound.
fn past_bound(s: &Step) -> bool {
    s.score.is_some_and(|x| x >= 1.0)
}

/// The snapshot calls the step stopped: nothing can leave it (dispatch, while a hold stands).
fn stopped(s: &Step) -> bool {
    s.verdict.as_deref() == Some("stopped")
}

fn step_of<'a>(p: Option<&'a Pipeline>, key: &str) -> Option<&'a Step> {
    p?.step(key)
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

/// One point on the line.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Node {
    /// The registry id; a loop's is `loop:<id>` and an exit's `exit:<id>`, so no two entries share one.
    pub key: String,
    /// `state`, `arrow`, `loop` or `exit`.
    pub kind: &'static str,
    pub label: String,
    /// The live count; None reads `-`.
    pub count: Option<String>,
    /// `p90 2.8d`, `ok` for an empty step, `shipped today` on done.
    pub sub: String,
    /// Past its age bound: amber.
    pub hot: bool,
    /// Nothing can leave it right now: red.
    pub stopped: bool,
    pub to: Option<Target>,
    /// Why nothing can leave it.
    pub stop: Option<String>,
    /// The detail lines: counts against the bound, then the drain on up next.
    pub facts: Vec<String>,
    pub problems_n: usize,
    /// The newest problems, newest first.
    pub problems: Vec<Trouble>,
    /// The step with the most problems, when it is another one.
    pub elsewhere: Option<String>,
    /// The flow verdict's lines about this node (`queue_verdict`), each with its Do: what the Flow
    /// tab draws under the node, where the Queue tab's banners used to be.
    pub said: Vec<Said>,
}

/// One line of the flow verdict as a surface draws it: a sentence with its Do, its tone, the page
/// that shows its cause and the runner whose Run now answers it (`queue_verdict::Line`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Said {
    pub line: String,
    pub tone: crate::vocab::Level,
    pub to: String,
    pub run: &'static str,
}

/// The line: every step but the drain, which rides in up next's detail.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Rail {
    pub nodes: Vec<Node>,
    /// The moves back up the line, one per registry loop in its order; the count is its 24h moves.
    pub loops: Vec<Node>,
    /// The ways out of the line, one per registry exit in its order.
    pub exits: Vec<Node>,
    /// The verdict lines that name no node: the verdict could not be read. Nothing wrong says nothing.
    pub unplaced: Vec<Said>,
    /// Why the loops' and exits' counts read `-`: the snapshot has none, or could not count them.
    pub moves_note: Option<String>,
    /// The node that starts open: the one the headline names, else the one with the most problems.
    pub worst: usize,
    /// The snapshot's worst step and why, in the rail's words; None while no step is stopped or past
    /// its bound.
    pub headline: Option<String>,
    pub as_of: Option<String>,
    /// The snapshot is past `STALE_SECS` old, or says nothing of its age.
    pub stale: bool,
    /// The snapshot has not been read yet.
    pub reading: bool,
    pub error: Option<String>,
    pub absent: bool,
    /// Why the stage registry or the holds could not be read.
    pub stages_error: Option<String>,
}

/// What each step's `why` counts, named once for the line that lists it.
fn why_head(key: &str) -> &'static str {
    match key {
        "inbox" => "Intake, 24h",
        "backlog" => "Not picked",
        PROMOTE => "Held, 24h",
        "queued" => "Holds",
        "dispatch" => "Passes, last hour",
        "running" => "Ended, 24h",
        "review" => "Land failures, 24h",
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

/// What a stage with no age scored: promote's held rows, dispatch's hold, each against its bound.
fn measure_fact(key: &str, s: &Step) -> Option<String> {
    let (m, b) = (s.measure?, s.measure_bound?);
    let dur = |x: f64| agent_core::fmt::age_min(x);
    match key {
        PROMOTE => Some(format!("{m} rows held in 24h, bound {b}")),
        "dispatch" if m <= 0.0 => Some(format!("not held, starved after {}", dur(b))),
        "dispatch" => Some(format!(
            "main lane held {}, starved after {}",
            dur(m),
            dur(b)
        )),
        _ => None,
    }
}

/// What a step's open node says: the counts line, then the measure, the gate, why and what clears it.
fn step_facts(c: &Chip, s: Option<&Step>, drain: Option<&str>) -> Vec<String> {
    let mut line: Vec<String> = vec![];
    if c.key != "done" {
        line.extend(c.value.as_ref().map(|n| format!("{n} items")));
    }
    if let Some(s) = s {
        line.extend(
            s.age_p90_min
                .map(|m| format!("p90 {}", agent_core::fmt::age_min(m))),
        );
        line.extend(
            s.oldest_min
                .map(|m| format!("oldest {}", agent_core::fmt::age_min(m))),
        );
        if let (Some(b), Some(r)) = (s.bound, s.ratio) {
            line.push(format!("bound {} ({r:.1}x)", agent_core::fmt::age_min(b)));
        }
        if let (Some(i), Some(o)) = (s.in_24h, s.out_24h) {
            line.push(format!("24h +{i}/-{o}"));
        }
    }
    let mut facts = vec![];
    if !line.is_empty() {
        facts.push(line.join(", "));
    }
    if let Some(s) = s {
        facts.extend(measure_fact(&c.key, s));
        // The gate that binds the main lane now; a stopped step says it as its stop line.
        if !stopped(s) {
            facts.extend(s.held.as_ref().map(|h| format!("Gate: {h}")));
        }
        facts.extend(why_line(&c.key, s));
        facts.extend(s.clears.clone());
    }
    if c.key == "queued" {
        facts.extend(drain.map(|d| format!("drain {d}")));
    }
    facts
}

fn node(c: &Chip, s: Option<&Step>, drain: Option<&str>) -> Node {
    let count = c.value.clone();
    let score = s.and_then(|s| s.score);
    let sub = match (c.key.as_str(), score) {
        ("done", _) => "shipped today".to_string(),
        (_, Some(x)) => format!("{}%", (x * 100.0).round()),
        _ => "-".to_string(),
    };
    let facts = step_facts(c, s, drain);
    let kind = if c.stage { "arrow" } else { "state" };
    // A held stage says its hold; a step the snapshot calls stopped says why, in the whole text the gate gave.
    let stop = c.stop.clone().or_else(|| {
        s.filter(|s| stopped(s))
            .map(|s| s.held.clone().unwrap_or_else(|| "stopped".to_string()))
    });
    Node {
        key: c.key.clone(),
        kind,
        label: c.label.clone(),
        count,
        sub,
        hot: s.is_some_and(past_bound),
        stopped: stop.is_some(),
        to: c.to,
        stop,
        facts,
        problems_n: s.and_then(|s| s.problems_n).unwrap_or(0),
        problems: s.map_or(vec![], |s| s.problems.iter().map(Trouble::from).collect()),
        elsewhere: None,
        said: vec![],
    }
}

/// A state's sub-count (`12 ready` under queued, `3 stuck` under running): said after its age, and
/// as the first detail line. None, or a part of none, says nothing; the count above it is whole.
fn part(n: &mut Node, count: Option<u64>, word: &str) {
    let Some(c) = count.filter(|c| *c > 0 || word == "ready") else {
        return;
    };
    let said = format!("{c} {word}");
    n.sub = format!("{} {said}", n.sub);
    n.facts.insert(n.facts.len().min(1), said);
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

/// The step the snapshot's headline names; else a stopped step, the furthest past its bound, the
/// one with the most problems, the first. The snapshot names none only when it predates the
/// headline, and the fallback keeps a red step from starting shut.
fn worst_of(nodes: &[Node], p: Option<&Pipeline>) -> usize {
    let named = p
        .and_then(|p| p.headline.as_ref())
        .and_then(|h| nodes.iter().position(|n| n.key == h.step));
    let score = |n: &Node| step_of(p, &n.key).and_then(|s| s.score).unwrap_or(0.0);
    named
        .or_else(|| nodes.iter().position(|n| n.stopped))
        .or_else(|| {
            let past = nodes.iter().enumerate().filter(|(_, n)| n.hot);
            past.max_by(|a, b| score(a.1).total_cmp(&score(b.1)))
                .map(|(i, _)| i)
        })
        .or_else(|| {
            let some = nodes.iter().enumerate().filter(|(_, n)| n.problems_n > 0);
            some.max_by_key(|(_, n)| n.problems_n).map(|(i, _)| i)
        })
        .unwrap_or(0)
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

/// One loop or exit as a node: its count is the snapshot's 24h moves, `-` while it has none.
fn lane(kind: &'static str, m: &MoveDef, n: Option<u64>, stages: &Stages) -> Node {
    let mut facts = vec![move_path(stages, m)];
    if !m.owner.is_empty() {
        facts.push(format!("owner: {}", m.owner));
    }
    facts.push(match n {
        Some(n) => format!("24h: {n}"),
        None => "24h: not counted".to_string(),
    });
    if let Some(c) = m.causes.as_ref().filter(|c| !c.is_empty()) {
        facts.push(format!("causes: {}", c.join(", ")));
    }
    Node {
        key: format!("{kind}:{}", m.id),
        kind,
        label: m.label(),
        count: n.map(|n| n.to_string()),
        sub: "24h".to_string(),
        hot: false,
        stopped: false,
        to: None,
        stop: None,
        facts,
        problems_n: 0,
        problems: vec![],
        elsewhere: None,
        said: vec![],
    }
}

/// The lines under the rail: each registry loop or exit with its count from `counts`, in the
/// registry's order; a snapshot with no counts leaves every one `-`.
fn lanes(
    kind: &'static str,
    defs: &[MoveDef],
    counts: Option<&BTreeMap<String, u64>>,
    stages: &Stages,
) -> Vec<Node> {
    defs.iter()
        .map(|m| lane(kind, m, counts.and_then(|c| c.get(&m.id)).copied(), stages))
        .collect()
}

/// An arrow counts the moves it made in 24h, not the rows its step holds, and says who runs it and
/// whether its switch is open (the path, owner and switch lead its detail).
fn arrow_moves(n: &mut Node, moves: Option<u64>, stages: &Stages) {
    n.count = moves.map(|m| format!("{m}/24h"));
    let Some(row) = stages.rows.iter().find(|r| r.stage == n.key) else {
        return;
    };
    let switch = match (&n.stop, moves) {
        (Some(_), _) => "switch: stopped".to_string(),
        (None, Some(m)) => format!("switch: open, 24h: {m} moves"),
        (None, None) => "switch: open, 24h: not counted".to_string(),
    };
    n.facts.splice(
        0..0,
        [format!("{}, owner: {}", row.path, row.owner), switch],
    );
}

/// The note under the loops and exits when the snapshot could not count one of them.
fn moves_note(p: Option<&Pipeline>, has_lines: bool) -> Option<String> {
    p.filter(|p| (p.loops.is_none() || p.exits.is_none()) && has_lines)?;
    Some(
        "loops and exits: the snapshot has no counts for them (fleet-bench has not counted them, or could not read the ledger)"
            .to_string(),
    )
}

/// The loops and exits lines, from the registry's order and the snapshot's counts.
fn move_lanes(p: Option<&Pipeline>, stages: &Stages) -> (Vec<Node>, Vec<Node>) {
    let counts = |pick: fn(&Pipeline) -> Option<&BTreeMap<String, u64>>| p.and_then(pick);
    (
        lanes("loop", &stages.loops, counts(|p| p.loops.as_ref()), stages),
        lanes("exit", &stages.exits, counts(|p| p.exits.as_ref()), stages),
    )
}

/// The live queue's facts on the nodes: why each waiting or review item waits, queued's ready part,
/// running's stuck part. The count is every item in the state; ready and stuck are its parts.
fn queue_facts(nodes: &mut [Node], q: &Queue, now: i64) {
    let at = chrono::DateTime::from_timestamp(now, 0).unwrap_or_default();
    for n in nodes.iter_mut() {
        match n.key.as_str() {
            "waiting" => n.facts.extend(why(q, State::Waiting, "Why waiting")),
            "review" => n.facts.extend(why(q, State::Review, "Why on a PR")),
            "done" => {
                if let Some(d) = q.done_today(now) {
                    let noun = if d.checks == 1 { "check" } else { "checks" };
                    n.facts
                        .push(format!("{} {noun} closed with no merge", d.checks));
                }
            }
            "queued" => part(n, q.queued_counts().ready, "ready"),
            "running" => part(n, Some(q.stuck_running(at) as u64), "stuck"),
            _ => {}
        }
    }
}

/// Seat each verdict line under the node it names; a wrong one that names none is returned, for the
/// rail to say about itself. A line that is fine and names no node says nothing.
fn seat_verdict(nodes: &mut [Node], q: &Queue, now: i64) -> Vec<Said> {
    let mut unplaced = vec![];
    let Some(v) = q.verdict.as_ref() else {
        return unplaced;
    };
    for l in v.lines(|| crate::bar::ready(q, now)) {
        let said = Said {
            line: l.said(),
            tone: crate::vocab::Level::from(l.level),
            to: l.to,
            run: l.run,
        };
        match nodes.iter_mut().find(|n| n.key == l.node) {
            Some(n) => n.said.push(said),
            None if l.level != crate::home::Level::Ok => unplaced.push(said),
            None => {}
        }
    }
    unplaced
}

impl Rail {
    /// Every entry the line can open: the steps, then the loops, then the exits.
    pub fn all(&self) -> impl Iterator<Item = &Node> {
        self.nodes
            .iter()
            .chain(self.loops.iter())
            .chain(self.exits.iter())
    }

    /// The line from the live queue and the snapshot's read; `read` is None until it answers.
    pub fn build(
        queue: Option<&Queue>,
        read: Option<&Result<Option<Pipeline>, String>>,
        stages: &Stages,
        now: i64,
    ) -> Rail {
        let mut strip = Strip::build(queue, stages, now);
        if let Some(r) = read {
            strip.set_pipeline(r);
        }
        let p = read.and_then(|r| r.as_ref().ok()).and_then(|o| o.as_ref());
        let drain = strip.chips.iter().find(|c| c.key == "drain");
        let drain = drain.and_then(|c| c.value.as_deref());
        let mut nodes: Vec<Node> = strip
            .chips
            .iter()
            .filter(|c| c.key != "drain")
            .map(|c| node(c, step_of(p, &c.key), drain))
            .collect();
        if let Some(q) = queue.filter(|q| q.list_read()) {
            queue_facts(&mut nodes, q, now);
        }
        let unplaced = queue.map_or(vec![], |q| seat_verdict(&mut nodes, q, now));
        for n in nodes.iter_mut().filter(|n| n.kind == "arrow") {
            arrow_moves(n, step_of(p, &n.key).and_then(|s| s.moves_24h), stages);
        }
        let (loops, exits) = move_lanes(p, stages);
        let moves_note = moves_note(p, !(loops.is_empty() && exits.is_empty()));
        let most = nodes
            .iter()
            .filter(|n| n.problems_n > 0)
            .max_by_key(|n| n.problems_n)
            .map(|n| (n.key.clone(), n.label.clone(), n.problems_n));
        if let Some((key, label, n)) = most {
            for o in nodes.iter_mut().filter(|o| o.key != key) {
                o.elsewhere = Some(format!("Problems at {label}, 24h: {n}"));
            }
        }
        Rail {
            worst: worst_of(&nodes, p),
            nodes,
            loops,
            exits,
            unplaced,
            moves_note,
            headline: strip.headline,
            as_of: strip.as_of,
            stale: p.is_some_and(|p| p.as_of.is_none_or(|t| now - t > STALE_SECS)),
            reading: read.is_none(),
            error: strip.error,
            absent: strip.absent,
            stages_error: stages.error.clone(),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::pipeline::tests::snapshot;
    use crate::pipeline::{Headline, Reason};
    use crate::queue::{Item, Stats, LIST_FAILED};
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

    #[test]
    fn the_strip_is_the_mockup_and_each_chip_opens_its_view() {
        let mut st = Strip::build(Some(&shipped(queue(), 0)), &stages(), 0);
        st.set_pipeline(&Ok(Some(pipe(0.5))));
        assert_eq!(
            st.line(),
            "inbox 4 | intake - | agent backlog 312 | promote 0 | up next 2 | dispatch 21 | running 1 | on a PR 1 | waiting 1 | land - | done today 1 | drain 6h +41/-52 shrinking"
        );
        let to: Vec<_> = st
            .chips
            .iter()
            .map(|c| c.to.map(|t| (t.tab, t.state)))
            .collect();
        assert_eq!(
            to,
            vec![
                None,
                None,
                Some(("projects/all", "agents")),
                None,
                Some(("flow", "ready")),
                Some(("flow", "")),
                Some(("flow", "running")),
                Some(("flow", "on a PR")),
                Some(("home", "")),
                None,
                Some(("log", "")),
                Some(("flow", "")),
            ]
        );
        let at: Vec<_> = st
            .chips
            .iter()
            .filter_map(|c| c.to.map(|t| t.section))
            .collect();
        assert_eq!(at, ["", "next", "", "running", "pr", "", "", ""]);
        assert!(st.chips.iter().all(|c| !c.hot) && st.headline.is_none());
    }

    #[test]
    fn only_the_step_past_its_bound_is_hot_and_the_snapshot_names_it() {
        let mut st = Strip::build(Some(&shipped(queue(), 0)), &stages(), 0);
        st.set_pipeline(&Ok(Some(pipe(2.25))));
        let hot: Vec<_> = st
            .chips
            .iter()
            .filter(|c| c.hot)
            .map(|c| c.key.as_str())
            .collect();
        assert_eq!(
            hot,
            ["waiting"],
            "the record's `waiting` is the waiting chip"
        );
        assert_eq!(
            st.headline.as_deref(),
            Some("Bottleneck: waiting, age p90 9h00m (225% of 4h00m)."),
            "the record's step is named as its chip"
        );
    }

    #[test]
    fn negative_control_nothing_read_is_dash_never_zero() {
        let mut st = Strip::build(None, &stages(), 0);
        assert_eq!(
            st.line(),
            "inbox - | intake - | agent backlog - | promote - | up next - | dispatch - | running - | on a PR - | waiting - | land - | done today - | drain -"
        );
        // No snapshot: the queue's chips stand and inbox and agent backlog stay `-`.
        let mut q = Strip::build(Some(&shipped(queue(), 0)), &stages(), 0);
        q.set_pipeline(&Ok(None));
        assert!(q.absent);
        assert!(q.line().starts_with(
            "inbox - | intake - | agent backlog - | promote - | up next 2 | dispatch -"
        ));
        // A failed read is kept for the surface to show, and is not a zero.
        st.set_pipeline(&Err("no prom".into()));
        assert_eq!(st.error.as_deref(), Some("no prom"));
        assert!(st.chips.iter().all(|c| c.value.is_none() && !c.hot));
        // An agent-queue with no `recent` says so with `-`; up next counts the list itself.
        let mut old = queue();
        old.stats = Some(Stats::default());
        let l = Strip::build(Some(&old), &stages(), 0).line();
        assert!(
            l.contains("up next 2 |") && l.ends_with("done today 0 | drain -"),
            "{l}"
        );
        assert!(!l.contains("queued"), "the strip never says queued: {l}");
    }

    /// The chip keys `pick` keeps, in strip order.
    fn keys(st: &Strip, pick: impl Fn(&Chip) -> bool) -> Vec<String> {
        st.chips
            .iter()
            .filter(|c| pick(c))
            .map(|c| c.key.clone())
            .collect()
    }

    #[test]
    fn a_chip_per_registry_state_and_one_per_stage_before_the_state_it_feeds() {
        let reg = agent_core::stages::fixture();
        let st = Strip::build(Some(&shipped(queue(), 0)), &stages(), 0);
        let states: Vec<_> = reg.states.iter().map(|s| s.id.clone()).collect();
        assert_eq!(
            keys(&st, |c| !c.stage && c.key != "drain"),
            states,
            "in registry order"
        );
        let arrows: Vec<_> = reg.arrows.iter().map(|s| s.id.clone()).collect();
        assert_eq!(keys(&st, |c| c.stage), arrows);
        for sw in &reg.arrows {
            let at = st.chips.iter().position(|c| c.key == sw.id).unwrap();
            assert_eq!(st.chips[at + 1].key, sw.to, "{}", sw.id);
        }
        assert!(st.chips.iter().all(|c| c.stop.is_none()), "nothing is held");
    }

    #[test]
    fn a_held_stage_is_stopped_with_its_hold_and_no_other_is() {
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
        let r = Rail::build(Some(&queue()), None, &held, 0);
        let promote = node_at(&r, "promote");
        assert!(promote.stopped);
        let stop = promote.stop.as_deref().unwrap();
        assert!(stop.contains("agent-hold release promote"), "{stop}");
        // Negative control: nothing else is held, so no other stage is stopped.
        assert_eq!(r.nodes.iter().filter(|n| n.stopped).count(), 1);
        assert_eq!(r.nodes[r.worst].key, "promote", "a held stage starts open");
    }

    #[test]
    fn unread_holds_stop_every_stage_and_an_unread_registry_says_why() {
        let holds = Holds {
            error: Some("denied".into()),
            ..Holds::default()
        };
        let unread = Stages::of(Ok(agent_core::stages::fixture()), &holds);
        let st = Strip::build(None, &unread, 0);
        assert!(st
            .chips
            .iter()
            .filter(|c| c.stage)
            .all(|c| c.stop.is_some()));
        let none = Stages::of(Err("gone".into()), &Holds::default());
        assert_eq!(Strip::build(None, &none, 0).line(), "drain -");
        let r = Rail::build(None, None, &none, 0);
        assert_eq!(r.stages_error.as_deref(), Some("gone"));
    }

    /// The mockup's snapshot: dispatch stopped by the slots gate, up next far past its bound, and
    /// the headline naming dispatch, as fleet-bench writes it.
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
        p.headline = Some(Headline {
            step: "dispatch".into(),
            verdict: "stopped".into(),
            score: Some(1.06),
            text: "dispatch, stopped 1h04m (106% of 1h): slots. Clears when a session ends.".into(),
        });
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

    fn node_at<'a>(r: &'a Rail, key: &str) -> &'a Node {
        r.nodes.iter().find(|n| n.key == key).unwrap()
    }

    #[test]
    fn the_rail_is_the_mockup_a_point_per_step_with_the_drain_folded_into_queued() {
        let now = 1_794_010_893;
        let mut p = stuck();
        p.as_of = Some(now - 60);
        let r = Rail::build(
            Some(&shipped(queue(), now)),
            Some(&Ok(Some(p))),
            &stages(),
            now,
        );
        let keys: Vec<_> = r.nodes.iter().map(|n| n.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "inbox", "intake", "backlog", "promote", "queued", "dispatch", "running", "review",
                "waiting", "land", "done"
            ]
        );
        let q = node_at(&r, "queued");
        assert_eq!((q.count.as_deref(), q.sub.as_str()), (Some("2"), "567%"));
        assert!(!q.stopped, "the stop is dispatch's now");
        assert_eq!(
            q.facts,
            [
                "2 items, p90 2.8d, oldest 3.8d, bound 12h00m (5.7x), 24h +110/-220",
                "drain 6h +41/-52 shrinking"
            ]
        );
        assert_eq!(q.label, "up next");
        assert_eq!(node_at(&r, "promote").label, "promote");
        assert_eq!(keys[r.worst], "dispatch", "the headline's step starts open");
        assert!(!r.stale);
        // Done is the items shipped since midnight (3 runs of one item and a check make 1), not the
        // 280 runs the rolling `recent.done_24h` counts.
        let d = node_at(&r, "done");
        assert_eq!(
            (d.label.as_str(), d.sub.as_str()),
            ("done today", "shipped today")
        );
        assert_eq!(d.count.as_deref(), Some("1"));
        assert_eq!(d.facts, ["1 check closed with no merge"]);
    }

    #[test]
    fn dispatch_says_what_binds_why_and_what_clears_it_and_the_headline_names_it() {
        let r = Rail::build(Some(&queue()), Some(&Ok(Some(stuck()))), &stages(), 0);
        let d = node_at(&r, "dispatch");
        assert!(d.stopped && d.hot);
        assert_eq!(
            (d.count.as_deref(), d.sub.as_str(), d.stop.as_deref()),
            (
                Some("1068/24h"),
                "106%",
                Some("slots, 41 live sessions over the target of 40")
            )
        );
        assert_eq!(
            d.facts,
            [
                "up next -> running, owner: fleet-dispatch run, kick, start",
                "switch: stopped",
                "21 items",
                "main lane held 1h04m, starved after 1h00m",
                "Passes, last hour: 14 held by slots, 4 started on a floor",
                "Clears when a session ends",
            ]
        );
        assert_eq!(
            r.headline.as_deref(),
            Some("Bottleneck: dispatch, stopped 1h04m (106% of 1h): slots. Clears when a session ends.")
        );
    }

    #[test]
    fn the_promote_stage_counts_the_rows_the_queue_cap_held_against_its_bound() {
        let mut p = pipe(0.5);
        let a = p.stages.iter_mut().find(|s| s.step == "promote").unwrap();
        (a.age_p90_min, a.bound, a.ratio) = (None, None, None);
        a.wip = Some(7);
        (a.measure, a.measure_bound, a.score) = (Some(7.0), Some(50.0), Some(0.14));
        a.moves_24h = Some(12);
        a.why = vec![Reason {
            reason: "cap".into(),
            n: 7,
        }];
        let r = Rail::build(Some(&queue()), Some(&Ok(Some(p))), &stages(), 0);
        let n = node_at(&r, "promote");
        assert_eq!(
            (n.count.as_deref(), n.sub.as_str()),
            (Some("12/24h"), "14%")
        );
        assert_eq!(
            n.facts,
            [
                "agent backlog -> up next, owner: fleet-dispatch promote (fill.sh)",
                "switch: open, 24h: 12 moves",
                "7 items",
                "7 rows held in 24h, bound 50",
                "Held, 24h: 7 cap"
            ]
        );
        assert!(!n.hot && !n.stopped);
    }

    #[test]
    fn a_problem_says_when_what_and_why_and_only_an_item_opens() {
        let r = Rail::build(Some(&queue()), Some(&Ok(Some(stuck()))), &stages(), 0);
        let i = node_at(&r, "inbox");
        assert_eq!(i.problems_n, 3);
        assert_eq!(
            i.problems[0].text,
            "01:16  ucp-412  failed  no cause recorded"
        );
        assert_eq!(i.problems[0].item.as_deref(), Some("ucp-412"));
        assert_eq!(i.problems[1].text, "01:16  ucp-412  refused 4x  no project");
        assert_eq!(i.problems[1].item, None);
        assert_eq!(i.elsewhere, None);
        assert_eq!(
            node_at(&r, "running").elsewhere.as_deref(),
            Some("Problems at inbox, 24h: 3")
        );
    }

    #[test]
    fn amber_is_past_the_bound_and_red_is_stopped_and_a_problem_alone_is_neither() {
        let r = Rail::build(Some(&queue()), Some(&Ok(Some(stuck()))), &stages(), 0);
        let (q, d, n, i) = (
            node_at(&r, "queued"),
            node_at(&r, "dispatch"),
            node_at(&r, "waiting"),
            node_at(&r, "inbox"),
        );
        assert!(d.stopped && d.hot && q.hot && !q.stopped && n.hot && !n.stopped);
        assert!(!i.hot && !i.stopped && i.problems_n > 0);
        let calm = Rail::build(Some(&queue()), Some(&Ok(Some(pipe(0.5)))), &stages(), 0);
        assert_eq!(calm.worst, 0, "nothing wrong opens the first step");
        assert_eq!(calm.headline, None);
        // A snapshot with a stopped step and no headline still opens the stopped step.
        let mut p = stuck();
        p.headline = None;
        let r = Rail::build(Some(&queue()), Some(&Ok(Some(p))), &stages(), 0);
        assert_eq!(r.nodes[r.worst].key, "dispatch");
    }

    #[test]
    fn negative_control_a_stale_absent_or_broken_snapshot_says_so_and_never_zero() {
        let now = 1_794_010_893;
        let mut p = pipe(0.5);
        p.as_of = Some(now - STALE_SECS - 1);
        assert!(Rail::build(None, Some(&Ok(Some(p.clone()))), &stages(), now).stale);
        p.as_of = None;
        assert!(Rail::build(None, Some(&Ok(Some(p))), &stages(), now).stale);
        let bad = Rail::build(Some(&queue()), Some(&Err("broken".into())), &stages(), now);
        assert_eq!(bad.error.as_deref(), Some("broken"));
        assert_eq!(node_at(&bad, "inbox").count, None);
        assert_eq!(node_at(&bad, "queued").count.as_deref(), Some("2"));
        assert!(Rail::build(None, Some(&Ok(None)), &stages(), now).absent);
        assert!(Rail::build(None, None, &stages(), now).reading);
    }

    #[test]
    fn needs_you_counts_the_humans_turn_and_a_parked_pr_is_on_a_pr() {
        let item = |slug: &str, state, set: fn(&mut Item)| {
            let mut i = Item {
                slug: slug.into(),
                state,
                ..Item::default()
            };
            set(&mut i);
            i
        };
        let q = Queue {
            items: vec![
                item("a", State::Review, |i| i.pr = Some("o/r#1".into())),
                item("b", State::Review, |i| i.pr = Some("o/r#2".into())),
                item("c", State::Review, |i| {
                    i.pr = Some("o/r#3".into());
                    i.partial = Some("yes".into());
                }),
                item("d", State::Waiting, |_| {}),
                item("e", State::Waiting, |i| {
                    i.pr = Some("o/r#4".into());
                    i.extra.insert("ask".into(), "at-9".into());
                }),
            ],
            ..Queue::default()
        };
        let r = Rail::build(Some(&q), None, &stages(), 0);
        let needs = node_at(&r, "waiting");
        assert_eq!(needs.count.as_deref(), Some("2"), "only the human's turn");
        assert_eq!(
            needs.facts.last().map(String::as_str),
            Some("Why waiting: 1 on an ask, 1 on its session's question")
        );
        let review = node_at(&r, "review");
        assert_eq!(review.count.as_deref(), Some("3"));
        assert_eq!(
            review.facts.last().map(String::as_str),
            Some("Why on a PR: 2 on its merge, 1 on a final landing")
        );
    }

    #[test]
    fn a_queue_that_could_not_be_listed_reads_dash_never_zero() {
        let q = Queue {
            errors: vec![format!("{LIST_FAILED}: boom")],
            ..Queue::default()
        };
        let r = Rail::build(Some(&q), None, &stages(), 0);
        for key in ["queued", "running", "review", "waiting"] {
            assert_eq!(node_at(&r, key).count, None, "{key}");
        }
        assert!(!node_at(&r, "waiting")
            .facts
            .iter()
            .any(|f| f.starts_with("Why waiting")));
        // The control: the same empty queue, read, is a real zero.
        let read = Rail::build(Some(&Queue::default()), None, &stages(), 0);
        assert_eq!(node_at(&read, "waiting").count.as_deref(), Some("0"));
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

    /// A snapshot's loop and exit counts, by registry id.
    fn counted(p: &mut Pipeline) {
        let reg = agent_core::stages::fixture();
        p.loops = Some(reg.loops.iter().map(|m| (m.id.clone(), 3)).collect());
        p.exits = Some(reg.exits.iter().map(|m| (m.id.clone(), 5)).collect());
        p.loops.as_mut().unwrap().insert("back-to-queue".into(), 41);
    }

    #[test]
    fn a_line_per_registry_loop_and_exit_in_its_order_each_with_its_24h_count() {
        let reg = agent_core::stages::fixture();
        let mut p = pipe(0.5);
        counted(&mut p);
        let r = Rail::build(Some(&queue()), Some(&Ok(Some(p))), &stages(), 0);
        let ids = |v: &[Node]| v.iter().map(|n| n.key.clone()).collect::<Vec<_>>();
        let want = |k: &str, v: &[agent_core::stages::MoveDef]| {
            v.iter()
                .map(|m| format!("{k}:{}", m.id))
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(&r.loops), want("loop", &reg.loops));
        assert_eq!(ids(&r.exits), want("exit", &reg.exits));
        let back = r
            .loops
            .iter()
            .find(|n| n.key == "loop:back-to-queue")
            .unwrap();
        assert_eq!(
            (back.label.as_str(), back.count.as_deref(), back.kind),
            ("back to queue", Some("41"), "loop")
        );
        assert_eq!(back.facts[0], "on a PR -> up next");
        assert!(back.facts.contains(&"24h: 41".to_string()));
        assert!(back
            .facts
            .iter()
            .any(|f| f.starts_with("causes: land land-failed")));
        let cancelled = r.exits.iter().find(|n| n.key == "exit:cancelled").unwrap();
        assert_eq!(
            cancelled.facts[0],
            "leaves from up next or running or on a PR or waiting"
        );
        assert_eq!(r.moves_note, None);
        // The entries open in one walk: steps, loops, exits.
        assert_eq!(
            r.all().count(),
            r.nodes.len() + r.loops.len() + r.exits.len()
        );
    }

    #[test]
    fn a_planted_loop_in_the_registry_adds_one_line_and_an_uncounted_one_reads_dash() {
        let mut reg = agent_core::stages::fixture();
        let n = reg.loops.len();
        reg.loops.push(agent_core::stages::MoveDef {
            id: "planted-loop".into(),
            from: vec!["running".into()],
            to: Some(vec!["queued".into()]),
            ..Default::default()
        });
        let planted = Stages::of(Ok(reg), &Holds::default());
        let mut p = pipe(0.5);
        counted(&mut p);
        let r = Rail::build(Some(&queue()), Some(&Ok(Some(p))), &planted, 0);
        assert_eq!(r.loops.len(), n + 1);
        let l = r.loops.last().unwrap();
        assert_eq!((l.label.as_str(), l.count.clone()), ("planted loop", None));
        assert!(l.facts.contains(&"24h: not counted".to_string()));
    }

    #[test]
    fn queued_says_its_ready_part_and_running_its_stuck_part_after_the_age_and_waiting_opens_home()
    {
        use crate::queue::{Sitting, Stats};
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
        let at_rest = Rail::build(Some(&q), Some(&Ok(Some(stuck()))), &stages(), now);
        assert!(
            !node_at(&at_rest, "running").sub.contains("stuck"),
            "a run nothing has flagged is not stuck"
        );
        q.sessions = Some(std::collections::HashMap::from([(
            "a".to_string(),
            crate::queue::Health {
                bucket: "STALLED".into(),
                ..Default::default()
            },
        )]));
        let r = Rail::build(Some(&q), Some(&Ok(Some(stuck()))), &stages(), now);
        let queued = node_at(&r, "queued");
        assert!(queued.sub.ends_with(" 1 ready"), "{}", queued.sub);
        assert_eq!(
            queued.count.as_deref(),
            Some("2"),
            "the box is the whole state"
        );
        assert_eq!(
            queued.facts[1], "1 ready",
            "its detail names the part first after the count line"
        );
        // NEGATIVE CONTROL: nothing stuck says nothing, never `0 stuck`; and a queue with no stats
        // has no ready part to say.
        let running = node_at(&r, "running");
        assert!(running.sub.ends_with(" 1 stuck"), "{}", running.sub);
        assert_eq!(
            node_at(&r, "running").count.as_deref(),
            node_at(&at_rest, "running").count.as_deref()
        );
        let r = Rail::build(Some(&queue()), Some(&Ok(Some(stuck()))), &stages(), 0);
        assert!(!node_at(&r, "queued").sub.contains("ready"));
        // The waiting box opens Home, where the asks are, not a section of this tab.
        assert_eq!(
            node_at(&r, "waiting")
                .to
                .as_ref()
                .map(|t| (t.tab, t.section)),
            Some(("home", ""))
        );
    }

    #[test]
    fn each_verdict_line_rides_its_node_and_a_verdict_about_itself_rides_the_rail() {
        use crate::queue_verdict::{Line, Verdict};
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
                line(crate::home::Level::Warn, "Dispatch paused 10m", "dispatch"),
                line(
                    crate::home::Level::Warn,
                    "1 shepherd due line(s) unhandled",
                    "running",
                ),
            ],
            ..Verdict::default()
        });
        let r = Rail::build(Some(&q), Some(&Ok(Some(pipe(0.5)))), &stages(), 0);
        let said = |k: &str| -> Vec<String> {
            node_at(&r, k).said.iter().map(|s| s.line.clone()).collect()
        };
        assert_eq!(said("dispatch"), ["Dispatch paused 10m."]);
        assert_eq!(said("running"), ["1 shepherd due line(s) unhandled."]);
        assert_eq!(node_at(&r, "dispatch").said[0].to, "#flow/next");
        assert!(r.unplaced.is_empty());
        // NEGATIVE CONTROL: a flowing verdict says nothing anywhere, and one that could not be read
        // rides the rail as a line of its own, under no node.
        q.verdict = Some(Verdict::default());
        let r = Rail::build(Some(&q), Some(&Ok(Some(pipe(0.5)))), &stages(), 0);
        assert!(r.nodes.iter().all(|n| n.said.is_empty()) && r.unplaced.is_empty());
        q.verdict = Some(Verdict {
            error: Some("prometheus is down".into()),
            ..Verdict::default()
        });
        let r = Rail::build(Some(&q), Some(&Ok(Some(pipe(0.5)))), &stages(), 0);
        assert!(r.nodes.iter().all(|n| n.said.is_empty()));
        assert_eq!(r.unplaced.len(), 1);
        assert!(r.unplaced[0]
            .line
            .starts_with("No flow verdict: prometheus is down"));
        // A line for a node the registry lacks is still said, never dropped.
        q.verdict = Some(Verdict {
            exceptions: vec![line(
                crate::home::Level::Warn,
                "Dispatch paused 10m",
                "nowhere",
            )],
            ..Verdict::default()
        });
        let r = Rail::build(Some(&q), Some(&Ok(Some(pipe(0.5)))), &stages(), 0);
        assert_eq!(r.unplaced.len(), 1);
    }

    #[test]
    fn negative_control_a_snapshot_that_could_not_count_says_so_and_never_zero() {
        // fleet-bench writes null loops and exits when the ledger cannot be read.
        let r = Rail::build(Some(&queue()), Some(&Ok(Some(pipe(0.5)))), &stages(), 0);
        assert!(r.loops.iter().chain(&r.exits).all(|n| n.count.is_none()));
        assert!(r
            .moves_note
            .as_deref()
            .unwrap()
            .contains("no counts for them"));
        // No snapshot at all: the lines read `-` and the snapshot's own absence is what is said.
        let none = Rail::build(Some(&queue()), Some(&Ok(None)), &stages(), 0);
        assert!(none.loops.iter().all(|n| n.count.is_none()) && none.moves_note.is_none());
        // An arrow with no count reads `-`, not 0.
        assert_eq!(node_at(&r, "promote").count, None);
    }
}
