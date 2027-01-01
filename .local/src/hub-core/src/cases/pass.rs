//! One ingest pass: the runs not yet read, newest first, each fetched, read and recorded within the
//! pass's cap, time and budget.

use super::turns::{Turn, Turns};
use super::*;
use std::path::{Path, PathBuf};

use crate::display::Notes;
use crate::junit::{self, PickRun};

/// What one ingest pass reads.
#[derive(Debug, Clone)]
pub struct Opts {
    /// Only this repo's runs.
    pub repo: Option<String>,
    /// How far back runs are read, days.
    pub days: i64,
    /// Read only the back-fill's runs (`in_backfill`), and fall back to `bundle` for those with no
    /// `testArtifacts` match.
    pub backfill: bool,
    /// The artifact globs of the bundles a back-fill falls back to (`test-runs-*`).
    pub bundle: Vec<String>,
    /// The most runs fetched in the pass.
    pub cap: usize,
    /// When the pass stops starting a run, so a timer's unit never runs past its timeout.
    pub until: Option<std::time::Instant>,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            repo: None,
            days: LIVE_DAYS,
            backfill: false,
            bundle: vec![],
            cap: PASS_FETCHES,
            until: None,
        }
    }
}

/// Whether a back-fill reads `run`: main's nightly or `Tests (all)`, or a same-SHA proof run.
pub fn in_backfill(run: &PickRun) -> bool {
    let title = run.title.full().to_lowercase();
    let nightly =
        run.branch == "main" && (run.event == "schedule" || title.starts_with("tests (all)"));
    nightly || PROOF_MARKS.iter().any(|m| title.contains(m))
}

/// What a pass did.
#[derive(Debug, Default, PartialEq)]
pub struct Report {
    pub ingested: usize,
    pub rows: usize,
    pub infra: Vec<Shown>,
    pub refused: Vec<Shown>,
    pub none: usize,
    pub left: usize,
    pub errors: Vec<Shown>,
    /// Runs still to read when the cap or the budget stopped the pass.
    pub pending: usize,
    /// The gh wrapper held a read for the budget's reset.
    pub deferred: bool,
    /// The pass ran into `Opts::until`.
    pub timed_out: bool,
    /// Row files dropped past `KEEP_DAYS`.
    pub pruned: usize,
}

impl Report {
    pub fn says(&self) -> String {
        let mut s = format!(
            "hub-cases: {} run(s) ingested ({} rows), {} infra, {} refused, {} with no results, {} case(s) and file(s) left out",
            self.ingested, self.rows, self.infra.len(), self.refused.len(), self.none, self.left
        );
        if self.pending > 0 {
            s.push_str(&format!(", {} run(s) still to read", self.pending));
        }
        if self.deferred {
            s.push_str(" (a GitHub budget is spent: that owner's runs wait for its reset)");
        }
        if self.timed_out {
            s.push_str(" (out of time: the rest next pass)");
        }
        if self.pruned > 0 {
            s.push_str(&format!(", {} old file(s) dropped", self.pruned));
        }
        s
    }
}

/// Writes what a run's results came to, its rows or its mark, and counts it.
fn record(
    root: &Path,
    run: &PickRun,
    outcome: Outcome,
    now: i64,
    rep: &mut Report,
) -> Result<(), String> {
    let tag = format!("{} run {}", run.repo, run.id);
    if !matches!(outcome, Outcome::None) {
        // a none mark whose globs were corrected
        let mark = format!("{}.{NONE_EXT}", stem(run));
        let _ = std::fs::remove_file(repo_dir(root, &run.repo).join(mark));
    }
    match outcome {
        Outcome::Rows(rows, left) => {
            let rows = without_earlier_attempts(root, run, rows);
            rep.ingested += 1;
            rep.rows += rows.len();
            rep.left += left.cases + left.files;
            write_rows(root, run, &rows)
        }
        Outcome::Infra(why) => {
            rep.infra.push(Shown::note_kept(&format!("{tag}: {why}")));
            write_mark(root, run, "infra", &why)
        }
        Outcome::Refused(why) => {
            rep.refused.push(Shown::note_kept(&format!("{tag}: {why}")));
            write_mark(root, run, "refused", &why)
        }
        Outcome::None if run.store.is_none() || now - run.started >= NONE_SETTLE_SECS => {
            rep.none += 1;
            write_mark(root, run, NONE_EXT, &none_why(run))
        }
        Outcome::None => Ok(()),
    }
}

/// Reads each of `runs` not yet in the ledger under `root`, newest first, at most `opts.cap` of them.
/// `fetch` gives a run's artifacts on disk, None when it has none. A fetch that fails leaves the
/// run unmarked, so the next pass asks again. A deferred read leaves the rest of that owner's GitHub
/// runs for a later pass, since the App's budget is each owner's own; the other runs are read.
pub fn ingest(
    root: &Path,
    mut runs: Vec<PickRun>,
    opts: &Opts,
    now: i64,
    fetch: &mut dyn FnMut(&PickRun) -> Result<Option<PathBuf>, String>,
) -> Report {
    let mut rep = Report::default();
    let from = now - opts.days * 86400;
    runs.retain(|r| {
        opts.repo.as_ref().is_none_or(|n| *n == r.repo)
            && r.started >= from
            && (!opts.backfill || in_backfill(r))
            && !done(root, r)
    });
    runs.sort_by(|a, b| b.started.cmp(&a.started).then(b.id.cmp(&a.id)));
    let mut turns = Turns::new(opts);
    for (n, run) in runs.iter().enumerate() {
        match turns.next(run) {
            Turn::Ask => {}
            Turn::Skip => {
                rep.pending += 1;
                continue;
            }
            stop => {
                rep.timed_out = stop == Turn::OutOfTime;
                rep.pending += runs.len() - n;
                break;
            }
        }
        let run = run.clone();
        let tag = format!("{} run {}", run.repo, run.id);
        let mut bundle = false;
        let mut got = fetch(&run);
        if matches!(got, Ok(None)) && opts.backfill && !opts.bundle.is_empty() {
            let alt = PickRun {
                artifacts: opts.bundle.clone(),
                ..run.clone()
            };
            bundle = true;
            got = fetch(&alt);
        }
        let dir = match got {
            Ok(d) => d,
            Err(e) if e.starts_with(junit::DEFERRED) => {
                rep.deferred = true;
                rep.pending += 1;
                turns.deferred(&run);
                continue;
            }
            Err(e) => {
                rep.errors.note(format!("{tag}: {e}"));
                continue;
            }
        };
        let outcome = dir
            .as_deref()
            .map_or(Outcome::None, |d| load_run(d, &run, bundle));
        if let Err(e) = record(root, &run, outcome, now, &mut rep) {
            rep.errors.note(format!("{tag}: {e}"));
        }
    }
    rep.pruned = prune(root, now);
    rep
}
