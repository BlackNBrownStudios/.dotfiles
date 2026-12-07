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

/// One warm read as its own task, waited on at most `STEP_MAX`; `read` uses its own clone of `s`.
macro_rules! step {
    ($s:ident, $name:literal, $read:expr) => {{
        #[allow(unused_variables)]
        let $s = $s.clone();
        let read = tokio::spawn(async move {
            let _ = $read.await;
        });
        bounded($name, STEP_MAX, read).await;
    }};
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
    step!(s, "worklog", s.work.gathered());
    step!(
        s,
        "intake",
        s.intake.gathered(hub_core::intake_trace::DAYS_DEFAULT)
    );
    step!(s, "inbox", s.inbox.gathered());
    step!(s, "feed", feed::kept(&s, None));
    step!(s, "epics", epics::chains());
    step!(s, "ranked", outcomes::kept());
    step!(s, "settings", settings::read());
    step!(s, "settings-live", settings::live_read());
    step!(s, "builds", async {
        builds::current(s.queue.items().await).await
    });
    step!(s, "suites", async {
        suites::keep_newest(s.queue.items().await).await
    });
    step!(s, "providers", infra::providers());
    step!(s, "stack", s.stack.read());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The caches `warm::rest` and `warm::sidebar` fill, directly or through a read they make (Home's cards
    /// fill projects, costs, schedules, alerts and the session table).
    const WARMED: [&str; 28] = [
        "actions",
        "agents",
        "alerts",
        "briefing",
        "builds",
        "costs",
        "epics",
        "home",
        "inbox",
        "infra",
        "intake",
        "judge-eval",
        "projects",
        "providers",
        "queue",
        "queue-stats",
        "queue-verdict",
        "ranked",
        "releases-card",
        "schedules",
        "session-table",
        "settings",
        "settings-live",
        "shepherd-stats",
        "stack",
        "suites-newest",
        "watch",
        "worklog",
    ];
    /// The caches read on their first open, and why that is fine. Times are each tab's first open
    /// after a start, `agent-web-shot --time --every-tab`, load avg 117, 2026-11-18. Over about 1 s
    /// cold belongs in `warm::rest`. Revisit when a tab's first open passes 1.5 s.
    const ON_OPEN: [(&str, &str); 20] = [
            (
                "reports",
                "Reports, a `notes report list` of local files; the nav badge reads it on page load",
            ),
            ("departments", "Projects Coverage, 1492 ms cold"),
            ("stages", "Projects Ladder, 678 ms cold"),
            (
                "suites",
                "Infra Tests on a run other than a lane's newest, 767 ms cold; each lane's newest is `suites-newest`, read by `keep_newest` when a run lands",
            ),
            ("jobs", "Infra Jobs, 619 ms cold"),
            ("pipelines", "Infra Pipelines, 546 ms cold"),
            (
                "queue-candidates",
                "Queue's Candidates fold, read when it opens",
            ),
            (
                "releases-checks",
                "Releases' CHECKS cell, two VictoriaMetrics calls, kept 30 s; the page re-reads every minute",
            ),
            (
                "project-checks",
                "a project page's checks line, one app's groups; the same two calls, kept 30 s",
            ),
            (
                "settings-apps",
                "Settings' Apps inner tab, Forgejo reads for every app and a cluster ConfigMap list, kept 30 s; read only while that inner tab shows",
            ),
            ("session-capacity", "Sessions' header, read with the table"),
            (
                "proposals",
                "Home's Proposals search; Home's first paint reads them in `home`. agent-propose list, 54 ms on razer 2026-12-07",
            ),
            ("item-history", "one per slug, keyed by the History fold opened; 242 ms on razer"),
            ("outcome-card", "one per session, keyed by the Ranked row opened"),
            ("changelog", "one per project and tag, keyed by the changelog opened; 55 ms on razer"),
            ("session-snapshot", "Sessions' header, read with the table; 28 ms on razer"),
            ("queueable", "the Add form's projects, a project-map read; read when the form opens"),
            ("session-page", "one per session, keyed by the one opened"),
            (
                "machine-page",
                "one per name: nothing to warm before a name is opened",
            ),
            (
                "sprints-across",
                "one per project, keyed by the Sprint tab opened; its open window draws without it",
            ),
        ];
    /// Like `machine-page`: a page per name.
    const PER_NAME: [&str; 2] = ["pool-page", "app-page"];

    /// The name each `ReadCache::new`, `EventCache::new` and `infra::Pages::new` in `text` is
    /// given: its last string literal before the `")` that closes it.
    fn cache_names(text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for pat in ["Cache::new(", "Pages::new("] {
            for (at, _) in text.match_indices(pat) {
                let rest = &text[at..];
                let Some(end) = rest.find("\")") else {
                    continue;
                };
                if rest[..end].contains(';') {
                    continue; // no literal name before the statement ended
                }
                let Some(open) = rest[..end].rfind('"') else {
                    continue;
                };
                out.push(rest[open + 1..end].to_string());
            }
        }
        out
    }

    /// Stack's tab (#2455) shipped with a cache `warm::rest` did not fill: 3.6 to 6.7 s on the first open
    /// after each restart, and agent-web restarts on every landing. A new cache now lands in one of
    /// the lists above, so whoever adds it decides.
    #[test]
    fn every_cache_is_warmed_or_says_why_it_reads_on_open() {
        let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
        let mut found = std::collections::BTreeSet::new();
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            // cache.rs's own tests name throwaway caches.
            if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("cache.rs") {
                found.extend(cache_names(&std::fs::read_to_string(&p).unwrap()));
            }
        }
        assert!(found.len() > 25, "the scan found the caches: {found:?}");
        let listed: std::collections::BTreeSet<String> = WARMED
            .iter()
            .chain(ON_OPEN.iter().map(|(n, _)| n))
            .chain(PER_NAME.iter())
            .map(|n| n.to_string())
            .collect();
        let unlisted: Vec<_> = found.difference(&listed).collect();
        assert!(
                unlisted.is_empty(),
                "fill these in warm::rest (or warm::sidebar) and add them to WARMED, or say in ON_OPEN why the first open may wait: {unlisted:?}"
            );
        let gone: Vec<_> = listed.difference(&found).collect();
        assert!(
            gone.is_empty(),
            "listed but no cache has that name: {gone:?}"
        );
        // Negative control: a new tab's cache, in each form, is found. `NEW` is spliced in at run
        // time so this file's own text holds no cache for the scan above to find.
        let new_tab = r#"static READ: ReadCache<Tab, 60> = ReadCache::NEW("new-tab");
                Cache(EventCache::NEW(events.subscribe(), &KINDS, "new-feed"))
                machines: infra::Pages::NEW("new-page"),
                fleet: fleet::Cache::NEW(events.subscribe()),"#
            .replace("NEW", "new");
        assert_eq!(cache_names(&new_tab), ["new-tab", "new-feed", "new-page"]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_warm_gives_up_at_its_bound_and_not_before() {
        let never = std::future::pending::<()>();
        assert!(!bounded("sidebar", Duration::from_secs(8), never).await);
        assert!(bounded("sidebar", Duration::from_secs(8), async {}).await);
    }
}
