//! What a Stop registers, and that its row is added to the project's registry with no other changed.

use super::*;
use fleet_base::test_util::{write, Scratch};

/// A sandbox: the store root, the project dir `alpha`, a transcript with one Edit call.
struct Sb {
    s: Scratch,
}

impl Sb {
    fn new(name: &str) -> Sb {
        let s = Scratch::new(name);
        fs::create_dir_all(s.0.join("alpha")).unwrap();
        fs::create_dir_all(s.0.join("store/alpha")).unwrap();
        let sb = Sb { s };
        sb.transcript(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Edit"}]}}"#,
        );
        sb
    }
    fn p(&self, rel: &str) -> PathBuf {
        self.s.0.join(rel)
    }
    fn transcript(&self, body: &str) {
        write(&self.p("self.jsonl"), &format!("{body}\n"));
    }
    fn hook(&self) -> Hook {
        Hook {
            sid: "self".into(),
            transcript: self.p("self.jsonl").to_string_lossy().into_owned(),
            project_dir: self.p("alpha"),
            project: "alpha".into(),
            history: self.p("history.jsonl"),
            agentctl: String::new(),
            harness: "claude".into(),
            host: "here".into(),
            usage: |_| None,
        }
    }
    fn reg(&self) -> PathBuf {
        self.p("store/alpha/sessions.jsonl")
    }
    fn run(&self, h: &Hook) {
        h.register(&self.p("store"), 1000).unwrap();
    }
    fn rows(&self) -> Vec<Value> {
        file::rows(&self.reg()).unwrap()
    }
    fn col(&self, k: &str) -> Vec<String> {
        self.rows().iter().map(|v| v.at(k).text()).collect()
    }
}

#[test]
fn a_stop_adds_its_row_to_its_own_hosts_segment_and_changes_no_other() {
    let sb = Sb::new("reg-add");
    let old = concat!(
        r#"{"session_id":"gone", "transcript":"/nonexistent/x.jsonl","host":"here"}"#,
        "\nnot json {\n",
        r#"{"session_id":"self","updated":1,"title":"stale"}"#,
        "\n"
    );
    write(&sb.reg(), old);
    sb.run(&sb.hook());
    assert!(file::text(&sb.reg()).unwrap().starts_with(old));
    assert_eq!(sb.col("session_id"), ["gone", "self"]);
    assert_eq!(sb.rows()[1].at("title").text(), "");
    let live = fs::read_to_string(sb.p("store/alpha/sessions.d/live-here.jsonl")).unwrap();
    assert_eq!(live.lines().count(), 1);
    assert_eq!(sb.rows()[1].at("host").text(), "here");
}

#[test]
fn a_row_that_cannot_be_written_is_an_error() {
    let sb = Sb::new("reg-fail");
    let host = String::new();
    let nameless = Hook { host, ..sb.hook() };
    assert!(nameless.register(&sb.p("store"), 1000).is_err());
    write(&sb.p("store/alpha/sessions.d"), "not a directory");
    assert!(sb.hook().register(&sb.p("store"), 1000).is_err());
}

#[test]
fn a_stop_after_its_worktree_is_reaped_stays_under_the_recorded_project() {
    let sb = Sb::new("reg-reaped");
    let t = sb.hook().transcript;
    write(
        &sb.reg(),
        &format!("{{\"session_id\":\"self\",\"transcript\":\"{t}\",\"project\":\"alpha\"}}\n"),
    );
    sb.run(&Hook {
        project_dir: sb.p("alpha-wt-reaped"),
        project: "alpha-wt-reaped".into(),
        ..sb.hook()
    });
    assert_eq!(sb.col("session_id"), ["self"]);
    assert!(!sb.p("store/alpha-wt-reaped").exists());
}

#[test]
fn the_first_stop_creates_the_registry_with_one_line() {
    let sb = Sb::new("reg-first");
    sb.run(&sb.hook());
    assert_eq!(file::text(&sb.reg()).unwrap().lines().count(), 1);
}

#[test]
fn a_read_only_headless_session_is_not_registered() {
    let sb = Sb::new("reg-headless");
    sb.transcript(r#"{"type":"user","entrypoint":"sdk-cli","message":{"content":"q"}}"#);
    sb.run(&sb.hook());
    assert!(file::files(&sb.p("store"), "").all().unwrap().is_empty());
}

#[test]
fn a_read_only_interactive_session_is_registered_with_no_edits() {
    let sb = Sb::new("reg-interactive");
    sb.transcript("{\"type\":\"api-request-shape\",\"tools\":[{\"name\":\"Edit\"},{\"name\":\"Write\"}]}\n{\"type\":\"user\",\"entrypoint\":\"cli\",\"message\":{\"content\":\"q\"}}");
    sb.run(&sb.hook());
    assert_eq!(
        (sb.col("session_id"), sb.col("edits")),
        (vec!["self".into()], vec!["0".into()])
    );
}

#[test]
fn edits_counts_the_edit_tool_calls_not_the_lines_that_name_them() {
    let sb = Sb::new("reg-edits");
    sb.transcript(concat!(
        r#"{"type":"api-request-shape","tools":[{"name":"Edit"},{"name":"Write"},{"name":"MultiEdit"},{"name":"NotebookEdit"}]}"#, "\n",
        r#"{"type":"attachment","attachment":{"type":"prompt_snapshot","tools":[{"name":"Edit"}]}}"#, "\n",
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"x"},{"type":"tool_use","name":"Edit"},{"type":"tool_use","name":"Write"}]}}"#, "\n",
        r#"{"type":"assistant","message":{"content":[{"type":"text","name":"Edit"},"a string block"]}}"#, "\n",
        r#"{"type":"assistant","name":"Edit","message":{"content":"a string body"}}"#, "\n",
        r#"{"type":"user","message":{"content":[{"type":"tool_use","name":"Edit"}]}}"#, "\n",
        r#"[{"type":"tool_use","name":"Edit"}]"#, "\n",
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"NotebookEdit"}]}}"#, "\n",
        r#"not json "name":"Edit""#));
    sb.run(&sb.hook());
    assert_eq!(sb.col("edits"), ["3"]);
}

#[test]
fn a_read_only_agentctl_runner_is_registered_with_its_runner_name() {
    let sb = Sb::new("reg-runner");
    write(&sb.p("self.jsonl"), "");
    sb.run(&Hook {
        agentctl: "shepherd".into(),
        ..sb.hook()
    });
    let r = &sb.rows()[0];
    assert_eq!(
        (r.at("edits").text(), r.at("agentctl").text()),
        ("0".into(), "shepherd".into())
    );
}

#[test]
fn a_runners_second_stop_answers_for_it_and_keeps_the_runner_name() {
    let sb = Sb::new("reg-runner2");
    let h = Hook {
        agentctl: "shepherd".into(),
        ..sb.hook()
    };
    sb.run(&h);
    sb.run(&h);
    assert_eq!(
        (sb.col("session_id"), sb.col("agentctl")),
        (vec!["self".into()], vec!["shepherd".into()])
    );
}

#[test]
fn a_session_by_hand_carries_no_runner_name() {
    let sb = Sb::new("reg-hand");
    sb.run(&sb.hook());
    assert!(sb.rows()[0].get("agentctl").is_none());
}

#[test]
fn first_prompt_skips_a_slash_command_in_the_accounts_history() {
    let sb = Sb::new("reg-prompt");
    write(
        &sb.p("history.jsonl"),
        "{\"sessionId\":\"other\",\"display\":\"not mine\"}\n{\"sessionId\":\"self\",\"display\":\"/one-shot\"}\n{\"sessionId\":\"self\",\"display\":\"from the bnb\\naccount\"}\n",
    );
    sb.run(&sb.hook());
    assert_eq!(sb.col("first_prompt"), ["from the bnb account"]);
    // No history file: no prompt.
    assert_eq!(
        first_prompt(&sb.p("history.jsonl").with_file_name("none"), "self"),
        ""
    );
}

#[test]
fn a_stop_records_its_harness_and_no_base_url() {
    let sb = Sb::new("reg-harness");
    sb.run(&Hook {
        harness: "lazer-reserve".into(),
        ..sb.hook()
    });
    assert_eq!(sb.col("harness"), ["lazer-reserve"]);
    sb.run(&sb.hook());
    assert_eq!(sb.col("harness"), ["claude"]);
    assert!(sb.rows()[0].get("base_url").is_none());
}

#[test]
fn usage_fields_land_in_their_order_and_a_hook_payload_gates_the_run() {
    let sb = Sb::new("reg-usage");
    let usage: fn(&str) -> Option<Value> =
        |_| json::parse(r#"{"tokens":5,"cost_usd":1.5,"other":1}"#);
    sb.run(&Hook { usage, ..sb.hook() });
    let r = &sb.rows()[0];
    assert_eq!(
        (r.at("cost_usd").text(), r.at("tokens").text()),
        ("1.5".into(), "5".into())
    );
    assert!(r.get("other").is_none() && r.get("duration_s").is_some());
    assert!(Hook::from_env(r#"{"session_id":"self","stop_hook_active":true}"#).is_none());
    assert!(Hook::from_env("not json").is_none());
}
