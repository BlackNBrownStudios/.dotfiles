//! The work chain as one document: a node per stage of the flow (inbox, board, queue, session, CI,
//! done), each with its count, sub-count, tone, the rows its dropdown holds and the view a click opens
//! (plan jsut-vectorized-crown P2, ar-7303). It is built on `flow::Rail`, so the Flow tab and the bar
//! cannot count a state differently, and it rides in `hub bar --json` as `.chain` (MQTT `summary/bar`).
//! A chip script draws one node and counts nothing (dashboards.md rule 8).
//!
//! Which states are on the chain is the registry's: a state with a `chip` in `flow.json` is a node, in
//! registry order, so `waiting` (the Needs chip's) has none. A count its source did not give is None
//! and its node is red, never 0 (dashboards rules 5 and 6). A node is amber past its age bound and red
//! when its state is stopped or the switch of the arrow leaving it is held. A node's rows are worst
//! first and at most `ROWS_MAX`; the rest are `more`.

use serde::Serialize;

use crate::bar::{BarCandidate, BarSession, Ready};
use crate::flow::{Node, Rail, Target};
use crate::queue::{Closed, Queue, State};
use crate::stage_switch::Stages;
use crate::vocab::Level;

/// The most rows a node carries; the rest are counted in `more`.
pub const ROWS_MAX: usize = 8;

/// One stage of the chain.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChainNode {
    /// The registry's state id (`backlog`, `running`).
    pub key: String,
    /// The short bar word, `flow.json` `chip`.
    pub chip: String,
    pub label: String,
    /// The live count as text; None reads `-`.
    pub count: Option<String>,
    /// A part of the count in words: `12 ready` under queue, `2 stuck` under session.
    pub sub: Option<String>,
    /// `ok`, `warn` past the age bound, `bad` when stopped or unread.
    pub tone: Level,
    /// Why the tone is not ok, in words.
    pub why: Option<String>,
    /// The dropdown rows, worst first, at most `ROWS_MAX`.
    pub rows: Vec<String>,
    /// Rows past the cap: the `+N more`.
    pub more: usize,
    /// The Flow section or tab a click opens.
    pub to: Option<Target>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Chain {
    pub nodes: Vec<ChainNode>,
    /// The snapshot is past its age or says nothing of it: inbox and board are as old as it is.
    pub stale: bool,
    /// When fleet-bench last wrote the snapshot inbox and board read.
    pub as_of: Option<String>,
    /// Why the stage registry could not be read: with no registry there are no nodes.
    pub error: Option<String>,
}

/// What the rows read besides the Rail: the bar's own session, ready and candidate lists and the
/// project of each PR merged today.
pub struct Feeds<'a> {
    pub queue: &'a Queue,
    pub sessions: &'a [BarSession],
    pub ready: &'a Ready,
    pub candidates: &'a [BarCandidate],
    pub merged: Option<&'a [String]>,
    pub now: i64,
}

/// A state's outgoing arrow: the stage whose `from` is the state, and for the first state the one
/// that leaves the point `want`, which is the inbox's intake.
fn leaving<'a>(stages: &'a Stages, id: &str) -> Option<&'a str> {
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

/// The rows of a state's node, worst first, before the cap.
fn rows_of(key: &str, rail: &Node, f: &Feeds) -> Vec<String> {
    let mut rows: Vec<String> = vec![];
    match key {
        "backlog" => rows.extend(f.candidates.iter().take(3).map(|c| {
            format!(
                "Next to promote: {} {} ({})",
                c.project,
                c.title.full(),
                c.priority
            )
        })),
        "queued" => {
            let q = f.queue.queued_counts();
            rows.extend(
                f.ready
                    .items
                    .iter()
                    .map(|i| format!("{} {}: {}", i.priority, i.project, i.title.full())),
            );
            if let Some(h) = q.held.filter(|h| *h > 0) {
                rows.push(format!("{h} held"));
            }
        }
        "running" => {
            let live = f
                .sessions
                .iter()
                .filter(|s| !s.done && matches!(s.bucket.as_str(), "STALLED" | "WORKING"));
            rows.extend(live.map(|s| {
                let idle = s
                    .idle_min
                    .map(|m| format!(", idle {}", agent_core::fmt::age_min(m as f64)))
                    .unwrap_or_default();
                format!("{} {}{idle}, {}", s.project, s.task, s.runs_on)
            }));
            let closing = f.sessions.iter().filter(|s| s.done).count();
            if closing > 0 {
                rows.push(format!("ready to close {closing}"));
            }
        }
        "review" => {
            let mut prs: Vec<&BarSession> = f
                .sessions
                .iter()
                .filter(|s| !s.done && s.pr.as_deref().is_some_and(no_dash))
                .collect();
            // Red first, then running, then green waiting to land.
            let order = |ci: &str| match ci {
                "fail" => 0,
                "pending" => 1,
                _ => 2,
            };
            prs.sort_by_key(|s| order(&s.ci));
            rows.extend(prs.into_iter().map(|s| {
                let ci = if no_dash(&s.ci) {
                    s.ci.as_str()
                } else {
                    "no checks"
                };
                format!(
                    "PR #{} {ci}: {} {}",
                    s.pr.as_deref().unwrap_or_default(),
                    s.project,
                    s.task
                )
            }));
        }
        "done" => {
            let midnight = crate::text::local_day_start(f.now);
            let shipped: Vec<&str> = f
                .queue
                .items
                .iter()
                .filter(|i| i.state == State::Done && i.closed_as() == Some(Closed::Shipped))
                .filter(|i| i.finished_at().is_some_and(|t| t.timestamp() >= midnight))
                .map(|i| i.project.as_str())
                .collect();
            let by = project_counts(shipped.into_iter());
            rows.extend(by.iter().map(|(p, n)| format!("Shipped {p}: {n}")));
            if let Some(m) = f.merged {
                rows.push(format!("PRs merged today: {}", m.len()));
            }
        }
        _ => {}
    }
    // The Rail's own lines about the node (counts against the bound, why waiting, what clears it)
    // follow the rows this chain reads itself.
    rows.extend(rail.facts.iter().cloned());
    rows
}

/// The sub-count of a state, in words.
fn sub_of(key: &str, f: &Feeds) -> Option<String> {
    match key {
        "queued" => f.queue.queued_counts().ready.map(|n| format!("{n} ready")),
        "running" => {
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
    /// The chain from the Rail (the one count of each state) and the bar's feeds. A registry that
    /// could not be read gives no node and says why.
    pub fn build(rail: &Rail, stages: &Stages, f: &Feeds) -> Chain {
        let mut nodes = vec![];
        for st in stages.states.iter().filter(|s| !s.chip.is_empty()) {
            let Some(r) = rail.nodes.iter().find(|n| n.key == st.id) else {
                continue;
            };
            let held = leaving(stages, &st.id).and_then(|a| stages.stop(a));
            let snapshot = matches!(st.id.as_str(), "inbox" | "backlog");
            let (tone, why) = if r.count.is_none() {
                (Level::Bad, Some("not read".to_string()))
            } else if let Some(s) = r.stop.clone().or(held.clone()) {
                (Level::Bad, Some(s))
            } else if r.hot {
                (Level::Warn, Some("past its age bound".to_string()))
            } else if snapshot && rail.stale {
                (Level::Warn, Some("the snapshot is stale".to_string()))
            } else {
                (Level::Ok, None)
            };
            let mut rows = rows_of(&st.id, r, f);
            if let Some(h) = held {
                rows.insert(0, h);
            }
            let (rows, more) = capped(rows);
            nodes.push(ChainNode {
                key: st.id.clone(),
                chip: st.chip.clone(),
                label: st.label.clone(),
                count: r.count.clone(),
                sub: sub_of(&st.id, f),
                tone,
                why,
                rows,
                more,
                to: r.to,
            });
        }
        Chain {
            nodes,
            stale: rail.stale,
            as_of: rail.as_of.clone(),
            error: stages.error.clone(),
        }
    }
}

#[cfg(test)]
mod tests;
