//! Every cache is warmed after a start or says why its first open may wait (`warm::rest`,
//! `warm::sidebar`): the lists and the scan that checks them.

/// The caches `warm::rest` and `warm::sidebar` fill, directly or through a read they make (the status cards
/// fill projects, costs, schedules, alerts, the session table and the board).
const WARMED: [&str; 41] = [
    "actions",
    "agents",
    "alerts",
    "board",
    "board-stats",
    "board-view",
    "briefing",
    "builds",
    "cards-view",
    "costs",
    "departments",
    "epics",
    "home",
    "home-view",
    "inbox",
    "infra",
    "intake",
    "jobs",
    "judge-eval",
    "lanes",
    "outbox-steps",
    "pr-store",
    "projects",
    "providers",
    "queue",
    "queue-ever",
    "queue-stats",
    "queue-verdict",
    "releases-card",
    "schedules",
    "scorecard",
    "session-table",
    "settings",
    "settings-apps",
    "settings-live",
    "settings-projects",
    "shepherd-stats",
    "stages",
    "suites-newest",
    "trader-card",
    "watch",
];
/// The caches read on their first open, and why that is fine. Times are each tab's first open
/// after a start, `agent-web-shot --time --every-tab`, load avg 117, 2026-11-18. Over about 1 s
/// cold belongs in `warm::rest`. Revisit when a tab's first open passes 1.5 s.
const ON_OPEN: [(&str, &str); 24] = [
        (
            "task-page",
            "Projects' task page, one row or item per key: no key is known before a reader opens one",
        ),
        ("intake-dropped", "Flow's Dropped tab, local store CLI reads only when opened"),
        (
            "reports",
            "Reports, a `notes report list` of local files; the nav badge reads it on page load",
        ),
        (
            "log-bench",
            "Log Day's sessions table, one day-log record read from disk; the Log tab fills it on open",
        ),
        (
            "suites",
            "Infra Tests on a run other than a lane's newest, 767 ms cold; each lane's newest is `suites-newest`, read by `keep_newest` when a run lands",
        ),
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
        ("session-capacity", "Sessions' header, read with the table"),
        ("session-page", "one per session, keyed by the one opened"),
        (
            "machine-page",
            "one per name: nothing to warm before a name is opened",
        ),
        (
            "sprints-across",
            "one per project, keyed by the Sprint tab opened; its open window draws without it",
        ),
        (
            "sprints-past",
            "one per project, keyed by the Sprint tab opened; a scored history",
        ),
        (
            "sprints-page",
            "one per window, keyed by the page opened: nothing to warm before a version is opened",
        ),
        (
            "proposals",
            "Home's Proposals search; Home's first paint reads them in `home`. agent-propose list, 54 ms on razer 2026-12-07",
        ),
        ("item-history", "one per slug, keyed by the History fold opened; 242 ms on razer"),
        (
            "project-page",
            "one per project, keyed by the page opened; a cold open answers `reading` past `PAGE_WAIT` and draws on its ready; each of the page's lists answers from it",
        ),
        ("changelog", "one per project and tag, keyed by the changelog opened; 55 ms on razer"),
        ("session-snapshot", "Sessions' header, read with the table; 28 ms on razer"),
        (
            "builds-view",
            "Infra CI runs drawn from the kept `builds` read, one view kept by that read's identity",
        ),
        (
            "alerts-view",
            "Alerts' list drawn from the kept `alerts` read and pending pages, one view kept by their identity",
        ),
        (
            "tests-view",
            "Infra Tests drawn from the kept `builds` read and lanes, one view kept by their identity",
        ),
        (
            "tests-runs",
            "Infra Tests' pickable runs, derived once per `builds` read by its identity, by the tab or `keep_newest`; with the tab's first draw 0.6 to 1.2 s on razer",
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
        // A module's tests name throwaway caches: the scan stops where they start.
        if p.extension().is_some_and(|x| x == "rs") {
            let text = std::fs::read_to_string(&p).unwrap();
            let code = text.split("#[cfg(test)]").next().unwrap_or_default();
            found.extend(cache_names(code));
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

/// A kept read the warm does not read stays unsettled after a lease lapse until a page opens it,
/// so the next stop does not write it and the start after drops it: Releases' flags then read
/// cold for 13 s (ar-11317).
#[test]
fn every_kept_read_is_warmed() {
    // Keyed by the candidates file's mtime and size, and one local file read when its key is new.
    const NOT_WARMED: [&str; 1] = ["queue-candidates"];
    let dir = std::env::temp_dir().join(format!("agent-web-kept-warmed-{}", std::process::id()));
    let s = crate::tests::state(
        crate::auth::Sessions::at(dir.join("sessions")),
        std::sync::Arc::new(crate::sites::Sites::none()),
        crate::phone::Config::new(None, ""),
    );
    let cold: Vec<&str> = crate::warm::kept(&s)
        .iter()
        .map(|c| c.name())
        .filter(|n| !WARMED.contains(n))
        .collect();
    assert_eq!(cold, NOT_WARMED, "kept, so `warm::rest` must read it");
    let _ = std::fs::remove_dir_all(&dir);
}
