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
