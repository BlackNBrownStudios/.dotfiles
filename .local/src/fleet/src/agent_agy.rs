//! agent-agy: run the Antigravity CLI (agy) headless for fleet-dispatch, and keep what it said.
//! The usage text below is what a bad call prints, to stderr.

use fleet_base::json::{self, Value};
use fleet_base::rc_of;
use fleet_base::signals;
use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

const USAGE: &str = "agent-agy - run the Antigravity CLI (agy) headless for fleet-dispatch, and keep what it said.

  agent-agy run --log FILE -- CMD...

CMD is the jailed agy line fleet-dispatch gateway.rs builds (env -i ... srt --settings F -- agy
--output-format stream-json ... -p BRIEF). agent-agy runs outside that jail, so FILE stays masked
from the run. FILE gets a start line, agy's stdout as written, each stderr line as
{\"event\":\"stderr\",\"text\"} (agy names a quota or provider fault only there) and an exit line with
the status; agy-result.jq reads it for why the run ended, session outcomes (fleet src/session_outcomes/headless/agy.rs) for what it did. The pane
shows a readable trace. Exit status is CMD's.";

/// One epoch second, for the start and exit lines.
fn now() -> i64 {
    fleet_base::clock::now_f64() as i64
}

/// The readable line agy's stream line says, None for a step that says nothing.
fn show_line(line: &str) -> Option<String> {
    let ev = json::parse(line).filter(|v| matches!(v, Value::Obj(_)))?;
    let q = Value::Str("?".into());
    let empty = Value::Str(String::new());
    let (init, step, res) = (ev.at("init"), ev.at("step_update"), ev.at("result"));
    match ev.str_at("event") {
        "init" => Some(format!(
            "agy {} in {}, conversation {}",
            init.or("model", &q).text(),
            init.or("cwd", &q).text(),
            ev.or("conversation_id", &q).text()
        )),
        "step_update" if step.str_at("state") == "DONE" && step.str_at("step_type") == "tool" => {
            let cl = step.dig(&["tool_info", "parameters", "CommandLine"]);
            let cmd = if cl.truthy() {
                cl.text()
            } else {
                String::new()
            };
            Some(format!(
                "  {}: {}",
                step.at("tool_name").text(),
                json::head(&cmd, 200)
            ))
        }
        "result" => Some(format!(
            "{} {}\n{}",
            res.at("status").text(),
            res.or("finished_reason", &empty).text(),
            res.or("response", res.or("error", &empty)).text()
        )),
        _ => None,
    }
}

/// The start line, a stderr line or the exit line of the log.
fn event(kind: &str, rest: &str) -> String {
    format!("{{\"event\":{}{rest}}}", json::quote(kind))
}

/// `run --log FILE -- CMD...`: CMD's stdout kept in FILE as written and shown readable, its stderr
/// lines and its exit appended. fleet-dispatch's timeout signals the whole group: agy ends its turn,
/// and this stays to write the exit line. Exit is CMD's.
fn run(log: &str, cmd: &[String]) -> std::io::Result<i32> {
    // The jail's TMPDIR (CMD's absolute TMPDIR=, gateway.rs Jail) is pruned of finished runs'
    // entries first: a dispatched run never passes agentctl-run's sandbox, so nothing else empties
    // it (ar-12060). A CMD that sets none, a hand run, prunes nothing.
    if let Some(tmp) = cmd
        .iter()
        .find_map(|a| a.strip_prefix("TMPDIR=").filter(|t| t.starts_with('/')))
    {
        crate::run::harness::tmp_prune(std::path::Path::new(tmp));
    }
    if let Some(dir) = std::path::Path::new(log)
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
    {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(log, event("start", &format!(",\"at\":{}", now())) + "\n")?;
    // stderr goes to its own file and joins the log at the end: two writers on one file could split a long stdout line.
    let err = format!("{log}.stderr");
    signals::catch(&[signals::SIGTERM, signals::SIGINT, signals::SIGHUP]);
    let mut c = Command::new(&cmd[0]);
    c.args(&cmd[1..])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(std::fs::File::create(&err)?);
    let mut out = OpenOptions::new().append(true).open(log)?;
    let (rc, cut) = wait_logged(&mut c, log, &mut out);
    let text = String::from_utf8_lossy(&std::fs::read(&err).unwrap_or_default()).into_owned();
    let _ = std::fs::remove_file(&err);
    // A log that cannot take even the exit line still exits CMD's status: the caller reads it.
    if let Err(e) = finish(&mut out, &text, rc, cut) {
        eprintln!("agent-agy: {log}: no exit line: {e}");
    }
    Ok(rc)
}

/// CMD's stderr lines, then the exit line. `cut`: the stdout pump's last write failed, maybe mid-line.
/// A stderr line that fails to write ends the stderr lines but never the exit line: the exit line is
/// the record agy-result.jq reads. After a failed write the next line starts on a fresh line, so the
/// cut one is skipped and the exit line still parses.
fn finish(out: &mut impl Write, stderr: &str, rc: i32, mut cut: bool) -> std::io::Result<()> {
    let fresh = |cut: bool| if cut { "\n" } else { "" };
    for l in stderr.lines() {
        let line = event("stderr", &format!(",\"text\":{}", json::quote(l)));
        if let Err(e) = out.write_all(format!("{}{line}\n", fresh(cut)).as_bytes()) {
            eprintln!("agent-agy: a stderr line: {e}");
            cut = true;
            break;
        }
        cut = false;
    }
    let exit = event("exit", &format!(",\"rc\":{rc},\"at\":{}", now()));
    out.write_all(format!("{}{exit}\n", fresh(cut)).as_bytes())
}

/// Run `c`, its stdout pumped into `out` and the pane, and give its exit and whether a log write
/// failed (its line maybe cut). A log write error still waits for CMD, so the caller writes what it
/// can: the exit line is the record.
fn wait_logged(c: &mut Command, log: &str, out: &mut std::fs::File) -> (i32, bool) {
    match fleet_base::spawn(c) {
        Ok(mut child) => {
            let pumped = pump(
                child.stdout.take().expect("piped"),
                out,
                &mut std::io::stdout(),
            );
            if let Err(e) = &pumped {
                eprintln!("agent-agy: {log}: {e}");
            }
            (child.wait().map_or(1, rc_of), pumped.is_err())
        }
        Err(e) => {
            eprintln!("agent-agy: {}: {e}", c.get_program().to_string_lossy());
            (fleet_base::exec_rc(&e), false)
        }
    }
}

/// CMD's stdout into the log as written, each line shown readable on `pane` as it comes.
fn pump(
    stdout: impl std::io::Read,
    out: &mut impl Write,
    pane: &mut impl Write,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stdout);
    let mut buf = Vec::new();
    while reader.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
        // A last line cut short by a kill is ended here, so the lines appended after it stay whole.
        if !buf.ends_with(b"\n") {
            buf.push(b'\n');
        }
        out.write_all(&buf)?;
        let text = String::from_utf8_lossy(&buf);
        // A closed pane (EPIPE; Rust ignores SIGPIPE) is dropped, so the log keeps its exit line.
        if let Some(s) = show_line(text.trim_end_matches('\n')) {
            let _ = writeln!(pane, "{s}");
        }
        buf.clear();
    }
    Ok(())
}

pub fn main(args: &[String]) -> i32 {
    let usage = || {
        eprintln!("{USAGE}");
        2
    };
    let mut rest = match args.split_first() {
        Some((v, r)) if v == "run" => r,
        _ => return usage(),
    };
    let mut log = "";
    while let Some((a, r)) = rest.split_first() {
        match a.as_str() {
            "--log" => {
                log = r.first().map_or("", String::as_str);
                rest = r.get(1..).unwrap_or(&[]);
            }
            "--" => {
                rest = r;
                break;
            }
            _ => return usage(),
        }
    }
    if log.is_empty() || rest.is_empty() {
        return usage();
    }
    run(log, rest).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trace_says_each_step() {
        let init = r#"{"event":"init","conversation_id":"c1","init":{"model":"flash","cwd":"/w"}}"#;
        assert_eq!(
            show_line(init).as_deref(),
            Some("agy flash in /w, conversation c1")
        );
        assert_eq!(
            show_line(r#"{"event":"init"}"#).as_deref(),
            Some("agy ? in ?, conversation ?")
        );
        let step = r#"{"event":"step_update","step_update":{"state":"DONE","step_type":"tool","tool_name":"run","tool_info":{"parameters":{"CommandLine":"ls"}}}}"#;
        assert_eq!(show_line(step).as_deref(), Some("  run: ls"));
        let long = format!(
            r#"{{"event":"step_update","step_update":{{"state":"DONE","step_type":"tool","tool_name":"t","tool_info":{{"parameters":{{"CommandLine":"{}"}}}}}}}}"#,
            "x".repeat(300)
        );
        assert_eq!(show_line(&long).unwrap().len(), "  t: ".len() + 200);
        let res = r#"{"event":"result","result":{"status":"success","finished_reason":"stop","response":"done"}}"#;
        assert_eq!(show_line(res).as_deref(), Some("success stop\ndone"));
        let bad = r#"{"event":"result","result":{"status":"error","error":"quota"}}"#;
        assert_eq!(show_line(bad).as_deref(), Some("error \nquota"));
    }

    #[test]
    fn a_line_that_is_no_event_says_nothing() {
        assert_eq!(show_line("not json"), None);
        assert_eq!(show_line("[1]"), None);
        assert_eq!(
            show_line(r#"{"event":"step_update","step_update":{"state":"RUNNING"}}"#),
            None
        );
    }

    #[test]
    fn the_log_lines_have_jqs_shape() {
        assert_eq!(event("start", ",\"at\":5"), r#"{"event":"start","at":5}"#);
        assert_eq!(
            event("stderr", &format!(",\"text\":{}", json::quote("a\"b"))),
            r#"{"event":"stderr","text":"a\"b"}"#
        );
    }

    #[test]
    fn a_log_keeps_stdout_stderr_and_the_exit() {
        let dir = std::env::temp_dir().join(format!("agent-agy-{}", std::process::id()));
        let log = dir.join("sub/run.jsonl");
        let cmd: Vec<String> = [
            "sh",
            "-c",
            "echo '{\"event\":\"init\"}'; echo oops >&2; exit 3",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(run(log.to_str().unwrap(), &cmd).unwrap(), 3);
        let text = std::fs::read_to_string(&log).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with(r#"{"event":"start","at":"#));
        assert_eq!(lines[1], r#"{"event":"init"}"#);
        assert_eq!(lines[2], r#"{"event":"stderr","text":"oops"}"#);
        assert!(lines[3].starts_with(r#"{"event":"exit","rc":3,"at":"#));
        assert!(!dir.join("sub/run.jsonl.stderr").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A pane that refuses every write, as a closed one does.
    struct Closed;
    impl Write for Closed {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_closed_pane_still_logs_every_line() {
        let src = "{\"event\":\"init\"}\nplain\n";
        let mut log = Vec::new();
        pump(src.as_bytes(), &mut log, &mut Closed).unwrap();
        assert_eq!(String::from_utf8(log).unwrap(), src);
    }

    /// A log that refuses its first `fail` writes, as a full disk does, then keeps what comes.
    struct Flaky {
        fail: usize,
        kept: Vec<u8>,
    }
    impl Write for Flaky {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if self.fail > 0 {
                self.fail -= 1;
                // half the line lands, then the write fails, as ENOSPC mid-line does
                self.kept.extend_from_slice(&b[..b.len() / 2]);
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            self.kept.extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_failed_stderr_write_still_writes_the_exit_line() {
        let mut log = Flaky {
            fail: 1,
            kept: Vec::new(),
        };
        finish(&mut log, "first\nsecond\n", 7, false).unwrap();
        let text = String::from_utf8(log.kept).unwrap();
        let last = text.lines().last().unwrap();
        assert!(
            last.starts_with(r#"{"event":"exit","rc":7,"at":"#),
            "{text}"
        );
        assert!(
            json::parse(last).is_some(),
            "the exit line is glued to a cut line: {text}"
        );
        // negative control: a log that takes every write keeps each stderr line, then the exit
        let mut ok = Flaky {
            fail: 0,
            kept: Vec::new(),
        };
        finish(&mut ok, "first\nsecond\n", 7, false).unwrap();
        let text = String::from_utf8(ok.kept).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], r#"{"event":"stderr","text":"first"}"#);
        assert_eq!(lines[1], r#"{"event":"stderr","text":"second"}"#);
        assert!(lines[2].starts_with(r#"{"event":"exit","rc":7,"at":"#) && lines.len() == 3);
    }

    #[test]
    fn after_a_cut_stdout_write_the_exit_line_starts_fresh() {
        let mut log = Flaky {
            fail: 0,
            kept: b"{\"event\":\"res".to_vec(),
        };
        finish(&mut log, "", 1, true).unwrap();
        let text = String::from_utf8(log.kept).unwrap();
        let last = text.lines().last().unwrap();
        assert!(
            json::parse(last).is_some_and(|v| v.str_at("event") == "exit"),
            "{text}"
        );
    }

    #[test]
    fn a_cut_last_stdout_line_is_ended_so_the_exit_line_stays_whole() {
        let mut log = Vec::new();
        pump(
            "{\"event\":\"init\"}\n{\"event\":\"resu".as_bytes(),
            &mut log,
            &mut Vec::new(),
        )
        .unwrap();
        assert_eq!(
            String::from_utf8(log).unwrap(),
            "{\"event\":\"init\"}\n{\"event\":\"resu\n"
        );
    }

    /// A dir under the temp dir with an entry last touched two days ago, `old`, and a fresh one.
    fn stale_tmp(name: &str) -> std::path::PathBuf {
        let t = std::env::temp_dir().join(format!("agent-agy-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(t.join("old")).unwrap();
        std::fs::create_dir_all(t.join("live")).unwrap();
        let then = std::time::SystemTime::now() - std::time::Duration::from_secs(48 * 3600);
        std::fs::File::open(t.join("old"))
            .unwrap()
            .set_modified(then)
            .unwrap();
        t
    }

    #[test]
    fn the_jail_tmpdir_is_pruned_before_the_run() {
        // a dispatched run never passes agentctl-run's sandbox (ar-12060)
        let t = stale_tmp("jail");
        let log = t.with_extension("jsonl");
        let tmp = format!("TMPDIR={}", t.display());
        let cmd = ["env", &tmp, "sh", "-c", "ls \"$TMPDIR\""]
            .map(String::from)
            .to_vec();
        assert_eq!(run(log.to_str().unwrap(), &cmd).unwrap(), 0);
        assert!(!t.join("old").exists() && t.join("live").is_dir());
        let text = std::fs::read_to_string(&log).unwrap();
        assert!(text.lines().any(|l| l == "live") && !text.lines().any(|l| l == "old"));
        let _ = (std::fs::remove_dir_all(&t), std::fs::remove_file(&log));
    }

    #[test]
    fn a_relative_tmpdir_prunes_nothing() {
        // negative control: a hand run's relative TMPDIR is left alone
        let t = stale_tmp("hand");
        let log = t.with_extension("jsonl");
        let cmd = ["env", "TMPDIR=old", "true"].map(String::from).to_vec();
        assert_eq!(run(log.to_str().unwrap(), &cmd).unwrap(), 0);
        assert!(t.join("old").is_dir());
        let _ = (std::fs::remove_dir_all(&t), std::fs::remove_file(&log));
    }

    #[test]
    fn a_bad_call_is_usage() {
        let a = |v: &[&str]| main(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(a(&[]), 2);
        assert_eq!(a(&["run", "--log", "x"]), 2);
        assert_eq!(a(&["run", "--", "true"]), 2);
        assert_eq!(a(&["run", "--bogus"]), 2);
    }
}
