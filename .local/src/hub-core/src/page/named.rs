//! The page for a project named alone (`hub projects --page`, agent-web): its stage from
//! `notes projects --stage`, read before the page's own reads, and its stats row, where a caller
//! needs one, read beside them.

use super::{joined, read, read_with, Page};
use crate::epics::{self, Chain};
use crate::session_actions::Runner;

/// The page for a name alone, as `hub projects --page` reads it: its stage from
/// `notes projects --stage`. A name no lab project has is an error, never an empty page.
pub fn named(runner: &(dyn Runner + Sync), name: &str, now: i64) -> Result<Page, String> {
    Ok(read(runner, name, &stage_of(runner, name)?, now))
}

/// The stats row of `name` and its page. The stage is a 2 ms read, so the page's own reads start
/// at once; the stats read (about 1 s) and the chain run beside them, never before (ar-9941).
pub(super) fn staged(
    runner: &(dyn Runner + Sync),
    name: &str,
    now: i64,
) -> Result<(crate::projects::Stats, Page), String> {
    let stage = stage_of(runner, name)?;
    std::thread::scope(|s| {
        let chain = s.spawn(|| epics::chain(runner, name));
        let (stats, p) = with_stats(runner, name, &stage, now, move || joined(chain));
        Ok((stats?, p))
    })
}

/// As `named`, with the chain from `chain` (see `read_with`), as agent-web reads it: the stats
/// row, read beside the page, links each past sprint to its page.
pub fn named_with(
    runner: &dyn Runner,
    name: &str,
    now: i64,
    chain: impl FnOnce() -> Result<Chain, String>,
) -> Result<Page, String> {
    let stage = stage_of(runner, name)?;
    let (s, mut p) = with_stats(runner, name, &stage, now, chain);
    let s = s?;
    for w in &mut p.sprint_past {
        w.link = Some(crate::sprint_page::link(
            &s.profile,
            name,
            &w.window.version,
        ));
    }
    Ok(p)
}

/// The page at `stage` and the stats row of `name`, read side by side on a runner that runs on
/// two threads, else one after the other.
fn with_stats(
    runner: &dyn Runner,
    name: &str,
    stage: &str,
    now: i64,
    chain: impl FnOnce() -> Result<Chain, String>,
) -> (Result<crate::projects::Stats, String>, Page) {
    let Some(r) = runner.shared() else {
        let p = read_with(runner, name, stage, now, chain);
        return (stats_of(runner, name), p);
    };
    std::thread::scope(|s| {
        let stats = s.spawn(|| stats_of(r, name));
        let p = read_with(runner, name, stage, now, chain);
        let stats = stats
            .join()
            .unwrap_or_else(|_| Err("notes projects --stats: the read panicked".into()));
        (stats, p)
    })
}

/// The stage `name` declares (`notes projects --stage NAME`), empty when it declares none; a
/// name no lab project has is an error.
fn stage_of(runner: &dyn Runner, name: &str) -> Result<String, String> {
    if !crate::projects::safe_name(name) {
        return Err(format!("refusing project name {name:?}"));
    }
    let argv = ["notes", "projects", "--stage", name].map(String::from);
    runner
        .run(&argv)
        .map(|o| o.trim().to_string())
        .map_err(|e| format!("notes projects --stage {name}: {e}"))
}

/// The `notes projects --stats --json` row of `name`; a name no lab project has is an error.
fn stats_of(runner: &dyn Runner, name: &str) -> Result<crate::projects::Stats, String> {
    crate::projects::stats(runner)?
        .into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("notes projects lists no project {name}"))
}
