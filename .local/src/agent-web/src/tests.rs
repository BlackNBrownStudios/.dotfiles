use super::*;
use tokio::io::AsyncReadExt;
use tokio::sync::{oneshot, Notify};

/// The caches `warm::rest` and `warm::sidebar` fill, directly or through a read they make (Home's cards
/// fill projects, costs, schedules, alerts and the session table).
const WARMED: [&str; 26] = [
    "actions",
    "agents",
    "alerts",
    "briefing",
    "builds",
    "costs",
    "epics",
    "home",
    "infra",
    "intake",
    "judge-eval",
    "projects",
    "providers",
    "queue",
    "queue-stats",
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
const ON_OPEN: [(&str, &str); 14] = [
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

/// The response headers `path` gets from `app` when the browser takes br.
async fn headers_br(app: Router, path: &str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: t\r\nAccept-Encoding: br, gzip\r\nConnection: close\r\n\r\n"
    );
    tokio::io::AsyncWriteExt::write_all(&mut c, req.as_bytes())
        .await
        .unwrap();
    let mut out = Vec::new();
    c.read_to_end(&mut out).await.unwrap();
    let text = String::from_utf8_lossy(&out).to_lowercase();
    text.split("\r\n\r\n")
        .next()
        .unwrap_or_default()
        .to_string()
}

#[tokio::test]
async fn json_and_scripts_leave_compressed_and_fonts_and_the_live_stream_do_not() {
    let body = "x".repeat(4096);
    let typed = |ctype: &'static str| {
        let body = body.clone();
        get(move || async move { ([(header::CONTENT_TYPE, ctype)], body) })
    };
    let app = Router::new()
        .route("/json", typed("application/json"))
        .route("/js", typed("text/javascript"))
        .route("/font", typed("font/woff2"))
        .route(
            "/live",
            get(|| async {
                let one = tokio_stream::once(Ok::<_, std::convert::Infallible>(
                    SseEvent::default().data("x".repeat(4096)),
                ));
                Sse::new(one)
            }),
        )
        .layer(compression());
    for path in ["/json", "/js"] {
        let h = headers_br(app.clone(), path).await;
        assert!(h.contains("content-encoding: br"), "{path}: {h}");
    }
    for path in ["/font", "/live"] {
        let h = headers_br(app.clone(), path).await;
        assert!(!h.contains("content-encoding"), "{path}: {h}");
    }
}
// The clock is paused only while the request is in its handler and no socket has bytes in
// flight, so the timeout fires only once every task is idle: the server still running then is
// a server waiting on the request, not one that was slow to be polled. It resumes before the
// answer is written, so a socket wait never jumps the drain timer.
#[tokio::test]
async fn a_stop_answers_the_request_in_flight_and_ends_the_live_stream() {
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (e, r) = (entered.clone(), release.clone());
    let app = Router::new().route(
        "/slow",
        get(move || async move {
            e.notify_one();
            r.notified().await;
            "answered"
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (fire, signal) = oneshot::channel::<()>();
    let (stop, stopping) = watch::channel(false);
    let mut live = until_stopped(tokio_stream::pending::<u32>(), stopping.clone());
    let mut server = tokio::spawn(serve_until(
        listener,
        app,
        async move {
            let _ = signal.await;
        },
        stop,
        Duration::from_secs(60),
    ));
    let client = tokio::spawn(async move {
        let mut c = tokio::net::TcpStream::connect(addr).await.unwrap();
        c.write_all(b"GET /slow HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).await.unwrap();
        out
    });
    entered.notified().await;
    fire.send(()).unwrap();
    stopping.clone().wait_for(|s| *s).await.unwrap();
    assert_eq!(live.next().await, None, "the live stream ends on a stop");
    tokio::time::pause();
    let early = tokio::time::timeout(Duration::from_secs(1), &mut server).await;
    tokio::time::resume();
    assert!(
        early.is_err(),
        "the server stopped before the request in flight was answered"
    );
    release.notify_one();
    let out = client.await.unwrap();
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert!(out.ends_with("answered"), "{out}");
    server.await.unwrap().unwrap();
}

#[test]
fn a_view_on_home_narrows_the_needs_it_sends_and_nothing_else() {
    let state = serde_json::json!({
        "sessions": [
            {"bucket": "NEEDS", "target": "hub/a:1", "project": "a", "idle_min": 9},
            {"bucket": "NEEDS", "target": "hub/b:1", "project": "b", "idle_min": 1},
        ],
    });
    let home = hub_core::home::build(Some(&state), None, None, None, hub_core::jobs::now());
    assert_eq!(home.needs.len(), 2);
    let q = HomeQuery {
        q: "project:b".into(),
        ..Default::default()
    };
    let out = serde_json::to_value(home_shown(home, &q)).unwrap();
    assert_eq!(out["needs"].as_array().unwrap().len(), 1);
    assert_eq!(out["needs"][0]["project"], "b");
    assert_eq!(
        out["needs"][0]["rank"], 2,
        "a row keeps its place in the list"
    );
    assert_eq!(out["table"]["shown"], 1);
    assert_eq!(out["table"]["total"], 2, "the count is of the whole list");
    assert_eq!(out["table"]["q"], "project:b");
    assert!(
        out["proposals_table"].is_object(),
        "Proposals' view rides beside it"
    );
}

/// Needs you and Proposals share Home, so each reads its own keys out of one query.
#[test]
fn home_query_reads_needs_you_and_proposals_apart() {
    let uri: axum::http::Uri =
        "/api/home?nq=project:b&ns=ask&nsort=age&ndir=asc&q=queue&s=none&sort=id&dir=desc"
            .parse()
            .unwrap();
    let Query(q) = Query::<HomeQuery>::try_from_uri(&uri).unwrap();
    assert_eq!(
        (q.q.as_str(), q.s.as_str(), q.sort.as_str(), q.dir.as_str()),
        ("project:b", "ask", "age", "asc")
    );
    let home = Home {
        proposals: ["aa", "bb"]
            .map(|id| hub_core::proposals::Proposal {
                id: id.into(),
                verb: if id == "aa" { "queue" } else { "none" }.into(),
                ..Default::default()
            })
            .to_vec(),
        ..Home::default()
    };
    let out = serde_json::to_value(home_shown(home, &q)).unwrap();
    assert_eq!(out["proposals_table"]["q"], "queue");
    assert_eq!(out["proposals_table"]["total"], 2);
    assert_eq!(out["table"]["q"], "project:b");
    assert!(
        out.get("running").is_none() && out.get("running_table").is_none(),
        "Home lists no running items: the Flow tab does"
    );

    let Query(plain) = Query::<HomeQuery>::try_from_uri(&"/api/home?q=x".parse().unwrap()).unwrap();
    assert_eq!(plain.q, "", "a plain q is Proposals', never Needs you's");
}

/// Home is a glance: Needs you pages at `SHOWN`, and an open row stays on whatever page is
/// drawn.
#[test]
fn home_pages_needs_you_and_keeps_an_open_row() {
    use hub_core::home::SHOWN;
    let n = SHOWN + 3;
    let sessions: Vec<_> = (0..n)
            .map(|i| serde_json::json!({"bucket": "NEEDS", "target": format!("hub/s{i}:1"), "project": "p", "idle_min": 100 - i}))
            .collect();
    let state = serde_json::json!({ "sessions": sessions });
    let home = hub_core::home::build(Some(&state), None, None, None, hub_core::jobs::now());
    assert_eq!(home.needs.len(), n);
    let ids = |v: &serde_json::Value| -> Vec<String> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect()
    };
    let all = ids(&serde_json::to_value(&home.needs).unwrap());
    let last = need_key(home.needs.last().unwrap());
    assert_eq!(
        last,
        format!("session:{}", all[n - 1]),
        "the page's needKey"
    );

    let out = serde_json::to_value(home_shown(home.clone(), &HomeQuery::default())).unwrap();
    assert_eq!(ids(&out["needs"]), all[..SHOWN]);
    assert_eq!(out["table"]["shown"], n, "shown counts every page");
    assert_eq!(out["table"]["pager"]["pages"], 2);

    let q = HomeQuery {
        nopen: format!("ask:gone,{last}"),
        ..Default::default()
    };
    let out = serde_json::to_value(home_shown(home.clone(), &q)).unwrap();
    let mut want = all[..SHOWN].to_vec();
    want.push(all[n - 1].clone());
    assert_eq!(
        ids(&out["needs"]),
        want,
        "the open row past the page stays under it"
    );
    let q = HomeQuery {
        npg: "2".into(),
        nopen: last,
        ..Default::default()
    };
    let out = serde_json::to_value(home_shown(home, &q)).unwrap();
    assert_eq!(
        ids(&out["needs"]),
        all[SHOWN..],
        "on its own page it is not listed twice"
    );
}

#[test]
fn only_a_dir_directly_under_projects_is_a_new_project() {
    use notify::event::{CreateKind, ModifyKind};
    let projects = Path::new("/h/.claude/projects");
    let create = EventKind::Create(CreateKind::Any);
    assert!(is_new_project(&create, &projects.join("-new"), projects));
    assert!(!is_new_project(
        &create,
        &projects.join("-new/s.jsonl"),
        projects
    ));
    let modify = EventKind::Modify(ModifyKind::Any);
    assert!(!is_new_project(&modify, &projects.join("-new"), projects));
}

/// A path that cannot be watched comes back as failed and does not stop the others; the
/// pages hear about the failed set once, and again only when it changes.
#[tokio::test]
async fn a_failed_watch_is_reported_not_fatal() {
    let dir = std::env::temp_dir().join(format!("agent-web-watch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let gone = dir.join("missing");
    let mut w = notify::recommended_watcher(|_: notify::Result<notify::Event>| {}).unwrap();
    let flat = RecursiveMode::NonRecursive;
    let failed = add_watches(&mut w, vec![(gone.clone(), flat), (dir.clone(), flat)]);
    assert_eq!(
        failed.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(),
        vec![gone.clone()]
    );

    let (tx, mut rx) = broadcast::channel(8);
    let off = WatchOff::default();
    publish_off(&off, &tx, &failed);
    publish_off(&off, &tx, &failed);
    let msg: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(msg["kind"], "live");
    assert_eq!(msg["off"][0], gone.display().to_string());
    assert!(rx.try_recv().is_err(), "an unchanged set is not sent again");
    publish_off(&off, &tx, &[]);
    let msg: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
    assert_eq!(msg["off"], serde_json::json!([]));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A watcher that cannot be made (the inotify instance limit) leaves every target failed
/// instead of stopping the server, and the next retry makes it and watches them.
#[test]
fn a_watcher_that_cannot_start_is_retried() {
    let dir = std::env::temp_dir().join(format!("agent-web-start-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let flat = RecursiveMode::NonRecursive;
    let mut w: Option<notify::RecommendedWatcher> = None;
    let failed = connect(
        &mut w,
        || Err(notify::Error::generic("too many inotify instances")),
        vec![(dir.clone(), flat)],
    );
    assert!(w.is_none());
    assert_eq!(failed.len(), 1);
    let failed = connect(
        &mut w,
        || notify::recommended_watcher(|_: notify::Result<notify::Event>| {}),
        failed,
    );
    assert!(w.is_some() && failed.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A retry drops a project dir gone since and keeps any other failed target; a watcher that was
/// down also takes each project made since, once.
#[test]
fn a_retry_drops_gone_projects_and_a_late_start_adds_new_ones() {
    let flat = RecursiveMode::NonRecursive;
    let projects = Path::new("/h/.claude/projects");
    let t = |p: &str| (PathBuf::from(p), flat);
    let failed = vec![
        t("/h/.agent/asks"),
        t("/h/.claude/projects/-gone"),
        t("/h/.claude/projects/-a"),
    ];
    let now = vec![t("/h/.claude/projects/-a"), t("/h/.claude/projects/-new")];
    assert_eq!(
        retry_targets(failed.clone(), projects, now.clone(), false),
        vec![t("/h/.agent/asks"), t("/h/.claude/projects/-a")]
    );
    assert_eq!(
        retry_targets(failed, projects, now, true),
        vec![
            t("/h/.agent/asks"),
            t("/h/.claude/projects/-a"),
            t("/h/.claude/projects/-new")
        ]
    );
}

#[test]
fn settings_overrides_is_settings_and_its_temp_file_is_nothing() {
    assert_eq!(
        classify(&settings_overrides()).as_deref(),
        Some(SETTINGS_EVENT)
    );
    assert_eq!(classify(&settings_overrides().with_extension("tmp")), None);
}

#[test]
fn classifies_watched_paths() {
    let queue = hub_core::queue::store_dir();
    assert_eq!(
        classify(Path::new("/h/.claude/sessions/123.json")).as_deref(),
        Some(r#"{"kind":"sessions"}"#)
    );
    assert_eq!(
        classify(Path::new("/h/.claude/projects/-h-x/abc.jsonl")).as_deref(),
        Some(r#"{"kind":"transcript","session":"abc"}"#)
    );
    assert_eq!(
        classify(&boards::proposals_dir().join("0a1b.json")).as_deref(),
        Some(r#"{"kind":"proposals"}"#)
    );
    assert_eq!(classify(&boards::proposals_dir().join(".0a1b.tmp")), None);
    assert_eq!(
        classify(&boards::asks_dir().join("bnb/Y3g.md")).as_deref(),
        Some(r#"{"kind":"asks"}"#)
    );
    assert_eq!(
        classify(&queue.join("done/2026-11-03/20261103-x.md")).as_deref(),
        Some(r#"{"kind":"queue"}"#)
    );
    assert_eq!(classify(&queue.join(".lock")), None);
    assert_eq!(classify(&queue.join(".gate")), None);
    assert_eq!(classify(&queue.join("queued/.add.AbC123")), None);
    assert_eq!(
        classify(&agent_core::vocab::fleet_state_file()).as_deref(),
        Some(r#"{"kind":"watch"}"#)
    );
    assert_eq!(
        classify(&boards::shepherd_dir().join("watch.log")).as_deref(),
        Some(r#"{"kind":"watch"}"#)
    );
    // A new stages.json is Projects' Ladder; its .tmp and the filer's log beside it are not.
    let stages = hub_core::stages::Paths::from_env().stages;
    assert_eq!(classify(&stages).as_deref(), Some(STAGES_EVENT));
    assert_ne!(
        classify(&stages.with_extension("json.tmp")).as_deref(),
        Some(STAGES_EVENT)
    );
    assert_ne!(
        classify(&stages.with_file_name("stage-file.last")).as_deref(),
        Some(STAGES_EVENT)
    );
    assert_eq!(
        classify(Path::new("/h/.agent/daylog/2026-10-29.json")).as_deref(),
        Some(r#"{"date":"2026-10-29","kind":"log"}"#)
    );
    assert_eq!(
        classify(Path::new("/h/.agent/daylog/2026-10-29.json.tmp")),
        None
    );
    assert_eq!(classify(Path::new("/h/.agent/daylog/.lock")), None);
    // A token snapshot is named by day, but it is Costs', never a Log or Runners refresh.
    assert_eq!(
        classify(&boards::token_usage_dir().join("2026-11-05.json")).as_deref(),
        Some(COSTS_EVENT)
    );
    assert_eq!(
        classify(&boards::token_usage_dir().join("2026-11-05.json.tmp")),
        None
    );
    // release-state's snapshot arrives by a rename; its temp files and any other state.json
    // are not it.
    assert_eq!(
        classify(&boards::releases_dir().join("state.json")).as_deref(),
        Some(r#"{"kind":"releases"}"#)
    );
    assert_eq!(classify(&boards::releases_dir().join(".state.123")), None);
    // schedules-sync's ledger and sync record are the Builds section's; its other files are not.
    let ci = hub_core::builds::Paths::from_env();
    assert_eq!(classify(&ci.ledger).as_deref(), Some(BUILDS_EVENT));
    assert_eq!(classify(&ci.sync).as_deref(), Some(BUILDS_EVENT));
    assert_eq!(classify(&ci.sync.with_file_name("other.json")), None);
    // Its state.json is the Pipelines section's; a temp file beside it is not.
    let state = schedules_state();
    assert_eq!(classify(&state).as_deref(), Some(PIPELINES_EVENT));
    // The Candidates snapshot is its own kind; fleet-dispatch's temp file beside it is none.
    let cands = boards::candidates_file();
    assert_eq!(classify(&cands).as_deref(), Some(CANDIDATES_EVENT));
    assert_eq!(
        classify(&cands.with_file_name("candidates.jsonl.123")),
        None
    );
    assert_eq!(classify(&state.with_file_name(".state.json.tmp")), None);
    assert_eq!(
        classify(Path::new("/h/.local/state/fleet/.state.AbC123")),
        None
    );
    assert_eq!(classify(Path::new("/h/.agent/shepherd/watch.state")), None);
    // A watch's state change pushes Alerts; its per-run files do not.
    let sentinel = hub_core::alerts::watch_dirs().1;
    assert_eq!(
        classify(&sentinel.join("nightly.state")).as_deref(),
        Some(ALERTS_EVENT)
    );
    assert_eq!(classify(&sentinel.join("nightly.lastrun")), None);
    assert_eq!(classify(&sentinel.join("nightly.out")), None);
    for p in [
        "/h/.local/state/agentctl/runs.jsonl",
        "/h/.agent/dispatch/verdicts.jsonl",
        "/h/.agent/dispatch/log.md",
    ] {
        assert_eq!(
            classify(Path::new(p)).as_deref(),
            Some(r#"{"kind":"fleet"}"#)
        );
    }
    for p in [
        "/h/.agent/shepherd/rundowns/2026-11-03T1201Z.md",
        "/h/.agent/shepherd/.due",
        "/h/.agent/shepherd/.lease",
        "/h/.agent/shepherd/.pass",
        "/h/.agent/shepherd/passes.tsv",
    ] {
        assert_eq!(
            classify(Path::new(p)).as_deref(),
            Some(r#"{"kind":"shepherd"}"#)
        );
    }
    assert_eq!(classify(Path::new("/h/.agent/shepherd/.skipped")), None);
    assert_eq!(classify(Path::new("/h/.agent/shepherd/.due.tmp")), None);
    for p in [
        "/h/.agent/shepherd/log.md",
        "/h/.local/state/agent-notify/log",
        "/h/.agent/audit/actions.jsonl",
    ] {
        assert_eq!(
            classify(Path::new(p)).as_deref(),
            Some(r#"{"kind":"actions"}"#)
        );
    }
    assert_eq!(
        classify(Path::new("/h/.local/state/agent-notify/log.delivery")),
        None
    );
    assert_eq!(classify(Path::new("/h/.local/state/other/log")), None);
    assert_eq!(
        classify(Path::new(
            "/h/.agent/shepherd/rundowns/2026-11-03T1201Z.md.tmp"
        )),
        None
    );
    assert_eq!(
        classify(&parked::root().join("dotfiles-agent-3")).as_deref(),
        Some(r#"{"kind":"sessions"}"#)
    );
    assert_eq!(classify(&parked::root().join(".agent-3.Xy12")), None);
    assert_eq!(classify(Path::new("/h/notes/x.md")), None);
    for p in ["/h/.notes/outbox.md", "/h/.local/state/notes/ingest.jsonl"] {
        assert_eq!(
            classify(Path::new(p)).as_deref(),
            Some(r#"{"kind":"outbox"}"#),
            "{p}"
        );
    }
    assert_eq!(classify(Path::new("/h/.notes/.outbox.lock")), None);
    assert_eq!(classify(Path::new("/h/.claude/sessions/123.key")), None);
    assert_eq!(
        classify(Path::new("/h/.claude/projects/-h-x/abc.json")),
        None
    );
}

#[test]
fn ask_ids_are_mktemp_shaped() {
    assert!(ask_id_ok("JSVBgC"));
    assert!(!ask_id_ok(""));
    assert!(!ask_id_ok("../x"));
    assert!(!ask_id_ok("a b"));
}

#[test]
fn key_whitelist_excludes_session_killers() {
    assert!(KEYS.contains(&"Escape"));
    assert!(!KEYS.contains(&"C-c"));
    assert!(!KEYS.contains(&"C-d"));
}

const BASE: &str = "https://agents.example";

/// One write through `guard_writes`, the layers `router` puts on every route.
async fn through_layers(method: &str, headers: &[(&str, &str)], body: &str) -> StatusCode {
    use tower::ServiceExt;
    // A path held in a variable: audit's route test reads every `.route("` literal here.
    let path = "/w";
    let app = Router::new().route(
        path,
        get(|| async { "ok" }).post(|b: String| async move { b }),
    );
    let app = guard_writes(app, BASE);
    let mut req = Request::builder().method(method).uri("/w");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let req = req.body(axum::body::Body::from(body.to_string())).unwrap();
    app.oneshot(req).await.unwrap().status()
}

const COOKIE: (&str, &str) = ("cookie", "__Host-agent_web=abc");

#[tokio::test]
async fn a_write_from_another_origin_is_refused_whatever_it_carries() {
    for o in [
        "https://evil.example",
        "https://agents.example.evil",
        "null",
    ] {
        for h in [vec![("origin", o), COOKIE], vec![("origin", o)]] {
            assert_eq!(
                through_layers("POST", &h, "").await,
                StatusCode::FORBIDDEN,
                "{h:?}"
            );
        }
    }
    assert_eq!(
        through_layers("DELETE", &[("origin", "https://evil.example")], "").await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn a_signed_in_write_with_no_origin_is_refused() {
    assert_eq!(
        through_layers("POST", &[COOKIE], "").await,
        StatusCode::FORBIDDEN
    );
    // Refused before routing, so a method the path does not take is refused the same way.
    assert_eq!(
        through_layers("PUT", &[COOKIE], "").await,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn own_page_writes_keyed_clients_and_reads_pass() {
    let own = [("origin", BASE), COOKIE];
    assert_eq!(through_layers("POST", &own, "").await, StatusCode::OK);
    // The Tilecast app and agent-mqtt-publish: no cookie, no Origin, the route's key decides.
    assert_eq!(through_layers("POST", &[], "").await, StatusCode::OK);
    // A cross-site link is a GET, which writes nothing.
    let read = [("origin", "https://evil.example"), COOKIE];
    assert_eq!(through_layers("GET", &read, "").await, StatusCode::OK);
}

#[tokio::test]
async fn a_body_past_the_audit_limit_is_refused() {
    let own = [("origin", BASE), COOKIE];
    let big = "x".repeat(audit::BODY_MAX + 1);
    assert_eq!(
        through_layers("POST", &own, &big).await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    let fits = "x".repeat(audit::BODY_MAX);
    assert_eq!(through_layers("POST", &own, &fits).await, StatusCode::OK);
}

#[test]
fn a_write_body_with_a_field_the_route_does_not_take_is_refused() {
    // A mistyped field used to fall back to its default and run anyway.
    assert!(serde_json::from_str::<SendBody>(r#"{"t":"a","txet":"hi"}"#).is_err());
    assert!(serde_json::from_str::<AnswerBody>(r#"{"id":"a","answer":"y","by":"judge"}"#).is_err());
    assert!(serde_json::from_str::<ParkBody>(r#"{"id":"a","unpak":true}"#).is_err());
    assert!(serde_json::from_str::<ActionBody>(r#"{"acount":"bnb"}"#).is_err());
    assert!(serde_json::from_str::<hub_core::queue::Add>(
        r#"{"project":"p","task":"t","priorty":"low"}"#
    )
    .is_err());
    // What the pages send still parses (static/app.js, waiting.js, home.js).
    assert!(serde_json::from_str::<SendBody>(r#"{"t":"a","key":"Escape"}"#).is_ok());
    assert!(serde_json::from_str::<ActionBody>("{}").is_ok());
    assert!(serde_json::from_str::<hub_core::queue::Add>(r#"{"project":"p","task":"t"}"#).is_ok());
}

#[tokio::test]
async fn send_and_answer_refuse_control_bytes_and_oversize_text_before_any_command() {
    let send_err = |text: String| async move {
        send(Json(SendBody {
            t: "x".into(),
            text,
            submit: None,
            key: None,
        }))
        .await
        .unwrap_err()
    };
    for text in [
        "clear\u{1b}[2J".to_string(),
        "\u{1b}[201~".into(),
        "x".repeat(MAX_SEND + 1),
    ] {
        let (code, msg) = send_err(text).await;
        assert_eq!(code, StatusCode::BAD_REQUEST);
        assert!(msg.contains("plain lines"), "{msg}");
    }
    for text in ["yes\u{7}".to_string(), "y".repeat(MAX_ANSWER + 1)] {
        let (code, msg) = answer_err(text).await;
        assert_eq!(code, StatusCode::BAD_REQUEST);
        assert!(msg.contains("plain text"), "{msg}");
    }
    assert_eq!(answer_err("  \n ".into()).await.1, "empty answer");
}

async fn answer_err(text: String) -> (StatusCode, String) {
    answer(Json(AnswerBody {
        id: "abc123".into(),
        answer: text,
    }))
    .await
    .unwrap_err()
}

/// `/api/phone*` through the whole `router`, with the state `main` builds and a stub for `notes`.
mod phone_routes {
    use super::*;
    use axum::extract::ConnectInfo;
    use std::net::SocketAddr;
    use std::sync::OnceLock;
    use tower::ServiceExt;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef";
    const LAN: &str = "192.168.7.7:5000";
    const POD: &str = "10.42.0.9:5000";

    /// Stub `notes` programs and the audit log, written once before any test runs one: a script
    /// written while another test forks cannot be executed ("text file busy"). `ok` answers the
    /// list with a document and any other verb with its own argv; `miss` exits 3 and `fail` 1.
    pub(super) fn stubs() -> &'static Path {
        static DIR: OnceLock<PathBuf> = OnceLock::new();
        DIR.get_or_init(|| {
            let dir =
                std::env::temp_dir().join(format!("agent-web-phone-{}", auth::random_hex(6).unwrap()));
            std::fs::create_dir_all(&dir).unwrap();
            let scripts = [
                ("ok", "[ \"$2\" = list ] && echo '{\"date\":\"2026-11-30\",\"items\":[{\"uid\":\"a\",\"text\":\"buy milk\",\"done\":false}]}' || echo \"$@\"\n"),
                ("miss", "echo 'no such item' >&2\nexit 3\n"),
                ("fail", "echo boom >&2\nexit 1\n"),
            ];
            for (name, body) in scripts {
                use std::os::unix::fs::PermissionsExt;
                let p = dir.join(name);
                std::fs::write(&p, format!("#!/bin/sh\n{body}")).unwrap();
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            std::env::set_var("AGENT_AUDIT_LOG", dir.join("audit.jsonl"));
            dir
        })
    }

    fn audit_log() -> String {
        std::fs::read_to_string(stubs().join("audit.jsonl")).unwrap_or_default()
    }

    /// The router over `new_state`, and a signed-in session's cookie.
    fn app(token: Option<&str>, notes: &str) -> (Router, String) {
        app_on(token, notes, Arc::new(sites::Sites::none()))
    }

    /// `app` over a site list.
    pub(super) fn app_on(
        token: Option<&str>,
        notes: &str,
        sites: Arc<sites::Sites>,
    ) -> (Router, String) {
        let (events, _) = broadcast::channel(16);
        let (stop, stopping) = watch::channel(false);
        std::mem::forget(stop);
        let sessions =
            auth::Sessions::at(stubs().join(format!("sessions-{}", auth::random_hex(6).unwrap())));
        let cookie = format!(
            "{}={}",
            auth::SESSION_COOKIE,
            sessions.create("kblack0610").unwrap()
        );
        let state = Arc::new(new_state(
            auth::OAuth::for_test(BASE),
            sessions,
            sites,
            phone::Config::new(
                token.map(String::from),
                &stubs().join(notes).to_string_lossy(),
            ),
            events,
            stopping,
            WatchOff::default(),
        ));
        (router(state), cookie)
    }

    async fn call(
        app: &Router,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        peer: Option<&str>,
        body: &str,
    ) -> (StatusCode, String) {
        let mut req = Request::builder().method(method).uri(path);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        if !body.is_empty() {
            req = req.header("content-type", "application/json");
        }
        let mut req = req.body(axum::body::Body::from(body.to_string())).unwrap();
        if let Some(p) = peer {
            let a: SocketAddr = p.parse().unwrap();
            req.extensions_mut().insert(ConnectInfo(a));
        }
        let res = app.clone().oneshot(req).await.unwrap();
        let code = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
            .await
            .unwrap();
        (code, String::from_utf8_lossy(&bytes).into_owned())
    }

    fn bearer() -> String {
        format!("Bearer {TOKEN}")
    }

    #[tokio::test]
    async fn the_token_reads_and_writes_the_phone_list_from_the_lan() {
        let (app, _) = app(Some(TOKEN), "ok");
        let auth = [("authorization", bearer())];
        let h: Vec<(&str, &str)> = auth.iter().map(|(k, v)| (*k, v.as_str())).collect();
        for peer in [LAN, POD, "127.0.0.1:1"] {
            let (code, body) = call(&app, "GET", "/api/phone", &h, Some(peer), "").await;
            assert_eq!(code, StatusCode::OK, "{peer}");
            let v: serde_json::Value = serde_json::from_str(&body).unwrap();
            assert_eq!(v["items"][0]["text"], "buy milk");
        }
        for (path, body, said) in [
            ("add", r#"{"text":"  call mum "}"#, "phone add call mum"),
            (
                "done",
                r#"{"line":"buy milk"}"#,
                "phone done --exact buy milk",
            ),
            (
                "undo",
                r#"{"line":"buy milk"}"#,
                "phone undo --exact buy milk",
            ),
            ("rm", r#"{"line":"buy milk"}"#, "phone rm --exact buy milk"),
            (
                "edit",
                r#"{"line":"buy milk","new":"buy oat milk"}"#,
                "phone edit --exact buy milk buy oat milk",
            ),
        ] {
            let (code, out) = call(
                &app,
                "POST",
                &format!("/api/phone/{path}"),
                &h,
                Some(LAN),
                body,
            )
            .await;
            assert_eq!(code, StatusCode::OK, "{path}: {out}");
            let v: serde_json::Value = serde_json::from_str(&out).unwrap();
            assert_eq!(
                (v["ok"].as_bool(), v["message"].as_str()),
                (Some(true), Some(said))
            );
        }
        // The token is no session, so each write is recorded under its own actor.
        let log = audit_log();
        assert!(
            log.contains(r#""actor":"ha-token""#) && log.contains("phone.added"),
            "{log}"
        );
    }

    #[tokio::test]
    async fn the_token_opens_nothing_else_and_nothing_else_opens_the_phone_routes() {
        let (app, cookie) = app(Some(TOKEN), "ok");
        let b = bearer();
        let key = [("authorization", b.as_str())];
        for (method, path) in [
            ("GET", "/api/focus"),
            ("GET", "/api/outbox"),
            ("GET", "/api/agents"),
            ("GET", "/widget.json"),
            ("POST", "/api/send"),
            ("POST", "/widget/push-send"),
        ] {
            let (code, _) = call(&app, method, path, &key, Some(LAN), "").await;
            assert_eq!(
                code,
                StatusCode::UNAUTHORIZED,
                "{method} {path} took the phone token"
            );
        }
        // No token, a wrong one, the widget key's place in the same header, and no cookie.
        for h in [
            vec![],
            vec![("authorization", "Bearer nope")],
            vec![(
                "authorization",
                "Bearer 0123456789abcdef0123456789abcdef0123456789abcdee",
            )],
            vec![("authorization", "Basic abc")],
        ] {
            let (code, _) = call(&app, "GET", "/api/phone", &h, Some(LAN), "").await;
            assert_eq!(code, StatusCode::UNAUTHORIZED, "{h:?}");
        }
        // With no token set, no bearer is a key, not even the empty one.
        let (open, _) = app_without_token();
        for v in ["Bearer ", &bearer()] {
            let (code, _) = call(
                &open,
                "GET",
                "/api/phone",
                &[("authorization", v)],
                Some(LAN),
                "",
            )
            .await;
            assert_eq!(code, StatusCode::UNAUTHORIZED, "{v:?}");
        }
        // A session opens them from anywhere, as it opens every route, even one that carries a refused token.
        let both = [
            ("cookie", cookie.as_str()),
            ("authorization", b.as_str()),
            ("cf-connecting-ip", "203.0.113.7"),
        ];
        let (code, _) = call(&app, "GET", "/api/phone", &both, Some(LAN), "").await;
        assert_eq!(code, StatusCode::OK);
        // A session opens them from anywhere, as it opens every route.
        let (code, _) = call(
            &app,
            "GET",
            "/api/phone",
            &[("cookie", &cookie)],
            Some("8.8.8.8:1"),
            "",
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        let own = [("cookie", cookie.as_str()), ("origin", BASE)];
        let body = r#"{"text":"x"}"#;
        let (code, _) = call(&app, "POST", "/api/phone/add", &own, None, body).await;
        assert_eq!(code, StatusCode::OK);
        let (code, _) = call(
            &app,
            "POST",
            "/api/phone/add",
            &[("cookie", &cookie)],
            None,
            body,
        )
        .await;
        assert_eq!(code, StatusCode::FORBIDDEN, "a cookie write with no Origin");
    }

    fn app_without_token() -> (Router, String) {
        app(None, "ok")
    }

    #[tokio::test]
    async fn the_token_is_refused_off_the_lan_and_from_another_origin() {
        let (app, _) = app(Some(TOKEN), "ok");
        let b = bearer();
        let key = [("authorization", b.as_str())];
        let tunnel = [
            ("authorization", b.as_str()),
            ("cf-connecting-ip", "203.0.113.7"),
        ];
        for (h, peer) in [
            (&tunnel[..], Some(LAN)),
            (&tunnel[..], Some("127.0.0.1:1")),
            (&key[..], Some("203.0.113.7:5000")),
            (&key[..], Some("[2606:4700::1]:5000")),
            (&key[..], None),
        ] {
            let (code, _) = call(&app, "GET", "/api/phone", h, peer, "").await;
            assert_eq!(code, StatusCode::FORBIDDEN, "{h:?} {peer:?}");
        }
        // A proxy that relays a public client is a LAN peer, so the client it names counts.
        for fwd in [
            ("x-forwarded-for", "203.0.113.7"),
            ("x-forwarded-for", "192.168.7.7, 8.8.8.8x"),
            ("x-real-ip", "nope"),
        ] {
            let h = [("authorization", b.as_str()), fwd];
            let (code, _) = call(&app, "GET", "/api/phone", &h, Some(POD), "").await;
            assert_eq!(code, StatusCode::FORBIDDEN, "{fwd:?}");
        }
        // The ingress names the LAN client, which is fine.
        let h = [
            ("authorization", b.as_str()),
            ("x-forwarded-for", "192.168.7.7"),
        ];
        let (code, _) = call(&app, "GET", "/api/phone", &h, Some(POD), "").await;
        assert_eq!(code, StatusCode::OK);
        let body = r#"{"text":"x"}"#;
        let (code, _) = call(&app, "POST", "/api/phone/add", &tunnel, Some(LAN), body).await;
        assert_eq!(code, StatusCode::FORBIDDEN);
        // same_origin runs first: a write naming another site is refused with the right token too.
        let evil = [
            ("authorization", b.as_str()),
            ("origin", "https://evil.example"),
        ];
        let (code, _) = call(&app, "POST", "/api/phone/add", &evil, Some(LAN), body).await;
        assert_eq!(code, StatusCode::FORBIDDEN);
        let own = [("authorization", b.as_str()), ("origin", BASE)];
        let (code, _) = call(&app, "POST", "/api/phone/add", &own, Some(LAN), body).await;
        assert_eq!(code, StatusCode::OK);
    }

    #[tokio::test]
    async fn a_line_that_moved_is_a_409_and_a_cli_failure_a_502() {
        let b = bearer();
        let key = [("authorization", b.as_str())];
        let line = r#"{"line":"buy milk"}"#;
        let (miss, _) = app(Some(TOKEN), "miss");
        let (code, body) = call(&miss, "POST", "/api/phone/done", &key, Some(LAN), line).await;
        assert_eq!(
            (code, body.as_str()),
            (StatusCode::CONFLICT, "no such item")
        );
        let (fail, _) = app(Some(TOKEN), "fail");
        let (code, body) = call(&fail, "POST", "/api/phone/done", &key, Some(LAN), line).await;
        assert_eq!((code, body.as_str()), (StatusCode::BAD_GATEWAY, "boom"));
        let (code, _) = call(&fail, "GET", "/api/phone", &key, Some(LAN), "").await;
        assert_eq!(code, StatusCode::BAD_GATEWAY);
        // A `notes` that is not there is a 502 too, never a panic.
        let (gone, _) = app(Some(TOKEN), "no-such-notes");
        let (code, _) = call(&gone, "GET", "/api/phone", &key, Some(LAN), "").await;
        assert_eq!(code, StatusCode::BAD_GATEWAY);
    }

    #[tokio::test]
    async fn a_body_the_route_does_not_take_never_reaches_notes() {
        let (app, _) = app(Some(TOKEN), "fail");
        let b = bearer();
        let key = [("authorization", b.as_str())];
        for (path, body, want) in [
            (
                "add",
                r#"{"text":"x","extra":1}"#,
                StatusCode::UNPROCESSABLE_ENTITY,
            ),
            ("add", r#"{"text":"  "}"#, StatusCode::BAD_REQUEST),
            ("add", r#"{"text":"a\nb"}"#, StatusCode::BAD_REQUEST),
            ("done", r#"{"text":"x"}"#, StatusCode::UNPROCESSABLE_ENTITY),
            ("edit", r#"{"line":"a"}"#, StatusCode::UNPROCESSABLE_ENTITY),
            ("edit", r#"{"line":"a","new":""}"#, StatusCode::BAD_REQUEST),
        ] {
            // `fail` would answer 502, so any other answer came before the CLI ran.
            let (code, out) = call(
                &app,
                "POST",
                &format!("/api/phone/{path}"),
                &key,
                Some(LAN),
                body,
            )
            .await;
            assert_eq!(code, want, "{path} {body}: {out}");
        }
    }
}

/// The Host header picks the site: the allowlist, each site's page, the per-host sign-in and
/// write check (the plan's negative controls, `i-want-to-fully-distributed-anchor.md`).
mod hosts {
    use super::*;
    use tower::ServiceExt;

    const OPS: &str = "ops.example";

    /// The router over the test list, and a signed-in cookie.
    fn app() -> (Router, String) {
        phone_routes::app_on(
            None,
            "ok",
            Arc::new(sites::Sites::fixed(sites::TEST_LIST, "https")),
        )
    }

    /// One request: its status, `Location` and body.
    async fn send(
        app: &Router,
        method: &str,
        host: Option<&str>,
        path: &str,
        headers: &[(&str, &str)],
    ) -> (StatusCode, String, String) {
        send_body(app, method, host, path, headers, "").await
    }

    /// `send` with a request body.
    async fn send_body(
        app: &Router,
        method: &str,
        host: Option<&str>,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (StatusCode, String, String) {
        let mut req = Request::builder().method(method).uri(path);
        if let Some(h) = host {
            req = req.header("host", h);
        }
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let res = app
            .clone()
            .oneshot(req.body(axum::body::Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let code = res.status();
        let loc = res
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let body = axum::body::to_bytes(res.into_body(), 1 << 22)
            .await
            .unwrap();
        (code, loc, String::from_utf8_lossy(&body).into_owned())
    }

    #[tokio::test]
    async fn a_list_that_was_never_read_fails_closed_not_open() {
        let copy =
            std::env::temp_dir().join(format!("no-sites-{}.json", auth::random_hex(6).unwrap()));
        let sites = sites::Sites::load(Some("http://127.0.0.1:9/sites.json".into()), "https", copy);
        let (app, cookie) = phone_routes::app_on(None, "ok", Arc::new(sites));
        for host in ["hass.example", "ops.example"] {
            let (code, ..) = send(&app, "GET", Some(host), "/", &[("cookie", &cookie)]).await;
            assert_eq!(code, StatusCode::NOT_FOUND, "{host}");
        }
        // A machine route still answers: it needs no site.
        let (code, ..) = send(&app, "GET", Some("10.0.0.5:8799"), "/healthz", &[]).await;
        assert_eq!(code, StatusCode::OK);
        // Its prefix is a path boundary, not a string prefix.
        let (code, ..) = send(&app, "GET", Some("10.0.0.5"), "/healthzx", &[]).await;
        assert_eq!(code, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn the_directory_lists_the_systems_by_section_and_says_why_with_no_list() {
        let (app, cookie) = app();
        let (code, _, body) = send(
            &app,
            "GET",
            Some("kblab.example"),
            "/api/directory",
            &[("cookie", &cookie)],
        )
        .await;
        assert_eq!(code, StatusCode::OK, "{body}");
        let d: serde_json::Value = serde_json::from_str(&body).unwrap();
        let titles: Vec<&str> = d["sections"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["title"]["text"].as_str().unwrap())
            .collect();
        assert_eq!(titles, ["Public", "Agents", "Ops", "Other"]);
        assert!(!body.contains("ntfy"), "an api host is not listed: {body}");
        let (app, cookie) = phone_routes::app_on(None, "ok", Arc::new(sites::Sites::none()));
        let (code, _, body) = send(
            &app,
            "GET",
            Some("127.0.0.1:8799"),
            "/api/directory",
            &[("cookie", &cookie)],
        )
        .await;
        assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);
        assert!(body.contains("no site list set"), "{body}");
    }

    #[tokio::test]
    async fn a_host_not_in_the_list_is_a_404_and_builds_nothing() {
        let (app, cookie) = app();
        for host in [Some("hass.example"), Some("ops.example.evil"), None] {
            for path in [
                "/",
                "/login",
                "/login?next=%2Fx",
                "/api/agents",
                "/oauth/callback",
            ] {
                let (code, loc, body) = send(&app, "GET", host, path, &[("cookie", &cookie)]).await;
                assert_eq!(code, StatusCode::NOT_FOUND, "{host:?} {path}");
                assert!(
                    loc.is_empty() && !body.contains("hass.example"),
                    "{host:?} {path}"
                );
            }
        }
        // A machine's routes carry their own key and never a cookie: the probe still answers.
        let (code, ..) = send(&app, "GET", Some("10.42.0.9:8787"), "/healthz", &[]).await;
        assert_eq!(code, StatusCode::OK);
        // A listed host, port and case aside, is served.
        let (code, ..) = send(&app, "GET", Some("OPS.example:443"), "/healthz", &[]).await;
        assert_eq!(code, StatusCode::OK);
    }

    #[tokio::test]
    async fn each_host_serves_its_own_tabs_and_the_brand_goes_to_the_front() {
        let (app, cookie) = app();
        let page = |host| {
            let app = app.clone();
            let cookie = cookie.clone();
            async move {
                send(&app, "GET", Some(host), "/", &[("cookie", &cookie)])
                    .await
                    .2
            }
        };
        let ops = page(OPS).await;
        assert!(ops.contains(r#"id="tab-infra">"#), "ops shows Infra");
        assert!(
            ops.contains(r#"id="tab-flow" hidden>"#),
            "ops hides the agents' Flow"
        );
        assert!(
            ops.contains(r#"id="tab-home" hidden>"#),
            "ops hides Work's Needs you"
        );
        assert!(ops.contains(r#"<a class="kb-brand" href="https://kblab.example">kblab</a>"#));
        assert!(
            ops.contains("name=\"kb-site\"") && ops.contains("&quot;site&quot;:&quot;ops&quot;")
        );
        assert!(!ops.contains("{{"), "a placeholder was left in the page");
        let agents = page("agents.example").await;
        assert!(
            agents.contains(r#"id="tab-flow">"#) && agents.contains(r#"id="tab-infra" hidden>"#)
        );
        // The front's brand stays on its own page.
        let front = page("kblab.example").await;
        assert!(front.contains(r#"<a class="kb-brand" href="/">kblab</a>"#));
        assert!(front.contains(r#"id="tab-infra" hidden>"#));
        // Each host names its own site in the browser title; app.js `setTab` puts the tab first.
        for (body, site) in [(&ops, "Ops"), (&agents, "Agents"), (&front, "kblab")] {
            assert!(body.contains(&format!("<title>{site}</title>")), "{site}");
        }
        assert!(page("work.example").await.contains("<title>Work</title>"));
    }

    #[tokio::test]
    async fn the_site_switcher_is_the_navs_first_group_and_marks_the_open_site() {
        let (app, cookie) = app();
        let ops = send(&app, "GET", Some(OPS), "/", &[("cookie", &cookie)])
            .await
            .2;
        // One nav: the site switcher is its first group, the open site marked, and no second menu
        // (no Apps dropdown, no outside system from the list's `hosts`).
        let switcher = concat!(
            "<div class=\"kb-group\">Sites</div>\n",
            "<a class=\"kb-site\" href=\"https://kblab.example\">Overview</a>\n",
            "<a class=\"kb-site\" href=\"https://work.example\">Work</a>\n",
            "<a class=\"kb-site\" href=\"https://agents.example\">Agents</a>\n",
            "<a class=\"kb-site\" href=\"https://ops.example\" aria-current=\"true\">Ops</a>\n",
        );
        let nav = &ops[ops.find("<nav class=\"kb-nav\"").unwrap()..];
        assert!(
            nav.contains(&format!("aria-label=\"Tabs\">\n{switcher}")),
            "{nav}"
        );
        assert!(!ops.contains("kb-apps") && !ops.contains("status.example"));
        let shell = &ops[ops.find("<kb-shell").unwrap()..ops.find("</kb-shell>").unwrap()];
        assert_eq!(shell.matches("<nav").count(), 1, "one nav in the bar");
        let front = send(
            &app,
            "GET",
            Some("kblab.example"),
            "/",
            &[("cookie", &cookie)],
        )
        .await
        .2;
        // The Overview's one tab is the switcher's marked link, so its button is not listed twice.
        assert!(front.contains(
            r#"<a class="kb-site" href="https://kblab.example" aria-current="true">Overview</a>"#
        ));
        assert!(front.contains(r#"id="tab-kblab" hidden>"#));
    }

    #[tokio::test]
    async fn the_sign_in_page_names_its_own_site_on_each_host() {
        let (app, _) = app();
        for (host, site) in [
            (OPS, "Ops"),
            ("agents.example", "Agents"),
            ("work.example", "Work"),
            ("kblab.example", "kblab"),
        ] {
            // A refused callback or handoff is the sign-in page under the host's name (a signed-out
            // visit to any host but the front goes to the front: `one_sign_in_on_the_front_covers_every_host`).
            let refused = if host == "kblab.example" {
                "/oauth/callback"
            } else {
                "/oauth/handoff?code=x"
            };
            for path in [refused] {
                let body = send(&app, "GET", Some(host), path, &[]).await.2;
                assert!(
                    body.contains(&format!("<title>Sign in - {site}</title>"))
                        && body.contains(&format!("<h1>{site}</h1>")),
                    "{host} {path}: {body}"
                );
            }
            // A refused key form too.
            let origin = format!("https://{host}");
            let form = [
                ("origin", origin.as_str()),
                ("content-type", "application/x-www-form-urlencoded"),
            ];
            let (code, _, body) = send_body(
                &app,
                "POST",
                Some(host),
                "/login/key",
                &form,
                "key=wrong&next=%2F",
            )
            .await;
            assert!(code.is_client_error(), "{host}: {code}");
            assert!(
                body.contains(&format!("<title>Sign in - {site}</title>")),
                "{host} key: {body}"
            );
        }
        // With no list the page keeps the bare name.
        let (bare, _) = phone_routes::app_on(None, "ok", Arc::new(sites::Sites::none()));
        let body = send(&bare, "GET", Some("anything.example"), "/", &[])
            .await
            .2;
        assert!(body.contains("<title>Sign in - Agents</title>"), "{body}");
    }

    /// The `Set-Cookie` session id a response sets, if any.
    async fn session_set(
        app: &Router,
        host: &str,
        path: &str,
        cookie: &str,
    ) -> (StatusCode, String, Option<String>) {
        let mut req = Request::builder()
            .method("GET")
            .uri(path)
            .header("host", host);
        if !cookie.is_empty() {
            req = req.header("cookie", cookie);
        }
        let res = app
            .clone()
            .oneshot(req.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap();
        let loc = res
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string();
        let id = res
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|c| c.strip_prefix(&format!("{}=", auth::SESSION_COOKIE)))
            .map(|c| c.split(';').next().unwrap().to_string())
            .filter(|id| !id.is_empty());
        (res.status(), loc, id)
    }

    #[tokio::test]
    async fn only_the_front_runs_the_forgejo_flow_and_its_callback_is_the_one_uri() {
        let (app, _) = app();
        let (code, loc, _) = send(&app, "GET", Some("kblab.example"), "/login", &[]).await;
        assert_eq!(code, StatusCode::SEE_OTHER);
        assert!(
            loc.contains("redirect_uri=https%3A%2F%2Fkblab.example%2Foauth%2Fcallback"),
            "{loc}"
        );
        for host in [OPS, "agents.example:8443", "work.example"] {
            let (code, loc, _) = send(&app, "GET", Some(host), "/login?next=%2Fx", &[]).await;
            assert_eq!(code, StatusCode::SEE_OTHER, "{host}");
            assert!(
                loc.starts_with("https://kblab.example/handoff?to="),
                "{host}: {loc}"
            );
            assert!(loc.ends_with("&next=%2Fx"), "{host}: {loc}");
            assert!(!loc.contains("redirect_uri"), "{host}: {loc}");
        }
    }

    #[tokio::test]
    async fn one_sign_in_on_the_front_covers_every_host() {
        let (app, cookie) = app();
        // Signed out on ops: off to the front, which shows its sign-in page and comes back.
        let (code, loc, _) = send(&app, "GET", Some(OPS), "/?next=%2Fwidget%2Fsetup", &[]).await;
        assert_eq!(code, StatusCode::SEE_OTHER);
        assert_eq!(
            loc,
            "https://kblab.example/handoff?to=ops&next=%2Fwidget%2Fsetup"
        );
        let (code, _, body) = send(
            &app,
            "GET",
            Some("kblab.example"),
            "/handoff?to=ops&next=%2Fwidget%2Fsetup",
            &[],
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        assert!(body.contains("<title>Sign in - kblab</title>"), "{body}");
        assert!(
            body.contains("/login?next=%2Fhandoff%3Fto%3Dops%26next%3D%252Fwidget%252Fsetup"),
            "{body}"
        );
        // Signed in on the front: a code, bound to ops, back to ops.
        let (code, loc, _) = send(
            &app,
            "GET",
            Some("kblab.example"),
            "/handoff?to=ops&next=%2Fwidget%2Fsetup",
            &[("cookie", &cookie)],
        )
        .await;
        assert_eq!(code, StatusCode::SEE_OTHER);
        let (target, rest) = loc.split_once("/oauth/handoff?code=").unwrap();
        assert_eq!(target, "https://ops.example");
        let (code_val, next) = rest.split_once("&next=").unwrap();
        assert_eq!(next, "%2Fwidget%2Fsetup");
        let path = format!("/oauth/handoff?code={code_val}&next=%2Fwidget%2Fsetup");
        // Negative control: the code is for ops, so work refuses it, and that try spends it.
        let (code, _, id) = session_set(&app, "work.example", &path, "").await;
        assert_eq!(code, StatusCode::BAD_REQUEST);
        assert!(id.is_none());
        let (code, _, id) = session_set(&app, OPS, &path, "").await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "a spent code");
        assert!(id.is_none());
        // A fresh code works once on ops and sets ops' own session.
        let (_, loc, _) = send(
            &app,
            "GET",
            Some("kblab.example"),
            "/handoff?to=ops&next=%2Fwidget%2Fsetup",
            &[("cookie", &cookie)],
        )
        .await;
        let path = format!("/oauth/handoff?{}", loc.split_once('?').unwrap().1);
        let (code, loc, id) = session_set(&app, OPS, &path, "").await;
        assert_eq!(code, StatusCode::SEE_OTHER);
        assert_eq!(loc, "/widget/setup");
        let ops_cookie = format!("{}={}", auth::SESSION_COOKIE, id.expect("ops session"));
        let (code, ..) = send(
            &app,
            "GET",
            Some(OPS),
            "/api/agents",
            &[("cookie", &ops_cookie)],
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        let (code, _, id) = session_set(&app, OPS, &path, "").await;
        assert_eq!((code, id), (StatusCode::BAD_REQUEST, None), "a reused code");
        // Signing out on ops signs the front out too.
        let (code, ..) = send(
            &app,
            "POST",
            Some(OPS),
            "/logout",
            &[("cookie", &ops_cookie), ("origin", "https://ops.example")],
        )
        .await;
        assert_eq!(code, StatusCode::SEE_OTHER);
        let (code, ..) = send(
            &app,
            "GET",
            Some("kblab.example"),
            "/api/agents",
            &[("cookie", &cookie)],
        )
        .await;
        assert_eq!(code, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn the_front_hands_out_only_to_another_listed_site_and_only_from_itself() {
        let (app, cookie) = app();
        for (host, path) in [
            ("kblab.example", "/handoff?to=evil"),
            ("kblab.example", "/handoff?to=kblab"),
            ("kblab.example", "/handoff?to=https%3A%2F%2Fevil.example"),
            ("kblab.example", "/handoff"),
            (OPS, "/handoff?to=work"),
        ] {
            let (code, loc, body) =
                send(&app, "GET", Some(host), path, &[("cookie", &cookie)]).await;
            assert_eq!(code, StatusCode::NOT_FOUND, "{host} {path}");
            assert!(loc.is_empty() && !body.contains("evil"), "{host} {path}");
        }
        // An off-site next never leaves the target host.
        let (_, loc, _) = send(
            &app,
            "GET",
            Some("kblab.example"),
            "/handoff?to=ops&next=https%3A%2F%2Fevil.example",
            &[("cookie", &cookie)],
        )
        .await;
        assert!(
            loc.starts_with("https://ops.example/oauth/handoff?code=")
                && loc.ends_with("&next=%2F"),
            "{loc}"
        );
        // With no list there is no front: a host signs itself in as before.
        let (bare, _) = phone_routes::app_on(None, "ok", Arc::new(sites::Sites::none()));
        let (code, ..) = send(
            &bare,
            "GET",
            Some("anything.example"),
            "/handoff?to=ops",
            &[],
        )
        .await;
        assert_eq!(code, StatusCode::NOT_FOUND);
        let (code, loc, _) = send(&bare, "GET", Some("anything.example"), "/login", &[]).await;
        assert_eq!(code, StatusCode::SEE_OTHER);
        assert!(loc.contains("/login/oauth/authorize"), "{loc}");
    }

    #[tokio::test]
    async fn a_write_is_checked_against_the_exact_host_it_is_sent_to() {
        let (app, cookie) = app();
        let post = |host, origin| {
            let app = app.clone();
            let cookie = cookie.clone();
            async move {
                send(
                    &app,
                    "POST",
                    Some(host),
                    "/logout",
                    &[("cookie", &cookie), ("origin", origin)],
                )
                .await
                .0
            }
        };
        assert_eq!(
            post(OPS, "https://ops.example").await,
            StatusCode::SEE_OTHER
        );
        // Same-site siblings, and a host the list does not name, are other origins.
        for o in [
            "https://agents.example",
            "https://hass.example",
            "https://ops.example.evil",
            "http://ops.example",
        ] {
            assert_eq!(post(OPS, o).await, StatusCode::FORBIDDEN, "{o}");
        }
        // The cookie on a write with no Origin is refused on every host, as before.
        let (code, ..) = send(&app, "POST", Some(OPS), "/logout", &[("cookie", &cookie)]).await;
        assert_eq!(code, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn with_no_list_every_host_serves_every_tab_as_before() {
        let (app, cookie) = phone_routes::app_on(None, "ok", Arc::new(sites::Sites::none()));
        let (code, _, body) = send(
            &app,
            "GET",
            Some("anything.example"),
            "/",
            &[("cookie", &cookie)],
        )
        .await;
        assert_eq!(code, StatusCode::OK);
        assert!(body.contains(r#"id="tab-infra">"#) && body.contains(r#"id="tab-flow">"#));
        assert!(!body.contains(r#"id="tab-infra" hidden"#) && !body.contains(">Sites</div>"));
        assert!(body.contains(r#"<h1 class="kb-brand">Agents</h1>"#));
        assert!(body.contains("<title>Agents</title>"));
    }
}
