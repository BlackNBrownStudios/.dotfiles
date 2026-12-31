//! The per-case test ledger: one row per execution of a test case, from every finished run of a
//! repo's declared test workflow, read once from the results artifacts the workflow uploads. The
//! flake score counts these rows, and nothing else reads the artifacts for it (the score is its own change; `files` and `read_file` are its reader).
//! `hub-cases ingest` writes the ledger, from the timer `schedules-sync` runs on.
//!
//! | fact                    | home                                                                  |
//! |-------------------------|-----------------------------------------------------------------------|
//! | which runs              | `junit::all_finished`: the builds ledger's finished runs of a declared workflow |
//! | where a run's results are | the registry's `testArtifacts`; a Unity shard's `test-results-<tier>-<n>` holds `meta.json` and one `results.xml` per run folder |
//! | a case's rows           | `<ledger>/<repo>/<run>-<attempt>.tsv.gz`, `COLUMNS` in order, a `#` header first |
//! | a run that left no rows | beside it: `.infra` (a mass-red run), `.refused` (an artifact the ledger cannot trust), `.none` (no results) |
//! | the ledger's place      | `$HUB_CASES_DIR`, else `<state>/ci/cases`                               |
//!
//! A row is one execution, so a case that ran in a batch and again alone is two rows (`role`), and a
//! `-repeat` run is one row per `repeatIteration`. What is left out is infra, not the test's:
//! - a case that did not pass or fail (skipped, inconclusive, `NOT RUN`, `UNCONFIRMED`: a class
//!   `suite.sh` never ran or never confirmed has no outcome in any `results.xml`);
//! - a case NUnit labels `Cancelled`, and a results file cut short mid-case (read as an error);
//! - a whole run in which more than `MASS_RED_SHARE` of at least `MIN_CLASSES_FOR_SHARE` classes
//!   failed: it is one infra event, the same rule as the playground's `quarantine.py`
//!   (`MAX_FAILED_SHARE`), so one bad night adds no failure to any case.
//!
//! An artifact with no `meta.json` is refused loudly, and never read as a partial answer: its tested
//! SHA is unknown, and a case keyed on the dispatch head would pair the wrong runs. The one
//! exception is a back-fill of runs from before the artifact existed, read from the big
//! `test-runs-*` bundles (`Opts::bundle`): they carry no tested SHA, so their rows say `bundle` in
//! `source` and carry the run's own head.

use crate::display::Shown;

mod ledger;
mod load;
mod pass;
mod turns;

pub use ledger::*;
pub use load::*;
pub use pass::*;

/// The ledger's columns, in order. A reader skips lines that start with `#`.
pub const COLUMNS: &[&str] = &[
    "run", "attempt", "started", "event", "branch", "sha", "lane", "tier", "shard", "frame_ms",
    "host", "dir", "role", "seed", "source", "class", "fullname", "result", "repeat", "time",
    "message",
];

/// Over this share of a run's classes failed, the run is infra and adds no failure to any case.
/// Read 2026-11-14 with the playground's `quarantine.py` `MAX_FAILED_SHARE`, which this repeats:
/// nightlies fail under 2% of classes, the 11-08 infra night failed 39%. Revisit when a run that
/// is not infra fails over 5%; the cause table's policy block takes both numbers over.
pub const MASS_RED_SHARE: f64 = 0.10;
/// A run of fewer classes is too small for a share to mean anything.
pub const MIN_CLASSES_FOR_SHARE: usize = 20;
/// How long a run's rows are kept after they are written.
pub const KEEP_DAYS: i64 = 90;
/// How far back a timer pass looks for runs not yet read: a pass that missed a day still catches up.
pub const LIVE_DAYS: i64 = 3;
/// How far back `--backfill` reaches by default, the span of the runs ledger.
pub const BACKFILL_DAYS: i64 = 30;
/// A run of a store repo with no results is marked `.none` only once it started this long ago: its
/// last put may still be coming. GitHub takes no upload after a run ends, so its none is final.
pub const NONE_SETTLE_SECS: i64 = 4 * 3600;
/// The most runs one pass fetches, newest first, so a backlog drains over passes and one pass
/// never spends the provider's budget or the store's time at a gulp.
pub const PASS_FETCHES: usize = 40;
/// A back-fill reads main's nightly `Tests (all)` runs and the same-SHA proof runs (a title with
/// one of these): the runs that hold the flake evidence, and the only ones whose bundles are worth
/// their size.
pub const PROOF_MARKS: &[&str] = &["all red", "readmit", "flake-hunt", "proof"];
/// The most of a failure's first line kept.
pub const MESSAGE_CHARS: usize = 400;

/// One execution of one case.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub run: u64,
    pub attempt: u32,
    /// When the run started, unix seconds.
    pub started: i64,
    pub event: String,
    pub branch: String,
    /// The tested commit (`meta.json`); a bundle's rows have the run's 7-character head.
    pub sha: String,
    pub lane: String,
    pub tier: String,
    pub shard: String,
    pub frame_ms: String,
    pub host: String,
    /// The run folder the case ran in (`Logs/test-runs` name).
    pub dir: String,
    /// `batch`, `solo`, `repeat`; empty for a report that has none (bats).
    pub role: String,
    /// The `-randomOrderSeed`, empty when the run set none.
    pub seed: String,
    /// `results` (a `test-results-*` artifact with `meta.json`), `report` (a bats report) or `bundle`.
    pub source: String,
    pub class: String,
    pub fullname: String,
    /// `passed` or `failed`.
    pub result: String,
    pub repeat: Option<u32>,
    pub time: f64,
    /// The failure's first line.
    pub message: Shown,
}

fn cell(s: &str) -> String {
    s.chars()
        .map(|c| {
            if matches!(c, '\t' | '\n' | '\r') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

impl Row {
    pub fn to_line(&self) -> String {
        let repeat = self.repeat.map(|n| n.to_string()).unwrap_or_default();
        let cells = [
            self.run.to_string(),
            self.attempt.to_string(),
            self.started.to_string(),
            cell(&self.event),
            cell(&self.branch),
            cell(&self.sha),
            cell(&self.lane),
            cell(&self.tier),
            cell(&self.shard),
            cell(&self.frame_ms),
            cell(&self.host),
            cell(&self.dir),
            cell(&self.role),
            cell(&self.seed),
            cell(&self.source),
            cell(&self.class),
            cell(&self.fullname),
            cell(&self.result),
            repeat,
            format!("{:.3}", self.time),
            cell(self.message.full()),
        ];
        cells.join("\t")
    }

    /// A row from one ledger line; None for a header, a blank or a short line.
    pub fn from_line(line: &str) -> Option<Row> {
        if line.starts_with('#') {
            return None;
        }
        let c: Vec<&str> = line.split('\t').collect();
        if c.len() != COLUMNS.len() {
            return None;
        }
        let own = |i: usize| c[i].to_string();
        Some(Row {
            run: c[0].parse().ok()?,
            attempt: c[1].parse().ok()?,
            started: c[2].parse().ok()?,
            event: own(3),
            branch: own(4),
            sha: own(5),
            lane: own(6),
            tier: own(7),
            shard: own(8),
            frame_ms: own(9),
            host: own(10),
            dir: own(11),
            role: own(12),
            seed: own(13),
            source: own(14),
            class: own(15),
            fullname: own(16),
            result: own(17),
            repeat: c[18].parse().ok(),
            time: c[19].parse().unwrap_or(0.0),
            message: Shown::note_lines(c[20]),
        })
    }
}

/// What reading one run's artifacts came to.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// The run's rows, with what was left out of them.
    Rows(Vec<Row>, Left),
    /// More than `MASS_RED_SHARE` of its classes failed: one infra event, no rows.
    Infra(String),
    /// An artifact the ledger will not read, and why.
    Refused(String),
    /// No results artifact at all.
    None,
}

/// Executions and files read out of a run.
#[derive(Debug, Default, PartialEq, Clone, Copy)]
pub struct Left {
    /// Cases that neither passed nor failed (skipped, inconclusive) or were cancelled.
    pub cases: usize,
    /// Results files cut short or missing, read as nothing.
    pub files: usize,
}

#[cfg(test)]
mod tests;
