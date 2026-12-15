//! `GET /healthz/phone`: how the HA token fared since the start (ar-9033), and `GET /healthz/restarts`:
//! the stop record and the cgroup oom_kill count (ar-9579), both read with no key.

use super::phone_routes::{app, app_without_token, bearer, call, LAN, TOKEN};
use super::*;

/// `/healthz/phone` as a watch reads it: no key, no cookie, no peer.
async fn health(app: &Router) -> serde_json::Value {
    let (code, body) = call(app, "GET", "/healthz/phone", &[], None, "").await;
    assert_eq!(code, StatusCode::OK);
    assert!(
        !body.contains(TOKEN) && !body.to_lowercase().contains("bearer"),
        "the health body holds a credential: {body}"
    );
    serde_json::from_str(&body).unwrap()
}

#[tokio::test]
async fn the_health_route_needs_no_key_and_starts_empty() {
    let (app, _) = app(Some(TOKEN), "ok");
    let h = health(&app).await;
    assert_eq!(h["token_set"], true);
    for k in ["last_ok_secs", "last_401_secs", "last_403_secs"] {
        assert!(h[k].is_null(), "{k} before any call: {h}");
    }
    assert!(h["uptime_secs"].is_u64());
    let (open, _) = app_without_token();
    assert_eq!(health(&open).await["token_set"], false);
}

#[tokio::test]
async fn the_health_route_counts_an_accepted_token_a_wrong_bearer_and_an_off_lan_token() {
    let (app, cookie) = app(Some(TOKEN), "ok");
    let b = bearer();
    let key = [("authorization", b.as_str())];
    let (code, _) = call(&app, "GET", "/api/phone", &key, Some(LAN), "").await;
    assert_eq!(code, StatusCode::OK);
    let h = health(&app).await;
    assert!(h["last_ok_secs"].is_u64(), "{h}");
    assert_eq!(h["ok_count"], 1);
    assert!(
        h["last_401_secs"].is_null() && h["last_403_secs"].is_null(),
        "{h}"
    );

    let wrong = [("authorization", "Bearer not-the-token-not-the-token")];
    let (code, _) = call(&app, "GET", "/api/phone", &wrong, Some(LAN), "").await;
    assert_eq!(code, StatusCode::UNAUTHORIZED);
    let h = health(&app).await;
    assert!(h["last_401_secs"].is_u64(), "{h}");
    assert_eq!(h["count_401"], 1);
    assert!(h["last_403_secs"].is_null(), "{h}");

    let tunnel = [
        ("authorization", b.as_str()),
        ("cf-connecting-ip", "203.0.113.7"),
    ];
    let (code, _) = call(&app, "GET", "/api/phone", &tunnel, Some(LAN), "").await;
    assert_eq!(code, StatusCode::FORBIDDEN);
    // The same token from a public peer is a second refusal; a session that rides along
    // opens the route but the token was still refused.
    let both = [
        ("cookie", cookie.as_str()),
        ("authorization", b.as_str()),
        ("cf-connecting-ip", "203.0.113.7"),
    ];
    let (code, _) = call(&app, "GET", "/api/phone", &both, Some(LAN), "").await;
    assert_eq!(code, StatusCode::OK);
    let h = health(&app).await;
    assert!(h["last_403_secs"].is_u64(), "{h}");
    assert_eq!(
        (
            h["ok_count"].as_u64(),
            h["count_401"].as_u64(),
            h["count_403"].as_u64()
        ),
        (Some(1), Some(1), Some(2))
    );
}

#[tokio::test]
async fn a_request_with_no_bearer_or_a_session_counts_nothing() {
    let (app, cookie) = app(Some(TOKEN), "ok");
    // A bare probe, a scanner, a non-bearer scheme: refused, and not drift.
    for h in [vec![], vec![("authorization", "Basic abc")]] {
        let (code, _) = call(&app, "GET", "/api/phone", &h, Some(LAN), "").await;
        assert_eq!(code, StatusCode::UNAUTHORIZED, "{h:?}");
    }
    // A bearer off the LAN is noise, not HA drifting.
    let b = [("authorization", "Bearer not-the-token-not-the-token")];
    let (code, _) = call(&app, "GET", "/api/phone", &b, Some("203.0.113.7:5000"), "").await;
    assert_eq!(code, StatusCode::UNAUTHORIZED);
    // A session with a stale bearer is let in, so no token was refused.
    let h = [
        ("cookie", cookie.as_str()),
        ("authorization", "Bearer not-the-token-not-the-token"),
    ];
    let (code, _) = call(&app, "GET", "/api/phone", &h, Some(LAN), "").await;
    assert_eq!(code, StatusCode::OK);
    // Reading the health route is no phone call.
    let h = health(&app).await;
    for k in ["ok_count", "count_401", "count_403"] {
        assert_eq!(h[k], 0, "{k}: {h}");
    }
    for k in ["last_ok_secs", "last_401_secs", "last_403_secs"] {
        assert!(h[k].is_null(), "{k}: {h}");
    }
}

/// `/healthz/restarts` over a fixture record (`None`: no file) and a cgroup whose
/// `memory.events` holds `events` (`None`: the file is not there).
fn restarts_app(record: Option<&str>, events: Option<&str>) -> Router {
    // Under the phone tests' one scratch dir, not a dir of its own per call.
    let dir =
        super::phone_routes::stubs().join(format!("restarts-{}", auth::random_hex(6).unwrap()));
    let unit = dir.join("cg/user.slice/agent-web.service");
    std::fs::create_dir_all(&unit).unwrap();
    let exits = dir.join("agent-web.service.jsonl");
    if let Some(r) = record {
        std::fs::write(&exits, r).unwrap();
    }
    if let Some(e) = events {
        std::fs::write(unit.join("memory.events"), e).unwrap();
    }
    let cgroup = dir.join("cgroup");
    std::fs::write(&cgroup, "0::/user.slice/agent-web.service\n").unwrap();
    let sessions = auth::Sessions::at(dir.join("sessions"));
    let mut st = state(
        sessions,
        Arc::new(sites::Sites::none()),
        phone::Config::new(None, "notes"),
    );
    st.restarts = restarts::Sources::at(exits, cgroup, dir.join("cg"));
    router(Arc::new(st))
}

/// `/healthz/restarts` as a watch reads it: no key, no cookie, no peer.
async fn restarts(app: &Router) -> serde_json::Value {
    let (code, body) = call(app, "GET", "/healthz/restarts", &[], None, "").await;
    assert_eq!(code, StatusCode::OK, "{body}");
    assert!(
        !body.contains("/user.slice"),
        "the body names a path: {body}"
    );
    serde_json::from_str(&body).unwrap()
}

/// A record line `hours` ago, as `agent-web-exit` writes it.
fn line(hours: i64, host: &str, event: &str, result: &str, reason: Option<&str>) -> String {
    let at = (chrono::Utc::now() - chrono::TimeDelta::hours(hours))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string();
    if event == "start" {
        return serde_json::json!({"at": at, "host": host, "event": "start"}).to_string();
    }
    let (code, status) = match result {
        "success" => ("exited", "0"),
        _ => ("killed", "KILL"),
    };
    serde_json::json!({"at": at, "host": host, "event": "stop", "result": result,
        "code": code, "status": status, "reason": reason})
    .to_string()
}

const EVENTS: &str = "low 0\nhigh 0\nmax 4\noom 1\noom_kill 1\noom_group_kill 0\n";

#[tokio::test]
async fn the_restart_route_needs_no_key_and_tells_a_planned_stop_from_an_unplanned_one() {
    let autopull = Some("autopull: new agent-web");
    // Two hosts interleaved, as store-sync's union merge leaves them; each host's own lines in
    // the order it wrote them, and a restart's stop and start in the same second.
    let record = [
        line(310, "razer", "start", "", None),
        line(300, "razer", "stop", "signal", None), // older than the window
        line(48, "razer", "stop", "success", autopull),
        line(48, "razer", "start", "", None),
        line(40, "hp-victus", "start", "", None), // its host's first line: no missed stop
        line(20, "razer", "stop", "signal", None),
        line(19, "razer", "start", "", None),
        line(10, "razer", "stop", "oom-kill", None),
        line(9, "razer", "start", "", None),
        line(2, "razer", "start", "", None), // a start after a start: a missed stop
        "not a record line".to_string(),
    ]
    .join("\n");
    let h = restarts(&restarts_app(Some(&record), Some(EVENTS))).await;
    assert_eq!(h["recorded"], true, "{h}");
    assert_eq!(
        (
            h["stops_7d"].as_u64(),
            h["unplanned_7d"].as_u64(),
            h["unrecorded_7d"].as_u64(),
            h["skipped_lines"].as_u64(),
        ),
        (Some(3), Some(2), Some(1), Some(1)),
        "{h}"
    );
    let last = &h["last_stop"];
    assert_eq!(
        (&last["result"], &last["planned"], &last["host"]),
        (&"oom-kill".into(), &false.into(), &"razer".into()),
        "{h}"
    );
    assert!(last["reason"].is_null(), "{h}");
    assert_eq!(h["oom_kill"], 1, "{h}");
    assert!(h["up_secs"].is_u64(), "{h}");

    // The autopull restart, last, reads planned with its reason.
    let record = [
        line(3, "razer", "start", "", None),
        line(1, "razer", "stop", "success", autopull),
    ]
    .join("\n");
    let h = restarts(&restarts_app(Some(&record), Some(EVENTS))).await;
    let last = &h["last_stop"];
    assert_eq!(last["planned"], true, "{h}");
    assert_eq!(last["reason"], "autopull: new agent-web", "{h}");
    assert_eq!(
        (h["stops_7d"].as_u64(), h["unplanned_7d"].as_u64()),
        (Some(1), Some(0))
    );
}

#[tokio::test]
async fn a_missing_record_is_unrecorded_and_an_unreadable_cgroup_has_no_oom_count() {
    let h = restarts(&restarts_app(None, None)).await;
    assert_eq!(h["recorded"], false, "{h}");
    assert!(h["record_error"].is_null(), "no record is no error: {h}");
    for k in ["stops_7d", "unplanned_7d", "unrecorded_7d", "skipped_lines"] {
        assert_eq!(h[k], 0, "{k}: {h}");
    }
    assert!(h["last_stop"].is_null(), "{h}");
    assert!(h["oom_kill"].is_null(), "{h}");
    // A memory.events with no oom_kill line is unread too, never a zero.
    let h = restarts(&restarts_app(Some(""), Some("low 0\nhigh 0\n"))).await;
    assert_eq!(h["recorded"], true, "{h}");
    assert!(h["oom_kill"].is_null(), "{h}");
}
