//! The gather's rules on hand-written input; tests/unit/day_log.bats runs the ops on stub sources.

use super::{agents, board, ci, credits, epoch, filled, gather, local, run_json, run_lines};
use agent_core::fmt::round_to;
use fleet_base::call::strs;
use fleet_base::json::{self, Value};

fn v(text: &str) -> Value {
    json::parse(text).unwrap_or_else(|| panic!("not JSON: {text}"))
}

fn vs(text: &str) -> Vec<Value> {
    json::slurp(text, "fixture").unwrap()
}

fn sh(script: &str) -> Vec<String> {
    strs(&["sh", "-c", script])
}

#[test]
fn an_empty_answer_of_any_kind_says_nothing() {
    for none in ["null", "false", "0", "0.0", "\"\"", "[]", "{}"] {
        assert!(!filled(&v(none)), "{none}");
    }
    for some in ["true", "1", "-0.5", "\"x\"", "[0]", "{\"a\":null}"] {
        assert!(filled(&v(some)), "{some}");
    }
}

#[test]
fn a_round_takes_the_exact_value_and_a_tie_goes_to_the_even_digit() {
    // 0.285 is just under its name, and `* 100 | round` lifts it to 0.29.
    assert_eq!(round_to(0.285, 2), 0.28);
    assert_eq!(round_to(0.125, 2), 0.12);
    assert_eq!(round_to(0.375, 2), 0.38);
    assert_eq!(round_to(2.5, 0), 2.0);
}

#[test]
fn an_epoch_keeps_the_stamps_fraction_and_reads_its_zone() {
    assert_eq!(epoch("1970-01-02T00:00:00Z"), Some(86_400.0));
    assert_eq!(epoch("1970-01-02T00:00:00.250Z"), Some(86_400.25));
    assert_eq!(epoch("1970-01-02T02:00:00.5+02:00"), Some(86_400.5));
    for bad in ["", "yesterday", "1970-01-02", "1970-01-02T00:00:00.x"] {
        assert_eq!(epoch(bad), None, "{bad}");
    }
}

#[test]
fn a_local_day_carries_past_the_month_and_the_year() {
    let day = |d: &str, n, at| local(d, n, at).unwrap();
    assert_eq!(
        day("2026-01-01", -1, "20:00"),
        day("2025-12-31", 0, "20:00")
    );
    assert_eq!(day("2026-02-28", 1, "00:00"), day("2026-03-01", 0, "00:00"));
    assert_eq!(day("2026-12-31", 1, "00:00"), day("2027-01-01", 0, "00:00"));
    assert!(local("2026-1-1", 0, "00:00").is_err());
}

#[test]
fn a_failed_read_says_its_last_stderr_line_or_its_exit() {
    let json = |script: &str| run_json(&sh(script), &[0, 3]);
    assert_eq!(json("echo '[1]'; exit 3").unwrap(), v("[1]"));
    assert_eq!(json("echo a >&2; echo b >&2; exit 2").unwrap_err(), "b");
    assert_eq!(json("exit 4").unwrap_err(), "exit 4");
    assert_eq!(json("echo '{'").unwrap_err(), "output is not JSON");
    assert_eq!(run_lines(&sh("echo '1 2'; echo 3")).unwrap().len(), 3);
    assert_eq!(run_lines(&sh("echo 1; exit 3")).unwrap_err(), "exit 3");
}

#[test]
fn a_program_that_answers_before_its_input_ends_does_not_block() {
    let big = vec![b'x'; 1 << 20];
    let ran = super::run(&sh("cat; cat >&2"), &big).unwrap();
    assert_eq!((ran.code, ran.out.len()), (0, big.len()));
    // One that never reads it ends with its own answer, not a broken pipe.
    assert_eq!(super::run(&sh("echo ok"), &big).unwrap().out, b"ok\n");
}

#[test]
fn a_boards_day_counts_a_close_a_drop_and_a_vanished_row_once_each() {
    let rows = |text: &str| board::by_id(vs(text)).unwrap();
    let was = rows(
        r#"{"project":"a","id":"1","state":"open","weight":1}
           {"project":"a","id":"2","state":"open","weight":2}
           {"project":"b","id":"3","state":"open","weight":3}
           {"project":"b","id":"4","state":"done","weight":9}"#,
    );
    let now = rows(
        r#"{"project":"a","id":"1","state":"done","weight":1}
           {"project":"a","id":"2","state":"dropped","weight":2}
           {"project":"b","id":"4","state":"done","weight":9}
           {"project":"c","id":"5","state":"open","weight":5}
           {"project":"a","id":"6","state":"done","weight":1}"#,
    );
    let got = board::between(&was, &now);
    let head = r#"{"opened":2,"closed":4,"done":2,"dropped":2,"open_end":1,"opened_pts":6,"done_pts":2,"dropped_pts":5,"open_pts":5,"#;
    assert!(got.to_json().starts_with(head), "{}", got.to_json());
    let by: Vec<String> = got
        .at("by_project")
        .items()
        .iter()
        .map(|p| format!("{} {}", p.at("project").text(), p.at("closed").text()))
        .collect();
    assert_eq!(by, ["c 0", "a 3", "b 1"], "most open points, then the name");

    // No ids at the start of the day: the flow is unknown, what is open is not.
    let first = board::between(&rows(""), &now).to_json();
    assert_eq!(
        first,
        r#"{"opened":null,"closed":null,"done":null,"dropped":null,"opened_pts":null,"done_pts":null,"dropped_pts":null,"open_end":1,"open_pts":5}"#
    );
    let none = board::between(&rows(""), &rows(""));
    assert_eq!(*none.at("open_end"), Value::Null);
}

#[test]
fn a_row_on_two_sheets_is_its_closed_record() {
    let twice = [
        r#"{"id":"1","state":"open"} {"id":"1","state":"done"}"#,
        r#"{"id":"1","state":"done"} {"id":"1","state":"open"}"#,
    ];
    for text in twice {
        let rows = board::by_id(vs(text)).unwrap();
        assert_eq!(rows["1"].at("state").as_str(), Some("done"), "{text}");
    }
    assert!(board::by_id(vs(r#"{"state":"open"}"#)).is_err());
}

const ITEMS: &str = r###"
{"slug":"own","agent":"claude","model":"opus","state":"done"}
{"slug":"bare","agent":"claude","state":"done"}
{"slug":"t-landed","row":"p:ar-1","trainee":"codex:gpt","agent":"codex","model":"gpt","state":"done","outcome":"landed","finished":"1970-01-02T01:00:00Z","pr":"o/r#3"}
{"slug":"t-back","row":"p:ar-2","trainee":"codex:gpt","agent":"claude","model":"opus","state":"done","outcome":"landed","finished":"1970-01-02T00:30:00Z","end_reason":"redo"}
{"slug":"t-failed","trainee":"codex:gpt","agent":"codex","state":"done","status":"failed","finished":"1970-01-02T02:00:00.5Z"}
{"slug":"t-old","trainee":"codex:gpt","agent":"codex","state":"done","outcome":"landed","finished":"1970-01-01T23:59:59Z"}
{"slug":"t-wait","trainee":"codex:gpt","agent":"codex","state":"review"}
{"slug":"t-carried","trainee":"codex:gpt","agent":"claude","model":"opus","pr_owner":"lander","state":"review"}
{"slug":"batch-1","tags":"x trainee-batch","queued":"1","agent":"claude","model":"sonnet","task":"## Queue item t-landed\n"}
{"slug":"batch-2","tags":"trainee-batch","queued":"2","agent":"claude","model":"opus","task":"do\n## Queue item t-landed (o/r#3)\n##  Queue item t-wait\n"}
"###;

fn credited(live: bool, prev: &str) -> Value {
    let mut record = v(
        r#"{"date":"1970-01-02","merged":[{"by":"own"},{"by":"bare"},{"by":"t-landed"},{"by":"gone"},{}]}"#,
    );
    let window = credits::Window {
        start: 86_400,
        end: 172_800,
        live,
    };
    credits::apply(&mut record, &v(prev), &vs(ITEMS), &window);
    record
}

#[test]
fn a_pr_is_credited_to_its_items_agent_and_a_trainees_to_the_pair() {
    let record = credited(false, "null");
    let who: Vec<String> = record
        .at("merged")
        .items()
        .iter()
        .map(|p| {
            format!(
                "{} {}",
                p.at("author").to_json(),
                p.at("reviewer").to_json()
            )
        })
        .collect();
    assert_eq!(
        who,
        [
            r#""claude:opus" null"#,
            r#""claude" null"#,
            r#""codex:gpt" "claude:opus""#, // the newest batch that names it
            "null null",
            "null null",
        ]
    );
    let tally = credits::by_agent(&record);
    assert_eq!(tally.at("no item").at("merged").f(), 1.0);
    assert_eq!(tally.at("unknown").at("merged").f(), 1.0);
    assert_eq!(
        tally.at("codex:gpt").to_json(),
        r#"{"merged":1,"waiting_review":0,"sent_back":1,"failed":1}"#,
        "a merged row is its PR and is not counted twice"
    );
}

#[test]
fn a_trainee_row_counts_on_the_day_it_ends_and_waits_only_today() {
    let rows = |record: &Value| -> Vec<String> {
        let rows = record.at("trainee").items().iter();
        rows.map(|r| format!("{} {}", r.at("row").text(), r.at("outcome").text()))
            .collect()
    };
    let past = ["ar-2 sent_back", "ar-1 merged", "t-failed failed"];
    assert_eq!(rows(&credited(false, "null")), past);
    let live = credited(true, "null");
    assert_eq!(
        rows(&live)[3..],
        ["t-carried waiting_review", "t-wait waiting_review"]
    );
    let carried = &live.at("trainee").items()[3];
    assert_eq!(carried.at("reviewer").as_str(), Some("claude:opus"));
    // A past day keeps the rows it last saw waiting, less one that closed since.
    let prev = r#"{"trainee":[{"slug":"t-landed","row":"ar-1","outcome":"waiting_review"},{"slug":"z","row":"z","outcome":"waiting_review"},{"slug":"y","row":"y","outcome":"failed"}]}"#;
    assert_eq!(rows(&credited(false, prev))[3..], ["z waiting_review"]);
}

#[test]
fn an_unread_queue_keeps_the_credits_of_the_same_pr() {
    let mut record = v(r#"{"merged":[{"repo":"o/r","number":1},{"repo":"o/s","number":1}]}"#);
    let prev =
        r#"{"merged":[{"repo":"o/r","number":1,"author":"a","reviewer":"b"}],"trainee":[1]}"#;
    credits::keep(&mut record, &v(prev));
    assert_eq!(
        record.to_json(),
        r#"{"merged":[{"repo":"o/r","number":1,"author":"a","reviewer":"b"},{"repo":"o/s","number":1,"author":null,"reviewer":null}],"trainee":[1]}"#
    );
}

#[test]
fn a_usage_snapshot_with_no_totals_or_tables_is_null_not_zero() {
    let none = agents::usage(&Value::Null).to_json();
    assert!(none.contains(r#""tokens":null"#) && none.contains(r#""by_kind":null"#));
    let some = agents::usage(&v(
        r#"{"totals":{"sessions":2,"context":9},"by_kind":{"x":{"sessions":2,"turns":3,"y":1}},"by_account":{}}"#,
    ));
    assert_eq!(some.at("tokens").at("context").f(), 9.0);
    assert_eq!(
        some.at("by_kind").to_json(),
        r#"{"x":{"sessions":2,"turns":3}}"#
    );
    assert_eq!(*some.at("by_account"), Value::Null);
}

#[test]
fn the_outcomes_tally_reads_a_missing_number_as_none() {
    let rows = vs(
        r#"{"prs":[{"number":1}],"prs_merged":1,"cost_usd":5,"time_use":{"ci":1.25},"corrections":{"interrupts":2}}
           {"prs":[],"edits":3,"cost_usd":0.285,"time_use":{"ci":0.1,"build":2},"hard_errors":{"a":1,"b":2}}
           {"cost_usd":null,"corrections":null,"time_use":null}"#,
    );
    assert_eq!(
        agents::tally(&rows).to_json(),
        r#"{"sessions":3,"no_pr":2,"no_pr_with_edits":1,"no_pr_cost_usd":0.28,"prs_merged":1,"reverted_7d":0,"interrupts":2,"hard_errors":3,"time_use":{"ci":1.3,"build":2}}"#
    );
}

#[test]
fn ask_ages_are_a_median_and_a_most_in_hours() {
    let ages = |asks: &str| agents::ask_ages(&v(asks), 10_800.0);
    let three = r#"[{"created":"1970-01-01T00:00:00Z"},{"created":"1970-01-01T02:00:00Z"},{"created":"1970-01-01T01:00:00Z"},{}]"#;
    assert_eq!(
        ages(three).unwrap().to_json(),
        r#"{"open":4,"age_h_p50":2.0,"age_h_max":3.0}"#
    );
    assert_eq!(
        ages("[]").unwrap().to_json(),
        r#"{"open":0,"age_h_p50":null,"age_h_max":null}"#
    );
    assert!(ages(r#"[{"created":"soon"}]"#).is_err());
    assert!(ages("null").is_err());
}

#[test]
fn a_conf_is_read_as_the_shell_sources_it() {
    let s = fleet_base::test_util::Scratch::new("daylog-confs");
    let conf = "# EFFECT=1\n  CALLER='a b'\nEFFECT=\"x=y\" # was read\nEFFECT=none # wins\n";
    fleet_base::test_util::write(&s.0.join("r.conf"), conf);
    fleet_base::test_util::write(&s.0.join("e.conf"), "export CALLER=c\n");
    fleet_base::test_util::write(&s.0.join("notes.txt"), "EFFECT=x\n");
    let got = agents::confs(&s.0.to_string_lossy()).unwrap();
    let got: Vec<_> = got
        .iter()
        .flat_map(|(n, kv)| {
            kv.iter()
                .map(move |(k, v)| (n.as_str(), k.as_str(), v.as_str()))
        })
        .collect();
    assert_eq!(
        got,
        [
            ("e", "CALLER", "c"),
            ("r", "CALLER", "a b"),
            ("r", "EFFECT", "none")
        ]
    );
}

#[test]
fn a_repo_row_names_each_read_that_failed_and_reads_an_absent_repo_as_no_runs() {
    let repo = ci::Repo {
        name: "O/r".into(),
        base: "main".into(),
        clone: None,
    };
    let row = |found, passes: Option<&Value>, main: Option<&Value>| {
        let mut bad = Vec::new();
        let got = ci::row(&repo, found, passes, main, &mut bad);
        (got.to_json(), bad)
    };
    let all = v(
        r#"{"github:o/r":{"runs":4,"green":3,"pass":0.75,"cancelled":1,"x":1,"workflows":{"w":{"runs":4}}}}"#,
    );
    assert_eq!(
        row(Ok(v(r#"{"runs":5}"#)), Some(&all), Some(&all)),
        (
            r#"{"runs":5,"pass":{"runs":4,"green":3,"pass":0.75,"cancelled":1},"workflows":{"w":{"runs":4}},"main":{"runs":4,"red":1}}"#.into(),
            vec![]
        )
    );
    let none = v("{}");
    let partial = v(r#"{"partial":true,"partial_why":"jobs"}"#);
    let (got, bad) = row(Ok(partial), Some(&none), None);
    assert!(got.ends_with(r#""pass":{"runs":0,"green":0,"pass":null},"workflows":{}}"#));
    assert_eq!(bad, ["O/r ci-failures: partial: jobs"]);
    assert_eq!(
        row(Err("no".into()), None, None),
        ("{}".into(), vec!["O/r ci-failures: no".to_string()])
    );
}

#[test]
fn the_timeline_is_the_days_last_50_changes_over_every_machine_in_time_order() {
    let d = fleet_base::test_util::Scratch::new("daylog-timeline");
    let path = d.join("watch.log");
    let log = agent_core::seglog::Log::at(&path).unwrap();
    std::fs::write(&path, "2026-10-27 23:59  a:1  gone\n").unwrap();
    for m in 10..60 {
        log.append("one", format!("2026-10-28 08:{m}  a:1  n{m}"), 1 << 20)
            .unwrap();
    }
    log.append("two", "2026-10-28 08:30  b:1  from two", 1 << 20)
        .unwrap();
    let got = json::texts(&Value::Arr(gather::timeline(&path, "2026-10-28")));
    // 51 lines that day: the oldest goes, and the other machine's line sits at its own minute.
    assert_eq!(got.len(), 50);
    assert_eq!(got[0], "2026-10-28 08:11  a:1  n11");
    assert_eq!(got[20], "2026-10-28 08:30  b:1  from two");
    assert_eq!(got[49], "2026-10-28 08:59  a:1  n59");
}
