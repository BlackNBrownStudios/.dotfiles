//! A release in numbers, for a reader with no board (`hub releases page`, `hub releases versions`):
//! the release page's cuts and times ([`super::build`]) with every run behind them and what went
//! wrong counted. Seconds and unix times only; an unknown one is null, never 0.

use std::collections::HashMap;

use serde::Serialize;

use super::{
    build, core, cut_of, every_run_of, is_cut, job_wait, run_keys, runs_of, start_of, took_of,
    wait_of,
};
use crate::builds::{timed_as, Run, RunKey};
use crate::display::Shown;
use crate::release_graph::Reached;
use crate::releases::App;
use crate::run_detail::{span, took_text, ts, Job, Record};

/// What a set of runs came to. The ledger keeps a run's newest attempt, so a run that was re-run
/// to green counts under `reruns`, not `failed`.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Counts {
    pub runs: usize,
    pub failed: usize,
    pub cancelled: usize,
    /// Running or queued now.
    pub live: usize,
    /// Attempts after the first, over all the runs.
    pub reruns: u32,
    /// Runs of a workflow its cut had already run: a new run, not an attempt.
    pub resends: usize,
}

impl Counts {
    fn add(&mut self, o: &Counts) {
        self.runs += o.runs;
        self.failed += o.failed;
        self.cancelled += o.cancelled;
        self.live += o.live;
        self.reruns += o.reruns;
        self.resends += o.resends;
    }
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct RunLine {
    pub id: u64,
    pub url: String,
    pub event: String,
    pub state: String,
    /// The forge's verdict (`success`, `failure`, `cancelled`); null while it runs.
    pub result: Option<String>,
    pub attempt: u32,
    /// When its newest attempt started.
    pub started: i64,
    pub ended: Option<i64>,
    /// How long its newest attempt took; null while it runs.
    pub took: Option<i64>,
    /// Its jobs' runner waits summed; null until every job is archived.
    pub wait: Option<i64>,
    /// The jobs its newest attempt ran, by start; null until every job is archived.
    pub jobs: Option<Vec<JobLine>>,
}

/// One job that ran: which runner held it, when, and how long it waited for it.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct JobLine {
    pub job: String,
    pub runner: Option<String>,
    pub result: Option<String>,
    pub started: i64,
    pub ended: Option<i64>,
    pub took: Option<i64>,
    pub wait: i64,
}

/// One workflow in a cut: its newest run's figures, then every run of it, oldest start first.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Workflow {
    pub workflow: String,
    pub state: String,
    pub took: Option<i64>,
    /// `took` minus the nearest older cut's that ran it, the version before's included.
    pub vs: Option<i64>,
    pub wait: Option<i64>,
    pub runs: Vec<RunLine>,
}

/// A channel the cut reached and how long after the cut's first run began.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Arrival {
    #[serde(flatten)]
    pub reached: Reached,
    pub after: Option<i64>,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Cut {
    pub tag: String,
    /// When it was tagged; null for a cut that made no tag.
    pub at: Option<i64>,
    /// The worst of its runs, or `no runs`.
    pub state: String,
    /// When its first run began.
    pub started: Option<i64>,
    /// First start to last end; null while a run is live.
    pub wall: Option<i64>,
    /// `wall` minus the nearest older cut's that has runs.
    pub wall_vs: Option<i64>,
    pub wait: Option<i64>,
    pub counts: Counts,
    pub workflows: Vec<Workflow>,
    pub reached: Vec<Arrival>,
}

/// A version's totals over its cuts: a row of the versions table.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Totals {
    pub version: String,
    /// When its first cut was tagged.
    pub at: Option<i64>,
    /// Its newest cut's state.
    pub state: String,
    /// Above 1 means it was re-cut.
    pub cuts: usize,
    pub counts: Counts,
    /// The first cut's first start to the last cut's last end; null while a run is live.
    pub wall: Option<i64>,
    /// The first cut's first start to the first channel any cut reached.
    pub first_live: Option<i64>,
    /// Runner wait over every cut's runs; null until all are archived.
    pub wait: Option<i64>,
    /// Why a cut has no runs: they are older than the ledger keeps.
    pub note: Shown,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Report {
    pub app: String,
    /// The version the oldest cut is timed against; empty when none can be.
    pub before_version: String,
    pub totals: Totals,
    /// Newest first.
    pub cuts: Vec<Cut>,
}

/// The run ids [`report`] reads for each of `versions`, for one read of the job archive.
pub fn keys(app: &App, runs: &[Run], versions: &[String]) -> Vec<RunKey> {
    versions
        .iter()
        .flat_map(|v| run_keys(app, runs, v))
        .collect()
}

/// `version` of `app` (or the version one cut's tag is of) in numbers; None when nothing is a cut
/// of it.
pub fn report(
    app: &App,
    runs: &[Run],
    records: &HashMap<RunKey, Record>,
    version: &str,
) -> Option<Report> {
    let page = build(app, runs, records, version)?;
    let cuts: Vec<Cut> = page
        .cuts
        .iter()
        .map(|c| {
            let all = every_run_of(runs, &app.project, &c.tag);
            let started = start_of(&runs_of(runs, &app.project, &c.tag));
            let workflows: Vec<Workflow> = page
                .workflows
                .iter()
                .zip(c.states.iter().zip(&c.times))
                .filter_map(|(w, (state, t))| {
                    let of: Vec<&Run> = all
                        .iter()
                        .filter(|r| timed_as(&r.workflow, &r.path) == *w)
                        .copied()
                        .collect();
                    (!of.is_empty()).then(|| Workflow {
                        workflow: w.clone(),
                        state: state.clone(),
                        took: t.took,
                        vs: t.vs,
                        wait: t.wait,
                        runs: of.iter().map(|r| line(r, records)).collect(),
                    })
                })
                .collect();
            Cut {
                tag: c.tag.clone(),
                at: c.at,
                state: c.state.clone(),
                started,
                wall: c.wall,
                wall_vs: c.wall_vs,
                wait: c.wait,
                counts: counts(&all, workflows.len()),
                workflows,
                reached: arrivals(app, &c.tag, started),
            }
        })
        .collect();
    Some(Report {
        app: page.project,
        before_version: page.before_version,
        totals: totals(page.version, &cuts, page.note),
        cuts,
    })
}

/// Every version of `app` in numbers, newest first.
pub fn table(
    app: &App,
    runs: &[Run],
    records: &HashMap<RunKey, Record>,
    versions: &[String],
) -> Vec<Totals> {
    versions
        .iter()
        .filter_map(|v| report(app, runs, records, v))
        .map(|r| r.totals)
        .collect()
}

/// The versions in the app's history, newest first, and those whose cut made no tag at the place
/// their cut run started. A cut run from before the history starts is left out: its tag may be one
/// the history no longer lists.
pub fn versions(app: &App, runs: &[Run]) -> Vec<String> {
    let mut out: Vec<(String, Option<i64>)> = vec![];
    for s in &app.history {
        let v = cut_of(s);
        if !out.iter().any(|(x, _)| x == v) {
            out.push((v.to_string(), s.at));
        }
    }
    let Some(oldest) = app.history.iter().filter_map(|s| s.at).min() else {
        return out.into_iter().map(|(v, _)| v).collect();
    };
    for r in runs.iter().filter(|r| is_cut(r) && r.started > oldest) {
        let Some(x) = r.release.as_ref().filter(|x| x.project == app.project) else {
            continue;
        };
        let v = core(&x.tag);
        if !out.iter().any(|(x, _)| x == v) {
            let at = out
                .iter()
                .position(|(_, at)| at.is_some_and(|at| at < r.started))
                .unwrap_or(out.len());
            out.insert(at, (v.to_string(), Some(r.started)));
        }
    }
    out.into_iter().map(|(v, _)| v).collect()
}

fn line(r: &Run, records: &HashMap<RunKey, Record>) -> RunLine {
    RunLine {
        id: r.id,
        url: r.url.clone(),
        event: r.event.clone(),
        state: r.state.clone(),
        result: r.result.clone(),
        attempt: r.attempt,
        started: r.started,
        ended: r.ended_at.as_deref().and_then(crate::fleet::ts),
        took: took_of(r),
        wait: wait_of(r, records),
        jobs: records
            .get(&r.key())
            .filter(|x| x.complete)
            .map(|x| ran(&x.jobs)),
    }
}

/// The jobs that ran in this attempt, by start: not one skipped, nor one carried over from an
/// older attempt, which has no wait ([`job_wait`]).
fn ran(jobs: &[Job]) -> Vec<JobLine> {
    let mut out: Vec<JobLine> = jobs
        .iter()
        .filter(|j| j.result.as_deref() != Some("skipped"))
        .filter_map(|j| {
            let (started, ended) = (ts(&j.started_at), ts(&j.completed_at));
            Some(JobLine {
                job: j.job.clone(),
                runner: j.runner_name.clone().filter(|n| !n.is_empty()),
                result: j.result.clone(),
                started: started?,
                ended,
                took: span(started, ended),
                wait: job_wait(j)?,
            })
        })
        .collect();
    out.sort_by(|a, b| a.started.cmp(&b.started).then_with(|| a.job.cmp(&b.job)));
    out
}

/// A cut's runs counted; `workflows` is how many different ones it ran.
fn counts(rs: &[&Run], workflows: usize) -> Counts {
    let n = |f: fn(&Run) -> bool| rs.iter().filter(|r| f(r)).count();
    Counts {
        runs: rs.len(),
        failed: n(|r| r.state == "red"),
        cancelled: n(|r| r.result.as_deref() == Some("cancelled")),
        live: n(|r| !r.done()),
        reruns: rs.iter().map(|r| r.attempt.saturating_sub(1)).sum(),
        resends: rs.len() - workflows,
    }
}

/// The channels the cut `tag` reached. One with no time, or a time before the cut's first run
/// (a pin that already held it), has no `after`.
fn arrivals(app: &App, tag: &str, started: Option<i64>) -> Vec<Arrival> {
    app.history
        .iter()
        .filter(|s| s.tag == tag)
        .flat_map(|s| &s.reached)
        .map(|x| Arrival {
            reached: x.clone(),
            after: x.at.zip(started).map(|(a, s)| a - s).filter(|d| *d >= 0),
        })
        .collect()
}

/// A version's totals over its `cuts`, newest first. A cut with no runs in the ledger adds none.
fn totals(version: String, cuts: &[Cut], note: Shown) -> Totals {
    let ran: Vec<&Cut> = cuts.iter().filter(|c| c.started.is_some()).collect();
    let start = ran.iter().filter_map(|c| c.started).min();
    let end = ran
        .iter()
        .map(|c| Some(c.started? + c.wall?))
        .collect::<Option<Vec<i64>>>()
        .and_then(|ends| ends.into_iter().max());
    let live = ran
        .iter()
        .flat_map(|c| &c.reached)
        .filter(|x| x.after.is_some())
        .filter_map(|x| x.reached.at)
        .min();
    let waits: Option<Vec<i64>> = ran.iter().map(|c| c.wait).collect();
    let mut counts = Counts::default();
    for c in cuts {
        counts.add(&c.counts);
    }
    Totals {
        version,
        at: cuts.iter().filter_map(|c| c.at).min(),
        state: cuts.first().map(|c| c.state.clone()).unwrap_or_default(),
        cuts: cuts.len(),
        counts,
        wall: end.zip(start).map(|(e, s)| e - s),
        first_live: live.zip(start).map(|(l, s)| l - s),
        wait: waits.filter(|w| !w.is_empty()).map(|w| w.iter().sum()),
        note,
    }
}

const HEADER: [&str; 11] = [
    "VERSION",
    "STATE",
    "CUTS",
    "RUNS",
    "FAILED",
    "CANCELLED",
    "RERUNS",
    "RESENDS",
    "WALL",
    "FIRST LIVE",
    "WAIT",
];

/// The versions table as aligned text, one version a line under its header.
pub fn text(rows: &[Totals]) -> String {
    let mut grid: Vec<Vec<String>> = vec![HEADER.map(String::from).to_vec()];
    grid.extend(rows.iter().map(|t| {
        let c = &t.counts;
        vec![
            t.version.clone(),
            t.state.clone(),
            t.cuts.to_string(),
            c.runs.to_string(),
            c.failed.to_string(),
            c.cancelled.to_string(),
            c.reruns.to_string(),
            c.resends.to_string(),
            took_text(t.wall),
            took_text(t.first_live),
            took_text(t.wait),
        ]
    }));
    let lines = fleet_tools::columns::aligned(&grid);
    lines.iter().map(|l| format!("{l}\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release_graph::{RunRelease, Shipment};
    const T: i64 = 1_700_000_000;

    fn iso(t: i64) -> String {
        chrono::DateTime::from_timestamp(t, 0).unwrap().to_rfc3339()
    }

    /// A run of `tag` that started `at` after T and took `took`, ended as `result`.
    fn run(id: u64, wf: &str, tag: &str, result: &str, at: i64, took: i64) -> Run {
        let state = match result {
            "success" => "green",
            "failure" => "red",
            _ => "other",
        };
        Run {
            forge: "github".into(),
            repo: "o/r".into(),
            id,
            attempt: 1,
            workflow: wf.into(),
            status: "completed".into(),
            state: state.into(),
            result: Some(result.into()),
            created_at: iso(T + at),
            started_at: Some(iso(T + at)),
            ended_at: Some(iso(T + at + took)),
            started: T + at,
            took: Some(took),
            release: Some(RunRelease {
                project: "game".into(),
                tag: tag.into(),
            }),
            ..Default::default()
        }
    }

    /// `r`'s record: one job that waited `wait` for a runner.
    fn waited(r: &Run, wait: i64) -> (RunKey, Record) {
        let job = Job {
            job: "Build".into(),
            created_at: Some(iso(r.started)),
            started_at: Some(iso(r.started + wait)),
            ..Default::default()
        };
        let rec = Record {
            complete: true,
            jobs: vec![job],
            ..Default::default()
        };
        (r.key(), rec)
    }

    fn cut(tag: &str, at: i64, reached: Vec<Reached>) -> Shipment {
        Shipment {
            tag: tag.into(),
            at: Some(T + at),
            reached,
            ..Default::default()
        }
    }

    /// 0.5.3 cut twice: the first cut's builds failed and its iOS run was cancelled; the second's
    /// builds were re-run to green and its Steam upload sent twice. 0.5.2 went out in one cut.
    fn fixture() -> (App, Vec<Run>) {
        let beta = Reached {
            id: "steam-beta".into(),
            channel: "beta".into(),
            at: Some(T + 2600),
            kind: "deploy".into(),
            run: None,
        };
        let app = App {
            project: "game".into(),
            history: vec![
                cut("v0.5.3-game2", 2000, vec![beta]),
                cut("v0.5.3-game1", 1000, vec![]),
                cut("v0.5.2-game1", 100, vec![]),
            ],
            ..Default::default()
        };
        let mut rerun = run(4, "Release builds", "v0.5.3-game2", "success", 2200, 300);
        rerun.attempt = 3;
        rerun.created_at = iso(T + 2000);
        let runs = vec![
            run(1, "Release builds", "v0.5.2-game1", "success", 100, 200),
            run(2, "Release builds", "v0.5.3-game1", "failure", 1000, 50),
            run(3, "iOS release", "v0.5.3-game1", "cancelled", 1000, 60),
            rerun,
            run(
                5,
                "Steam (game of 1234567)",
                "v0.5.3-game2",
                "failure",
                2500,
                10,
            ),
            run(
                6,
                "Steam (game of 1234567)",
                "v0.5.3-game2",
                "success",
                2550,
                20,
            ),
        ];
        (app, runs)
    }

    #[test]
    fn a_version_counts_its_recuts_cancels_reruns_and_resends_over_every_cut() {
        let (app, runs) = fixture();
        let records: HashMap<_, _> = runs.iter().map(|r| waited(r, 5)).collect();
        let r = report(&app, &runs, &records, "0.5.3").unwrap();
        assert_eq!(r.before_version, "0.5.2");
        let t = &r.totals;
        assert_eq!(
            (t.version.as_str(), t.cuts, t.at),
            ("0.5.3", 2, Some(T + 1000))
        );
        assert_eq!(
            t.counts,
            Counts {
                runs: 5,
                failed: 2,
                cancelled: 1,
                live: 0,
                reruns: 2,
                resends: 1,
            }
        );
        // T+1000, the first cut's start, to T+2570, the second upload's end.
        assert_eq!(t.wall, Some(1570));
        assert_eq!(t.first_live, Some(1600));
        assert_eq!(t.wait, Some(25), "five runs, 5s each");

        let new = &r.cuts[0];
        assert_eq!((new.started, new.wall), (Some(T + 2000), Some(570)));
        assert_eq!(new.wall_vs, Some(510), "against v0.5.3-game1's 60s");
        assert_eq!(new.reached[0].after, Some(600));
        let builds = &new.workflows[0];
        assert_eq!((builds.took, builds.vs), (Some(300), Some(250)));
        assert_eq!(builds.runs[0].attempt, 3);
        let steam = &new.workflows[1];
        assert_eq!(
            (steam.workflow.as_str(), steam.state.as_str()),
            ("Steam (game)", "green")
        );
        assert_eq!(steam.runs.iter().map(|r| r.id).collect::<Vec<_>>(), [5, 6]);
        let old = &r.cuts[1].workflows[0];
        assert_eq!(old.vs, Some(-150), "against 0.5.2's builds");
    }

    #[test]
    fn a_live_run_or_an_unarchived_one_leaves_its_figure_null() {
        let (app, mut runs) = fixture();
        runs[5].state = "running".into();
        runs[5].result = None;
        runs[5].ended_at = None;
        let r = report(&app, &runs, &HashMap::new(), "0.5.3").unwrap();
        assert_eq!((r.totals.wall, r.totals.wait), (None, None));
        assert_eq!(r.totals.counts.live, 1);
        let steam = &r.cuts[0].workflows[1];
        assert_eq!((steam.took, steam.runs[1].ended), (None, None));
        assert!(r.cuts[1].wall.is_some(), "the finished cut keeps its own");
    }

    #[test]
    fn a_runs_jobs_read_by_start_without_the_skipped_and_the_carried_over() {
        let (app, runs) = fixture();
        let builds = &runs[3];
        let job = |name: &str, result: &str, created: i64, start: i64, took: i64| Job {
            job: name.into(),
            result: Some(result.into()),
            runner_name: Some("m1".into()),
            created_at: Some(iso(T + created)),
            started_at: Some(iso(T + start)),
            completed_at: Some(iso(T + start + took)),
            ..Default::default()
        };
        let mut rec = Record {
            complete: true,
            jobs: vec![
                job("Steam", "success", 2200, 2400, 50),
                job("Mac", "success", 2200, 2210, 90),
                job("Pool linux", "success", 2200, 2050, 40),
                job("Demo", "skipped", 2200, 2200, 0),
            ],
            ..Default::default()
        };
        let read = |rec: &Record| {
            let records = HashMap::from([(builds.key(), rec.clone())]);
            let r = report(&app, &runs, &records, "0.5.3").unwrap();
            r.cuts[0].workflows[0].runs[0].jobs.clone()
        };
        let jobs = read(&rec).expect("archived whole");
        let seen: Vec<_> = jobs
            .iter()
            .map(|j| (j.job.as_str(), j.wait, j.took))
            .collect();
        assert_eq!(seen, [("Mac", 10, Some(90)), ("Steam", 200, Some(50))]);
        assert_eq!(jobs[0].runner.as_deref(), Some("m1"));
        rec.complete = false;
        assert_eq!(read(&rec), None, "only some of its jobs: not a list");
    }

    #[test]
    fn a_version_no_tag_is_a_cut_of_has_no_report() {
        let (app, runs) = fixture();
        assert!(report(&app, &runs, &HashMap::new(), "9.9.9").is_none());
    }

    #[test]
    fn a_retried_cut_run_counts_as_a_resend_and_a_failed_one_is_a_version_with_no_tag() {
        let (app, mut runs) = fixture();
        runs.push(run(7, "Cut v0.5.4", "v0.5.4", "failure", 3000, 30));
        runs.push(run(8, "Cut v0.5.4", "v0.5.4", "failure", 3100, 40));
        // Before the history starts: its tag may only have aged out of the list.
        runs.push(run(9, "Cut v0.5.1", "v0.5.1", "success", 50, 5));
        let all = versions(&app, &runs);
        assert_eq!(all, ["0.5.4", "0.5.3", "0.5.2"]);
        let keys = keys(&app, &runs, &["0.5.4".to_string()]);
        assert_eq!(keys.len(), 2, "the retried run's jobs are read too");
        let r = report(&app, &runs, &HashMap::new(), "0.5.4").unwrap();
        assert_eq!((r.totals.at, r.totals.wall), (None, Some(40)));
        let c = &r.totals.counts;
        assert_eq!((c.runs, c.failed, c.resends), (2, 2, 1));
    }

    #[test]
    fn the_versions_table_is_a_line_a_version_and_its_json_names_each_figure() {
        let (app, runs) = fixture();
        let all = versions(&app, &runs);
        assert_eq!(keys(&app, &runs, &all).len(), runs.len());
        let rows = table(&app, &runs, &HashMap::new(), &all);
        let text = text(&rows);
        let lines: Vec<Vec<&str>> = text
            .lines()
            .map(|l| l.split_whitespace().collect())
            .collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(
            lines[1],
            ["0.5.3", "red", "2", "5", "2", "1", "2", "1", "26m10", "26m40", "-"]
        );
        let r = report(&app, &runs, &HashMap::new(), "0.5.3").unwrap();
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!(v["totals"]["version"], "0.5.3");
        assert_eq!(v["cuts"][0]["reached"][0]["how"], "deploy");
        assert!(v["totals"]["wait"].is_null());
    }
}
