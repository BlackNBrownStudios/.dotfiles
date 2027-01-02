use super::retro::{self, Effect, Guard};
use fleet_base::json::{self, Value};

const DAY: i64 = 86400;
const NOW: i64 = 100 * DAY;

fn v(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|| panic!("not JSON: {text}"))
}

fn vs(text: &str) -> Vec<Value> {
    json::slurp(text, "test").unwrap()
}

fn effect() -> Effect {
    Effect {
        now: NOW,
        days: 14,
        flat: 0.1,
    }
}

fn ago(days: i64) -> String {
    fleet_base::clock::utc_iso(NOW - days * DAY)
}

fn kpis() -> Value {
    v(r#"{"revert_rate": {"7d": 0.25}, "cost": {"7d": 3}, "ci_red": {"7d": 8}}"#)
}

fn claim(subject: &str, kpi: &str, from: f64) -> Value {
    v(&format!(
        r#"{{"type":"claim","at":{},"kpi":"{kpi}","subject":"{subject}","from":{from},"bound":"max","threshold":0.1}}"#,
        NOW - 30 * DAY
    ))
}

fn row_close(id: &str, action: &str, why: &str, days: i64) -> Value {
    v(&format!(
        r#"{{"id":"{id}","action":"{action}","why":"{why}","ts":"{}"}}"#,
        ago(days)
    ))
}

fn rows(vs: &[Value]) -> Vec<(String, String, Value, Value)> {
    vs.iter()
        .map(|v| {
            (
                v.at("subject").text(),
                v.at("verdict").text(),
                v.at("after").clone(),
                v.at("pr").clone(),
            )
        })
        .collect()
}

#[test]
fn a_close_with_a_pr_14d_ago_gets_a_verdict_from_the_7d_value_and_one_with_none_is_unproven() {
    let claims = vec![
        claim("ar-1", "revert_rate", 0.5),
        claim("ar-2", "cost", 3.1),
        claim("ar-3", "ci_red", 2.0),
        claim("ar-4", "cost", 3.0),
        claim("ar-5", "cost", 3.0),
        claim("ar-6", "cost", 3.0),
        claim("ar-7", "nokpi", 3.0),
    ];
    let closes = vec![
        row_close("ar-1", "done", "pr:981 commit:abc", 15),
        row_close("ar-2", "done", "pr:982", 20),
        row_close("ar-3", "done", "pr:983;x", 15),
        row_close("ar-4", "dropped", "", 15),
        // closed 3d ago: not yet due
        row_close("ar-5", "done", "pr:985", 3),
        // ar-6 is still open; ar-7's KPI has no value now
        row_close("ar-7", "done", "pr:987", 15),
    ];
    let got = rows(&retro::verdicts(&claims, &closes, &[], &kpis(), &effect()).unwrap());
    let s = |x: &str| Value::Str(x.into());
    assert_eq!(
        got,
        vec![
            ("ar-1".into(), "improved".into(), v("0.25"), s("981")),
            ("ar-2".into(), "flat".into(), v("3"), s("982")),
            ("ar-3".into(), "regressed".into(), v("8"), s("983")),
            ("ar-4".into(), "unproven".into(), Value::Null, Value::Null),
        ]
    );
}

#[test]
fn the_newest_close_counts_and_an_item_close_keeps_its_pr_as_the_log_has_it() {
    let claims = vec![
        claim("ar-1", "cost", 3.0),
        claim("item:judge-3", "cost", 4.0),
    ];
    let closes = vec![
        row_close("ar-1", "done", "pr:1", 40),
        row_close("ar-1", "dropped", "", 15),
        v(&format!(
            r#"{{"item":"judge-3","action":"item-moved","to":"done","pr":990,"ts":"{}"}}"#,
            ago(15)
        )),
        v(&format!(
            r#"{{"item":"judge-3","action":"item-moved","to":"review","pr":1,"ts":"{}"}}"#,
            ago(2)
        )),
    ];
    let got = rows(&retro::verdicts(&claims, &closes, &[], &kpis(), &effect()).unwrap());
    assert_eq!(got[0].1, "unproven");
    assert_eq!((got[1].1.as_str(), &got[1].3), ("improved", &v("990")));
}

#[test]
fn a_bare_pr_is_named_by_each_done_item_that_worked_the_row_and_the_cause_row_says_so() {
    let claims = vec![claim("ar-3", "ci_red", 2.0), claim("ar-9", "ci_red", 2.0)];
    let closes = vec![
        row_close("ar-3", "done", "pr:983", 15),
        row_close("ar-9", "done", "pr:1765", 15),
    ];
    let items = vs(r#"
      {"row":"agent-runtime:ar-3","pr":"o/r#983 o/s#983 o/r#12"}
      {"row":"agent-runtime:ar-30","pr":"o/x#983"}
    "#);
    let got = retro::verdicts(&claims, &closes, &items, &kpis(), &effect()).unwrap();
    assert_eq!(got[0].at("pr"), &Value::Str("o/r#983 or o/s#983".into()));
    let (text, detail) = retro::cause_row(&got[0], "14");
    assert_eq!(text, "fix(kpi): find why ci_red went from 2 to 8 after o/r#983 or o/s#983; revert it only if it is the cause #kpi/ci_red #high #size/s");
    assert_eq!(detail, "check: kpi ci_red from 8 (max 0.1), read 14d after the PR lands; kpi-thresholds is not edited");
    let (text, _) = retro::cause_row(&got[1], "14");
    assert!(text.contains("after PR 1765 (repo unknown);"), "{text}");
    assert_eq!(
        retro::cause_claim(&got[0]).to_json(),
        r#"{"kpi":"ci_red","value":8,"threshold":0.1,"bound":"max"}"#
    );
}

#[test]
fn the_tally_counts_each_verdict() {
    let vs = vs(
        r#"{"verdict":"improved"} {"verdict":"flat"} {"verdict":"regressed"} {"verdict":"unproven"} {"verdict":"improved"}"#,
    );
    assert_eq!(
        retro::tally(&vs),
        "5 checked: 2 improved, 1 flat, 1 regressed, 1 unproven"
    );
}

#[test]
fn the_done_items_are_read_from_a_day_before_the_oldest_claim() {
    let claims = vec![claim("ar-1", "cost", 1.0)];
    assert_eq!(retro::items_from(&claims, NOW), NOW - 31 * DAY);
    assert_eq!(retro::items_from(&[], NOW), NOW - DAY);
}

fn lessons() -> Value {
    v(r#"{
      "lessons": [
        {"sig": "sig-a", "claim": "always, then", "since": "2026-11-01", "project": "dotfiles"},
        {"sig": "sig-b", "claim": "once", "since": "2026-11-02", "project": "dotfiles"}
      ],
      "seen": [
        {"title": "Keep it short", "claim": "short, please", "file": "dotfiles.md", "last": "2026-12-01", "seen": 6},
        {"title": "Two", "claim": "two", "file": "dotfiles.md", "last": "2026-12-01", "seen": 2},
        {"title": "Has a sig", "claim": "once", "file": "dotfiles.md", "last": "2026-12-01", "seen": 9}
      ]
    }"#)
}

#[test]
fn a_lesson_found_in_3_sweeps_or_recurring_in_2_sessions_gets_one_guard_row() {
    let outcomes = vs(r#"
      {"lesson_hits": {"sig-a": 1, "sig-b": 1}}
      {"lesson_hits": {"sig-a": 2, "sig-b": 0}}
      {"lesson_hits": null}
    "#);
    let (rows, unread) = retro::guard_rows(&lessons(), &outcomes, 3, 2).unwrap();
    assert!(!unread);
    assert_eq!(
        rows,
        vec![
            Guard {
                key: "check(lesson): guard bfdfdb60:".into(),
                text: "check(lesson): guard bfdfdb60: lesson \"short; please\" was found again in 6 dream sweeps, from dotfiles.md, last 2026-12-01; make it a hook, test or lint, then delete the lesson".into(),
                priority: "#high",
            },
            Guard {
                key: "check(lesson): guard b4a3fdfd:".into(),
                text: "check(lesson): guard b4a3fdfd: lesson \"always; then\" recurred in 2 sessions, from dotfiles.md, written 2026-11-01; make it a hook, test or lint, then delete the lesson".into(),
                priority: "#low",
            },
        ]
    );
    assert_eq!(
        rows[1].line(),
        format!("{}\t{}\t#low", rows[1].key, rows[1].text)
    );
}

#[test]
fn guard_rows_fail_with_no_seen_markers_and_carry_an_unread_lesson_file() {
    assert!(retro::guard_rows(&v(r#"{"lessons": []}"#), &[], 3, 2).is_err());
    let doc = v(r#"{"lessons": [], "seen": [], "unread": ["x.md"]}"#);
    assert_eq!(retro::guard_rows(&doc, &[], 3, 2), Ok((Vec::new(), true)));
}

#[test]
fn a_kpi_row_stays_while_its_newest_regressed_verdict_is_not_back_to_its_from() {
    let regressed = vs(r#"
      {"kpi":"ci_red","at":1,"from":20,"bound":"max"}
      {"kpi":"ci_red","at":2,"from":2,"bound":"max"}
      {"kpi":"cost","at":1,"from":3,"bound":"max"}
      {"kpi":"gone","at":1,"from":3,"bound":"max"}
    "#);
    assert_eq!(
        retro::kpi_keep(&regressed, &kpis(), 0.1),
        vec!["kpi:ci_red".to_string(), "kpi:gone".to_string()]
    );
}

#[test]
fn key_cause_is_board_keys_sh_s() {
    use fleet_store::board_keys::key_cause;
    let k = "check(lesson): guard ab12cd34:";
    assert_eq!(
        key_cause(k).as_deref(),
        Some("check.lesson:guard+ab12cd34:")
    );
    assert_eq!(
        key_cause("Fix(Runner): a--b C/\u{e9} x").as_deref(),
        Some("fix.runner:a-=2Db+c/=C3=A9+x")
    );
    assert_eq!(key_cause("no key here"), None);
    assert_eq!(key_cause("t(a): ").as_deref(), Some("t.a:"));
    assert_eq!(key_cause(&format!("t(a): {}", "x".repeat(200))), None);
}

#[test]
fn a_close_whose_ts_is_not_a_time_fails_the_verdicts_as_fromdate_did() {
    let claims = vec![claim("ar-1", "cost", 1.0)];
    let closes = vs(r#"{"id":"ar-1","action":"done","why":"pr:7","ts":"yesterday"}"#);
    let err = retro::verdicts(&claims, &closes, &[], &kpis(), &effect()).unwrap_err();
    assert!(err.contains("\"yesterday\""), "{err}");
}

#[test]
fn a_string_seen_count_is_past_every_floor_in_jq_order_so_its_row_is_high() {
    let doc = v(
        r#"{"lessons": [{"sig": "s", "claim": "c", "since": "x", "project": "p"}],
      "seen": [{"title": "T", "claim": "t", "file": "p.md", "last": "x", "seen": "many"}]}"#,
    );
    let (rows, _) = retro::guard_rows(&doc, &[], 3, 2).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].priority, "#high");
}
