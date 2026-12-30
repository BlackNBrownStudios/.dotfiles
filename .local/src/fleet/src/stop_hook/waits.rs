//! The Stop steps that block an attended session's turn end on what it leaves waiting: an unfiled
//! ask (ask-filed), a coordinator with no watch (coord-watch), a queue item left running with
//! nothing that closes it (item-open), and a closed item whose window should wind down (self-close).

use super::{prune, Stop, Verdict, DAY};
use crate::json::{self, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

/// Whether a pending ask names this session, or the queue item when one is given.
fn ask_held(stop: &Stop, item: &str) -> bool {
    let sid = stop.sid.as_str();
    agent_core::asks::pending_all(&stop.at.asks, agent_core::now_secs())
        .iter()
        .any(|a| a.sessions.iter().any(|s| s == sid) || (!item.is_empty() && a.task == item))
}

/// Whether the shepherd labels this session a coordinator.
fn coordinator(stop: &Stop, sid: &str) -> bool {
    fs::read_to_string(stop.at.labels.join(sid))
        .is_ok_and(|t| t.lines().any(|l| l == "coordinator"))
}

/// ask-filed: a turn that ended on a question to the human, with no dialog this turn and no ask
/// filed, is told to file one.
// gate: hook-stop-ask-filed
pub(super) fn ask_filed(stop: &mut Stop) -> Verdict {
    use agent_core::transcript::{asks_human_at, dialog_this_turn_at};
    let mode = stop.p.str_at("permission_mode");
    let t = &stop.transcript;
    if !stop.attended || matches!(mode, "plan" | "default") || stop.sid.is_empty() || !t.is_file() {
        return None;
    }
    if !asks_human_at(t) || dialog_this_turn_at(t) || ask_held(stop, "") {
        return None;
    }
    Some("ask-filed: Your turn ended waiting on the human, and no ask is filed, so no board shows it and nothing pages them. If you need their answer or their action before you continue, file it now: agent-ask post --options 'a=what a means|b=what b means' --recommend a --context \"<why, what it blocks>\" \"<one question, ending in ?>\" (it prints the question card and pages them), then end the turn on that card's question and numbered options as written, never on 'filed as ask X'. If it is a human-only action you will not wait on, add a human-sheet row instead (notes ptask <project> add \"... #<priority>\"). If nothing is actually waiting on them, say so in one line and stop.".into())
}

/// coord-watch: a coordinator with no live watch of its own is told to arm one, or to close when
/// its ledger is all ticked.
// gate: hook-stop-coord-watch
pub(super) fn coord_watch(stop: &mut Stop) -> Verdict {
    let sid = stop.safe_sid()?;
    if !stop.attended || !coordinator(stop, sid) {
        return None;
    }
    let (plan, ticked) = crate::coord_watch::unwatched(sid, &stop.at.coord, &stop.at.proc)?;
    if ticked {
        return Some(format!("coord-watch: every line in {plan}'s ledger is ticked, so there is nothing to watch. Coordinate step 6: fleet-sessions label self -stay -coordinator, write the final report and close the window; no validation ask, and do not re-arm."));
    }
    let arm = match plan.is_empty() {
        true => "Write the `## Follow-through` ledger in the plan (coordinate skill, step 2), then run `coord-watch --until <that plan>`".to_string(),
        false => format!("Run `coord-watch --until {plan}`"),
    };
    Some(format!("coord-watch: this session is a coordinator and no coord-watch is armed, so a land-failed or a stall on its ledger reaches nobody. {arm} with Bash run_in_background, never Monitor (step 3): it wakes you once, on an event, with no 30 minute expiry. Every line ticked: step 6 (report and close), not a re-arm. Coordinating is over: fleet-sessions label self -stay -coordinator."))
}

/// `agent-queue show <item> --json --sid <sid>`: its exit code and the item.
fn show(item: &str, sid: &str) -> (i32, Value) {
    let mut c = Command::new(crate::var_or("AGENT_QUEUE_BIN", "agent-queue"));
    c.args(["show", item, "--json", "--sid", sid]);
    match crate::output(c.stdin(Stdio::null())) {
        Ok(o) => (
            crate::rc_of(o.status),
            json::parse(&String::from_utf8_lossy(&o.stdout)).unwrap_or(Value::Null),
        ),
        Err(_) => (127, Value::Null),
    }
}

/// Whether `id` is one of the item's sessions.
fn names(v: &Value, id: &str) -> bool {
    v.str_at("sessions").split(' ').any(|s| s == id)
}

/// An item a train runs: its own sessions come and go, so none of them closes it.
fn train(v: &Value) -> bool {
    v.str_at("from") == "auto:train"
        || v.str_at("tags")
            .split([' ', ','])
            .any(|t| t == "auto:train")
}

/// item-open: a session leaving its item running with no PR, ask or background run is told to
/// close it, before reap fails it as stopped.
// gate: hook-stop-item-open
pub(super) fn item_open(stop: &mut Stop) -> Verdict {
    let sid = stop.safe_sid()?.to_string();
    let i = stop.item.clone();
    if i.is_empty() || !stop.attended {
        return None;
    }
    let (rc, v) = show(&i, &sid);
    let recorded = [v.str_at("pr"), v.str_at("open_pr"), v.str_at("report")].concat();
    let open = match rc {
        0 => v.str_at("state") == "running" && names(&v, &sid) && !train(&v) && recorded.is_empty(),
        3 => !train(&v),
        _ => false,
    };
    if !open || stop.inflight() || ask_held(stop, &i) || coordinator(stop, &sid) {
        return None;
    }
    Some(format!("item-open: your queue item {i} still reads running, with no PR recorded, no ask and no background run, so once this window closes reap fails it as stopped. If the work is not finished, carry on; if you wait on a background agent, a Monitor or a scheduled wake, say so in one line and end the turn. Otherwise close it the way that fits: a PR that is open and not landing now: agent-queue set {i} pr=<owner>/<repo>#<N>; agent-queue move {i} review; a dependency not ready: agent-queue return {i} --why \"<what it waits on>\" --gate after/<row-id>; the work is already done: agent-queue drop {i} --done-by <owner/repo#N> --why \"<what that PR did>\" when a merged PR did it, else agent-queue move {i} done --status ok --why \"<why it opened no PR>\"; a red this run did not cause, or a decision for the human: agent-ask post --task {i} (one-shot step 7, blocked mode), and end: once this session is gone, reap holds the item on that ask (its row, else queued/)."))
}

/// This pane's tmux session as `<server>:<name>` and its window id, empty outside tmux.
fn own_window() -> (String, String) {
    let tmux = crate::var("TMUX");
    if tmux.is_empty() {
        return Default::default();
    }
    let mut c = Command::new("tmux");
    c.args(["display-message", "-p"]);
    if let Some(p) = crate::env_set("TMUX_PANE") {
        c.args(["-t", &p]);
    }
    c.arg("#{session_name} #{window_id}");
    let out = crate::output(c.stdin(Stdio::null()))
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let (name, win) = out.split_once(' ').unwrap_or((&out, ""));
    if name.is_empty() {
        return Default::default();
    }
    let server =
        agent_core::paths::base_name(Path::new(tmux.split(',').next().unwrap_or("")));
    (format!("{server}:{name}"), win.to_string())
}

/// self-close: once the session's item is done, the session closes itself (`fleet-sessions close
/// --self`) and is told to run /wind-down auto now. Each Stop that cannot is logged once a day with why.
// gate: hook-stop-self-close
pub(super) fn self_close(stop: &mut Stop) -> Verdict {
    let sid = stop.safe_sid()?.to_string();
    let i = stop.item.clone();
    let marks = stop.at.marks.clone();
    if i.is_empty()
        || !stop.attended
        || stop.at.spin.join(format!("{sid}.request")).is_file()
        || marks.join(&sid).exists()
    {
        return None;
    }
    let why = |reason: &str| why_log(&marks, &sid, &i, reason);
    let (own, win) = own_window();
    let (rc, v) = show(&i, &sid);
    if rc != 0 {
        return None;
    }
    let by = closed_by(&v, &sid, &own, &win);
    match (v.str_at("state"), by) {
        ("review", "-") => return None,
        ("review", _) => {
            why("item is review, not done: its PR has not landed or its close has not run");
            return None;
        }
        ("done", "-") => {
            let dash = |s: &str| if s.is_empty() { "-" } else { s }.to_string();
            why(&format!(
                "item is done but names neither this id nor session {} {}",
                dash(&own),
                dash(&win)
            ));
            return None;
        }
        ("done", _) => {}
        _ => return None,
    }
    let first = match close(&sid) {
        Ok(first) => first,
        Err(first) => {
            why(&format!("close --self: {first}"));
            return None;
        }
    };
    if by == "session" {
        let mut c = Command::new(crate::var_or("AGENT_QUEUE_BIN", "agent-queue"));
        c.args(["claim", &i, "--sid", &sid]);
        let _ = crate::output(c.stdin(Stdio::null()));
    }
    if fs::create_dir_all(&marks).is_ok() {
        agent_core::files::touch(&marks.join(&sid));
    }
    prune(&marks, |_| true, DAY * 7);
    Some(format!("self-close: your queue item {i} is closed and your close verdict reads {first}. Your report is already written, so do not repeat it: run /wind-down auto now, in this turn, so the shepherd does not type it an hour from now into a cold context."))
}

/// How the item names this session: "sid", "session" (its tmux session and window), or "-".
fn closed_by(v: &Value, sid: &str, own: &str, win: &str) -> &'static str {
    let window = v.str_at("window");
    if names(v, sid) {
        "sid"
    } else if !own.is_empty() && v.str_at("session") == own && (window.is_empty() || window == win)
    {
        "session"
    } else {
        "-"
    }
}

/// `fleet-sessions close --self`: the verdict's first line, Err when the close refused.
fn close(sid: &str) -> Result<String, String> {
    let mut c = Command::new(crate::var_or("FLEET_SESSIONS_BIN", "fleet-sessions"));
    c.args(["close", "--self", sid]);
    let (ok, verdict) = match crate::output(c.stdin(Stdio::null())) {
        Ok(o) => (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (false, String::new()),
    };
    let first = verdict.lines().next().unwrap_or("").to_string();
    match (ok, first.is_empty()) {
        (true, _) => Ok(first),
        (false, true) => Err("no verdict".to_string()),
        (false, false) => Err(first),
    }
}

/// Log once a day why a Stop could not self-close; the why logs keep a week.
fn why_log(marks: &Path, sid: &str, item: &str, reason: &str) {
    let log = marks.join(format!("why-{}.log", crate::clock::today()));
    let entry = format!(" {sid} {item} {reason}");
    if fs::read_to_string(&log).is_ok_and(|t| t.contains(&entry))
        || fs::create_dir_all(marks).is_err()
    {
        return;
    }
    let line = format!("{}{entry}\n", crate::clock::utc_z(agent_core::now()));
    let _ = agent_core::files::append(&log, line.as_bytes());
    prune(
        marks,
        |n| n.starts_with("why-") && n.ends_with(".log"),
        DAY * 7,
    );
}

#[cfg(test)]
#[path = "waits_tests.rs"]
mod tests;
