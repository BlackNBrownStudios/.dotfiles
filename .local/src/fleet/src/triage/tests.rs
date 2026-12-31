use super::{asks, improve, ledger};
use fleet_base::json::{self, Value};

fn v(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|| panic!("not JSON: {text}"))
}

fn vs(text: &str) -> Vec<Value> {
    json::slurp(text, "test").unwrap()
}

fn kpis() -> Value {
    v(r#"{
      "revert_rate": {"7d": 0.25, "threshold": 0.1, "bound": "max", "status": "past"},
      "interrupts_per_day": {"7d": 9, "threshold": 5, "bound": "max", "status": "past"},
      "first_pass_share": {"7d": 0.5, "threshold": 0.6, "bound": "min", "status": "past"},
      "board_days": {"7d": 90, "threshold": 1, "bound": "max", "status": "past"},
      "churn_runtime": {"7d": 90, "threshold": 1, "bound": "max", "status": "past"},
      "cost": {"7d": 1, "threshold": 5, "bound": "max", "status": "ok"}
    }"#)
}

#[test]
fn live_is_the_newest_line_of_each_subject_and_kpi_when_it_is_a_claim() {
    let e = vs(r#"
      {"type":"claim","at":1,"kpi":"a","subject":"ar-2","from":1}
      {"type":"verdict","at":2,"kpi":"a","subject":"ar-2","verdict":"flat"}
      {"type":"claim","at":3,"kpi":"b","subject":"ar-2","from":2}
      {"type":"claim","at":1,"kpi":"a","subject":"ar-1","from":3}
      {"type":"claim","at":4,"kpi":"a","subject":"ar-1","from":4}
    "#);
    let live = ledger::live(&e);
    let got: Vec<String> = live
        .iter()
        .map(|c| {
            format!(
                "{} {} {}",
                c.at("subject").text(),
                c.at("kpi").text(),
                c.at("from").text()
            )
        })
        .collect();
    assert_eq!(got, ["ar-1 a 4", "ar-2 b 2"]);
}

#[test]
fn open_live_drops_a_closed_row_and_a_done_or_cancelled_item() {
    let e = vs(r#"
      {"type":"claim","at":1,"kpi":"a","subject":"ar-1"}
      {"type":"claim","at":1,"kpi":"a","subject":"ar-2"}
      {"type":"claim","at":1,"kpi":"a","subject":"item:x"}
      {"type":"claim","at":1,"kpi":"a","subject":"item:y"}
      {"type":"claim","at":1,"kpi":"a","subject":"item:z"}
    "#);
    let closes = vs(r#"
      {"id":"ar-1","action":"dropped"}
      {"id":"ar-2","action":"edit"}
      {"item":"x","action":"item-moved","to":"done"}
      {"item":"y","action":"item-cancelled"}
      {"item":"z","action":"item-moved","to":"review"}
    "#);
    let open: Vec<String> = ledger::open_live(&closes, &e)
        .iter()
        .map(|c| c.at("subject").text())
        .collect();
    assert_eq!(open, ["ar-2", "item:z"]);
}

#[test]
fn last_verdict_is_the_newest_on_that_kpi_or_null() {
    let e = vs(r#"
      {"type":"verdict","at":5,"kpi":"a","subject":"ar-1","verdict":"flat"}
      {"type":"verdict","at":9,"kpi":"a","subject":"ar-2","verdict":"improved","from":3}
      {"type":"verdict","at":12,"kpi":"b","subject":"ar-3","verdict":"regressed"}
      {"type":"claim","at":20,"kpi":"a","subject":"ar-4"}
    "#);
    assert_eq!(
        ledger::last_verdict(&e, "a").to_json(),
        r#"{"subject":"ar-2","verdict":"improved"}"#
    );
    assert!(ledger::last_verdict(&e, "c").is_null());
}

#[test]
fn gap_is_relative_to_the_threshold_in_the_bound_direction() {
    assert_eq!(
        ledger::gap(&v(r#"{"7d":0.625,"threshold":0.25,"bound":"max"}"#)),
        1.5
    );
    assert_eq!(
        ledger::gap(&v(r#"{"7d":0.3,"threshold":0.6,"bound":"min"}"#)),
        0.5
    );
    assert_eq!(
        ledger::gap(&v(r#"{"7d":3,"threshold":0,"bound":"max"}"#)),
        3.0
    );
    assert_eq!(
        ledger::gap(&v(r#"{"7d":-3,"threshold":-2,"bound":"min"}"#)),
        0.5
    );
}

#[test]
fn claim_names_the_subject_and_takes_the_baseline_from_the_value() {
    let t = v(r#"{"kpi":"a","value":0.25,"threshold":0.1,"bound":"max"}"#);
    assert_eq!(
        ledger::claim("ar-1", &t, 100).to_json(),
        r#"{"type":"claim","at":100,"kpi":"a","subject":"ar-1","from":0.25,"bound":"max","threshold":0.1}"#
    );
}

#[test]
fn pick_is_the_furthest_past_unowned_kpi_never_a_report_only_one() {
    let k = kpis();
    let p = improve::pick(&k, &[], &[]).unwrap();
    assert_eq!(
        p.to_json(),
        r#"{"kpi":"revert_rate","value":0.25,"threshold":0.1,"bound":"max","last":null}"#
    );
    assert_eq!(improve::pick_line(&p), "revert_rate 7d 0.25 past max 0.1");
    let e = vs(r#"
      {"type":"claim","at":1,"kpi":"revert_rate","subject":"ar-1"}
      {"type":"verdict","at":2,"kpi":"interrupts_per_day","subject":"ar-7","verdict":"flat"}
    "#);
    let p = improve::pick(&k, &e, &[]).unwrap();
    assert_eq!(p.at("kpi").text(), "interrupts_per_day");
    assert_eq!(
        improve::pick_line(&p),
        "interrupts_per_day 7d 9 past max 5, last ar-7 flat"
    );
    let waiting = ["interrupts_per_day".to_string()];
    assert_eq!(
        improve::pick(&k, &e, &waiting).unwrap().at("kpi").text(),
        "first_pass_share"
    );
    let all = [
        "interrupts_per_day".to_string(),
        "first_pass_share".to_string(),
    ];
    assert!(
        improve::pick(&k, &e, &all).is_none(),
        "board_days and churn_* are never picked"
    );
}

#[test]
fn target_says_why_a_kpi_may_not_be_claimed() {
    let k = kpis();
    let e = vs(r#"{"type":"claim","at":1,"kpi":"revert_rate","subject":"ar-9"}"#);
    let why = |kpi: &str, w: &[String]| improve::target(&k, kpi, &e, w).unwrap_err();
    assert_eq!(why("nope", &[]), "no KPI named nope");
    assert_eq!(why("cost", &[]), "cost is not past its threshold (ok)");
    assert_eq!(
        why("revert_rate", &[]),
        "revert_rate is already claimed by ar-9"
    );
    assert!(why("first_pass_share", &["first_pass_share".into()])
        .starts_with("a row tagged #kpi/first_pass_share waits in the outbox"));
    assert_eq!(
        improve::target(&k, "first_pass_share", &e, &[])
            .unwrap()
            .to_json(),
        r#"{"kpi":"first_pass_share","value":0.5,"threshold":0.6,"bound":"min"}"#
    );
}

#[test]
fn adopt_claims_a_tagged_row_open_before_closed_then_the_newest() {
    let k = kpis();
    let feed = v(r#"{
      "rows": [
        {"id":"ar-5","project":"agent-runtime","owner":"agent","profile":"personal","tags":["kpi/revert_rate"]},
        {"id":"ar-9","project":"agent-runtime","owner":"agent","profile":"personal","tags":["kpi/revert_rate"],"details":["check: kpi revert_rate from 0.4 (max 0.1), read 14d"]},
        {"id":"ar-11","project":"agent-runtime","owner":"human","profile":"personal","tags":["kpi/interrupts_per_day"]},
        {"id":"ar-12","project":"agent-runtime","owner":"agent","profile":"work","tags":["kpi/interrupts_per_day"]},
        {"id":"ar-13","project":"agent-runtime","owner":"agent","profile":"personal","dup":"ar-1","tags":["kpi/interrupts_per_day"]},
        {"id":"ar-14","project":"agent-runtime","owner":"agent","profile":"personal","tags":["kpi/cost"]}
      ],
      "done": [
        {"id":"ar-30","project":"agent-runtime","owner":"agent","profile":"personal","tags":["kpi/revert_rate"],"details":["check: kpi revert_rate from 0.5 (max 0.1)"]},
        {"id":"ar-31","project":"agent-runtime","owner":"agent","profile":"personal","tags":["kpi/first_pass_share"]},
        {"id":"ar-32","project":"agent-runtime","owner":"agent","profile":"personal","tags":["kpi/first_pass_share"],"details":["check: kpi first_pass_share from 0.3 (min 0.6)"]}
      ]
    }"#);
    let got: Vec<String> = improve::adopt(&feed, &k, &[], "agent-runtime", "personal")
        .iter()
        .map(Value::to_json)
        .collect();
    assert_eq!(
        got,
        [
            r#"{"subject":"ar-9","kpi":"revert_rate","value":0.4,"threshold":0.1,"bound":"max"}"#,
            r#"{"subject":"ar-32","kpi":"first_pass_share","value":0.3,"threshold":0.6,"bound":"min"}"#,
        ]
    );
    let e =
        vs(r#"{"type":"verdict","at":1,"kpi":"revert_rate","subject":"ar-9","verdict":"flat"}"#);
    let again = improve::adopt(&feed, &k, &e, "agent-runtime", "personal");
    assert_eq!(
        again[0].to_json(),
        r#"{"subject":"ar-5","kpi":"revert_rate","value":0.25,"threshold":0.1,"bound":"max"}"#,
        "a subject that had a line is not adopted again"
    );
    let owned = vs(r#"{"type":"claim","at":1,"kpi":"revert_rate","subject":"ar-1"}"#);
    assert_eq!(
        improve::adopt(&feed, &k, &owned, "agent-runtime", "personal").len(),
        1
    );
    let bad = v(
        r#"{"rows":[{"id":"ar-1","project":"agent-runtime","owner":"agent","profile":"personal","tags":["kpi/revert_rate"],"details":["check: kpi revert_rate from 1.2.3 x"]}]}"#,
    );
    assert!(improve::adopt(&bad, &k, &[], "agent-runtime", "personal").is_empty());
}

#[test]
fn waiting_reads_each_kpi_tag_once() {
    assert_eq!(
        improve::waiting("a #kpi/b_1 x #kpi/a\nc #kpi/b_1 #kpi/ #kpi/Z"),
        ["a", "b_1"]
    );
}

#[test]
fn closes_add_a_feed_close_the_log_lacks_but_not_a_reopened_row() {
    let log = vs(r#"{"id":"ar-1","action":"done","ts":"2026-12-01T00:00:00Z"}"#);
    let feed = v(r#"{"rows":[
      {"id":"ar-1","state":"done","closed":"2026-12-01"},
      {"id":"ar-2","state":"done","closed":"2026-12-02","prs":[5,"o/r#6"]},
      {"id":"ar-3","state":"done","closed":"2026-12-03","marker":"x dropped"},
      {"id":"ar-4","state":"done","closed":"2026-12-04","dup":"ar-1"},
      {"id":"ar-5","state":"done","closed":"2026-12-05"},
      {"id":"ar-5","state":"open"},
      {"id":"ar-6","state":"done"}
    ]}"#);
    let got: Vec<String> = improve::closes(log, &feed)
        .iter()
        .map(Value::to_json)
        .collect();
    assert_eq!(
        got,
        [
            r#"{"id":"ar-1","action":"done","ts":"2026-12-01T00:00:00Z"}"#,
            r#"{"id":"ar-2","ts":"2026-12-02T23:59:59Z","action":"done","why":"pr:o/r#6"}"#,
            r#"{"id":"ar-3","ts":"2026-12-03T23:59:59Z","action":"dropped","why":null}"#,
            r#"{"id":"ar-4","ts":"2026-12-04T23:59:59Z","action":"dup","why":null}"#,
        ]
    );
}

#[test]
fn close_days_reach_back_past_the_oldest_claim() {
    assert_eq!(improve::close_days(&[], 1000), 1);
    let c = vs(r#"{"at":100000,"subject":"ar-1"} {"at":13600,"subject":"item:x"}"#);
    assert_eq!(improve::close_days(&c, 13600 + 86400 * 3 + 5), 5);
    assert_eq!(improve::close_ids(&c), ["ar-1"]);
}

#[test]
fn a_subject_is_a_row_id_or_an_item_slug() {
    for ok in ["ar-1", "abc-120", "item:a", "item:9-x-"] {
        assert!(improve::subject_ok(ok), "{ok}");
    }
    for bad in [
        "ar-", "-1", "Ar-1", "ar-1x", "item:", "item:-a", "item:A", "ar1",
    ] {
        assert!(!improve::subject_ok(bad), "{bad}");
    }
}

#[test]
fn added_id_is_the_first_marker_id() {
    assert_eq!(
        improve::added_id("- [ ] x <!-- id:ar-12 filed:1 -->\n<!-- id:ar-13 -->").as_deref(),
        Some("ar-12")
    );
    assert_eq!(
        improve::added_id("<!-- id:AR-1 --> <!-- id:ar-7").as_deref(),
        Some("ar-7")
    );
    assert_eq!(improve::added_id("<!-- id:ar- --> <!-- id:é-1"), None);
}

#[test]
fn check_detail_names_the_baseline_and_the_wait() {
    let t = v(r#"{"kpi":"a","value":0.25,"threshold":0.1,"bound":"max"}"#);
    assert_eq!(
        improve::check_detail(&t, "14"),
        "check: kpi a from 0.25 (max 0.1), read 14d after the PR lands; kpi-thresholds is not edited"
    );
}

#[test]
fn list_counts_the_claims_on_open_work_and_the_newest_verdicts() {
    let e = vs(r#"
      {"type":"claim","at":0,"kpi":"a","subject":"ar-1","from":3,"bound":"max","threshold":1}
      {"type":"claim","at":86400,"kpi":"b","subject":"ar-2","from":0.5,"bound":"min","threshold":0.6}
      {"type":"verdict","at":5,"kpi":"c","subject":"ar-0","verdict":"unproven","from":2,"after":null,"pr":null}
      {"type":"verdict","at":6,"kpi":"c","subject":"ar-8","verdict":"improved","from":2,"after":1,"pr":"o/r#4"}
    "#);
    let closes = vs(r#"{"id":"ar-2","action":"done"}"#);
    let rows = improve::list_rows(&e, &closes, 86400 * 3);
    assert_eq!(rows.at("open_n").text(), "1");
    assert_eq!(
        improve::list_text(&rows),
        "live claims: 2, 1 on open work\n  ar-1 a from 3 (max 1), 3d\n  ar-2 b from 0.5 (min 0.6), 2d, closed: waits for its verdict\nverdicts:\n  ar-8 c improved 2 -> 1 (pr:o/r#4)\n  ar-0 c unproven 2 -> -\n"
    );
}

/// The three commands triage runs default in triage/defaults.conf, never in the fleet-bench bash entry (ar-12912).
#[test]
fn the_triage_commands_default_in_defaults_conf_not_the_fleet_bench_entry() {
    let want = [
        ("TRIAGE_ASK_CMD", "agent-ask"),
        ("TRIAGE_NOTIFY_CMD", "agent-notify"),
        ("TRIAGE_PROMOTE_CMD", "fleet-dispatch promote"),
    ];
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fleet-bench/fleet-bench");
    let entry = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    for (key, default) in want {
        assert_eq!(
            asks::DEFAULTS.of(key).as_deref(),
            Some(default),
            "{key}: its defaults.conf line"
        );
        assert!(
            !entry.contains(key),
            "{key}: the fleet-bench entry names it again"
        );
    }
}
