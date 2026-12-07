//! What agent-web reads at start, so the first visitor after a restart is answered from memory.

use super::*;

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
/// it, so a hung CLI cannot keep every read after it cold. Stack's cold read, the slowest
/// (`fleet-bench rules`), took 34 s on razer on 2026-12-07.
const STEP_MAX: Duration = Duration::from_secs(60);

/// One warm read as its own task, waited on at most `STEP_MAX`.
async fn step<F, R>(s: &Shared, name: &str, read: F)
where
    F: FnOnce(Shared) -> R,
    R: std::future::Future<Output = ()> + Send + 'static,
{
    bounded(name, STEP_MAX, tokio::spawn(read(s.clone()))).await;
}

/// Read once at start what the first page draws (Home, its cards and briefing; the sidebar is
/// `sidebar`, before the bind) and every kept read a tab blocks on when cold, so the first
/// visitor after a restart is answered from memory. Which caches it fills, and why each other
/// one may wait for its first open, is the test `every_cache_is_warmed_or_says_why_it_reads_on_open`.
///
/// One read at a time, Home's first: several of these run `fleet-bench`, whose readers each take
/// hundreds of MB to 1.7 GB, so started together they summed past 5 GB in agent-web's cgroup and
/// the OOM killer took razer's agent-web on every restart (2026-12-06). A read past `STEP_MAX` goes on
/// behind the next one, so a hung CLI holds up no other. A tab opened before its turn
/// reads cold, as it would with no warm at all.
pub(crate) async fn rest(s: Shared) {
    step(&s, "watch", |s| async move {
        let _ = s.watch.get_if((), read_watch, |(_, keep)| *keep).await;
    })
    .await;
    step(&s, "queue", |s| async move {
        let _ = s.queue.recent().await;
    })
    .await;
    step(&s, "home", |s| async move {
        let _ = home_read(&s).await;
    })
    .await;
    step(&s, "cards", |s| async move {
        let _ = cards::read(&s).await;
    })
    .await;
    step(&s, "briefing", |s| async move {
        let _ = s.briefing.get(home_inputs(s.clone())).await;
    })
    .await;
    step(&s, "judge-eval", |s| async move {
        let _ = s.fleet.judge_eval().await;
    })
    .await;
    step(&s, "shepherd-stats", |s| async move {
        let _ = s.shepherd.stats().await;
    })
    .await;
    step(&s, "worklog", |s| async move {
        let _ = s.work.gathered().await;
    })
    .await;
    step(&s, "intake", |s| async move {
        let _ = s
            .intake
            .gathered(hub_core::intake_trace::DAYS_DEFAULT)
            .await;
    })
    .await;
    step(&s, "feed", |s| async move {
        let _ = feed::kept(&s, None).await;
    })
    .await;
    step(&s, "epics", |_| async move {
        let _ = epics::chains().await;
    })
    .await;
    step(&s, "ranked", |_| async move {
        let _ = outcomes::kept().await;
    })
    .await;
    step(&s, "settings", |_| async move {
        let _ = settings::read().await;
    })
    .await;
    step(&s, "settings-live", |_| async move {
        let _ = settings::live_read().await;
    })
    .await;
    step(&s, "builds", |s| async move {
        let _ = builds::current(s.queue.items().await).await;
    })
    .await;
    step(&s, "suites", |s| async move {
        suites::keep_newest(s.queue.items().await).await;
    })
    .await;
    step(&s, "providers", |_| async move {
        let _ = infra::providers().await;
    })
    .await;
    step(&s, "stack", |s| async move {
        let _ = s.stack.read().await;
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn the_warm_gives_up_at_its_bound_and_not_before() {
        let never = std::future::pending::<()>();
        assert!(!bounded("sidebar", Duration::from_secs(8), never).await);
        assert!(bounded("sidebar", Duration::from_secs(8), async {}).await);
    }
}
