//! The Bar phone widget over HTTP: one section of status pills, behind the widget key.

use super::*;
use axum::http::header;

#[test]
fn bar_widget_http_runs_with_an_isolated_widget_key() {
    let dir = std::env::temp_dir().join(format!("agent-web-bar-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("agent-web")).unwrap();
    std::fs::write(dir.join("agent-web/widget.token"), "bar-test-key").unwrap();
    let status = fleet_base::status(
        std::process::Command::new(fleet_base::checkout::own_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "tests::widget_bar::bar_widget_http_child",
            ])
            .env("XDG_CONFIG_HOME", &dir),
    )
    .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    assert!(status.success());
}

#[tokio::test(start_paused = true)]
#[ignore = "runs in the isolated process above"]
async fn bar_widget_http_child() {
    use axum::{body::Body, routing::get, Router};
    use std::sync::Arc;
    use tower::ServiceExt;

    // Keep the read cold without launching readers; the request takes the reading cards at WAIT.
    let _flight = crate::cards::FLIGHT.lock().await;
    let sessions = auth::Sessions::at(auth::config_dir().join("test-sessions.json"));
    let state = Arc::new(crate::tests::state(
        sessions,
        Arc::new(crate::sites::Sites::none()),
        crate::phone::Config::new(None, "unused"),
    ));
    let app = Router::new()
        .route("/widget.json", get(crate::widget::doc))
        .with_state(state);
    let request = |key| {
        axum::http::Request::builder()
            .uri("/widget.json?cards=bar&figures=true")
            .header(header::AUTHORIZATION, format!("Bearer {key}"))
            .body(Body::empty())
            .unwrap()
    };
    let refused = app.clone().oneshot(request("wrong-key")).await.unwrap();
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    let response = app.oneshot(request("bar-test-key")).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let document: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_bar_document(&document);
}

fn assert_bar_document(document: &serde_json::Value) {
    let sections = document["sections"].as_array().unwrap();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0]["id"], "bar");
    let pills = sections[0]["items"].as_array().unwrap();
    assert!(pills.iter().all(|p| p["kind"] == "pill"));
    let values: Vec<_> = pills
        .iter()
        .map(|p| {
            (
                p["label"].as_str().unwrap(),
                p["value"].as_str().unwrap(),
                p["level"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        values,
        [
            ("Health", "-", "neutral"),
            ("Providers", "-", "neutral"),
            ("Needs you", "-", "neutral"),
            ("Inbox", "?", "warn"),
            ("Projects", "-", "neutral"),
            ("Up next", "?", "warn"),
            ("Running", "?", "warn"),
            ("CI", "-", "neutral"),
            ("Done today", "?", "warn"),
            ("Trader", "-", "neutral")
        ]
    );
}
