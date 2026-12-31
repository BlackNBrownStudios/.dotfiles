//! The models table counts each item by its stamped outcome, and first attempt reads the first rated run.

use super::*;

/// The `models` row of one model on one run type.
fn pair_row<'a>(j: &'a Value, model: &str, run_type: &str) -> &'a Value {
    j.at("models")
        .items()
        .iter()
        .find(|r| r.at("model").text() == model && r.at("run_type").text() == run_type)
        .unwrap()
}

#[test]
fn an_item_counts_by_its_stamped_outcome_and_a_returned_pair_with_no_done_item_has_a_row() {
    let rt = rt();
    let mut items: Vec<Value> = [
        r#"{"slug":"a","model":"sol","agent":"codex","type":"fix","status":"ok","pr":"o/r#1","outcome":"landed"}"#,
        r#"{"slug":"b","model":"sol","agent":"codex","type":"feat","status":"failed","outcome":"failed"}"#,
        r#"{"slug":"c1","model":"sol","agent":"codex","type":"check","status":"ok","outcome":"unrated"}"#,
        r#"{"slug":"c2","model":"sol","agent":"codex","type":"check","status":"failed","outcome":"failed"}"#,
        r#"{"slug":"c3","model":"sol","agent":"codex","type":"research","status":"ok","outcome":"unrated"}"#,
        r#"{"slug":"c4","model":"sol","agent":"codex","type":"check","status":"ok","pr":"o/r#2","outcome":"landed"}"#,
        r#"{"slug":"l1","model":"sol","agent":"codex","type":"legal","status":"ok","outcome":"unrated"}"#,
        r#"{"slug":"n1","model":"sol","agent":"codex","type":"fix","status":"ok","outcome":"no-pr"}"#,
        r#"{"slug":"r1","model":"sol","agent":"codex","type":"fix","status":"cancelled","end_reason":"returned","outcome":"cancelled"}"#,
        r#"{"slug":"r2","model":"sol","agent":"codex","type":"fix","status":"cancelled","outcome":"cancelled"}"#,
        r#"{"slug":"r3","model":"kimi","agent":"opencode-go","type":"fix","status":"cancelled","end_reason":"returned","outcome":"cancelled"}"#,
    ]
    .iter()
    .map(|s| v(s))
    .collect();
    let (o, days, sa) = (v("{}"), v("28"), v("{}"));
    let cols = |j: &Value, model: &str, run_type: &str, keys: &[&str]| {
        let r = pair_row(j, model, run_type);
        keys.iter()
            .map(|k| r.at(k).to_json())
            .collect::<Vec<_>>()
            .join(",")
    };
    let keys = [
        "done",
        "returned",
        "landed",
        "no_pr",
        "unrated",
        "landed_n",
        "landed_rate",
        "failed",
    ];
    let j = models_json(&inputs(&rt, &items, &o, "", "", &days, &sa)).unwrap();
    // Rate is landed over landed + no-pr + failed; a return is no done item but its pairing has a row
    assert_eq!(cols(&j, "sol", "codex", &keys), "8,1,2,1,3,5,0.4,2");
    assert_eq!(cols(&j, "kimi", "unprofiled", &keys), "0,1,0,0,0,0,null,0");
    // the type, the kind and the PR are not read: the stamp alone decides
    items.push(v(
        r#"{"slug":"x","model":"sol","agent":"codex","type":"fix","status":"ok","pr":"o/r#3","outcome":"unrated"}"#,
    ));
    let j = models_json(&inputs(&rt, &items, &o, "", "", &days, &sa)).unwrap();
    assert_eq!(
        cols(&j, "sol", "codex", &["done", "landed", "unrated"]),
        "9,2,4"
    );
}

#[test]
fn first_attempt_is_an_items_first_rated_run_on_any_pair_leaving_eval_and_unrated_runs_out() {
    let rt = rt();
    let log = [
        // x: rejected on the trainee pair, then approved there and on claude
        r#"{"id":"r1","ts":"2026-11-30T23:55:00Z","lane":"trainee","harness":"agy","ran":"flash","item":"x","outcome":"redo"}"#,
        r#"{"id":"r2","ts":"2026-11-30T23:56:00Z","lane":"trainee","harness":"agy","ran":"flash","item":"x","outcome":"ok"}"#,
        r#"{"id":"r3","ts":"2026-11-30T23:57:00Z","lane":"trainee","harness":"agy","ran":"flash","item":"y","outcome":"ok"}"#,
        r#"{"id":"r4","ts":"2026-11-30T23:58:00Z","lane":"trainee","harness":"agy","ran":"flash","item":"z","outcome":null}"#,
        r#"{"id":"r5","ts":"2026-11-30T23:58:30Z","lane":"eval","harness":"agy","ran":"flash","item":"c","outcome":"redo"}"#,
        r#"{"id":"r6","ts":"2026-11-30T23:59:00Z","lane":"sonnet","ran":"sonnet","item":"x","outcome":"ok"}"#,
        r#"{"id":"r7","ts":"2026-11-30T23:59:30Z","lane":"sonnet","ran":"sonnet","item":"w","outcome":"ok"}"#,
    ]
    .join("\n");
    let (o, days, sa) = (v("{}"), v("28"), v("{}"));
    let j = models_json(&inputs(&rt, &[], &o, "", &log, &days, &sa)).unwrap();
    let first = |model: &str, run_type: &str| {
        let r = pair_row(&j, model, run_type);
        ["first_attempt_ok", "first_attempt_n", "first_attempt_rate"]
            .map(|k| r.at(k).to_json())
            .join(",")
    };
    assert_eq!(first("flash", "unprofiled"), "1,2,0.5");
    // claude landed x only after the trainee's miss, so x is no first success of its own
    assert_eq!(first("sonnet", "claude"), "1,1,1");
}
