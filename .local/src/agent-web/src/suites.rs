//! Infra's CI Tests section: one block (lane) per declared test workflow (`testWorkflows` in the
//! registry) of one repo, each with the suites of one finished run from hub-core's `junit`, and
//! the Quarantine table, one row per quarantined test of every repo, from hub-core's
//! `quarantine`. A lane's run is its default (`junit::lanes`: the latest nightly, else its newest
//! finished run) unless `trun` names one of its runs; `trun` is a comma list of run ids, one per
//! lane at most, so a pick in one lane leaves the others on their defaults. The repo is the one
//! the page names (`trepo`), else the repo of a run `trun` names, else the repo of the newest
//! finished run; a declared workflow with no finished run still has its lane, with a note and no
//! run. `repos` lists the repos a picker can switch to. Each run's artifacts are fetched when it
//! is first read and kept in a slot of its lane, so only the first look at a run waits on GitHub
//! and a pick in one lane never evicts another's. A failure of a test the run's repo holds in
//! quarantine counts as quarantined, applied on each read so a quarantine change shows without a
//! re-fetch. The suites are filtered and sorted here by `hub_core::table`, so the page only
//! draws, a page at a time: one view (`tq`, `ts`, `tsort`, `tdir`, `tpg`) applies to every lane,
//! the top `table` is the bar's summary over all of them and each lane's `table` its own columns,
//! counts and pager. The Quarantine's keys carry a `q` (`qq`, `qs`, `qsort`, `qdir`, `qpg`). An
//! opened suite reads its tests from `/api/tests/cases`, which uses the same kept read; their view
//! keys carry a `c` (`cq`, `cs`, `csort`, `cdir`, `cpg`). The quarantine rides the builds read, so
//! its file's change pushes the `builds` event the section already listens to.
//!
//! The Flake table is the page repo's cases from `flake.json` (`hub_core::flake_read`): verdict,
//! fails/runs, 95% bound, flips, cause and patterns, worst first, under a footer with the gate's
//! false-red line. Its keys carry an `f` (`fq`, `fs`, `fsort`, `fdir`, `fpg`). A file older than
//! `flake_read::FLAKE_STALE_SECS` or one that does not parse shows its line above the table; no file
//! draws nothing. The file is 16 MB, so it is parsed once per change (`flake_read::read`), and its
//! change wakes the section as the ledger's does (`Paths::is_ledger_file`).
//!
//! The drawn body is kept for the reads it was drawn from (`SHOWN`): the ledger read, the flake
//! file and the registry, each by identity, and the view keys. The ledger's runs are interned (`interned`): a read that derives the same runs is the same `Arc`, so a key built from any other `Arc<FromBuilds>` never hits. A reload, a second tab or the poll
//! on the same view inside one ledger read answers it without drawing again (one slot: two views
//! asked in turn draw each time); a lane that failed to load or a flake
//! file that did not read is shown and drawn again on the next request.

use std::sync::{Arc, Mutex, OnceLock};

use axum::http::StatusCode;
use hub_core::builds::{Builds, STALE_SECS};
use hub_core::flake::flake_json;
use hub_core::flake_read::{self, Reading};
use hub_core::jobs;
use hub_core::junit::{self, Case, Loaded, PickRun, Suite, Totals};
use hub_core::layout;
use hub_core::quarantine::{self, Entry};
use hub_core::queue::Item;
use hub_core::releases::Level;
use hub_core::run_page::applied;
use hub_core::session_actions::System;
use hub_core::table::{self, Summary, View};
use serde::{Deserialize, Serialize};

use crate::builds;
use crate::cache::{failed, off, ReadCache, Same, ViewCache, KEPT_VIEW_SECS};

/// The table view, under the section's own key prefix, and the run to show (a run id).
#[derive(Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Query {
    pub tq: String,
    pub ts: String,
    pub tsort: String,
    pub tdir: String,
    pub tpg: String,
    pub trun: String,
    /// The repo whose runs the picker offers: its slug or project name.
    pub trepo: String,
    pub qq: String,
    pub qs: String,
    pub qsort: String,
    pub qdir: String,
    pub qpg: String,
    pub fq: String,
    pub fs: String,
    pub fsort: String,
    pub fdir: String,
    pub fpg: String,
}

/// An opened suite: its tier and file name, and its tests' view under the `c` prefix.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct CasesQuery {
    pub run: u64,
    pub tier: String,
    pub suite: String,
    pub cq: String,
    pub cs: String,
    pub csort: String,
    pub cdir: String,
    pub cpg: String,
}

#[derive(Serialize)]
struct Shown<'a> {
    /// The ledger's age; a kept view has none, and each request adds its read's (`with_at`).
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<i64>,
    stale_after: i64,
    /// The repos with runs to pick from, the one with the newest run first.
    repos: Vec<&'a str>,
    /// The repo whose lanes `lanes` are.
    repo: Option<&'a str>,
    /// What every lane's suites add up to.
    totals: Totals,
    /// One block per declared workflow of the repo, in the order the registry declares them.
    lanes: Vec<serde_json::Value>,
    /// Why a repo or run asked for was not shown.
    errors: Vec<String>,
    /// The view over every lane's suites: the bar's chips, facets and search; each lane's own
    /// `table` carries its columns, counts and pager.
    table: Summary,
    quarantine: Held<'a>,
    flake: Flake<'a>,
}

/// One lane of the page: a declared test workflow, the run shown of it and that run's suites.
#[derive(Serialize)]
struct LaneShown<'a> {
    workflow: &'a str,
    /// The run shown: `trun`'s pick for this lane, else its default.
    run: Option<&'a PickRun>,
    /// `trun` named the run shown, so the picker keeps it when another lane's pick changes.
    pinned: bool,
    /// The lane's finished runs, newest first, for its picker.
    runs: &'a [&'a PickRun],
    /// `totals` in words, hub-core's `Totals::says`.
    says: String,
    totals: Totals,
    rows: Vec<&'a Suite>,
    fold: Option<String>,
    /// Why there is nothing to list when that is not a fault: no finished run, no artifacts.
    note: Option<String>,
    errors: Vec<String>,
    table: Summary,
}

/// The Quarantine table: each lane's line over one row per quarantined test.
#[derive(Serialize)]
struct Held<'a> {
    lanes: Vec<HeldLane<'a>>,
    rows: Vec<&'a Entry>,
    /// Why quarantine.json did not parse: the table's red line.
    error: Option<&'a hub_core::display::Shown>,
    table: Summary,
}

#[derive(Serialize)]
struct HeldLane<'a> {
    repo: String,
    says: String,
    level: Level,
    /// The nightly the counts came from.
    url: Option<&'a str>,
}

/// The Flake table: the page repo's cases from `flake.json`, worst first.
#[derive(Serialize)]
struct Flake<'a> {
    /// The repo these cases are of, as `flake.json` names it; none when it has no score of it.
    repo: Option<&'a str>,
    /// When the score was written, unix seconds.
    scored: Option<i64>,
    /// The cases scored, before the view's filter.
    cases: usize,
    /// The gate's false-red line over the policy window; none in a file from before it was scored.
    gate: Option<Gate>,
    /// Why the score cannot be trusted by its age.
    stale: Option<String>,
    /// Why the file did not parse: the table's red line.
    error: Option<&'a hub_core::display::Shown>,
    rows: Vec<&'a flake_read::Entry>,
    table: Summary,
}

#[derive(Serialize)]
struct Gate {
    says: String,
    level: Level,
}

fn flake<'a>(r: &'a Reading, repo: Option<&str>, now: i64, q: &Query) -> Flake<'a> {
    let file = r.file.as_deref();
    let scored = repo.and_then(|n| file?.repo(n));
    let cases: &[flake_read::Entry] = scored.map_or(&[], |s| &s.cases);
    let view = View::new::<flake_read::Entry>(&q.fq, &q.fs, &q.fsort, &q.fdir);
    let (mut rows, mut table) = view.summary(cases);
    let page = q.fpg.parse().unwrap_or(1);
    table::page(&mut rows, &mut table, page, layout::page_rows("quarantine"));
    Flake {
        repo: repo
            .and_then(|n| file?.repos.keys().find(|k| k.eq_ignore_ascii_case(n)))
            .map(String::as_str),
        scored: scored.map(|s| s.generated_at),
        cases: cases.len(),
        gate: scored.and_then(|s| s.window.as_ref()).map(|w| Gate {
            says: w.says(),
            level: w.level(),
        }),
        stale: file.and_then(|f| f.stale(now)),
        error: r.error.as_ref(),
        rows,
        table,
    }
}

fn held<'a>(b: &'a Builds, entries: &'a [Entry], q: &Query) -> Held<'a> {
    let view = View::new::<Entry>(&q.qq, &q.qs, &q.qsort, &q.qdir);
    let (mut rows, mut table) = view.summary(entries);
    let page = q.qpg.parse().unwrap_or(1);
    table::page(&mut rows, &mut table, page, layout::page_rows("quarantine"));
    Held {
        lanes: b
            .quarantine
            .iter()
            .map(|l| HeldLane {
                repo: project_map::canonical(&l.repo),
                says: l.says(),
                level: l.level(),
                url: l.url(),
            })
            .collect(),
        rows,
        error: b.quarantine_error.as_ref(),
        table,
    }
}

/// One lane and what reading its run produced.
struct LaneRead<'a> {
    workflow: &'a str,
    runs: &'a [&'a PickRun],
    run: Option<&'a PickRun>,
    /// `trun` named this run, so a pick in another lane keeps it.
    pinned: bool,
    loaded: Option<Arc<Loaded>>,
    errors: Vec<String>,
}

/// What a read of the ledger and each lane's run produced.
struct Read<'a> {
    builds: &'a Builds,
    /// `Shown::at`: none in a kept view.
    at: Option<i64>,
    flake: &'a Reading,
    runs: &'a [PickRun],
    repo: Option<&'a str>,
    lanes: Vec<LaneRead<'a>>,
    errors: Vec<String>,
}

/// Every error a lane read gave: its own, then each loaded run's, in their words.
fn lane_errors(l: &LaneRead) -> Vec<String> {
    let loaded = l.loaded.iter().flat_map(|a| &a.errors);
    l.errors
        .iter()
        .cloned()
        .chain(loaded.map(|e| e.full().to_string()))
        .collect()
}

fn render(r: &Read, q: &Query) -> String {
    let view = View::new::<Suite>(&q.tq, &q.ts, &q.tsort, &q.tdir);
    let page = q.tpg.parse().unwrap_or(1);
    let mut union: Vec<Suite> = vec![];
    let mut lanes = vec![];
    for l in &r.lanes {
        let applied = match (l.run, &l.loaded) {
            (Some(run), Some(ld)) => Some(applied(r.builds, &run.repo, ld)),
            _ => None,
        };
        let suites: &[Suite] = applied.as_ref().map_or(&[], |a| &a.suites);
        // the union is only counted, never drawn: a suite's tests stay with its lane
        union.extend(suites.iter().map(Suite::counts_only));
        let (rows, mut table) = view.summary(suites);
        let totals = junit::totals(suites);
        let (mut rows, fold) = junit::fold(&view, rows, &totals);
        table::page(&mut rows, &mut table, page, layout::page_rows("tests"));
        // the bar draws the facets once, over every lane
        table.facets.clear();
        let errors = lane_errors(l);
        let note = match (l.run, &l.loaded) {
            (None, _) => Some(format!(
                "{}: no finished run in the ledger (a cancelled or skipped run is not listed)",
                l.workflow
            )),
            (_, loaded) => loaded.as_ref().and_then(|a| a.note_words()),
        };
        let shown = LaneShown {
            workflow: l.workflow,
            run: l.run,
            pinned: l.pinned,
            runs: l.runs,
            says: totals.says(),
            totals,
            rows,
            fold,
            note,
            errors,
            table,
        };
        lanes.push(serde_json::to_value(&shown).unwrap_or_default());
    }
    let (_, table) = view.summary(&union);
    let entries = quarantine::entries(&r.builds.quarantine);
    let out = Shown {
        at: r.at,
        stale_after: STALE_SECS,
        repos: junit::repos(r.runs),
        repo: r.repo,
        totals: junit::totals(&union),
        lanes,
        errors: r.errors.clone(),
        table,
        quarantine: held(r.builds, &entries, q),
        flake: flake(r.flake, r.repo, jobs::now(), q),
    };
    serde_json::to_string(&out).unwrap_or_else(|e| failed(&["lanes", "repos"], e.to_string()))
}

/// The repo whose lanes the page draws: the one `repo` names (its slug or project name), else
/// the repo of the first run `ids` names, else the repo of the newest run. The second value says
/// when the repo asked for has no runs.
fn choose_repo<'a>(
    runs: &'a [PickRun],
    repo: &str,
    ids: &[u64],
) -> (Option<&'a str>, Option<String>) {
    let mine = |r: &&PickRun| {
        r.repo.eq_ignore_ascii_case(repo)
            || project_map::canonical(&r.repo).eq_ignore_ascii_case(repo)
    };
    if !repo.is_empty() {
        if let Some(r) = runs.iter().find(mine) {
            return (Some(&r.repo), None);
        }
    }
    let asked = ids.iter().find_map(|w| runs.iter().find(|r| r.id == *w));
    if let Some(r) = asked {
        return (Some(&r.repo), None);
    }
    let why = (!repo.is_empty() && !runs.is_empty())
        .then(|| format!("{repo} has no finished test runs; showing the newest"));
    (runs.first().map(|r| r.repo.as_str()), why)
}

/// The run ids `trun` names: comma separated, one per lane at most.
fn run_ids(trun: &str) -> Vec<u64> {
    trun.split(',')
        .filter_map(|i| i.trim().parse().ok())
        .collect()
}

/// One entry per declared workflow of `repo`, in `declared` order (a lane the ledger has runs
/// for but the registry no longer declares follows): the run `ids` names in it, else its default
/// (`junit::lanes`: the latest nightly, else the newest). A declared workflow with no finished run
/// stays, with no run. The second value says which run asked for is in none of them.
fn choose_lanes<'l, 'p>(
    lanes: &'l [junit::Lane<'p>],
    declared: &'l [String],
    ids: &[u64],
) -> (Vec<(&'l str, Option<&'l junit::Lane<'p>>)>, Option<String>) {
    let mut out: Vec<(&str, Option<&junit::Lane>)> = declared
        .iter()
        .map(|w| (w.as_str(), lanes.iter().find(|l| l.workflow == w)))
        .collect();
    for l in lanes {
        if !declared.iter().any(|w| w == l.workflow) {
            out.push((l.workflow, Some(l)));
        }
    }
    let lost: Vec<String> = ids
        .iter()
        .filter(|id| !lanes.iter().any(|l| l.runs.iter().any(|r| r.id == **id)))
        .map(u64::to_string)
        .collect();
    let why = (!lost.is_empty()).then(|| {
        format!(
            "run {} {} not among the last {} finished runs of its repo; showing the default",
            lost.join(", "),
            if lost.len() == 1 { "is" } else { "are" },
            junit::PICK_RUNS
        )
    });
    (out, why)
}

/// The run `lane` shows: the one `ids` names in it, else its default.
fn shown_run<'p>(lane: &junit::Lane<'p>, ids: &[u64]) -> &'p PickRun {
    ids.iter()
        .find_map(|id| lane.runs.iter().find(|r| r.id == *id).copied())
        .unwrap_or(lane.default)
}

/// Kept reads of the finished runs. Each lane (its workflow's place among the repo's declared
/// ones) has a slot for the run it opens on, which `keep_newest` fills, and a slot for the run a
/// visitor picks, so browsing older runs never evicts a default another visitor opens on, nor
/// another lane's results, nor waits behind their download. A project with more lanes than slots
/// shares the last; a lane of another repo shares its rank's slot, so a visit there evicts that
/// rank's default until the next warm.
const LANE_SLOTS: usize = 8;
/// A finished run's results never change; this only bounds how long a stale `Loaded` (a failed
/// report fixed by a re-fetch) could be kept.
const CACHE_SECS: u64 = 600;
static NEWEST: [ReadCache<Loaded, CACHE_SECS, (u64, u32)>; LANE_SLOTS] =
    [const { ReadCache::new("suites-newest") }; LANE_SLOTS];
static PICKED: [ReadCache<Loaded, CACHE_SECS, (u64, u32)>; LANE_SLOTS] =
    [const { ReadCache::new("suites") }; LANE_SLOTS];

/// One run's results, kept once read, in its lane's default slot when it is the lane's default,
/// else in the lane's picked slot. Fetching blocks on `gh`, so it runs off the async threads.
async fn loaded(run: &PickRun, default: bool) -> Result<Arc<Loaded>, String> {
    let r = run.clone();
    let slots = if default { &NEWEST } else { &PICKED };
    slots[run.rank.min(LANE_SLOTS - 1)]
        .get((run.id, run.attempt), async move {
            off(move || junit::load(&jobs::Paths::from_env().cache, &r, &System))
                .await
                .and_then(|l| l)
        })
        .await
}

/// Read the run each lane of the default repo opens on into the kept reads, so the first visitor
/// after a run lands is not the one who waits on its `gh` download. Nothing is shown and a
/// failure is not kept: the tab reads again and shows it.
pub async fn keep_newest(items: (Vec<Item>, Option<String>)) {
    let Ok(b) = builds::current(items).await else {
        return;
    };
    let Ok(from) = from_builds(&FROM, &b, project_map::cached()).await else {
        return;
    };
    let runs = &from.runs;
    let (repo, _) = choose_repo(runs, "", &[]);
    let in_repo: Vec<PickRun> = runs
        .iter()
        .filter(|r| Some(r.repo.as_str()) == repo)
        .cloned()
        .collect();
    for lane in junit::lanes(&in_repo) {
        if let Err(e) = loaded(lane.default, true).await {
            eprintln!(
                "agent-web: tests read of run {} failed: {e}",
                lane.default.id
            );
        }
    }
}

/// The view drawn from the ledger, flake and registry reads (`ViewCache`). A refresh of a kept key
/// draws the same body but for the flake table's ages. A cold key holds the slot while it draws, a
/// first look at a picked run's `gh` download included.
type ShownKey = (
    Same<FromBuilds>,
    Option<Same<flake_read::File>>,
    Option<Same<project_map::Registry>>,
    Query,
);

/// What the view reads of the ledger: its pickable runs and its quarantine, by value. The ledger
/// is written on each collector pass, a new read with a new `at` and mostly the same runs, and
/// keyed on the read's identity the tab redrew on every `builds` event (agent-web P7d: 479 ms
/// warm, 3.3 s on a second pass). `at` rides each answer instead (`with_at`). Derived once per
/// ledger read (`FROM`): `junit::pickable` walks the whole ledger. A run's `store` (a clone on disk)
/// is read then too, so a clone made or removed shows on the next ledger read, not the next request.
#[derive(PartialEq)]
struct FromBuilds {
    runs: Vec<PickRun>,
    quarantine: Vec<quarantine::Lane>,
    quarantine_error: Option<hub_core::display::Shown>,
}

impl FromBuilds {
    fn of(b: &Builds, registry: Option<&project_map::Registry>) -> FromBuilds {
        FromBuilds {
            runs: junit::pickable(b, registry),
            quarantine: b.quarantine.clone(),
            quarantine_error: b.quarantine_error.clone(),
        }
    }
}

type FromKey = (Same<Builds>, Option<Same<project_map::Registry>>);

/// The runs of each ledger read, and the last of them: a read that derives equal to it answers
/// that `Arc`, so the view key (`Same`) is one pointer compare per request, not a walk of every run.
struct FromCache {
    reads: ViewCache<Arc<FromBuilds>, KEPT_VIEW_SECS, FromKey>,
    last: OnceLock<Arc<Mutex<Option<Arc<FromBuilds>>>>>,
}

impl FromCache {
    const fn new(name: &'static str) -> Self {
        Self {
            reads: ViewCache::new(name),
            last: OnceLock::new(),
        }
    }
}

/// `new`, or the `Arc` of `last` when it holds the same runs and quarantine; `new` becomes `last`.
/// Only the read just before is compared: a ledger that returns to earlier runs draws once more.
fn interned(last: &Mutex<Option<Arc<FromBuilds>>>, new: FromBuilds) -> Arc<FromBuilds> {
    let mut last = last.lock().unwrap_or_else(|e| e.into_inner());
    match last.as_ref() {
        Some(same) if **same == new => same.clone(),
        _ => {
            let new = Arc::new(new);
            *last = Some(new.clone());
            new
        }
    }
}

static FROM: FromCache = FromCache::new("tests-runs");

/// `FromBuilds::of` the ledger read `b`, kept in `cache` while `b` and the registry are the same
/// reads, and the same `Arc` as the read before when nothing the view reads changed.
async fn from_builds(
    cache: &FromCache,
    b: &Arc<Builds>,
    registry: Option<Arc<project_map::Registry>>,
) -> Result<Arc<FromBuilds>, String> {
    let key = (Same::of(b), registry.as_ref().map(Same::of));
    let b = b.clone();
    let last = cache.last.get_or_init(Default::default).clone();
    let from = cache
        .reads
        .get(key, move || {
            interned(&last, FromBuilds::of(&b, registry.as_deref()))
        })
        .await?;
    Ok(Arc::clone(&from))
}

/// `body`, a JSON object drawn with no `at`, with `at` first.
fn with_at(at: i64, body: &str) -> String {
    match body.strip_prefix('{') {
        Some(rest) if rest.starts_with('}') => format!("{{\"at\":{at}{rest}"),
        Some(rest) => format!("{{\"at\":{at},{rest}"),
        None => body.to_string(),
    }
}
static SHOWN: ViewCache<Drawn, KEPT_VIEW_SECS, ShownKey> = ViewCache::new("tests-view");

/// A drawn body, and whether every read under it landed (kept only then).
struct Drawn {
    body: String,
    settled: bool,
}

/// The view `q` asks for.
pub async fn get(q: Query, items: (Vec<Item>, Option<String>)) -> String {
    let b = match builds::current(items).await {
        Ok(b) => b,
        Err(e) => return failed(&["lanes", "repos"], e),
    };
    let flake = off(|| flake_read::read(&flake_json()))
        .await
        .unwrap_or_else(|e| Reading {
            error: Some(hub_core::display::Shown::note(&e)),
            ..Default::default()
        });
    let registry = project_map::cached();
    let from = match from_builds(&FROM, &b, registry.clone()).await {
        Ok(f) => f,
        Err(e) => return failed(&["lanes", "repos"], e),
    };
    let sources = Sources {
        builds: b,
        from,
        flake,
        registry,
    };
    shown(&SHOWN, sources, q, draw).await
}

/// What a view is drawn from, each a kept read.
struct Sources {
    builds: Arc<Builds>,
    /// What the view reads of `builds` (`from_builds`).
    from: Arc<FromBuilds>,
    flake: Reading,
    registry: Option<Arc<project_map::Registry>>,
}

/// `draw` of `src` for `q`, kept in `cache` while each read under it is the same one.
async fn shown<F>(
    cache: &ViewCache<Drawn, KEPT_VIEW_SECS, ShownKey>,
    src: Sources,
    q: Query,
    draw: impl FnOnce(Sources, Query) -> F + Send + 'static,
) -> String
where
    F: std::future::Future<Output = Drawn> + Send + 'static,
{
    let key = (
        Same::of(&src.from),
        src.flake.file.as_ref().map(Same::of),
        src.registry.as_ref().map(Same::of),
        q.clone(),
    );
    let at = src.builds.at;
    match cache.get_if(key, draw(src, q), |d| d.settled).await {
        Ok(d) => with_at(at, &d.body),
        Err(e) => failed(&["lanes", "repos"], e),
    }
}

/// The view `q` asks for, drawn from `src`.
async fn draw(src: Sources, q: Query) -> Drawn {
    let Sources {
        builds: b,
        from,
        flake,
        registry,
    } = src;
    let runs = &from.runs;
    let ids = run_ids(&q.trun);
    let (repo, why) = choose_repo(runs, &q.trepo, &ids);
    let in_repo: Vec<PickRun> = runs
        .iter()
        .filter(|r| Some(r.repo.as_str()) == repo)
        .cloned()
        .collect();
    let lanes = junit::lanes(&in_repo);
    let declared = match (repo, &registry) {
        (Some(r), Some(reg)) => reg.test_workflows(r),
        _ => vec![],
    };
    let (chosen, lost) = choose_lanes(&lanes, &declared, &ids);
    let mut read = vec![];
    for (workflow, lane) in chosen {
        let run = lane.map(|l| shown_run(l, &ids));
        let default = lane.is_some_and(|l| run.is_some_and(|r| r.id == l.default.id));
        let (kept, errors) = match run {
            Some(run) => match loaded(run, default).await {
                Ok(l) => (Some(l), vec![]),
                Err(e) => (None, vec![e]),
            },
            None => (None, vec![]),
        };
        read.push(LaneRead {
            workflow,
            runs: lane.map_or(&[], |l| l.runs.as_slice()),
            run,
            pinned: run.is_some_and(|r| ids.contains(&r.id)),
            loaded: kept,
            errors,
        });
    }
    let settled = flake.error.is_none() && read.iter().all(|l| l.errors.is_empty());
    let body = render(
        &Read {
            builds: &b,
            at: None,
            flake: &flake,
            runs,
            repo,
            lanes: read,
            errors: why.into_iter().chain(lost).collect(),
        },
        &q,
    );
    Drawn { body, settled }
}

#[derive(Serialize)]
struct CaseList<'a> {
    cases: Vec<&'a Case>,
    table: Summary,
}

/// Page `q.cpg` of the tests of the suite `q` names in run `q.run` its view keeps, failed first,
/// with the summary over all of them; they page as the suites do. A request that names no run or
/// suite is a 404; a failed read of the ledger or of GitHub is a 502. It never supplies a path
/// or a URL.
pub async fn cases(
    q: CasesQuery,
    items: (Vec<Item>, Option<String>),
) -> Result<String, (StatusCode, String)> {
    let bad = |e: String| (StatusCode::BAD_GATEWAY, e);
    let none = |e: &str| (StatusCode::NOT_FOUND, e.to_string());
    let b = builds::current(items).await.map_err(bad)?;
    let from = from_builds(&FROM, &b, project_map::cached())
        .await
        .map_err(bad)?;
    let runs = &from.runs;
    let run = runs.iter().find(|r| r.id == q.run).ok_or_else(|| {
        none("that run is not among the finished runs of a declared test workflow")
    })?;
    let in_repo: Vec<PickRun> = runs
        .iter()
        .filter(|r| r.repo == run.repo)
        .cloned()
        .collect();
    let default = junit::lanes(&in_repo)
        .iter()
        .any(|l| l.default.id == run.id);
    let l = applied(&b, &run.repo, &*loaded(run, default).await.map_err(bad)?);
    let view = View::new::<Case>(&q.cq, &q.cs, &q.csort, &q.cdir);
    let (mut cases, mut table) = l
        .cases(&q.tier, &q.suite, &view)
        .ok_or_else(|| none("that suite is not in the run's results"))?;
    let page = q.cpg.parse().unwrap_or(1);
    table::page(&mut cases, &mut table, page, layout::page_rows("tests"));
    serde_json::to_string(&CaseList { cases, table }).map_err(|e| bad(e.to_string()))
}

#[cfg(test)]
mod tests;
