use super::*;
use crate::acct::textfile::textfile;

const NOW: i64 = 1_800_000_000;

fn v(text: &str) -> Value {
    json::parse(text).unwrap()
}

fn rows(text: &str) -> Vec<Value> {
    v(text).items().to_vec()
}

/// A Claude row that has room, with a week read.
fn ok_row(name: &str, rank: u32, extra: &str) -> String {
    format!(
        r#"{{"name":"{name}","kind":"claude","dir":"/d/{name}","email":"{name}@x","state":"ok","rank":{rank},
        "live":2,"working":1,"working_cost":1,"week_used":40,"week_gone":50,"five_hour":10,"burn":1.234,
        "sustain":2.5,"paced":true,"resets":{},"run_out":null,"on_pace_burn":null,"on_pace_idle":null,
        "usd_24h":3.7,"plan":"max","rate":1,"reserve":10,"window":604800,"read_at":null,
        "room":{{"ok":true,"reason":null,"reasons":[],"why":null,"reserve":10,"headroom_points":5}}{extra}}}"#,
        NOW + 3600
    )
}

#[test]
fn round_and_floor_are_jqs() {
    assert_eq!(num(round_to(1.005, 100.0)), "1");
    assert_eq!(num(round_to(2.5, 1.0)), "3");
    assert_eq!(num(round_to(-2.5, 1.0)), "-3");
    assert_eq!(floor(&Value::Num(12.9)), "12");
}

#[test]
fn day_time_is_a_dash_a_weekday_or_a_date_past_six_days() {
    assert_eq!(day_time(&Value::Null, NOW), "-");
    assert_eq!(
        day_time(&Value::Num(NOW as f64 + 3600.0), NOW),
        clock::local_hm(NOW + 3600)
    );
    let far = NOW + 7 * 86400;
    assert_eq!(
        day_time(&Value::Num(far as f64), NOW),
        clock::local_md_hm(far)
    );
    let edge = NOW + 6 * 86400;
    assert_eq!(
        day_time(&Value::Num(edge as f64), NOW),
        clock::local_hm(edge)
    );
}

#[test]
fn the_on_pace_word_is_now_a_time_after_reset_or_a_dash() {
    let t = |n: i64| Value::Num(n as f64);
    assert_eq!(on_pace_word(&Value::Null, &Value::Null, NOW), "-");
    assert_eq!(on_pace_word(&Value::Null, &t(NOW + 5), NOW), "after-reset");
    assert_eq!(on_pace_word(&t(NOW), &Value::Null, NOW), "now");
    assert_eq!(
        on_pace_word(&t(NOW + 60), &Value::Null, NOW),
        clock::local_hm(NOW + 60)
    );
}

#[test]
fn the_slack_names_its_source_or_its_window() {
    assert_eq!(setting_text("default", "10 points"), "10 points (default)");
    assert_eq!(
        setting_text("window 1800000000", "15 points"),
        format!("15 points to {}", clock::local_hm(1_800_000_000))
    );
}

#[test]
fn the_fleet_line_says_burn_against_what_the_windows_carry() {
    let r = rows(&format!("[{}]", ok_row("a", 1, "")));
    let fleet = usage::fleet(&r, NOW);
    let line = fleet_line(&fleet, NOW, "slack 10 points (default)");
    assert!(
        line.starts_with("fleet: 2 live (1 working), burn 1.2/h vs "),
        "{line}"
    );
    assert!(line.contains("slack 10 points (default)"), "{line}");
    assert!(line.contains("back on pace: not at this burn"), "{line}");
}

#[test]
fn the_fleet_line_names_the_account_back_on_pace_and_what_is_unread() {
    let mut a = v(&ok_row("a", 1, ""));
    a.put("on_pace_burn", Value::Num(NOW as f64 - 1.0));
    a.put("on_pace_idle", Value::Num(NOW as f64 + 600.0));
    let mut fleet = usage::fleet(&[a], NOW);
    fleet.put(
        "unread",
        v(&format!(
            r#"[{{"name":"u","working":2,"since":{}}}]"#,
            NOW - 100
        )),
    );
    let line = fleet_line(&fleet, NOW, "x");
    assert!(line.contains(", back on pace: a now; if idle a "), "{line}");
    let hm = &clock::local_hm(NOW - 100)[4..];
    assert!(
        line.ends_with(&format!(
            "; u unread since {hm}, its 2 working sessions not in the burn"
        )),
        "{line}"
    );
}

#[test]
fn a_status_row_is_one_padded_line_and_a_failed_one_says_so() {
    let mut bad = v(&ok_row("b", 2, ""));
    bad.put("state", Value::Str("unread".into()));
    let r = vec![v(&ok_row("a", 1, "")), bad];
    let t = status_table(&r, NOW, "x");
    let lines: Vec<&str> = t.lines().collect();
    assert_eq!(
        lines[0],
        "SOURCE   5H   WEEK  GONE  RUNS-OUT    RESETS      LIVE  24H-$   BURN/H KEEPS/H ON-PACE     ROOM       KIND          DETAIL"
    );
    assert!(
        lines[1].starts_with("a        10%  40%   50%   -           "),
        "{}",
        lines[1]
    );
    assert!(
        lines[1]
            .ends_with(" 2     $3      1.23   2.5     after-reset ok         claude        a@x"),
        "{}",
        lines[1]
    );
    assert_eq!(lines[2], "b        fetch failed (2 live)");
    assert!(lines[3].starts_with("fleet: "));
}

#[test]
fn a_dollar_source_shows_its_budget_in_detail() {
    let mut r = v(&ok_row("k", 1, ""));
    r.put("kind", Value::Str("litellm-key".into()));
    r.put("usd_used", Value::Num(1.2345));
    r.put("usd_max", Value::Num(5.5));
    let t = status_table(&[r], NOW, "x");
    assert!(
        t.lines()
            .nth(1)
            .unwrap()
            .ends_with("litellm-key   $1.23 of $5"),
        "{t}"
    );
}

#[test]
fn the_textfile_writes_a_series_per_account_and_the_fleet_sum() {
    let mut a = v(&ok_row("a", 1, ""));
    a.put("email", Value::Str("a\"b\\c@x".into()));
    a.put("parent", Value::Str("p".into()));
    let fleet = usage::fleet(std::slice::from_ref(&a), NOW);
    let t = textfile(&[a], &fleet);
    let l = r#"account="a",kind="claude",email="a\"b\\c@x""#;
    for want in [
        format!("claude_account_read_ok{{{l}}} 1\n"),
        format!("claude_account_week_used_percent{{{l}}} 40\n"),
        format!("claude_account_room{{{l}}} 1\n"),
        format!("claude_account_room_headroom_points{{{l}}} 5\n"),
        format!("claude_account_paced{{{l}}} 1\n"),
        format!("claude_account_parent{{{l},parent=\"p\"}} 1\n"),
        format!("claude_account_room_reason{{{l},reason=\"ok\"}} 1\n"),
        format!("claude_account_burn_points_per_hour{{{l}}} 1.234\n"),
        format!("claude_account_cost_24h_usd{{{l}}} 3.7\n"),
        "claude_fleet_live_sessions 2\n".to_string(),
    ] {
        assert!(t.contains(&want), "{want} missing from\n{t}");
    }
    assert!(
        !t.contains("run_out_timestamp_seconds{"),
        "a null series is skipped"
    );
    assert!(
        !t.contains("claude_account_usd_budget"),
        "a null series is skipped"
    );
}

#[test]
fn an_unread_account_has_no_room_series_and_no_reason() {
    let mut a = v(&ok_row("a", 1, ""));
    a.put("state", Value::Str("unread".into()));
    let t = textfile(&[a], &usage::fleet(&[], NOW));
    assert!(t.contains("claude_account_read_ok{account=\"a\",kind=\"claude\",email=\"a@x\"} 0\n"));
    assert!(!t.contains("claude_account_room{"));
    assert!(!t.contains("room_reason"));
    assert!(
        !t.contains("claude_fleet_burn"),
        "no burn line with no Claude account summed"
    );
}

fn refused(name: &str, rank: u32, reasons: &str, reason: &str, why: &str) -> String {
    ok_row(name, rank, "").replace(
        r#""room":{"ok":true,"reason":null,"reasons":[],"why":null"#,
        &format!(r#""room":{{"ok":false,"reason":"{reason}","reasons":{reasons},"why":"{why}""#),
    )
}

#[test]
fn the_pick_is_the_best_ranked_account_with_room() {
    let r = rows(&format!("[{},{}]", ok_row("b", 2, ""), ok_row("a", 1, "")));
    let p = pick(&r, NOW);
    assert_eq!((p.name.as_str(), p.dir.as_str()), ("a", "/d/a"));
    assert_eq!(p.line, "a (40% of its week, 50% gone)");
    assert_eq!(p.why, "");
}

#[test]
fn with_no_room_the_why_names_the_closest_account_and_the_others_within_pace() {
    let r = vec![
        v(&refused(
            "a",
            1,
            r#"["five_hour"]"#,
            "five_hour",
            "out of its 5h window",
        )),
        v(&refused(
            "b",
            2,
            r#"["max_live"]"#,
            "max_live",
            "at its sessions",
        )),
        v(&refused("c", 3, r#"["pace"]"#, "pace", "over pace")),
    ];
    let p = pick(&r, NOW);
    assert_eq!(p.name, "");
    let t = clock::local_hm(NOW + 3600);
    assert_eq!(
        p.why,
        format!(
            "no account has room; a is the closest, out of its 5h window, lasts to its reset {t}; b is within its weekly pace but at its sessions"
        )
    );
    assert!(!p.unread);
}

#[test]
fn an_unread_account_and_no_account_are_each_their_own_why() {
    let mut u = v(&refused(
        "a",
        1,
        r#"["unread"]"#,
        "unread",
        "cannot be read",
    ));
    u.put("state", Value::Str("unread".into()));
    let p = pick(std::slice::from_ref(&u), NOW);
    assert!(p.unread);
    assert_eq!(p.why, "no account has room and one cannot be read");
    let p = pick(&[], NOW);
    assert_eq!(p.why, "no account has room under its weekly pace");
}

#[test]
fn room_json_splits_accounts_from_sources_and_sums_the_fleet() {
    let mut s = v(&ok_row("k", 3, ""));
    s.put("kind", Value::Str("litellm-key".into()));
    let r = vec![v(&ok_row("a", 1, "")), s];
    let j = room_json(&r, &pick(&r, NOW), NOW);
    assert_eq!(j.at("pick").as_str(), Some("a"));
    assert!(is_null(j.at("why")));
    assert_eq!(j.at("accounts").items().len(), 1);
    assert_eq!(j.at("sources").items()[0].at("name").as_str(), Some("k"));
    assert_eq!(
        j.at("sources").items()[0].at("kind").as_str(),
        Some("litellm-key")
    );
    assert!(j.at("fleet").at("carries").f() >= 0.0);
    let keys: Vec<&str> = match &j {
        Value::Obj(kv) => kv.iter().map(|(k, _)| k.as_str()).collect(),
        _ => vec![],
    };
    assert_eq!(keys, ["pick", "why", "accounts", "sources", "fleet"]);
}

#[test]
fn a_refused_row_keeps_its_reasons_and_adds_its_own() {
    let mut r = v(&refused("a", 1, r#"["pace"]"#, "pace", "over"));
    refuse(&mut r, "route", "spent".into());
    assert_eq!(r.at("room").at("ok"), &Value::Bool(false));
    assert_eq!(r.at("room").at("reason").as_str(), Some("route"));
    assert_eq!(json::texts(r.at("room").at("reasons")), ["pace", "route"]);
    assert_eq!(r.at("room").at("why").as_str(), Some("spent"));
    let mut ok = v(&ok_row("a", 1, ""));
    refuse(&mut ok, "route", "w".into());
    assert_eq!(json::texts(ok.at("room").at("reasons")), ["route"]);
}

#[test]
fn a_source_sentence_is_its_room_or_its_why() {
    let mut r = v(&ok_row("k", 1, ""));
    assert_eq!(room_sentence(&r), "k: room, 40% of its window used");
    assert_eq!(room_exit(&r), 0);
    r.put("usd_used", Value::Num(1.234));
    r.put("usd_max", Value::Num(5.0));
    r.put("rpd", Value::Num(100.0));
    r.put("rpd_used", Value::Num(7.0));
    assert_eq!(
        room_sentence(&r),
        "k: room, 40% of its window used ($1.23 of $5), 7 of its rpd 100 requests today"
    );
    let n = v(&refused(
        "k",
        1,
        r#"["unread"]"#,
        "unread",
        "cannot be read",
    ));
    assert_eq!(room_sentence(&n), "k: cannot be read");
    assert_eq!(room_exit(&n), 2);
    let p = v(&refused("k", 1, r#"["pace"]"#, "pace", "over"));
    assert_eq!(room_exit(&p), 1);
}

#[test]
fn check_usage_names_the_accounts_it_cannot_read() {
    let mut bad = v(&ok_row("b", 2, ""));
    bad.put("state", Value::Str("unread".into()));
    assert_eq!(
        check_usage(&[v(&ok_row("a", 1, "")), bad.clone()]),
        ("cannot read usage of b".into(), 1)
    );
    assert_eq!(
        check_usage(&[v(&ok_row("a", 1, ""))]),
        ("usage read on 1 accounts".into(), 0)
    );
}

fn source(name: &str, reasons: &str, alert: bool, state: &str) -> Value {
    let mut r = v(&refused(name, 1, reasons, "pace", "over"));
    r.put("kind", Value::Str("codex".into()));
    r.put("alert", Value::Bool(alert));
    r.put("state", Value::Str(state.into()));
    r
}

#[test]
fn check_pace_trips_on_unread_over_pace_and_a_pool_that_runs_out() {
    assert_eq!(check_pace(&[], NOW), ("no sources read".into(), 1));
    let ok = source("x", "[]", true, "ok");
    assert_eq!(
        check_pace(std::slice::from_ref(&ok), NOW),
        ("every source on pace (1 sources)".into(), 0)
    );
    let over = source("y", r#"["pace","reserve"]"#, true, "ok");
    let un = source("z", "[]", true, "unread");
    let quiet = source("q", r#"["pace"]"#, false, "ok");
    assert_eq!(
        check_pace(&[ok, over, un, quiet], NOW),
        ("unread: z; over pace: y pace+reserve".into(), 1)
    );
}

#[test]
fn check_underuse_finds_a_plan_that_loses_its_week_at_the_reset() {
    let mut r = source("codex", "[]", true, "ok");
    r.put("paced", Value::Bool(true));
    r.put("week_used", Value::Num(20.5));
    r.put("week_gone", Value::Num(80.0));
    r.put("resets", Value::Num(NOW as f64 + 5.0 * 3600.0 + 60.0));
    let want = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(
        check_underuse(std::slice::from_ref(&r), NOW, 12.0, 30.0, &[]),
        (
            "under-used near its reset: codex 20% used, 80% of its week gone, resets in 5h".into(),
            1
        )
    );
    assert_eq!(
        check_underuse(std::slice::from_ref(&r), NOW, 4.0, 30.0, &[]),
        ("no source under-used near its reset (1 sources)".into(), 0)
    );
    assert_eq!(
        check_underuse(std::slice::from_ref(&r), NOW, 12.0, 30.0, &want(&["nope"])),
        ("not a paced source: nope".into(), 1)
    );
    assert_eq!(
        check_underuse(&[], NOW, 12.0, 30.0, &[]),
        ("no sources read".into(), 1)
    );
}

#[test]
fn cost_rounds_each_session_to_the_cent_and_skips_one_with_no_id() {
    let answer = r#"{"status":"success","data":{"result":[
        {"metric":{"session_id":"s1"},"value":[1,"1.239"]},
        {"metric":{},"value":[1,"9"]},
        {"metric":{"session_id":"s2"},"value":[1,"0"]}]}}"#;
    assert_eq!(cost(answer).unwrap().to_json(), r#"{"s1":1.24,"s2":0}"#);
    assert_eq!(cost(r#"{"data":{"result":[]}}"#).unwrap().to_json(), "{}");
    let nan = r#"{"data":{"result":[{"metric":{"session_id":"s1"},"value":[1,"NaN"]}]}}"#;
    assert_eq!(
        cost(nan).unwrap().to_json(),
        "{}",
        "a NaN sample is no cost"
    );
    assert!(cost("not json").is_none());
    assert!(cost(r#"{"status":"error"}"#).is_none());
}

#[test]
fn the_model_ids_are_the_gateways_in_its_order() {
    assert_eq!(
        model_ids(r#"{"data":[{"id":"a"},{"id":"b"}]}"#),
        Some(vec!["a".into(), "b".into()])
    );
    assert_eq!(model_ids(r#"{"error":"x"}"#), None);
}

#[test]
fn the_gateway_snapshot_copies_named_fields_only() {
    let teams = v(
        r#"{"teams":[{"team_id":"t1","team_alias":"ops","spend":1,"max_budget":9,
        "metadata":{"priority":"high","note":"n"},"secret":"x"}]}"#,
    );
    let keys = v(
        r#"{"keys":[{"key_alias":"k","team_id":"t1","spend":2,"models":null,"token":"sk-x",
        "blocked":null,"metadata":{"consumer":"hub"}},"junk"]}"#,
    );
    let routing = v(r#"{"aliases":{"a":"b"},"fallbacks":{"b":["c"]}}"#);
    let s = gateway_snapshot(&teams, &keys, &v("[]"), &routing, "http://g", "", 5.0).unwrap();
    assert_eq!(
        s.to_json(),
        r#"{"at":5,"url":"http://g","config":null,"teams":[{"alias":"ops","id":"t1","spend":1,"max_budget":9,"blocked":false,"budget_duration":null,"budget_reset_at":null,"priority":"high","note":"n"}],"keys":[{"alias":"k","team":"ops","spend":2,"max_budget":null,"blocked":false,"budget_duration":null,"budget_reset_at":null,"models":[],"consumer":"hub","priority":null,"note":null}],"sources":[],"aliases":{"a":"b"},"fallbacks":{"b":["c"]}}"#
    );
    assert!(!s.to_json().contains("sk-x"));
}

#[test]
fn a_second_page_of_keys_is_refused() {
    let teams = v("[]");
    let more = v(r#"{"keys":[],"total_pages":2}"#);
    let counted = v(r#"{"keys":[{"key_alias":"k"}],"total_count":2}"#);
    for keys in [more, counted] {
        assert_eq!(
            gateway_snapshot(&teams, &keys, &v("[]"), &Value::Null, "u", "c", 1.0),
            Err(Refused::MoreKeys)
        );
    }
    let s = gateway_snapshot(&teams, &v("{}"), &v("[]"), &Value::Null, "u", "c", 1.0).unwrap();
    assert_eq!(s.at("config").as_str(), Some("c"));
    assert!(is_null(s.at("aliases")));
}

#[test]
fn prometheus_down_blanks_only_the_dollars() {
    let mut r = v(&ok_row("a", 1, ""));
    r.put("usd_24h", Value::Null);
    let t = status_table(&[r], NOW, "x");
    let line = t.lines().nth(1).unwrap();
    assert!(line.starts_with("a        10%  40%   50%   "), "{line}");
    assert!(line.contains(" 2     -       1.23   2.5 "), "{line}");
}

#[test]
fn with_no_room_a_closest_account_that_burns_says_when_it_runs_out() {
    let mut a = v(&refused("a", 1, r#"["pace"]"#, "pace", "1 point over"));
    a.put("run_out", Value::Num((NOW + 7200) as f64));
    let p = pick(&[a], NOW);
    let t = clock::local_hm(NOW + 7200);
    assert_eq!(
        p.why,
        format!("no account has room; a is the closest, 1 point over, runs out {t} at this rate")
    );
}

#[test]
fn one_account_unread_does_not_stop_a_start_on_the_other() {
    let mut u = v(&refused("alt", 1, r#"["unread"]"#, "unread", "x"));
    u.put("state", Value::Str("unread".into()));
    let p = pick(&[v(&ok_row("main", 2, "")), u], NOW);
    assert_eq!(p.name, "main");
    assert_eq!(p.why, "");
    assert!(p.unread);
}

/// Two accounts 80% used with half their week gone, 10 live each at 0.1 an hour.
fn pool_rows() -> Vec<Value> {
    ["main", "alt"]
        .iter()
        .map(|name| {
            let mut r = v(&ok_row(name, 1, ""));
            for (k, n) in [
                ("week_used", 80.0),
                ("resets", (NOW + 84 * 3600) as f64),
                ("live", 10.0),
                ("working", 10.0),
                ("working_cost", 10.0),
                ("burn", 1.0),
                ("rate", 0.1),
                ("on_pace_idle", (NOW + 151_200) as f64),
            ] {
                r.put(k, Value::Num(n));
            }
            r
        })
        .collect()
}

#[test]
fn the_fleet_line_and_room_json_carry_the_same_pool() {
    let r = pool_rows();
    let fleet = usage::fleet(&r, NOW);
    // 10 above the reserve on each, both reset in 84 h: 20 over 84 h is 0.24 an hour; at 2 an
    // hour the pool is into the reserve in 10 h, before the resets
    let line = fleet_line(&fleet, NOW, "slack 5 points (default)");
    let want = format!(
        "fleet: 20 live (20 working), burn 2/h vs 0.2/h sustainable (8.4x, carries ~2 Opus, slack 5 points (default)), into the reserve {} before the resets, back on pace: not at this burn; if idle main ",
        clock::local_hm(NOW + 36_000)
    );
    assert!(line.starts_with(&want), "{line}");
    let j = room_json(&r, &pick(&r, NOW), NOW);
    assert_eq!(j.at("fleet").at("carries").to_json(), "2");
    assert_eq!(j.at("fleet").at("rate").to_json(), "0.1");
    let t = textfile(&r, &fleet);
    for want in [
        "claude_fleet_session_rate_points_per_hour 0.1\n".to_string(),
        "claude_fleet_live_sessions 20\n".to_string(),
        "claude_fleet_burn_points_per_hour 2\n".to_string(),
        format!("claude_fleet_run_out_timestamp_seconds {}\n", NOW + 36_000),
    ] {
        assert!(t.contains(&want), "{want} missing from\n{t}");
    }
    assert!(
        t.contains("claude_fleet_sustain_points_per_hour 0.238"),
        "{t}"
    );
    assert!(!t.contains("working_sessions"), "{t}");
    assert_eq!(
        check_pace(&r, NOW).0,
        format!(
            "the Claude accounts run into the reserve {}, before the resets",
            clock::local_hm(NOW + 36_000)
        )
    );
    // negative control: with no Claude account read, live stays and no pool line is written
    let mut un = r.clone();
    un.iter_mut()
        .for_each(|r| r.put("state", Value::Str("unread".into())));
    let t = textfile(&un, &usage::fleet(&un, NOW));
    assert!(t.contains("claude_fleet_live_sessions 20\n"), "{t}");
    for gone in [
        "claude_fleet_burn",
        "claude_fleet_sustain",
        "claude_fleet_run_out",
    ] {
        assert!(!t.contains(gone), "{gone} in\n{t}");
    }
}

#[test]
fn a_working_session_off_opus_shows_its_cost_on_the_fleet_line() {
    let mut a = v(&ok_row("main", 1, ""));
    let mut b = v(&ok_row("alt", 2, ""));
    for (r, live, cost) in [(&mut a, 1.0, 1.0), (&mut b, 2.0, 0.8)] {
        r.put("live", Value::Num(live));
        r.put("working", Value::Num(live));
        r.put("working_cost", Value::Num(cost));
    }
    let rows = [a.clone(), b.clone()];
    let line = fleet_line(&usage::fleet(&rows, NOW), NOW, "x");
    assert!(
        line.starts_with("fleet: 3 live (3 working, 1.8 at Opus cost), burn "),
        "{line}"
    );
    // negative control: the same three on Opus
    b.put("working_cost", Value::Num(2.0));
    let line = fleet_line(&usage::fleet(&[a, b], NOW), NOW, "x");
    assert!(
        line.starts_with("fleet: 3 live (3 working), burn "),
        "{line}"
    );
}

#[test]
fn the_textfile_labels_an_email_only_where_there_is_one_and_lists_every_reason() {
    let mut main = v(&refused("main", 1, r#"["pace","five_hour"]"#, "pace", "x"));
    main.put("five_hour", Value::Num(26.0));
    main.put("five_hour_resets", Value::Num(1_793_763_599.0));
    let mut alt = v(&ok_row("alt", 2, ""));
    alt.put("email", Value::Str(String::new()));
    let t = textfile(&[main, alt], &usage::fleet(&[], NOW));
    let l = r#"account="main",kind="claude",email="main@x""#;
    for want in [
        format!("claude_account_five_hour_percent{{{l}}} 26\n"),
        format!("claude_account_five_hour_resets_timestamp_seconds{{{l}}} 1793763599\n"),
        format!("claude_account_room_reason{{{l},reason=\"pace\"}} 1\n"),
        format!("claude_account_room_reason{{{l},reason=\"five_hour\"}} 1\n"),
        "claude_account_week_used_percent{account=\"alt\",kind=\"claude\"} 40\n".into(),
    ] {
        assert!(t.contains(&want), "{want} missing from\n{t}");
    }
    for line in t.lines().filter(|s| s.starts_with("claude_account_")) {
        let main = line.contains("account=\"main\"");
        assert_eq!(main, line.contains("email="), "{line}");
    }
}

#[test]
fn the_textfile_covers_a_dollar_budget_with_no_pace() {
    let mut key = v(&ok_row("res", 1, ""));
    key.put("kind", Value::Str("litellm-key".into()));
    key.put("email", Value::Str(String::new()));
    key.put("paced", Value::Bool(false));
    key.put("sustain", Value::Null);
    key.put("usd_used", Value::Num(5.0));
    key.put("usd_max", Value::Num(20.0));
    key.put("parent", Value::Str("lazer".into()));
    let mut codex = source("codex", "[]", true, "ok");
    codex.put("email", Value::Str(String::new()));
    let t = textfile(&[codex, key], &usage::fleet(&[], NOW));
    for want in [
        r#"claude_account_usd_used{account="res",kind="litellm-key"} 5"#,
        r#"claude_account_usd_budget{account="res",kind="litellm-key"} 20"#,
        r#"claude_account_paced{account="res",kind="litellm-key"} 0"#,
        r#"claude_account_paced{account="codex",kind="codex"} 1"#,
        r#"claude_account_reserve_percent{account="codex",kind="codex"} 10"#,
        r#"claude_account_parent{account="res",kind="litellm-key",parent="lazer"} 1"#,
    ] {
        assert!(t.contains(&format!("{want}\n")), "{want} missing from\n{t}");
    }
    assert!(
        !t.contains("sustain_points_per_hour{account=\"res\""),
        "{t}"
    );
    assert!(
        !t.contains("claude_account_parent{account=\"codex\""),
        "{t}"
    );
}

#[test]
fn check_pace_trips_on_an_unread_source_even_muted_but_leaves_a_claude_unread_to_check_usage() {
    let muted = source("res", "[]", false, "unread");
    let mut claude = v(&ok_row("alt", 2, ""));
    claude.put("state", Value::Str("unread".into()));
    assert_eq!(check_pace(&[muted, claude], NOW), ("unread: res".into(), 1));
}

#[test]
fn check_underuse_judges_only_paced_sources_by_default() {
    let under = |name: &str, kind: &str, paced: bool| {
        let mut r = source(name, "[]", true, "ok");
        r.put("kind", Value::Str(kind.into()));
        r.put("paced", Value::Bool(paced));
        r.put("week_used", Value::Num(10.0));
        r.put("week_gone", Value::Num(85.0));
        r.put("resets", Value::Num((NOW + 24 * 3600) as f64));
        r
    };
    let rows = [
        under("codex", "codex", true),
        under("res", "litellm-key", false),
    ];
    assert_eq!(
        check_underuse(&rows, NOW, 48.0, 30.0, &[]),
        (
            "under-used near its reset: codex 10% used, 85% of its week gone, resets in 24h".into(),
            1
        )
    );
    let want = ["res".to_string()];
    assert_eq!(
        check_underuse(&rows, NOW, 48.0, 30.0, &want),
        ("not a paced source: res".into(), 1)
    );
}

#[test]
fn a_key_with_no_models_is_an_empty_catalog_not_a_failed_read() {
    assert_eq!(model_ids(r#"{"data":[]}"#), Some(vec![]));
}
