//! What a written state document is sent to: node_exporter's textfile (fleet_sessions.prom), the
//! `@fleet_stage` and `@fleet_labels` options on each tmux window, and every fleet worker's copy.
//! `store publish --state FILE` runs it over a document already on disk. A worker marks its own
//! windows from the copy it was sent, when the holder runs `store windows` there.

use super::super::collect::text_of;
use super::super::views::{self, str_val};
use super::lease_held;
use crate::child::{self, Opt};
use crate::quoted;
use fleet_base::json::{self, Value};
use fleet_base::promtext::{gauge, Series};
use fleet_base::signals;
use std::collections::BTreeSet;
use std::path::Path;

/// Publish `state`. The metrics and the workers' copies are the fleet-lease holder's alone: a hand
/// --write on another host, or a pass that outlived its lease, would write the copy `fleet-lease
/// renew` just removed there (ar-4375). `roster` is the pass's (hosts::roster_text).
pub fn all(state: &Path, roster: &str) {
    let doc = json::parse(&text_of(state));
    let held = lease_held();
    if held {
        metrics(doc.as_ref());
    } else {
        eprintln!("fleet-sessions: fleet_sessions.prom not published: this machine does not hold the fleet lease");
    }
    let Some(doc) = doc else { return };
    windows_of(&doc);
    // A signal ends the publish before the slow pushes.
    if held && signals::caught().is_none() {
        workers(state, &doc, roster);
    }
}

/// Write fleet_sessions.prom where this machine has a collector; a document that cannot be read
/// leaves the last good file.
fn metrics(doc: Option<&Value>) {
    let Some(dir) = fleet_base::promtext::textfile_dir() else {
        return;
    };
    let wrote = doc.is_some_and(|d| {
        let file = Path::new(&dir).join("fleet_sessions.prom");
        agent_core::files::replace_mode(&file, prom(d).as_bytes(), 0o644).is_ok()
    });
    if !wrote {
        eprintln!("fleet-sessions: could not write fleet_sessions.prom");
    }
}

fn labelled(session: &Value, label: &str) -> bool {
    session
        .at("labels")
        .items()
        .iter()
        .any(|l| l.as_str() == Some(label))
}

fn project(s: &Value) -> Value {
    s.or("project", &str_val("")).clone()
}

/// The per-session gauges: name, help, the session's key.
const PER_SESSION: &[(&str, &str, &str)] = &[
    (
        "agent_session_context_tokens",
        "Context tokens the session holds.",
        "context_tokens",
    ),
    (
        "agent_session_idle_minutes",
        "Minutes since the session went idle, by agent-panel.",
        "idle_min",
    ),
    (
        "agent_session_age_minutes",
        "Minutes since the session started.",
        "age_min",
    ),
    (
        "agent_session_phases_done",
        "Phases ticked in the plan checklist of the session.",
        "phases_done",
    ),
    (
        "agent_session_phases_total",
        "Phases in the plan checklist of the session.",
        "phases_total",
    ),
    (
        "agent_session_behind",
        "Commits the branch of the session is behind its base.",
        "behind",
    ),
    (
        "agent_session_dirty",
        "Uncommitted files in the worktree of the session.",
        "dirty",
    ),
];

/// The fleet_sessions.prom lines: one series per session per fact it has, labelled {target, project,
/// bucket} (the shepherd's own left out), an info series joining each target to its session_id (the
/// label claude_code_* metrics carry), bucket counts, and the open asks unless agent-ask could not
/// be read. project is the row's own.
fn prom(doc: &Value) -> String {
    let mut sessions: Vec<&Value> = doc.at("sessions").items().iter().collect();
    sessions = json::sort_by(sessions, |s| s.at("target").clone());
    let mut out = String::new();
    for (name, help, key) in PER_SESSION {
        let series = sessions
            .iter()
            .filter(|s| !labelled(s, "shepherd"))
            .map(|s| {
                let labels = vec![
                    ("target", s.at("target").clone()),
                    ("project", project(s)),
                    ("bucket", s.at("bucket").clone()),
                ];
                (labels, s.at(key).clone())
            });
        gauge(&mut out, name, help, series.collect());
    }
    let info = sessions
        .iter()
        .filter(|s| !s.at("session_id").as_str().unwrap_or("").is_empty())
        .map(|s| {
            let labels = vec![
                ("target", s.at("target").clone()),
                ("project", project(s)),
                ("session_id", s.at("session_id").clone()),
            ];
            (labels, Value::Num(1.0))
        });
    gauge(
        &mut out,
        "agent_session_info",
        "Joins a session target to its Claude Code session_id; always 1.",
        info.collect(),
    );
    fleet_gauges(&mut out, doc, &sessions);
    out
}

/// The gauges over the fleet as a whole.
fn fleet_gauges(out: &mut String, doc: &Value, sessions: &[&Value]) {
    let counts: Vec<Series> = match doc.at("counts") {
        Value::Obj(kv) => kv
            .iter()
            .map(|(k, v)| (vec![("bucket", str_val(k))], v.clone()))
            .collect(),
        _ => Vec::new(),
    };
    gauge(
        out,
        "agent_sessions",
        "Live sessions per fleet-sessions bucket.",
        counts,
    );
    let vocab = doc.at("vocab");
    let flag = |list: &str, b: &Value| {
        let held = vocab.at(list).items().contains(b);
        str_val(if held { "1" } else { "0" })
    };
    let places = vocab
        .at("buckets")
        .items()
        .iter()
        .enumerate()
        .map(|(i, b)| {
            let labels = vec![
                ("bucket", b.clone()),
                ("finished", flag("finished", b)),
                ("in_progress", flag("in_progress", b)),
            ];
            (labels, json::count(i))
        });
    gauge(
        out,
        "agent_session_bucket",
        "Place of a bucket in the order that needs the human first (0 is first), with its finished and in-progress flags.",
        places.collect(),
    );
    let unlinked = sessions.iter().filter(|s| {
        let bucket = s.at("bucket").as_str();
        !labelled(s, "shepherd")
            && !matches!(bucket, Some("NIGHTLY" | "SHARED"))
            && matches!(s.at("item"), Value::Null)
    });
    gauge(
        out,
        "agent_sessions_unlinked",
        "Live sessions with no agent-queue item, by the item_of join.",
        vec![(Vec::new(), json::count(unlinked.count()))],
    );
    asks_gauge(out, doc);
}

/// The open asks, with no sample on a pass that could not read them.
fn asks_gauge(out: &mut String, doc: &Value) {
    let unread = doc.at("unreadable").items();
    let asks = match unread.iter().any(|u| u.as_str() == Some("agent-ask")) {
        true => Vec::new(),
        false => vec![(Vec::new(), json::count(doc.at("asks").items().len()))],
    };
    gauge(
        out,
        "agent_asks_open",
        "Pending asks waiting on the human.",
        asks,
    );
}

/// One session's window on a local tmux server, as the document names it.
struct Window<'a> {
    server: &'a str,
    /// `<session>:<window index>`.
    at: &'a str,
    stage: String,
    labels: String,
}

/// The documents' sessions that sit on a local tmux server: a target `<server>/<session>:<window>`.
/// A worker's (`<host>@...`) has no server here.
fn windows(doc: &Value) -> Vec<Window<'_>> {
    doc.at("sessions")
        .items()
        .iter()
        .filter_map(|s| {
            let (server, at) = s.at("target").as_str()?.split_once('/')?;
            let colon = at.find(':')?;
            let labels: Vec<String> = s.at("labels").items().iter().map(Value::text).collect();
            (!server.is_empty() && !server.contains('@') && colon > 0).then(|| Window {
                server,
                at,
                stage: s.at("bucket").text(),
                labels: labels.join(","),
            })
        })
        .collect()
}

/// The tmux commands, one a line, that set both options on every session's window of `server` and
/// clear them from the windows in `staged` that no longer hold one (a claude that exited in a pane
/// that stayed). Empty when there is nothing to do.
fn options(server: &str, windows: &[Window], staged: &str) -> String {
    let mut left: Vec<&str> = staged.lines().filter(|l| !l.is_empty()).collect();
    let mut lines = String::new();
    let mut set = |at: &str, option: &str, value: &str| {
        let at = quoted(&format!("={at}"));
        lines += &match value {
            "" => format!("set-option -wqu -t {at} {option}\n"),
            v => format!("set-option -wq -t {at} {option} {}\n", quoted(v)),
        };
    };
    for w in windows.iter().filter(|w| w.server == server) {
        left.retain(|t| *t != w.at);
        set(w.at, "@fleet_stage", &w.stage);
        set(w.at, "@fleet_labels", &w.labels);
    }
    for at in left {
        set(at, "@fleet_stage", "");
        set(at, "@fleet_labels", "");
    }
    lines
}

/// `store windows`: this machine's windows marked from the document on its disk. The holder runs it
/// on each worker it has just sent a copy.
pub fn windows_here(state: &Path) -> i32 {
    let Some(doc) = json::parse(&text_of(state)) else {
        eprintln!("fleet-sessions: no document to read at {}", state.display());
        return 1;
    };
    windows_of(&doc);
    0
}

/// One tmux call per server, its commands on stdin: as arguments they pass tmux's message limit at
/// about 100 windows ("command too long") and none is set. A server it cannot reach is skipped and
/// the next tick tries again.
fn windows_of(doc: &Value) {
    let windows = windows(doc);
    let libs = fleet_base::checkout::local().map(|l| l.join("lib"));
    let found = libs.map(|l| crate::acct::park::sys::tmux_servers(&l));
    let mut servers: BTreeSet<String> = found.unwrap_or_default().into_iter().collect();
    servers.extend(windows.iter().map(|w| w.server.to_string()));
    for server in servers.iter().filter(|s| !s.is_empty()) {
        let staged = child::run(
            &[
                "tmux",
                "-L",
                server,
                "list-windows",
                "-a",
                "-f",
                "#{@fleet_stage}",
                "-F",
                "#{session_name}:#{window_index}",
            ],
            &Opt::quiet(),
        );
        if !staged.ok() {
            continue;
        }
        let lines = options(server, &windows, &staged.out);
        if lines.is_empty() {
            continue;
        }
        let set = child::run(
            &["tmux", "-L", server, "source-file", "-"],
            &Opt {
                stdin: Some(&lines),
                mute: true,
                capture_err: true,
                ..Opt::default()
            },
        );
        if !set.ok() {
            eprintln!(
                "fleet-sessions: tmux projection on {server} failed: {}",
                set.err.trim()
            );
        }
    }
}

/// The workers that get a copy: the roster less this machine and the ones this pass could not reach
/// (`silent`).
fn reached(roster: &[Value], doc: &Value, me: &str) -> Vec<String> {
    let silent = doc.at("silent").items();
    roster
        .iter()
        .map(|h| h.at("name").as_str().unwrap_or("").to_string())
        .filter(|n| !n.is_empty() && n != me)
        .filter(|n| !silent.iter().any(|s| s.at("host").as_str() == Some(n)))
        .collect()
}

/// Seconds a worker has to mark its windows: the publish holds the document's lock, so a tmux that
/// hangs there must not hold it past `write.rs`'s waiters. measured: max 51 ms over 20 runs on 128
/// windows, and 115 ms of ssh, 2026-12-31.
const MARK_SECS: u64 = 10; // mechanism: a bound under that lock wait

/// Every worker this pass reached gets the whole document as its own state.json, over the one ssh
/// path (host_ssh::put): its rows lose their `<host>@` prefix and host, the holder's rows
/// gain them, `host` names the worker and `written_by` the holder (views.rs worker_view). A worker's
/// own pass is blind, so this is how its views (tmx pick, the hub Sessions tab, list_view) and close
/// --self read the fleet. The worker then marks its own tmux windows from it (`store windows`): no
/// other machine can reach them, and its own tick is skipped. A worker that does not answer keeps
/// its last file, which ages out.
fn workers(state: &Path, doc: &Value, roster: &str) {
    let me = crate::hosts::this_host();
    let names = reached(&json::values(roster), doc, &me);
    std::thread::scope(|s| {
        for name in &names {
            let me = me.as_str();
            s.spawn(move || {
                let view = views::worker_view(state, name, me);
                for line in &view.err {
                    eprintln!("{line}");
                }
                let text: String = view.out.iter().map(|l| format!("{l}\n")).collect();
                let stale = ["fleet/holder-state.json"];
                if crate::host_ssh::put(name, "fleet/state.json", &stale, &text, roster) {
                    let mark = ["fleet-sessions", "store", "windows"].map(String::from);
                    crate::host_ssh::run_on(name, mark.into(), roster, MARK_SECS);
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    const DOC: &str = r#"{
      "sessions": [
        {"target": "hub/dotfiles:2", "project": "dotfiles", "bucket": "WORKING", "session_id": "b", "idle_min": 3, "item": {"slug": "x"}, "labels": ["stay", "manual"]},
        {"target": "hub/dotfiles:1", "project": "dotfiles", "bucket": "NEEDS", "session_id": "a", "idle_min": null, "item": null},
        {"target": "hub/shepherd:1", "bucket": "WORKING", "session_id": "", "idle_min": 9, "item": null, "labels": ["shepherd"]},
        {"target": "razer@hub/dotfiles:1", "bucket": "NIGHTLY", "item": null}
      ],
      "counts": {"NEEDS": 1, "WORKING": 2},
      "vocab": {"buckets": ["NEEDS", "DONE", "WORKING"], "finished": ["DONE"], "in_progress": ["WORKING", "NEEDS"]},
      "asks": [{}, {}], "unreadable": [], "silent": [{"host": "hp-victus"}]
    }"#;

    #[test]
    fn a_session_is_a_series_per_fact_it_has_and_the_shepherd_is_left_out() {
        let out = prom(&doc(DOC));
        let line = |l: &str| out.lines().any(|x| x == l);
        assert!(
            line(
                r#"agent_session_idle_minutes{target="hub/dotfiles:2",project="dotfiles",bucket="WORKING"} 3"#
            ),
            "{out}"
        );
        // a null fact writes no series rather than a guessed 0
        assert!(!out.contains(r#"agent_session_idle_minutes{target="hub/dotfiles:1""#));
        assert!(!out.contains(r#"idle_minutes{target="hub/shepherd:1""#));
        assert!(line(
            r#"agent_session_info{target="hub/dotfiles:1",project="dotfiles",session_id="a"} 1"#
        ));
        assert!(!out.contains(r#"agent_session_info{target="hub/shepherd:1""#));
        assert!(line(r#"agent_sessions{bucket="WORKING"} 2"#));
        assert!(line(
            r#"agent_session_bucket{bucket="DONE",finished="1",in_progress="0"} 1"#
        ));
        assert!(line("agent_sessions_unlinked 1"), "{out}");
        assert!(line("agent_asks_open 2"));
        let at = |t: &str| out.find(&format!(r#"agent_session_info{{target="{t}""#));
        assert!(at("hub/dotfiles:1") < at("hub/dotfiles:2"), "by target");
    }

    #[test]
    fn asks_that_could_not_be_read_are_no_series_not_zero() {
        let out = prom(&doc(
            r#"{"sessions": [], "asks": [], "unreadable": ["agent-ask"]}"#,
        ));
        assert!(out.contains("# TYPE agent_asks_open gauge"));
        assert!(
            !out.lines().any(|l| l.starts_with("agent_asks_open ")),
            "{out}"
        );
    }

    #[test]
    fn a_window_is_set_from_its_session_and_cleared_once_it_holds_none() {
        let d = doc(DOC);
        let w = windows(&d);
        assert_eq!(w.len(), 3, "a worker's target names no server here");
        let got = options("hub", &w, "dotfiles:2\nold:4\n");
        assert_eq!(
            got,
            "set-option -wq -t '=dotfiles:2' @fleet_stage 'WORKING'\n\
             set-option -wq -t '=dotfiles:2' @fleet_labels 'stay,manual'\n\
             set-option -wq -t '=dotfiles:1' @fleet_stage 'NEEDS'\n\
             set-option -wqu -t '=dotfiles:1' @fleet_labels\n\
             set-option -wq -t '=shepherd:1' @fleet_stage 'WORKING'\n\
             set-option -wq -t '=shepherd:1' @fleet_labels 'shepherd'\n\
             set-option -wqu -t '=old:4' @fleet_stage\n\
             set-option -wqu -t '=old:4' @fleet_labels\n"
        );
        assert!(options("other", &w, "").is_empty());
    }

    #[test]
    fn a_silent_worker_and_this_machine_get_no_copy() {
        let roster: Vec<Value> = ["holder", "razer-laptop", "hp-victus", ""]
            .iter()
            .map(|n| Value::obj(vec![("name", str_val(n))]))
            .collect();
        assert_eq!(reached(&roster, &doc(DOC), "holder"), ["razer-laptop"]);
    }

    #[test]
    fn a_target_that_names_no_tmux_session_or_no_server_is_no_window() {
        let d = doc(r#"{"sessions":[
            {"target":"lab/:1"},{"target":"/a:1"},{"target":"h@lab/a:1"},{"target":"lab/a"},{"target":"lab/a:1"}
        ]}"#);
        let at: Vec<&str> = windows(&d).iter().map(|w| w.at).collect();
        assert_eq!(at, ["a:1"]);
    }
}
