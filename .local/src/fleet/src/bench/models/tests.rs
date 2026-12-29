use super::*;

pub(super) fn v(s: &str) -> Value {
    json::parse(s).unwrap()
}

#[test]
fn a_pr_is_scanned_from_an_owner_repo_number_or_a_pull_url() {
    let all = |s: &str| scan(&s.to_ascii_lowercase());
    assert_eq!(all("o/r#1 x/y#22"), ["o/r#1", "x/y#22"]);
    assert_eq!(all("https://github.com/Own/re.po/pull/7"), ["own/re.po#7"]);
    assert_eq!(all("o/r/pulls/9, #5, 12"), ["o/r#9"]);
    assert_eq!(all("no/slash#"), Vec::<String>::new());
    assert_eq!(all("github.com/o/r#3"), ["o/r#3"]);
    assert_eq!(all("o/r#1#2"), ["o/r#1"]);
}

#[test]
fn a_pr_key_is_the_last_two_repo_parts_lowercased() {
    assert_eq!(
        itemkey(&v(r#"{"repo":"Host/Own/Re","number":5}"#)),
        "own/re#5"
    );
    assert_eq!(itemkey(&v(r#"{"repo":"re","number":"5"}"#)), "re#5");
    assert_eq!(itemkey(&v(r#"{"number":5}"#)), "#5");
    let it = v(r#"{"pr":"o/r#1","prs":"https://x/O/R/pull/2 junk","slug":"s"}"#);
    assert_eq!(prkeys(&it), ["o/r#1", "o/r#2"]);
    assert_eq!(prkeys(&v(r#"{"pr":7,"prs":null}"#)), Vec::<String>::new());
}

#[test]
fn a_pr_key_is_canon_under_the_slug_its_repo_moved_to() {
    let mv = v(r#"{"old/r":"New/R"}"#);
    assert_eq!(canon("old/r#5", &mv), "new/r#5");
    assert_eq!(canon("o/r#5", &mv), "o/r#5");
    assert_eq!(canon("old/r#5", &Value::Null), "old/r#5");
    let ci = [v(r#"{"repo":"Old/R","number":5,"ci_red":1}"#)];
    assert!(ci_index(&ci, &mv).contains_key("new/r#5"));
}

#[test]
fn a_refused_that_is_no_array_leaves_the_pool_line_without_its_clause() {
    let p = json::parse(
        r#"{"floor":{"state":"open","why":""},"eligible":1,"rows":2,"refused":{"why":"x","count":3}}"#,
    )
    .unwrap();
    assert_eq!(
        trainee_pool(&p).as_deref(),
        Some("- Pool: 1 of 2 open agent-board rows\n- Floor now: open\n")
    );
}

#[test]
fn a_wilson_interval_is_two_places_and_none_without_trials() {
    // jq -nc 'wilson(3; 10), wilson(0; 5), wilson(5; 5), wilson(1; 0), wilson(6; 5)'
    assert_eq!(wilson(3.0, 10.0).to_json(), r#"{"lo":0.11,"hi":0.6}"#);
    assert_eq!(wilson(0.0, 5.0).to_json(), r#"{"lo":0,"hi":0.43}"#);
    assert_eq!(wilson(5.0, 5.0).to_json(), r#"{"lo":0.57,"hi":1}"#);
    assert_eq!(wilson(1.0, 0.0).to_json(), "null");
    assert_eq!(wilson(6.0, 5.0).to_json(), "null");
}

#[test]
fn the_run_log_folds_to_one_row_per_id_in_first_line_order() {
    let log = [
        r#"{"id":"a","ts":"1","rated":"2026-01-01"}"#,
        r#"torn {"#,
        r#"{"id":"b","ts":"2"}"#,
        r#"{"id":"a","ts":"1","rated":"2026-01-02","outcome":"ok"}"#,
        r#"{"id":"b","ts":"2","outcome":"redo"}"#,
        r#"{"id":"b","ts":"2"}"#,
        r#"{"id":"c"}"#,
        r#"[1]"#,
    ]
    .join("\n");
    let got: Vec<String> = lane_runs(&log).iter().map(Value::to_json).collect();
    assert_eq!(
        got,
        [
            r#"{"id":"a","ts":"1","rated":"2026-01-02","outcome":"ok"}"#,
            r#"{"id":"b","ts":"2","outcome":"redo"}"#,
        ]
    );
}

pub(super) fn rt() -> RunTypes {
    let j = r#"{"run_types":{
        "claude":{"kind":"harness","harnesses":["claude","lazer"],"default":true},
        "codex":{"kind":"harness","harnesses":["codex"],"default":false},
        "canary":{"kind":"mode","harnesses":[],"default":false}}}"#;
    let d = crate::test_util::Scratch::new("bench-models-rt");
    crate::test_util::write(&d.0.join("rt.json"), j);
    RunTypes::load(&d.0.join("rt.json")).unwrap()
}

#[test]
fn a_run_type_is_the_harness_s_profile() {
    let rt = rt();
    assert_eq!(rt.row(&v(r#"{"harness":"codex"}"#)), "codex");
    assert_eq!(rt.row(&v(r#"{"agent":"lazer"}"#)), "claude");
    assert_eq!(rt.row(&v(r#"{}"#)), "claude");
    assert_eq!(rt.row(&v(r#"{"harness":"mystery"}"#)), "unprofiled");
    assert_eq!(rt.harnesses("codex").to_json(), r#"["codex"]"#);
    assert_eq!(rt.harnesses("canary").to_json(), "[]");
}

pub(super) fn inputs<'a>(
    rt: &'a RunTypes,
    items: &'a [Value],
    o: &'a Value,
    by: &'a str,
    log: &'a str,
    days: &'a Value,
    sa: &'a Value,
) -> Inputs<'a> {
    Inputs {
        rt,
        items,
        outcomes: o,
        calls: &[],
        lane_log: log,
        voids: "",
        ci: &[],
        moved: &Value::Null,
        sessions: sa,
        by,
        now: 1_796_000_000,
        days,
        escape_days: days,
        qday: 1_796_000_000 - 7 * 86400,
        eday: 1_796_000_000 - 7 * 86400,
    }
}

#[test]
fn a_pair_counts_its_items_runs_and_costs() {
    let rt = rt();
    let items: Vec<Value> = [
        r#"{"slug":"a","model":"claude-opus-4-1","harness":"claude","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s1 s2","pr":"o/r#1","review_fix":"none","lane_run":"r1"}"#,
        r#"{"slug":"b","model":"claude-opus-4-1","outcome":"failed","finished":"2026-12-01T00:00:00Z","sessions":"s3","gateway_cost_usd":"0.5"}"#,
        r#"{"slug":"c","model":"gpt","harness":"codex","outcome":"no-pr","finished":"2026-12-02T00:00:00Z","sessions":"s4"}"#,
        r#"{"slug":"d","model":"gpt","harness":"codex","outcome":"cancelled","end_reason":"returned","finished":"2026-12-02T00:00:00Z"}"#,
        r#"{"slug":"e","model":"opus","outcome":"landed","finished":"2026-12-02T00:00:00Z","sessions":"s5","canary":true}"#,
        r#"{"slug":"f","model":"gpt","harness":"codex","outcome":"landed","finished":"2026-12-02T00:00:00Z","sessions":"s6","canary":true}"#,
    ]
    .iter()
    .map(|s| v(s))
    .collect();
    let o = v(
        r#"{"s1":{"cost_usd":1.25,"harness":"claude"},"s2":{"cost_usd":0.5,"harness":"claude"},"s4":{"cost_usd":2,"harness":"claude"},"s5":{"cost_usd":3,"harness":"claude"},"s6":{"cost_usd":1,"harness":"codex"}}"#,
    );
    let log = r#"{"id":"r1","ts":"2026-12-01T00:00:00Z","ran":"claude-opus-4-1","outcome":"ok","lane":"trial","item":"a"}"#;
    let days = v("28");
    let sa = v(r#"{"s1":{"points":4.5}}"#);
    let j = models_json(&inputs(&rt, &items, &o, "", log, &days, &sa)).unwrap();
    assert_eq!(
        j.to_json(),
        concat!(
            r#"{"days":28,"escape_days":28,"models":["#,
            r#"{"model":"gpt","run_type":"codex","harnesses":["codex"],"done":1,"canary":1,"returned":1,"landed":0,"no_pr":1,"landed_rate":0,"landed_n":1,"landed_ci":{"lo":0,"hi":0.79},"failed":0,"unrated":0,"fix_none":0,"fix_small":0,"runs":0,"approved":0,"rated":0,"redo":0,"redo_rate":null,"first_attempt_ok":0,"first_attempt_n":0,"first_attempt_rate":null,"first_attempt_ci":null,"cost_usd":1,"work_usd":null,"priced":0,"cost_per_pr":null,"source":"list","ci_prs":0,"ci_red_per_pr":null,"first_pass_share":null,"first_pass_n":0,"first_pass_ci":null,"points":null,"points_per_pr":null,"escaped":0,"escaped_n":0,"escaped_rate":null,"escaped_ci":null,"reverts":0,"fixed":0},"#,
            r#"{"model":"opus","run_type":"claude","harnesses":["claude","lazer"],"done":2,"canary":1,"returned":0,"landed":1,"no_pr":0,"landed_rate":0.5,"landed_n":2,"landed_ci":{"lo":0.09,"hi":0.91},"failed":1,"unrated":0,"fix_none":1,"fix_small":0,"runs":1,"approved":1,"rated":1,"redo":0,"redo_rate":0,"first_attempt_ok":1,"first_attempt_n":1,"first_attempt_rate":1,"first_attempt_ci":{"lo":0.21,"hi":1},"cost_usd":5.25,"work_usd":2.25,"priced":1,"cost_per_pr":2.25,"source":"mixed","ci_prs":0,"ci_red_per_pr":null,"first_pass_share":null,"first_pass_n":0,"first_pass_ci":null,"points":4.5,"points_per_pr":4.5,"escaped":0,"escaped_n":0,"escaped_rate":null,"escaped_ci":null,"reverts":0,"fixed":0}]}"#
        )
    );
}

#[test]
fn a_role_split_counts_each_runner_call_once_under_its_conf_name() {
    let rt = rt();
    let calls: Vec<Value> = [
        r#"{"agent":"judge","harness":"claude","at":"2026-11-30T00:00:00-05:00","session_id":"s1","cost_usd":0.25,"model":"claude-sonnet-5-5"}"#,
        r#"{"agent":"judge","harness":"claude","at":"2026-11-30T01:00:00-05:00","cost_usd":0.5,"model":"claude-sonnet-5-5"}"#,
        r#"{"agent":"engine","harness":"codex","at":"2026-11-30T02:00:00-05:00","model":"gpt"}"#,
        r#"{"agent":"judge","harness":"claude","at":"2026-10-01T00:00:00Z","cost_usd":9,"model":"claude-sonnet-5-5"}"#,
    ]
    .iter()
    .map(|s| v(s))
    .collect();
    // s1 is in the ledger, so only s2 (another machine's call) counts from its row
    let o = v(r#"{
        "s1":{"agent":"judge","updated":"2026-11-30T00:00:00Z","cost_usd":0.25},
        "s2":{"agent":"plan","harness":"claude","updated":"2026-11-30T00:00:00Z","models":["claude-opus-4-1"]},
        "s3":{"agent":"plan","updated":"2026-10-01T00:00:00Z"}}"#);
    let days = v("28");
    let sa = v("{}");
    let rows = |by: &str| {
        let mut i = inputs(&rt, &[], &o, by, "", &days, &sa);
        i.calls = &calls;
        models_json(&i)
            .unwrap()
            .at("models")
            .items()
            .iter()
            .map(|r| {
                ["role", "model", "run_type", "runs", "cost_usd", "source"]
                    .map(|k| r.at(k).text())
                    .join(" ")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rows("role"),
        [
            "engine gpt codex 1 null -",
            "plan opus claude 1 null -",
            "judge sonnet claude 2 0.75 list",
        ]
    );
    assert!(rows("role,class").is_empty());
    assert!(rows("lane").is_empty());
}

#[test]
fn an_item_no_model_ran_is_in_no_pairing_and_a_lost_model_is_unrecorded() {
    let rt = rt();
    let items: Vec<Value> = [
        r#"{"slug":"a","model":"opus","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s1"}"#,
        r#"{"slug":"b","outcome":"cancelled","end_reason":"returned","finished":"2026-12-01T00:00:00Z"}"#,
        r#"{"slug":"c","outcome":"unrated","finished":"2026-12-01T00:00:00Z"}"#,
        r#"{"slug":"d","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s2"}"#,
        r#"{"slug":"e","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s3"}"#,
        r#"{"slug":"f","outcome":"no-pr","finished":"2026-12-01T00:00:00Z","gateway_cost_usd":"0.2"}"#,
    ]
    .iter()
    .map(|s| v(s))
    .collect();
    let o = v(r#"{"s3":{"cost_by_model":{"claude-sonnet-5-5":1}}}"#);
    let days = v("28");
    let j = models_json(&inputs(&rt, &items, &o, "", "", &days, &v("{}"))).unwrap();
    let rows: Vec<String> = j
        .at("models")
        .items()
        .iter()
        .map(|r| format!("{}:{}", r.at("model").text(), r.at("done").text()))
        .collect();
    assert_eq!(rows, ["opus:1", "sonnet:1", "unrecorded:2"]);
}

#[test]
fn a_factory_split_is_a_row_per_definition_hash_with_no_run_cells() {
    let rt = rt();
    let items: Vec<Value> = [
        r#"{"slug":"a","model":"opus","factory":"aaaaaaaaaaaa","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s1","lane_run":"r1"}"#,
        r#"{"slug":"b","model":"opus","factory":"bbbbbbbbbbbb","outcome":"failed","finished":"2026-12-01T00:00:00Z","sessions":"s2"}"#,
        r#"{"slug":"c","model":"opus","factory":"aaaaaaaaaaaa","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s3"}"#,
        r#"{"slug":"d","model":"opus","outcome":"landed","finished":"2026-12-01T00:00:00Z","sessions":"s4"}"#,
    ]
    .iter()
    .map(|s| v(s))
    .collect();
    let o =
        v(r#"{"s1":{"cost_usd":1},"s2":{"cost_usd":2},"s3":{"cost_usd":3},"s4":{"cost_usd":4}}"#);
    let log = r#"{"id":"r1","ts":"2026-12-01T00:00:00Z","ran":"opus","outcome":"redo","lane":"trial","item":"a"}"#;
    let days = v("28");
    let j = models_json(&inputs(&rt, &items, &o, "factory", log, &days, &v("{}"))).unwrap();
    let rows: Vec<String> = j
        .at("models")
        .items()
        .iter()
        .map(|r| {
            ["factory", "done", "landed", "cost_usd", "runs", "redo"]
                .map(|k| r.at(k).text())
                .join(" ")
        })
        .collect();
    assert_eq!(
        rows,
        [
            "aaaaaaaaaaaa 2 2 4 null null",
            "bbbbbbbbbbbb 1 0 2 null null",
            "unstamped 1 1 4 null null",
        ]
    );
    let table = table(&j, "factory").unwrap();
    assert!(
        table.starts_with("| aaaaaaaaaaaa | opus | claude | 2 |"),
        "{table}"
    );
}

mod outcomes;
