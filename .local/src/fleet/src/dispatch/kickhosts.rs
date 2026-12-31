//! The hosts.sh helpers only P237 calls, in Rust (P237e; kickcycle.rs re-exports them): whether a fleet worker
//! takes a session now (remote_open) and the hosts snapshot a pass or kick writes (hosts_write), with the lease
//! holder's own row (holder_row) and a week of each worker's failed starts (host_fails).

use super::hosts::KEPT_MIN;
use super::kickpace::machine_why;
use super::kickround::{place_rc, place_store, STORE};
use super::switch::Pass;
use super::{status, sys};
use fleet_base::call::say;
use fleet_base::json::{self, Value};
use std::path::Path;

/// The window of done items a worker's failed starts are counted over, in days.
const HOST_FAIL_DAYS: &str = "7"; // mechanism: the window the bar's fails figure names (7d), not an operator choice

/// lib/hosts.sh:81 `remote_open` -- some fleet worker takes a session now: rc 0, else 1.
pub fn remote_open(pass: &mut Pass) -> Result<i32, String> {
    place_rc(pass, &["remote-open"])
}

/// lib/hosts.sh:61 `hosts_write` [--kick] -- the table as `hosts --json` reads it, this machine's row under its
/// headroom while it holds the lease (holder_row), one JSON array in HOSTS_SNAP, beside the candidates snapshot:
/// hub-core's bar reads each machine's max_live and free slots from it (hub_core::bar, its `hosts`), so no view
/// runs ssh. A kick that probed writes it, beside a pass as well (cmd_kick), so a worker's reason is as old as
/// the newest probe, each row's `probed` (ar-7915, ar-8793). With --kick each row's fails is the last
/// snapshot's: a fresh one is a week of done items on every kick. Written whole or not at all: rows that do not
/// build leave the last one, whose age the bar names (rc 1).
pub fn hosts_write(pass: &mut Pass, arg: &str) -> Result<i32, String> {
    let snap =
        fleet_base::env_set("HOSTS_SNAP").unwrap_or_else(|| format!("{}/hosts.json", sys::state()));
    let snap = Path::new(&snap);
    if let Some(dir) = snap.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let fails = if arg == "--kick" {
        kept_fails(&std::fs::read_to_string(snap).unwrap_or_default())
    } else {
        host_fails(pass)
    };
    let wrote = snapshot(pass, &fails_text(fails))
        .map(|rows| agent_core::files::replace(snap, Value::Arr(rows).to_json()));
    match wrote {
        Some(Ok(())) => Ok(0),
        _ => {
            say(
                sys::TOOL,
                "hosts snapshot: the rows did not build, the last one is left as it was",
            );
            Ok(1)
        }
    }
}

/// The snapshot's rows: host_rows', with the holder's own added when the roster does not list this machine.
fn snapshot(pass: &mut Pass, fails: &str) -> Option<Vec<Value>> {
    let mut rows = host_rows(pass, "", fails).ok()?;
    if !rows.contains("\"holder\":true") {
        match holder_row(pass, fails) {
            Ok(own) => {
                rows.push('\n');
                rows.push_str(&own);
            }
            Err(_) => say(
                sys::TOOL,
                "hosts snapshot: this machine's headroom row did not build, so it is left out",
            ),
        }
    }
    json::slurp(&rows, "hosts rows").ok()
}

/// lib/hosts.sh:137 `host_rows` <queue> -- `hosts --live`'s rows: host_rows over the active queue, with a week of
/// each worker's failed starts.
pub(super) fn live_rows(pass: &mut Pass, queue: &str) -> Result<String, String> {
    let fails = fails_text(host_fails(pass));
    host_rows(pass, queue, &fails)
}

/// A fails object as host-rows reads it: `{}` when it is none.
fn fails_text(fails: Value) -> String {
    match fails {
        Value::Obj(_) => fails.to_json(),
        _ => "{}".to_owned(),
    }
}

/// lib/hosts.sh:137 `host_rows` <queue> <fails> -- one `hosts --json` line per machine in the table (hostrows.rs),
/// from the probe this process holds; the lease holder's row takes holder_row's figures, or is the probe's alone
/// when they do not build, which is said. With no queue (the snapshot's), stuck is null.
fn host_rows(pass: &mut Pass, queue: &str, fails: &str) -> Result<String, String> {
    let me = pass.fleet_host.clone();
    let listed = fleet_store::hosts::roster()
        .iter()
        .any(|r| r.str_at("name") == me);
    let own = if listed {
        holder_row(pass, fails).unwrap_or_else(|_| {
            say(
                sys::TOOL,
                "hosts: this machine's headroom row did not build, so its row is the probe's alone",
            );
            String::new()
        })
    } else {
        String::new()
    };
    let pl = &mut pass.place;
    let kept = (
        std::mem::replace(&mut pl.queue, queue.to_owned()),
        std::mem::replace(&mut pl.fails, fails.to_owned()),
        std::mem::replace(&mut pl.own, own),
    );
    let rows = place_store(pass, &["host-rows"]);
    let pl = &mut pass.place;
    (pl.queue, pl.fails, pl.own) = kept;
    rows
}

/// The last snapshot's fails, `{"<name>": fails}` for each row with a string name; Null when it is no array.
fn kept_fails(snap: &str) -> Value {
    let Some(Value::Arr(rows)) = json::parse(snap.trim()) else {
        return Value::Null;
    };
    let mut out = Value::Obj(Vec::new());
    for row in &rows {
        if let Value::Str(name) = row.at("name") {
            out.put(name, row.at("fails").clone());
        }
    }
    out
}

/// lib/hosts.sh:33 `host_fails` -> one JSON object, `{"<worker>": {"failed": n, "total": n}}`, over the last
/// HOST_FAIL_DAYS days of done items: the rule is the host-fails op (hosts.rs). Null when agent-queue does not
/// answer, never a failure: the snapshot is then written without it.
fn host_fails(pass: &Pass) -> Value {
    let since = format!("{HOST_FAIL_DAYS}d");
    let q = sys::queue_read(&["list", "--json", "--state", "done", "--since", &since]);
    if !q.ok() {
        return Value::Null;
    }
    let args = [
        "host-fails",
        "--days",
        HOST_FAIL_DAYS,
        "--me",
        &pass.fleet_host,
    ];
    let ran = STORE.call(&args).stdin(&q.out).run();
    if ran.rc != 0 {
        return Value::Null;
    }
    json::parse(ran.out.trim()).unwrap_or(Value::Null)
}

/// lib/hosts.sh:43 `holder_row` <fails> -> the figures for this machine while it holds the fleet lease, which
/// host_rows lays over its probed row and hosts_write stores alone when the roster does not list it: the holder's
/// cap, free slots and note are what a pass starts here, not a worker's room (ar-7611), so they are null, never
/// the probe's, when headroom is unread. Nothing on a machine that does not hold the lease. The figures and the
/// why are the holder-row op (hosts.rs), from the pass's headroom and, only when that held nothing, machine_why.
fn holder_row(pass: &mut Pass, fails: &str) -> Result<String, String> {
    if !fleet_store::hosts::lease_held() {
        return Ok(String::new());
    }
    let headroom = Path::new(&pass.pace.headroom);
    let hr = status::kept(headroom, KEPT_MIN)
        .and_then(|t| json::parse(t.trim()))
        .unwrap_or(Value::Null);
    let at = match hr {
        Value::Null => String::new(),
        _ => crate::acct::fetch::mtime(headroom),
    };
    let (mut mw, mut open) = (String::new(), "");
    if hr.str_at("held").is_empty() {
        mw = machine_why(pass);
        if remote_open(pass) == Ok(0) {
            open = "1";
        }
    }
    let boot = boot_time(&std::fs::read_to_string("/proc/stat").unwrap_or_default());
    let me = pass.fleet_host.clone();
    let args = [
        "holder-row",
        "--name",
        &me,
        "--machine",
        &mw,
        "--open",
        open,
        "--read",
        &at,
        "--boot",
        &boot,
        "--fails",
        fails,
    ];
    let ran = STORE.call(&args).stdin(&hr.to_json()).run();
    if !ran.err.is_empty() {
        eprint!("{}", ran.err);
    }
    if ran.rc != 0 {
        return Err(format!("store holder-row exited {}", ran.rc));
    }
    Ok(ran.out.trim_end_matches('\n').to_owned())
}

/// The boot epoch, /proc/stat's `btime` line; nothing when it has none.
fn boot_time(stat: &str) -> String {
    stat.lines()
        .find_map(|l| l.strip_prefix("btime "))
        .map(|v| v.trim().to_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kick_keeps_the_last_snapshots_fails_by_name() {
        let got = kept_fails(r#"[{"name":"w1","fails":{"failed":1}},{"name":null},{"name":"w2"}]"#);
        assert_eq!(got.to_json(), r#"{"w1":{"failed":1},"w2":null}"#);
        assert_eq!(kept_fails("{}"), Value::Null);
        assert_eq!(kept_fails(""), Value::Null);
    }

    #[test]
    fn the_boot_epoch_is_the_btime_line() {
        assert_eq!(
            boot_time("cpu 1 2\nbtime 1767000000\nprocesses 9\n"),
            "1767000000"
        );
        assert_eq!(boot_time("cpu 1 2\n"), "");
    }
}
