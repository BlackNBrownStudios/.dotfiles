//! A fleet worker's agent-panel rows, each with what only that machine can read.
//!
//! On the worker, `agent-core hosts worker-panel` ([`main`]) prints its `agent-panel list --json`
//! rows, each with `git` (its checkout's facts), `wait` (its live processes) and `end` (how its
//! transcript ended, only when it ended on the CLI's own error). Its exit is agent-panel's: 3 is a
//! read with a gap, whose rows still print; any other failure prints nothing. A line that is no
//! object goes through as it came. fleet-sessions reads them in gitfacts.rs (worker_git_facts),
//! probes.rs (live_wait, detached_gate, gate_log_idle) and stops.rs.
//!
//! The machine that asks is `worker_rows.rs`.
//!
//! - `git`: `{in: "gone"}` when the cwd is missing, `{in: 0}` outside git, else `{in: 1, main,
//!   origin, branch, head, upstream, unpushed, ahead, based, head_at, ahead_paths, dirty}`. `main` is
//!   the repo's main checkout (a worker clones each repo at the path this machine has it, so it names
//!   the clone here), `unpushed` the commits on HEAD no remote ref holds, `based` says HEAD shares
//!   history with the base (so an `ahead` of 0 was measured), `head_at` HEAD's committer epoch.
//! - `wait`: `{procs: [[pid, seconds running, command line], ...], alone, log_min}`. A worker row's
//!   gate was never seen without them: 2026-11-29 razer unity-core-playground-agent-10 read STALLED
//!   1.7h while its local gate ran (ar-7461).

use super::{conf, empty_wakes, probes, waits};
use crate::checkout_work as work;
use crate::{claude_end::claude_end, rc_of, worker_rows::GAP};
use agent_core::forge::remote;
use agent_core::merge_proof::merge_proof_ref;
use fleet_base::json::{self, Value};
use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Rows built at once: one at a time, the workstation's 71 rows took 22.8 s of a razer pass, and
/// razer's ticks ran past fleet-state.service's 120 s timeout (2026-12-08, ar-8353).
const SHARDS: usize = 4; // mechanism: how a pass fits its unit's timeout, not a policy

/// The most ahead paths a row carries: superseded_here needs them for a draft branch, and a stale
/// clone far behind its base would ship thousands a row. Past it the list is empty, which holds the branch.
const AHEAD_PATHS_MAX: usize = 100; // limit(size): bounds one row's size, no work waits on it

/// The characters of a command line a row carries.
const CMD_MAX: usize = 500; // limit(size): bounds one row's size, no work waits on it

/// The transcript lines [`claude_end`] reads.
const END_LINES: usize = 100; // mechanism: claude_end's own window

/// The `agent-core` program: `hosts worker-panel` ([`main`]), which reads the sessions modules, and
/// [`crate::core_cli::run`] for the rest, so `core_cli` imports none of them.
pub fn front(args: &[String]) -> i32 {
    match args {
        [group, verb] if group == "hosts" && verb == "worker-panel" => main(),
        _ => crate::core_cli::run(args),
    }
}

/// `agent-core hosts worker-panel`.
pub fn main() -> i32 {
    let mut c = Command::new("agent-panel");
    c.args(["list", "--json"]).stdin(Stdio::null());
    c.stderr(Stdio::inherit());
    let (rc, panel) = match fleet_base::output(&mut c) {
        Ok(o) => (
            rc_of(o.status),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(e) => {
            eprintln!("worker-panel: agent-panel: {e}");
            return 127;
        }
    };
    if !matches!(rc, 0 | GAP) {
        return rc;
    }
    for row in facts(&panel) {
        println!("{row}");
    }
    rc
}

/// Each line of `panel` with its facts, in its order.
fn facts(panel: &str) -> Vec<String> {
    let lines: Vec<&str> = panel.lines().filter(|l| !l.is_empty()).collect();
    // One /proc read for every row's wait, taken before any row's git calls start.
    let snap = probes::Snap::at("");
    let (next, done) = (
        AtomicUsize::new(0),
        Mutex::new(vec![String::new(); lines.len()]),
    );
    std::thread::scope(|s| {
        for _ in 0..SHARDS {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(line) = lines.get(i) else { break };
                let row = with_facts(line, panel, &snap);
                done.lock().unwrap_or_else(|e| e.into_inner())[i] = row;
            });
        }
    });
    done.into_inner().unwrap_or_else(|e| e.into_inner())
}

fn with_facts(line: &str, panel: &str, snap: &probes::Snap) -> String {
    let Some(mut row) = json::parse(line).filter(|r| matches!(r, Value::Obj(_))) else {
        return line.to_string();
    };
    let cwd = row.str_at("cwd").to_string();
    let edited: Vec<String> = row
        .at("edited_files")
        .items()
        .iter()
        .map(Value::text)
        .collect();
    let wait = wait(
        &cwd,
        &row.at("pid").text(),
        row.str_at("target"),
        panel,
        snap,
    );
    let end = end(row.str_at("transcript"));
    row.put("git", git(&cwd, &edited.join("\n")));
    row.put("wait", wait);
    if let Some(e) = end {
        row.put("end", Value::Str(e));
    }
    row.to_json()
}

/// `<reason>\t<code or ->\t<minute>` when transcript `tx` ended on the CLI's own error line.
fn end(tx: &str) -> Option<String> {
    let tail = empty_wakes::tail_lines(Path::new(tx), END_LINES).join("\n");
    let e = claude_end(&tail)?;
    let code = if e.code.is_empty() { "-" } else { &e.code };
    Some(format!("{}\t{code}\t{}", e.reason, e.at))
}

/// `dir`'s default branch, of the remote that names its repo, as a ref name; empty when it has none.
/// Thinner than the default_base a local row reads, which needs gh and the fleet caches: a checkout
/// with both an origin and a Forgejo remote reads origin, so a repo whose canonical remote is not
/// origin can read more files ahead here.
fn base(dir: &str) -> String {
    merge_proof_ref(dir, &remote::name_remote(dir), "").unwrap_or_default()
}

/// The branch HEAD tracks, without its remote's name; empty when it tracks none.
fn upstream(dir: &str) -> String {
    let args = [
        "rev-parse",
        "--abbrev-ref",
        "--symbolic-full-name",
        "@{upstream}",
    ];
    let full = remote::git(dir, &args).unwrap_or_default();
    full.split_once('/')
        .map_or(full.clone(), |(_, b)| b.to_string())
}

fn git(dir: &str, edited: &str) -> Value {
    if dir.is_empty() || !Path::new(dir).is_dir() {
        return Value::obj(vec![("in", json::text("gone"))]);
    }
    let read = |args: &[&str]| remote::git(dir, args).unwrap_or_default();
    if remote::git(dir, &["rev-parse", "--git-dir"]).is_none() {
        return Value::obj(vec![("in", Value::Num(0.0))]);
    }
    let base_ref = base(dir);
    // A submodule's work is landed once its superproject's default branch pins it.
    let sup = read(&["rev-parse", "--show-superproject-working-tree"]);
    let sup_base = |_: &str| {
        if sup.is_empty() {
            String::new()
        } else {
            base(&sup)
        }
    };
    let w = work::work(dir, &base_ref, sup_base, edited, false, AHEAD_PATHS_MAX);
    let main = remote::main_checkout(dir).unwrap_or_default();
    let num = |t: String| t.parse::<f64>().ok();
    let based = remote::git_result(dir, &["merge-base", "HEAD", &base_ref]).is_ok();
    let strs = |v: Vec<String>| Value::Arr(v.into_iter().map(Value::Str).collect());
    Value::obj(vec![
        ("in", Value::Num(1.0)),
        ("main", json::text(&main.to_string_lossy())),
        (
            "origin",
            json::text(&bare_url(&remote::name_url(dir).unwrap_or_default())),
        ),
        (
            "branch",
            Value::Str(read(&["rev-parse", "--abbrev-ref", "HEAD"])),
        ),
        (
            "head",
            Value::Str(read(&["rev-parse", "-q", "--verify", "HEAD"])),
        ),
        ("upstream", json::text(&upstream(dir))),
        (
            "unpushed",
            Value::Num(
                num(read(&["rev-list", "--count", "HEAD", "--not", "--remotes"])).unwrap_or(0.0),
            ),
        ),
        ("ahead", json::count(w.ahead)),
        ("based", Value::Bool(based)),
        (
            "head_at",
            json::num_or_null(num(read(&["log", "-1", "--format=%ct", "HEAD"]))),
        ),
        ("ahead_paths", strs(w.ahead_paths)),
        ("dirty", strs(w.dirty)),
    ])
}

/// `url` with no `user[:secret]@`: a credential in an https remote stays on the worker, since the
/// rows are published (worker-panel.json).
fn bare_url(url: &str) -> String {
    match url.split_once("://") {
        Some((scheme, rest)) => {
            let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
            let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
            format!("{scheme}://{host}{path}")
        }
        None => url.to_string(),
    }
}

fn wait(cwd: &str, pid: &str, target: &str, panel: &str, snap: &probes::Snap) -> Value {
    let there = !cwd.is_empty() && Path::new(cwd).is_dir();
    let (mut procs, mut log_min) = (Vec::new(), None);
    if there {
        let lines = snap.procs(cwd, pid);
        let lines: Vec<(&str, &str)> = lines.lines().filter_map(|l| l.split_once('\t')).collect();
        let pids: Vec<&str> = lines.iter().map(|(p, _)| *p).collect();
        let ages: HashMap<String, u64> = if pids.is_empty() {
            HashMap::new()
        } else {
            let ages = probes::ps_ages(&pids);
            ages.into_iter().map(|(age, p)| (p, age)).collect()
        };
        // A process gone since the snapshot has no age, and drops out.
        procs = lines
            .iter()
            .filter_map(|(p, cmd)| {
                let (age, id) = (*ages.get(*p)? as f64, p.parse().ok()?);
                let cmd = cmd.chars().take(CMD_MAX).collect();
                Some(Value::Arr(vec![
                    Value::Num(id),
                    Value::Num(age),
                    Value::Str(cmd),
                ]))
            })
            .collect();
        let now = fleet_base::clock::now();
        let logs = conf::ENV.value("FLEET_GATE_LOGS");
        log_min = probes::gate_log_min(&waits::toplevel(cwd), &logs, &[], now);
    }
    let home = fleet_base::var("HOME");
    let alone = there && probes::checkout_alone(cwd, target, panel, &home);
    Value::obj(vec![
        ("procs", Value::Arr(procs)),
        ("alone", Value::Bool(alone)),
        ("log_min", json::num_or_null(log_min.map(|m| m as f64))),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remotes_credential_stays_on_the_worker() {
        for (url, want) in [
            (
                "https://u:tok@github.com/o/r.git",
                "https://github.com/o/r.git",
            ),
            (
                "https://github.com/o/r@v1.git",
                "https://github.com/o/r@v1.git",
            ),
            ("ssh://git@forge:2222/o/r.git", "ssh://forge:2222/o/r.git"),
            ("git@github.com:o/r.git", "git@github.com:o/r.git"),
        ] {
            assert_eq!(bare_url(url), want);
        }
    }

    #[test]
    fn rows_keep_the_panels_order_and_a_line_that_is_no_row_passes_through() {
        let panel: String = (0..9)
            .map(|i| format!("{{\"session_id\":\"s{i}\",\"cwd\":\"/nonexistent/{i}\"}}\n"))
            .chain(["not a row\n".to_string()])
            .collect();
        let got = facts(&panel);
        assert_eq!(got.len(), 10);
        for (i, row) in got[..9].iter().enumerate() {
            let want = format!(
                r#"{{"session_id":"s{i}","cwd":"/nonexistent/{i}","git":{{"in":"gone"}},"wait":{{"procs":[],"alone":false,"log_min":null}}}}"#
            );
            assert_eq!(row, &want);
        }
        assert_eq!(got[9], "not a row");
    }
}
