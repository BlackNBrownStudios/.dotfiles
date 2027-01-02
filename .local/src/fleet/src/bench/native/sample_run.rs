//! The sample verbs: `sample`, one sampler pass, and the live ETA readers `eta`, `report` and
//! `accuracy`. A pass reads the live session rows from the fleet state document, stamps each with its
//! carried stall and wait runs, appends them to the progress log (progress.rs), adds an estimate for
//! each new phase count and a score for each finished estimate (sample.rs), then publishes the window
//! (the pipeline snapshot, the fleet_bench, fleet_projects and fleet_after_merge textfiles, and the asks
//! that hold an idle epic), runs one findings pass, refreshes the fleet-cost file and one kept read. Docs: the fleet-bench skill, `references/verbs.md`.

use super::io::{self, Cache, Temp};
use super::{bottleneck, chain_run, conf, epics_run, kept_run, kpi_run, reads, verbs};
use crate::bench::{board, oldest_request, progress, prom, sample};
use fleet_base::json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// hub projects --json takes about 1 s; past this the pass drops fleet_projects.prom.
const HUB_TIMEOUT_S: &str = "30";
/// The closed apply items fleet_after_merge.prom lists; ConvergenceDrift reads only a dry run under 2 days old.
const AFTER_MERGE_DAYS: i64 = 2; // mechanism: ConvergenceDrift reads only a dry run under 2 days old
/// The most one fleet-cost run may take.
const COST_TIMEOUT_S: &str = "240";
/// Where every peer reads the pipeline snapshot, under its state home.
const PIPELINE_REL: &str = "agentctl/pipeline/pipeline.json";
/// The bench store's files.
struct Store {
    dir: PathBuf,
    log: progress::Log,
}

impl Store {
    fn open() -> Result<Store, i32> {
        let dir = conf::bench_dir().map_err(|e| {
            io::say(&e);
            1
        })?;
        Ok(Store {
            log: progress::Log::at(&dir),
            dir,
        })
    }

    fn estimates(&self) -> PathBuf {
        self.dir.join("estimates.jsonl")
    }

    fn scores(&self) -> PathBuf {
        self.dir.join("scores.jsonl")
    }

    /// The newest sample's rows joined with each session's newest estimate (sample.rs `live`, with
    /// the phase history); none with no sample.
    fn live(&self) -> Result<Vec<Value>, String> {
        if !self.log.has() {
            return Ok(Vec::new());
        }
        sample::live(&self.log.all()?, &sample::rows(&self.estimates())?, true)
    }
}

/// A number setting.
fn real(key: &str) -> Result<f64, String> {
    let v = conf::get(key);
    v.trim()
        .parse()
        .map_err(|_| format!("{key} is {v:?}, not a number"))
}

fn cal() -> Result<sample::Cal, String> {
    Ok(sample::Cal {
        min_n: real("BENCH_CAL_MIN_N")?,
        lo: real("BENCH_CAL_MIN")?,
        hi: real("BENCH_CAL_MAX")?,
    })
}

/// The window's start and the gap a sample may own: BENCH_WINDOW_H before `t`, BENCH_GAP_CAP_MIN.
fn window(t: i64) -> Result<(i64, i64), String> {
    Ok((
        t - conf::whole("BENCH_WINDOW_H")? * 3600,
        conf::whole("BENCH_GAP_CAP_MIN")? * 60,
    ))
}

/// `vs` appended to `f`, saying a write that failed.
fn add_lines(f: &Path, vs: &[Value]) {
    use std::io::Write;
    if vs.is_empty() {
        return;
    }
    let put = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(f)
        .and_then(|mut h| h.write_all(io::json_lines(vs).as_bytes()));
    if let Err(e) = put {
        io::say(&format!("{}: {e}", f.display()));
    }
}

/// `body` written to `f` through a temp file beside it, mode 0644, renamed into place, so no reader
/// sees half of it; the temp file is removed when any step fails.
fn put_file(f: &Path, body: &str) -> std::io::Result<()> {
    fs::create_dir_all(f.parent().unwrap_or(Path::new(".")))?;
    agent_core::files::replace_mode(f, body.as_bytes(), 0o644)
}

/// `fleet-bench sample`: one pass. Unreadable rows write no progress line, and the steps that need
/// none still run. A stale or missing state document (its reader's status 1) is fleet-state's red,
/// which its unit and the fleet-state-fresh watch report, so the pass is BLOCKED naming the reader's
/// reason and exits 0, as a fleet-dispatch pass is: failing here filed a second red against
/// agentctl@fleet-bench (ar-8349). A step of this sampler failing is FAILED.
pub(super) fn sample_verb(_args: &[String]) -> i32 {
    let st = match Store::open() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    // held to the end: the lock is what keeps a second pass from starting
    let _lock = match pass_lock(&st.dir) {
        Ok(Some(l)) => l,
        Ok(None) => {
            io::say("another sample is running");
            return 0;
        }
        Err(rc) => return rc,
    };
    let cache = match verbs::cache() {
        Ok(c) => c,
        Err(rc) => return rc,
    };
    let t = io::now();
    let rows = match session_rows(t, &cache) {
        Ok(r) if !r.is_empty() => r,
        Ok(_) => {
            io::say("no live session");
            tail(&st, t, &cache);
            super::review::outcome("NOOP", "no live session");
            return 0;
        }
        Err((rc, why)) => return unread(&st, t, &cache, rc, &why),
    };
    match record(&st, t, &rows) {
        Ok((e, s)) => {
            let n = rows.len();
            io::say(&format!("{n} sessions, {e} new estimates, {s} new scores"));
            tail(&st, t, &cache);
            super::review::outcome(
                "WORKED",
                &format!("{n} sessions, {e} estimates, {s} scores"),
            );
            0
        }
        Err(words) => {
            super::review::outcome("FAILED", words);
            1
        }
    }
}

/// The sampler's lock on the store, taken; None when another pass holds it.
fn pass_lock(dir: &Path) -> Result<Option<fs::File>, i32> {
    let lock = fs::create_dir_all(dir)
        .and_then(|()| {
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join(".lock"))
        })
        .map_err(|e| {
            io::say(&format!("{}: {e}", dir.display()));
            1
        })?;
    Ok(lock.try_lock().is_ok().then_some(lock))
}

/// A pass whose session rows did not read: no progress line, the steps that need none, then
/// BLOCKED (exit 0) when the reader said why (`rc` 2), else FAILED (exit 1).
fn unread(st: &Store, t: i64, cache: &Cache, rc: i32, why: &str) -> i32 {
    io::say(&format!(
        "the session rows are unreadable ({why}); no progress line written"
    ));
    tail(st, t, cache);
    if rc == 2 {
        let words = format!("the session rows are unreadable: {why}");
        super::review::outcome("BLOCKED", &words);
        return 0;
    }
    super::review::outcome("FAILED", &format!("the session rows step failed: {why}"));
    1
}

/// The rows carried, appended, and the estimates and scores they make added: the counts of new
/// estimates and scores, or the step that failed.
fn record(st: &Store, t: i64, rows: &[Value]) -> Result<(usize, usize), &'static str> {
    let carry = || -> Result<Vec<Value>, String> {
        let (since, cap) = window(t)?;
        let prev = board::values_in(&st.log.cat(since), "progress")?;
        Ok(sample::carry(since as f64, cap as f64, &prev, rows))
    };
    let rows = carry().map_err(|e| {
        io::say(&e);
        "the run carry step failed; no progress line written"
    })?;
    let seal = conf::whole("BENCH_PROGRESS_SEAL_BYTES").map(|b| b.max(0) as u64);
    if let Err(e) = seal.and_then(|b| st.log.seal(b, t)) {
        io::say(&e);
    }
    // a sample's rows go in one write after the seal, so they never span two files
    if let Err(e) = st.log.append(&io::json_lines(&rows)) {
        io::say(&e);
    }
    let p = st.log.all();
    let estimate = || -> Result<Vec<Value>, String> {
        let pace = sample::Pace {
            default_min: real("BENCH_DEFAULT_PHASE_MIN")?,
            basis_min: real("BENCH_BASIS_MIN_N")?,
        };
        let (e, s) = (sample::rows(&st.estimates())?, sample::rows(&st.scores())?);
        sample::estimates(
            t,
            &pace,
            &cal()?,
            p.as_ref().map_err(String::clone)?,
            &e,
            &s,
        )
    };
    let est = estimate().map_err(|e| {
        io::say(&e);
        "estimate step failed"
    })?;
    add_lines(&st.estimates(), &est);
    let score = || -> Result<Vec<Value>, String> {
        let (e, s) = (sample::rows(&st.estimates())?, sample::rows(&st.scores())?);
        sample::scores(p.as_ref().map_err(String::clone)?, &e, &s)
    };
    let sc = score().map_err(|e| {
        io::say(&e);
        "score step failed"
    })?;
    add_lines(&st.scores(), &sc);
    Ok((est.len(), sc.len()))
}

/// What every pass does after its rows, whether it had any.
fn tail(st: &Store, t: i64, cache: &Cache) {
    publish_window(st, t, cache);
    epic_idle_step(t, cache);
    findings_run(st, t);
    fleet_cost_step();
    kept_run::step_verb(&[]);
}

/// The asks that hold an idle epic, kept for the hub's state join so no reader rebuilds every
/// epic's chain. A pass that cannot read them leaves the last file, whose `at` marks it stale.
fn epic_idle_step(t: i64, cache: &Cache) {
    let put = || -> Result<(), String> {
        let bound = bottleneck::bound("epic_idle_h_max")?;
        let bound = bound.as_f64().ok_or("epic_idle_h_max is no number")?;
        let holds = epics_run::ask_holds(t, cache, bound)?;
        let file = agent_core::store::epic_idle_file();
        put_file(&file, &(holds.to_json() + "\n")).map_err(|e| format!("{}: {e}", file.display()))
    };
    if let Err(e) = put() {
        io::say(&format!("epic idle: {e}; the last file stays"));
    }
}

/// The live session rows as progress lines (NIGHTLY, CHECKOUT and SHARED rows have no session), or the
/// status and reason they do not read: 2 when the reader says the state document is stale or missing
/// (its status 1, `agent-core state rows`' contract: fleet-state's red to fix), 1 for any other
/// failure. A row held open on the human's word, fed by a failed source, paged after a failed
/// takeover or parked on an active hold is sampled so (sample.rs `session_rows`).
fn session_rows(t: i64, cache: &Cache) -> Result<Vec<Value>, (i32, String)> {
    let fail = |rc: i32, why: String| {
        io::say(&why);
        (rc, why)
    };
    let state = reads::state_file().map_err(|e| fail(1, e))?;
    let mut argv = io::words(&conf::get("BENCH_SESSIONS_CMD"));
    argv.extend([state.display().to_string(), t.to_string()]);
    let Some((prog, args)) = argv.split_first() else {
        return Err(fail(1, "BENCH_SESSIONS_CMD is empty".into()));
    };
    let out = fleet_base::stream::output(Command::new(prog).args(args).stdin(Stdio::null()))
        .map_err(|e| fail(1, format!("cannot run {prog}: {e}")))?;
    let err = String::from_utf8_lossy(&out.stderr);
    let why = err.lines().rev().find(|l| !l.trim().is_empty());
    let why = why.unwrap_or("no reason given").to_string();
    match out.status.code() {
        Some(0) => {}
        Some(1) => return Err((2, why)),
        _ => return Err((1, why)),
    }
    let doc = board::values_in(&String::from_utf8_lossy(&out.stdout), "the session rows")
        .map_err(|e| fail(1, e))?;
    let holds = session_holds(&doc, cache);
    sample::session_rows(t, &holds, &doc).map_err(|e| fail(1, e))
}

/// {session_id: resource}, one entry per STALLED session parked on an active hold: its own running
/// item (an `also` item is not the work it stalls on) carries hold:<resource> in its queue tags and
/// BENCH_HOLD_CHECK_CMD --no-caller --for the item's grant names says held (status 1), so the hold
/// is in force and grants it none. Only STALLED rows are asked, so a pass with none reads no queue. A
/// row, queue or check that cannot be read adds nothing: a failed read leaves the stall counted,
/// never hides one. Why: on 2026-12-13 fleet-bottleneck tripped on a session waiting out the forgejo
/// hold, which only the hold's end could move (ar-9602).
fn session_holds(doc: &[Value], cache: &Cache) -> Value {
    let mut out = Value::obj(Vec::new());
    let pairs: Vec<(&str, String)> = doc
        .iter()
        .filter(|r| {
            r.str_at("bucket") == "STALLED"
                && !r.str_at("session_id").is_empty()
                && r.at("item").str_at("is") == "own"
        })
        .map(|r| (r.str_at("session_id"), r.at("item").at("slug").text()))
        .collect();
    if pairs.is_empty() {
        return out;
    }
    let (rc, text) = cache.read(&io::words(&conf::get("BENCH_ITEMS_CMD")));
    let Some(items) = board::values_in(&text, "items").ok().filter(|_| rc == 0) else {
        return out;
    };
    for (sid, slug) in pairs {
        let tags = items
            .iter()
            .filter(|i| i.at("slug").as_str() == Some(slug.as_str()))
            .flat_map(|i| {
                i.str_at("tags")
                    .split(' ')
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            });
        for res in tags.filter_map(|t| fleet_store::queue::gatetag::hold_res(&t)) {
            if held(&res, &slug) {
                out.put(sid, Value::Str(res));
                break;
            }
        }
    }
    out
}

/// BENCH_HOLD_CHECK_CMD says the hold on `res` is in force for `slug`'s grant names (its status 1).
fn held(res: &str, slug: &str) -> bool {
    let mut ask = io::words(&conf::get("BENCH_GRANT_NAMES_CMD"));
    ask.push(slug.to_string());
    let names = match crate::bench::sources_read::run(&ask) {
        (0, text) => text,
        _ => String::new(),
    };
    let mut names: Vec<&str> = names.split_whitespace().collect();
    if names.is_empty() {
        names.push(slug);
    }
    let mut argv = io::words(&conf::get("BENCH_HOLD_CHECK_CMD"));
    argv.extend([res, "--no-caller", "--for"].map(String::from));
    argv.extend(names.iter().map(|n| n.to_string()));
    let Some((prog, args)) = argv.split_first() else {
        return false;
    };
    let mut check = Command::new(prog);
    check
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    fleet_base::output(&mut check).is_ok_and(|o| o.status.code() == Some(1))
}

/// One pipeline read for the snapshot and the gauges, so the line and Grafana cannot disagree, then
/// the textfiles where node_exporter reads them. The snapshot comes first: it does not depend on the
/// session progress the gauges need, and neither does fleet_projects.prom, which is removed when hub
/// cannot be read: its series go stale rather than flatlining on old numbers. fleet_after_merge.prom
/// is removed too when the queue cannot be read, so ConvergenceDrift fires rather than trusting an old
/// list of owned hosts. A machine with no textfile collector writes none of them.
fn publish_window(st: &Store, t: i64, cache: &Cache) {
    let snapshot = PathBuf::from(conf::get("PIPELINE_SNAPSHOT"));
    let pl = match chain_run::pipeline_read(t, cache) {
        (0, text) => {
            let text = text.trim_end_matches('\n');
            match put_file(&snapshot, &format!("{text}\n")) {
                Ok(()) => pipeline_push(&snapshot),
                Err(_) => io::say(&format!("could not write {}", snapshot.display())),
            }
            let first = board::values_in(text, "the pipeline")
                .ok()
                .and_then(|v| v.into_iter().next());
            first.unwrap_or(Value::Null)
        }
        _ => {
            io::say("pipeline: the rollup failed; the last snapshot stays");
            Value::obj(vec![("steps", Value::Arr(Vec::new()))])
        }
    };
    let Some(dir) = fleet_base::promtext::textfile_dir() else {
        return;
    };
    let dir = Path::new(&dir);
    let gone = |name: &str, said: &str| {
        let _ = fs::remove_file(dir.join(name));
        io::say(said);
    };
    let write = |name: &str, body: Result<String, String>| {
        body.and_then(|b| put_file(&dir.join(name), &b).map_err(|e| e.to_string()))
    };
    if write("fleet_projects.prom", projects_prom()).is_err() {
        gone(
            "fleet_projects.prom",
            "hub projects unreadable; fleet_projects.prom removed",
        );
    }
    if write("fleet_after_merge.prom", after_merge_prom(t, cache)).is_err() {
        gone(
            "fleet_after_merge.prom",
            "queue unreadable; fleet_after_merge.prom removed",
        );
    }
    if st.log.has() && write("fleet_bench.prom", bench_prom(st, t, &pl, cache)).is_err() {
        io::say("could not write fleet_bench.prom");
    }
}

/// The fleet_projects.prom lines: each project's state and its open release window, from hub's cards
/// (stages.md "Project state" and "Release windows"; prom.rs `projects`).
fn projects_prom() -> Result<String, String> {
    let mut argv = vec!["timeout".to_string(), HUB_TIMEOUT_S.to_string()];
    argv.extend(io::words(&conf::get("BENCH_HUB_PROJECTS_CMD")));
    let text = io::command_any(&argv.iter().map(String::as_str).collect::<Vec<_>>());
    let hub = board::values_in(&text, "hub projects")?.into_iter().next();
    match hub.as_ref().map(|h| h.at("cards")) {
        Some(Value::Arr(cards)) => Ok(prom::projects(cards)),
        _ => Err("the hub projects hold no cards array".into()),
    }
}

/// The fleet_after_merge.prom lines: the hosts each after-merge apply item owns (prom.rs
/// `after_merge`), from the items queued or closed in AFTER_MERGE_DAYS. The queue is thousands of
/// items: they are read here, never passed as an argument.
fn after_merge_prom(t: i64, cache: &Cache) -> Result<String, String> {
    let since = t - AFTER_MERGE_DAYS * 86400;
    let mut argv = io::words(&conf::get("BENCH_ALL_ITEMS_CMD"));
    argv.extend([
        "--since".to_string(),
        fleet_base::clock::day_of(since.div_euclid(86400)),
    ]);
    let (rc, text) = cache.read(&argv);
    if rc != 0 {
        return Err("the queue read failed".into());
    }
    prom::after_merge(&board::values_in(&text, "the queue")?, since)
}

/// The fleet_bench.prom lines: the scorecard's window per project, waiting and stalled hours summed
/// over the project's sessions. The KPIs ride along so a reader never runs `kpi`. A part that does not
/// read is left out, as the sampler's other steps are.
fn bench_prom(st: &Store, t: i64, pl: &Value, cache: &Cache) -> Result<String, String> {
    let kpis = kpi_run::now_of(t, cache, None).map_or_else(|| Value::obj(Vec::new()), |(k, _)| k);
    let (since, cap) = window(t)?;
    let windows = board::values_in(&st.log.cat(since), "progress")
        .and_then(|p| sample::window(since as f64, cap as f64, &p))
        .unwrap_or_else(|e| {
            io::say(&e);
            Vec::new()
        });
    let (_, board_text) = cache.read(&io::words(&conf::get("BENCH_BOARD_CMD")));
    let requested = board::values_in(&board_text, "the board")
        .and_then(|b| oldest_request::oldest(&b, t))
        .unwrap_or_default();
    let prio = match chain_run::prio_defaults(cache, "json") {
        (0, text) => board::values_in(&text, "prio-defaults").unwrap_or_default(),
        _ => Vec::new(),
    };
    let (window_h, vitals) = (conf::get("BENCH_WINDOW_H"), conf::get("BENCH_VITALS"));
    prom::bench(&prom::Bench {
        window_h: &window_h,
        vitals: &vitals,
        pipeline: pl,
        kpis: &kpis,
        windows: &windows,
        requested: &requested,
        prio: &prio,
    })
}

/// On the fleet lease holder, every peer on the roster gets the snapshot just written as its own
/// pipeline.json, through `fleet-host-run`, the one ssh path to a worker. fleet-bench runs only on the
/// holder, so without it each peer's Flow and Home read the copy from the last time it held the lease
/// (ar-7718). Off the holder (a hand run) nothing leaves, and neither does a snapshot written anywhere
/// but the default path every peer reads. A peer that does not answer keeps its last copy, whose as_of
/// marks it stale; the pass names it and goes on.
fn pipeline_push(snapshot: &Path) {
    if !fleet_store::hosts::lease_held() {
        return;
    }
    let state = std::env::var("XDG_STATE_HOME")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("{}/.local/state", conf::home()));
    if snapshot != Path::new(&state).join(PIPELINE_REL) {
        return;
    }
    let Ok(text) = fs::read_to_string(snapshot) else {
        return;
    };
    let peers = fleet_store::hosts::peers(&fleet_store::hosts::Cfg::from_env()).unwrap_or_default();
    let roster = fleet_store::hosts::roster_text();
    let failed: Vec<String> = fleet_base::stream::scope(|s| {
        let pushes: Vec<_> = peers
            .iter()
            .map(|h| {
                let (text, roster) = (&text, &roster);
                (
                    h,
                    s.spawn(move || crate::host_ssh::put(h, PIPELINE_REL, &[], text, roster)),
                )
            })
            .collect();
        pushes
            .into_iter()
            .filter_map(|(h, p)| (!p.join().unwrap_or(false)).then(|| h.clone()))
            .collect()
    });
    if !failed.is_empty() {
        io::say(&format!(
            "pipeline: {} did not take the snapshot; each keeps its last copy",
            failed.join(" ")
        ));
    }
}

/// One findings pass: what the rules read (Prometheus now and a sample and two back, the merges, a
/// day of progress) handed to one `store findings-run`, which evaluates, stamps and appends to
/// findings.jsonl (cli/findings_cmd.rs; the rules and their whys: findings.rs). A source that cannot
/// be read is null there, and the pass says so on stderr. Never fails the sample.
fn findings_run(st: &Store, t: i64) {
    let now = t.to_string();
    let snap = |pick: &[&str]| {
        let mut a = vec!["prom-snapshot".to_string(), "--now".into(), now.clone()];
        a.extend(pick.iter().map(|w| w.to_string()));
        match crate::bench::cli::answer(&a, b"", false) {
            (0, text) => Some(text.trim_end_matches('\n').to_string()),
            _ => None,
        }
    };
    // all three or none, as the rules compare them
    let prom = match (
        snap(&["--match"]),
        snap(&["--back", "1"]),
        snap(&["--back", "2"]),
    ) {
        (Some(a), Some(b), Some(c)) => format!("{a}\n{b}\n{c}\n"),
        _ => "null\nnull\nnull\n".into(),
    };
    let (_, merges) = crate::bench::cli::answer(
        &["merge-rows".into(), "--until".into(), now.clone()],
        b"",
        false,
    );
    let files = (
        Temp::new(prom.as_bytes()),
        Temp::new(merges.as_bytes()),
        Temp::new(st.log.cat(t - 86400).as_bytes()),
    );
    let (Ok(prom), Ok(merges), Ok(progress)) = files else {
        io::say("findings: no scratch file; no findings pass");
        return;
    };
    let args = [
        "findings-run",
        "--now",
        &now,
        "--dir",
        &st.dir.display().to_string(),
        "--kpi",
        &conf::get("KPI_THRESHOLDS"),
        "--prom",
        &prom.arg(),
        "--merges",
        &merges.arg(),
        "--progress",
        &progress.arg(),
    ]
    .map(String::from);
    let _ = crate::bench::cli::answer(&args, b"", false);
}

/// The whole fleet's list-price estimate over 24h, kept as BENCH_FLEET_COST_FILE (it must have
/// .total), run at most every BENCH_FLEET_COST_EVERY_MIN minutes. A failed run keeps the last file and
/// waits the same interval (its mtime touched), so a reader's outage costs one attempt per interval;
/// its as_of_epoch then reads stale on the Costs tab and in the KPI. Until a run succeeds,
/// `<file>.failed` makes every pass say the failure, so triage never reads it as recovered (ar-9518).
fn fleet_cost_step() {
    let file = PathBuf::from(conf::get("BENCH_FLEET_COST_FILE"));
    let failed = PathBuf::from(format!("{}.failed", file.display()));
    let said = "fleet-cost: the run failed; the last file stays";
    let every = conf::whole("BENCH_FLEET_COST_EVERY_MIN")
        .unwrap_or(30)
        .max(0) as u64;
    let age = fs::metadata(&file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|m| m.elapsed().ok());
    if age.is_some_and(|a| a.as_secs() < every * 60) {
        if failed.exists() {
            io::say(said);
        }
        return;
    }
    if let Some(d) = file.parent() {
        let _ = fs::create_dir_all(d);
    }
    let mut argv = vec!["timeout".to_string(), COST_TIMEOUT_S.to_string()];
    argv.extend(io::words(&conf::get("BENCH_FLEET_COST_CMD")));
    let out = io::command_ok(&argv.iter().map(String::as_str).collect::<Vec<_>>());
    let whole = out.filter(|o| {
        board::values_in(o, "fleet-cost")
            .is_ok_and(|v| v.last().is_some_and(|l| l.at("total").truthy()))
    });
    if let Some(o) = whole {
        if put_file(&file, &o).is_ok() {
            let _ = fs::remove_file(&failed);
            return;
        }
    }
    let _ = fs::File::options()
        .write(true)
        .open(&file)
        .and_then(|f| f.set_modified(std::time::SystemTime::now()));
    // lossy: the marker only repeats on later passes the warning said just below
    let _ = fs::write(&failed, "");
    io::say(said);
}

/// `fleet-bench eta [--json]`: each live session's ETA, a line each, or with `--json` one object each.
pub(super) fn eta_verb(args: &[String]) -> i32 {
    let st = match Store::open() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let rows = match st.live() {
        Ok(r) => r,
        Err(e) => {
            io::say(&e);
            return 1;
        }
    };
    let text = match args.first().map(String::as_str) {
        Some("--json") => io::json_lines(&rows.iter().map(sample::eta_json).collect::<Vec<_>>()),
        _ => rows
            .iter()
            .map(|r| sample::eta_line(r, false) + "\n")
            .collect(),
    };
    io::out(&text);
    0
}

/// `fleet-bench report`: the live sessions with their ETAs, how far the scored ETAs ran, and the last
/// outcome of the runners the bench watches.
pub(super) fn report_verb(_args: &[String]) -> i32 {
    let st = match Store::open() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    if !st.log.has() {
        io::out("no samples yet: run fleet-bench sample\n");
        return 0;
    }
    match report(&st) {
        Ok(text) => {
            io::out(&text);
            0
        }
        Err(e) => {
            io::say(&e);
            1
        }
    }
}

fn report(st: &Store) -> Result<String, String> {
    let all = st.log.all()?;
    let last = all
        .iter()
        .filter_map(|r| r.at("epoch").as_f64())
        .reduce(f64::max);
    let cal = cal()?;
    let mut out = format!(
        "Live sessions (sampled {}; ETA from measured phase times, x the basis's measured ratio once it has {} scores)\n",
        crate::bench::flow::hm(&last.map_or(Value::Null, Value::Num)),
        conf::get("BENCH_CAL_MIN_N")
    );
    out += &format!(
        "{:<42} {:<6} {:<8} {:<10} {}\n",
        "SESSION", "PHASE", "BUCKET", "ETA", "BASIS"
    );
    let live = sample::live(&all, &sample::rows(&st.estimates())?, true)?;
    out.extend(live.iter().map(|r| sample::eta_line(r, true) + "\n"));
    out +=
        "\nETA accuracy (error = actual finish - predicted; ratio = actual/predicted duration)\n";
    let scores = sample::rows(&st.scores())?;
    if scores.is_empty() {
        out += "  nothing scored yet: an ETA is scored when its session finishes\n";
    } else {
        let acc = sample::accuracy(&scores, &cal)?;
        out.extend(sample::accuracy_lines(&acc).into_iter().map(|l| l + "\n"));
        out.extend(score_lines(&scores)?.into_iter().map(|l| l + "\n"));
    }
    out.push('\n');
    let env = fleet_store::proof::Env::from_env();
    for r in ["fleet-bench", "fleet-review", "briefing"] {
        let last = fs::read_to_string(env.dir(r).join("last-outcome"));
        let last = last.map_or_else(
            |_| "none recorded (not run under agentctl yet)".to_string(),
            |l| l.trim_end_matches('\n').to_string(),
        );
        out += &format!("{r} last outcome: {last}\n");
    }
    Ok(out)
}

/// The JQ_LIB `median` of the numbers among `vs`, as jq prints it (`null` with none).
fn median_text(vs: impl Iterator<Item = f64>) -> String {
    let vs: Vec<f64> = vs.collect();
    fleet_base::json::median_of(&vs).to_json()
}

/// One accuracy line over `rows`, none with no rows: their count, median error and |error| and median
/// ratio (`-` with none) read at `err` and `rat`.
fn score_line(label: &str, rows: &[&Value], err: &str, rat: &str) -> Option<String> {
    if rows.is_empty() {
        return None;
    }
    let errs = || rows.iter().filter_map(|r| r.at(err).as_f64());
    let ratios: Vec<f64> = rows
        .iter()
        .map(|r| r.at(rat))
        .filter(|v| v.truthy())
        .filter_map(Value::as_f64)
        .collect();
    let ratio = agent_core::median(&ratios).map_or_else(|| "-".into(), |m| Value::Num(m).to_json());
    Some(format!(
        "  {label}: {} scored, median error {} min, median |error| {} min, median ratio {ratio}",
        rows.len(),
        median_text(errs()),
        median_text(errs().map(f64::abs)),
    ))
}

/// The report's lines under the per-kind ones: each kind calibrated (the factor-scaled error and
/// ratio), the three horizons, and how many finished before their first sample (`done_bound` upper),
/// whose real error is smaller than shown.
fn score_lines(scores: &[Value]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut kinds: Vec<(String, Vec<&Value>)> = Vec::new();
    for s in scores
        .iter()
        .filter(|s| *s.at("cal_eta_epoch") != Value::Null)
    {
        let k = sample::kind(s.at("basis"))?;
        match kinds.iter_mut().find(|(n, _)| *n == k) {
            Some((_, v)) => v.push(s),
            None => kinds.push((k, vec![s])),
        }
    }
    kinds.sort_by(|a, b| a.0.cmp(&b.0));
    for (k, rows) in &kinds {
        let label = format!("{k} calibrated");
        out.extend(score_line(&label, rows, "cal_error_min", "cal_ratio"));
    }
    // jq orders null below every number, so a score with no horizon reads as under 2h
    let horizon = |s: &&Value| s.at("horizon_min").as_f64().unwrap_or(f64::MIN);
    let band = |lo: f64, hi: f64| -> Vec<&Value> {
        scores
            .iter()
            .filter(|s| (lo..hi).contains(&horizon(s)))
            .collect()
    };
    for (label, rows) in [
        ("horizon under 2h", band(f64::MIN, 120.0)),
        ("horizon 2-8h", band(120.0, 480.0)),
        ("horizon over 8h", band(480.0, f64::INFINITY)),
    ] {
        out.extend(score_line(label, &rows, "error_min", "ratio"));
    }
    let upper = scores
        .iter()
        .filter(|s| s.str_at("done_bound") == "upper")
        .count();
    if upper > 0 {
        out.push(format!(
            "  {upper} finished before their first sample, so their real error is smaller than shown"
        ));
    }
    Ok(out)
}

/// `fleet-bench accuracy --json`: one object per basis kind, how far its raw ETAs ran and the factor
/// a new estimate of that kind gets; nothing before any score.
pub(super) fn accuracy_verb(args: &[String]) -> i32 {
    if args.first().map(String::as_str) != Some("--json") {
        io::say("usage: fleet-bench accuracy --json");
        return 2;
    }
    let st = match Store::open() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let acc = sample::rows(&st.scores()).and_then(|s| sample::accuracy(&s, &cal()?));
    match acc {
        Ok(rows) => {
            io::out(&io::json_lines(&rows));
            0
        }
        Err(e) => {
            io::say(&e);
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        fleet_base::json::parse(s).unwrap()
    }

    #[test]
    fn score_lines_band_by_horizon_group_calibrated_by_kind_and_count_upper_bounds() {
        let scores = [
            v(
                r#"{"basis":"session(3)","horizon_min":30,"error_min":-10,"ratio":0.5,"cal_eta_epoch":1,"cal_error_min":4,"cal_ratio":1.5}"#,
            ),
            v(
                r#"{"basis":"session(4)","horizon_min":60,"error_min":20,"ratio":null,"cal_eta_epoch":1,"cal_error_min":-2,"cal_ratio":0.5}"#,
            ),
            v(
                r#"{"basis":"default","horizon_min":200,"error_min":5,"ratio":2,"done_bound":"upper"}"#,
            ),
            v(r#"{"basis":"default","error_min":1,"ratio":1}"#),
        ];
        let got = score_lines(&scores).unwrap();
        assert_eq!(
            got,
            vec![
                "  session calibrated: 2 scored, median error 1 min, median |error| 3 min, median ratio 1",
                "  horizon under 2h: 3 scored, median error 1 min, median |error| 10 min, median ratio 0.75",
                "  horizon 2-8h: 1 scored, median error 5 min, median |error| 5 min, median ratio 2",
                "  1 finished before their first sample, so their real error is smaller than shown",
            ]
        );
    }

    #[test]
    fn a_line_with_no_ratio_reads_a_dash_and_none_with_no_rows() {
        let r = v(r#"{"error_min":-3,"ratio":null}"#);
        assert_eq!(
            score_line("x", &[&r], "error_min", "ratio").unwrap(),
            "  x: 1 scored, median error -3 min, median |error| 3 min, median ratio -"
        );
        assert_eq!(score_line("x", &[], "error_min", "ratio"), None);
    }

    #[test]
    fn put_file_replaces_whole_with_mode_0644_and_leaves_no_temp() {
        use std::os::unix::fs::PermissionsExt;
        let d = fleet_base::test_util::Scratch::new("sample-put-file");
        let f = d.0.join("sub/out.prom");
        put_file(&f, "a\n").unwrap();
        put_file(&f, "b\n").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "b\n");
        assert_eq!(
            fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o644
        );
        assert_eq!(fs::read_dir(d.0.join("sub")).unwrap().count(), 1);
    }

    #[test]
    fn accuracy_wants_json() {
        assert_eq!(accuracy_verb(&["--text".into()]), 2);
        assert_eq!(accuracy_verb(&[]), 2);
    }
}
