//! What agent-web reads at start, so the first visitor after a restart is answered from memory.

use super::*;
use crate::cache::Keep;

/// The caches a restart loads from disk (`cache/kept.rs`), so the first visitor after a
/// landing is answered from memory: each read a tab waits on cold, whose value writes and reads
/// back the same. One left out holds what does not (a live process list, bytes, a verdict) or
/// reads cold in well under a second.
pub(crate) fn kept(s: &AppState) -> Vec<&dyn Keep> {
    let [list, stats, ever] = s.queue.keep();
    vec![
        &s.home,
        list,
        stats,
        ever,
        s.alerts.keep(),
        s.schedules.keep(),
        s.session_table.keep(),
        &projects::GATHERED,
        &departments::READ,
        &board::KEPT,
        &board::STATS,
        &queue::CANDIDATES,
        s.inbox.keep(),
        &costs::LAST,
        &agent_lanes::LANES,
        &settings::LAST,
        &settings::PROJECTS,
        &settings::APPS,
        &epics::LAST,
        &stages::READ,
        s.jobs.keep(),
        &builds::READ,
        s.fleet.keep(),
        s.briefing.keep(),
    ]
}

/// Load every `kept` cache from `kept::dir()`, and write each there as its reads land.
pub fn keep_across_restarts(s: &AppState) {
    let dir = cache::kept_dir();
    for c in kept(s) {
        c.keep_in(&dir);
    }
}

/// How long start waits for the sidebar's first read before it binds anyway, so a hung `tmux` or
/// `agent-queue` cannot keep the page down. The listener is not bound meanwhile: the usual read is
/// 4 to 6 s, so this stays short.
pub(crate) const SIDEBAR_MAX: Duration = Duration::from_secs(8);

/// Read the sidebar (`/api/agents`: the sessions and the queue items joined to them) before the
/// listener binds, since every page draws it first and the first visitor after a restart (agent-web
/// restarts on each landing) waited 4 to 6 s for it. The read runs as its own task, so past `max`
/// the listener binds and the read goes on behind the first request. True when it finished in time
/// (a failed read finishes too: the first request then reads again).
pub(crate) async fn sidebar(s: &Shared, max: Duration) -> bool {
    let s = s.clone();
    let read = tokio::spawn(async move {
        let _ = tokio::join!(s.live.get((), Live::read), s.queue.active());
    });
    bounded("sidebar", max, read).await
}

/// `read` finished within `max`; logs when it did not, and the read goes on behind.
async fn bounded<T>(name: &str, max: Duration, read: impl std::future::Future<Output = T>) -> bool {
    let done = tokio::time::timeout(max, read).await.is_ok();
    if !done {
        eprintln!("agent-web: {name} not warm after {max:?}; going on without it");
    }
    done
}

/// How long the warm waits on one read before it starts the next, the slow one going on behind
/// it, so a hung CLI cannot keep every read after it cold. The slowest it has had, the Stack
/// tab's (`fleet-bench rules`, the tab gone 2026-12-18), took 34 s on razer on 2026-12-07.
const STEP_MAX: Duration = Duration::from_secs(60);

/// One warm read as its own task, waited on at most `STEP_MAX`; `read` uses its own clone of `s`.
/// It runs `cache::kept_only`, so a kept read is answered as it is and left for a page to refresh.
macro_rules! step {
    ($s:ident, $name:literal, $read:expr) => {{
        #[allow(unused_variables)]
        let $s = $s.clone();
        let read = tokio::spawn(crate::cache::kept_only(async move {
            let _ = $read.await;
        }));
        bounded($name, STEP_MAX, read).await;
    }};
}

/// Read once at start what the first pages draw (Home and its briefing, the Overview's cards; the sidebar is
/// `sidebar`, before the bind) and every kept read a tab blocks on when cold, so the first
/// visitor after a restart is answered from memory. A read loaded from the stop (`kept`) is not
/// read again here, however old: the page that shows it refreshes it, as it would with no
/// restart. Only one past its cache's `never_older_than` (Home's parts) is read again. Which caches it fills, and why each other one may wait for its first open, is the
/// test `every_cache_is_warmed_or_says_why_it_reads_on_open`.
///
/// One read at a time, Home's first: several of these run `fleet-bench`, whose readers each take
/// hundreds of MB to 1.7 GB, so started together they summed past 5 GB in agent-web's cgroup and
/// the OOM killer took razer's agent-web on every restart (2026-12-06). A read past `STEP_MAX` goes on
/// behind the next one, so a hung CLI holds up no other. A tab opened before its turn
/// reads cold, as it would with no warm at all.
pub(crate) async fn rest(s: Shared) {
    step!(
        s,
        "watch",
        s.watch.get_if((), read_watch, |(_, keep)| *keep)
    );
    step!(s, "queue", s.queue.recent());
    step!(s, "home", home_read(&s));
    step!(s, "cards", cards::read(&s));
    step!(s, "briefing", s.briefing.get(home_inputs(s.clone())));
    step!(s, "judge-eval", s.fleet.judge_eval());
    step!(s, "shepherd-stats", s.shepherd.stats());
    step!(s, "queue-ever", s.queue.ever());
    step!(s, "outbox-steps", s.steps.steps());
    step!(
        s,
        "intake",
        s.intake.gathered(hub_core::intake_trace::DAYS_DEFAULT)
    );
    step!(s, "inbox", s.inbox.gathered());
    step!(s, "feed", feed::kept(&s, None));
    // Flow's review and active stages wait on it when cold: the PR store read, 4 s (2026-12-30).
    step!(s, "pr-store", async {
        tasks::review_prs(&s.queue.recent().await.unwrap_or_default()).await
    });
    step!(s, "epics", epics::chains());
    step!(s, "stages", stages::current());
    step!(s, "jobs", s.jobs.get(jobs::JobsQuery::default()));
    step!(s, "settings", settings::read());
    step!(s, "settings-projects", settings::projects_read());
    step!(s, "settings-live", settings::live_read());
    step!(s, "builds", async {
        builds::current(s.queue.items().await).await
    });
    step!(s, "suites", async {
        suites::keep_newest(s.queue.items().await).await
    });
    step!(s, "providers", infra::providers());
    step!(s, "lanes", agent_lanes::current());
    // After the lanes, which it reads: two fleet-bench reads, about 1 s cold (2026-12-30).
    step!(s, "scorecard", scorecard::current());
    step!(s, "board", board::joined(s.queue.reads().await));
    // After the slow reads it would hold up: a cold Coverage probes each URL up to 5 s.
    step!(s, "departments", departments::current());
    // Several Forgejo reads per app, one after another: 11 to 13 s on razer (2026-12-22).
    step!(s, "settings-apps", settings::flags());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every read whose cold open waited seconds is kept across a restart: P6 of the load-times
    /// plan found Costs at 18 s, Worklog at 16 s and Settings at 7 s after each landing, and
    /// ar-8373 Coverage at 5.4 s.
    #[test]
    fn the_slow_reads_are_kept_across_a_restart() {
        let dir = std::env::temp_dir().join(format!("agent-web-kept-list-{}", std::process::id()));
        let s = crate::tests::state(
            crate::auth::Sessions::at(dir.join("sessions")),
            std::sync::Arc::new(crate::sites::Sites::none()),
            crate::phone::Config::new(None, ""),
        );
        let mut names: Vec<&str> = kept(&s).iter().map(|c| c.name()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "alerts",
                "board",
                "board-stats",
                "briefing",
                "builds",
                "costs",
                "departments",
                "epics",
                "home",
                "inbox",
                "jobs",
                "judge-eval",
                "lanes",
                "projects",
                "queue",
                "queue-candidates",
                "queue-ever",
                "queue-stats",
                "schedules",
                "session-table",
                "settings",
                "settings-apps",
                "settings-projects",
                "stages",
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(start_paused = true)]
    async fn the_warm_gives_up_at_its_bound_and_not_before() {
        let never = std::future::pending::<()>();
        assert!(!bounded("sidebar", Duration::from_secs(8), never).await);
        assert!(bounded("sidebar", Duration::from_secs(8), async {}).await);
    }
}
