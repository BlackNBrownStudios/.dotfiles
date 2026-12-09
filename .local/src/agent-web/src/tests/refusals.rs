//! The refusals a page's write can meet: where writes are accepted from, the audit of one with no
//! session, and a send with no `t`.

use super::*;

#[tokio::test]
async fn a_refused_write_says_where_writes_are_accepted_from_and_is_marked_for_the_audit() {
    use tower::ServiceExt;
    let app = guard_writes(
        Router::new().route("/w", get(|| async { "ok" }).post(|| async { "ok" })),
        BASE,
    );
    let req = Request::builder()
        .method("POST")
        .uri("/w")
        .header("origin", "http://hass.example")
        .body(axum::body::Body::empty())
        .unwrap();
    let res = app.oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let seen = res
        .extensions()
        .get::<crate::hosts::Refused>()
        .expect("marked")
        .origin
        .clone();
    assert_eq!(seen, "http://hass.example");
    let body = axum::body::to_bytes(res.into_body(), 4096).await.unwrap();
    let body = String::from_utf8_lossy(&body);
    assert!(
        body.contains("http://hass.example") && body.contains(BASE),
        "{body}"
    );
    // Negative control: a write from the page's own origin is not marked.
    let app = guard_writes(Router::new().route("/w", post(|| async { "ok" })), BASE);
    let own = Request::builder()
        .method("POST")
        .uri("/w")
        .header("origin", BASE)
        .body(axum::body::Body::empty())
        .unwrap();
    assert!(app
        .oneshot(own)
        .await
        .unwrap()
        .extensions()
        .get::<crate::hosts::Refused>()
        .is_none());
}

#[test]
fn a_write_refused_with_no_session_is_recorded_with_its_origin() {
    let e = audit::refused(
        &Method::POST,
        "/api/action/item-cancel",
        "http://hass.example",
        StatusCode::FORBIDDEN,
    );
    assert_eq!(
        (e.actor.as_str(), e.action.as_str(), e.target.as_str()),
        ("unsigned", "write.refused", "POST /api/action/item-cancel")
    );
    assert_eq!(e.to, serde_json::json!({"origin": "http://hass.example"}));
    assert!(e.outcome.starts_with("failed: 403"), "{}", e.outcome);
}

#[tokio::test]
async fn a_send_with_no_t_is_a_400_that_names_it() {
    assert!(serde_json::from_str::<SendBody>("{}").is_ok());
    let (code, msg) = send(Json(
        serde_json::from_str::<SendBody>(r#"{"key":"Escape"}"#).unwrap(),
    ))
    .await
    .unwrap_err();
    assert_eq!(code, StatusCode::BAD_REQUEST);
    assert!(msg.contains("send needs t"), "{msg}");
}

#[test]
fn a_flood_of_the_same_refused_write_is_recorded_once() {
    assert!(audit::first_refusal("POST /w http://flood.example"));
    assert!(!audit::first_refusal("POST /w http://flood.example"));
    assert!(
        audit::first_refusal("POST /w http://other.example"),
        "another origin is its own"
    );
}
