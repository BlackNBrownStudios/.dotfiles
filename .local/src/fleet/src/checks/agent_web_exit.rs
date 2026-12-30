//! agent-web-exit - one JSON line per agent-web start and stop, so a restart's cause outlives the
//! journal. agent-web.service runs it as ExecStartPre (start) and ExecStopPost (stop); only the fleet
//! lease's holder runs agent-web, so the lines are the holder's. The record is <unit>.jsonl in the
//! unit-exits store, which store-sync carries to every machine (a .jsonl merges as a union), so a
//! peer reads the holder's lines. hub-core's `unit_exits.rs` reads them, so each line keeps jq -c's
//! layout and key order.
//!
//!   agent-web-exit start   append {at, host, event: "start"}
//!   agent-web-exit stop    append {at, host, event: "stop", result, code, status, reason}
//!
//! result, code and status are systemd's $SERVICE_RESULT, $EXIT_CODE and $EXIT_STATUS (null when
//! unset). reason is the first line of the unit's stop-reason file (.local/lib/unit-stop-reason.sh),
//! which a planner writes just before its systemctl call; the file is removed once read, and one
//! older than REASON_SECS is a planned stop that never reached the unit, so it is dropped unread. A
//! null reason is a stop nobody planned: result "signal" for a kill, "oom-kill" for the kernel's. A
//! stop whose result is exec-condition is a start the unit's ExecCondition skipped (a machine without
//! the lease) and is not recorded; it removes the reason file, since the planned stop it names never
//! reached a running unit and would otherwise label the next crash within REASON_SECS.
//! A stop whose ExecStopPost never ran leaves this host's last line a start: systemd-oomd's
//! cgroup.kill (2026-12-28, ar-11780: the hook died with the unit in about 10 ms). The next start
//! reads the unit's journal since that start and, when systemd logged the stop, writes it before its
//! own line with via "journal" and oomd_killed, the processes oomd named. A host or user-manager
//! crash logs no stop, so it stays a start after a start: the record's missed stop.
//! A restart loop (Restart=on-failure never trips the start limit at RestartSec=5s) is folded: a
//! failed stop (a result other than success) whose record ends in the same stop and then a start, on
//! this host, replaces those two lines with that stop plus {count: N, last: <now>}, a stop read from
//! the journal too; its at stays the
//! first failure, so the loop cannot push it out of the record. The record keeps its last 500 lines.
//! AGENT_WEB_EXITS overrides its path, AGENT_WEB_UNIT the unit name. It always exits 0 on a known
//! verb: a record it cannot write must never fail or block the unit.

use crate::json::{self, Value};
use std::io::Write;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;

const ME: &str = "agent-web-exit";
/// mechanism: the record's length, past which the oldest lines go.
const KEEP: usize = 500;
/// mechanism: a restart or stop reaches ExecStopPost within agent-web's stop timeout
const REASON_SECS: i64 = 300;
/// mechanism: the bash tool's usage exit (not EX_USAGE's 64).
const USAGE: i32 = 2;

extern "C" {
    fn getuid() -> u32;
}

pub fn cli(args: &[String]) -> i32 {
    let unit = crate::var_or("AGENT_WEB_UNIT", "agent-web.service");
    let verb = args.first().map_or("", String::as_str);
    if !matches!(verb, "start" | "stop") {
        eprintln!("usage: {ME} start|stop");
        return USAGE;
    }
    if let Err(why) = record(verb, &unit) {
        eprintln!("{ME}: {why}, so this {verb} is not recorded");
    }
    0
}

/// The unit's stop-reason file. The path rule mirrors `.local/lib/unit-stop-reason.sh`
/// (`stop_reason_file`), which stays bash for the planners that write it: UNIT_STOP_REASON_DIR, else
/// `${XDG_RUNTIME_DIR:-/run/user/<uid>}/unit-stop-reason`.
fn reason_file(unit: &str) -> String {
    let dir = crate::env_set("UNIT_STOP_REASON_DIR").unwrap_or_else(|| {
        let run = crate::env_set("XDG_RUNTIME_DIR").unwrap_or_else(|| {
            // SAFETY: getuid(2) takes nothing and always succeeds.
            format!("/run/user/{}", unsafe { getuid() })
        });
        format!("{run}/unit-stop-reason")
    });
    format!("{dir}/{unit}")
}

/// The planner's reason in the file at `f`, when it is fresh: its first line (`IFS= read -r`, which
/// drops NUL bytes). The file goes either way.
fn take_reason(f: &str, now: i64) -> String {
    let p = Path::new(f);
    if !p.is_file() {
        return String::new();
    }
    let fresh = std::fs::metadata(p).is_ok_and(|m| now - m.mtime() <= REASON_SECS);
    let reason = if fresh {
        std::fs::read(p).map_or(String::new(), |b| first_line(&b))
    } else {
        String::new()
    };
    let _ = std::fs::remove_file(p);
    reason
}

fn first_line(b: &[u8]) -> String {
    let line: Vec<u8> = b
        .iter()
        .take_while(|c| **c != b'\n')
        .filter(|c| **c != 0)
        .copied()
        .collect();
    String::from_utf8_lossy(&line).into_owned()
}

/// The start line: `jq -nc '{at, host, event: "start"}'`.
fn start_line(at: &str, host: &str) -> Value {
    Value::obj(vec![
        ("at", json::text(at)),
        ("host", json::text(host)),
        ("event", json::text("start")),
    ])
}

/// The stop line, each empty field null as the bash's `def n` made it.
fn stop_line(at: &str, host: &str, result: &str, code: &str, status: &str, reason: &str) -> Value {
    Value::obj(vec![
        ("at", json::text(at)),
        ("host", json::text(host)),
        ("event", json::text("stop")),
        ("result", json::str_or_null(result)),
        ("code", json::str_or_null(code)),
        ("status", json::str_or_null(status)),
        ("reason", json::str_or_null(reason)),
    ])
}

/// The last `n` lines of `text`, as `tail -n` gives them (a last line with no newline counts).
fn tail_lines(text: &str, n: usize) -> Vec<&str> {
    let body = text.strip_suffix('\n').unwrap_or(text);
    if body.is_empty() && text.is_empty() {
        return Vec::new();
    }
    let lines: Vec<&str> = body.split('\n').collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

/// The fold of a restart loop: when the record's last two lines are this same stop and then a start
/// on this host, the first of them counted once more, with `last` at this stop's time. Anything
/// that does not read as JSON gives none, so the stop is appended as any other.
fn fold(record: &str, new: &Value) -> Option<Value> {
    let last2 = tail_lines(record, 2).join("\n");
    let pair = json::slurp(&last2, "record").ok()?;
    let [prev, start] = pair.as_slice() else {
        return None;
    };
    const SAME: [&str; 6] = ["host", "event", "result", "code", "status", "reason"];
    let is_start = start.at("event") == &json::text("start") && start.at("host") == new.at("host");
    if !is_start || !matches!(prev, Value::Obj(_)) || prev.fields(&SAME) != new.fields(&SAME) {
        return None;
    }
    // jq's `(.count // 1) + 1`, which errors (no fold) on a count that is not a number.
    let count = prev.or("count", &Value::Num(1.0)).as_f64()? + 1.0;
    let mut folded = prev.clone();
    folded.put("count", Value::Num(count));
    folded.put("last", new.at("at").clone());
    Some(folded)
}

/// The record without its last two lines, then `line`: `sed '$d' | sed '$d'; printf '%s\n'`.
fn folded_record(record: &str, line: &str) -> String {
    let lines = tail_lines(record, usize::MAX);
    let keep = &lines[..lines.len().saturating_sub(2)];
    let mut out: String = keep.iter().map(|l| format!("{l}\n")).collect();
    out.push_str(line);
    out.push('\n');
    out
}

/// The record's last `KEEP` lines, as `tail -n` keeps them.
fn trimmed(record: &str) -> String {
    let mut out = tail_lines(record, KEEP).join("\n");
    if record.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// Replace the record with `body`, renamed over it so a reader (/healthz/restarts, a store-sync
/// commit) never sees it half written; a fold runs every RestartSec in a loop. The temp file is
/// mktemp's `.<name>.XXXXXX` beside the record, which store-sync keeps out of the store (LOCAL_ONLY
/// unit-exits/.*.??????); one unit's start and stop hooks run one after the other, so no append
/// lands between the read and the rename.
fn rewrite(log: &Path, body: &str) -> std::io::Result<()> {
    let name = log.file_name().unwrap_or_default().to_string_lossy();
    let (mut f, tmp) = mktemp(log, &name)?;
    let r = f
        .write_all(body.as_bytes())
        .and_then(|()| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644)))
        .and_then(|()| std::fs::rename(&tmp, log));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// `mktemp <dir>/.<name>.XXXXXX`: a new file, owner-only, six letters or digits after the dot.
fn mktemp(log: &Path, name: &str) -> std::io::Result<(std::fs::File, std::path::PathBuf)> {
    const ALNUM: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
        ^ u64::from(std::process::id()).rotate_left(32);
    let mut x = seed | 1;
    // mechanism: mktemp's own retry bound is far larger; a few names suffice beside one record.
    for _ in 0..100 {
        let suffix: String = (0..6)
            .map(|_| {
                // xorshift: names need only differ, not be unpredictable (the dir is the user's).
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                ALNUM[(x % ALNUM.len() as u64) as usize] as char
            })
            .collect();
        let tmp = log.with_file_name(format!(".{name}.{suffix}"));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
        {
            Ok(f) => return Ok((f, tmp)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("no free temp name"))
}

/// Where the record lives: `AGENT_WEB_EXITS`, else the unit's file in the unit-exits store.
fn record_path(unit: &str) -> Result<String, String> {
    match crate::env_set("AGENT_WEB_EXITS") {
        Some(l) => Ok(l),
        None => match agent_core::store_write_dir!("unit-exits") {
            Ok(d) => Ok(format!("{}/{unit}.jsonl", d.display())),
            Err(e) => {
                eprintln!("store_dir: {e}");
                Err("the unit-exits store has no path".into())
            }
        },
    }
}

/// The line for this verb; None when an exec-condition stop leaves nothing to record.
fn verb_line(verb: &str, unit: &str, service_result: &str, now: i64) -> Option<Value> {
    let host = crate::hosts::short_name();
    let at = crate::clock::utc_z(now);
    Some(match verb {
        "start" => start_line(&at, &host),
        _ => {
            let f = reason_file(unit);
            if service_result == "exec-condition" {
                let _ = std::fs::remove_file(&f);
                return None;
            }
            let reason = take_reason(&f, now);
            stop_line(
                &at,
                &host,
                service_result,
                &crate::var("EXIT_CODE"),
                &crate::var("EXIT_STATUS"),
                &reason,
            )
        }
    })
}

/// Add the line to the record. `stop` is the stop line to fold: this verb's own, or for a start the
/// journal's stop its ExecStopPost never wrote. A failed stop folds into the previous failure; a start
/// with a journal stop writes that stop, folded or not, then its own line; anything else appends.
fn store_line(log: &Path, verb: &str, line: &Value, stop: Option<&Value>) -> Result<(), String> {
    // dirname: a bare file name's directory is `.`.
    let dir = log
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if std::fs::create_dir_all(dir).is_err() {
        return Err(format!("cannot make {}", dir.display()));
    }
    let failed = stop.filter(|s| !matches!(s.at("result").as_str(), None | Some("success")));
    let folded = match failed {
        Some(s) if agent_core::files::nonempty(log) => std::fs::read(log)
            .ok()
            .and_then(|b| fold(&String::from_utf8_lossy(&b), s)),
        _ => None,
    };
    let append = |text: String| {
        agent_core::files::append(log, &text)
            .map_err(|_| format!("cannot append to {}", log.display()))
    };
    match (folded, stop) {
        (Some(f), _) => {
            let record =
                std::fs::read(log).map_err(|_| format!("cannot fold it into {}", log.display()))?;
            let body = folded_record(&String::from_utf8_lossy(&record), &f.to_json());
            rewrite(log, &body).map_err(|_| format!("cannot fold it into {}", log.display()))?;
            if verb == "start" {
                append(format!("{}\n", line.to_json()))?;
            }
        }
        (None, Some(s)) if verb == "start" => {
            append(format!("{}\n{}\n", s.to_json(), line.to_json()))?
        }
        _ => append(format!("{}\n", line.to_json()))?,
    }
    Ok(())
}

/// The epoch of this host's last line in the record when that line is a start: its stop went
/// unrecorded (systemd-oomd's cgroup.kill kills ExecStopPost with the unit, ar-11780). Lines that are
/// not JSON objects are skipped, as `fromjson?` skips them.
fn unstopped_start(record: &str, host: &str) -> Option<i64> {
    let last = record
        .lines()
        .rev()
        .filter_map(json::parse)
        .find(|v| v.get("host").and_then(Value::as_str) == Some(host))?;
    if last.at("event").as_str() != Some("start") {
        return None;
    }
    crate::clock::iso_epoch(last.at("at").as_str()?)
}

/// The leading run of `s` whose chars pass `ok`, and the rest; None when the run is empty.
fn run_of(s: &str, ok: fn(char) -> bool) -> Option<(&str, &str)> {
    let end = s.find(|c| !ok(c)).unwrap_or(s.len());
    (end > 0).then(|| s.split_at(end))
}

/// An oomd kill message's count: `systemd-oomd killed <n> process`.
fn oomd_killed(m: &str) -> Option<f64> {
    let (n, rest) = run_of(m.split_once("systemd-oomd killed ")?.1, |c| {
        c.is_ascii_digit()
    })?;
    rest.starts_with(" process").then(|| n.parse().ok())?
}

/// A main-exit message's code and status: `code=<a-z>, status=<n>[/<name>]`, status the signal name
/// for a kill and the number for an exit, as `$EXIT_STATUS` gives them.
fn main_exit(m: &str) -> Option<(String, String)> {
    let (code, rest) = run_of(m.split_once("Main process exited, code=")?.1, |c| {
        c.is_ascii_lowercase()
    })?;
    let (n, rest) = run_of(rest.strip_prefix(", status=")?, |c| c.is_ascii_digit())?;
    let name = rest
        .strip_prefix('/')
        .and_then(|r| run_of(r, |c| c.is_ascii_alphanumeric() || "_+-".contains(c)));
    let status = match name {
        Some((name, _)) if code != "exited" => name,
        _ => n,
    };
    Some((code.to_string(), status.to_string()))
}

/// A failure message's result: `Failed with result '<a-z->'`, the quote any one char.
fn failed_result(m: &str) -> Option<&str> {
    let rest = m.split_once("Failed with result ")?.1;
    let mut chars = rest.chars();
    chars.next()?;
    run_of(chars.as_str(), |c| c.is_ascii_lowercase() || c == '-').map(|(r, _)| r)
}

/// The stop systemd's journal holds for the unit in `entries` (journalctl `-o json` lines): the last
/// stop wins, its code and status the last main exit and its oomd_killed the last oomd kill before it.
fn journal_stop_line(entries: &str, host: &str) -> Option<Value> {
    type Run = (Option<f64>, Option<(String, String)>);
    let (mut cur, mut done): (Run, Option<(Run, i64, String)>) = ((None, None), None);
    for e in entries.lines().filter_map(json::parse) {
        let Some(m) = e.at("MESSAGE").as_str() else {
            continue;
        };
        let us = e
            .at("__REALTIME_TIMESTAMP")
            .as_str()
            .and_then(|s| s.parse::<i64>().ok());
        let t = us.unwrap_or(0) / 1_000_000;
        if m.contains("systemd-oomd killed ") && oomd_killed(m).is_some() {
            cur.0 = oomd_killed(m);
        } else if m.contains("Main process exited, code=") {
            cur.1 = main_exit(m).or(cur.1);
        } else if let Some(r) = failed_result(m) {
            done = Some((std::mem::take(&mut cur), t, r.to_string()));
        } else if m.contains("Deactivated successfully") {
            done = Some((std::mem::take(&mut cur), t, "success".to_string()));
        }
    }
    let ((oomd, exit), t, result) = done?;
    let (code, status) = exit.map_or((Value::Null, Value::Null), |(c, s)| {
        (json::text(&c), json::text(&s))
    });
    let mut line = Value::obj(vec![
        ("at", json::text(&crate::clock::utc_z(t))),
        ("host", json::text(host)),
        ("event", json::text("stop")),
        ("result", json::text(&result)),
        ("code", code),
        ("status", status),
        ("reason", Value::Null),
    ]);
    if let Some(n) = oomd {
        line.put("oomd_killed", Value::Num(n));
    }
    line.put("via", json::text("journal"));
    Some(line)
}

/// The unit's journal since `since`, for `journal_stop_line`; empty when journalctl is missing or fails.
fn journal_since(unit: &str, since: i64) -> String {
    // bounded: the unit's own lines since its last start, one run of a unit that restarts at least daily
    let mut c = std::process::Command::new("journalctl");
    c.args(["--user", "-u", unit, "--since", &format!("@{since}")])
        .args(["-o", "json", "--output-fields=MESSAGE", "--no-pager", "-q"])
        .stderr(std::process::Stdio::null());
    crate::output(&mut c)
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// Keep the record to its last KEEP lines.
fn trim_log(log: &Path) {
    if let Ok(b) = std::fs::read(log) {
        if b.iter().filter(|c| **c == b'\n').count() > KEEP {
            let body = trimmed(&String::from_utf8_lossy(&b));
            if rewrite(log, &body).is_err() {
                eprintln!("{ME}: cannot trim {} to {KEEP} lines", log.display());
            }
        }
    }
}

/// Write the verb's line to the record; Err is why it is not recorded (the caller still exits 0).
fn record(verb: &str, unit: &str) -> Result<(), String> {
    let log = record_path(unit)?;
    let log = Path::new(&log);
    let now = crate::clock::now();
    let service_result = crate::var("SERVICE_RESULT");
    let Some(line) = verb_line(verb, unit, &service_result, now) else {
        return Ok(());
    };
    let stop = if verb == "stop" {
        Some(line.clone())
    } else {
        let host = line.str_at("host");
        std::fs::read(log)
            .ok()
            .and_then(|b| unstopped_start(&String::from_utf8_lossy(&b), host))
            .and_then(|since| journal_stop_line(&journal_since(unit, since), host))
    };
    store_line(log, verb, &line, stop.as_ref())?;
    trim_log(log);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_keep_jq_c_layout_and_key_order() {
        assert_eq!(
            start_line("2026-12-28T10:00:00Z", "h").to_json(),
            r#"{"at":"2026-12-28T10:00:00Z","host":"h","event":"start"}"#
        );
        assert_eq!(
            stop_line("t", "h", "signal", "killed", "KILL", "").to_json(),
            r#"{"at":"t","host":"h","event":"stop","result":"signal","code":"killed","status":"KILL","reason":null}"#
        );
        assert_eq!(
            stop_line("t", "h", "", "", "", "a \"b\"").to_json(),
            r#"{"at":"t","host":"h","event":"stop","result":null,"code":null,"status":null,"reason":"a \"b\""}"#
        );
    }

    #[test]
    fn a_reason_is_its_first_line() {
        assert_eq!(first_line(b"autopull: new\nsecond\n"), "autopull: new");
        assert_eq!(first_line(b"no newline"), "no newline");
        assert_eq!(first_line(b""), "");
    }

    #[test]
    fn a_repeat_of_the_last_failure_folds_with_a_count() {
        let stop = stop_line("t1", "h", "exit-code", "exited", "1", "");
        let rec = format!("{}\n{}\n", stop.to_json(), start_line("t2", "h").to_json());
        let new = stop_line("t3", "h", "exit-code", "exited", "1", "");
        let f = fold(&rec, &new).unwrap();
        assert_eq!(
            f.to_json(),
            r#"{"at":"t1","host":"h","event":"stop","result":"exit-code","code":"exited","status":"1","reason":null,"count":2,"last":"t3"}"#
        );
        let rec2 = format!("{}\n{}\n", f.to_json(), start_line("t4", "h").to_json());
        let f2 = fold(&rec2, &stop_line("t5", "h", "exit-code", "exited", "1", "")).unwrap();
        assert_eq!(f2.at("count").to_json(), "3");
        assert_eq!(f2.at("last").to_json(), r#""t5""#);
        assert_eq!(f2.at("at").to_json(), r#""t1""#);
    }

    #[test]
    fn no_fold_for_another_failure_another_host_or_text_that_is_not_json() {
        let stop = stop_line("t1", "h", "exit-code", "exited", "1", "");
        let rec = format!("{}\n{}\n", stop.to_json(), start_line("t2", "h").to_json());
        assert!(fold(&rec, &stop_line("t3", "h", "exit-code", "exited", "2", "")).is_none());
        let other = format!("{}\n{}\n", stop.to_json(), start_line("t2", "g").to_json());
        assert!(fold(
            &other,
            &stop_line("t3", "h", "exit-code", "exited", "1", "")
        )
        .is_none());
        let bad = format!("not json\n{}\n", start_line("t2", "h").to_json());
        assert!(fold(&bad, &stop).is_none());
        assert!(fold(&format!("{}\n", start_line("t2", "h").to_json()), &stop).is_none());
    }

    #[test]
    fn a_fold_replaces_the_last_two_lines_and_a_trim_keeps_the_last_500() {
        assert_eq!(folded_record("a\nb\nc\n", "F"), "a\nF\n");
        assert_eq!(folded_record("b\nc\n", "F"), "F\n");
        let rec: String = (1..=501).map(|i| format!("{i}\n")).collect();
        let t = trimmed(&rec);
        assert_eq!(t.lines().count(), KEEP);
        assert!(t.starts_with("2\n") && t.ends_with("501\n"));
    }

    #[test]
    fn the_reason_file_follows_the_bash_path_rule() {
        // Only the rule's shape: the env it reads belongs to the process, so it is not set here.
        assert!(reason_file("u.service").ends_with("/u.service"));
    }

    #[test]
    fn a_journal_stop_is_the_last_stop_with_its_exit_and_oomd_kill() {
        let entry = |t: i64, m: &str| {
            Value::obj(vec![
                ("__REALTIME_TIMESTAMP", json::text(&format!("{t}000000"))),
                ("MESSAGE", json::text(m)),
            ])
            .to_json()
        };
        let j = [
            entry(1798482088, "agent-web: board refresh slow"),
            entry(
                1798482089,
                "agent-web.service: systemd-oomd killed 77 process(es) in this unit.",
            ),
            entry(
                1798482090,
                "agent-web.service: Main process exited, code=killed, status=9/KILL",
            ),
            entry(
                1798482091,
                "agent-web.service: Failed with result 'signal'.",
            ),
        ]
        .join("\n");
        assert_eq!(
            journal_stop_line(&j, "h").unwrap().to_json(),
            r#"{"at":"2026-12-28T18:21:31Z","host":"h","event":"stop","result":"signal","code":"killed","status":"KILL","reason":null,"oomd_killed":77,"via":"journal"}"#
        );
        let exited = entry(1, "x: Main process exited, code=exited, status=1/FAILURE")
            + "\n"
            + &entry(2, "x: Failed with result 'exit-code'.");
        let line = journal_stop_line(&exited, "h").unwrap();
        assert_eq!(
            line.fields(&["code", "status", "oomd_killed"]).to_json(),
            r#"{"code":"exited","status":"1","oomd_killed":null}"#
        );
        assert!(journal_stop_line(&entry(1, "agent-web: listening"), "h").is_none());
    }

    #[test]
    fn only_this_hosts_last_start_reads_the_journal() {
        let start = |at: &str, h: &str| format!(r#"{{"at":"{at}","host":"{h}","event":"start"}}"#);
        let rec = format!(
            "{}\nnot json\n{}\n",
            start("2026-12-28T18:00:00Z", "h"),
            start("2026-12-28T19:00:00Z", "g")
        );
        assert_eq!(
            unstopped_start(&rec, "h"),
            crate::clock::iso_epoch("2026-12-28T18:00:00Z")
        );
        let stopped = format!(
            "{rec}{}\n",
            stop_line("t", "h", "success", "exited", "0", "").to_json()
        );
        assert_eq!(unstopped_start(&stopped, "h"), None);
    }
}
