use super::*;
use std::path::PathBuf;

/// Stores and a registry under a directory of their own, removed with it.
struct Kept(PathBuf);

impl Drop for Kept {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

impl Kept {
    fn new(tag: &str) -> Kept {
        let dir = std::env::temp_dir().join(format!("conversation-{}-{tag}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        Kept(dir)
    }

    fn write(&self, rel: &str, body: &str) -> PathBuf {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
        p
    }

    fn page(&self, id: &str, want: Want) -> Result<Option<Page>, String> {
        let stores = Stores {
            opencode: vec![self.0.join("opencode.db").display().to_string()],
            codex: self.0.join("codex"),
            agy: self.0.join("runs"),
        };
        find(&self.0.join("sessions"), &stores, id, want)
    }
}

const NEWEST: Want = Want {
    before: None,
    after: None,
    limit: 100,
};

/// Each event as `kind id words`, `!` before a failed result.
fn drawn(events: &[Event]) -> Vec<String> {
    let one = |e: &Event| {
        let (id, fail) = (
            e.id.as_deref().unwrap_or(e.role),
            ["", "!"][e.error as usize],
        );
        let tool = e
            .tool
            .as_deref()
            .map_or(String::new(), |t| format!("{t}: "));
        format!("{fail}{} {id} {tool}{}", e.kind, e.text.full())
    };
    events.iter().map(one).collect()
}

const CODEX: &str = r##"{"timestamp":"2026-12-01T00:00:00.000Z","type":"session_meta","payload":{"id":"cx-1"}}
{"timestamp":"2026-12-01T00:00:01.000Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# AGENTS.md rules"}]}}
{"timestamp":"2026-12-01T00:00:02.000Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"fix it"}]}}}
{"timestamp":"2026-12-01T00:00:03.000Z","type":"response_item","payload":{"type":"function_call","call_id":"c1","name":"shell","arguments":"{\"command\":\"ls\"}"}}
{"timestamp":"2026-12-01T00:00:04.000Z","type":"response_item","payload":{"type":"function_call_output","call_id":"c1","output":"a.txt"}}
{"timestamp":"2026-12-01T00:00:05.000Z","type":"response_item","payload":{"type":"custom_tool_call","call_id":"c2","name":"exec","input":"run()"}}
{"timestamp":"2026-12-01T00:00:06.000Z","type":"response_item","payload":{"type":"custom_tool_call_output","call_id":"c2","output":[{"type":"input_text","text":"Script failed"},{"type":"input_text","text":"exit 1"}]}}
{"timestamp":"2026-12-01T00:00:07.000Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"done"}]}}}
"##;

#[test]
fn a_codex_session_reads_its_rollout_without_the_rules_fed_as_the_user() {
    let kept = Kept::new("codex");
    kept.write(
        "codex/2026/12/01/rollout-2026-12-01T00-00-00-cx-1.jsonl",
        CODEX,
    );
    let page = kept.page("cx-1", NEWEST).unwrap().unwrap();
    assert_eq!(
        drawn(&page.events),
        [
            "text user fix it",
            "tool_use c1 shell: ls",
            "tool_result c1 a.txt",
            "tool_use c2 exec: run()",
            "!tool_result c2 Script failed\nexit 1",
            "text assistant done",
        ]
    );
    assert_eq!(page.events[0].ts, "2026-12-01T00:00:02.000Z");
    assert_eq!((page.start, page.end), (0, CODEX.len() as u64));
}

#[test]
fn a_codex_script_fails_when_a_command_it_ran_did() {
    let ran = |code: &str, out: &str| {
        format!(
            r#"Script completed{NL}{{"chunk_id":"a","exit_code":{code},"output":"{out}"}}"#,
            NL = "\n"
        )
    };
    assert!(codex_command_failed(&ran("101", "")));
    assert!(codex_command_failed(&(ran("0", "") + &ran("1", ""))));
    assert!(!codex_command_failed(&ran(
        "0",
        r#"{\"chunk_id\":\"b\",\"exit_code\":1}"#
    )));
    assert!(!codex_command_failed(r#"Script completed "exit_code":1"#));
}

const AGY: &str = r#"{"event":"start","at":1}
not json
{"event":"step_update","step_update":{"step_index":1,"state":"ACTIVE","step_type":"agent_response","text_delta":"I will "}}
{"event":"step_update","step_update":{"step_index":2,"state":"ACTIVE","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{"CommandLine":"ls"}}}}
{"event":"step_update","step_update":{"step_index":1,"state":"DONE","step_type":"agent_response","text_delta":"look."}}
{"event":"step_update","step_update":{"step_index":2,"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{"CommandLine":"ls"},"output":"a.txt"}}}
{"event":"step_update","step_update":{"step_index":4,"state":"DONE","step_type":"tool","tool_name":"run_command","tool_info":{"parameters":{"CommandLine":"false"},"output":"Command exited with code 1."}}}
{"event":"step_update","step_update":{"step_index":5,"state":"DONE","step_type":"tool","tool_name":"view_file","tool_info":{"parameters":{"Path":"/log"},"output":"Command exited with code 1."}}}
{"event":"step_update","step_update":{"step_index":3,"state":"ERROR","step_type":"tool","tool_name":"read_file","tool_info":{"parameters":{"Path":"/gone","StartLine":1},"error":{"message":"no such file"}}}}
{"event":"result","result":{"status":"ERROR","error":"quota"}}
"#;

#[test]
fn an_agy_session_reads_its_run_log_with_each_steps_words_joined() {
    let kept = Kept::new("agy");
    kept.write("runs/agy_1.jsonl", AGY);
    let page = kept.page("agy_1", NEWEST).unwrap().unwrap();
    assert_eq!(
        drawn(&page.events),
        [
            "text assistant I will look.",
            "tool_use 2 run_command: ls",
            "tool_result 2 a.txt",
            "tool_use 4 run_command: false",
            "!tool_result 4 Command exited with code 1.",
            "tool_use 5 view_file: /log",
            "tool_result 5 Command exited with code 1.",
            "tool_use 3 read_file: /gone",
            "!tool_result 3 no such file",
            "text assistant Error: quota",
        ]
    );
}

#[test]
fn a_log_read_whole_pages_by_event_with_no_gap_or_overlap() {
    let kept = Kept::new("pages");
    kept.write("runs/agy_1.jsonl", AGY);
    let at = |before, after, limit| {
        let want = Want {
            before,
            after,
            limit,
        };
        let p = kept.page("agy_1", want).unwrap().unwrap();
        (p.start, p.end, p.events.len())
    };
    assert_eq!(at(None, None, 4), (6, 10, 4));
    assert_eq!(at(Some(2), None, 4), (0, 2, 2));
    assert_eq!(at(None, Some(10), 4), (10, 10, 0));
    assert_eq!(at(None, Some(8), 4), (8, 10, 2));
    assert_eq!(at(None, Some(99), 4), (10, 10, 0));
}

#[test]
fn an_opencode_record_is_the_users_words_or_the_models_words_and_calls() {
    let rec = |kind: &str, data: &str| {
        message(&Message {
            kind: kind.into(),
            at_ms: 1_793_948_218_004,
            data: data.into(),
        })
    };
    let user = rec("user", r#"{"text":"fix it"}"#);
    assert_eq!(drawn(&user), ["text user fix it"]);
    assert!(user[0].ts.starts_with("2026-11-"), "{}", user[0].ts);
    let said = r#"{"content":[{"type":"reasoning","text":"hm"},{"type":"text","text":"ok"},
        {"type":"tool","id":"t1","name":"bash","state":{"status":"completed","input":{"command":"ls"},"metadata":{"exit":0},"content":[{"type":"text","text":"a.txt"}]}},
        {"type":"tool","id":"t4","name":"shell","state":{"status":"completed","input":{"command":"false"},"metadata":{"exit":1},"content":[]}},
        {"type":"tool","id":"t2","name":"read","state":{"status":"error","input":{"path":"/x"},"error":{"message":"gone"}}},
        {"type":"tool","id":"t3","name":"bash","state":{"status":"running","input":{"command":"sleep"}}}],
        "error":{"type":"aborted","message":"Aborted"}}"#;
    assert_eq!(
        drawn(&rec("assistant", said)),
        [
            "text assistant ok",
            "tool_use t1 bash: ls",
            "tool_result t1 a.txt",
            "tool_use t4 shell: false",
            "!tool_result t4 ",
            r#"tool_use t2 read: {"path":"/x"}"#,
            "!tool_result t2 gone",
            "tool_use t3 bash: sleep",
            "text assistant Error: Aborted",
        ]
    );
    assert!(rec("idle", r#"{"outcome":"succeeded"}"#).is_empty());
}

#[test]
fn a_claude_session_reads_the_transcript_its_registry_row_names_and_a_deleted_one_is_none() {
    let kept = Kept::new("claude");
    let line = "{\"type\":\"user\",\"message\":{\"content\":\"hi\"}}\n";
    let file = kept.write("projects/c1.jsonl", line);
    let row = serde_json::json!({ "session_id": "c1", "transcript": file });
    kept.write("sessions/dotfiles/sessions.jsonl", &format!("{row}\n"));
    let page = kept.page("c1", NEWEST).unwrap().unwrap();
    assert_eq!(drawn(&page.events), ["text user hi"]);
    std::fs::remove_file(file).unwrap();
    assert!(kept.page("c1", NEWEST).unwrap().is_none());
}

#[test]
fn a_session_nothing_kept_is_none_and_an_unread_db_is_an_error() {
    let kept = Kept::new("none");
    kept.write("runs/agy_1.jsonl", "{\"event\":\"start\",\"at\":1}\n");
    kept.write("secret.jsonl", AGY);
    for id in ["ses_1", "agy_1", "", "../secret"] {
        assert!(kept.page(id, NEWEST).unwrap().is_none(), "{id}");
    }
    kept.write(
        "opencode.db",
        "not a database, and long enough to have a header",
    );
    let e = kept.page("ses_1", NEWEST).unwrap_err();
    assert!(e.contains("opencode.db"), "{e}");
}

#[test]
fn what_one_machine_asks_another_is_what_that_one_reads() {
    let want = Want {
        before: Some(12),
        after: None,
        limit: 80,
    };
    let argv = argv("ses_1", want);
    assert_eq!(
        argv,
        [
            "hub",
            "conversation",
            "ses_1",
            "--before",
            "12",
            "--limit",
            "80"
        ]
    );
    let (id, got) = asked(&argv[2..]).unwrap();
    assert_eq!(
        (id, got.before, got.after, got.limit),
        ("ses_1", Some(12), None, 80)
    );
    let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
    for bad in [
        "ses_1",
        "ses_1 --limit",
        "ses_1 --limit x",
        "a/b --limit 5",
        "--limit 5",
    ] {
        assert!(asked(&words(bad)).is_none(), "{bad}");
    }
    assert_eq!(
        elsewhere("hub/a:1"),
        Ok(vec![]),
        "a gone pane is asked of no machine"
    );
}
