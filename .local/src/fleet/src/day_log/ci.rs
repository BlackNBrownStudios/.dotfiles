//! A finished day's CI (`read_day`). Runs come from the schedules-sync run ledger, but each
//! red run's jobs, annotations and logs come from GitHub, a few hundred calls and minutes for a busy
//! repo, so only `day-log nightly` runs it, outside the record's lock; enrich keeps what it found.
//!   ci-failures --json            pass rate per workflow, reds on main, failure buckets
//!   scripts/ci/ci-cost.py --json  gates, runner-hours, re-gates, quarantine (a repo that has one)
//!   hub ci pass                   the one pass rate (hub_core::builds::verdict)
//!   hub ci hosts                  the same verdict per runner group, from the job archive

use super::{filled, local, run, run_json, seam, settings, words};
use fleet_base::call::strs;
use fleet_base::json::Value;
use std::path::{Path, PathBuf};

/// A runner group's pass is over its last jobs, so a quiet host is judged as a busy one.
const HOST_JOBS: &str = "50"; // mechanism: the sample every host is judged on
/// A group with no job in the week before the day ended is a retired host, not a quiet one.
const HOST_IDLE_S: i64 = 7 * 86_400; // mechanism: a week, the window the record's week view reads

/// How long the GitHub reads of one night may wait out a rate limit (`GH_APP_WAIT_UNTIL`,
/// .local/bin/gh), one deadline for them all: one refused read makes a repo's CI partial. A spent
/// budget resets within the hour, so one hour covers a budget spent before the reads began.
pub(super) const GH_WAIT_S: i64 = 3600; // mechanism: GitHub's budget window
/// What the wait leaves of the runner step's STEP_TIMEOUT (agentctl-steps exports it) for the reads and
/// the record after them: a step killed mid-wait loses the whole night, a refused read only one repo's CI.
const READS_S: i64 = 3000; // mechanism: measured, 42 min was the longest of 24 nights (2026-12-12)

pub(super) struct Repo {
    pub name: String,
    pub base: String,
    pub clone: Option<String>,
}

/// The day being read, and the arguments every windowed python reader takes.
struct Day<'a> {
    day: &'a str,
    start: i64,
    end: i64,
    /// When the GitHub reads stop waiting out a rate limit, in epoch seconds.
    wait_until: i64,
}

impl Day<'_> {
    /// `day`, midnight to midnight here, its GitHub reads waiting from now, in a step that `began` then.
    fn of(day: &str, began: i64) -> Result<Day<'_>, String> {
        let hour = fleet_base::clock::now() + GH_WAIT_S;
        let step = fleet_base::var("STEP_TIMEOUT").parse::<i64>().ok();
        Ok(Day {
            day,
            start: local(day, 0, "00:00")?,
            end: local(day, 1, "00:00")?,
            wait_until: step.map_or(hour, |s| hour.min(began + s - READS_S)),
        })
    }

    /// `argv` as a reader of GitHub runs: with the deadline its gh calls wait to.
    fn github(&self, argv: Vec<String>) -> Vec<String> {
        let wait = format!("GH_APP_WAIT_UNTIL={}", self.wait_until);
        [strs(&["env", &wait]), argv].concat()
    }

    fn args(&self) -> Vec<String> {
        let days = format!("{:.6}", (self.end - self.start) as f64 / 86_400.0);
        let until = fleet_base::clock::utc_z(self.end);
        strs(&["--days", &days, "--until", &until, "--json"])
    }
}

/// The GitHub repos `schedules-sync repos` lists. A forgejo repo is left out: ci-failures reads a
/// red run's jobs and logs from GitHub, and ci-cost reads GitHub; its runs are in the schedules-sync
/// ledger all the same. A prs-only repo is left out too: only the PR store reads it.
fn repos() -> Result<Vec<Repo>, String> {
    let mut argv = words("SCHEDULES_SYNC")?;
    argv.push("repos".into());
    let got = run_json(&argv, &[0])?;
    let Value::Arr(rows) = got else {
        return Err("output is not a list".into());
    };
    let github = rows
        .iter()
        .filter(|r| r.at("forge").as_str() == Some("github"));
    Ok(github
        .map(|r| Repo {
            name: r.at("repo").text(),
            base: r.at("base").text(),
            clone: Some(r.at("clone")).filter(|c| filled(c)).map(Value::text),
        })
        .collect())
}

fn failures(repo: &Repo, day: &Day) -> Result<Value, String> {
    let mut argv = words("DAYLOG_CI_FAILURES_CMD")?;
    argv.extend(strs(&["--repo", &repo.name, "--base", &repo.base]));
    argv.extend(day.args());
    let got = run_json(&day.github(argv), &[0, 3])?; // 3: a partial read, which it names
    let keys = [
        ("runs", "runs"),
        ("red", "red_runs"),
        ("pending", "pending_runs"),
        ("cancelled", "cancelled"),
        ("partial", "partial"),
        ("partial_why", "partial_why"),
        ("buckets", "buckets"),
    ];
    Ok(Value::obj(
        keys.iter()
            .map(|(k, from)| (*k, got.at(from).clone()))
            .collect(),
    ))
}

/// `hub ci pass`: {forge:repo: {runs, green, pass, workflows}} of the run ledger's runs created in
/// the day, on `branch` when given. Repo keys are lowered: the ledger may spell a repo in another case.
fn pass(day: &Day, branch: Option<&str>) -> Result<Value, String> {
    let (since, until) = (day.start.to_string(), day.end.to_string());
    let mut args = vec!["ci", "pass", "--since", &since, "--until", &until];
    if let Some(b) = branch {
        args.extend(["--branch", b]);
    }
    match run_json(&seam("DAYLOG_HUB_CMD", &args)?, &[0])? {
        Value::Obj(kv) => Ok(Value::Obj(
            kv.into_iter().map(|(k, v)| (k.to_lowercase(), v)).collect(),
        )),
        _ => Err("output is not an object".into()),
    }
}

/// `hub ci hosts`: {runner group: {runs, green, pass}} over each group's last jobs that completed
/// before the day ended, leaving out a group that has been idle for HOST_IDLE_S (a retired host).
fn hosts(end: i64) -> Result<Value, String> {
    let (since, until) = ((end - HOST_IDLE_S).to_string(), end.to_string());
    let args = [
        "ci", "hosts", "--since", &since, "--until", &until, "--last", HOST_JOBS,
    ];
    run_json(&seam("DAYLOG_HUB_CMD", &args)?, &[0])
}

/// A directory of this process's own, removed when it drops.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Result<Scratch, String> {
        use std::os::unix::fs::DirBuilderExt;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("day-log-ci.{}.{n}", std::process::id()));
        // private, and refused when the path is there: the tree in it is run
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&p)
            .map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(Scratch(p))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// scripts/ci/ci-cost.py as the base branch has it, so a stale checkout never measures. It runs from
/// that branch's whole scripts/ tree, because it loads files beside it (test/gh_client.py). The cache
/// only serves a retry of the same day, so a finished read removes it.
fn cost(clone: &str, base: &str, day: &Day) -> Result<Value, String> {
    let from = format!("origin/{base}");
    let git = |args: &[&str]| run(&[strs(&["git", "-C", clone]), strs(args)].concat(), b"");
    // A fetch that fails leaves the last one: the archive below says when there is none.
    let _ = git(&["fetch", "-q", "origin", base]);
    let tree = git(&["archive", "--format=tar", &from, "scripts"])?;
    if tree.code != 0 {
        return Err(match tree.err.trim() {
            "" => format!("no scripts/ on {from}"),
            e => e.into(),
        });
    }
    let tmp = Scratch::new()?;
    let dir = tmp.0.display().to_string();
    let x = run(&strs(&["tar", "-xf", "-", "-C", &dir]), &tree.out)?;
    if x.code != 0 {
        return Err(format!("scripts/ on {from}: {}", x.why()));
    }
    let script = tmp.0.join("scripts/ci/ci-cost.py");
    if !script.is_file() {
        return Err(format!("no scripts/ci/ci-cost.py on {from}"));
    }
    let cache = PathBuf::from(settings::get("DAYLOG_CI_CACHE")).join(day.day);
    let path = |p: &Path| p.display().to_string();
    let mut argv = vec!["python3".into(), path(&script)];
    argv.extend(day.args());
    argv.extend(strs(&["--cache", &path(&cache), "--repo-dir", clone]));
    let got = run_json(&day.github(argv), &[0])?;
    let _ = std::fs::remove_dir_all(&cache);
    Ok(got)
}

/// One repo's row, less its cost: what ci-failures `found`, each fault named in `bad`. `passes` and
/// `on_base` are `hub ci pass` for the day and for the repo's base branch, None when hub could not say.
pub(super) fn row(
    repo: &Repo,
    found: Result<Value, String>,
    passes: Option<&Value>,
    on_base: Option<&Value>,
    bad: &mut Vec<String>,
) -> Value {
    let name = &repo.name;
    let mut row = found.unwrap_or_else(|e| {
        bad.push(format!("{name} ci-failures: {e}"));
        Value::Obj(Vec::new())
    });
    if filled(row.at("partial")) {
        // The read that failed, so a partial night can be told apart from the next one.
        let why = match row.at("partial_why") {
            w if filled(w) => format!(": {}", w.text()),
            _ => String::new(),
        };
        bad.push(format!("{name} ci-failures: partial{why}"));
    }
    let key = format!("github:{name}").to_lowercase();
    // A repo with no run that day is absent: 0 runs.
    let none = Value::obj(vec![
        ("runs", Value::Num(0.0)),
        ("green", Value::Num(0.0)),
        ("pass", Value::Null),
    ]);
    let of = |all: &Value| all.get(&key).unwrap_or(&none).clone();
    if let Some(got) = passes.map(of) {
        // Cancelled and its share sit beside the rate, which leaves a cancel out.
        let keys = ["runs", "green", "pass", "cancelled", "cancelled_share"];
        let kept = keys
            .iter()
            .filter_map(|k| got.get(k).map(|v| (*k, v.clone())));
        row.put("pass", Value::obj(kept.collect()));
        let flows = got.get("workflows").cloned();
        row.put("workflows", flows.unwrap_or(Value::Obj(Vec::new())));
    }
    if let Some(got) = on_base.map(of) {
        // The base branch's reds: the runs that counted, less the green.
        let (runs, green) = (got.at("runs"), got.at("green"));
        let red = match (runs.as_f64(), green.as_f64()) {
            (Some(r), Some(g)) => Value::Num(r - g),
            _ => Value::Null,
        };
        row.put(
            "main",
            Value::obj(vec![("runs", runs.clone()), ("red", red)]),
        );
    }
    row
}

/// The day's CI, and why each read that failed did on stderr, the runner's log; false when any did,
/// so a failed nightly says so.
pub(super) fn read_day(day: &str, began: i64) -> Result<(Value, bool), String> {
    let at = Day::of(day, began)?;
    let gathered_at = fleet_base::clock::local_is(fleet_base::clock::now());
    let mut bad: Vec<String> = Vec::new();
    let mut named = |what: &str, got: Result<Value, String>| -> Option<Value> {
        got.map_err(|e| bad.push(format!("{what}: {e}"))).ok()
    };
    let repos = repos().unwrap_or_else(|e| {
        let _ = named("schedules-sync repos", Err(e));
        Vec::new()
    });
    // The rows go without a pass when hub cannot say, never with a zero one.
    let passes = if repos.is_empty() {
        None
    } else {
        named("hub ci pass", pass(&at, None))
    };
    // With no repos too: the job archive is every repo's.
    let hosts = named("hub ci hosts", hosts(at.end)).unwrap_or(Value::Null);
    // One read per base branch; a hub that failed once is named once.
    let mut on_base: Vec<(&str, Option<Value>)> = Vec::new();
    for r in repos.iter().filter(|_| passes.is_some()) {
        if !on_base.iter().any(|(b, _)| *b == r.base) {
            let what = format!("hub ci pass --branch {}", r.base);
            on_base.push((&r.base, named(&what, pass(&at, Some(&r.base)))));
        }
    }
    let mut rows = Value::Obj(Vec::new());
    for r in &repos {
        let base = on_base.iter().find(|(b, _)| *b == r.base);
        let base = base.and_then(|(_, v)| v.as_ref());
        let mut one = row(r, failures(r, &at), passes.as_ref(), base, &mut bad);
        if let Some(clone) = &r.clone {
            let got = cost(clone, &r.base, &at).unwrap_or_else(|e| {
                bad.push(format!("{} ci-cost: {e}", r.name));
                Value::Null
            });
            one.put("cost", got);
        }
        rows.put(&r.name, one);
    }
    let out = Value::obj(vec![
        ("gathered_at", Value::Str(gathered_at)),
        ("repos", rows),
        (
            "unreadable",
            Value::Arr(bad.iter().cloned().map(Value::Str).collect()),
        ),
        ("hosts", hosts),
    ]);
    for why in &bad {
        let why: Vec<&str> = why.split_whitespace().collect();
        eprintln!("day-log: ci: {}", why.join(" "));
    }
    Ok((out, bad.is_empty()))
}
