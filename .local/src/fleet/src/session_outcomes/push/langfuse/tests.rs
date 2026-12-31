use super::*;
use fleet_base::json;
use fleet_base::test_util::{write, Scratch};
use std::os::unix::fs::PermissionsExt;

fn v(text: &str) -> Value {
    json::parse(text).unwrap()
}

/// A client whose curl drops the key it is given, keeps each request body in `posted` and runs
/// `answer`, a script with the body in `$body` and the answer's file in `$out`.
fn client(dir: &Path, answer: &str) -> Client {
    let curl = dir.join("curl");
    let posted = dir.join("posted").display().to_string();
    write(
        &curl,
        &format!(
            r#"#!/usr/bin/env bash
cat >/dev/null
while [ $# -gt 0 ]; do
  case "$1" in -o) out=$2; shift ;; --data-binary) body=$(cat "${{2#@}}"); shift ;; esac
  shift
done
printf '%s\n' "$body" >>'{posted}'
{answer}
"#
        ),
    );
    std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).unwrap();
    Client::new(
        curl.display().to_string(),
        "http://langfuse.test".into(),
        "pk:sk",
    )
    .unwrap()
}

fn events(n: usize) -> Vec<Value> {
    let one = |i| v(&format!(r#"{{"id":"e{i}","type":"score-create"}}"#));
    (1..=n).map(one).collect()
}

/// The event ids of each batch posted.
fn posted(dir: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join("posted")).unwrap();
    let ids = |line: &str| {
        let batch = v(line);
        let ids = batch.at("batch").items().iter().map(|e| e.at("id").text());
        ids.collect::<Vec<_>>().join(" ")
    };
    text.lines().map(ids).collect()
}

#[test]
fn a_rejected_event_fails_the_push_and_the_rest_of_every_batch_still_goes() {
    let d = Scratch::new("so-lf-rejected");
    let answer = r#"case "$body" in
  *'"e1"'*) printf '{"errors":[{"id":"e1","status":400}]}' >"$out"; printf 207 ;;
  *'"e5"'*) printf '{"errors":[{"id":"e5","status":400}]}' >"$out"; printf 200 ;;
  *) printf '{"errors":[]}' >"$out"; printf 207 ;;
esac"#;
    let got = client(&d.0, answer).ingest(&events(5), 2);
    // the first batch not taken whole names the status, never a later batch's 200
    let status = "207".to_string();
    assert_eq!(got, Err(Failed { status, sent: 3 }));
    assert_eq!(posted(&d.0), ["e1 e2", "e3 e4", "e5"]);
}

#[test]
fn a_batch_langfuse_did_not_answer_stops_the_push_there() {
    let d = Scratch::new("so-lf-unanswered");
    let got = client(&d.0, r#": >"$out"; printf 500"#).ingest(&events(5), 2);
    let status = "500".to_string();
    assert_eq!(got, Err(Failed { status, sent: 0 }));
    assert_eq!(posted(&d.0), ["e1 e2"]);
    let got = client(&d.0, "exit 7").ingest(&events(1), 2);
    assert_eq!(got.unwrap_err().status, "000");
}

#[test]
fn a_rejection_names_the_field_whether_the_issues_came_as_text_or_a_list() {
    let text = r#"{"id":"e1","status":400,"message":"Invalid request data","error":"[{\"path\":[\"timestamp\"]}]"}"#;
    let want = "e1 400 Invalid request data, field timestamp";
    assert_eq!(ingest::rejection(&v(text)), want);
    let list = r#"{"id":"e5","status":400,"message":"bad","error":[{"path":["body","value"]}]}"#;
    assert_eq!(ingest::rejection(&v(list)), "e5 400 bad, field body.value");
    assert_eq!(ingest::rejection(&v(r#"{"id":"e6"}"#)), "e6  , field ?");
}

#[test]
fn a_deletion_counts_what_was_there_and_stops_on_an_error() {
    let d = Scratch::new("so-lf-delete");
    let ids = ["a".to_string(), "b".to_string()];
    let deleted = |code: &str| client(&d.0, &format!("printf {code}")).delete(&ids);
    assert_eq!(deleted("202"), Ok(2));
    assert_eq!(deleted("404"), Ok(0));
    assert_eq!(deleted("500"), Err("500".to_string()));
}

#[test]
fn the_cap_is_a_whole_number_of_rows_above_0_and_all_has_none() {
    assert_eq!(cap("4000", false), Some(4000));
    for bad in ["0", "", "-1", "+5", "1.5", "many"] {
        assert_eq!(cap(bad, false), None, "{bad}");
    }
    assert_eq!(cap("many", true), Some(usize::MAX));
}

#[test]
fn a_push_past_the_cap_sends_whole_runs_oldest_first() {
    let rows = v(r#"[{"observed":"3"},{"observed":"1"},{"observed":"2"},{"observed":"2"}]"#);
    let due: Vec<&Value> = rows.items().iter().collect();
    let sent = |cap| {
        let rows = within(&due, cap);
        rows.iter()
            .map(|r| observed(r))
            .collect::<Vec<_>>()
            .join("")
    };
    assert_eq!(sent(4), "3122");
    // the run that reaches the cap goes whole, or the mark would skip its other half
    assert_eq!(sent(2), "122");
    assert_eq!(sent(1), "1");
}

#[test]
fn a_row_sends_each_measure_it_has_and_clears_the_pr_scores_it_lost() {
    let row = v(
        r#"{"session_id":"s","project":"p","runner":false,"agent":null,"final":true,"observed":"2026-10-20T00:00:00Z","prs_merged":null,"prs_closed_unmerged":0,"reverted_7d":null,"corrections":null,"activity":{"compactions":{"auto":2,"manual":1}}}"#,
    );
    let sent = events::scores(&row);
    let named = |e: &Value| {
        format!(
            "{}={}",
            e.at("body").at("name").text(),
            e.at("body").at("value").text()
        )
    };
    let names: Vec<String> = sent.iter().map(named).collect();
    assert_eq!(
        names,
        ["friction=0", "prs_closed_unmerged=0", "compactions=3"]
    );
    assert_eq!(
        sent[0].to_json(),
        r#"{"id":"so:s:friction:2026-10-20T00:00:00Z","type":"score-create","timestamp":"2026-10-20T00:00:00Z","body":{"id":"so:s:friction","sessionId":"s","name":"friction","value":0,"dataType":"NUMERIC","metadata":{"project":"p","runner":false,"agent":null,"final":true}}}"#
    );
    assert_eq!(
        events::unscored(&row),
        ["so:s:prs_merged", "so:s:reverted_7d"]
    );
}
