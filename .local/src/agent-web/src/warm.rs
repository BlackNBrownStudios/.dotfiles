//! What agent-web reads at start, so the first visitor after a restart is answered from memory.

use super::*;

/// How long start waits for the sidebar's first read before it binds anyway, so a hung `tmux` or
/// `agent-queue` cannot keep the page down.
pub(crate) const SIDEBAR_MAX: Duration = Duration::from_secs(20);

/// Read the sidebar (`/api/agents`: the sessions and the queue items joined to them) before the
/// listener binds, since every page draws it first and the first visitor after a restart (agent-web
/// restarts on each landing) waited 4 to 6 s for it. Past `max` the listener binds without it and
/// the read lands behind the first request.
pub(crate) async fn sidebar(s: &Shared, max: Duration) -> bool {
    let read = async {
        let _ = tokio::join!(s.live.get((), Live::read), s.queue.active());
    };
    let done = tokio::time::timeout(max, read).await.is_ok();
    if !done {
        eprintln!("agent-web: sidebar not warm after {max:?}; listening without it");
    }
    done
}

/// Read once at start what the first page draws (Home, its cards and briefing; the sidebar is
/// `sidebar`, before the bind) and every kept read a tab blocks on when cold, so the first
/// visitor after a restart is answered from memory. Which caches it fills, and why each other
/// one may wait for its first open, is the test `every_cache_is_warmed_or_says_why_it_reads_on_open`.
pub(crate) async fn rest(s: Shared) {
    let briefing = s.briefing.get(home_inputs(s.clone()));
    let built = async { builds::current(s.queue.items().await).await };
    let tests = async { suites::keep_newest(s.queue.items().await).await };
    let _ = tokio::join!(
        s.watch.get_if((), read_watch, |(_, keep)| *keep),
        s.queue.recent(),
        home_read(&s),
        cards::read(&s),
        briefing,
        s.fleet.judge_eval(),
        s.shepherd.stats(),
        s.work.gathered(),
        feed::kept(&s, None),
        epics::chains(),
        outcomes::kept(),
        s.stack.read(),
        built,
        tests,
    );
}
