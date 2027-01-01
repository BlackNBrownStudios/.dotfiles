//! The fleet and day-log boards' files. Their own tools write them (`fleet-sessions tick`, run
//! every minute by fleet-state.timer, and `day-log snapshot`, by day-log.timer); this module
//! only parses them, for agent-web's Watch and Log tabs and the hub TUI's Sessions and Log
//! tabs, so the surfaces can never disagree about what happened.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use agent_core::agent::{Agent, Gaps};

use crate::display::Shown;
use crate::session_actions::Runner;

mod asks;
mod days;
mod shepherd;
mod watch;
pub use asks::{
    ask_answer, ask_id_ok, ask_list, ask_park, ask_trace, parse_asks, Ask, AskSet, AskTrace,
};
pub use days::{
    day_counts, day_row, days, history, is_day, merges_by_hour, pr_project, project_hours, record,
    total_sessions, waiting_total, CiDay, DayCounts, DayRow, HourGrid, HourRow, ProjectHours,
};
pub use shepherd::{due, parse_rundown, rundown_files, rundowns, Due, DueLine, Rundown};
pub use watch::{
    lanes, parse_transition, transitions, watch, Lane, LaneSeg, Lanes, Transition, Watch,
};

/// How far back `AskSet::Answered` reads, in days (agent-ask cuts by calendar day, so a day either
/// way). An item still waiting longer than this after its answer is a stuck resume, and shows again
/// as the human's.
pub const ANSWERED_DAYS: u32 = 14;

/// Transitions sent to the Sessions tab: about a day of a busy fleet, sync lines included.
pub const WATCH_LOG_LINES: usize = 1500;

/// How far back the swimlanes reach.
pub const LANE_HOURS: i64 = 24;

/// History charts span at most this many days; a record is about 130 KB.
pub const HISTORY_MAX_DAYS: usize = 120;

/// `fleet-sessions`' state document, by the same variables it resolves.
pub fn fleet_state() -> PathBuf {
    agent_core::vocab::fleet_state_file()
}

/// Every worker's agent-panel rows, as the minute record publishes them (the fleet crate's
/// `hosts::panel_file`), beside the fleet state.
pub fn worker_panel() -> PathBuf {
    fleet_state().with_file_name("worker-panel.json")
}

/// `agent-usage fleet-cost`'s file, beside the fleet state.
pub fn fleet_cost() -> PathBuf {
    fleet_state().with_file_name("fleet-cost.json")
}

/// `agent-usage budget --write`'s file in the synced store `budget`: the fleet-budget runner writes it
/// on the tools lease holder (the aws and doctl logins), and every machine reads that one copy.
pub fn budget() -> PathBuf {
    agent_core::store::path("budget").join("budget.json")
}

/// agent-ask's store, one `<project>/<id>.md` per ask: agent-core's `asks::root`.
pub fn asks_dir() -> PathBuf {
    agent_core::asks::root()
}

/// agent-propose's store.
pub fn proposals_dir() -> PathBuf {
    agent_core::store::env_dir("AGENT_PROPOSE_DIR", "proposals")
}

/// The outbound ledger, one `<project>/<YYYY-MM>.jsonl` per product and month.
pub fn outbound_dir() -> PathBuf {
    agent_core::store::path("outbound")
}

/// Whether a changed path is a proposal record in `dir`, not its lock or a half-written temp.
pub fn is_proposal_file(dir: &Path, p: &Path) -> bool {
    p.parent() == Some(dir) && agent_core::paths::has_suffix(p, agent_core::paths::JSON)
}

/// `state.json` (null when missing or unreadable) with what must not lag read live over it: who
/// is waiting on the human now (`live_waits`) and its `asks` read from agent-ask's store in process
/// (`ask_list`). The file is a pass behind (fleet-state.timer: a minute after the last pass, and a
/// pass takes most of a minute under load), and an ask's one home is agent-ask's store, so a board
/// shows what the questions panel shows. The sources only
/// NEEDS YOU reads (janitor lines, budget stops, standing holds) join here too (`signals::join`).
pub fn state(path: &Path, r: &dyn Runner) -> Value {
    state_with(
        path,
        r,
        &crate::signals::Paths::from_env(),
        chrono::Utc::now().timestamp(),
        agent_core::agent::collect_read(),
    )
}

/// `state` with the signal sources and clock given, for a test.
pub fn state_with(
    path: &Path,
    r: &dyn Runner,
    signals: &crate::signals::Paths,
    now: i64,
    live: (Vec<Agent>, Gaps),
) -> Value {
    let mut state = std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(Value::Null);
    if !state.is_object() {
        return state;
    }
    live_waits(&mut state, live);
    dialogs(&mut state, agent_core::session::jsonl_path);
    // One read of the open asks, split by whether the human parked them (`parked_until` is filled
    // only while parked): a pending ask and a parked one are two lists of one snapshot, so no ask
    // falls between them as a park expires. The read is in process and cannot fail, so the board
    // shows no failed read of the asks.
    let (parked, pending): (Vec<Ask>, Vec<Ask>) = ask_list(r, AskSet::Open)
        .into_iter()
        .partition(|a| !a.parked_until.is_empty());
    state["asks"] = serde_json::to_value(pending).unwrap_or_else(|_| json!([]));
    state["parked"] = serde_json::to_value(parked).unwrap_or_else(|_| json!([]));
    // The answered ones, so an item an answer released leaves NEEDS YOU before its resume moves it.
    state["answered_asks"] =
        serde_json::to_value(ask_list(r, AskSet::Answered)).unwrap_or_else(|_| json!([]));
    if let Some(u) = state["unreadable"].as_array_mut() {
        u.retain(|s| s != "agent-ask");
    }
    crate::signals::join(&mut state, signals, r, now);
    state
}

fn unreadable(state: &mut Value, source: &str) {
    match state["unreadable"].as_array_mut() {
        Some(u) if u.iter().any(|s| s == source) => {}
        Some(u) => u.push(source.into()),
        None => state["unreadable"] = json!([source]),
    }
}

/// The reasons `session_bucket` gives a session at a dialog in its own terminal.
const AT_PROMPT: &str = "waiting on a prompt or permission";
const PLAN_WAITING: &str = "plan awaiting approval";

/// Whether session row `s` has a dialog open: the one `dialogs` read, or the reason that names one
/// when its transcript could not be read here (a worker host's).
pub(crate) fn at_dialog(s: &Value) -> bool {
    s["dialog"].as_str().is_some_and(|d| !d.is_empty())
        || matches!(s["reason"].as_str(), Some(AT_PROMPT | PLAN_WAITING))
}

/// Who waits on the human now, over the document's answer from a pass ago: a live agent that has
/// left what made its row NEEDS ([`answered`]) stops being NEEDS the moment it is answered, and one
/// at a dialog is NEEDS the moment it opens. Only an open dialog makes a row NEEDS here: an ask held
/// by a queue item is handed over and stays the pass's call, and so does a row whose every ask the
/// human parked (agent-core skips a parked ask). A row with no live agent keeps what the pass said,
/// which is every other machine's: each machine sees only its own agents live, so a correction is
/// only ever the pass's own read moved forward, never a rule of its own, or the machines count one
/// state.json differently. A partial read applies to the agents it saw.
fn live_waits(state: &mut Value, (agents, gaps): (Vec<Agent>, Gaps)) {
    if !gaps.is_empty() {
        unreadable(state, "agent-panel");
    }
    let Some(sessions) = state.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    for a in &agents {
        match sessions
            .iter_mut()
            .find(|s| s["target"] == a.target.as_str())
        {
            Some(s) if a.at_dialog() && s["bucket"] != "NEEDS" => {
                s["bucket"] = "NEEDS".into();
                s["reason"] = AT_PROMPT.into();
                s["activity"] = a.status.as_str().into();
            }
            Some(s)
                if s["bucket"] == "NEEDS" && answered(s, a) && !crate::home::waits_on_parked(s) =>
            {
                s["bucket"] = "WORKING".into();
                s["reason"] = "answered, the next pass reads where it stands".into();
                s["activity"] = a.status.as_str().into();
            }
            None if a.at_dialog() => sessions.push(json!({
                "target": a.target,
                "session_id": a.session_id,
                "cwd": a.cwd,
                "project": a.project,
                "topic": a.summary,
                "activity": a.status,
                "bucket": "NEEDS",
                "reason": AT_PROMPT,
                "idle_min": 0,
            })),
            _ => {}
        }
    }
}

/// Whether the live agent `a` has left what made the pass call row `s` NEEDS. A dialog (the pass
/// read it `waiting`) and a pending ask are both in the live read, so their end is seen; a row
/// NEEDS on its own last turn (the fleet crate's `asked_bucket`: idle, no dialog, no ask) waits on
/// a question only its transcript holds, so only the human's reply, the agent leaving the state the
/// pass read, ends it. Undoing that row on the idle alone would make the machine it runs on count
/// one less than every other machine for as long as it waits.
fn answered(s: &Value, a: &Agent) -> bool {
    if a.needs_attention() {
        return false;
    }
    let seen_live = s["activity"] == "waiting" || s["asks"].as_u64().is_some_and(|n| n > 0);
    seen_live || s["activity"] != a.status.as_str()
}

/// Each NEEDS session's open dialog, read live from the end of its transcript (`path`, by session
/// id and cwd) into the row's `dialog`, so `home::needs` stays pure over this document. A row
/// whose transcript has nothing pending or cannot be read gets none.
fn dialogs(state: &mut Value, path: impl Fn(&str, &str) -> PathBuf) {
    let sessions = state.get_mut("sessions").and_then(Value::as_array_mut);
    for s in sessions.into_iter().flatten() {
        if s["bucket"] != "NEEDS" {
            continue;
        }
        let at = path(
            s["session_id"].as_str().unwrap_or(""),
            s["cwd"].as_str().unwrap_or(""),
        );
        if let Some(q) = agent_core::transcript::open_question_at(&at) {
            if q.kind == "plan" {
                s["reason"] = PLAN_WAITING.into();
            }
            s["dialog"] = q.kind.into();
        }
    }
}

/// Where `fleet-sessions` keeps watch.log (`FLEET_SHEPHERD_DIR`).
pub fn shepherd_dir() -> PathBuf {
    agent_core::store::env_dir("FLEET_SHEPHERD_DIR", "shepherd")
}

/// watch.log there, as the log of segments it is kept as.
pub fn watch_log() -> agent_core::seglog::Log {
    agent_core::seglog::watch_log(&shepherd_dir())
}

/// `fleet-dispatch`'s derived state, out of the autocommitted ~/.agent: `candidates.jsonl`, the
/// snapshot each real pass writes (its `FLEET_DISPATCH_STATE`).
pub fn dispatch_state_dir() -> PathBuf {
    agent_core::paths::home_state_dir("FLEET_DISPATCH_STATE", "agentctl/dispatch")
}

/// The ranked Candidates snapshot `fleet-dispatch suggest --write` keeps.
pub fn candidates_file() -> PathBuf {
    dispatch_state_dir().join("candidates.jsonl")
}

/// The workers' slots `fleet-dispatch` writes after each real pass (`hosts_write`), which the bar's
/// Machines roll-up reads.
pub fn dispatch_hosts_file() -> PathBuf {
    dispatch_state_dir().join("hosts.json")
}

/// The JSON `fleet-bench` writes each tick for the pipeline line (its `PIPELINE_SNAPSHOT`).
pub fn pipeline_snapshot() -> PathBuf {
    agent_core::paths::state_dir("PIPELINE_SNAPSHOT", "agentctl/pipeline/pipeline.json")
}

/// `day-log`'s records, one `<YYYY-MM-DD>.json` per local day (its `DAYLOG_DIR`).
pub fn daylog_dir() -> PathBuf {
    agent_core::store::env_dir("DAYLOG_DIR", "daylog")
}

/// Whether a changed path under `dir` is `release-state`'s snapshot, the one file there a
/// surface re-reads for.
pub fn is_release_snapshot(dir: &Path, p: &Path) -> bool {
    p.parent() == Some(dir) && p.file_name().is_some_and(|n| n == "state.json")
}

/// `release-state`'s directory, holding the `state.json` it replaces by a rename.
pub fn releases_dir() -> PathBuf {
    agent_core::store::env_dir("RELEASE_STATE_DIR", "releases")
}

/// `claude-acct gateway`'s snapshot (the Costs tab's Consumers), where claude-acct writes it.
pub fn gateway_snapshot() -> PathBuf {
    fleet_tools::acct::cli::gateway_snapshot(&agent_core::paths::home_or_empty())
}

/// `agent-usage tokens snapshot`'s records, one `<YYYY-MM-DD>.json` per day (its `TOKENS_DIR`).
pub fn token_usage_dir() -> PathBuf {
    agent_core::store::env_dir("TOKENS_DIR", "token-usage")
}

/// A session's plan progress, as `fleet-sessions` read its plan's `## Phases` checklist. It
/// serializes with `shown`, the one wording of it ([`Phases::shown`]); the In flight tables read
/// it, and the other surfaces that still join `done` and `total` move to it as each becomes a table.
#[derive(Debug, PartialEq, Clone, Deserialize)]
pub struct Phases {
    pub done: u64,
    pub total: u64,
    /// The first unchecked phase.
    #[serde(default, deserialize_with = "crate::display::read::next_opt")]
    pub next: Option<Shown>,
    /// fleet-bench's finish estimate as fleet-sessions wrote it: `HH:MM <basis>`.
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub eta: Option<Shown>,
    /// The same estimate as epoch seconds, so a view can tell a past one from a future one.
    pub eta_epoch: Option<i64>,
    /// fleet-sessions' overdue verdict on this session (`overdue`: phase, name, age_min, expected_min,
    /// ...), the one rule the shepherd nudges by; None when it is not overdue. Views read it, never
    /// compare the ETA to a clock of their own.
    pub overdue: Option<Value>,
}

impl Phases {
    /// The phases done of all, `3/6`: the In flight tables' PHASE cell. The next phase is its own
    /// cell ([`Phases::next`]), never joined into a sentence with this.
    pub fn shown(&self) -> String {
        format!("{}/{}", self.done, self.total)
    }
}

impl Serialize for Phases {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(None)?;
        m.serialize_entry("done", &self.done)?;
        m.serialize_entry("total", &self.total)?;
        m.serialize_entry("shown", &self.shown())?;
        m.serialize_entry("next", &self.next)?;
        if let Some(e) = &self.eta {
            m.serialize_entry("eta", e)?;
        }
        if let Some(e) = &self.eta_epoch {
            m.serialize_entry("eta_epoch", e)?;
        }
        if let Some(o) = &self.overdue {
            m.serialize_entry("overdue", o)?;
        }
        m.end()
    }
}

/// Each session's plan progress by its tmux target, from a `state.json` document. A session
/// whose plan has no checklist has no entry.
pub fn phases(state: &Value) -> std::collections::HashMap<String, Phases> {
    state["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let total = r["phases_total"].as_u64().filter(|t| *t > 0)?;
            Some((
                r["target"].as_str()?.to_string(),
                Phases {
                    done: r["phases_done"].as_u64().unwrap_or(0),
                    total,
                    next: r["next_phase"].as_str().map(Shown::next),
                    eta: r["eta"]
                        .as_str()
                        .filter(|e| !e.is_empty() && *e != "-")
                        .map(Shown::note),
                    eta_epoch: r["eta_epoch"].as_i64(),
                    overdue: r.get("overdue").filter(|o| o.is_object()).cloned(),
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod test_asks;
#[cfg(test)]
pub(crate) use test_asks::test_asks;

#[cfg(test)]
mod tests;
