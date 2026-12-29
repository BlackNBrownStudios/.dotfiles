use super::*;
use fleet_base::test_util::{write, Scratch};

fn v(s: &str) -> Value {
    json::parse(s).unwrap_or_else(|| panic!("not JSON: {s}"))
}

fn commands() -> Commands {
    Commands::of("gate gh pr checks\ntest bats\n")
}

const AGY: &str = r#"{"event":"init","init":{"model":"gemini-3.8-flash-low","cwd":"/w/proj"}}
{"event":"step_update","step_update":{"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{"CommandLine":"bats tests/x.bats"},"output":"Command exited with code 1."}}}
{"event":"step_update","step_update":{"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{"CommandLine":"ls"},"output":"Command exited with code 0."}}}
{"event":"step_update","step_update":{"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{"CommandLine":"sleep 9"},"output":"in the background"}}}
{"event":"step_update","step_update":{"state":"ERROR","step_type":"tool","tool_name":"edit_file"}}
{"event":"step_update","step_update":{"state":"DONE","step_type":"tool","tool_name":"edit_file"}}
{"event":"step_update","step_update":{"state":"ERROR","step_type":"agent_response"}}
{"event":"result","result":{"duration_seconds":15.9,"usage":{"input_tokens":100,"output_tokens":4,"thinking_tokens":2,"cache_read_tokens":60,"total_tokens":106}}}
"#;

#[test]
fn an_agy_log_gives_its_run_uncached_input_failures_and_effort() {
    let dir = Scratch::new("headless-agy");
    write(&dir.0.join("agy_1.jsonl"), AGY);
    write(
        &dir.0.join("agy_2.jsonl"),
        "{\"event\":\"start\",\"at\":1}\n",
    );
    write(&dir.0.join("other.jsonl"), AGY);
    write(&dir.0.join("old/agy_3.jsonl"), AGY);
    let rows = agy::rows(&dir.0, &commands()).unwrap();
    assert_eq!(rows.len(), 1);
    let r = &rows[0];
    assert_eq!(r.at("session_id").text(), "agy_1");
    assert_eq!(r.at("effort").text(), "low");
    assert_eq!(r.at("duration_s").text(), "15");
    assert_eq!(r.at("edits").text(), "1");
    assert_eq!(*r.at("cost_usd"), Value::Null);
    assert_eq!(
        r.at("tokens").to_json(),
        r#"{"input":40,"output":6,"cacheCreation":0,"cacheRead":60,"total":106}"#
    );
    let m = r.at("metrics");
    assert_eq!(
        m.at("hard_errors").to_json(),
        r#"{"api_error":1,"denied":null,"tool_errors":2}"#
    );
    let a = m.at("activity");
    let counts = ["tool_calls", "test_runs", "test_failures"].map(|k| a.at(k).text());
    assert_eq!(counts, ["5", "1", "1"]);
}

#[test]
fn an_agy_log_with_no_cwd_or_input_count_says_null_beside_a_good_one() {
    let dir = Scratch::new("headless-agy-null");
    write(&dir.0.join("agy_1.jsonl"), AGY);
    let less = AGY
        .replace(r#","cwd":"/w/proj""#, "")
        .replace(r#""input_tokens":100,"#, "");
    write(&dir.0.join("agy_2.jsonl"), &less);
    let rows = agy::rows(&dir.0, &commands()).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(*rows[1].at("project"), Value::Null);
    assert_eq!(*rows[1].at("tokens").at("input"), Value::Null);
    assert!(rows[0].at("project").truthy());
    assert_eq!(rows[0].at("tokens").at("input").text(), "40");
}

#[test]
fn a_source_that_cannot_be_read_is_a_note_and_the_others_keep_their_rows() {
    let dir = Scratch::new("headless-notes");
    let db = dir.0.join("opencode.db");
    write(&db, "not a database, and long enough to have a header");
    let lane = dir.0.join("gone.db");
    write(&dir.0.join("runs/agy_1.jsonl"), AGY);
    let from = Sources {
        map: Value::Null,
        stores: Stores {
            opencode: vec![db.display().to_string()],
            codex: dir.0.join("no-codex"),
            agy: dir.0.join("runs"),
        },
        commands: commands(),
    };
    let mut notes = Vec::new();
    assert_eq!(from.rows(&mut notes).len(), 1);
    let want = format!("opencode rows unread from {}: ", db.display());
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(notes[0].starts_with(&want), "{notes:?}");
    assert_eq!(opencode::rows(&lane.display().to_string()), Ok(vec![]));
}

#[test]
fn a_rollout_is_found_by_its_whole_thread_id() {
    let dir = Scratch::new("headless-rollout");
    let file = dir
        .0
        .join("2026/10/19/rollout-2026-10-19T00-00-00-01a-2b.jsonl");
    write(&file, "{}\n");
    let stores = |codex: &str| Stores {
        opencode: vec![],
        codex: dir.0.join(codex),
        agy: dir.0.join("runs"),
    };
    assert_eq!(stores("2026").rollout("01a-2b"), Ok(Some(file)));
    assert_eq!(stores("2026").rollout("1a-2b"), Ok(None));
    assert_eq!(stores("gone").rollout("01a-2b"), Ok(None));
}

#[test]
fn a_session_id_that_is_not_plain_reaches_no_query() {
    let dir = Scratch::new("headless-messages");
    let db = dir.0.join("opencode.db");
    write(&db, "not a database, and long enough to have a header");
    let db = db.display().to_string();
    assert_eq!(opencode::messages(&db, "x' OR '1'='1"), Ok(vec![]));
    assert!(opencode::messages(&db, "ses_1").is_err());
    let gone = dir.0.join("gone.db").display().to_string();
    assert_eq!(opencode::messages(&gone, "ses_1"), Ok(vec![]));
}

#[test]
fn a_rollout_still_being_written_gives_no_row_until_it_is_whole() {
    let dir = Scratch::new("headless-codex");
    let whole = r#"{"timestamp":"2026-10-19T00:00:00.000Z","type":"session_meta","payload":{"id":"cx","cwd":"/w/proj","source":"exec"}}"#;
    let file = dir.0.join("2026/10/19/rollout-1-cx.jsonl");
    let rows = || codex::rows(&dir.0, &Value::Null, &commands()).unwrap();
    write(&file, &format!("{whole}\n{{\"timest"));
    assert!(rows().is_empty());
    write(&file, &format!("{whole}\n"));
    let got = rows();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].at("session_id").text(), "cx");
    assert_eq!(*got[0].at("cost_usd"), Value::Null);
}

#[test]
fn a_total_is_null_only_when_no_part_is_known() {
    let (one, none) = (v("1"), Value::Null);
    assert_eq!(total([&one, &none, &one]).text(), "2");
    assert_eq!(total([&none, &none]), Value::Null);
}
