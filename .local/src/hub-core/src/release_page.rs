//! One release of an app as a pipeline (docs/dashboards.md, "Release page"): every cut of one
//! version (`v0.5.3-dodginballs1` .. `5` are five cuts of 0.5.3), and the cut on show drawn as
//! stages left to right: the cut run that made the tag, the tag, the runs the tag started, the
//! runs another run started, then
//! each declared channel with whether the cut reached it. Under it, every cut's result per
//! workflow, the way a pipeline's execution history lists its past runs.
//!
//! Nothing here is read: the app (`releases::App`, its history and channels), the joined runs
//! (`builds::read`, each run's `release`) and the job archive's records are the caller's. The page
//! is the app page's (`links::Kind::App`) with the version after a slash, so one link resolver
//! serves both: `#releases/apps/dodginballs/0.5.3`.

use std::collections::HashMap;

use serde::Serialize;

use crate::builds::{Run, RunKey};
use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::pipeline::dated;
use crate::release_graph::{Reached, Shipment};
use crate::releases::{App, Level};
use crate::run_detail::{took_text, ts, Record};
use crate::run_page::{job_boxes, StageJob};

/// The version a tag or version string is a cut of: `v0.5.3-dodginballs5` and `0.5.3` are both
/// `0.5.3`. A suffix after the first `-` names the cut, never another release.
pub fn core(v: &str) -> &str {
    let v = v.trim().trim_start_matches('v');
    v.split_once('-').map_or(v, |(c, _)| c)
}

/// The version a history tag is a cut of, from the version the collector parsed off it with the
/// line's glob (`binks-v2` is `2`, `v0.5.3-dodginballs5` is `0.5.3`); the tag when none was parsed.
pub(crate) fn cut_of(s: &Shipment) -> &str {
    core(if s.version.is_empty() {
        &s.tag
    } else {
        &s.version
    })
}

/// The version asked (`0.5.3`, or one cut's tag, which stands for its own version) and the app's
/// cuts of it, newest first.
pub(crate) fn cuts_of<'a>(app: &'a App, asked: &str) -> (String, Vec<&'a Shipment>) {
    let asked = asked.trim();
    let named = app
        .history
        .iter()
        .find(|s| s.tag == asked || s.tag == format!("v{asked}"));
    let want = named.map_or_else(|| core(asked), cut_of).to_string();
    let cuts = app.history.iter().filter(|s| cut_of(s) == want).collect();
    (want, cuts)
}

/// The previous version and its cuts' runs, newest cut first: the first other version in the
/// history (newest first) after `want`'s oldest cut, so a version's first cut is timed against the
/// version cut before it. The version is empty when nothing came before or none of its cuts has a
/// run in the ledger, so a page never names a baseline it cannot time against.
fn before_of<'a>(app: &App, runs: &'a [Run], want: &str) -> (String, Vec<Vec<&'a Run>>) {
    let Some(last) = app.history.iter().rposition(|s| cut_of(s) == want) else {
        return (String::new(), vec![]);
    };
    let older = &app.history[last + 1..];
    let Some(prev) = older.iter().map(cut_of).find(|v| *v != want) else {
        return (String::new(), vec![]);
    };
    let by_cut: Vec<Vec<&Run>> = older
        .iter()
        .filter(|s| cut_of(s) == prev)
        .map(|s| runs_of(runs, &app.project, &s.tag))
        .collect();
    if by_cut.iter().all(Vec::is_empty) {
        return (String::new(), vec![]);
    }
    (prev.to_string(), by_cut)
}

/// Why a cut says no runs: the ledger keeps `builds::KEEP_DAYS`, and one of `cuts` is older.
fn aged_note(cuts: &[&Shipment]) -> crate::display::Shown {
    let oldest = cuts.iter().filter_map(|s| s.at).min();
    let horizon = crate::jobs::now() - crate::builds::KEEP_DAYS * 86400;
    if oldest.is_some_and(|a| a < horizon) {
        crate::display::Shown::note(&format!(
            "runs older than {} days are out of the ledger: those cuts say no runs",
            crate::builds::KEEP_DAYS
        ))
    } else {
        crate::display::Shown::default()
    }
}

/// The timings' heading: what each cut is timed against.
fn timings_head(p: &Page) -> String {
    let first = if p.before_version.is_empty() {
        String::new()
    } else {
        format!(", the first against {}", p.before_version)
    };
    format!(
        "  Timings against the older cut{first} (wall, runner wait, then took and change per workflow)"
    )
}

/// An app page id that names a release (`dodginballs/0.5.3`, `dodginballs/v0.5.3-dodginballs4`):
/// the app and what follows the slash; None for a plain app id.
pub fn split(id: &str) -> Option<(&str, &str)> {
    id.split_once('/')
        .map(|(a, v)| (a.trim(), v.trim()))
        .filter(|(a, v)| !a.is_empty() && !v.is_empty())
}

/// The release page's link: the app page with the version after a slash.
pub fn link(app: &str, version: &str) -> Link {
    Link::to(Kind::App, format!("{app}/{version}"))
}

/// One run in a stage: its workflow, how it went and its jobs.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Action {
    pub workflow: String,
    /// `green`, `red`, `running`, `queued` or `other`: the runs table's state.
    pub state: String,
    pub level: Level,
    pub started_text: Shown,
    pub took_text: Shown,
    /// The run's page in the hub.
    pub href: String,
    /// The run on its forge.
    pub url: String,
    pub jobs: Vec<StageJob>,
    /// Its jobs' runner waits, longest first (`wait_line`); empty when none waited or none is archived.
    pub wait_text: Shown,
    /// Why no job is listed: the archive has not reached it, or holds only some of them.
    pub jobs_note: Shown,
}

/// A channel the app declares, as the stage after the runs: reached by this cut or not.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Channel {
    pub id: String,
    pub channel: String,
    pub reached: bool,
    /// `deploy 11-19 14:02`, `pin`, `live`; else what the channel holds now (`live v0.5.0-x3`).
    pub text: Shown,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Stage {
    pub label: Shown,
    pub actions: Vec<Action>,
}

/// One workflow's run in a cut, timed against the nearest older cut that ran the same workflow,
/// the previous version's cuts after this version's own.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Timing {
    /// How long the newest run took, seconds; none while it runs or when the cut did not run it.
    pub took: Option<i64>,
    pub took_text: Shown,
    /// Its jobs' runner wait (each job's created to started, summed), seconds.
    pub wait: Option<i64>,
    pub wait_text: Shown,
    /// The attempt of its newest run: above 1 means it was re-run.
    pub attempts: u32,
    /// `took` minus the older cut's, `+2m10`, `-45s`, `same`; `-` when either has no time.
    pub vs_text: Shown,
}

/// One cut of the version, a row of the history: its result per workflow.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Cut {
    /// The app the cut is of, so a version's page lists every app's cuts in one table.
    pub app: String,
    pub tag: String,
    /// When it was tagged, what the table sorts `at` by.
    pub at: Option<i64>,
    pub at_text: Shown,
    /// The worst of its runs: `red`, `running`, `green`, or `no runs` when the ledger holds none.
    pub state: String,
    pub level: Level,
    /// The state of its newest run of each of the page's `workflows`, `-` for one it did not run.
    #[serde(rename = "results")]
    pub states: Vec<String>,
    /// Each of the page's `workflows` timed, in the same order as `states`.
    pub times: Vec<Timing>,
    /// First start to last end over all its runs, seconds; none while any run is live or it has none.
    pub wall: Option<i64>,
    pub wall_text: Shown,
    /// `wall` against the nearest older cut's that has runs, the previous version's after this one's.
    pub wall_vs_text: Shown,
    /// Runner wait summed over its runs' jobs, seconds; what the table sorts `wait` by.
    pub wait: Option<i64>,
    pub wait_text: Shown,
    pub reached_text: Shown,
    pub prs_text: Shown,
    /// This cut drawn as the pipeline.
    pub href: String,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Page {
    pub project: String,
    pub version: String,
    /// The cut drawn as the pipeline.
    pub tag: String,
    pub sha: String,
    pub at_text: Shown,
    /// The cut run that made the tag, drawn before it; none when the ledger has none.
    pub cut: Option<Stage>,
    /// The runs after the tag, by what started them; empty stages are left out.
    pub stages: Vec<Stage>,
    pub channels: Vec<Channel>,
    /// Why there is no channel stage: the app declares none.
    pub channels_note: Shown,
    /// The history's columns, in stage order.
    pub workflows: Vec<String>,
    /// Every cut of the version, newest first.
    pub cuts: Vec<Cut>,
    /// The version cut before this one (`0.5.3`), whose cuts time this version's first cut; empty
    /// when the app's history holds none or the ledger holds none of its runs.
    pub before_version: String,
    pub prs_text: Shown,
    pub rows_text: Shown,
    pub app_href: String,
    /// The version page of the project that owns the app (`version_page`): every app's cut of it
    /// and the rows aimed at it.
    pub version_href: String,
    /// The runs ledger keeps `builds::KEEP_DAYS`: a cut older than it has no runs to show.
    pub note: crate::display::Shown,
}

/// Where a run sits: the cut run that made the tag (`Cut v<version>`) is stage 0, a run the tag
/// started (a push of it, a dispatch on it) stage 1, another run (a `workflow_run` trigger, or
/// an upload titled `... of <run id>`) stage 2.
fn depth(r: &Run) -> usize {
    if is_cut(r) {
        return 0;
    }
    let of_run = r
        .title
        .full()
        .rsplit_once(" of ")
        .and_then(|(_, w)| w.split_whitespace().next())
        .map(|w| w.trim_end_matches(')'))
        .is_some_and(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()));
    1 + usize::from(r.event == "workflow_run" || of_run)
}

const STAGES: [&str; 3] = ["The cut", "Started by the tag", "Started by a run"];

fn is_cut(r: &Run) -> bool {
    crate::release_graph::cut_version(&r.workflow).is_some()
}

/// The newest attempt of each run joined to `tag` of `project`, oldest start first. Every cut
/// run of the tag is one cut: a retry stands for the failed one before it, as an attempt does.
pub(crate) fn runs_of<'a>(runs: &'a [Run], project: &str, tag: &str) -> Vec<&'a Run> {
    // Keyed by forge, repo and run id (0 for every cut run), ranked by attempt or a cut's start.
    type Newest<'r> = HashMap<(&'r str, &'r str, u64), ((i64, u64), &'r Run)>;
    let mut newest: Newest = HashMap::new();
    for r in runs.iter().filter(|r| {
        r.release
            .as_ref()
            .is_some_and(|x| x.project == project && x.tag == tag)
    }) {
        let (id, rank) = if is_cut(r) {
            (0, (r.started, r.id))
        } else {
            (r.id, (i64::from(r.attempt), 0))
        };
        let e = newest.entry((&r.forge, &r.repo, id)).or_insert((rank, r));
        if rank > e.0 {
            *e = (rank, r);
        }
    }
    let mut out: Vec<&Run> = newest.into_values().map(|(_, r)| r).collect();
    out.sort_by_key(|r| (depth(r), r.started, r.id));
    out
}

/// The tag of `want` a cut run names but the app does not hold, as a cut: the cut failed or
/// still runs. None when the app holds a cut of `want` (`v0.5.9`, `v0.5.9-game1`) or no cut run
/// names it.
fn untagged(app: &App, runs: &[Run], want: &str) -> Option<Shipment> {
    let tag = format!("v{want}");
    if app.history.iter().any(|s| cut_of(s) == want) || runs_of(runs, &app.project, &tag).is_empty()
    {
        return None;
    }
    const NONE: &str = "not tagged";
    Some(Shipment {
        tag,
        version: want.into(),
        at_text: Shown::note("not yet"),
        reached_text: Shown::note_kept(NONE),
        prs_text: Shown::note_kept(NONE),
        rows_text: Shown::note_kept(NONE),
        ..Default::default()
    })
}

/// The version asked and the app's cuts of it ([`cuts_of`]), the untagged one ([`untagged`])
/// first, kept in `gap`: a later cut of the version would have made its tag.
fn cuts_drawn<'a>(
    app: &'a App,
    runs: &[Run],
    version: &str,
    gap: &'a mut Option<Shipment>,
) -> (String, Vec<&'a Shipment>) {
    let (want, tagged) = cuts_of(app, version);
    *gap = untagged(app, runs, &want);
    let gap: &'a Option<Shipment> = gap;
    (want, gap.iter().chain(tagged).collect())
}

/// The run ids a page of `version` can draw: what the caller reads from the job archive.
pub fn run_keys(app: &App, runs: &[Run], version: &str) -> Vec<RunKey> {
    let mut gap = None;
    cuts_drawn(app, runs, version, &mut gap)
        .1
        .into_iter()
        .flat_map(|s| runs_of(runs, &app.project, &s.tag))
        .map(Run::key)
        .collect()
}

/// The job archive's records of `keys`, read from `path` (`builds::Paths::jobs`) a line at a
/// time, since the archive runs to hundreds of MB: only lines that name one of the runs are
/// parsed, each key kept as its last line wrote it. A missing archive is no records, not an error;
/// a line that does not parse (a write in progress) is skipped. The test reads each line's
/// `"run_id":` once (it sits near the line's start), so the archive is one pass however many runs
/// are asked.
pub fn records(path: &std::path::Path, keys: &[RunKey]) -> HashMap<RunKey, Record> {
    use std::io::BufRead;
    let mut got = HashMap::new();
    if keys.is_empty() {
        return got;
    }
    let Ok(file) = std::fs::File::open(path) else {
        return got;
    };
    let ids: std::collections::HashSet<u64> = keys.iter().map(|k| k.id).collect();
    let run_id = |l: &str| {
        let at = l.find("\"run_id\":")? + "\"run_id\":".len();
        let rest = &l[at..];
        rest[..rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len())]
            .parse::<u64>()
            .ok()
    };
    for line in std::io::BufReader::new(file).lines().map_while(Result::ok) {
        if !run_id(&line).is_some_and(|i| ids.contains(&i)) {
            continue;
        }
        if let Ok(r) = serde_json::from_str::<Record>(&line) {
            if keys.contains(&r.key()) {
                got.insert(r.key(), r);
            }
        }
    }
    got
}

fn action(r: &Run, rec: Option<&Record>) -> Action {
    let (jobs, jobs_note) = match rec {
        Some(x) if !x.jobs.is_empty() => (
            job_boxes(&x.jobs),
            if x.complete {
                String::new()
            } else {
                "only some of its jobs were read".into()
            },
        ),
        _ if !r.done() => (vec![], "jobs show on its page while it runs".into()),
        _ => (vec![], "no jobs archived for it yet".into()),
    };
    Action {
        workflow: crate::builds::timed_as(&r.workflow, &r.path),
        state: r.state.clone(),
        level: r.level,
        started_text: Shown::note(&dated(r.started)),
        took_text: Shown::note(&took_text(r.took)),
        href: Link::to(Kind::CiRun, format!("{}/{}", r.project(), r.id)).href(),
        url: r.url.clone(),
        jobs,
        wait_text: Shown::note(&rec.map(wait_line).unwrap_or_default()),
        jobs_note: Shown::note(&jobs_note),
    }
}

/// The worst of a cut's runs, as the history's STATE cell says it.
pub(crate) fn worst(rs: &[&Run]) -> (String, Level) {
    if rs.is_empty() {
        return ("no runs".into(), Level::default());
    }
    for s in ["red", "running", "queued"] {
        if let Some(r) = rs.iter().find(|r| r.state == s) {
            return (s.into(), r.level);
        }
    }
    if rs.iter().all(|r| r.state == "green") {
        return ("green".into(), Level::Ok);
    }
    ("other".into(), Level::default())
}

/// The newest run of the workflow `w` among a cut's runs (oldest start first), if it ran one.
fn newest_of<'a>(rs: &[&'a Run], w: &str) -> Option<&'a Run> {
    rs.iter()
        .rev()
        .find(|r| crate::builds::timed_as(&r.workflow, &r.path) == w)
        .copied()
}

/// How long a finished run took; none while it is live, when `took` is the time so far.
fn took_of(r: &Run) -> Option<i64> {
    r.done().then_some(r.took).flatten()
}

/// Each archived job's runner wait, its `created_at` to `started_at`, longest first. The run's
/// own `created_at` to `run_started_at` is no wait: GitHub sets the two equal. A re-run attempt's
/// record gives every job the attempt's `created_at`, but a job carried over from an older attempt
/// keeps its old `started_at`, before that: it has no wait in this attempt, nor has a job not started.
fn job_waits(rec: &Record) -> Vec<(&str, i64)> {
    let mut w: Vec<(&str, i64)> = rec
        .jobs
        .iter()
        .filter_map(|j| {
            let d = ts(&j.started_at)? - ts(&j.created_at)?;
            (d >= 0).then_some((j.job.as_str(), d))
        })
        .collect();
    w.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    w
}

/// How long a run's jobs sat before a runner took each, summed; none when its record holds only
/// some of its jobs, or no job has a wait.
fn wait_of(r: &Run, records: &HashMap<RunKey, Record>) -> Option<i64> {
    let rec = records.get(&r.key()).filter(|x| x.complete)?;
    let w = job_waits(rec);
    (!w.is_empty()).then(|| w.iter().map(|(_, s)| s).sum())
}

/// The jobs named in a run's wait line; the rest are counted.
const WAIT_NAMED: usize = 3; // mechanism: the line's width, a display limit

/// `jobs queued 5h08: Pool linux 2h04, Pool server 1h39, Mac 46m37, and 7 more`: the job waits
/// summed (jobs queue side by side, so the sum is runner demand, not wall time), the longest named
/// first; empty when no job waited. A record of only some jobs still names theirs.
fn wait_line(rec: &Record) -> String {
    let w: Vec<(&str, i64)> = job_waits(rec).into_iter().filter(|(_, s)| *s > 0).collect();
    if w.is_empty() {
        return String::new();
    }
    let mut named: Vec<String> = w
        .iter()
        .take(WAIT_NAMED)
        .map(|(n, s)| format!("{n} {}", took_text(Some(*s))))
        .collect();
    if w.len() > WAIT_NAMED {
        named.push(format!("and {} more", w.len() - WAIT_NAMED));
    }
    format!(
        "jobs queued {}: {}",
        took_text(Some(w.iter().map(|(_, s)| s).sum())),
        named.join(", ")
    )
}

/// When a run's work began for the cut's clock: a re-run's first attempt began at its `created_at`,
/// so a cut that was re-run reads as long as it took to ship.
fn began_of(r: &Run) -> i64 {
    if r.attempt > 1 {
        crate::fleet::ts(&r.created_at).map_or(r.started, |c| c.min(r.started))
    } else {
        r.started
    }
}

/// First start to last end of a cut's runs; none while any is live, or with no run.
fn wall_of(rs: &[&Run]) -> Option<i64> {
    if rs.is_empty() || !rs.iter().all(|r| r.done()) {
        return None;
    }
    let end = rs
        .iter()
        .filter_map(|r| r.ended_at.as_deref().and_then(crate::fleet::ts))
        .max()?;
    let start = rs.iter().map(|r| began_of(r)).min()?;
    Some((end - start).max(0))
}

/// `now` against `before`, signed: `+2m10`, `-45s`, `same`; `-` when either is unknown.
fn vs_text(now: Option<i64>, before: Option<i64>) -> String {
    let (Some(a), Some(b)) = (now, before) else {
        return "-".into();
    };
    match a - b {
        0 => "same".into(),
        d => format!(
            "{}{}",
            if d > 0 { "+" } else { "-" },
            took_text(Some(d.abs()))
        ),
    }
}

/// One cut's workflows timed, each against the nearest older cut (`older`, newest first) that ran it.
fn timed(
    rs: &[&Run],
    workflows: &[String],
    older: &[&Vec<&Run>],
    records: &HashMap<RunKey, Record>,
) -> Vec<Timing> {
    workflows
        .iter()
        .map(|w| {
            let r = newest_of(rs, w);
            let took = r.and_then(took_of);
            let wait = r.and_then(|r| wait_of(r, records));
            let before = older.iter().find_map(|o| newest_of(o, w)).and_then(took_of);
            Timing {
                took,
                took_text: Shown::note(&took_text(took)),
                wait,
                wait_text: Shown::note(&took_text(wait)),
                attempts: r.map_or(0, |r| r.attempt),
                vs_text: Shown::note(&vs_text(took, before)),
            }
        })
        .collect()
}

/// The runner wait of a cut's runs, summed; none with no run, or while any run's is unknown (its
/// jobs not yet archived), since a sum without it would read short.
fn wait_sum(rs: &[&Run], records: &HashMap<RunKey, Record>) -> Option<i64> {
    let waits: Option<Vec<i64>> = rs.iter().map(|r| wait_of(r, records)).collect();
    waits.filter(|w| !w.is_empty()).map(|w| w.iter().sum())
}

/// Every cut as a history row: its result per workflow and its times against the older cuts, then
/// against `before` (the previous version's cuts' runs, newest first), so the oldest cut has a
/// baseline, and so does any cut whose own version's older cuts never ran the workflow.
fn cut_rows(
    project: &str,
    cuts: &[&Shipment],
    by_cut: &[Vec<&Run>],
    before: &[Vec<&Run>],
    workflows: &[String],
    records: &HashMap<RunKey, Record>,
) -> Vec<Cut> {
    cuts.iter()
        .zip(by_cut)
        .enumerate()
        .map(|(i, (s, rs))| {
            let (state, level) = worst(rs);
            let states = workflows
                .iter()
                .map(|w| newest_of(rs, w).map_or("-".into(), |r| r.state.clone()))
                .collect();
            let older: Vec<&Vec<&Run>> = by_cut[i + 1..].iter().chain(before).collect();
            let wall = wall_of(rs);
            let wall_before = older
                .iter()
                .find(|o| !o.is_empty())
                .and_then(|o| wall_of(o));
            let wait = wait_sum(rs, records);
            Cut {
                app: project.to_string(),
                tag: s.tag.clone(),
                at: s.at,
                at_text: s.at_text.clone(),
                state,
                level,
                states,
                times: timed(rs, workflows, &older, records),
                wall,
                wall_text: Shown::note(&took_text(wall)),
                wall_vs_text: Shown::note(&vs_text(wall, wall_before)),
                wait,
                wait_text: Shown::note(&took_text(wait)),
                reached_text: s.reached_text.clone(),
                prs_text: s.prs_text.clone(),
                href: link(project, &s.tag).href(),
            }
        })
        .collect()
}

fn reached_word(x: &Reached) -> String {
    match x.at {
        Some(a) => format!("{} {}", x.kind, dated(a)),
        None => x.kind.clone(),
    }
}

/// A cut's runs as its stages ([`depth`]): the cut run's, then the rest, with no empty one.
fn stages_of(rs: &[&Run], records: &HashMap<RunKey, Record>) -> (Option<Stage>, Vec<Stage>) {
    let mut stages: Vec<Stage> = STAGES
        .iter()
        .map(|l| Stage {
            label: Shown::sub(l),
            actions: vec![],
        })
        .collect();
    for r in rs {
        stages[depth(r)]
            .actions
            .push(action(r, records.get(&r.key())));
    }
    stages.retain(|s| !s.actions.is_empty());
    let first = stages.first().is_some_and(|s| s.label == STAGES[0]);
    let cut = first.then(|| stages.remove(0));
    (cut, stages)
}

/// `version` of `app` (`0.5.3`, or one cut's tag to draw that cut) as its page, or None when no
/// tag of the app's line is a cut of it. `records` are the job archive's, by run.
pub fn build(
    app: &App,
    runs: &[Run],
    records: &HashMap<RunKey, Record>,
    version: &str,
) -> Option<Page> {
    let mut gap = None;
    let (want, cuts) = cuts_drawn(app, runs, version, &mut gap);
    let shown = cuts
        .iter()
        .find(|s| s.tag == version || s.tag == format!("v{version}"))
        .or(cuts.first())?;
    let by_cut: Vec<Vec<&Run>> = cuts
        .iter()
        .map(|s| runs_of(runs, &app.project, &s.tag))
        .collect();
    // The history's columns: every workflow any cut ran, in stage order, then first start.
    let mut workflows: Vec<(usize, i64, String)> = vec![];
    for r in by_cut.iter().flatten() {
        let w = crate::builds::timed_as(&r.workflow, &r.path);
        match workflows.iter_mut().find(|(_, _, x)| *x == w) {
            Some(e) => e.1 = e.1.min(r.started),
            None => workflows.push((depth(r), r.started, w)),
        }
    }
    workflows.sort();
    let workflows: Vec<String> = workflows.into_iter().map(|(_, _, w)| w).collect();
    let mine = &by_cut[cuts.iter().position(|s| s.tag == shown.tag)?];
    let (cut, stages) = stages_of(mine, records);
    let declared: Vec<_> = app.channels.iter().filter(|c| !c.implicit).collect();
    let channels = declared
        .iter()
        .map(|c| {
            let hit = shown.reached.iter().find(|x| x.id == c.id);
            Channel {
                id: c.id.clone(),
                channel: c.channel.clone(),
                reached: hit.is_some(),
                text: Shown::note(&hit.map_or_else(
                    || format!("not reached, live {}", c.live_text.full()),
                    reached_word,
                )),
            }
        })
        .collect();
    let (before_version, before) = before_of(app, runs, &want);
    Some(Page {
        project: app.project.clone(),
        version: want.to_string(),
        tag: shown.tag.clone(),
        sha: shown.sha.clone().unwrap_or_default(),
        at_text: shown.at_text.clone(),
        cut,
        stages,
        channels_note: if declared.is_empty() {
            Shown::note("the app declares no channel")
        } else {
            Shown::default()
        },
        channels,
        cuts: cut_rows(&app.project, &cuts, &by_cut, &before, &workflows, records),
        workflows,
        before_version,
        prs_text: shown.prs_text.clone(),
        rows_text: shown.rows_text.clone(),
        app_href: Link::to(Kind::App, app.project.clone()).href(),
        version_href: crate::version_page::link(&app.owner(), &want).href(),
        note: aged_note(&cuts),
    })
}

/// One run of a stage as text: its workflow, state and times, its jobs' runner waits, then each
/// job not green and why none is listed.
fn action_lines(a: &Action) -> Vec<String> {
    let mut out = vec![format!(
        "    {}  {}  {}  {}",
        a.workflow,
        a.state,
        a.started_text.full(),
        a.took_text.full()
    )];
    if !a.wait_text.is_empty() {
        out.push(format!("      {}", a.wait_text.full()));
    }
    for j in a.jobs.iter().filter(|j| j.state != "green") {
        let fail = if j.step.is_empty() {
            String::new()
        } else {
            format!(" at {}", j.step)
        };
        out.push(format!("      {} {}{fail}", j.job, j.state));
    }
    if !a.jobs_note.is_empty() {
        out.push(format!("      {}", a.jobs_note.full()));
    }
    out
}

/// The page as text, for the hub TUI: the pipeline of the cut on show, then the history.
pub fn lines(p: &Page) -> Vec<String> {
    let mut out = vec![format!(
        "Release {} {}: {} tagged {}",
        p.project,
        p.version,
        p.tag,
        p.at_text.full()
    )];
    for s in p.cut.iter().chain(&p.stages) {
        out.push(format!("  {}", s.label.full()));
        out.extend(s.actions.iter().flat_map(action_lines));
    }
    out.push("  Channels".into());
    if !p.channels_note.is_empty() {
        out.push(format!("    {}", p.channels_note.full()));
    }
    for c in &p.channels {
        out.push(format!("    {} {}", c.id, c.text.full()));
    }
    out.push(format!(
        "  PRs {}  rows {}",
        p.prs_text.full(),
        p.rows_text.full()
    ));
    out.push(format!("  Cuts: {}", p.workflows.join(", ")));
    for c in &p.cuts {
        out.push(format!(
            "    {}  {}  {}  {}",
            c.tag,
            c.at_text.full(),
            c.state,
            c.states.join(" ")
        ));
    }
    out.push(timings_head(p));
    for c in &p.cuts {
        let per: Vec<String> = c
            .times
            .iter()
            .map(|t| format!("{} {}", t.took_text.full(), t.vs_text.full()))
            .collect();
        out.push(format!(
            "    {}  wall {} {}  wait {}  {}",
            c.tag,
            c.wall_text.full(),
            c.wall_vs_text.full(),
            c.wait_text.full(),
            per.join("  ")
        ));
    }
    if !p.note.is_empty() {
        out.push(format!("  {}", p.note.full()));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release_graph::RunRelease;
    use crate::releases::Release;
    use crate::run_detail::{Job, Step};

    fn run(id: u64, wf: &str, tag: &str, state: &str, event: &str, started: i64) -> Run {
        Run {
            forge: "github".into(),
            repo: "o/r".into(),
            id,
            attempt: 1,
            workflow: wf.into(),
            title: crate::display::Shown::name(wf),
            branch: tag.into(),
            event: event.into(),
            status: "completed".into(),
            state: state.into(),
            level: if state == "red" {
                Level::Bad
            } else {
                Level::Ok
            },
            started,
            took: Some(60),
            release: Some(RunRelease {
                project: "game".into(),
                tag: tag.into(),
            }),
            ..Default::default()
        }
    }

    fn cut(tag: &str, at: i64, reached: Vec<Reached>) -> Shipment {
        Shipment {
            tag: tag.into(),
            at: Some(at),
            at_text: Shown::note(&format!("t{at}")),
            reached,
            prs_text: Shown::note_kept("#1"),
            ..Default::default()
        }
    }

    fn app() -> App {
        let now = crate::jobs::now();
        App {
            project: "game".into(),
            history: vec![
                cut("v0.5.3-game3", now - 10, vec![]),
                cut(
                    "v0.5.3-game2",
                    now - 20,
                    vec![Reached {
                        id: "steam-beta".into(),
                        channel: "beta".into(),
                        at: Some(now - 15),
                        kind: "deploy".into(),
                        run: None,
                    }],
                ),
                cut("v0.5.2-game1", now - 30, vec![]),
            ],
            channels: vec![Release {
                id: "steam-beta".into(),
                channel: "beta".into(),
                live_text: crate::display::Shown::sub("v0.5.0-game7"),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_version_is_the_core_of_any_of_its_cuts() {
        assert_eq!(core("v0.5.3-dodginballs5"), "0.5.3");
        assert_eq!(core("0.5.3"), "0.5.3");
        assert_eq!(core("v1.19.0"), "1.19.0");
        assert_eq!(split("game/0.5.3"), Some(("game", "0.5.3")));
        assert_eq!(split("game"), None);
        assert_eq!(link("game", "0.5.3").href(), "#releases/apps/game%2F0.5.3");
    }

    #[test]
    fn the_newest_cut_is_drawn_as_stages_by_what_started_each_run_and_every_cut_is_a_row() {
        let mut steam = run(
            4,
            "Steam (game of 1)",
            "v0.5.3-game3",
            "red",
            "workflow_dispatch",
            50,
        );
        steam.title = crate::display::Shown::name("Steam (game of 1)");
        let runs = vec![
            run(
                1,
                "Release builds",
                "v0.5.3-game3",
                "green",
                "workflow_dispatch",
                10,
            ),
            run(2, "iOS release", "v0.5.3-game3", "red", "push", 11),
            steam,
            run(3, "Release builds", "v0.5.3-game2", "green", "push", 5),
            run(9, "Release builds", "v0.5.2-game1", "green", "push", 1),
        ];
        let mut records = HashMap::new();
        records.insert(
            runs[1].key(),
            Record {
                complete: true,
                jobs: vec![Job {
                    id: 7,
                    job: "Build".into(),
                    result: Some("failure".into()),
                    steps: vec![Step {
                        step: "Export".into(),
                        result: Some("failure".into()),
                        ..Default::default()
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            },
        );
        let p = build(&app(), &runs, &records, "0.5.3").unwrap();
        assert_eq!(
            (p.version.as_str(), p.tag.as_str()),
            ("0.5.3", "v0.5.3-game3")
        );
        let names: Vec<Vec<&str>> = p
            .stages
            .iter()
            .map(|s| s.actions.iter().map(|a| a.workflow.as_str()).collect())
            .collect();
        assert_eq!(
            names,
            vec![vec!["Release builds", "iOS release"], vec!["Steam (game)"]]
        );
        assert_eq!(p.stages[1].label, "Started by a run");
        let ios = &p.stages[0].actions[1];
        assert_eq!(
            (ios.jobs[0].state.as_str(), ios.jobs[0].step.as_str()),
            ("red", "Export")
        );
        assert_eq!(
            p.stages[0].actions[0].jobs_note,
            "no jobs archived for it yet"
        );
        assert_eq!(
            p.workflows,
            vec!["Release builds", "iOS release", "Steam (game)"]
        );
        let rows: Vec<(&str, &str, Vec<String>)> = p
            .cuts
            .iter()
            .map(|c| (c.tag.as_str(), c.state.as_str(), c.states.clone()))
            .collect();
        assert_eq!(
            rows,
            vec![
                (
                    "v0.5.3-game3",
                    "red",
                    vec!["green".into(), "red".into(), "red".into()]
                ),
                (
                    "v0.5.3-game2",
                    "green",
                    vec!["green".into(), "-".into(), "-".into()]
                ),
            ],
            "0.5.2 is another release"
        );
        assert_eq!(p.channels.len(), 1);
        assert!(!p.channels[0].reached);
        assert_eq!(p.channels[0].text, "not reached, live v0.5.0-game7");
        assert_eq!(run_keys(&app(), &runs, "0.5.3").len(), 4);
    }

    #[test]
    fn a_cuts_tag_draws_that_cut_and_says_the_channel_it_reached() {
        let p = build(&app(), &[], &HashMap::new(), "v0.5.3-game2").unwrap();
        assert_eq!(p.tag, "v0.5.3-game2");
        assert!(p.stages.is_empty());
        assert!(p.channels[0].reached);
        assert!(p.channels[0].text.text().starts_with("deploy "));
        assert_eq!(p.cuts[0].state, "no runs");
        assert_eq!(p.cuts[1].href, "#releases/apps/game%2Fv0.5.3-game2");
        let text = lines(&p).join("\n");
        assert!(text.contains("steam-beta deploy"), "{text}");
    }

    #[test]
    fn a_version_with_no_cut_is_no_page_and_an_app_with_no_channel_says_so() {
        assert!(build(&app(), &[], &HashMap::new(), "9.9.9").is_none());
        let mut a = app();
        a.channels.clear();
        let p = build(&a, &[], &HashMap::new(), "0.5.3").unwrap();
        assert_eq!(p.channels_note, "the app declares no channel");
    }

    /// A line whose tags lead with the app (`binks-v2`) groups by the version the collector parsed
    /// off each tag, so each version is its own page, asked by version or by its tag.
    #[test]
    fn an_app_prefixed_tag_groups_by_its_parsed_version() {
        let tag = |t: &str, v: &str| Shipment {
            version: v.into(),
            ..cut(t, 1, vec![])
        };
        let a = App {
            project: "binks".into(),
            history: vec![tag("binks-v2", "2"), tag("binks-v1", "1")],
            ..Default::default()
        };
        for asked in ["binks-v2", "2", "v2"] {
            let p = build(&a, &[], &HashMap::new(), asked).unwrap();
            assert_eq!(
                (p.version.as_str(), p.tag.as_str()),
                ("2", "binks-v2"),
                "{asked}"
            );
            assert_eq!(
                p.cuts.len(),
                1,
                "{asked}: one cut, not every tag of the app"
            );
        }
        assert!(build(&a, &[], &HashMap::new(), "binks").is_none());
    }

    /// A run that waited `wait` seconds for a runner, then took `took`, as the ledger spells it.
    fn timed_run(id: u64, wf: &str, tag: &str, at: i64, wait: i64, took: i64, attempt: u32) -> Run {
        let iso = |t: i64| chrono::DateTime::from_timestamp(t, 0).unwrap().to_rfc3339();
        let mut r = run(id, wf, tag, "green", "push", at + wait);
        r.attempt = attempt;
        r.created_at = iso(at);
        r.started_at = Some(iso(at + wait));
        r.ended_at = Some(iso(at + wait + took));
        r.took = Some(took);
        r
    }

    /// The archive record of `r` whose jobs were each created at `at` and started `wait` later.
    fn waited(r: &Run, at: i64, jobs: &[(&str, i64)]) -> (RunKey, Record) {
        let iso = |t: i64| chrono::DateTime::from_timestamp(t, 0).unwrap().to_rfc3339();
        let jobs = jobs
            .iter()
            .map(|(name, wait)| Job {
                job: (*name).into(),
                result: Some("success".into()),
                created_at: Some(iso(at)),
                started_at: Some(iso(at + wait)),
                completed_at: Some(iso(at + wait + 60)),
                ..Default::default()
            })
            .collect();
        let rec = Record {
            complete: true,
            jobs,
            ..Default::default()
        };
        (r.key(), rec)
    }

    /// A job of the archive created at `created` and started at `started`, both RFC 3339.
    fn job_at(name: &str, created: &str, started: &str) -> Job {
        Job {
            job: name.into(),
            created_at: Some(created.into()),
            started_at: Some(started.into()),
            ..Default::default()
        }
    }

    /// Run 44713074964 (v0.5.3-dodginballs5 Release builds) as the job archive holds it, its run
    /// `created_at` and `run_started_at` equal as GitHub sets them, and its complete record.
    fn dodginballs5() -> (Run, Record) {
        let mut r = run(
            44713074964,
            "Release builds",
            "v0.5.3-game3",
            "green",
            "push",
            0,
        );
        r.created_at = "2026-11-20T09:43:00Z".into();
        r.started_at = Some(r.created_at.clone());
        let d = "2026-11-20T";
        let jobs = [
            ("Tag exists", "09:43:06", "09:43:31"),
            ("Preflight Steam", "09:43:36", "09:45:56"),
            ("Preflight", "09:43:36", "09:44:16"),
            ("Preflight Apple", "09:43:36", "09:45:48"),
            ("Pool windows", "09:46:22", "10:10:53"),
            ("Pool linux", "09:46:22", "11:51:04"),
            ("Mac", "09:46:22", "10:32:59"),
            ("Pool server", "09:46:22", "11:26:08"),
            ("Steam / Upload", "12:27:59", "12:35:20"),
            ("Steam / Record", "12:37:50", "12:38:09"),
        ]
        .map(|(n, c, s)| job_at(n, &format!("{d}{c}Z"), &format!("{d}{s}Z")));
        let rec = Record {
            complete: true,
            jobs: jobs.to_vec(),
            ..Default::default()
        };
        (r, rec)
    }

    /// GitHub sets a run's `created_at` and `run_started_at` equal, so the runner wait is each
    /// job's `created_at` to `started_at`, summed: Pool linux queued 2h04m42s, never 0s.
    #[test]
    fn the_runner_wait_is_each_jobs_created_to_started_never_the_runs() {
        let (r, rec) = dodginballs5();
        let records = HashMap::from([(r.key(), rec)]);
        let p = build(&app(), &[r], &records, "0.5.3").unwrap();
        let c = &p.cuts[0];
        assert_eq!(c.times[0].wait, Some(18533));
        assert_eq!(
            (c.times[0].wait_text.text(), c.wait_text.text()),
            ("5h08", "5h08")
        );
        let a = &p.stages[0].actions[0];
        assert_eq!(
            a.wait_text,
            "jobs queued 5h08: Pool linux 2h04, Pool server 1h39, Mac 46m37, and 7 more"
        );
        let text = lines(&p).join("\n");
        assert!(text.contains("Pool linux 2h04"), "{text}");
    }

    /// A re-run gives every job its own `created_at`; one carried over keeps its old start, before
    /// that, and has no wait in this attempt.
    #[test]
    fn a_job_carried_over_into_a_re_run_has_no_wait_in_it() {
        let (mut again, _) = dodginballs5();
        again.attempt = 2;
        let rerun = Record {
            complete: true,
            jobs: vec![
                job_at("Pool linux", "2026-11-21T08:00:00Z", "2026-11-21T08:10:00Z"),
                job_at("Mac", "2026-11-21T08:00:00Z", "2026-11-20T10:32:59Z"),
            ],
            ..Default::default()
        };
        let records = HashMap::from([(again.key(), rerun)]);
        let p = build(&app(), &[again], &records, "0.5.3").unwrap();
        assert_eq!(p.cuts[0].times[0].wait_text, "10m");
        assert_eq!(
            p.stages[0].actions[0].wait_text,
            "jobs queued 10m: Pool linux 10m"
        );
    }

    /// Only some jobs read, or none archived: the wait is unknown, never a short sum or 0s.
    #[test]
    fn a_partial_record_or_an_unarchived_run_leaves_the_wait_unknown() {
        let (r, rec) = dodginballs5();
        let partial = Record {
            complete: false,
            ..rec
        };
        let mut other = run(6, "iOS release", "v0.5.3-game3", "green", "push", 0);
        other.created_at = r.created_at.clone();
        let records = HashMap::from([(r.key(), partial)]);
        let p = build(&app(), &[r, other], &records, "0.5.3").unwrap();
        assert_eq!(p.cuts[0].times[0].wait_text, "-");
        assert_eq!(p.cuts[0].wait_text, "-");
        let boxes: Vec<(&str, bool)> = p.stages[0]
            .actions
            .iter()
            .map(|a| (a.workflow.as_str(), a.wait_text.is_empty()))
            .collect();
        assert_eq!(
            boxes,
            vec![("iOS release", true), ("Release builds", false)],
            "the run box still names the jobs it read, beside its note that some are missing"
        );
    }

    /// Each cut's workflows are timed against the nearest older cut that ran the same one, and the
    /// cut's wall runs from its first start to its last end; a live run leaves a wall unknown.
    #[test]
    fn each_cut_is_timed_per_workflow_against_the_older_cut() {
        let t = 1_700_000_000;
        let runs = vec![
            timed_run(1, "Release builds", "v0.5.3-game3", t + 1000, 30, 700, 2),
            timed_run(2, "iOS release", "v0.5.3-game3", t + 1010, 90, 400, 1),
            timed_run(3, "Release builds", "v0.5.3-game2", t, 10, 600, 1),
        ];
        let records = HashMap::from([
            waited(&runs[0], t + 1000, &[("Build", 30)]),
            waited(&runs[1], t + 1010, &[("Archive", 90)]),
        ]);
        let p = build(&app(), &runs, &records, "0.5.3").unwrap();
        assert_eq!(p.workflows, vec!["Release builds", "iOS release"]);
        let (new, old) = (&p.cuts[0], &p.cuts[1]);
        assert_eq!(new.times[0].took_text, "11m40");
        assert_eq!(new.times[0].vs_text, "+1m40");
        assert_eq!(
            new.times[0].wait_text, "30s",
            "a re-run's record holds its own jobs, so its wait is its own"
        );
        assert_eq!(new.times[0].attempts, 2, "a re-run says so");
        assert_eq!(new.times[1].vs_text, "-", "no older cut ran iOS");
        assert_eq!(new.times[1].attempts, 1);
        // The re-run builds began at its first attempt's creation, t+1000; the last end is t+1730.
        assert_eq!(new.wall, Some(730));
        assert_eq!(new.wait_text, "2m", "every run's job waits, summed");
        assert_eq!(old.wait_text, "-", "no job archived, so no wait");
        assert_eq!(new.wall_vs_text, "+2m10");
        assert_eq!(old.wall, Some(600));
        assert_eq!(
            old.wall_vs_text, "-",
            "the oldest cut has nothing before it: 0.5.2 ran nothing"
        );
        assert_eq!(
            p.before_version, "",
            "0.5.2 has no run, so no baseline is named"
        );
        assert_eq!(
            old.times[1].took_text, "-",
            "a workflow the cut did not run"
        );
        let text = lines(&p).join("\n");
        assert!(text.contains("wall 12m10 +2m10"), "{text}");
    }

    /// A version's first cut is timed against the previous version's last cut that ran each
    /// workflow, and its wall against that version's last cut with runs; an older version than
    /// the previous one is never the baseline, and its workflows are no column.
    #[test]
    fn a_versions_first_cut_is_timed_against_the_previous_versions_last_cut() {
        let t = 1_700_000_000;
        let mut a = app();
        a.history
            .insert(0, cut("v0.5.4-game1", crate::jobs::now(), vec![]));
        let runs = vec![
            timed_run(1, "Release builds", "v0.5.4-game1", t + 5000, 10, 700, 1),
            timed_run(2, "iOS release", "v0.5.4-game1", t + 5000, 20, 400, 1),
            timed_run(3, "Release builds", "v0.5.3-game3", t + 3000, 10, 600, 1),
            timed_run(4, "Release builds", "v0.5.3-game2", t + 2000, 10, 900, 1),
            timed_run(5, "iOS release", "v0.5.3-game2", t + 2000, 10, 300, 1),
            timed_run(6, "iOS release", "v0.5.2-game1", t, 10, 100, 1),
            timed_run(7, "Android release", "v0.5.2-game1", t, 10, 100, 1),
        ];
        let p = build(&a, &runs, &HashMap::new(), "0.5.4").unwrap();
        assert_eq!(p.before_version, "0.5.3");
        assert_eq!(p.workflows, vec!["Release builds", "iOS release"]);
        assert_eq!(p.cuts.len(), 1, "0.5.3's cuts time it, they are no row");
        let c = &p.cuts[0];
        assert_eq!(
            c.times[0].vs_text, "+1m40",
            "builds against v0.5.3-game3, the last 0.5.3 cut that ran them"
        );
        assert_eq!(
            c.times[1].vs_text, "+1m40",
            "iOS against v0.5.3-game2: game3 did not run it, and 0.5.2 is not the last release"
        );
        assert_eq!(c.wall, Some(700));
        assert_eq!(c.wall_vs_text, "+1m40", "against v0.5.3-game3's wall");
        let text = lines(&p).join("\n");
        assert!(text.contains("the first against 0.5.3"), "{text}");
        assert!(text.contains("wall 11m40 +1m40"), "{text}");

        let p = build(&a, &runs, &HashMap::new(), "0.5.2").unwrap();
        assert_eq!(p.before_version, "", "nothing came before 0.5.2");
        assert_eq!(p.cuts[0].wall_vs_text, "-");
    }

    #[test]
    fn a_live_run_leaves_the_cuts_wall_and_its_took_unknown() {
        let t = 1_700_000_000;
        let mut live = timed_run(1, "Release builds", "v0.5.3-game3", t, 5, 100, 1);
        live.state = "running".into();
        live.ended_at = None;
        let p = build(&app(), &[live], &HashMap::new(), "0.5.3").unwrap();
        let c = &p.cuts[0];
        assert_eq!((c.wall, c.wall_text.text()), (None, "-"));
        assert_eq!(c.times[0].took, None);
        assert_eq!(c.times[0].vs_text, "-");
    }

    /// The cut run that made the tag (`Cut v<version>`, ucp#3567) is the first stage, drawn before
    /// the tag, and the cut's wall starts at it; a retry stands for the failed cut before it.
    #[test]
    fn the_cut_run_is_the_first_stage_and_starts_the_wall() {
        let t = 1_700_000_000;
        let a = App {
            project: "game".into(),
            history: vec![cut("v0.5.8", t + 100, vec![])],
            ..Default::default()
        };
        let red = |mut r: Run| {
            r.state = "red".into();
            r.level = Level::Bad;
            r
        };
        let runs = vec![
            red(timed_run(
                1,
                "Cut v0.5.8 at 5ea684e1",
                "v0.5.8",
                t,
                0,
                30,
                1,
            )),
            timed_run(2, "Cut v0.5.8 at 5ea684e1", "v0.5.8", t + 60, 0, 40, 1),
            timed_run(3, "Release builds of v0.5.8", "v0.5.8", t + 105, 5, 600, 1),
        ];
        let p = build(&a, &runs, &HashMap::new(), "0.5.8").unwrap();
        let drawn: Vec<(&str, Vec<&str>)> = p
            .cut
            .iter()
            .chain(&p.stages)
            .map(|s| {
                let states = s.actions.iter().map(|x| x.state.as_str()).collect();
                (s.label.text(), states)
            })
            .collect();
        assert_eq!(
            drawn,
            vec![
                ("The cut", vec!["green"]),
                ("Started by the tag", vec!["green"]),
            ],
            "the retry stands for the failed cut"
        );
        assert_eq!(
            p.stages.len(),
            1,
            "the cut is drawn before the tag, not after"
        );
        assert_eq!(p.cut.as_ref().unwrap().actions[0].workflow, "Cut");
        assert_eq!(p.workflows, vec!["Cut", "Release builds"]);
        assert_eq!(p.cuts[0].state, "green");
        // The retry began at t+60; the builds ended at t+710.
        assert_eq!(p.cuts[0].wall, Some(650), "the wall starts at the cut");
        assert!(lines(&p).iter().any(|l| l == "  The cut"));
    }

    /// A cut that made no tag (it failed) is still a cut on the page, red, and its jobs are read.
    #[test]
    fn a_failed_cut_that_made_no_tag_is_a_cut_on_the_page() {
        let t = 1_700_000_000;
        let a = App {
            project: "game".into(),
            history: vec![cut("v0.5.8", t + 100, vec![])],
            ..Default::default()
        };
        let mut lost = timed_run(4, "Cut v0.5.9", "v0.5.9", t + 1000, 0, 20, 1);
        lost.state = "red".into();
        lost.level = Level::Bad;
        let failed = vec![lost];
        let p = build(&a, &failed, &HashMap::new(), "0.5.9").expect("a failed cut is a page");
        assert_eq!((p.tag.as_str(), p.at_text.text()), ("v0.5.9", "not yet"));
        let stage = p.cut.as_ref().unwrap();
        assert_eq!(
            (stage.label.text(), stage.actions[0].state.as_str()),
            ("The cut", "red")
        );
        assert_eq!(p.cuts.len(), 1);
        assert_eq!(
            (p.cuts[0].tag.as_str(), p.cuts[0].state.as_str()),
            ("v0.5.9", "red")
        );
        assert_eq!(
            run_keys(&a, &failed, "v0.5.9").len(),
            1,
            "its jobs are read"
        );
        assert!(
            build(&a, &[], &HashMap::new(), "0.5.9").is_none(),
            "no tag and no cut run is no page"
        );
        let built = App {
            history: vec![cut("v0.5.9-game1", t + 2000, vec![])],
            ..a
        };
        let p = build(&built, &failed, &HashMap::new(), "0.5.9").unwrap();
        let tags: Vec<_> = p.cuts.iter().map(|c| c.tag.as_str()).collect();
        assert_eq!(
            tags,
            ["v0.5.9-game1"],
            "a cut its build tag holds is not also untagged"
        );
    }

    /// The archive read keeps the asked run by its `run_id`, never a run whose id contains it.
    #[test]
    fn records_reads_the_asked_runs_by_run_id() {
        let file =
            std::env::temp_dir().join(format!("hub-core-release-jobs-{}", std::process::id()));
        let line = |id: u64| {
            format!(
                r#"{{"forge":"github.com","repo":"o/app","run_id":{id},"attempt":1,"complete":true,"jobs":[]}}"#
            )
        };
        std::fs::write(&file, [line(55), line(5), line(9)].join("\n")).unwrap();
        let key = RunKey {
            forge: "github.com".into(),
            repo: "o/app".into(),
            id: 5,
            attempt: 1,
        };
        let got = records(&file, std::slice::from_ref(&key));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(got.keys().collect::<Vec<_>>(), vec![&key]);
        assert!(
            records(&file, &[key]).is_empty(),
            "a missing archive is no records"
        );
    }
}
