//! agent-codex: run a queue item on the Codex CLI, claim its thread, and salvage what it leaves. The
//! usage text below is what the bare command prints.

use crate::json::{self, Value};
use crate::{rc_of, signals, var};
use agent_core::cmd::stdout_of;
use agent_core::forge::remote::git;
use agent_core::merge_proof::{env_branch, env_remote, merge_proof_ref};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

const USAGE: &str = "agent-codex - run a queue item on the Codex CLI.

  agent-codex run [codex exec args...]   codex exec --json in this pane: claims the thread on
                                         $AGENT_QUEUE_ITEM when it starts (the outcome join),
                                         prints messages and commands as they finish; one in which
                                         codex names no thread (no login on the host) records
                                         end_reason refused, so reap does not read it as stopped
  agent-codex resume [--salvage BRANCH@SHA] THREAD [codex exec resume args...] [PROMPT]
                                         the same for `codex exec resume`: that thread goes on,
                                         here, once --salvage's branch is checked out at its SHA

A run that ends with its item still open and no PR on it (a canary excepted) saves its work, also
when its timeout or a closed pane signals it: uncommitted changes are committed (the repo's hooks
run) and HEAD, unless a branch on origin already holds it, goes to salvage/<slug>; the item records
`salvage: <branch>@<sha>`, so a resume in another worktree starts from it (fleet-dispatch
resume_thread). Whether the ChatGPT plan has room is `claude-acct room --source codex`, the one
reader of it.";

/// How codex's run ended: its exit, the thread it named (empty for none) and whether that thread is
/// already on the item.
struct Run {
    rc: i32,
    tid: String,
    claimed: bool,
}

/// What a codex event line prints, None for a line that says nothing. A line jq cannot read as an
/// event goes through as written.
fn show_line(line: &str) -> Option<String> {
    if !line.starts_with('{') {
        return Some(line.to_string());
    }
    let Some(ev) = json::parse(line) else {
        return Some(line.to_string());
    };
    if ev.str_at("type") != "item.completed" {
        return None;
    }
    let item = ev.at("item");
    if !matches!(item, Value::Obj(_) | Value::Null) {
        return Some(line.to_string());
    }
    match item.str_at("type") {
        "agent_message" => Some(format!("\n{}\n", item.at("text").text())),
        "command_execution" => Some(format!(
            "$ {} (exit {})",
            item.at("command").text(),
            item.at("exit_code").text()
        )),
        "file_change" => {
            let paths: Vec<String> = item
                .at("changes")
                .items()
                .iter()
                .map(|c| json::join_cell(c.at("path")))
                .collect();
            Some(format!("~ {}", paths.join(" ")))
        }
        _ => None,
    }
}

/// One line to the pane. A closed pane (EPIPE: Rust ignores SIGPIPE, so println! would panic) is
/// dropped, so the run still records its thread and salvages.
fn show(line: &str) {
    let _ = writeln!(std::io::stdout(), "{line}");
}

/// `agent-queue ARGS` with stdout shut, whether it succeeded; its stderr shows.
fn queue_ok(args: &[&str]) -> bool {
    let mut c = Command::new("agent-queue");
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null());
    crate::status(&mut c).is_ok_and(|s| s.success())
}

/// The item's row as `agent-queue show --json` gives it.
fn item_row(item: &str) -> Option<Value> {
    json::parse(&stdout_of(
        Command::new("agent-queue").args(["show", item, "--json"]),
    )?)
}

/// `git ARGS` with its output shown, whether it succeeded.
fn git_ok(args: &[&str]) -> bool {
    let mut c = Command::new("git");
    c.args(args).stdin(Stdio::null());
    crate::status(&mut c).is_ok_and(|s| s.success())
}

/// codex exec with `args` (--json among them), its events printed as they finish. The thread it names
/// is claimed on the item at once (the outcome join). codex gets no stdin, so the claim cannot eat its events.
fn stream(args: &[String]) -> Run {
    let item = var("AGENT_QUEUE_ITEM");
    let bin = crate::var_or("CODEX_BIN", "codex");
    let mut run = Run {
        rc: 0,
        tid: String::new(),
        claimed: false,
    };
    // One pipe for both of codex's streams, as `2>&1`.
    let Ok((rd, wr)) = std::io::pipe() else {
        return Run { rc: 1, ..run };
    };
    let mut cmd = Command::new(&bin);
    cmd.arg("exec").args(args).stdin(Stdio::null());
    let Ok(out) = wr.try_clone() else {
        return Run { rc: 1, ..run };
    };
    cmd.stdout(out).stderr(wr);
    let child = crate::spawn(&mut cmd);
    drop(cmd); // the parent's copies of the write end, or the read below never ends
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            eprintln!("agent-codex: {bin}: {e}");
            return Run {
                rc: crate::exec_rc(&e),
                ..run
            };
        }
    };
    let mut reader = BufReader::new(rd);
    let mut buf = Vec::new();
    while reader.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
        let text = String::from_utf8_lossy(&buf);
        let line = text.strip_suffix('\n').unwrap_or(&text);
        if line.starts_with("{\"type\":\"thread.started\"") {
            run.tid = json::parse(line)
                .map(|e| e.at("thread_id").text())
                .unwrap_or_default();
            show(&format!("codex thread {}", run.tid));
            if !item.is_empty() && !run.tid.is_empty() {
                run.claimed = queue_ok(&["claim", &item, "--sid", &run.tid]);
                if !run.claimed {
                    eprintln!(
                        "agent-codex: could not claim {} on {item}; tried again when codex ends",
                        run.tid
                    );
                }
            }
        } else if let Some(s) = show_line(line) {
            show(&s);
        }
        buf.clear();
    }
    run.rc = child.wait().map_or(1, rc_of);
    run
}

/// Exits that mean codex's timeout or a signal ended the run, which the classifiers read.
const SIGNALLED: [i32; 5] = [0, 124, 129, 137, 143];

/// The run ended: reap reads how it ended from the rollout of a thread on the item's sessions:, and
/// with none it records stopped. So a thread the claim in `stream` missed is claimed now, and a
/// `refused` an earlier call left goes. A run in which codex named no thread and failed on its own
/// records end_reason refused (no login on the host: ar-9391), which item_end reads ahead of any
/// older run's thread. Says why when it cannot; never fails the run.
fn record_thread(item: &str, run: &Run) {
    if item.is_empty() {
        return;
    }
    if !run.tid.is_empty() {
        if !run.claimed && !queue_ok(&["claim", item, "--sid", &run.tid]) {
            eprintln!("agent-codex: could not claim thread {} on {item}; reap will read no rollout for this run", run.tid);
            return;
        }
        let refused = item_row(item).is_some_and(|r| r.str_at("end_reason") == "refused");
        if refused && !queue_ok(&["set", item, "end_reason="]) {
            eprintln!("agent-codex: could not clear the refused an earlier call left on {item}");
        }
    } else if !SIGNALLED.contains(&run.rc) && !queue_ok(&["set", item, "end_reason=refused"]) {
        eprintln!(
            "agent-codex: codex named no thread, and {item} could not record end_reason refused"
        );
    }
}

/// Whether a run's item is worth salvaging for: open, no PR, and no canary (replayed and scored on
/// its tree, never resumed).
fn salvageable(row: &Value) -> bool {
    row.str_at("state") != "done" && row.str_at("pr").is_empty() && row.str_at("from") != "canary"
}

/// The run ended: when its item is still open with no PR and this checkout holds work the trunk
/// lacks, record where it is on origin, pushing it to salvage/<slug> when no branch there has it.
/// Says why when it cannot; never fails the run.
fn salvage(item: &str) {
    if item.is_empty()
        || !item_row(item).is_some_and(|r| salvageable(&r))
        || git(".", &["rev-parse", "--is-inside-work-tree"]).is_none()
    {
        return;
    }
    let trunk =
        merge_proof_ref(".", &env_remote(), &env_branch()).unwrap_or_else(|| "origin/main".into());
    if git(".", &["status", "--porcelain"]).is_some_and(|s| !s.is_empty()) {
        let msg = format!("salvage: {item}, left uncommitted when its codex run ended");
        if !(git_ok(&["add", "-A"]) && git_ok(&["commit", "-q", "-m", &msg])) {
            eprintln!("agent-codex: could not commit the work of {item}; nothing salvaged");
            return;
        }
    }
    if git(".", &["rev-list", "-n", "1", "HEAD", "--not", &trunk]).is_none_or(|s| s.is_empty()) {
        return;
    }
    let Some(sha) = git(".", &["rev-parse", "HEAD"]) else {
        return;
    };
    // A branch the run pushed itself (its PR's) already holds the work: point at it, push no copy.
    let held = git(
        ".",
        &[
            "for-each-ref",
            "--contains",
            "HEAD",
            "--format=%(refname:lstrip=3)",
            "refs/remotes/origin",
        ],
    )
    .and_then(|s| s.lines().find(|l| *l != "HEAD").map(str::to_string));
    let branch = match held {
        Some(b) => b,
        None => {
            let branch = format!("salvage/{item}");
            if !git_ok(&["push", "-q", "origin", &format!("HEAD:refs/heads/{branch}")]) {
                eprintln!("agent-codex: could not push the work of {item} to {branch}");
                return;
            }
            branch
        }
    };
    if !queue_ok(&["set", item, &format!("salvage={branch}@{sha}")]) {
        eprintln!("agent-codex: pushed {branch}, but could not record it on {item}");
    }
    show(&format!(
        "salvaged {item} to {branch} at {}",
        json::head(&sha, 12)
    ));
}

/// `<branch>@<sha>` checked out in this clean worktree's own branch (another worktree may still hold
/// <branch>), fetched from origin. The resumed thread must not redo work it already did, or build on
/// a tree that lacks it.
fn checkout(spec: &str) -> Result<(), i32> {
    let (branch, sha) = spec.rsplit_once('@').unwrap_or((spec, spec));
    let cur = git(".", &["branch", "--show-current"]).unwrap_or_default();
    let switch: Vec<&str> = if cur.is_empty() {
        vec!["switch", "-q", "--detach", sha]
    } else {
        vec!["switch", "-q", "-C", &cur, sha]
    };
    let clean = git(".", &["status", "--porcelain"]).is_none_or(|s| s.is_empty());
    if clean
        && git_ok(&["fetch", "-q", "origin", &format!("refs/heads/{branch}")])
        && git_ok(&switch)
    {
        return Ok(());
    }
    eprintln!(
        "agent-codex: this worktree is not {branch} at {}; not resuming",
        json::head(sha, 12)
    );
    Err(2)
}

/// Run a codex stream, record its thread, salvage, and give codex's exit.
fn finish(args: Vec<String>, thread: Option<&str>) -> i32 {
    let item = var("AGENT_QUEUE_ITEM");
    // codex and its timeout signal the whole group: codex ends, and this goes on to salvage.
    signals::catch(&[signals::SIGTERM, signals::SIGHUP]);
    let mut run = stream(&args);
    // A resume that ran is its thread's, whether or not codex named it again; one that failed naming none was turned away.
    if let (0, true, Some(t)) = (run.rc, run.tid.is_empty(), thread) {
        run.tid = t.to_string();
    }
    record_thread(&item, &run);
    salvage(&item);
    run.rc
}

pub fn main(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("run") => finish([&["--json".to_string()][..], &args[1..]].concat(), None),
        Some("resume") => {
            let mut rest = &args[1..];
            if rest.first().is_some_and(|a| a == "--salvage") {
                let Some(spec) = rest.get(1).filter(|s| !s.is_empty()) else {
                    eprintln!("agent-codex: 2: --salvage needs <branch>@<sha>");
                    return 1;
                };
                if let Err(rc) = checkout(spec) {
                    return rc;
                }
                rest = &rest[2..];
            }
            let Some(thread) = rest.first().filter(|t| !t.is_empty()) else {
                eprintln!("agent-codex resume: no thread id");
                return 2;
            };
            finish(
                [&["resume".to_string(), "--json".to_string()][..], rest].concat(),
                Some(thread),
            )
        }
        _ => {
            println!("{USAGE}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_print_as_jq_showed_them() {
        let msg = r#"{"type":"item.completed","item":{"type":"agent_message","text":"hi"}}"#;
        assert_eq!(show_line(msg).as_deref(), Some("\nhi\n"));
        let cmd = r#"{"type":"item.completed","item":{"type":"command_execution","command":"ls","exit_code":0}}"#;
        assert_eq!(show_line(cmd).as_deref(), Some("$ ls (exit 0)"));
        let files = r#"{"type":"item.completed","item":{"type":"file_change","changes":[{"path":"a"},{"path":"b"}]}}"#;
        assert_eq!(show_line(files).as_deref(), Some("~ a b"));
        assert_eq!(show_line(r#"{"type":"turn.started"}"#), None);
        assert_eq!(
            show_line(r#"{"type":"item.completed","item":{"type":"reasoning"}}"#),
            None
        );
    }

    #[test]
    fn what_is_not_an_event_goes_through() {
        assert_eq!(
            show_line("Error: Not logged in.").as_deref(),
            Some("Error: Not logged in.")
        );
        assert_eq!(show_line("{broken").as_deref(), Some("{broken"));
        let odd = r#"{"type":"item.completed","item":"x"}"#;
        assert_eq!(show_line(odd).as_deref(), Some(odd));
    }

    #[test]
    fn only_an_open_item_with_no_pr_that_is_no_canary_is_salvaged() {
        let row = |s: &str| json::parse(s).unwrap();
        assert!(salvageable(&row(r#"{"state":"running"}"#)));
        assert!(salvageable(&row(
            r#"{"state":"running","pr":null,"from":""}"#
        )));
        assert!(!salvageable(&row(r#"{"state":"done"}"#)));
        assert!(!salvageable(&row(r#"{"state":"running","pr":"a/b#4"}"#)));
        assert!(!salvageable(&row(r#"{"state":"running","from":"canary"}"#)));
    }

    #[test]
    fn a_run_a_signal_or_timeout_ended_is_not_refused() {
        for rc in [0, 124, 129, 137, 143] {
            assert!(SIGNALLED.contains(&rc));
        }
        assert!(!SIGNALLED.contains(&1));
    }
}
