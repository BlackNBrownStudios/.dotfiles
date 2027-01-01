//! A fleet worker's agent-panel rows, as the machine that asks reads them: [`call`] is the one call to
//! a worker, [`named`] its rows under the worker's name, and [`row_of`] the one row of a session on
//! whichever worker it is live. What a row holds, and the worker's side, is `sessions/worker_panel.rs`.
//! The call needs agent-core on the worker at a build that has `hosts worker-panel`: an older one
//! reads as a worker that did not answer, until its next pull.

use crate::host_ssh::{self, Env, Guard};
use fleet_base::json::{self, Value};
use fleet_base::rc_of;
use fleet_store::hosts;
use std::process::{Command, Stdio};
use std::time::Instant;

/// The exit code agent-panel's read gives for a read with a gap: its rows still print.
pub const GAP: i32 = 3; // mechanism: agent-panel's exit code, its README's contract

/// The call that reads `worker`'s rows, for the caller to start, and the guard its exit goes through:
/// `Err` is the exit when `roster` has no such worker or it is marked wedged this run. It ends after
/// `secs` on the worker, as exit 124.
pub fn call(
    worker: &str,
    secs: &str,
    roster: &[Value],
    e: &Env,
) -> Result<(Vec<String>, Guard), i32> {
    let logs = fleet_base::env_set("FLEET_GATE_LOGS").map(|l| format!("FLEET_GATE_LOGS={l}"));
    let cmd = logs
        .into_iter()
        .chain(["timeout", secs, "agent-core", "hosts", "worker-panel"].map(String::from))
        .collect();
    host_ssh::guarded_argv(worker, cmd, e, Some(roster))
}

/// The rows in `text` under `worker`'s name: `host`, and the target as
/// `<host>@<server>/<session>:<window>`, which names no tmux server here.
pub fn named(worker: &str, text: &str) -> Vec<Value> {
    text.lines()
        .filter_map(json::parse)
        .filter(|r| matches!(r, Value::Obj(_)))
        .map(|mut r| {
            let target = format!("{worker}@{}", r.str_at("target"));
            r.put("host", json::text(worker));
            r.put("target", Value::Str(target));
            r
        })
        .collect()
}

/// `worker`'s rows, none when it did not answer.
fn rows(worker: &str, secs: &str, roster: &[Value]) -> Vec<Value> {
    let Ok((argv, guard)) = call(worker, secs, roster, &Env::from_env()) else {
        return Vec::new();
    };
    let mut c = Command::new(&argv[0]);
    c.args(&argv[1..])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let start = Instant::now();
    let Ok(o) = fleet_base::output(&mut c) else {
        return Vec::new();
    };
    match guard.leave(rc_of(o.status), start.elapsed()) {
        0 | GAP => named(worker, &String::from_utf8_lossy(&o.stdout)),
        _ => Vec::new(),
    }
}

/// Where a session's row is: read already, or for these workers to say.
enum Lookup {
    Found(Value),
    Ask(Vec<String>),
}

fn has(r: &Value, sid: &str) -> bool {
    r.at("session_id").as_str() == Some(sid)
}

/// Session `sid` in the published panel `doc`: a fresh one answers and leaves only the workers it names
/// `silent` to ask; with none fresh every worker of `roster` is. Never this machine, `me`.
fn lookup(sid: &str, me: &str, doc: Option<&Value>, roster: &[Value]) -> Lookup {
    let mut ask: Vec<String> = match doc {
        Some(doc) => {
            let found = doc.at("rows").items().iter();
            if let Some(r) = found
                .into_iter()
                .find(|r| has(r, sid) && r.str_at("host") != me)
            {
                return Lookup::Found(r.clone());
            }
            doc.at("silent").items().iter().map(Value::text).collect()
        }
        None => roster.iter().map(|h| h.at("name").text()).collect(),
    };
    ask.retain(|n| !n.is_empty() && n != me);
    Lookup::Ask(ask)
}

/// The row of session `sid` on whichever worker it is live, None when none has it. The workers
/// [`lookup`] leaves are asked all at once, so a slow one costs its own read and never the sum.
pub fn row_of(sid: &str) -> Option<Value> {
    let roster = hosts::roster();
    let doc = hosts::panel_snapshot().iter().find_map(|d| json::parse(d));
    let ask = match lookup(sid, &hosts::this_host(), doc.as_ref(), &roster) {
        Lookup::Found(r) => return Some(r),
        Lookup::Ask(ask) => ask,
    };
    let roster = &roster;
    std::thread::scope(|s| {
        let reads: Vec<_> = ask
            .iter()
            .map(|n| s.spawn(move || rows(n, hosts::PANEL_SECS, roster)))
            .collect();
        reads
            .into_iter()
            .flat_map(|r| r.join().unwrap_or_default())
            .find(|r| has(r, sid))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workers_rows_carry_its_name_and_a_line_that_is_no_object_is_dropped() {
        let text = "{\"session_id\":\"s1\",\"target\":\"default/a:1\"}\nnoise\n[1]\n{\"session_id\":\"s2\"}\n";
        let got: Vec<String> = named("razer", text).iter().map(Value::to_json).collect();
        assert_eq!(
            got,
            [
                r#"{"session_id":"s1","target":"razer@default/a:1","host":"razer"}"#,
                r#"{"session_id":"s2","host":"razer","target":"razer@"}"#,
            ]
        );
    }

    /// Both readers of a worker's rows start from this call, so neither waits on a worker marked wedged.
    #[test]
    fn a_worker_marked_wedged_this_run_is_not_called() {
        let d = std::env::temp_dir().join(format!("worker-rows-wedged-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let roster = json::values("{\"name\":\"razer\",\"dest\":\"kb@razer\",\"port\":22}\n");
        let e = Env {
            deadline: 50,
            wedged_dir: Some(d.clone()),
            ssh_secs: "5".into(),
            ..Env::default()
        };
        assert!(call("razer", "45", &roster, &e).is_ok());
        std::fs::write(d.join("kb@razer"), "").unwrap();
        assert_eq!(
            call("razer", "45", &roster, &e).err(),
            Some(hosts::SSH_LOST)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_row_is_read_from_the_fresh_panel_and_only_the_silent_workers_are_asked() {
        // found -> its target; not found -> the workers to ask, comma joined
        let at = |sid: &str, doc: Option<&str>| {
            let roster =
                json::values("{\"name\":\"hub\"}\n{\"name\":\"razer\"}\n{\"name\":\"hp\"}\n");
            let doc = doc.and_then(json::parse);
            match lookup(sid, "hub", doc.as_ref(), &roster) {
                Lookup::Found(r) => r.str_at("target").to_string(),
                Lookup::Ask(a) => format!("ask {}", a.join(",")),
            }
        };
        let doc = r#"{"rows":[{"session_id":"s1","host":"razer","target":"razer@lab/a:1"},
            {"session_id":"s2","host":"hub","target":"hub@lab/b:1"}],"silent":["hp","hub"]}"#;
        assert_eq!(at("s1", Some(doc)), "razer@lab/a:1");
        // This machine's own row, and its own name among the silent, are never a worker's.
        assert_eq!(at("s2", Some(doc)), "ask hp");
        assert_eq!(at("s9", Some(r#"{"rows":[],"silent":[]}"#)), "ask ");
        assert_eq!(at("s1", None), "ask razer,hp");
    }
}
