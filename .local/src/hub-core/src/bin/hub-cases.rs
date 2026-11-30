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
//! hub-cases flips
//! ```
//!
//! `check` is what Sentinel's `flake-false-red` and `flake-json-stale` watches run: it prints each
//! problem with `flake.json` a line and exits 1, or prints nothing and exits 0. `flips` runs after
//! each score and files one fix row per new flip of a case the quarantine does not hold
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

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use hub_core::builds;
use hub_core::cases::{self, Opts};
use hub_core::class_history;
use hub_core::flake;
use hub_core::flake_read;
use hub_core::flake_watch::{self, Filed, Filing};
use hub_core::junit;
use hub_core::session_actions::System;

/// The wall time a pass keeps to when no `--budget-secs` is given: under the unit's 600 s start
/// timeout, which `schedules-sync` has used some of.
const BUDGET_SECS: u64 = 240;

const USAGE: &str = "usage: hub-cases ingest [--repo OWNER/NAME] [--days N] [--cap N] [--budget-secs N] [--backfill [--bundle GLOB]...]\n       hub-cases score [--repo NAME] [--case TEXT] [--class CLASS] [--since DAY] [--until DAY] [--json] [--out FILE]\n       hub-cases causes [--repo NAME] [--since DAY] [--until DAY]\n       hub-cases class-history --repo NAME [--nights N] [--all] [--class CLASS] [--json]\n       hub-cases check false-red|stale\n       hub-cases flips";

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
            _ => return Err(format!("unknown argument {a}")),
        }
    }
    Ok(o)
}

/// The repo's cause table when this machine has its checkout; an unreadable table is an error, a
/// missing one is said and the score carries no causes.
fn causes_of(
    registry: Option<&project_map::Registry>,
    repo: &str,
) -> Result<Option<flake::Causes>, String> {
    let Some(path) = registry.and_then(|r| r.flake_causes_file(repo)) else {
        eprintln!("hub-cases: {repo}: no checkout here, so no cause table: causes are not named");
        return Ok(None);
    };
    if !path.is_file() {
        eprintln!(
            "hub-cases: {repo}: no {}: causes are not named",
            path.display()
        );
        return Ok(None);
    }
    flake::Causes::load(&path).map(Some)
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
    let mut scores = vec![];
    let mut failed = false;
    for repo in &repos {
        let scored = causes_of(registry.as_ref(), repo).and_then(|c| {
            let opts = flake::Opts {
                since: a.opts.since,
                until: a.opts.until,
                case: a.opts.case.clone(),
                class: a.opts.class.clone(),
            };
            flake::score_repo(&root, repo, opts, c.as_ref(), now)
        });
        match scored {
            Ok(s) => scores.push(s),
            Err(e) => {
                eprintln!("hub-cases: {repo}: {e}");
                failed = true;
            }
        }
    }
    if causes_only {
        for s in &scores {
            print!("{}", flake::causes_table(s));
        }
        return ExitCode::from(failed as u8);
    }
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
    }
    if a.json {
        println!("{doc}");
    } else {
        for s in &scores {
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
        eprintln!("hub-cases: could not read {e}");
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

/// The board a repo's fix row goes on: its project's tracker `owner`, else the project itself.
fn board(registry: &project_map::Registry, repo: &str) -> Option<String> {
    let (key, t) = registry.trackers().find(|(_, t)| {
        t.get("github")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.eq_ignore_ascii_case(repo))
    })?;
    Some(
        t.get("owner")
            .and_then(|v| v.as_str())
            .filter(|o| !o.is_empty())
            .map_or_else(|| registry.canonical(key), str::to_string),
    )
}

/// `notes ptask <board> --agent add` for one filing. Exit 0 wrote it, 3 found an open twin and 4
/// sent it to the outbox, all of which are filed; anything else (the daily cap, the intake gate, a
/// shortlist, a broken install) stops the pass, since `notes` would answer the next row the same.
fn file_row(board: &str, f: &Filing) -> Filed {
    let mut cmd = std::process::Command::new("notes");
    cmd.args(["ptask", board, "--agent", "add", "--origin", "hub-cases"]);
    cmd.args(["--why", "fault"]);
    for d in f.details() {
        cmd.args(["--detail", &d]);
    }
    cmd.arg(f.title());
    match cmd.output() {
        Ok(o) if matches!(o.status.code(), Some(0 | 3 | 4)) => Filed::Done,
        Ok(o) => Filed::Stop(format!(
            "notes ptask {board} add: exit {}: {}",
            o.status.code().map_or("?".into(), |c| c.to_string()),
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => Filed::Stop(format!("notes: {e}")),
    }
}

/// `hub-cases flips`: one fix row per new flip of a case outside the quarantine.
fn flips_main(args: &[String]) -> ExitCode {
    if !args.is_empty() {
        eprintln!("hub-cases: flips takes no argument\n{USAGE}");
        return ExitCode::from(2);
    }
    let reading = flake_read::read(&flake::flake_json());
    let Some(file) = reading.file else {
        eprintln!(
            "hub-cases: flips: {}",
            reading.error.as_deref().unwrap_or("flake.json is missing")
        );
        return ExitCode::from(1);
    };
    let paths = builds::Paths::from_env();
    let lanes = match std::fs::read_to_string(&paths.quarantine) {
        Ok(t) => match hub_core::quarantine::parse(&t) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("hub-cases: flips: {}: {e}", paths.quarantine.display());
                return ExitCode::from(1);
            }
        },
        // no quarantine yet: nothing is held
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(e) => {
            eprintln!("hub-cases: flips: {}: {e}", paths.quarantine.display());
            return ExitCode::from(1);
        }
    };
    let registry = project_map::Registry::load();
    let mut file_one = |f: &Filing| match registry.as_ref().and_then(|r| board(r, &f.repo)) {
        Some(b) => file_row(&b, f),
        None => Filed::Skip(format!("{}: no project tracker names this repo", f.repo)),
    };
    match flake_watch::run(
        &file,
        &lanes,
        &flake_watch::seen_path(),
        hub_core::jobs::now(),
        &mut file_one,
    ) {
        Ok(pass) => {
            eprintln!("hub-cases: {}", pass.says());
            ExitCode::from(pass.failed() as u8)
        }
        Err(e) => {
            eprintln!("hub-cases: flips: {e}");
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
        Some("flips") => return flips_main(rest),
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
        eprintln!("hub-cases: {e}");
    }
    if report.errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
