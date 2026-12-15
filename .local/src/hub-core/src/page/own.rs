//! The page's own CLI reads (`read_with` joins them), side by side on a runner that allows it.

use serde_json::Value;

use super::{next_on, stage_json, Criteria, StageOut, SystemsOut};
use crate::session_actions::Runner;

/// The page's own CLI reads, none waiting on another's answer (`read_with` joins them).
pub(super) struct Own {
    pub(super) criteria: Result<Vec<Criteria>, String>,
    pub(super) roadmap: Result<Value, String>,
    pub(super) ladder: Result<Vec<String>, String>,
    /// The next stage and its check, when the ladder names one after `stage`.
    pub(super) next: Option<(String, Result<StageOut, String>)>,
    pub(super) releases: OwnReleases,
    pub(super) sprints: Result<Vec<crate::project_sprints::Past>, String>,
    pub(super) space: Result<crate::space::Space, String>,
}

/// The release-state read, the project's channels in it and the timeline over them.
pub(super) struct OwnReleases {
    pub(super) rel: crate::releases::Releases,
    pub(super) channels: Vec<crate::releases::Release>,
    pub(super) timeline: (Option<crate::timeline::Timeline>, Vec<String>),
}

/// The page's own reads. On a runner that runs on two threads (`Runner::shared`, agent-web's)
/// they run side by side: one after the other they summed to 4 s on the lease holder at load 8,
/// and past 20 s under load (ar-7993). Each group is one read, or two where the second needs the
/// first's answer (the ladder then the next stage's check, release-state then the timeline).
pub(super) fn own_reads(runner: &dyn Runner, name: &str, stage: &str, now: i64) -> Own {
    let Some(r) = runner.shared() else {
        let ladder = ladder_read(runner);
        return Own {
            criteria: criteria_read(runner, name),
            roadmap: roadmap_read(runner, name),
            next: next_read(runner, name, stage, &ladder),
            ladder,
            releases: releases_read(runner, name, now),
            sprints: crate::project_sprints::past(runner, name),
            space: crate::space::read(runner, name),
        };
    };
    std::thread::scope(|s| {
        let criteria = s.spawn(|| criteria_read(r, name));
        let roadmap = s.spawn(|| roadmap_read(r, name));
        let ladder = s.spawn(|| {
            let ladder = ladder_read(r);
            let next = next_read(r, name, stage, &ladder);
            (ladder, next)
        });
        let releases = s.spawn(|| releases_read(r, name, now));
        let sprints = s.spawn(|| crate::project_sprints::past(r, name));
        let space = crate::space::read(r, name);
        let (ladder, next) = joined(ladder);
        Own {
            criteria: joined(criteria),
            roadmap: joined(roadmap),
            ladder,
            next,
            releases: joined(releases),
            sprints: joined(sprints),
            space,
        }
    })
}

/// A side read's answer; one that panicked panics here, as it would have read in line.
fn joined<T>(h: std::thread::ScopedJoinHandle<'_, T>) -> T {
    h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn criteria_read(runner: &dyn Runner, name: &str) -> Result<Vec<Criteria>, String> {
    stage_json::<SystemsOut>(
        runner,
        &["project-stage-check", name, "--systems", "--json"],
    )
    .map(|o| o.systems)
}

fn roadmap_read(runner: &dyn Runner, name: &str) -> Result<Value, String> {
    let argv = ["notes", "projects", "--roadmap", name, "--json"].map(String::from);
    let out = runner
        .run(&argv)
        .map_err(|e| format!("notes projects --roadmap: {e}"))?;
    serde_json::from_str(&out).map_err(|e| format!("notes projects --roadmap --json: {e}"))
}

fn ladder_read(runner: &dyn Runner) -> Result<Vec<String>, String> {
    let out = runner.run(&["notes", "projects", "--stages"].map(String::from))?;
    Ok(out
        .lines()
        .next()
        .unwrap_or("")
        .split_whitespace()
        .map(String::from)
        .collect())
}

/// The check of the stage after `stage` on the ladder, when it names one.
fn next_read(
    runner: &dyn Runner,
    name: &str,
    stage: &str,
    ladder: &Result<Vec<String>, String>,
) -> Option<(String, Result<StageOut, String>)> {
    let next = next_on(ladder.as_ref().ok()?, stage)?;
    let read = stage_json::<StageOut>(
        runner,
        &["project-stage-check", name, "--stage", &next, "--json"],
    );
    Some((next, read))
}

fn releases_read(runner: &dyn Runner, name: &str, now: i64) -> OwnReleases {
    let mut rel = crate::releases::read(runner, &[]);
    rel.errors
        .retain(|e| !crate::releases::unrefreshed(e.full()));
    let channels: Vec<_> = rel
        .rows
        .iter()
        .filter(|r| r.project == name)
        .cloned()
        .collect();
    let timeline = crate::timeline::read(runner, name, channels.clone(), now);
    OwnReleases {
        rel,
        channels,
        timeline,
    }
}
