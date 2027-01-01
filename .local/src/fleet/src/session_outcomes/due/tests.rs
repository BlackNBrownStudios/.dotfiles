use super::*;

const NOW: f64 = 1_792_454_400.0;

fn v(s: &str) -> Value {
    json::parse(s).unwrap_or_else(|| panic!("not JSON: {s}"))
}

/// The due rows of `text` with final after 3 days and the rework window at 14.
fn due(text: &str, seen: &str, all: bool, landed: &str) -> Vec<Value> {
    let when = When {
        now: NOW,
        days: 3.0,
        verify_days: 14.0,
    };
    due_rows(text, v(seen).items(), all, &v(landed), &when)
}

fn session(days_ago: f64) -> String {
    let updated = NOW - days_ago * DAY;
    format!(r#"{{"session_id":"s","updated":{updated}}}"#)
}

/// The row an earlier run wrote for `session(days_ago)`, with `more` fields.
fn row(days_ago: f64, more: &str) -> String {
    let updated = NOW - days_ago * DAY;
    format!(r#"[{{"session_id":"s","updated_epoch":{updated},{more}}}]"#)
}

#[test]
fn a_session_on_two_lines_is_due_once_by_its_newest_stop() {
    let text = format!(
        "{}\nnot json\n{{\"session_id\":\"\"}}\n{}\n{}\n",
        r#"{"session_id":"s","updated":100,"project":"old"}"#,
        r#"{"session_id":"s","updated":200,"project":"new"}"#,
        r#"{"session_id":"t","project":"no-stop"}"#,
    );
    let got = due(&text, "[]", false, "{}");
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].at("project").text(), "new");
    assert_eq!(got[0].at("final").to_json(), "true");
    assert_eq!(got[0].at("queue_landed").to_json(), "[]");
}

#[test]
fn a_backfilled_row_answers_for_the_stop_it_repairs_in_either_order() {
    let (stop, filled) = (
        r#"{"session_id":"s","updated":200}"#,
        r#"{"session_id":"s","updated":200,"backfilled":300,"cost_usd":2}"#,
    );
    for text in [format!("{stop}\n{filled}"), format!("{filled}\n{stop}")] {
        let got = due(&text, "[]", false, "{}");
        assert_eq!((got.len(), got[0].at("cost_usd").f()), (1, 2.0));
    }
    let later = r#"{"session_id":"s","updated":250}"#;
    let got = due(&format!("{later}\n{filled}"), "[]", false, "{}");
    assert_eq!(got[0].at("updated").f(), 250.0);
}

#[test]
fn an_observed_session_is_due_again_when_it_went_on_or_turned_final() {
    let is_due = |days: f64, seen: &str| !due(&session(days), seen, false, "{}").is_empty();
    assert!(!is_due(1.0, &row(1.0, r#""final":false"#)));
    assert!(is_due(1.0, &row(1.5, r#""final":false"#)));
    assert!(is_due(4.0, &row(4.0, r#""final":false"#)));
    assert!(!is_due(4.0, &row(4.0, r#""final":true"#)));
    let seen = row(
        4.0,
        r#""final":true,"class":{"size":"s"},"harness":"claude""#,
    );
    let all = due(&session(4.0), &seen, true, "{}");
    assert_eq!(all[0].at("prior_class").to_json(), r#"{"size":"s"}"#);
    assert_eq!(all[0].at("prior_harness").text(), "claude");
    assert_eq!(*all[0].at("prior_system"), Value::Null);
}

#[test]
fn a_session_that_merged_is_read_once_more_when_its_rework_window_has_passed() {
    let is_due =
        |days: f64, more: &str| !due(&session(days), &row(days, more), false, "{}").is_empty();
    let merged = r#""final":true,"prs_merged":1,"rework_settled":false"#;
    assert!(!is_due(13.0, merged));
    assert!(is_due(14.0, merged));
    assert!(!is_due(17.0, merged)); // past the slack: never read back forever
    assert!(!is_due(
        15.0,
        r#""final":true,"prs_merged":1,"rework_settled":true"#
    ));
    assert!(!is_due(15.0, r#""final":true,"prs_merged":0"#));
}

#[test]
fn a_pr_the_queue_credits_since_makes_a_session_due_once() {
    let landed = r#"{"s":{"landed":["old-owner/repo#7"]}}"#;
    let is_due = |more: &str| {
        let seen = row(1.0, &format!(r#""final":false,{more}"#));
        !due(&session(1.0), &seen, false, landed).is_empty()
    };
    assert!(is_due(r#""landed":[]"#));
    assert!(!is_due(r#""landed":["old-owner/repo#7"]"#));
    // a row from before `landed`: matched by repo name and number, under any owner
    assert!(!is_due(r#""prs":[{"repo":"new-owner/Repo","number":7}]"#));
    assert!(is_due(r#""prs":[{"repo":"new-owner/repo","number":8}]"#));
}
