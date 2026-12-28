//! pool-test-failures sync - the runner pool's failing-test ledger, read from each red Tests run's
//! summary artifacts. pool-test-failures drop - remove it (fleet-lease renew, off the fleet holder).
//! pool-test-failures cases <dir> - the failed cases the summaries under <dir> name.
//!
//! A local gate writes ~/.local/state/unity-test-runs/test-failures.tsv (playground
//! scripts/test/slots.sh). A gate on the runner pool (playground #1256) leaves its names only in its
//! artifacts, as summary.txt files: playmode-summary (a full run), playmode-shard-<n> (each shard; a
//! scoped gate uploads no playmode-summary, test.yml) and editmode-summary. Each FAIL line ends in a
//! tab, "cases:", and each failed case after a tab (playground scripts/test/failed-cases.py). A class
//! run alone after its batch adds a tab, "batch:", and the cases it failed in the batch (playground
//! scripts/test/suite.sh); those did not fail it, so reading stops there (ucp-4480).
//! sync appends one line per failed case per run to pool-failures.tsv beside the local ledger, in its
//! columns: the epoch the run ended, the local worktree on that branch (- when none), the branch,
//! the full test name. fleet-sessions reads both ledgers for its SHARED rows.
//!
//! fleet-state.service runs it before each tick: GitHub has no event a user unit can await. Each run
//! is read once (its id and attempt go to pool-runs.seen), so a minute with no new red costs one call.
//! Summaries come from the home artifact store, through the lister the project's project-map.json tracker
//! declares (artifactStore, in the clone, run as hub-core run_page does); GitHub holds none since
//! unity-core-playground #3063.
//! Env: POOL_FAILURES_PROJECT (project-map.json name, default unity-core-playground; its checkout's
//! origin is the repo read), POOL_FAILURES_WORKFLOW (test.yml), UNITY_POOL_FAILURES (the ledger).
//! Exit: 0 read (or another sync holds the lock), 1 gh could not list the runs, 2 usage, no checkout, or no
//! artifactStore lister declared or in it.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use crate::release_state::scope;

const TOOL: &str = "pool-test-failures";
const RUNS: usize = 20; // mechanism: red runs listed per sync; a new one is read once, so this only bounds a backfill
const GH_SECS: u64 = 30; // mechanism: guard on each gh call
const SYNC_SECS: u64 = 60; // mechanism: guard on the whole sync: the unit's TimeoutStartSec of 120 must leave the tick its time
const MAX_AGE_H: u64 = 24; // limit(size): a red run older than this is not read: SHARED looks at 2h, so a backfill past a day is waste
const TRIES: usize = 3; // mechanism: a run whose artifacts fail to read this many times is given up as read
const KEEP_DAYS: i64 = 7; // mechanism: ledger lines older than this are dropped when a sync writes
const SEEN_KEEP: usize = RUNS * 10; // mechanism: the seen lists keep the runs a listing can still return
const USAGE: &str = "usage: pool-test-failures sync | cases <artifact dir> | drop";

/// The check as `.local/bin/pool-test-failures` runs it: `args` after the name, the exit code.
pub fn cli(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("sync") => sync(),
        Some("cases") => match args.get(1) {
            Some(d) if Path::new(d).is_dir() => {
                for c in failed_cases(Path::new(d)) {
                    println!("{c}");
                }
                0
            }
            _ => die("usage: pool-test-failures cases <artifact dir>", 2),
        },
        Some("drop") => drop_ledger(),
        _ => {
            eprintln!("{USAGE}");
            2
        }
    }
}

fn die(msg: &str, code: i32) -> i32 {
    eprintln!("{TOOL}: {msg}");
    code
}

/// The ledger, `$UNITY_POOL_FAILURES` else `${XDG_STATE_HOME:-~/.local/state}/unity-test-runs/pool-failures.tsv`.
fn ledger() -> PathBuf {
    match crate::env_set("UNITY_POOL_FAILURES") {
        Some(l) => PathBuf::from(l),
        None => {
            let state = crate::env_set("XDG_STATE_HOME")
                .unwrap_or_else(|| format!("{}/.local/state", crate::var("HOME")));
            PathBuf::from(state).join("unity-test-runs/pool-failures.tsv")
        }
    }
}

/// `<ledger dir>/<name>`, `dirname` style: a bare file name's dir is `.`.
fn beside(ledger: &Path, name: &str) -> PathBuf {
    match ledger.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.join(name),
        _ => PathBuf::from(".").join(name),
    }
}

/// `<path><suffix>`.
fn with(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// What one sync runs against: the checkout, the store lister and its repo, and the sync's start.
struct Sync {
    checkout: String,
    store_cmd: String,
    repo: String,
    start: Instant,
}

impl Sync {
    /// Seconds the sync has left, 0 once it is spent.
    fn left(&self) -> u64 {
        SYNC_SECS.saturating_sub(self.start.elapsed().as_secs())
    }

    /// `timeout <secs> <prog...>`, the secs cut to what is left of the sync; None once it is spent.
    fn guarded(&self) -> Option<Command> {
        let left = self.left();
        if left == 0 {
            return None;
        }
        let mut c = Command::new("timeout");
        c.arg(left.min(GH_SECS).to_string())
            .current_dir(&self.checkout);
        Some(c)
    }

    /// The repo's artifact lister under the same guard as gh; its stderr goes to the journal.
    fn store(&self, args: &[&str], keep_out: bool) -> Option<String> {
        let mut c = self.guarded()?;
        c.arg("env")
            .arg(format!("GITHUB_REPOSITORY={}", self.repo))
            .arg("python3")
            .arg(&self.store_cmd)
            .args(args)
            .stderr(Stdio::inherit());
        if !keep_out {
            c.stdout(Stdio::null());
        }
        let o = crate::output(&mut c).ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    }

    /// The run's summary artifacts, each into `<dir>/<name>`. Err when they could not be read; Ok
    /// with `dir` empty when the run has no summary (the plan failed, a runner died before reporting).
    fn fetch_summaries(&self, id: &str, dir: &Path) -> Result<(), ()> {
        // only the two name prefixes read, so the listing skips the logs, plans and test-runs objects
        let play = self
            .store(&["ls", "playmode-", "--run", id], true)
            .ok_or(())?;
        let edit = self
            .store(&["ls", "editmode-", "--run", id], true)
            .ok_or(())?;
        let names: BTreeSet<&str> = play
            .lines()
            .chain(edit.lines())
            .map(|l| l.split_whitespace().next().unwrap_or(""))
            .filter(|n| summary_artifact(n))
            .collect();
        for n in names {
            let d = dir.join(n);
            fs::create_dir_all(&d).map_err(|_| ())?;
            let d = d.to_string_lossy();
            // its stderr (no credentials, store down) goes to the journal
            self.store(&["get", n, "--run", id, "--dir", &d], false)
                .ok_or(())?;
        }
        Ok(())
    }

    /// Append the run's failed cases to the ledger; false when its artifacts could not be read, so
    /// the next sync tries it again.
    fn read_run(
        &self,
        run: &Run,
        wts: &[(String, String)],
        scratch: &Scratch,
        ledger: &Path,
    ) -> bool {
        let Some(dir) = scratch.dir() else {
            return false;
        };
        if self.fetch_summaries(&run.id, &dir).is_err() {
            let _ = fs::remove_dir_all(&dir);
            return false;
        }
        let wt = wts
            .iter()
            .find(|(b, _)| *b == run.branch)
            .map(|(_, w)| w.as_str())
            .filter(|w| !w.is_empty())
            .unwrap_or("-");
        let text: String = failed_cases(&dir)
            .iter()
            .map(|c| format!("{}\t{wt}\t{}\t{c}\n", run.end, run.branch))
            .collect();
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(ledger) {
            let _ = f.write_all(text.as_bytes());
        }
        let _ = fs::remove_dir_all(&dir);
        true
    }
}

/// One red run as the listing gives it: `id`, `attempt`, the epoch it ended (as jq printed it), its branch.
#[derive(Debug, PartialEq)]
struct Run {
    id: String,
    attempt: String,
    end: String,
    branch: String,
}

/// The listing's tsv rows, oldest first (`sort -t$'\t' -k3,3n`), so the ledger stays in time order.
fn runs(text: &str) -> Vec<Run> {
    let mut rows: Vec<&str> = text.lines().collect();
    rows.sort_by(|a, b| {
        let n = |r: &str| leading_number(crate::field(r, 2));
        n(a).total_cmp(&n(b)).then_with(|| a.cmp(b))
    });
    rows.into_iter()
        .filter_map(|r| {
            let r = r.trim_start_matches('\t');
            let mut f = r.splitn(4, '\t');
            let id = f.next().unwrap_or("").to_string();
            (!id.is_empty()).then(|| Run {
                id,
                attempt: f.next().unwrap_or("").to_string(),
                end: f.next().unwrap_or("").to_string(),
                branch: f.next().unwrap_or("").trim_end_matches('\t').to_string(),
            })
        })
        .collect()
}

/// The number a field opens with, as `sort -n` reads it: 0 for none.
fn leading_number(s: &str) -> f64 {
    let s = s.trim_start();
    let end = s
        .char_indices()
        .find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || (i == 0 && c == '-')))
        .map_or(s.len(), |(i, _)| i);
    s[..end].parse().unwrap_or(0.0)
}

/// `^(playmode-summary|playmode-shard-[0-9]+|editmode-summary)$`.
fn summary_artifact(n: &str) -> bool {
    n == "playmode-summary"
        || n == "editmode-summary"
        || n.strip_prefix("playmode-shard-")
            .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

/// Each failed case the summary.txt files under `dir` name, once, in byte order. A full run's
/// playmode-summary repeats its shards' lines, hence the set; each file is read alone, so one with no
/// final newline cannot run into the next one's first line.
fn failed_cases(dir: &Path) -> BTreeSet<String> {
    let mut files = Vec::new();
    summaries(dir, &mut files);
    let mut out = BTreeSet::new();
    for f in files {
        if let Ok(b) = fs::read(&f) {
            out.extend(cases_of(&String::from_utf8_lossy(&b)));
        }
    }
    out
}

/// The files named summary.txt under `dir`, as `find <dir> -name summary.txt` walks it (no link followed).
fn summaries(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() {
            summaries(&p, out);
        } else if e.file_name() == "summary.txt" {
            out.push(p);
        }
    }
}

/// The cases of one summary's FAIL lines: the tab fields after `cases:`, up to `batch:`, empty ones skipped.
fn cases_of(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.split('\n').filter(|l| l.starts_with("FAIL ")) {
        let f: Vec<&str> = line.split('\t').collect();
        if let Some(i) = f.iter().skip(1).position(|x| *x == "cases:") {
            out.extend(
                f[i + 2..]
                    .iter()
                    .take_while(|x| **x != "batch:")
                    .filter(|x| !x.is_empty())
                    .map(|x| x.to_string()),
            );
        }
    }
    out
}

/// "branch, worktree basename" for each checked-out branch of `porcelain` (`git worktree list --porcelain`).
fn worktrees_of(porcelain: &str) -> Vec<(String, String)> {
    let mut wt = "";
    let mut out = Vec::new();
    for l in porcelain.lines() {
        if let Some(p) = l.strip_prefix("worktree ") {
            wt = p.rsplit('/').next().unwrap_or("");
        } else if l.starts_with("branch refs/heads/") {
            let b = l.split_whitespace().nth(1).unwrap_or("");
            out.push((b.get(11..).unwrap_or("").to_string(), wt.to_string()));
        }
    }
    out
}

fn worktrees(checkout: &str) -> Vec<(String, String)> {
    let (_, out) = crate::code_and_out(
        Command::new("git")
            .args(["-C", checkout, "worktree", "list", "--porcelain"])
            .stderr(Stdio::null()),
    );
    worktrees_of(&out)
}

/// The gh filter: a scheduled run is the nightly, not a gate, so its reds are fleet-sessions'
/// NIGHTLY row; a run past MAX_AGE_H is not read.
fn jq_filter() -> String {
    format!(
        ".[] | select(.event != \"schedule\") | (.updatedAt | fromdateiso8601) as $e\n          | select($e > now - {MAX_AGE_H} * 3600) | [.databaseId, .attempt, $e, .headBranch] | @tsv"
    )
}

/// Lines of `path` equal to `key`.
fn count_lines(path: &Path, key: &str) -> usize {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|l| *l == key)
        .count()
}

fn append_line(path: &Path, line: &str) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// `tail -n <n> f > f.tmp && mv f.tmp f`.
fn keep_tail(path: &Path, n: usize) {
    let Ok(b) = fs::read(path) else { return };
    let text = String::from_utf8_lossy(&b);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let tail = lines[lines.len().saturating_sub(n)..].concat();
    let tmp = with(path, ".tmp");
    if fs::write(&tmp, tail).is_ok() {
        let _ = fs::rename(&tmp, path);
    }
}

/// The ledger lines whose epoch is at least `cut`, as `awk -F'\t' '$1 >= cut'` keeps them: a field
/// that is not a number compares as text.
fn kept(text: &str, cut: i64) -> String {
    text.lines()
        .filter(|l| {
            let f = crate::field(l, 0);
            match f.trim().parse::<f64>() {
                Ok(n) => n >= cut as f64,
                Err(_) => f >= cut.to_string().as_str(),
            }
        })
        .map(|l| format!("{l}\n"))
        .collect()
}

/// The checkout, store lister and github slug `project` declares, or the exit code of the refusal.
fn target(project: &str) -> Result<(String, String, String), i32> {
    let reg = scope::registry();
    let checkout = scope::repo_path(&reg, project);
    if checkout.is_empty() || !Path::new(&checkout).is_dir() {
        return Err(die(
            &format!("no checkout of {project} in project-map.json"),
            2,
        ));
    }
    // artifactStore: the lister's path in the clone, the one place the summaries live.
    let store = scope::field(&reg, project, "artifactStore");
    if store.is_empty() {
        return Err(die(
            &format!("{project} declares no artifactStore in project-map.json"),
            2,
        ));
    }
    let repo = scope::field(&reg, project, "github");
    if repo.is_empty() {
        return Err(die(
            &format!("{project} has an artifactStore but no github slug in project-map.json"),
            2,
        ));
    }
    let store_cmd = format!("{checkout}/{store}");
    if !Path::new(&store_cmd).is_file() {
        return Err(die(&format!("artifact lister {store_cmd} is missing"), 2));
    }
    Ok((checkout, store_cmd, repo))
}

/// The failed runs gh lists for `workflow`, as jq lines; None when gh fails or the sync is spent.
fn list_failed(s: &Sync, workflow: &str) -> Option<String> {
    s.guarded().and_then(|mut c| {
        c.args([
            "gh", "run", "list", "-w", workflow, "--status", "failure", "-L",
        ])
        .arg(RUNS.to_string())
        .args([
            "--json",
            "databaseId,attempt,event,headBranch,updatedAt",
            "--jq",
        ])
        .arg(jq_filter())
        .stderr(Stdio::inherit());
        let o = crate::output(&mut c).ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    })
}

/// Read each listed run not yet seen into the ledger; true when any run was read.
fn read_new_runs(
    s: &Sync,
    listed: &str,
    (seen, fail): (&Path, &Path),
    scratch: &Scratch,
    ledger: &Path,
) -> bool {
    let wts = worktrees(&s.checkout);
    let mut wrote = false;
    for run in runs(listed) {
        let key = format!("{}.{}", run.id, run.attempt);
        if count_lines(seen, &key) > 0 {
            continue;
        }
        if s.left() == 0 {
            break; // the rest wait for the next sync
        }
        if s.read_run(&run, &wts, scratch, ledger) {
            wrote = true;
        } else {
            append_line(fail, &key);
            if count_lines(fail, &key) < TRIES {
                continue;
            }
            eprintln!("{TOOL}: run {} unreadable {TRIES} times, given up", run.id);
        }
        append_line(seen, &key);
    }
    wrote
}

/// Drop ledger rows older than KEEP_DAYS, through a tmp file renamed over it.
fn trim_ledger(ledger: &Path) {
    if let Ok(b) = fs::read(ledger) {
        let cut = crate::clock::now() - KEEP_DAYS * crate::outcome_rows::DAY;
        let tmp = with(ledger, ".tmp");
        if fs::write(&tmp, kept(&String::from_utf8_lossy(&b), cut)).is_ok() {
            let _ = fs::rename(&tmp, ledger);
        }
    }
}

fn sync() -> i32 {
    let start = Instant::now();
    let project = crate::var_or("POOL_FAILURES_PROJECT", "unity-core-playground");
    let workflow = crate::var_or("POOL_FAILURES_WORKFLOW", "test.yml");
    let ledger = ledger();
    let seen = beside(&ledger, "pool-runs.seen");
    let Some(scratch) = Scratch::open(TOOL) else {
        return die("cannot make a scratch dir", 2);
    };
    let (checkout, store_cmd, repo) = match target(&project) {
        Ok(t) => t,
        Err(rc) => return rc,
    };
    if let Some(d) = ledger.parent().filter(|d| !d.as_os_str().is_empty()) {
        let _ = fs::create_dir_all(d);
    }
    let lock = match File::create(with(&seen, ".lock")) {
        Ok(f) => f,
        Err(e) => return die(&format!("cannot open {}.lock: {e}", seen.display()), 2),
    };
    if lock.try_lock().is_err() {
        return 0; // another sync is reading the same runs
    }
    let s = Sync {
        checkout,
        store_cmd,
        repo,
        start,
    };
    let Some(listed) = list_failed(&s, &workflow) else {
        return die(&format!("gh run list failed in {}", s.checkout), 1);
    };
    let fail = with(&seen, ".fail");
    for f in [&seen, &fail] {
        let _ = OpenOptions::new().create(true).append(true).open(f);
    }
    let wrote = read_new_runs(&s, &listed, (&seen, &fail), &scratch, &ledger);
    for f in [&seen, &fail] {
        keep_tail(f, SEEN_KEEP);
    }
    if wrote {
        trim_ledger(&ledger);
    }
    0
}

/// Remove the ledger and the runs read, printing each file's name. fleet-lease renew runs it on a
/// machine that lost the fleet lease: its copy is that tenure's, days old, and the next holder's sync
/// rebuilds the ledger from the red runs it lists (ar-7982).
fn drop_ledger() -> i32 {
    let ledger = ledger();
    let seen = beside(&ledger, "pool-runs.seen");
    let fail = with(&seen, ".fail");
    for f in [ledger, seen, fail] {
        if f.exists() && fs::remove_file(&f).is_ok() {
            println!("{}", f.file_name().unwrap_or_default().to_string_lossy());
        }
    }
    0
}

/// This run's scratch dir, `${TMPDIR:-/tmp}/<tool>.XXXXXX` with a pid file, as scratch.sh's
/// scratch_open makes it: removed when the sync returns, and the dirs a kill left this tool are
/// removed by the next open (scratch_sweep).
struct Scratch {
    root: PathBuf,
    n: std::cell::Cell<u32>,
}

impl Scratch {
    fn open(tool: &str) -> Option<Scratch> {
        use std::hash::{BuildHasher, RandomState};
        use std::os::unix::fs::DirBuilderExt;
        let tmp = PathBuf::from(crate::var_or("TMPDIR", "/tmp"));
        const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
        // mechanism: a few names, as mktemp tries, before a clash is a failure
        for _ in 0..8 {
            let mut h = RandomState::new().hash_one(std::process::id());
            let suffix: String = (0..6) // mechanism: mktemp's XXXXXX, which scratch_sweep matches
                .map(|_| {
                    let c = ALNUM[(h % ALNUM.len() as u64) as usize] as char;
                    h /= ALNUM.len() as u64;
                    c
                })
                .collect();
            let root = tmp.join(format!("{tool}.{suffix}"));
            match fs::DirBuilder::new().mode(0o700).create(&root) {
                Ok(()) => {
                    if fs::write(root.join("pid"), format!("{}\n", std::process::id())).is_err() {
                        let _ = fs::remove_dir_all(&root);
                        return None;
                    }
                    let s = Scratch {
                        root,
                        n: std::cell::Cell::new(0),
                    };
                    s.sweep(&tmp, tool);
                    return Some(s);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return None,
            }
        }
        None
    }

    /// The scratch dirs of `tool` a kill left: this user's, whose pid file names a process that is
    /// gone. A dir with no pid file is kept (a run inside its open).
    fn sweep(&self, tmp: &Path, tool: &str) {
        use std::os::unix::fs::MetadataExt;
        let Ok(me) = fs::metadata(&self.root).map(|m| m.uid()) else {
            return;
        };
        let Ok(rd) = fs::read_dir(tmp) else { return };
        let prefix = format!("{tool}.");
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            let ours = name
                .strip_prefix(&prefix)
                .is_some_and(|s| s.chars().count() == 6);
            let mine = fs::metadata(&p).is_ok_and(|m| m.is_dir() && m.uid() == me);
            if !ours || !mine || p == self.root {
                continue;
            }
            let pid = fs::read_to_string(p.join("pid")).unwrap_or_default();
            let pid = pid.lines().next().unwrap_or("").trim();
            if pid.is_empty() || pid.parse().is_ok_and(crate::signals::running) {
                continue;
            }
            let _ = fs::remove_dir_all(&p);
        }
    }

    /// A new dir inside the scratch dir.
    fn dir(&self) -> Option<PathBuf> {
        let n = self.n.get() + 1;
        self.n.set(n);
        let d = self.root.join(format!("tmp.{n}"));
        fs::create_dir(&d).ok().map(|()| d)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fail_line_gives_its_cases_up_to_batch_and_other_lines_none() {
        let s = "ok    A  ==> 3/3 passed\nFAIL  B  ==> 1/3\tcases:\tP.B.One\tP.B.Two\nFAIL  C  crashed\nFAIL  D\tcases:\tP.D.One\tbatch:\tP.D.Two\nFAIL  E\tcases:\t\tbatch:\tP.E.Two\nUNCONFIRMED F\tcases:\tP.F.One";
        assert_eq!(cases_of(s), ["P.B.One", "P.B.Two", "P.D.One"]);
    }

    #[test]
    fn only_the_summary_artifacts_are_read() {
        for n in ["playmode-summary", "playmode-shard-12", "editmode-summary"] {
            assert!(summary_artifact(n), "{n}");
        }
        for n in [
            "playmode-shard-",
            "playmode-shard-1x",
            "playmode-plan",
            "test-runs-playmode-1",
        ] {
            assert!(!summary_artifact(n), "{n}");
        }
    }

    #[test]
    fn runs_come_oldest_first_and_a_blank_row_is_none() {
        let r = runs("202\t1\t300\tfeat/y\n\n101\t2\t100\tfeat/x\n");
        assert_eq!(
            r,
            [
                Run {
                    id: "101".into(),
                    attempt: "2".into(),
                    end: "100".into(),
                    branch: "feat/x".into()
                },
                Run {
                    id: "202".into(),
                    attempt: "1".into(),
                    end: "300".into(),
                    branch: "feat/y".into()
                },
            ]
        );
    }

    #[test]
    fn each_checked_out_branch_names_its_worktree_folder() {
        let p = "worktree /s/pg\nHEAD abc\nbranch refs/heads/main\n\nworktree /s/pg-agent-1\nHEAD def\nbranch refs/heads/feat/x\n\nworktree /s/det\nHEAD 123\ndetached\n";
        assert_eq!(
            worktrees_of(p),
            [
                ("main".to_string(), "pg".to_string()),
                ("feat/x".to_string(), "pg-agent-1".to_string())
            ]
        );
    }

    #[test]
    fn the_ledger_keeps_lines_at_or_after_the_cut() {
        assert_eq!(kept("100\ta\n99\tb\n200\tc\n\n", 100), "100\ta\n200\tc\n");
    }

    #[test]
    fn the_seen_lists_keep_their_last_lines() {
        let d = std::env::temp_dir().join(format!("pool-failures-test.{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let f = d.join("seen");
        fs::write(&f, "a\nb\nc\n").unwrap();
        keep_tail(&f, 2);
        assert_eq!(fs::read_to_string(&f).unwrap(), "b\nc\n");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn the_filter_is_the_one_gh_was_given() {
        assert!(jq_filter().contains("select($e > now - 24 * 3600)"));
    }
}
