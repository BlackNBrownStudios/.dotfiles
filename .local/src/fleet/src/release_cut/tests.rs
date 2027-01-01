use super::cut::prepare_row;
use super::forge::{budget_secs, changed_files, run_id};
use super::window::{board_lacks, cut_time, landed_rows, unverified};
use super::{json, read_words, Value};

fn v(s: &str) -> Value {
    json::parse(s).expect("json")
}

#[test]
fn board_lacks_names_the_missing_field() {
    assert!(board_lacks(&v(r#"{"windows":[{"closed_uncommitted":0}]}"#)).is_none());
    assert!(board_lacks(&v(r#"{"windows":[]}"#)).is_none());
    assert!(board_lacks(&v("{}")).unwrap().contains("has no .windows:"));
    assert!(board_lacks(&v(r#"{"windows":[{"project":"g"}]}"#))
        .unwrap()
        .contains("has no .windows[].closed_uncommitted"));
    assert!(board_lacks(&v(r#"{"windows":3}"#))
        .unwrap()
        .contains("jq exit 5"));
    assert!(board_lacks(&v(r#"{"windows":[1]}"#))
        .unwrap()
        .contains("jq exit 5"));
}

#[test]
fn landed_rows_keep_this_repos_merged_rows() {
    let sp = v(r#"{"tasks":[
        {"id":"a","state":"done","commit":"abcdef1"},
        {"id":"b","state":"done","commit":"abc"},
        {"id":"c","state":"open","commit":"abcdef2"},
        {"id":"d","state":"done","commit":"abcdef3","pr_repo":"other/thing"},
        {"id":"e","state":"done","commit":"abcdef4","pr_repo":"x/Game"},
        {"state":"done","commit":"abcdef5","priority":"urgent"}]}"#);
    assert_eq!(
        landed_rows(&sp, "o/game", |_| true),
        "a=abcdef1 e=abcdef4 -=abcdef5"
    );
    assert_eq!(
        landed_rows(&sp, "o/game", |t| t.at("priority").as_str()
            == Some("urgent")),
        "-=abcdef5"
    );
}

#[test]
fn cut_time_takes_cut_then_due_and_checks_its_shape() {
    let h = json::text("18:00");
    assert_eq!(
        cut_time(&v(r#"{"cut":"2026-12-01T09:30","due":"2026-12-02"}"#), &h),
        Ok("2026-12-01T09:30".into())
    );
    assert_eq!(
        cut_time(&v(r#"{"due":"2026-12-02"}"#), &h),
        Ok("2026-12-02T18:00".into())
    );
    assert_eq!(cut_time(&v("{}"), &h), Ok(String::new()));
    assert_eq!(
        cut_time(&v(r#"{"cut":"2026-12-01 9:30"}"#), &h),
        Err("2026-12-01 9:30".into())
    );
    assert_eq!(
        cut_time(&v(r#"{"due":"2026-12-02"}"#), &json::text("9")),
        Err("2026-12-02T9".into())
    );
}

#[test]
fn budget_secs_sums_p90_times_the_factor() {
    let b = r#"{"workflows":{"cut":{"jobs":{"a":{"p90":1.5},"b":{"p90":2},"c":{"p90":"x"}}}}}"#;
    assert_eq!(budget_secs(b, "cut"), Some(630));
    assert_eq!(budget_secs(b, "other"), None);
    assert_eq!(
        budget_secs(r#"{"workflows":{"cut":{"jobs":{"a":{}}}}}"#, "cut"),
        None
    );
    assert_eq!(budget_secs("", "cut"), None);
    assert_eq!(budget_secs(r#"{"workflows":[]}"#, "cut"), None);
}

#[test]
fn run_id_reads_the_run_url() {
    assert_eq!(
        run_id("https://github.com/o/g/actions/runs/12345\n"),
        "12345"
    );
    assert_eq!(run_id("created\n"), "");
}

#[test]
fn read_words_keeps_the_rest_in_the_last_field() {
    assert_eq!(read_words("1 2 abc 4", 5), ["1", "2", "abc", "4", ""]);
    assert_eq!(read_words("  7 env  build x ", 3), ["7", "env", "build x"]);
}

#[test]
fn unverified_lists_done_epics_without_proof() {
    let stats = v(
        r#"[{"profile":"p","name":"g","epics":[{"id":"e1","verified":false},{"id":"e2","verified":true},{"id":"e3"}]},
        {"profile":"q","name":"g","epics":[{"id":"e2","verified":false}]}]"#,
    );
    let sp = v(
        r#"{"tasks":[{"id":"e1","state":"done"},{"id":"e2","state":"done"},{"id":"e3","state":"done"},{"state":"done"},{"id":"e1","state":"open"}]}"#,
    );
    assert_eq!(unverified(&stats, &sp, "p", "g"), Ok("e1".into()));
    assert_eq!(unverified(&stats, &v("{}"), "p", "g"), Err(()));
    assert_eq!(
        unverified(
            &stats,
            &v(r#"{"tasks":[{"id":1,"state":"done"}]}"#),
            "p",
            "g"
        ),
        Err(())
    );
}

#[test]
fn changed_files_match_the_cut_inputs() {
    let c = v(
        r#"{"files":[{"filename":".github/workflows/cut.yml"},{"filename":"src/a.rs"},{"filename":"tools/x"}]}"#,
    );
    let pre = [
        json::text(".github/workflows/cut.yml"),
        json::text("tools/"),
    ];
    assert_eq!(
        changed_files(&c, &pre).as_deref(),
        Some(".github/workflows/cut.yml tools/x")
    );
    assert_eq!(changed_files(&v("{}"), &pre).as_deref(), Some(""));
    assert_eq!(changed_files(&c, &[Value::Null]), None);
}

#[test]
fn the_prepare_row_is_one_the_agent_board_takes() {
    let [text, goal, check] = prepare_row(
        "game v1.2.0",
        "v1.2.0",
        "develop",
        "api/package.json",
        "main is at 1.1.9",
    );
    let typed = agent_core::md::row_type_area(&format!("- [ ] {text}"));
    assert_eq!(typed, Some(("run".into(), "release".into())), "{text}");
    assert!(goal.starts_with("goal: main holds game v1.2.0"), "{goal}");
    assert_eq!(check, "check: api/package.json on main reads 1.2.0");
}
