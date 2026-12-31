//! Releases > Timeline: one project's CI and release runs as swimlanes over a window (24h, 7d, 30d,
//! or a from-to day pair, `2026-11-10..2026-11-15`, clipped to the runs ledger's `KEEP_DAYS`),
//! built once here so the hub TUI's text bars and agent-web's chart draw the same rows.
//!
//! The CI lanes are the project's runs the release graph tied to no release, one lane per
//! workflow (`builds::timed_as`, so `Tests (delta of N)` pools), each run a segment keyed by its
//! state. They come in the pipeline order the project's registry entry declares (`ciStages`: the
//! gate before the nightly), then the rest in the order they first ran.
//!
//! The Release lanes are, per app of the project (an app whose tag line lives in the
//! project's repo, so a game of the playground is the playground's): its tags, its build runs
//! (the runs `release_graph` joined to it) and one lane per channel a tag reached in the window,
//! each reach a mark at its time (`release_graph::reached`, read off the app's history). Nothing
//! here is stored: every join is the read's (`builds::read`, `releases::read`).
//!
//! A run opens its record (`links::Kind::CiRun`), a tag or a reach the app's page
//! (`links::Kind::App`).

use std::collections::BTreeMap;

use serde::Serialize;

use crate::builds::{timed_as, Builds, Run, KEEP_DAYS};
use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::pipeline::dated;
use crate::releases::{App, Releases};
use crate::view::{Mark, Tone};

/// The windows a Flow can be drawn over, as the picker names them, and their length in seconds.
pub const WINDOWS: [(&str, i64); 3] = [("24h", 86_400), ("7d", 7 * 86_400), ("30d", 30 * 86_400)];
/// The `WINDOWS` entry an unknown name gets, 7d: a week shows a release's path from tag to
/// store; a day is mostly CI.
const DEFAULT_WINDOW: usize = 1;
/// The CI lanes a Flow draws, `other workflows` included: past it the quietest undeclared
/// workflows fold into that one lane, so a long tail of one-off workflows still reads on one
/// screen. A declared stage always has its lane, so a project declaring this many or more draws
/// them all plus one `other` lane.
pub const MAX_CI_LANES: usize = 10;
/// Runs of one state closer than a window / MERGE_PARTS apart are one segment: below that the
/// chart cannot draw them apart, and a week of a busy repo (6000 runs) stays a small answer.
const MERGE_PARTS: i64 = 600;

/// Each key a segment can carry, what it means and how each hub draws it, in the order a cell
/// picks the one it shows (`cells`): what both surfaces' legends list.
pub const MARKS: [Mark; 7] = [
    mark("red", "failed", "wait", 'X', Tone::Bad),
    mark("running", "running", "accent", '>', Tone::Warn),
    mark("queued", "queued", "busy", '~', Tone::Warn),
    mark("reached", "reached the channel", "c6", '^', Tone::Head),
    mark("tag", "tagged", "c5", 'T', Tone::Head),
    mark("green", "passed", "idle", '=', Tone::Ok),
    mark("other", "cancelled or skipped", "c-other", '-', Tone::Dim),
];

const fn mark(
    key: &'static str,
    name: &'static str,
    hue: &'static str,
    ch: char,
    tone: Tone,
) -> Mark {
    Mark {
        key,
        name,
        hue,
        ch,
        tone,
    }
}

/// One run, or several merged runs of one state, or one tag or reach (`a == b`), unix seconds.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Seg {
    pub a: i64,
    pub b: i64,
    /// One of `MARKS`' keys.
    pub key: &'static str,
    pub title: Shown,
    /// The web address it opens (`Link::href`): the run's record, or the app's page.
    pub link: String,
    /// How many runs it stands for: 1 unless runs merged into it.
    pub n: usize,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Lane {
    /// The workflow, `<app> tags`, `<app> builds` or the channel id a reach lane is for.
    pub label: Shown,
    /// `12 runs, 2 red`, or the channel a reach lane is for (`beta`).
    pub sub: Shown,
    pub segs: Vec<Seg>,
}

/// The tab's one read: the lanes of `project` over `[t0, t1]`, and the pickers' choices.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Flow {
    pub project: String,
    /// A `WINDOWS` name, or the day pair drawn (`2026-11-10..2026-11-15`).
    pub window: String,
    /// How many days back the runs ledger reaches (`builds::KEEP_DAYS`), the day pickers' floor.
    pub keep_days: i64,
    /// Why the window drawn is not the one asked (`the ledger keeps 30 days, drawn from
    /// 2026-10-22`); empty when it is.
    pub clipped: Shown,
    pub t0: i64,
    pub t1: i64,
    /// Every project with a run in the window or an app: the picker, sorted.
    pub projects: Vec<String>,
    pub windows: Vec<&'static str>,
    pub ci: Vec<Lane>,
    pub release: Vec<Lane>,
    /// Why the CI lanes are empty (`no CI runs in 7d`); empty when there are lanes.
    pub ci_empty: Shown,
    /// Why the Release lanes are empty: `no release joins` for a project no app and no run's
    /// release names (a Forgejo-only repo), else nothing in the window.
    pub release_empty: Shown,
    /// What the runs ledger and the releases snapshot could not read.
    pub errors: Vec<Shown>,
}

/// The window `name` names, else the default: (its name, its length).
pub fn window(name: &str) -> (&'static str, i64) {
    let name = name.trim();
    WINDOWS
        .iter()
        .find(|w| w.0 == name)
        .copied()
        .unwrap_or(WINDOWS[DEFAULT_WINDOW])
}

/// A `YYYY-MM-DD` day, or `from..to` (either order) days, as the local midnight that opens the
/// first and the one that closes the last: (from, to, t0, t1). None for anything else.
fn day_pair(ask: &str) -> Option<(String, String, i64, i64)> {
    let (a, b) = ask.split_once("..").unwrap_or((ask, ask));
    let day = |d: &str| chrono::NaiveDate::parse_from_str(d.trim(), "%Y-%m-%d").ok();
    // Ordered and named as dates, so `2026-9-5` is `2026-09-05`, not a string that sorts oddly.
    let (a, b) = (day(a)?, day(b)?);
    let (a, b) = (a.min(b), a.max(b));
    let (a, b) = (
        a.format("%Y-%m-%d").to_string(),
        b.format("%Y-%m-%d").to_string(),
    );
    let (t0, _) = crate::money::day_bounds(&a)?;
    let (_, t1) = crate::money::day_bounds(&b)?;
    Some((a, b, t0, t1))
}

/// Whether `ask` names a window: one of `WINDOWS` or a day pair.
pub fn is_window(ask: &str) -> bool {
    let ask = ask.trim();
    WINDOWS.iter().any(|w| w.0 == ask) || day_pair(ask).is_some()
}

/// The local day holding `t`, `2026-11-10`.
fn local_day(t: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(t, 0)
        .single()
        .map_or_else(String::new, |d| d.format("%Y-%m-%d").to_string())
}

/// What `ask` draws, ending no later than `now`: (its name, from, to, why it is not what was
/// asked). A named window ends `now`. A day pair runs from its first day's midnight to its last
/// day's end, clipped to the ledger (`KEEP_DAYS` back, no later than `now`) and saying so; a
/// pair wholly outside the ledger is the default window, saying so, not an empty chart.
fn frame(ask: &str, now: i64) -> (String, i64, i64, String) {
    let by_name = |name: &str| {
        let (n, secs) = window(name);
        (n.to_string(), now - secs, now)
    };
    let Some((from, to, t0, t1)) = day_pair(ask.trim()) else {
        let (n, a, b) = by_name(ask);
        return (n, a, b, String::new());
    };
    let floor = now - KEEP_DAYS * 86_400;
    let (a, b) = (t0.max(floor), t1.min(now));
    let name = if from == to {
        from.clone()
    } else {
        format!("{from}..{to}")
    };
    if b <= a {
        let (n, a, b) = by_name("");
        let why = format!(
            "{name} is outside the ledger's {KEEP_DAYS} days (from {}), showing {n}",
            local_day(floor)
        );
        return (n, a, b, why);
    }
    let mut notes = vec![];
    if a > t0 {
        notes.push(format!(
            "the ledger keeps {KEEP_DAYS} days, drawn from {}",
            local_day(a)
        ));
    }
    if to > local_day(now) {
        notes.push("drawn to now".to_string());
    }
    (name, a, b, notes.join(", "))
}

/// When a run ran, clipped to nothing: its start, and its start plus what it took (a running or
/// queued run's time so far).
fn span(r: &Run) -> (i64, i64) {
    (r.started, r.started + r.took.unwrap_or(0))
}

fn state_key(state: &str) -> &'static str {
    MARKS
        .iter()
        .map(|m| m.key)
        .find(|k| *k == state && !matches!(*k, "tag" | "reached"))
        .unwrap_or("other")
}

/// One run as a segment; `project` is `r.project()`, which the caller already worked out.
fn run_seg(r: &Run, project: &str, what: &str) -> Seg {
    let (a, b) = span(r);
    let took = r.took.map_or_else(String::new, |t| {
        format!(" {}", crate::run_detail::took_text(Some(t)))
    });
    Seg {
        a,
        b,
        key: state_key(&r.state),
        title: Shown::note(&format!("{what} {} {}{took}", r.state, dated(a))),
        link: Link::to(Kind::CiRun, format!("{project}/{}", r.id)).href(),
        n: 1,
    }
}

/// Runs of one state that touch within `tol` seconds become one segment, which opens the newest
/// of them. A tag or reach mark never merges: each names a different tag.
fn merge(mut segs: Vec<Seg>, tol: i64) -> Vec<Seg> {
    segs.sort_by_key(|s| (s.a, s.b));
    let mut out: Vec<Seg> = vec![];
    let mut last: Vec<(&'static str, usize)> = vec![];
    for s in segs {
        let runs = !matches!(s.key, "tag" | "reached");
        let at = last.iter().find(|(k, _)| *k == s.key).map(|x| x.1);
        match at.filter(|&i| runs && s.a <= out[i].b + tol) {
            Some(i) => {
                let m = &mut out[i];
                m.b = m.b.max(s.b);
                m.n += s.n;
                m.link = s.link;
                m.title = Shown::note(&format!(
                    "{} {} runs {} to {}",
                    m.n,
                    m.key,
                    dated(m.a),
                    dated(m.b)
                ));
            }
            None => {
                last.retain(|(k, _)| *k != s.key);
                last.push((s.key, out.len()));
                out.push(s);
            }
        }
    }
    out
}

/// `12 runs, 2 red`: what a run lane's segments stand for.
fn says(segs: &[Seg]) -> String {
    let n: usize = segs.iter().map(|s| s.n).sum();
    let red: usize = segs.iter().filter(|s| s.key == "red").map(|s| s.n).sum();
    let runs = if n == 1 { "run" } else { "runs" };
    if red > 0 {
        format!("{n} {runs}, {red} red")
    } else {
        format!("{n} {runs}")
    }
}

fn run_lane(label: String, segs: Vec<Seg>, tol: i64) -> Lane {
    Lane {
        sub: Shown::sub(&says(&segs)),
        segs: merge(segs, tol),
        label: Shown::name(&label),
    }
}

/// One lane a workflow: the `stages` the registry declares first, in that order, then the rest
/// in the order they first ran; past the cap the quietest of the rest are one lane.
fn ci_lanes(ci: BTreeMap<String, Vec<Seg>>, stages: &[String], tol: i64) -> Vec<Lane> {
    let stage = |wf: &str| stages.iter().position(|s| s == wf);
    let (mut by, mut more): (Vec<(String, Vec<Seg>)>, Vec<_>) =
        ci.into_iter().partition(|(wf, _)| stage(wf).is_some());
    by.sort_by_key(|(wf, _)| stage(wf));
    // A declared stage always has its lane; past the cap the quietest of the rest fold.
    more.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    let room = MAX_CI_LANES.saturating_sub(by.len());
    let rest: Vec<(String, Vec<Seg>)> = if more.len() > room {
        more.split_off(room.saturating_sub(1))
    } else {
        vec![]
    };
    let first = |segs: &[Seg]| segs.iter().map(|s| s.a).min();
    more.sort_by(|a, b| (first(&a.1), &a.0).cmp(&(first(&b.1), &b.0)));
    by.extend(more);
    let mut ci: Vec<Lane> = by
        .into_iter()
        .map(|(wf, segs)| run_lane(wf, segs, tol))
        .collect();
    if !rest.is_empty() {
        let n = rest.len();
        let segs: Vec<Seg> = rest.into_iter().flat_map(|x| x.1).collect();
        let mut lane = run_lane("other workflows".into(), segs, tol);
        lane.sub = Shown::sub(&format!("{n} workflows, {}", lane.sub.full()));
        ci.push(lane);
    }
    ci
}

/// One app's release lanes in `[t0, t1]`: its tags, its build runs (`built`), and one lane per
/// channel a tag reached; a lane with nothing in the window is left out.
fn app_lanes(
    name: &str,
    app: Option<&App>,
    built: Option<BTreeMap<String, Vec<Seg>>>,
    (t0, t1): (i64, i64),
    tol: i64,
) -> Vec<Lane> {
    let mut out = vec![];
    let page = Link::to(Kind::App, name.to_string()).href();
    let hist = app.map_or(&[][..], |a| &a.history[..]);
    let mark = |at: i64, key: &'static str, title: String| Seg {
        a: at,
        b: at,
        key,
        title: Shown::note(&title),
        link: page.clone(),
        n: 1,
    };
    let tags: Vec<Seg> = hist
        .iter()
        .filter_map(|s| Some((s, s.at.filter(|&at| at >= t0 && at <= t1)?)))
        .map(|(s, at)| mark(at, "tag", format!("{} tagged {}", s.tag, dated(at))))
        .collect();
    if !tags.is_empty() {
        let n = tags.len();
        out.push(Lane {
            label: Shown::name(&format!("{name} tags")),
            sub: Shown::sub(&format!("{n} {}", if n == 1 { "tag" } else { "tags" })),
            segs: merge(tags, tol),
        });
    }
    if let Some(by_tag) = built {
        // Builds of different tags never merge: each segment opens a build of one tag.
        let mut segs: Vec<Seg> = by_tag.into_values().flat_map(|s| merge(s, tol)).collect();
        segs.sort_by_key(|s| (s.a, s.b));
        out.push(Lane {
            label: Shown::name(&format!("{name} builds")),
            sub: Shown::sub(&says(&segs)),
            segs,
        });
    }
    for ch in app.map_or(&[][..], |a| &a.channels[..]) {
        let reached: Vec<Seg> = hist
            .iter()
            .flat_map(|s| s.reached.iter().map(move |x| (s, x)))
            .filter(|(_, x)| x.id == ch.id)
            .filter_map(|(s, x)| Some((s, x, x.at.filter(|&at| at >= t0 && at <= t1)?)))
            .map(|(s, x, at)| {
                let how = if x.kind == "pin" { " (pin)" } else { "" };
                mark(
                    at,
                    "reached",
                    format!("{} reached {} {}{how}", s.tag, ch.id, dated(at)),
                )
            })
            .collect();
        if !reached.is_empty() {
            out.push(Lane {
                label: Shown::name(&ch.id),
                sub: Shown::sub(&ch.channel),
                segs: merge(reached, tol),
            });
        }
    }
    out
}

/// The lanes of `project` over the `window` (a `WINDOWS` name; an unknown one is the default)
/// ending `now`, from one builds read (its rows joined to releases: `builds::read` with a join)
/// and one releases read. An empty `project` is the one with the most runs in the window, else
/// the first in the picker.
pub fn build(b: &Builds, rel: &Releases, project: &str, window_name: &str, now: i64) -> Flow {
    let (window, t0, t1, clipped) = frame(window_name, now);
    let tol = (t1 - t0) / MERGE_PARTS;
    // Each run with its project, worked out once: `canonical` takes the registry's lock.
    let runs: Vec<(&Run, String)> = b
        .rows
        .iter()
        .filter(|r| span(r).1 >= t0 && r.started <= t1)
        .map(|r| (r, r.project()))
        .collect();
    let mut busy: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, p) in &runs {
        *busy.entry(p).or_default() += 1;
    }
    let mut projects: Vec<String> = busy
        .keys()
        .map(|p| p.to_string())
        .chain(rel.apps.iter().map(App::owner))
        .collect();
    projects.sort();
    projects.dedup();
    let project = pick_project(project, &busy, &projects);
    let apps: Vec<&App> = rel.apps.iter().filter(|a| a.owner() == project).collect();
    let (ci, mut built) = sort_runs(&runs, &project, &apps);
    let stages = project_map::cached().map_or_else(Vec::new, |g| g.ci_stages(&project));
    let ci = ci_lanes(ci, &stages, tol);
    // Per app, the project's own first.
    let mut names: Vec<String> = apps.iter().map(|a| a.project.clone()).collect();
    names.extend(built.keys().cloned());
    names.sort_by(|a, b| (a != &project, a).cmp(&(b != &project, b)));
    names.dedup();
    let release: Vec<Lane> = names
        .iter()
        .flat_map(|name| {
            let app = apps.iter().copied().find(|a| &a.project == name);
            app_lanes(name, app, built.remove(name), (t0, t1), tol)
        })
        .collect();
    let (ci_empty, release_empty) =
        empty_notes(&window, ci.is_empty(), release.is_empty(), names.is_empty());
    Flow {
        project,
        window,
        keep_days: KEEP_DAYS,
        clipped: Shown::note(&clipped),
        t0,
        t1,
        projects,
        windows: WINDOWS.iter().map(|w| w.0).collect(),
        ci,
        release,
        ci_empty,
        release_empty,
        errors: merged_errors(b, rel),
    }
}

/// The project asked for, as its key; asked for none, the busiest in the window, else the first.
fn pick_project(asked: &str, busy: &BTreeMap<&str, usize>, projects: &[String]) -> String {
    match asked.trim() {
        "" => busy
            .iter()
            .max_by_key(|(p, n)| (**n, std::cmp::Reverse(**p)))
            .map(|(p, _)| p.to_string())
            .or_else(|| projects.first().cloned())
            .unwrap_or_default(),
        // Another spelling (`unity-playground`) is its key, so its stages and apps are found.
        p => project_map::canonical(p),
    }
}

/// App -> tag -> its build runs.
type Built = BTreeMap<String, BTreeMap<String, Vec<Seg>>>;

/// The project's runs as CI segments by timed workflow, and its apps' release runs as [`Built`].
fn sort_runs(
    runs: &[(&Run, String)],
    project: &str,
    apps: &[&App],
) -> (BTreeMap<String, Vec<Seg>>, Built) {
    let is_app = |name: &str| apps.iter().any(|a| a.project == name);
    let mut ci: BTreeMap<String, Vec<Seg>> = BTreeMap::new();
    let mut built = Built::new();
    for (r, rp) in runs {
        match &r.release {
            Some(x) if rp == project || is_app(&x.project) => {
                let what = format!("{} {}", x.tag, r.workflow);
                built
                    .entry(x.project.clone())
                    .or_default()
                    .entry(x.tag.clone())
                    .or_default()
                    .push(run_seg(r, rp, &what));
            }
            None if rp == project => {
                let wf = timed_as(&r.workflow, &r.path);
                let seg = run_seg(r, rp, &wf);
                ci.entry(wf).or_default().push(seg);
            }
            _ => {}
        }
    }
    (ci, built)
}

/// The notes an empty CI table and an empty release table show.
fn empty_notes(
    window: &str,
    ci_empty: bool,
    release_empty: bool,
    no_names: bool,
) -> (Shown, Shown) {
    let ci = if ci_empty {
        Shown::note(&format!("no CI runs in {window}"))
    } else {
        Shown::default()
    };
    let release = if !release_empty {
        Shown::default()
    } else if no_names {
        Shown::note("no release joins")
    } else {
        Shown::note(&format!("nothing tagged, built or deployed in {window}"))
    };
    (ci, release)
}

/// Both reads carry the queue's error when the queue would not read: say it once.
fn merged_errors(b: &Builds, rel: &Releases) -> Vec<Shown> {
    let mut errors = b.errors.clone();
    for e in &rel.errors {
        if !errors.contains(e) {
            errors.push(e.clone());
        }
    }
    errors
}

/// A lane as `width` cells over `[t0, t1]`: each cell the first `MARKS` key among the segments
/// that touch it, None where nothing ran. A mark or a short run still takes the cell it falls in.
pub fn cells(lane: &Lane, t0: i64, t1: i64, width: usize) -> Vec<Option<&'static str>> {
    let mut out: Vec<Option<&'static str>> = vec![None; width];
    if width == 0 || t1 <= t0 {
        return out;
    }
    let span = (t1 - t0) as f64;
    let cell = |t: i64| ((((t - t0) as f64) / span * width as f64) as usize).min(width - 1);
    let rank = |k: &str| MARKS.iter().position(|m| m.key == k).unwrap_or(MARKS.len());
    for s in &lane.segs {
        if s.b < t0 || s.a > t1 {
            continue;
        }
        for c in &mut out[cell(s.a.max(t0))..=cell(s.b.min(t1))] {
            if c.is_none_or(|k| rank(s.key) < rank(k)) {
                *c = Some(s.key);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release_graph::{Reached, RunRelease, Shipment};
    use crate::releases::Release;

    const NOW: i64 = 1_800_000_000;

    fn run(id: u64, repo: &str, workflow: &str, state: &str, ago: i64) -> Run {
        Run {
            forge: "github".into(),
            repo: repo.into(),
            id,
            workflow: workflow.into(),
            state: state.into(),
            started: NOW - ago,
            took: Some(120),
            ..Default::default()
        }
    }

    fn tagged(mut r: Run, app: &str, tag: &str) -> Run {
        r.release = Some(RunRelease {
            project: app.into(),
            tag: tag.into(),
        });
        r
    }

    fn game() -> App {
        App {
            project: "dodginballs".into(),
            repo: "Org/unity-core-playground".into(),
            channels: vec![
                Release {
                    id: "dodginballs-steam-development".into(),
                    channel: "alpha".into(),
                    ..Default::default()
                },
                Release {
                    id: "dodginballs-steam-default".into(),
                    channel: "prod".into(),
                    ..Default::default()
                },
            ],
            history: vec![Shipment {
                tag: "v0.5.0-dodginballs7".into(),
                at: Some(NOW - 7200),
                reached: vec![Reached {
                    id: "dodginballs-steam-development".into(),
                    channel: "alpha".into(),
                    at: Some(NOW - 3600),
                    kind: "deploy".into(),
                    run: None,
                }],
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn reads(rows: Vec<Run>, apps: Vec<App>) -> (Builds, Releases) {
        (
            Builds {
                rows,
                ..Default::default()
            },
            Releases {
                apps,
                ..Default::default()
            },
        )
    }

    fn labels(l: &[Lane]) -> Vec<&str> {
        l.iter().map(|x| x.label.full()).collect()
    }

    #[test]
    fn a_run_with_no_tag_lands_in_ci_only_and_a_tagged_one_in_release_only() {
        let repo = "Org/unity-core-playground";
        let (b, r) = reads(
            vec![
                run(1, repo, "Checks", "green", 600),
                run(3, repo, "Started after now", "green", -600),
                tagged(
                    run(
                        2,
                        repo,
                        "Release builds of v0.5.0-dodginballs7",
                        "green",
                        5000,
                    ),
                    "dodginballs",
                    "v0.5.0-dodginballs7",
                ),
            ],
            vec![game()],
        );
        let f = build(&b, &r, "unity-core-playground", "7d", NOW);
        assert_eq!(labels(&f.ci), ["Checks"], "a run started after now is out");
        assert_eq!(
            f.ci[0].segs[0].link,
            "#infra/runs/unity-core-playground%2F1"
        );
        assert_eq!(
            labels(&f.release),
            [
                "dodginballs tags",
                "dodginballs builds",
                "dodginballs-steam-development"
            ],
            "the game is the repo's; a channel nothing reached has no lane"
        );
        assert!(f
            .release
            .iter()
            .all(|l| l.segs.iter().all(|s| !s.link.ends_with("%2F1"))));
        let dev = &f.release[2];
        assert_eq!((dev.sub.full(), dev.segs[0].key), ("alpha", "reached"));
        assert_eq!(dev.segs[0].link, "#releases/apps/dodginballs");
        assert!(f.ci_empty.is_empty() && f.release_empty.is_empty());
    }

    #[test]
    fn a_project_with_nothing_in_the_window_says_so_and_one_with_no_app_says_no_release_joins() {
        let (b, r) = reads(
            vec![run(1, "Org/home-config", "deploy", "red", 3 * 86_400)],
            vec![game()],
        );
        // Three days back is outside 24h and inside 7d.
        let day = build(&b, &r, "home-config", "24h", NOW);
        assert_eq!(day.ci_empty, "no CI runs in 24h");
        assert_eq!(day.release_empty, "no release joins");
        let week = build(&b, &r, "home-config", "7d", NOW);
        assert_eq!(labels(&week.ci), ["deploy"]);
        assert_eq!(week.ci[0].sub, "1 run, 1 red");
        // The game's tag is two hours old: a day shows it, an unknown window is the week.
        let none = build(&b, &r, "trader", "bogus", NOW);
        assert_eq!(none.window, "7d");
        assert_eq!(none.ci_empty, "no CI runs in 7d");
        assert_eq!(none.release_empty, "no release joins");
        assert!(none.ci.is_empty() && none.release.is_empty());
        let mut old = game();
        old.history[0].at = Some(NOW - 9 * 86_400);
        old.history[0].reached[0].at = Some(NOW - 8 * 86_400);
        let (b, r) = reads(vec![], vec![old]);
        let f = build(&b, &r, "unity-core-playground", "7d", NOW);
        assert_eq!(f.release_empty, "nothing tagged, built or deployed in 7d");
    }

    /// The local day `n` days before the one holding `NOW`.
    fn day_before(n: i64) -> String {
        local_day(NOW - n * 86_400)
    }

    #[test]
    fn thirty_days_is_a_window_and_a_run_of_the_ledgers_oldest_week_shows_in_it_only() {
        let (b, r) = reads(
            vec![run(1, "Org/app", "Checks", "green", 20 * 86_400)],
            vec![],
        );
        let wk = build(&b, &r, "app", "7d", NOW);
        assert_eq!(wk.ci_empty, "no CI runs in 7d");
        let mo = build(&b, &r, "app", "30d", NOW);
        assert_eq!(
            (mo.window.as_str(), mo.t0, mo.t1, labels(&mo.ci)),
            ("30d", NOW - 30 * 86_400, NOW, vec!["Checks"])
        );
        assert!(mo.clipped.is_empty());
    }

    #[test]
    fn a_day_pair_draws_those_days_whole_and_an_old_run_outside_it_is_out() {
        let (from, to) = (day_before(12), day_before(10));
        let (b, r) = reads(
            vec![
                run(1, "Org/app", "Checks", "green", 11 * 86_400),
                run(2, "Org/app", "Checks", "red", 2 * 86_400),
            ],
            vec![],
        );
        let f = build(&b, &r, "app", &format!("{from}..{to}"), NOW);
        assert_eq!(f.window, format!("{from}..{to}"));
        assert_eq!(f.t0, crate::money::day_bounds(&from).unwrap().0);
        assert_eq!(f.t1, crate::money::day_bounds(&to).unwrap().1);
        assert!(f.clipped.is_empty(), "{}", f.clipped);
        assert_eq!(f.ci[0].sub, "1 run", "only the run inside the days");
        // The pair is the same either way round; one day is one day.
        let back = build(&b, &r, "app", &format!("{to}..{from}"), NOW);
        assert_eq!((back.t0, back.t1), (f.t0, f.t1));
        let one = build(&b, &r, "app", &from, NOW);
        assert_eq!(one.window, from);
        assert_eq!((one.t0, one.t1), crate::money::day_bounds(&from).unwrap());
    }

    #[test]
    fn a_pair_older_than_the_ledger_is_clipped_and_says_so_and_one_wholly_outside_is_the_default() {
        let floor = NOW - KEEP_DAYS * 86_400;
        let (b, r) = reads(vec![], vec![]);
        let f = build(
            &b,
            &r,
            "app",
            &format!("2000-01-01..{}", day_before(5)),
            NOW,
        );
        assert_eq!(f.t0, floor, "drawn from the ledger's floor");
        assert!(
            f.clipped
                .full()
                .starts_with("the ledger keeps 30 days, drawn from "),
            "{}",
            f.clipped
        );
        assert!(f.window.starts_with("2000-01-01.."), "{}", f.window);
        let out = build(&b, &r, "app", "2000-01-01..2000-01-05", NOW);
        assert_eq!(out.window, "7d");
        assert_eq!((out.t0, out.t1), (NOW - 7 * 86_400, NOW));
        assert!(
            out.clipped
                .full()
                .starts_with("2000-01-01..2000-01-05 is outside the ledger's 30 days"),
            "{}",
            out.clipped
        );
        // A pair ending after today is drawn to now and says so; one ending today does not.
        let fut = build(
            &b,
            &r,
            "app",
            &format!("{}..2999-01-01", day_before(2)),
            NOW,
        );
        assert_eq!(fut.t1, NOW);
        assert_eq!(fut.clipped, "drawn to now");
        let today = build(
            &b,
            &r,
            "app",
            &format!("{}..{}", day_before(2), local_day(NOW)),
            NOW,
        );
        assert_eq!((today.t1, today.clipped.full()), (NOW, ""));
    }

    #[test]
    fn an_unpadded_day_is_the_same_day_ordered_and_named_as_a_date() {
        let (b, r) = reads(vec![], vec![]);
        let from = day_before(20);
        let f = build(&b, &r, "app", &format!("{}..{from}", day_before(10)), NOW);
        assert_eq!(f.window, format!("{from}..{}", day_before(10)));
        assert_eq!(day_pair("2026-10-01..2026-9-5").unwrap().0, "2026-09-05");
        assert_eq!(day_pair("2026-10-01..2026-9-5").unwrap().1, "2026-10-01");
    }

    #[test]
    fn what_names_a_window_is_a_name_or_a_valid_day_pair_and_nothing_else() {
        for yes in ["24h", "30d", " 7d ", "2026-11-10", "2026-11-10..2026-11-12"] {
            assert!(is_window(yes), "{yes}");
        }
        for no in ["", "trader", "2026-13-01", "2026-11-10..x", "90d"] {
            assert!(!is_window(no), "{no}");
        }
    }

    #[test]
    fn the_picker_holds_every_project_and_opens_on_the_busiest() {
        let ucp = "Org/unity-core-playground";
        let (b, r) = reads(
            vec![
                run(1, "Org/home-config", "deploy", "green", 60),
                run(2, "Org/old", "x", "green", 30 * 86_400),
                run(3, ucp, "Checks", "green", 60),
                run(4, ucp, "Checks", "green", 600),
            ],
            vec![game()],
        );
        let f = build(&b, &r, "", "", NOW);
        assert_eq!(
            (f.project.as_str(), f.window.as_str()),
            ("unity-core-playground", "7d")
        );
        assert_eq!(f.projects, ["home-config", "unity-core-playground"]);
        assert_eq!(f.windows, ["24h", "7d", "30d"]);
        let (b, r) = reads(vec![], vec![game()]);
        assert_eq!(
            build(&b, &r, " ", "24h", NOW).project,
            "unity-core-playground",
            "no runs: the first app's project"
        );
    }

    #[test]
    fn runs_of_one_state_that_touch_merge_and_open_the_newest() {
        let repo = "Org/app";
        let mut rows: Vec<Run> = (0..5)
            .map(|i| run(i, repo, "Checks", "green", 10_000 - i as i64 * 100))
            .collect();
        rows.push(run(9, repo, "Checks", "red", 9_800));
        rows.push(run(10, repo, "Checks", "green", 2_000));
        let (b, r) = reads(rows, vec![]);
        let f = build(&b, &r, "app", "24h", NOW);
        let segs = &f.ci[0].segs;
        let keys: Vec<(&str, usize)> = segs.iter().map(|s| (s.key, s.n)).collect();
        assert_eq!(keys, [("green", 5), ("red", 1), ("green", 1)]);
        assert_eq!(segs[0].link, "#infra/runs/app%2F4");
        assert!(segs[0].title.text().starts_with("5 green runs"));
        assert_eq!(f.ci[0].sub, "7 runs, 1 red");
    }

    #[test]
    fn builds_of_two_tags_that_touch_stay_apart_and_one_tags_merge() {
        let repo = "Org/unity-core-playground";
        let b =
            |id, tag: &str, ago| tagged(run(id, repo, "Release", "green", ago), "dodginballs", tag);
        let (b, r) = reads(
            vec![b(1, "v1", 5_000), b(2, "v1", 4_900), b(3, "v2", 4_800)],
            vec![game()],
        );
        let f = build(&b, &r, "unity-core-playground", "7d", NOW);
        let lane = f
            .release
            .iter()
            .find(|l| l.label == "dodginballs builds")
            .unwrap();
        let got: Vec<(usize, &str)> = lane.segs.iter().map(|s| (s.n, s.link.as_str())).collect();
        assert_eq!(
            got,
            [
                (2, "#infra/runs/unity-core-playground%2F2"),
                (1, "#infra/runs/unity-core-playground%2F3")
            ]
        );
        assert_eq!(lane.sub, "3 runs");
    }

    #[test]
    fn ci_lanes_follow_the_declared_stages_then_the_order_the_rest_first_ran() {
        let repo = "Org/app";
        let rows = [
            run(1, repo, "Shots", "green", 900),
            run(2, repo, "Tests (all)", "green", 100),
            run(3, repo, "Drop closed gates", "green", 800),
            run(4, repo, "Checks", "green", 50),
            run(5, repo, "Tests (affected)", "red", 300),
            run(6, repo, "Checks", "red", 950),
        ];
        let mut ci: BTreeMap<String, Vec<Seg>> = BTreeMap::new();
        for r in &rows {
            ci.entry(r.workflow.clone())
                .or_default()
                .push(run_seg(r, "app", &r.workflow));
        }
        let stages: Vec<String> = [
            "Checks",
            "Tests (affected)",
            "Tests (all)",
            "Release builds",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            labels(&ci_lanes(ci.clone(), &stages, 1)),
            [
                "Checks",
                "Tests (affected)",
                "Tests (all)",
                "Shots",
                "Drop closed gates"
            ]
        );
        // negative control: a repo that declares none draws every lane in the order it first ran.
        assert_eq!(
            labels(&ci_lanes(ci, &[], 1)),
            [
                "Checks",
                "Shots",
                "Drop closed gates",
                "Tests (affected)",
                "Tests (all)"
            ]
        );
    }

    #[test]
    fn past_the_cap_the_quietest_workflows_are_one_lane() {
        let rows: Vec<Run> = (0..MAX_CI_LANES as u64 + 3)
            .flat_map(|w| {
                // The quietest ran first, so first-seen order is not busiest-first.
                let ago = 1000 - w as i64 * 10;
                (0..=w)
                    .map(move |i| run(w * 100 + i, "Org/app", &format!("wf{w:02}"), "green", ago))
            })
            .collect();
        let (b, r) = reads(rows.clone(), vec![]);
        let f = build(&b, &r, "app", "24h", NOW);
        assert_eq!(f.ci.len(), MAX_CI_LANES);
        assert_eq!(
            labels(&f.ci[..MAX_CI_LANES - 1]),
            ["wf04", "wf05", "wf06", "wf07", "wf08", "wf09", "wf10", "wf11", "wf12"],
            "the busiest kept, in the order they first ran"
        );
        let other = f.ci.last().unwrap();
        assert_eq!(other.label, "other workflows");
        assert!(
            other.sub.full().starts_with("4 workflows, 10 runs"),
            "{}",
            other.sub
        );
        // A declared stage keeps its lane however quiet it is, and leads.
        let mut ci: BTreeMap<String, Vec<Seg>> = BTreeMap::new();
        for r in &rows {
            ci.entry(r.workflow.clone())
                .or_default()
                .push(run_seg(r, "app", &r.workflow));
        }
        let staged = ci_lanes(ci.clone(), &["wf00".to_string()], 1);
        assert_eq!(staged.len(), MAX_CI_LANES);
        assert_eq!(labels(&staged[..2]), ["wf00", "wf05"]);
        assert!(staged[MAX_CI_LANES - 1]
            .sub
            .full()
            .starts_with("4 workflows, 14 runs"));
        // Declared past the cap, every stage keeps its lane and the rest are the one `other`.
        let many: Vec<String> = (0..MAX_CI_LANES).map(|w| format!("wf{w:02}")).collect();
        let over = ci_lanes(ci, &many, 1);
        assert_eq!(over.len(), MAX_CI_LANES + 1);
        assert_eq!(over[0].label, "wf00");
        assert!(over[MAX_CI_LANES]
            .sub
            .full()
            .starts_with("3 workflows, 36 runs"));
        // Workflow names pool as Run times does: one run id or tag per name is one lane.
        let (b, r) = reads(
            vec![
                run(1, "Org/app", "Tests (delta of 42)", "green", 60),
                run(2, "Org/app", "Tests (delta of 43)", "red", 60),
            ],
            vec![],
        );
        assert_eq!(
            labels(&build(&b, &r, "app", "24h", NOW).ci),
            ["Tests (delta)"]
        );
    }

    #[test]
    fn a_cell_shows_the_worst_key_that_touches_it() {
        let seg = |a: i64, b: i64, key| Seg {
            a,
            b,
            key,
            n: 1,
            ..Default::default()
        };
        let lane = Lane {
            segs: vec![
                seg(0, 40, "green"),
                seg(20, 24, "red"),
                seg(99, 99, "tag"),
                seg(-50, -10, "red"),
            ],
            ..Default::default()
        };
        assert_eq!(
            cells(&lane, 0, 100, 4),
            [Some("red"), Some("green"), None, Some("tag")]
        );
        assert_eq!(cells(&lane, 0, 100, 0), Vec::<Option<&str>>::new());
    }
}
