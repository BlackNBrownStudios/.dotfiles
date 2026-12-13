//! `GET /healthz/phone`: how the HA token fared since the start, read with no key (ar-9033).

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
