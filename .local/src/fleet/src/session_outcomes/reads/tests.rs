use super::metrics::Reader;
use super::*;
use fleet_base::test_util::{write, Scratch};

/// The shipped command classes.
fn shipped() -> Commands {
    let conf = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../.config/agent-panel/time-use.conf"
    );
    Commands::of(&std::fs::read_to_string(conf).unwrap())
}

fn v(s: &str) -> Value {
    json::parse(s).unwrap_or_else(|| panic!("not JSON: {s}"))
}

/// The metrics of a transcript holding `lines`.
fn metrics(reader: &Reader, lines: &str) -> Value {
    let dir = Scratch::new("reads-metrics");
    let file = dir.0.join("t.jsonl");
    write(&file, lines);
    reader.read(&file).unwrap()
}

fn read(lines: &str) -> Value {
    metrics(&Reader::new(shipped()), lines)
}

/// One assistant record of one Bash call.
fn bash(id: &str, cwd: &str, cmd: &str) -> String {
    let call = Value::obj(vec![
        ("type", Value::Str("tool_use".into())),
        ("id", Value::Str(id.into())),
        ("name", Value::Str("Bash".into())),
        (
            "input",
            Value::obj(vec![("command", Value::Str(cmd.into()))]),
        ),
    ]);
    let message = Value::obj(vec![("content", Value::Arr(vec![call]))]);
    let record = Value::obj(vec![
        ("type", Value::Str("assistant".into())),
        ("cwd", Value::Str(cwd.into())),
        ("message", message),
    ]);
    format!("{}\n", record.to_json())
}

fn polls(m: &Value) -> String {
    let a = m.at("activity");
    format!("{} {}", a.at("test_runs").text(), a.at("ci_polls").text())
}

#[test]
fn activity_counts_calls_by_command_and_each_messages_tokens_once() {
    // m1 is one API message on two records; the commit message names a test command and runs none;
    // the write at the end is to the session's own notes, so the tokens after the edit stay counted.
    let m = read(
        r#"{"type":"assistant","message":{"id":"m1","usage":{"input_tokens":1,"cache_read_input_tokens":10,"cache_creation_input_tokens":2,"output_tokens":3},"content":[{"type":"text","text":"x"}]}}
{"type":"assistant","message":{"id":"m1","usage":{"input_tokens":1,"cache_read_input_tokens":10,"cache_creation_input_tokens":2,"output_tokens":3},"content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"git commit -m 'make test and bats pass'"}}]}}
{"type":"assistant","message":{"id":"m2","usage":{"output_tokens":100},"content":[{"type":"tool_use","id":"b","name":"Bash","input":{"command":"cd x && FOO=1 timeout 60 scripts/test/run.sh Bar"}},{"type":"tool_use","id":"c","name":"Edit","input":{"file_path":"/repo/a.sh"}}]}}
{"type":"assistant","message":{"id":"m3","usage":{"output_tokens":7},"content":[{"type":"tool_use","id":"d","name":"Bash","input":{"command":"gh pr checks 5 --watch"}},{"type":"tool_use","id":"e","name":"Write","input":{"file_path":"/home/u/.agent/lessons/p.md"}}]}}
"#,
    );
    assert_eq!(
        m.at("activity").to_json(),
        r#"{"tool_calls":5,"edit_calls":2,"test_runs":1,"ci_polls":1,"api_messages":3,"tokens":123,"tokens_after_last_edit":7,"compactions":{"auto":0,"manual":0}}"#
    );
}

#[test]
fn a_commit_ends_the_edit_count() {
    let m = read(
        r#"{"type":"assistant","message":{"id":"m1","usage":{"output_tokens":100},"content":[{"type":"tool_use","id":"a","name":"Bash","input":{"command":"git add -A && git commit -m x"}}]}}
{"type":"assistant","message":{"id":"m2","usage":{"output_tokens":7},"content":[{"type":"text","text":"done"}]}}
"#,
    );
    let after = m.at("activity").at("tokens_after_last_edit");
    assert_eq!(after.text(), "7");
}

#[test]
fn edit_calls_are_edit_tool_calls_never_text_that_names_one() {
    let named = r#"{"type":"system","subtype":"api-request-shape","tools":[{"name":"Edit"},{"name":"Write"},{"name":"MultiEdit"},{"name":"NotebookEdit"}]}
{"type":"user","message":{"content":"use the Edit and Write tools"}}
{"type":"assistant","message":{"id":"m1","usage":{"output_tokens":9},"content":[{"type":"text","text":"Edit Write"},{"type":"tool_use","id":"a","name":"Bash","input":{"command":"echo Edit Write"}}]}}
"#;
    let made = r#"{"type":"assistant","message":{"id":"m2","usage":{"output_tokens":1},"content":[{"type":"tool_use","id":"b","name":"Edit","input":{"file_path":"/r/a.sh"}},{"type":"tool_use","id":"c","name":"MultiEdit","input":{"file_path":"/r/b.sh"}}]}}"#;
    let edits = |m: &Value| m.at("activity").at("edit_calls").text();
    assert_eq!(edits(&read(named)), "0");
    assert_eq!(edits(&read(&format!("{named}{made}\n"))), "2");
}

#[test]
fn a_test_run_and_a_ci_poll_count_by_class_never_prose_or_a_heredoc() {
    let cmds = [
        "cat > pr.md <<'EOF'\ncargo test is green\nEOF",
        "grep -n \"x; pytest\" log",
        "timeout 300 tests/vendor/bats-core/bin/bats tests/unit/x.bats",
        "gh-run-wait 42 checks",
    ];
    let lines: String = cmds.iter().map(|c| bash("a", "", c)).collect();
    assert_eq!(polls(&read(&lines)), "1 1");
}

#[test]
fn a_session_written_wrapper_counts_by_the_text_it_runs() {
    let dir = Scratch::new("reads-wrapper");
    let script = |name: &str, body: &str| write(&dir.0.join("Logs").join(name), body);
    script(
        "gate-land.sh",
        "#!/bin/bash\n# not gh run view here\nset -e\nscripts/test/suite.sh --pr 1\n",
    );
    script("plain.sh", "sleep 600\necho 'agent-land 1'\n");
    script("test.sh", "cd x && bats tests/unit\n");
    let cwd = dir.0.display().to_string();
    let lines: String = [
        "bash Logs/gate-land.sh; echo exit=$?",
        "./Logs/gate-land.sh",
        "bash Logs/test.sh; bash Logs/gate-land.sh",
        "bash Logs/test.sh",
        "bash Logs/plain.sh",
        "bash Logs/gone.sh",
        "echo Logs/gate-land.sh",
    ]
    .iter()
    .map(|c| bash("a", &cwd, c))
    .collect();
    // the chain is the stronger of its two; plain, gone and the echoed path are neither
    assert_eq!(polls(&read(&lines)), "1 3");
}

#[test]
fn plan_gate_counts_every_exit_and_only_the_gates_own_denials() {
    let m = read(
        r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"ExitPlanMode","input":{"plan":"x"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"PreToolUse:ExitPlanMode hook error: plan-standard: 2 gap(s) for p (infra). Fix the plan file and call ExitPlanMode again."}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"b","name":"ExitPlanMode","input":{"plan":"x"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b","is_error":true,"content":"The user doesn't want to proceed with this tool use."}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c","is_error":true,"content":"PreToolUse:Bash hook error: plan-standard: not this tool"}]}}
"#,
    );
    assert_eq!(m.at("plan_gate").to_json(), r#"{"exits":2,"denied":1}"#);
    assert_eq!(
        m.at("hard_errors").to_json(),
        r#"{"api_error":0,"denied":1,"tool_errors":3}"#
    );
}

#[test]
fn guards_count_each_denial_by_the_name_its_reason_leads_with() {
    let m = read(
        r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","is_error":true,"content":"PreToolUse:Bash hook error: block-poll: This foreground loop polls"}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b","is_error":true,"content":"PreToolUse:Bash hook error: block-poll: `gh run watch` polls"}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c","is_error":true,"content":"PreToolUse:ExitPlanMode hook error: plan-standard: 1 gap(s)"}]}}
{"type":"user","message":{"content":"Stop hook feedback:\nfocus-gate: this session edited files"}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"d","is_error":true,"content":"PreToolUse:Bash hook error: Use uv add instead of bare pip."}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"e","is_error":false,"content":"PreToolUse:Bash hook error: block-poll: quoted in output"}]}}
{"type":"user","message":{"content":"please mention Stop hook feedback:\nfocus-gate: in the doc"}}
"#,
    );
    let want = r#"{"block-poll":2,"plan-standard":1,"focus-gate":1}"#;
    assert_eq!(m.at("guards").to_json(), want);
}

#[test]
fn a_lesson_sig_counts_bash_commands_after_its_day_and_a_bad_one_nothing() {
    let on = |day: &str, line: &str| {
        let stamp = format!(r#"{{"timestamp":"{day}T09:00:00Z","#);
        line.replacen('{', &stamp, 1)
    };
    let lines = [
        on("2026-10-02", &bash("a", "", "killall node")),
        on("2026-10-03", &bash("b", "", "cd x && killall node")),
        on("2026-10-04", &bash("c", "", "killall vite")),
        on(
            "2026-10-04",
            &bash("d", "", "grep -rn 'killall node' ~/.agent/lessons"),
        ),
    ]
    .concat();
    let mut reader = Reader::new(shipped());
    assert_eq!(metrics(&reader, &lines).at("lesson_hits").to_json(), "{}");
    let sigs = r#"[{"sig":"(^|[;&|]\\s*)killall\\s","since":"2026-10-02"},{"sig":"([","since":"2026-01-01"}]"#;
    reader.sigs = v(sigs).items().to_vec();
    assert_eq!(
        metrics(&reader, &lines).at("lesson_hits").to_json(),
        r#"{"(^|[;&|]\\s*)killall\\s":2}"#
    );
}

#[test]
fn uses_name_the_agents_skills_and_typed_commands_never_a_quoted_tag() {
    let m = read(
        r#"{"type":"user","message":{"content":"<command-name>/one-shot</command-name>"}}
{"type":"user","message":{"content":"<command-message>one-shot</command-message>\n<command-name>/one-shot</command-name>"}}
{"type":"user","message":{"content":"This session is being continued. Earlier: <command-name>/quoted</command-name>"}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"Agent","input":{"subagent_type":"Explore"}},{"type":"tool_use","id":"b","name":"Task","input":{}},{"type":"tool_use","id":"c","name":"Skill","input":{"skill":"final-pass"}}]}}
{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"<command-name>/inner</command-name>"},{"type":"text","text":"<command-name>/inner</command-name>"}]}}
"#,
    );
    assert_eq!(
        m.at("uses").to_json(),
        r#"{"subagents":{"Explore":1,"general-purpose":1},"skills":{"final-pass":1},"slash":{"one-shot":2}}"#
    );
}

#[test]
fn compactions_split_by_what_triggered_them() {
    let m = read(
        r#"{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"auto","preTokens":160000}}
{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"auto","preTokens":150000}}
{"type":"system","subtype":"compact_boundary","compactMetadata":{"trigger":"manual","preTokens":90000}}
{"type":"system","subtype":"turn_duration"}
{"type":"user","message":{"content":"compact_boundary is only a word here"}}
"#,
    );
    let got = m.at("activity").at("compactions");
    assert_eq!(got.to_json(), r#"{"auto":2,"manual":1}"#);
}

#[test]
fn a_closed_row_and_a_written_lesson_count_when_their_call_worked() {
    let ok = |id: &str, bad: bool| {
        format!(
            r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","is_error":{bad},"content":"x"}}]}}}}"#
        ) + "\n"
    };
    let lines = [
        bash(
            "a",
            "",
            "notes ptask p --owner agent done \"x\" --proof pr:1",
        ),
        ok("a", false),
        bash(
            "b",
            "",
            "notes ptask p --owner agent done \"y\" --unverified",
        ),
        ok("b", false),
        bash(
            "c",
            "",
            "notes ptask p --owner agent done \"z\" --proof pr:2",
        ),
        ok("c", true),
        bash("d", "", "cat >> ~/.agent/lessons/p.md <<'X'\n- l\nX"),
        ok("d", false),
        // a line cut off by a crash
        r#"{"type":"assistant","message":{"content":[{"ty"#.to_string(),
    ]
    .concat();
    let m = read(&lines);
    let done = m.at("board_done").to_json();
    assert_eq!(done, r#"{"proof":1,"unverified":1}"#);
    assert_eq!(m.at("corrections").at("lessons_written").text(), "1");
}

#[test]
fn a_subagent_run_is_its_agent_type_the_model_that_answered_and_when() {
    let dir = Scratch::new("reads-subagents");
    let (main, sub) = (dir.0.join("s.jsonl"), dir.0.join("s/subagents"));
    write(&main, "{}\n");
    let reader = Reader::new(shipped());
    let runs = || reader.read(&main).unwrap().at("subagent_runs").to_json();
    assert_eq!(runs(), "[]");
    let said = |model: &str, at: &str| {
        format!(
            r#"{{"type":"assistant","timestamp":"{at}","message":{{"model":"{model}","content":[]}}}}"#
        ) + "\n"
    };
    // the meta's model is what was asked for, so the transcript's wins; an API error's record is no answer
    write(
        &sub.join("agent-a.meta.json"),
        r#"{"agentType":"Explore","model":"inherit"}"#,
    );
    let user =
        r#"{"type":"user","timestamp":"2026-12-01T00:00:00.000Z","message":{"content":"go"}}"#;
    let answers = [
        said("<synthetic>", "2026-12-01T00:00:01.000Z"),
        said("claude-sonnet-5-5", "2026-12-01T00:00:02.000Z"),
        said("claude-opus-4-1", "2026-12-01T00:00:03.000Z"),
    ];
    write(
        &sub.join("agent-a.jsonl"),
        &format!("{user}\ntorn {{\n{}", answers.concat()),
    );
    // no file beside it names a type; one with no answer ran on no model
    let early = said("claude-opus-4-1", "2026-11-30T00:00:00.000Z");
    write(&sub.join("deep/agent-b.jsonl"), &early);
    write(&sub.join("agent-c.jsonl"), user);
    write(&sub.join("other.jsonl"), &early);
    assert_eq!(
        runs(),
        r#"[{"type":null,"model":"claude-opus-4-1","at":"2026-11-30T00:00:00.000Z"},{"type":"Explore","model":"claude-sonnet-5-5","at":"2026-12-01T00:00:02.000Z"}]"#
    );
}

#[test]
fn links_come_from_the_attachment_record_of_a_transcript_and_its_subagents() {
    let dir = Scratch::new("reads-links");
    let link = |id: &str| {
        format!(
            r#"{{"attachment":{{"type":"remote_session_change","url":"https://claude.ai/code/{id}?x=1"}}}}"#
        ) + "\n"
    };
    let quoted = Value::Str(link("session_quoted")).to_json();
    let main = dir.0.join("s.jsonl");
    write(&main, &format!("{}{quoted}\n", link("session_01Ab")));
    write(&dir.0.join("s/subagents/a.jsonl"), &link("session_02Cd"));
    write(&dir.0.join("s/subagents/a.meta"), &link("session_other"));
    let got = links(&[main, dir.0.join("s/subagents"), dir.0.join("gone")]).unwrap();
    let got: Vec<String> = got.into_iter().collect();
    assert_eq!(got, ["session_01Ab", "session_02Cd"]);
}

#[test]
fn a_transcript_that_is_gone_reads_null_and_one_that_is_there_has_its_time() {
    let dir = Scratch::new("reads-transcript");
    let mut reader = Reader::new(shipped());
    let gone = transcript(&mut reader, "s1", &dir.0.join("gone.jsonl"));
    let want = r#"{"session_id":"s1","m":null,"t":null,"links":[]}"#;
    assert_eq!(gone.to_json(), want);
    let file = dir.0.join("s.jsonl");
    write(&file, &bash("a", "", "ls"));
    let got = transcript(&mut reader, "s2", &file);
    assert_eq!(got.at("m").at("activity").at("tool_calls").text(), "1");
    assert_eq!(got.at("t").at("work_min").text(), "0");
}

#[test]
fn an_unreadable_subagent_fails_the_read_never_a_row_without_its_pr() {
    use std::os::unix::fs::PermissionsExt;
    let dir = Scratch::new("reads-subagent");
    let file = dir.0.join("s.jsonl");
    let sub = dir.0.join("s/subagents/agent-1.jsonl");
    write(&file, &bash("a", "", "ls"));
    write(&sub, &bash("b", "", "ls"));
    let reader = Reader::new(shipped());
    assert!(reader.read(&file).is_ok());
    std::fs::set_permissions(&sub, std::fs::Permissions::from_mode(0o000)).unwrap();
    let err = reader.read(&file).unwrap_err();
    assert!(err.contains("agent-1.jsonl: unreadable"), "{err}");
    let gone = reader.read(&dir.0.join("gone.jsonl")).unwrap_err();
    assert!(gone.contains("gone.jsonl: unreadable"), "{gone}");
}

#[test]
fn effort_is_the_last_assistant_lines_and_mixed_when_they_differ() {
    let line = |effort: &str| {
        format!(r#"{{"type":"assistant","effort":"{effort}","message":{{"id":"m","content":[]}}}}"#)
    };
    let fields = |m: &Value| {
        format!(
            "{} {}",
            m.at("effort").to_json(),
            m.at("effort_mixed").to_json()
        )
    };
    let one = format!("{}\n{}\n", line("medium"), line("medium"));
    assert_eq!(fields(&read(&one)), r#""medium" false"#);
    let two = format!("{}\n{}\n", line("high"), line("medium"));
    assert_eq!(fields(&read(&two)), r#""medium" true"#);
    // A transcript older than the field records none: null, not a guess.
    let none = r#"{"type":"assistant","message":{"id":"m","content":[]}}"#;
    assert_eq!(fields(&read(&format!("{none}\n"))), "null false");
}
