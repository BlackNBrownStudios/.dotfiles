//! The registry upsert, as the bash hook's tests pinned it: an unparseable line
//! survives verbatim, only this session's old line and this host's dead-transcript lines go.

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
    fn live(&self) -> String {
        let l = self.p("live.jsonl");
        write(&l, "");
        l.to_string_lossy().into_owned()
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
        h.register(&self.p("store"), 1000);
    }
    fn rows(&self) -> Vec<Value> {
        fs::read_to_string(self.reg())
            .unwrap()
            .lines()
            .filter_map(json::parse)
            .collect()
    }
    fn col(&self, k: &str) -> Vec<String> {
        self.rows().iter().map(|v| v.at(k).text()).collect()
    }
    fn temps(&self) -> usize {
        fs::read_dir(self.p("store/alpha"))
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".sessions.jsonl.")
            })
            .count()
    }
}

#[test]
fn drops_own_old_line_and_this_hosts_dead_transcripts_keeps_the_rest_verbatim() {
    let sb = Sb::new("reg-drop");
    let (live, t) = (sb.live(), sb.hook().transcript);
    let nots = r#"{"session_id":"nots", "title":"no transcript field"}"#;
    write(
        &sb.reg(),
        &format!(
            "{{\"session_id\":\"keep\",\"transcript\":\"{live}\",\"title\":\"kept\",\"host\":\"here\"}}\n\
         {{\"session_id\":\"gone\",\"transcript\":\"/nonexistent/x.jsonl\",\"host\":\"here\"}}\n\
         {{\"session_id\":\"self\",\"transcript\":\"{t}\",\"title\":\"stale\"}}\n{nots}\n"
        ),
    );
    sb.run(&sb.hook());
    assert_eq!(sb.col("session_id"), ["keep", "nots", "self"]);
    let body = fs::read_to_string(sb.reg()).unwrap();
    assert!(!body.contains("\"title\":\"stale\""));
    assert!(body.lines().any(|l| l == nots), "kept byte for byte");
    assert_eq!(sb.temps(), 0);
}

#[test]
fn another_hosts_rows_and_rows_with_no_host_survive() {
    let sb = Sb::new("reg-hosts");
    write(
        &sb.reg(),
        concat!(
            r#"{"session_id":"razer","transcript":"/nonexistent/r.jsonl","host":"razer"}"#,
            "\n",
            r#"{"session_id":"legacy","transcript":"/nonexistent/l.jsonl"}"#,
            "\n",
            r#"{"session_id":"mine","transcript":"/nonexistent/m.jsonl","host":"here"}"#,
            "\n"
        ),
    );
    sb.run(&sb.hook());
    assert_eq!(sb.col("session_id"), ["razer", "legacy", "self"]);
}

#[test]
fn a_host_that_cannot_be_named_prunes_nothing_and_stamps_no_host() {
    let sb = Sb::new("reg-nohost");
    write(
        &sb.reg(),
        "{\"session_id\":\"mine\",\"transcript\":\"/nonexistent/m.jsonl\",\"host\":\"here\"}\n",
    );
    sb.run(&Hook {
        host: String::new(),
        ..sb.hook()
    });
    let has: Vec<(String, bool)> = sb
        .rows()
        .iter()
        .map(|v| (v.at("session_id").text(), v.get("host").is_some()))
        .collect();
    assert_eq!(has, [("mine".into(), true), ("self".into(), false)]);
}

#[test]
fn a_stop_stamps_this_machines_host() {
    let sb = Sb::new("reg-host");
    sb.run(&sb.hook());
    assert_eq!(sb.col("host"), ["here"]);
}

#[test]
fn an_unparseable_line_survives_in_place() {
    let sb = Sb::new("reg-unparse");
    let live = sb.live();
    write(
        &sb.reg(),
        &format!("not json {{\n{{\"session_id\":\"after\",\"transcript\":\"{live}\"}}\n42\n"),
    );
    sb.run(&sb.hook());
    let body = fs::read_to_string(sb.reg()).unwrap();
    let lines: Vec<&str> = body.lines().collect();
    assert_eq!((lines[0], lines[2]), ("not json {", "42"));
    assert!(body.contains("\"session_id\":\"after\"") && body.contains("\"session_id\":\"self\""));
}

// ar-2779: a failed pass once swapped in a registry of only this row. A write that cannot land
// (the registry path is a directory) leaves it as it was and no temp beside it.
#[test]
fn a_failed_rewrite_leaves_the_registry_as_it_was_and_no_temp() {
    let sb = Sb::new("reg-fail");
    fs::create_dir_all(sb.reg().join("held")).unwrap();
    sb.run(&sb.hook());
    assert!(sb.reg().join("held").is_dir());
    assert_eq!(sb.temps(), 0);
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
    assert_eq!(fs::read_to_string(sb.reg()).unwrap().lines().count(), 1);
}

#[test]
fn a_read_only_headless_session_is_not_registered() {
    let sb = Sb::new("reg-headless");
    sb.transcript(r#"{"type":"user","entrypoint":"sdk-cli","message":{"content":"q"}}"#);
    sb.run(&sb.hook());
    assert!(!sb.reg().exists());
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
fn a_runners_second_stop_replaces_its_row_and_keeps_the_runner_name() {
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
