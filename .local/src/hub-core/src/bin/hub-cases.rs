//! `hub-cases ingest`: reads every finished run of a repo's declared test workflow into the
//! per-case ledger (`hub_core::cases`), once. `schedules-sync`'s timer runs it after its own sync.
//! `hub-cases score` and `hub-cases causes` read the ledger back through `hub_core::flake`.
//!
//! ```text
//! hub-cases ingest [--repo OWNER/NAME] [--days N] [--cap N] [--budget-secs N]
//!                  [--backfill [--bundle GLOB]...]
//! hub-cases score  [--repo NAME] [--case TEXT] [--class CLASS] [--since DAY] [--until DAY]
//!                  [--json] [--out FILE]
//! hub-cases causes [--repo NAME] [--since DAY] [--until DAY]
//! hub-cases class-history --repo NAME [--nights N] [--all] [--class CLASS] [--json]
//! hub-cases check false-red|stale
//! hub-cases red-main --repo OWNER/NAME [--base BRANCH] [--hours N] [--files FILE|-] [--head BRANCH]
//!                  [--tip REF]
//! hub-cases main-green --project NAME|--repo OWNER/NAME [--base BRANCH] [--from EPOCH] --by EPOCH FILE...
//! hub-cases failed --repo OWNER/NAME --run ID --attempt N
//! ```
//!
//! `failed` prints one attempt's failed tests as a JSON list (tier, suite, name, fullname, message,
//! from `junit::Loaded::failed`), read from its junit artifacts through `junit::load` behind the hub cache,
//! with the repo's quarantine applied; a run with no junit prints `[]`. Exit 1 when the artifacts
//! could not be fetched or a report could not be read, 2 on a bad argument. ci-failures.py (the
//! ci-cleanup skill) names a failed job by its first case.
//!
//! `red-main` prints each test red on the base (main by default) that none of `--files` (one changed
//! path a line, `-` for stdin) fixes and no passing pull_request run of the PR branch `--head` since
//! the red began clears, one a line, and exits 1; with none it exits 0, and 2 when the
//! ledger cannot be read (`hub_core::red_main`). `--tip` (`origin/main`) lets git in the checkout it
//! runs in say which test files the base deleted or renamed since a red's base sha. agent-land asks
//! it before a merge-queue enqueue, and dispatch until the base a landing found red is green.
//!
//! `main-green` answers whether each test file named passes on the base's own runs since its red was
//! filed, some time from `--from` (`--by` when not given) to `--by`: it prints the runs that say so and
//! exits 0, or prints why not on stderr and exits 1, and 2 when the ledger cannot be read
//! (`hub_core::main_green`). `--project` reads the repos of that project that declare a test workflow.
//! agent-queue asks it for a hold on a `#why/red-main` row.
//!
//! `check` is what Sentinel's `flake-false-red` and `flake-json-stale` watches run: it prints each
//! problem with `flake.json` a line and exits 1, or prints nothing and exits 0
//! (`hub_core::flake_watch`).
//!
//! `score` with no filter scores every repo in the ledger and writes `flake.json`
//! (`hub_core::flake::flake_json`); with a filter or `--out` it prints and writes nothing else.
//! `--until` is exclusive, so `--since 2026-11-06 --until 2026-11-13` is seven days.
//!
//! A bare `ingest` reads the last `LIVE_DAYS` of runs, at most `PASS_FETCHES` fetched, newest
//! first. `--backfill` reads main's nightly and same-SHA proof runs over `--days` (30 by default),
//! and with `--bundle 'test-runs-*'` falls back to the old bundles for runs from before
//! `meta.json`. Exit 0 when the pass finished or stopped at a bound it names (the cap, the time,
//! the GitHub budget reserve); exit 1 when a fetch or a write failed. The summary goes to stderr,
//! which a unit's journal keeps.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use hub_core::builds;
use hub_core::cases::{self, Opts};
use hub_core::class_history;
use hub_core::flake;
use hub_core::flake_read;
use hub_core::flake_watch;
use hub_core::junit;
use hub_core::main_green::{self, Filed, Verdict};
use hub_core::red_main;
use hub_core::session_actions::{Runner, System};

/// The wall time a pass keeps to when no `--budget-secs` is given: under the unit's 600 s start
/// timeout, which `schedules-sync` has used some of.
const BUDGET_SECS: u64 = 240;

const USAGE: &str = "usage: hub-cases ingest [--repo OWNER/NAME] [--days N] [--cap N] [--budget-secs N] [--backfill [--bundle GLOB]...]\n       hub-cases score [--repo NAME] [--case TEXT] [--class CLASS] [--since DAY] [--until DAY] [--json] [--out FILE] [--if-stale]\n       hub-cases causes [--repo NAME] [--since DAY] [--until DAY]\n       hub-cases class-history --repo NAME [--nights N] [--all] [--class CLASS] [--json]\n       hub-cases check false-red|stale\n       hub-cases red-main --repo OWNER/NAME [--base BRANCH] [--hours N] [--files FILE|-] [--head BRANCH]\n       hub-cases main-green --project NAME|--repo OWNER/NAME [--base BRANCH] [--from EPOCH] --by EPOCH FILE...\n       hub-cases failed --repo OWNER/NAME --run ID --attempt N";

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts::default();
    let mut days = None;
    let mut secs = BUDGET_SECS;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |what: &str| it.next().cloned().ok_or(format!("{a} needs {what}"));
        match a.as_str() {
            "--repo" => o.repo = Some(val("OWNER/NAME")?),
            "--days" => {
                days = Some(
                    val("a count")?
                        .parse::<i64>()
                        .map_err(|e| format!("--days: {e}"))?,
                )
            }
            "--cap" => o.cap = val("a count")?.parse().map_err(|e| format!("--cap: {e}"))?,
            "--budget-secs" => {
                secs = val("a count")?
                    .parse()
                    .map_err(|e| format!("--budget-secs: {e}"))?
            }
            "--bundle" => o.bundle.push(val("a glob")?),
            "--backfill" => o.backfill = true,
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    o.days = days.unwrap_or(if o.backfill {
        cases::BACKFILL_DAYS
    } else {
        cases::LIVE_DAYS
    });
    if !o.bundle.is_empty() && !o.backfill {
        return Err("--bundle is for --backfill".into());
    }
    o.until = Some(Instant::now() + Duration::from_secs(secs));
    Ok(o)
}

/// A scratch place for downloads: a run's artifacts are read once and removed, never kept beside
/// the hub's own cache (a bundle is 89 MB).
fn scratch() -> PathBuf {
    let base = agent_core::paths::env_path("XDG_CACHE_HOME")
        .or_else(|| agent_core::paths::env_path("HOME").map(|h| h.join(".cache")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("hub-cases").join(std::process::id().to_string())
}

/// What a `score` or `causes` call was asked.
#[derive(Default)]
struct ScoreArgs {
    repo: Option<String>,
    json: bool,
    out: Option<PathBuf>,
    /// `--if-stale`: leave a whole `flake.json` that still stands (`flake::score_current`) alone.
    if_stale: bool,
    opts: flake::Opts,
}

impl ScoreArgs {
    /// Whether a filter narrows the score, so it must not stand as the whole `flake.json`.
    fn filtered(&self) -> bool {
        self.repo.is_some()
            || self.opts.case.is_some()
            || self.opts.class.is_some()
            || self.opts.since.is_some()
            || self.opts.until.is_some()
    }
}

/// A `YYYY-MM-DD` as the unix second its day starts, UTC.
fn day(s: &str) -> Result<i64, String> {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|t| t.and_utc().timestamp())
        .ok_or(format!("{s}: not a day (YYYY-MM-DD)"))
}

fn parse_score(args: &[String]) -> Result<ScoreArgs, String> {
    let mut o = ScoreArgs::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |what: &str| it.next().cloned().ok_or(format!("{a} needs {what}"));
        match a.as_str() {
            "--repo" => o.repo = Some(val("a repo")?),
            "--case" => o.opts.case = Some(val("text")?),
            "--class" => o.opts.class = Some(val("a class")?),
            "--since" => o.opts.since = Some(day(&val("a day")?)?),
            "--until" => o.opts.until = Some(day(&val("a day")?)?),
            "--out" => o.out = Some(PathBuf::from(val("a file")?)),
            "--json" => o.json = true,
            "--if-stale" => o.if_stale = true,
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    if o.if_stale && (o.filtered() || o.out.is_some()) {
        return Err("--if-stale is for a whole score: no filter and no --out".into());
    }
    Ok(o)
}

/// The repo's cause table at `flake::CAUSES_REF` in its checkout here. A table git says is not
/// there (no checkout, no such ref or file: a non-zero exit) is said and the score carries no
/// causes; git that could not run, or a table that does not parse, is an error, so a score is
/// never written on the default bound because a read failed.
fn causes_of(
    runner: &dyn Runner,
    registry: Option<&project_map::Registry>,
    repo: &str,
) -> Result<Option<flake::Causes>, String> {
    let Some((checkout, rel)) = registry.and_then(|r| r.flake_causes(repo)) else {
        eprintln!("hub-cases: {repo}: no checkout here, so no cause table: causes are not named");
        return Ok(None);
    };
    let at = format!("{}:{rel}", flake::CAUSES_REF);
    let dir = checkout.to_string_lossy();
    let argv = ["git", "-C", &dir, "show", &at].map(String::from);
    match runner.output(&argv)? {
        (0, text) => flake::Causes::parse(&text, Path::new(&at)).map(Some),
        (code, _) => {
            eprintln!(
                "hub-cases: {repo}: git show {at} in {dir} exited {code} (fetch it?): causes are not named"
            );
            Ok(None)
        }
    }
}

/// Each repo's cause table, and whether any failed to read (said on stderr).
fn tables_of(
    registry: Option<&project_map::Registry>,
    repos: &[String],
) -> (Vec<(String, Option<flake::Causes>)>, bool) {
    let (mut tables, mut failed) = (vec![], false);
    for repo in repos {
        match causes_of(&System, registry, repo) {
            Ok(c) => tables.push((repo.clone(), c)),
            Err(e) => {
                eprintln!("hub-cases: {repo}: {e}");
                failed = true;
            }
        }
    }
    (tables, failed)
}

/// The inputs key of a whole score over `tables` (`flake::inputs_key`).
fn score_key(root: &Path, tables: &[(String, Option<flake::Causes>)]) -> String {
    let scored: Vec<(String, Option<&flake::Causes>)> = tables
        .iter()
        .map(|(r, c)| (r.clone(), c.as_ref()))
        .collect();
    flake::inputs_key(root, &scored)
}

/// Whether the `flake.json` on disk still stands for inputs `key` (`flake::score_current`).
fn score_stands(path: &Path, key: &str) -> bool {
    let age = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map(|d| d.as_secs() as i64);
    let same = std::fs::read_to_string(flake::key_path(path)).is_ok_and(|k| k.trim() == key);
    age.is_some_and(|age| flake::score_current(age, same))
}

/// Records the inputs key of the score just written, after the score, so a crash between them
/// rescores. A score written with no key (a manual run) removes the old one: a key never vouches
/// for a file it did not score.
fn write_score_key(path: &Path, key: Option<&str>) {
    let at = flake::key_path(path);
    let done = match key {
        Some(k) => agent_core::files::replace(&at, format!("{k}\n"))
            .map_err(|e| format!("{}: {e}", at.display())),
        None => std::fs::remove_file(&at)
            .or_else(|e| {
                (e.kind() == std::io::ErrorKind::NotFound)
                    .then_some(())
                    .ok_or(e)
            })
            .map_err(|e| format!("{}: {e}", at.display())),
    };
    if let Err(e) = done {
        eprintln!("hub-cases: {e}");
    }
}

/// `hub-cases score` and `hub-cases causes`: the flake score of the ledger.
fn score_main(args: &[String], causes_only: bool) -> ExitCode {
    let a = match parse_score(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("hub-cases: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if causes_only && (a.json || a.out.is_some()) {
        eprintln!("hub-cases: causes prints a table: --json and --out are for score\n{USAGE}");
        return ExitCode::from(2);
    }
    let root = cases::root();
    let repos = match &a.repo {
        Some(r) => flake::resolve_repo(&root, r).map(|r| vec![r]),
        None => Ok(flake::repos(&root)),
    };
    let repos = match repos {
        Ok(r) => r,
        Err(e) => {
            eprintln!("hub-cases: {e}");
            return ExitCode::from(1);
        }
    };
    let registry = project_map::Registry::load();
    let now = hub_core::jobs::now();
    let whole = !a.filtered() && a.out.is_none() && !causes_only;
    let (tables, mut failed) = tables_of(registry.as_ref(), &repos);
    let key = (a.if_stale && whole && !failed).then(|| score_key(&root, &tables));
    if key
        .as_deref()
        .is_some_and(|k| score_stands(&flake::flake_json(), k))
    {
        println!("hub-cases: flake.json still stands, not rescored");
        return ExitCode::SUCCESS;
    }
    let (scores, score_failed) = score_tables(&root, &tables, &a.opts, now);
    failed |= score_failed;
    if causes_only {
        for s in &scores {
            print!("{}", flake::causes_table(s));
        }
        return ExitCode::from(failed as u8);
    }
    score_output(&a, &scores, now, whole, failed, key.as_deref())
}

fn score_tables(
    root: &Path,
    tables: &[(String, Option<flake::Causes>)],
    opts: &flake::Opts,
    now: i64,
) -> (Vec<flake::Score>, bool) {
    let mut failed = false;
    let mut scores = vec![];
    for (repo, c) in tables {
        match flake::score_repo(root, repo, opts.clone(), c.as_ref(), now) {
            Ok(s) => scores.push(s),
            Err(e) => {
                eprintln!("hub-cases: {repo}: {e}");
                failed = true;
            }
        }
    }
    (scores, failed)
}

fn score_output(
    a: &ScoreArgs,
    scores: &[flake::Score],
    now: i64,
    whole: bool,
    failed: bool,
    key: Option<&str>,
) -> ExitCode {
    let doc = if scores.len() == 1 && a.repo.is_some() {
        serde_json::to_value(&scores[0])
    } else {
        let by_repo: std::collections::BTreeMap<&str, &flake::Score> =
            scores.iter().map(|s| (s.repo.as_str(), s)).collect();
        Ok(serde_json::json!({"generated_at": now, "repos": by_repo}))
    };
    let doc = match doc {
        Ok(d) => d,
        Err(e) => {
            eprintln!("hub-cases: {e}");
            return ExitCode::from(1);
        }
    };
    // a whole-file write that lost a repo, or had none to score, would read as a fresh all-clear
    // to a reader that only checks the file's age: keep the last good file and fail instead
    if whole && (failed || scores.is_empty()) {
        eprintln!(
            "hub-cases: flake.json not written: {}",
            if failed {
                "a repo failed to score"
            } else {
                "no ledger to score"
            }
        );
        return ExitCode::from(1);
    }
    if let Some(path) = a.out.clone().or(whole.then(flake::flake_json)) {
        if let Err(e) = flake::write_json(&path, &doc) {
            eprintln!("hub-cases: {e}");
            return ExitCode::from(1);
        }
        write_score_key(&path, key);
    }
    if a.json {
        println!("{doc}");
    } else {
        for s in scores {
            print!("{}", flake::summary(s));
        }
    }
    ExitCode::from(failed as u8)
}

/// `hub-cases class-history`: each class's pass history over a lane's newest nights, from the
/// results (`hub_core::class_history`), not the ledger. `--project` is `--repo`.
fn class_history_main(args: &[String]) -> ExitCode {
    let mut repo = None;
    let mut nights = class_history::DEFAULT_NIGHTS;
    let (mut all, mut json, mut class) = (false, false, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |what: &str| it.next().cloned().ok_or(format!("{a} needs {what}"));
        let parsed = match a.as_str() {
            "--repo" | "--project" => val("a repo").map(|v| repo = Some(v)),
            "--nights" => val("a count").and_then(|v| {
                v.parse()
                    .map(|n| nights = n)
                    .map_err(|e| format!("--nights: {e}"))
            }),
            "--class" => val("a class").map(|v| class = Some(v)),
            "--all" => {
                all = true;
                Ok(())
            }
            "--json" => {
                json = true;
                Ok(())
            }
            _ => Err(format!("unknown argument {a}")),
        };
        if let Err(e) = parsed {
            eprintln!("hub-cases: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    if json && (all || class.is_some()) {
        eprintln!(
            "hub-cases: --json prints every class: --all and --class are for the table\n{USAGE}"
        );
        return ExitCode::from(2);
    }
    let Some(repo) = repo else {
        eprintln!("hub-cases: class-history needs --repo\n{USAGE}");
        return ExitCode::from(2);
    };
    let registry = project_map::Registry::load();
    let ledger = builds::read(&builds::Paths::from_env(), None, hub_core::jobs::now());
    let runs = junit::all_finished(&ledger, registry.as_ref());
    let repo = match class_history::resolve_repo(&runs, registry.as_ref(), &repo) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("hub-cases: {e}");
            return ExitCode::from(1);
        }
    };
    let cache = hub_core::jobs::Paths::from_env().cache;
    let report = class_history::read(&runs, &repo, nights, &mut |run| {
        // the quarantine as it stands now, the same view of it the Tests tab has
        junit::load(&cache, run, &System)
            .map(|l| hub_core::run_page::applied(&ledger, &run.repo, &l))
    });
    if json {
        match serde_json::to_string(&report) {
            Ok(doc) => println!("{doc}"),
            Err(e) => {
                eprintln!("hub-cases: {e}");
                return ExitCode::from(1);
            }
        }
    } else {
        print!("{}", report.says(all, class.as_deref()));
    }
    for e in &report.errors {
        eprintln!("hub-cases: could not read {}", e.full());
    }
    ExitCode::from(!report.errors.is_empty() as u8)
}

/// `hub-cases check false-red|stale`: the problems with `flake.json`, one a line; exit 1 when there
/// is one. A file that cannot be read is a problem of both checks, so neither watch reads OK on it.
fn check_main(args: &[String]) -> ExitCode {
    let which = match args {
        [w] if w == "false-red" || w == "stale" => w.as_str(),
        _ => {
            eprintln!("hub-cases: check takes false-red or stale\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let reading = flake_read::read(&flake::flake_json());
    let mut problems = flake_watch::stale_problems(&reading, hub_core::jobs::now());
    if which == "false-red" {
        problems = match (&reading.error, &reading.file) {
            // an unreadable file trips both watches; a missing one is the stale watch's alone
            (Some(_), _) => problems,
            (None, None) => vec![],
            (None, Some(f)) => flake_watch::false_red_problems(f),
        };
    }
    for p in &problems {
        println!("{p}");
    }
    ExitCode::from(!problems.is_empty() as u8)
}

/// The flags of `hub-cases red-main`.
struct RedMainArgs {
    repo: String,
    base: String,
    hours: i64,
    files: Option<String>,
    head: String,
    tip: String,
}

/// Parses `hub-cases red-main`'s flags; Err is the message to print before USAGE.
fn red_main_args(args: &[String]) -> Result<RedMainArgs, String> {
    let (mut repo, mut base, mut hours, mut files, mut head, mut tip) = (
        None,
        "main".to_string(),
        red_main::WINDOW_HOURS,
        None,
        String::new(),
        String::new(),
    );
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let v = it.next().ok_or(format!("{a} needs a value"))?;
        match a.as_str() {
            "--repo" => repo = Some(v.clone()),
            "--base" => base = v.clone(),
            "--hours" => hours = v.parse().map_err(|e| format!("--hours: {e}"))?,
            "--files" => files = Some(v.clone()),
            "--head" => head = v.clone(),
            "--tip" => tip = v.clone(),
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    let repo = repo.ok_or("red-main needs --repo")?;
    Ok(RedMainArgs {
        repo,
        base,
        hours,
        files,
        head,
        tip,
    })
}

/// The changed paths `--files` names, one a line: a file, `-` for stdin, or none.
fn changed_files(files: Option<&str>) -> std::io::Result<std::collections::BTreeSet<String>> {
    let text = match files {
        None => String::new(),
        Some("-") => std::io::read_to_string(std::io::stdin())?,
        Some(f) => std::fs::read_to_string(f)?,
    };
    Ok(text
        .lines()
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect())
}

/// `hub-cases red-main`: the tests red on a repo's base branch that the given changed files do not
/// fix, one a line; exit 1 when there is one, 2 on a bad argument or an unreadable ledger.
fn red_main_main(args: &[String]) -> ExitCode {
    let a = match red_main_args(args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("hub-cases: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let changed = match changed_files(a.files.as_deref()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("hub-cases: --files: {e}");
            return ExitCode::from(2);
        }
    };
    let rows = match red_main::recent_rows(&cases::root(), &a.repo, a.hours) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("hub-cases: {e}");
            return ExitCode::from(2);
        }
    };
    let since = hub_core::jobs::now() - a.hours * 3600;
    // With no --tip, git is not asked and no file reads deleted.
    let gone = |sha: &str| {
        if a.tip.is_empty() {
            Default::default()
        } else {
            red_main::gone_since(std::path::Path::new("."), &a.tip, sha)
        }
    };
    let held = red_main::held(&rows, &a.base, since, &changed, &a.head, &gone);
    for red in &held {
        println!("{}", red.line());
    }
    ExitCode::from(!held.is_empty() as u8)
}

/// The flags of `hub-cases main-green`.
struct MainGreenArgs {
    repos: Vec<String>,
    base: String,
    filed: Filed,
    files: Vec<String>,
}

/// Parses `hub-cases main-green`'s flags; Err is the message to print before USAGE. A project is its
/// repos that declare a test workflow, by `registry`: none is no error here, as nothing can be green.
fn main_green_args(
    args: &[String],
    registry: impl FnOnce() -> Option<project_map::Registry>,
) -> Result<MainGreenArgs, String> {
    let (mut repo, mut project, mut from, mut by) = (None, None, None, None);
    let (mut base, mut files) = ("main".to_string(), Vec::new());
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if !a.starts_with("--") {
            files.push(a.rsplit('/').next().unwrap_or(a).to_string());
            continue;
        }
        let v = it.next().ok_or(format!("{a} needs a value"))?;
        let epoch = || v.parse::<i64>().map_err(|e| format!("{a}: {e}"));
        match a.as_str() {
            "--repo" => repo = Some(v.clone()),
            "--project" => project = Some(v.clone()),
            "--base" => base = v.clone(),
            "--from" => from = Some(epoch()?),
            "--by" => by = Some(epoch()?),
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    let by = by.ok_or("main-green needs --by")?;
    if files.is_empty() {
        return Err("main-green needs a test file".into());
    }
    let repos = match (repo, project) {
        (Some(r), None) => vec![r],
        (None, Some(p)) => {
            let map = registry().ok_or("main-green --project: no project map to read")?;
            let mut repos = map.repos(&p);
            repos.retain(|r| !map.test_workflows(r).is_empty());
            repos
        }
        _ => return Err("main-green needs one of --repo and --project".into()),
    };
    Ok(MainGreenArgs {
        repos,
        base,
        filed: Filed {
            from: from.unwrap_or(by),
            by,
        },
        files,
    })
}

/// `hub-cases main-green`: exit 0 with the reason when every file named is green on the base of one of
/// the repos, 1 when none says so, 2 on a bad argument or an unreadable ledger.
fn main_green_main(args: &[String]) -> ExitCode {
    let a = match main_green_args(args, project_map::Registry::load) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("hub-cases: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    if a.repos.is_empty() {
        eprintln!("hub-cases: no repo of that project declares a test workflow");
    }
    let (root, now) = (cases::root(), hub_core::jobs::now());
    for repo in &a.repos {
        match main_green::ask(&root, repo, &a.base, a.filed, &a.files, now) {
            Ok(Verdict::Green(why)) => {
                println!("{why}");
                return ExitCode::SUCCESS;
            }
            Ok(Verdict::Red(why)) => eprintln!("hub-cases: {repo}: {why}"),
            Err(e) => {
                eprintln!("hub-cases: {repo}: {e}");
                return ExitCode::from(2);
            }
        }
    }
    ExitCode::from(1)
}

/// What `hub-cases failed` prints for each failed test, the fields ci-failures.py reads.
fn failed_json(l: &junit::Loaded) -> Vec<serde_json::Value> {
    l.failed()
        .into_iter()
        .map(|(s, c)| {
            serde_json::json!({"tier": s.tier, "suite": s.suite, "name": c.test,
                "fullname": c.fullname, "message": c.failure_log})
        })
        .collect()
}

/// `hub-cases failed`: one attempt's failed tests as JSON; exit 1 when its results could not be read.
fn failed_main(args: &[String]) -> ExitCode {
    let (mut repo, mut run, mut attempt) = (None, None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |what: &str| it.next().cloned().ok_or(format!("{a} needs {what}"));
        let num = |v: String| v.parse::<u64>().map_err(|e| format!("{a}: {e}"));
        let parsed = match a.as_str() {
            "--repo" => val("a repo").map(|v| repo = Some(v)),
            "--run" => val("a run id").and_then(num).map(|n| run = Some(n)),
            "--attempt" => val("an attempt")
                .and_then(num)
                .and_then(|n| u32::try_from(n).map_err(|e| format!("--attempt: {e}")))
                .map(|n| attempt = Some(n)),
            _ => Err(format!("unknown argument {a}")),
        };
        if let Err(e) = parsed {
            eprintln!("hub-cases: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    }
    let (Some(repo), Some(run), Some(attempt)) = (repo, run, attempt) else {
        eprintln!("hub-cases: failed needs --repo, --run and --attempt\n{USAGE}");
        return ExitCode::from(2);
    };
    let registry = project_map::Registry::load();
    let pick = junit::PickRun::named(registry.as_ref(), &repo, run, attempt);
    let cache = hub_core::jobs::Paths::from_env().cache;
    let loaded = match junit::load(&cache, &pick, &System) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("hub-cases: {repo} run {run} attempt {attempt}: {e}");
            return ExitCode::from(1);
        }
    };
    if !loaded.errors.is_empty() {
        for e in &loaded.errors {
            eprintln!("hub-cases: could not read {}", e.full());
        }
        return ExitCode::from(1);
    }
    let ledger = builds::read(&builds::Paths::from_env(), None, hub_core::jobs::now());
    let failed = failed_json(&hub_core::run_page::applied(&ledger, &repo, &loaded));
    match serde_json::to_string(&failed) {
        Ok(doc) => {
            println!("{doc}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("hub-cases: {e}");
            ExitCode::from(1)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rest = args.get(1..).unwrap_or(&[]);
    let rest = match args.first().map(String::as_str) {
        Some("ingest") => rest,
        Some("score") => return score_main(rest, false),
        Some("causes") => return score_main(rest, true),
        Some("class-history") => return class_history_main(rest),
        Some("check") => return check_main(rest),
        Some("red-main") => return red_main_main(rest),
        Some("main-green") => return main_green_main(rest),
        Some("failed") => return failed_main(rest),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let opts = match parse(rest) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("hub-cases: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let now = hub_core::jobs::now();
    let registry = project_map::Registry::load();
    let ledger = builds::read(&builds::Paths::from_env(), None, now);
    let runs = junit::all_finished(&ledger, registry.as_ref());
    let cache = scratch();
    let report = cases::ingest(&cases::root(), runs, &opts, now, &mut |run| {
        // the run before this one is read: its download goes
        let _ = std::fs::remove_dir_all(&cache);
        junit::fetched(&cache, run, &System)
    });
    let _ = std::fs::remove_dir_all(&cache);
    eprintln!("{}", report.says());
    for line in report.infra.iter().chain(&report.refused) {
        eprintln!("  {line}");
    }
    for e in &report.errors {
        eprintln!("hub-cases: {}", e.full());
    }
    if report.errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_score_stands_by_age_and_by_its_key() {
        let d = std::env::temp_dir().join(format!("hub-cases-stands-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("flake.json");
        assert!(
            !score_stands(&path, "k1"),
            "no score on disk stands for nothing"
        );
        std::fs::write(&path, "{}").unwrap();
        assert!(score_stands(&path, "k1"), "a fresh score stands");
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(old)
            .unwrap();
        assert!(
            !score_stands(&path, "k1"),
            "2 h old with no key is rescored"
        );
        write_score_key(&path, Some("k1"));
        assert!(
            score_stands(&path, "k1"),
            "2 h old over the same inputs stands"
        );
        assert!(
            !score_stands(&path, "k2"),
            "2 h old over moved inputs is rescored"
        );
        write_score_key(&path, None);
        assert!(!score_stands(&path, "k1"), "a keyless write drops the key");
        write_score_key(&path, None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn if_stale_is_for_a_whole_score() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(parse_score(&args(&["--if-stale"])).is_ok());
        assert!(parse_score(&args(&["--if-stale", "--repo", "x"])).is_err());
        assert!(parse_score(&args(&["--if-stale", "--out", "f"])).is_err());
    }

    use super::*;

    const MAP: &str = r#"{"paths":{},"trackers":{
        "dotfiles":{"github":"acme/dot","testWorkflows":["tests.yml"]},
        "runtime":{"repo":"dotfiles"},"plain":{"github":"acme/plain"}}}"#;

    fn git(dir: &Path, args: &[&str]) {
        agent_core::git_fixture::git(dir, args);
    }

    #[test]
    fn the_cause_table_is_read_at_origin_main_not_the_working_tree() {
        let root = std::env::temp_dir().join(format!("hub-cases-causes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (origin, clone) = (root.join("origin"), root.join("clone"));
        let rel = "config/ci/flake-causes.json";
        std::fs::create_dir_all(origin.join("config/ci")).unwrap();
        git(&origin, &["init", "-q", "-b", "main"]);
        git(
            &origin,
            &["commit", "-q", "--allow-empty", "-m", "before the move"],
        );
        std::fs::write(
            origin.join(rel),
            r#"{"causes": [{"name": "frame-timing", "signatures": [{"regex": "frame"}]}],
                "policy": {"gateFalseRedBudget": {"value": 0.01}}}"#,
        )
        .unwrap();
        git(&origin, &["add", rel]);
        git(
            &origin,
            &["commit", "-q", "-m", "the table moves to config/ci"],
        );
        git(&root, &["clone", "-q", &origin.to_string_lossy(), "clone"]);
        // the checkout sits behind main, with a stale table of its own in the working tree
        git(&clone, &["reset", "-q", "--hard", "HEAD~1"]);
        std::fs::create_dir_all(clone.join("config/ci")).unwrap();
        std::fs::write(clone.join(rel), r#"{"causes": []}"#).unwrap();
        let reg = |table: &str| {
            project_map::Registry::parse(&format!(
                r#"{{"paths": {{"{}": "ucp"}},
                    "trackers": {{"ucp": {{"github": "Org/Unity", "flakeCauses": "{table}"}}}}}}"#,
                clone.display()
            ))
            .unwrap()
        };
        let c = causes_of(&System, Some(&reg(rel)), "Org/Unity")
            .unwrap()
            .unwrap();
        assert_eq!(c.classify("a frame was late"), Some("frame-timing"));
        let s = flake::Scorer::new(flake::Opts::default()).finish("Org/Unity", Some(&c), 0);
        assert_eq!(s.false_red_window.budget, 0.01);
        assert_eq!(
            s.false_red_window.budget_from,
            "origin/main:config/ci/flake-causes.json"
        );
        // negative control: a table origin/main does not hold names no causes and is not an error
        let none = causes_of(&System, Some(&reg("no.json")), "Org/Unity").unwrap();
        assert!(none.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn args(words: &str) -> Result<MainGreenArgs, String> {
        let words: Vec<String> = words.split(' ').map(String::from).collect();
        main_green_args(&words, || project_map::Registry::parse(MAP))
    }

    #[test]
    fn main_green_reads_a_projects_test_repos_and_file_names() {
        let a = args("--project runtime --by 9 tests/unit/a.bats b.bats").unwrap();
        assert_eq!(a.repos, ["acme/dot"]);
        assert_eq!(a.files, ["a.bats", "b.bats"]);
        assert_eq!((a.filed.from, a.filed.by, a.base.as_str()), (9, 9, "main"));
        let a = args("--repo o/r --base dev --from 3 --by 9 a.bats").unwrap();
        assert_eq!((a.filed.from, a.filed.by, a.base.as_str()), (3, 9, "dev"));
        assert_eq!(a.repos, ["o/r"]);
        // a project with no test workflow has no repo to be green in
        assert!(args("--project plain --by 9 a.bats")
            .unwrap()
            .repos
            .is_empty());
    }

    #[test]
    fn main_green_refuses_a_call_it_cannot_judge() {
        for bad in [
            "--project runtime a.bats",
            "--project runtime --by 9",
            "--by 9 a.bats",
            "--project runtime --repo o/r --by 9 a.bats",
            "--project runtime --by soon a.bats",
            "--project runtime --by 9 --hours 3 a.bats",
        ] {
            assert!(args(bad).is_err(), "{bad}");
        }
    }
}
