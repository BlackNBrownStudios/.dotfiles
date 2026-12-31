//! `--by harness,account`: each item under the harness it ran on and its sessions' account, with
//! the scorecard cells read from its end and its sessions' outcome rows.

use super::*;

/// Claude items on one account (one with no harness, one with no session row), codex items with
/// a run each, on an account named and one not, and a codex item whose sessions ran on two.
fn split() -> Value {
    let rt = rt();
    let items: Vec<Value> = [
        r#"{"slug":"a","model":"opus","harness":"claude","outcome":"landed","pr":"o/r#1","sessions":"s1"}"#,
        r#"{"slug":"b","model":"opus","outcome":"failed","end_reason":"timeout","sessions":"s2"}"#,
        r#"{"slug":"c","model":"sol","harness":"codex","outcome":"unrated","end_reason":"limit","sessions":"s3"}"#,
        r#"{"slug":"d","model":"sol","harness":"codex","outcome":"landed","pr":"o/r#2","sessions":"s4"}"#,
        r#"{"slug":"e","model":"opus","agent":"lazer","outcome":"landed","pr":"o/r#3"}"#,
        r#"{"slug":"f","model":"sol","harness":"codex","outcome":"landed","pr":"o/r#4","sessions":"s5 s6"}"#,
    ]
    .iter()
    .map(|s| v(s))
    .collect();
    let o = v(r#"{
        "s1":{"harness":"claude","account":"claude-max4","tokens_total":100,"hard_errors":{"api_error":1,"denied":0,"tool_errors":2},"test_runs":3},
        "s2":{"harness":"claude","account":"claude-max4","tokens_total":300,"hard_errors":{"api_error":0,"denied":0,"tool_errors":0},"test_runs":0},
        "s3":{"harness":"codex","account":".codex","tokens_total":50},
        "s4":{"harness":"codex","account":null,"test_runs":1},
        "s5":{"harness":"codex","account":".codex","tokens_total":10},
        "s6":{"harness":"codex","account":"codex-2","tokens_total":90}}"#);
    let log = concat!(
        r#"{"id":"r1","ts":"2026-12-01T00:00:00Z","ran":"sol","harness":"codex","outcome":"ok","lane":"trial","item":"c"}"#,
        "\n",
        r#"{"id":"r2","ts":"2026-12-01T00:00:00Z","ran":"sol","harness":"codex","outcome":"redo","lane":"trial","item":"d"}"#,
    );
    let (days, sa) = (v("28"), v("{}"));
    models_json(&inputs(&rt, &items, &o, "harness,account", log, &days, &sa)).unwrap()
}

#[test]
fn a_harness_account_split_keys_each_item_by_its_harness_and_its_sessions_account() {
    let keys = [
        "model",
        "harness",
        "account",
        "done",
        "landed",
        "rated",
        "redo",
        "ends",
        "tokens_per_item",
        "tokens_n",
        "errors_per_item",
        "errors_n",
        "tested_share",
        "tested_n",
    ];
    let j = split();
    let mut rows: Vec<String> = j
        .at("models")
        .items()
        .iter()
        .map(|r| keys.map(|k| r.at(k).to_json()).join(" "))
        .collect();
    rows.sort();
    assert_eq!(
        rows,
        [
            // an item with no harness is the default type's; one with no session row has no account
            r#""opus" "claude" "claude-max4" 2 1 0 0 {"timeout":1} 200 2 1.5 2 0.5 2"#,
            r#""opus" "lazer" "unrecorded" 1 1 0 0 {} null 0 null 0 null 0"#,
            // a run takes the account of its item, so each run counts under its item's row
            r#""sol" "codex" ".codex" 1 0 1 0 {"limit":1} 50 1 null 0 null 0"#,
            // an item on two accounts is filed under the one its sessions spent most tokens on
            r#""sol" "codex" "codex-2" 1 1 0 0 {} 100 1 null 0 null 0"#,
            r#""sol" "codex" "unrecorded" 1 1 1 1 {} null 0 null 0 1 1"#,
        ]
    );
}

#[test]
fn a_harness_account_table_adds_its_cut_and_scorecard_cells_and_no_other_split_does() {
    let j = split();
    let t = table(&j, "harness,account").unwrap();
    let line = t.lines().find(|l| l.contains("claude-max4")).unwrap();
    assert!(
        line.starts_with("| claude | claude-max4 | opus | claude | "),
        "{line}"
    );
    let cells = " | timeout 1 | 200 (n 2) | 1.5 (n 2) | 0.5 (0.09-0.91, n 2) |";
    assert!(line.ends_with(cells), "{line}");
    assert!(!table(&j, "").unwrap().contains("timeout 1"));
}
