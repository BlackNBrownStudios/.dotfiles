//! Per-class pass history and flake rate: how each test class did across a lane's newest nightly
//! runs on main, the numbers unity-core-playground's `scripts/test/class-history.py` printed. This
//! is the one home of the per-class rate; a view reads `hub-cases class-history --json` (or calls
//! `read`) and never recounts.
//!
//! | fact                   | home                                                                       |
//! |------------------------|----------------------------------------------------------------------------|
//! | which runs are nights  | `window`: finished runs of a declared workflow on `main`, event `schedule` or `workflow_dispatch`, no quarantine-only title, newest `nights` per lane |
//! | a night's classes      | `junit::load` of the run (the one reader of the artifacts); a class is a `Suite` |
//! | a class's mark         | `mark_of`: `.` pass, `k` only a quarantined case failed, `F` a case failed, `-` skipped or absent |
//! | the rate and the kind  | `stats`: `F / (. + k + F)`; `kind` reads the order of the nights           |
//!
//! A night with no results at all (no suite, or a report that could not be read) is no entry: its
//! id is listed in `no_results` or `errors`, and no class is read as absent from it. A class that
//! is not in a night that has results is absent (`-`): neither a pass nor a fail. A night in which
//! over `cases::MASS_RED_SHARE` of at least `cases::MIN_CLASSES_FOR_SHARE` classes failed is
//! flagged `infra` and still counted, as the script counts it; the case ledger leaves such a night
//! out of its flake evidence, and that rule stays there.
//!
//! The script read `summary.txt`, whose per-class line also says `UNCONFIRMED` or `NOT RUN` (`?`
//! in its strip). The results carry no line for a class that never ran, so such a class is absent
//! here, and its night counts neither way, the same as `?` did.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::cases::{MASS_RED_SHARE, MIN_CLASSES_FOR_SHARE};
use crate::display::Shown;
use crate::junit::{Loaded, PickRun, Suite};

/// How many nights each lane reads when none is asked for.
pub const DEFAULT_NIGHTS: usize = 14;
/// The branch whose runs are nights.
pub const NIGHT_BRANCH: &str = "main";
/// The events that start a night: the cron run, and the dispatch the nightly script makes.
pub const NIGHT_EVENTS: [&str; 2] = ["schedule", "workflow_dispatch"];
/// A run whose title has this is a quarantine-only dispatch, read by `quarantine.py lift`, never a night.
pub const QUARANTINE_ONLY: &str = ", all red";

/// One night's verdict on one class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Pass,
    /// Only a quarantined case failed.
    Known,
    Fail,
    /// The class ran but nothing in it passed or failed.
    Skipped,
    /// The night has results and no such class.
    Absent,
}

impl Mark {
    pub fn glyph(self) -> char {
        match self {
            Mark::Pass => '.',
            Mark::Known => 'k',
            Mark::Fail => 'F',
            Mark::Skipped | Mark::Absent => '-',
        }
    }

    /// The result words a suite row's history strip uses (`junit::Suite::state`), plus `absent`.
    pub fn name(self) -> &'static str {
        match self {
            Mark::Pass => "passed",
            Mark::Known => "quarantined",
            Mark::Fail => "failed",
            Mark::Skipped => "skipped",
            Mark::Absent => "absent",
        }
    }

    /// Whether the night says anything about the class.
    fn verdict(self) -> bool {
        matches!(self, Mark::Pass | Mark::Known | Mark::Fail)
    }
}

/// How a class's nights read in order.
#[derive(Serialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Changed between pass and fail at least twice.
    Flaky,
    /// Fails now and changed at most once.
    Red,
    /// Failed and now passes.
    Fixed,
    /// Never failed a night, but a quarantined case did.
    Known,
    Clean,
}

/// One night of a lane.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Night {
    pub run: u64,
    pub started: i64,
    pub sha: String,
    /// Over `MASS_RED_SHARE` of its classes failed: probably the runner, not the code.
    pub infra: bool,
}

/// One class of one lane, over the lane's nights.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Row {
    pub tier: String,
    pub class: String,
    /// Nights that said pass, known or fail about it.
    pub runs: usize,
    pub passes: usize,
    pub fails: usize,
    /// `fails / runs`, 0 with no run.
    pub rate: f64,
    /// The newest nights in a row that passed (or only failed a quarantined case); an absent or
    /// skipped night neither adds to it nor ends it.
    pub clean: usize,
    pub kind: Kind,
    /// One glyph per night of the lane, oldest first: `.` `k` `F` `-`.
    pub strip: String,
    /// The same nights as `Mark::name`, oldest first.
    pub history: Vec<&'static str>,
}

/// One declared workflow's nights and classes.
#[derive(Serialize, Debug, Clone, PartialEq, Default)]
pub struct LaneHistory {
    pub workflow: String,
    /// The nights in the window, before any was dropped for having no results.
    pub window: usize,
    /// The nights read, oldest first; `strip` and `history` have one entry per night here.
    pub nights: Vec<Night>,
    /// Runs in the window whose results hold no suite.
    pub no_results: Vec<u64>,
    /// Worst rate first.
    pub rows: Vec<Row>,
}

/// Every lane of one repo.
#[derive(Serialize, Debug, Clone, PartialEq, Default)]
pub struct Report {
    pub repo: String,
    pub lanes: Vec<LaneHistory>,
    /// A run that could not be read: the counts are then short.
    pub errors: Vec<Shown>,
}

/// The mark of one class on one night.
fn mark_of(s: &Suite) -> Mark {
    match s.state.as_str() {
        "failed" => Mark::Fail,
        "quarantined" => Mark::Known,
        // `skipped` is any skipped case with no failure: a class that also passed cases passed
        "skipped" if s.passed == 0 => Mark::Skipped,
        _ => Mark::Pass,
    }
}

/// Over `MASS_RED_SHARE` of the classes failed, in a run big enough for a share to mean something.
fn is_infra(suites: &[Suite]) -> bool {
    let failed = suites.iter().filter(|s| s.state == "failed").count();
    suites.len() >= MIN_CLASSES_FOR_SHARE && failed as f64 / suites.len() as f64 > MASS_RED_SHARE
}

/// (fails, nights with a verdict, rate, clean, kind) of `marks`, oldest first.
pub fn stats(marks: &[Mark]) -> (usize, usize, f64, usize, Kind) {
    let verdicts: Vec<Mark> = marks.iter().copied().filter(|m| m.verdict()).collect();
    let fails = verdicts.iter().filter(|m| **m == Mark::Fail).count();
    let clean = marks
        .iter()
        .rev()
        .filter(|m| m.verdict())
        .take_while(|m| **m != Mark::Fail)
        .count();
    let flips = verdicts
        .windows(2)
        .filter(|w| (w[0] == Mark::Fail) != (w[1] == Mark::Fail))
        .count();
    let kind = if flips >= 2 {
        Kind::Flaky
    } else if verdicts.last() == Some(&Mark::Fail) {
        Kind::Red
    } else if fails > 0 {
        Kind::Fixed
    } else if marks.contains(&Mark::Known) {
        Kind::Known
    } else {
        Kind::Clean
    };
    let rate = if verdicts.is_empty() {
        0.0
    } else {
        fails as f64 / verdicts.len() as f64
    };
    (fails, verdicts.len(), rate, clean, kind)
}

/// The classes of `nights` (oldest first, one entry per night that has results) as rows, worst
/// rate first, then most fails, then tier and class.
pub fn fold(workflow: &str, nights: Vec<(Night, Vec<Suite>)>) -> LaneHistory {
    let mut per_night: Vec<HashMap<(&str, &str), Mark>> = vec![];
    let mut keys: BTreeMap<(&str, &str), ()> = BTreeMap::new();
    for (_, suites) in &nights {
        let mut m = HashMap::new();
        for s in suites {
            let k = (s.tier.as_str(), s.suite.as_str());
            m.insert(k, mark_of(s));
            keys.insert(k, ());
        }
        per_night.push(m);
    }
    let mut rows: Vec<Row> = keys
        .into_keys()
        .map(|k| {
            let marks: Vec<Mark> = per_night
                .iter()
                .map(|m| m.get(&k).copied().unwrap_or(Mark::Absent))
                .collect();
            let (fails, runs, rate, clean, kind) = stats(&marks);
            Row {
                tier: k.0.to_string(),
                class: k.1.to_string(),
                runs,
                passes: runs - fails,
                fails,
                rate,
                clean,
                kind,
                strip: marks.iter().map(|m| m.glyph()).collect(),
                history: marks.iter().map(|m| m.name()).collect(),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.rate
            .total_cmp(&a.rate)
            .then(b.fails.cmp(&a.fails))
            .then_with(|| (&a.tier, &a.class).cmp(&(&b.tier, &b.class)))
    });
    LaneHistory {
        workflow: workflow.to_string(),
        window: nights.len(),
        nights: nights.into_iter().map(|(n, _)| n).collect(),
        no_results: vec![],
        rows,
    }
}

/// The forge slug `arg` names among the repos of `runs`: the slug itself, its name without the
/// owner, or a project the registry maps to one. An error names the repos that have runs.
pub fn resolve_repo(
    runs: &[PickRun],
    reg: Option<&project_map::Registry>,
    arg: &str,
) -> Result<String, String> {
    let mapped = reg.map(|r| r.repos(arg)).unwrap_or_default();
    let repos = crate::junit::repos(runs);
    if let Some(exact) = repos.iter().find(|r| r.eq_ignore_ascii_case(arg)) {
        return Ok(exact.to_string());
    }
    let hits: Vec<&str> = repos
        .iter()
        .copied()
        .filter(|r| {
            r.rsplit('/')
                .next()
                .is_some_and(|n| n.eq_ignore_ascii_case(arg))
                || mapped.iter().any(|m| m.eq_ignore_ascii_case(r))
        })
        .collect();
    match hits[..] {
        [one] => Ok(one.to_string()),
        [] => Err(format!(
            "{arg}: no finished run of a declared test workflow (repos with runs: {})",
            repos.join(", ")
        )),
        _ => Err(format!("{arg} is ambiguous: {}", hits.join(", "))),
    }
}

/// The nights of `repo` in `runs` (from `junit::all_finished`): per declared workflow, in the
/// registry's order, its newest `nights` nightly runs on main, newest first.
pub fn window<'a>(
    runs: &'a [PickRun],
    repo: &str,
    nights: usize,
) -> Vec<(&'a str, Vec<&'a PickRun>)> {
    let mut lanes: Vec<(usize, &str, Vec<&PickRun>)> = vec![];
    for r in runs.iter().filter(|r| {
        r.repo == repo
            && r.branch == NIGHT_BRANCH
            && NIGHT_EVENTS.contains(&r.event.as_str())
            && !r.title.full().contains(QUARANTINE_ONLY)
    }) {
        match lanes.iter_mut().find(|l| l.1 == r.path) {
            Some(l) => l.2.push(r),
            None => lanes.push((r.rank, &r.path, vec![r])),
        }
    }
    lanes.sort_by_key(|l| l.0);
    lanes
        .into_iter()
        .map(|(_, w, mut rs)| {
            rs.sort_by(|a, b| b.started.cmp(&a.started).then(b.id.cmp(&a.id)));
            rs.truncate(nights);
            (w, rs)
        })
        .collect()
}

/// `repo`'s class history over its newest `nights` nights per lane. `load` reads one run's results
/// (`junit::load` behind the hub cache); a run it fails on, or whose report could not be read, is
/// an error and no night.
pub fn read(
    runs: &[PickRun],
    repo: &str,
    nights: usize,
    load: &mut dyn FnMut(&PickRun) -> Result<Loaded, String>,
) -> Report {
    let mut report = Report {
        repo: repo.to_string(),
        ..Default::default()
    };
    for (workflow, newest_first) in window(runs, repo, nights) {
        let mut got = vec![];
        let mut no_results = vec![];
        for run in newest_first.iter().rev() {
            match load(run) {
                Err(e) => report
                    .errors
                    .push(Shown::note(&format!("{workflow} {}: {e}", run.id))),
                Ok(l) if !l.errors.is_empty() => report.errors.push(Shown::note(&format!(
                    "{workflow} {}: {}",
                    run.id,
                    l.errors.join("; ")
                ))),
                Ok(l) if l.suites.is_empty() => no_results.push(run.id),
                Ok(l) => got.push((
                    Night {
                        run: run.id,
                        started: run.started,
                        sha: run.sha.clone(),
                        infra: is_infra(&l.suites),
                    },
                    l.suites,
                )),
            }
        }
        let mut lane = fold(workflow, got);
        lane.window = newest_first.len();
        lane.no_results = no_results;
        report.lanes.push(lane);
    }
    report
}

impl Report {
    /// The report as the script printed it: a line a lane, then one line a class. Only the classes
    /// that did not always pass, unless `all`; `class` keeps the classes whose name ends with it.
    pub fn says(&self, all: bool, class: Option<&str>) -> String {
        let mut out = String::new();
        for l in &self.lanes {
            let note = if l.no_results.is_empty() {
                String::new()
            } else {
                let ids: Vec<String> = l.no_results.iter().map(u64::to_string).collect();
                format!("; no results: {}", ids.join(" "))
            };
            out += &format!(
                "{}: {} of {} nightly runs have results{note}\n",
                l.workflow,
                l.nights.len(),
                l.window
            );
        }
        for l in &self.lanes {
            out += &format!(
                "\n{}\n{:>4} {:>3} {:>5} {:>5}  {:<6} {:<5} {:<46} nights, old to new\n",
                l.workflow, "fail", "of", "rate", "clean", "kind", "tier", "class"
            );
            for r in l.rows.iter().filter(|r| {
                class.map_or(all || r.kind != Kind::Clean, |c| {
                    r.class == c || r.class.ends_with(&format!(".{c}"))
                })
            }) {
                out += &format!(
                    "{:>4} {:>3} {:>4.0}% {:>5}  {:<6} {:<5} {:<46} {}\n",
                    r.fails,
                    r.runs,
                    r.rate * 100.0,
                    r.clean,
                    format!("{:?}", r.kind).to_lowercase(),
                    r.tier,
                    r.class,
                    r.strip
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests;
