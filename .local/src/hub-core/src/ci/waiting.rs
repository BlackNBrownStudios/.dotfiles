//! What waits and how fast it drains: GitHub's runs, the queue's drain at the last hour's pace, and the
//! runs with jobs waiting.

use super::*;

/// Waiting runs the glance lists, oldest first; the rest are a count (`Glance::waiting_more`).
pub(super) const WAIT_RUNS: usize = 8;

/// A window an hour long, in seconds: `done_1h` is jobs per this.
const HOUR_SECS: f64 = 3600.0;

/// Workflow runs on GitHub, the exporter's own count over every repo (`github_actions_runs`), so
/// it holds past the job lists' reach.
#[derive(Serialize, Default, Clone, Copy, Debug, PartialEq)]
pub struct Runs {
    pub running: u32,
    pub waiting: u32,
}

/// When the queue drains: each pool's jobs waiting over the jobs it finished in the last hour, the
/// longest of them. `secs` is None when a pool with a queue finished nothing in the hour, and `why` says so,
/// never a guess.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct Drain {
    pub secs: Option<i64>,
    /// Jobs per hour the pool that drains last finished in the last hour (all queued pools when none has a pace).
    pub per_hour: u32,
    /// The pool that drains last, whose pace `per_hour` is; empty when no pool has a pace.
    pub pool: String,
    pub why: Option<Shown>,
}

/// One run with jobs waiting, as the waiting series name it: its PR or branch, its title, the jobs
/// of it waiting and running now, and how long its oldest job has waited.
#[derive(Serialize, Default, Clone, Debug, PartialEq)]
pub struct WaitRun {
    pub repo: String,
    pub pr: String,
    pub branch: String,
    pub title: crate::display::Shown,
    /// Jobs of the run waiting for a runner.
    pub jobs: u32,
    /// Jobs of the same PR running now.
    pub running: u32,
    pub wait: i64,
}

/// GitHub's runs running and waiting, summed over repos (`github_actions_runs`).
pub(super) fn runs(infra: &Infra) -> Option<Runs> {
    let rows = infra.get("runs");
    if rows.is_empty() {
        return None;
    }
    let of = |status: &str| {
        rows.iter()
            .filter(|s| s.label("status") == status)
            .filter_map(|s| s.value)
            .sum::<f64>() as u32
    };
    Some(Runs {
        running: of("in_progress"),
        waiting: of("queued"),
    })
}

/// When the queue drains: each kind's waiting jobs over what it finished in the last hour, the
/// longest of them, since the kinds drain side by side. A kind with a queue and no job finished
/// in the hour has no pace, so the whole answer says so rather than leave it out. A pool switched
/// off (`Pool::off`) never drains, so it is left out.
pub(super) fn drain(infra: &Infra) -> Option<Drain> {
    let queued: Vec<&crate::machines::Pool> = infra
        .pools
        .iter()
        .filter(|p| p.waiting.is_some_and(|w| w > 0.0) && !p.off())
        .collect();
    if queued.is_empty() {
        return None;
    }
    let per_hour = queued.iter().filter_map(|p| p.done_1h).sum::<f64>() as u32;
    let named = |pace: fn(Option<f64>) -> bool| -> Vec<&str> {
        queued
            .iter()
            .filter(|p| pace(p.done_1h))
            .map(|p| p.pool.as_str())
            .collect()
    };
    let (unread, none) = (
        named(|d| d.is_none()),
        named(|d| d.is_some_and(|d| d <= 0.0)),
    );
    if !unread.is_empty() || !none.is_empty() {
        let mut why = vec![];
        if !unread.is_empty() {
            why.push(format!("1h rate unread for {}", unread.join(", ")));
        }
        if !none.is_empty() {
            why.push(format!("no {} job done in 1h", none.join(", ")));
        }
        return Some(Drain {
            secs: None,
            per_hour,
            pool: String::new(),
            why: Some(Shown::note(&why.join("; "))),
        });
    }
    // The pool that drains last sets the ETA, and its pace is the rate shown beside it.
    let (secs, per_hour, pool) = queued
        .iter()
        .filter_map(|p| {
            Some((
                p.waiting? / p.done_1h? * HOUR_SECS,
                p.done_1h?,
                p.pool.as_str(),
            ))
        })
        .fold((0.0, 0.0, ""), |a, b| if b.0 > a.0 { b } else { a });
    Some(Drain {
        secs: Some(secs as i64),
        per_hour: per_hour as u32,
        pool: pool.into(),
        why: None,
    })
}

/// The runs with jobs waiting, oldest first, each with its jobs waiting and the jobs of its PR
/// running, the first `WAIT_RUNS` and the count of the rest. A stuck run is RED NOW's, as in
/// `queue`.
pub(super) fn waiting_runs(infra: &Infra, running: &[Slot]) -> (Vec<WaitRun>, u32) {
    let mut by: BTreeMap<String, WaitRun> = BTreeMap::new();
    for s in infra
        .get("waiting")
        .iter()
        .filter(|s| s.label("stuck") != "true")
    {
        let wait = s.value.map_or(0, |v| v as i64);
        let r = by.entry(run_of(s)).or_insert_with(|| WaitRun {
            repo: s.label("repo").into(),
            pr: s.label("pr").into(),
            branch: s.label("branch").into(),
            title: Shown::title(s.label("title")),
            ..Default::default()
        });
        r.jobs += 1;
        r.wait = r.wait.max(wait);
    }
    let mut out: Vec<WaitRun> = by.into_values().collect();
    for r in &mut out {
        r.running = running
            .iter()
            .filter(|j| {
                j.repo == r.repo
                    && if r.pr.is_empty() {
                        j.pr.is_empty() && !r.branch.is_empty() && j.branch == r.branch
                    } else {
                        j.pr == r.pr
                    }
            })
            .count() as u32;
    }
    out.sort_by(|a, b| {
        b.wait
            .cmp(&a.wait)
            .then_with(|| a.repo.cmp(&b.repo))
            .then_with(|| a.pr.cmp(&b.pr))
    });
    let more = out.len().saturating_sub(WAIT_RUNS) as u32;
    out.truncate(WAIT_RUNS);
    (out, more)
}
