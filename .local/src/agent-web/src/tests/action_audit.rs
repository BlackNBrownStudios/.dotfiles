//! A row posted to `/api/action/{name}` is recorded once, by the action table.

use super::phone_routes::{app, audit_log, call};
use super::BASE;
use axum::http::StatusCode;

#[tokio::test]
async fn a_posted_row_writes_one_line_from_the_action_table_and_none_from_the_layer() {
    let (app, cookie) = app(None, "ok");
    let own = [("cookie", cookie.as_str()), ("origin", BASE)];
    // A row refused before it runs: the table records it, once, as the signed-in login.
    let (code, said) = call(
        &app,
        "POST",
        "/api/action/item-return",
        &own,
        None,
        r#"{"why":"probe-row-1","confirm":true}"#,
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST, "{said}");
    let (code, _) = call(
        &app,
        "POST",
        "/api/action/no-such-row",
        &own,
        None,
        r#"{"why":"probe-gone-1"}"#,
    )
    .await;
    assert_eq!(code, StatusCode::BAD_REQUEST);
    let log = audit_log();
    let lines = |m: &str| -> Vec<serde_json::Value> {
        log.lines()
            .filter(|l| l.contains(m))
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    };
    let row = lines("probe-row-1");
    assert_eq!(row.len(), 1, "{log}");
    assert_eq!(
        (
            row[0]["action"].as_str(),
            row[0]["actor"].as_str(),
            row[0]["via"].as_str()
        ),
        (Some("item.returned"), Some("kblack0610"), Some("web"))
    );
    assert!(row[0]["outcome"].as_str().unwrap().starts_with("failed: "));
    let gone = lines("probe-gone-1");
    assert_eq!(gone.len(), 1, "{log}");
    assert_eq!(gone[0]["action"], "action.refused");
}

#[tokio::test]
async fn ask_and_proposal_rows_refuse_bad_inputs_and_replace_the_old_routes() {
    let (app, cookie) = app(None, "ok");
    let own = [("cookie", cookie.as_str()), ("origin", BASE)];
    for (row, body) in [
        (
            "ask-answer",
            r#"{"target":"probe-ask-answer","answer":" \n "}"#,
        ),
        (
            "ask-answer",
            r#"{"target":"probe-ask-author","answer":"yes","by":"human"}"#,
        ),
        ("ask-park", r#"{"target":"probe-ask-park","unpak":"1"}"#),
        ("ask-unpark", r#"{"target":"../probe-ask-unpark"}"#),
        ("proposal-accept", r#"{"target":"probe-proposal-accept"}"#),
        ("proposal-reject", r#"{"target":"probe-proposal-reject"}"#),
    ] {
        let (code, said) = call(
            &app,
            "POST",
            &format!("/api/action/{row}"),
            &own,
            None,
            body,
        )
        .await;
        assert_eq!(code, StatusCode::BAD_REQUEST, "{row}: {said}");
    }
    for path in [
        "/api/asks/answer",
        "/api/asks/park",
        "/api/proposals/accept",
        "/api/proposals/reject",
    ] {
        let (code, _) = call(&app, "POST", path, &own, None, "{}").await;
        assert_eq!(code, StatusCode::NOT_FOUND, "{path}");
    }
    let log = audit_log();
    for (target, action) in [
        ("probe-ask-answer", "ask.answered"),
        ("probe-ask-park", "ask.parked"),
        ("probe-ask-unpark", "ask.unparked"),
        ("probe-proposal-accept", "proposal.accepted"),
        ("probe-proposal-reject", "proposal.rejected"),
    ] {
        let entries: Vec<serde_json::Value> = log
            .lines()
            .filter(|l| l.contains(target))
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(entries.len(), 1, "{target}: {log}");
        assert_eq!(entries[0]["action"], action);
        assert_eq!(entries[0]["actor"], "kblack0610");
    }
}
