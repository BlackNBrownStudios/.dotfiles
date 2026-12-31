use super::classes::job_patterns;
use super::*;
use crate::transcript::test_util::*;
use std::fs;

#[test]
fn time_use_buckets_a_gap_by_what_ended_it() {
    let lines = [
        at(0, r#""type":"user","message":{"content":"go"}"#),
        at(
            2,
            r#""type":"assistant","message":{"content":[{"type":"tool_use","id":"b1","name":"Bash","input":{}}]}"#,
        ),
        // A foreground tool and a task notification: jobs, 10 + 20.
        at(
            12,
            r#""type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b1","content":"ok"}]}"#,
        ),
        at(
            32,
            r#""type":"queue-operation","operation":"enqueue","content":"<task-notification> done""#,
        ),
        at(
            32,
            r#""type":"assistant","message":{"content":[{"type":"tool_use","id":"q1","name":"AskUserQuestion","input":{}}]}"#,
        ),
        // AskUserQuestion's answer and a typed prompt: human, 30 + 40.
        at(
            62,
            r#""type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"q1","content":"a"}]}"#,
        ),
        at(102, r#""type":"user","message":{"content":"next"}"#),
        // A peer's message and a system record: parked, 50 + 60.
        at(
            152,
            r#""type":"queue-operation","operation":"enqueue","content":"<cross-session-message from=\"x\"> Shepherd""#,
        ),
        at(212, r#""type":"system","subtype":"informational""#),
        // A long model turn is work, 7; a typed prompt queued while busy is human, 8.
        at(219, r#""type":"assistant","message":{"content":[]}"#),
        at(
            227,
            r#""type":"queue-operation","operation":"enqueue","content":"also this""#,
        ),
    ];
    let text = lines.join("\n");
    assert_eq!(
        time_use(&text, &[]),
        TimeUse {
            work_min: 2 + 7,
            jobs_min: 30,
            human_min: 78,
            parked_min: 110,
            ..TimeUse::default()
        }
    );
}

#[test]
fn time_use_ignores_sidechains_snapshots_and_out_of_order_lines() {
    let lines = [
        at(0, r#""type":"user","message":{"content":"go"}"#),
        // A subagent's entry and a snapshot's nested timestamp must not split the gap.
        at(
            30,
            r#""type":"assistant","isSidechain":true,"message":{"content":[]}"#,
        ),
        r#"{"type":"file-history-snapshot","snapshot":{"timestamp":"2026-10-30T12:45:00.000Z"}}"#
            .to_string(),
        at(
            60,
            r#""type":"queue-operation","operation":"enqueue","content":"<task-notification>""#,
        ),
        // Written out of order: no negative gap, and the next gap runs from the max.
        at(59, r#""type":"assistant","message":{"content":[]}"#),
        at(61, r#""type":"assistant","message":{"content":[]}"#),
    ];
    assert_eq!(
        time_use(&lines.join("\n"), &[]),
        TimeUse {
            work_min: 1,
            jobs_min: 60,
            ..TimeUse::default()
        }
    );
    assert_eq!(time_use("", &[]), TimeUse::default());
}

#[test]
fn time_use_reads_past_bookkeeping_at_a_gaps_end() {
    let lines = [
        at(0, r#""type":"user","message":{"content":"go"}"#),
        // An api-request written just ahead of the prompt it sends: human, 30.
        at(30, r#""type":"api-request""#),
        at(30, r#""type":"user","message":{"content":"back"}"#),
        // A mistyped command's system line, then the retry: human, 40.
        at(
            70,
            r#""type":"system","subtype":"informational","content":"Unknown command""#,
        ),
        at(70, r#""type":"user","message":{"content":"/compact"}"#),
        // A dequeue is bookkeeping too; the notification behind it is jobs, 50.
        at(120, r#""type":"queue-operation","operation":"dequeue""#),
        at(
            120,
            r#""type":"user","message":{"content":"<task-notification>x"}"#,
        ),
        // Bookkeeping with nothing real inside the window: parked, 60. The prompt 20
        // minutes later is its own gap: human, 20.
        at(180, r#""type":"pr-link""#),
        at(200, r#""type":"user","message":{"content":"late"}"#),
    ];
    assert_eq!(
        time_use(&lines.join("\n"), &[]),
        TimeUse {
            jobs_min: 50,
            human_min: 90,
            parked_min: 60,
            ..TimeUse::default()
        }
    );
}

/// An assistant entry calling one tool, with the command already quoted for JSON.
fn call(min: u64, id: &str, name: &str, input: &str) -> String {
    at(
        min,
        &format!(
            r#""type":"assistant","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"{name}","input":{input}}}]}}"#
        ),
    )
}

/// The result of a call that went on in the background under `field`.
fn launched(min: u64, id: &str, field: &str, task: &str) -> String {
    at(
        min,
        &format!(
            r#""type":"user","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"started"}}]}},"toolUseResult":{{"{field}":"{task}"}}"#
        ),
    )
}

fn notified(min: u64, inner: &str) -> String {
    at(
        min,
        &format!(
            r#""type":"queue-operation","operation":"enqueue","content":"<task-notification> {inner}""#
        ),
    )
}

fn peer(min: u64) -> String {
    at(
        min,
        r#""type":"queue-operation","operation":"enqueue","content":"<cross-session-message from=\"x\"> hi""#,
    )
}

const PATTERNS: [(Wait, &str); 2] = [(Wait::Gate, "agent-land"), (Wait::Test, "run.sh")];

const GATE: &str = r#"{"command":"cd x && agent-land 1 --item x","run_in_background":true}"#;

const TEST: &str = r#"{"command":"scripts/test/run.sh Foo","run_in_background":true}"#;

const OTHER: &str = r#"{"command":"sleep 1","run_in_background":true}"#;

fn buckets(lines: &[String]) -> TimeUse {
    time_use(&lines.join("\n"), &PATTERNS)
}

#[test]
fn time_use_counts_a_gap_by_the_job_still_running_whatever_ended_it() {
    let got = buckets(&[
        call(0, "g", "Bash", GATE),
        launched(0, "g", "backgroundTaskId", "tg"),
        // A peer's message and a typed prompt during the gate: gate, 10 + 20.
        peer(10),
        at(30, r#""type":"user","message":{"content":"how is it"}"#),
        // Its own notification: gate, 30. Nothing is running after it.
        notified(60, "<tool-use-id>g</tool-use-id> <status>failed</status>"),
        // A peer's message with nothing running: parked, 40.
        peer(100),
    ]);
    assert_eq!(
        got,
        TimeUse {
            gate_min: 60,
            parked_min: 40,
            ..TimeUse::default()
        }
    );
}

#[test]
fn a_build_job_counts_as_jobs_in_time_use_and_reads_build_when_open() {
    let patterns = [(Wait::Test, "run.sh"), (Wait::Build, "unity-method.sh")];
    const BUILD: &str =
        r#"{"command":"scripts/authoring/unity-method.sh RenderCli","run_in_background":true}"#;
    let lines = [
        call(0, "b", "Bash", BUILD),
        launched(0, "b", "backgroundTaskId", "tb"),
        peer(30),
    ];
    let (used, open) = walk(&lines.join("\n"), &patterns);
    // The wait is `jobs`, never `test`: a build is not a test run, and no stat of its own.
    assert_eq!(
        used,
        TimeUse {
            jobs_min: 30,
            ..TimeUse::default()
        }
    );
    assert_eq!(open, "build");
    // A test beside it still wins the open class, as a gate does over a test.
    let both = [
        call(0, "b", "Bash", BUILD),
        launched(0, "b", "backgroundTaskId", "tb"),
        call(1, "t", "Bash", TEST),
        launched(1, "t", "backgroundTaskId", "tt"),
    ];
    assert_eq!(walk(&both.join("\n"), &patterns).1, "test");
}

#[test]
fn time_use_splits_gate_test_and_other_jobs_and_ranks_them() {
    let got = buckets(&[
        call(0, "o", "Bash", OTHER),
        launched(0, "o", "backgroundTaskId", "to"),
        // Other job alone: jobs, 10.
        peer(10),
        call(10, "t", "Bash", TEST),
        launched(10, "t", "backgroundTaskId", "tt"),
        // Test beside it: test, 20.
        peer(30),
        call(30, "g", "Bash", GATE),
        launched(30, "g", "backgroundTaskId", "tg"),
        // Gate beside both: gate, 40.
        notified(
            70,
            "<tool-use-id>g</tool-use-id> <status>completed</status>",
        ),
        // Gate gone: test, 50.
        notified(
            120,
            "<tool-use-id>t</tool-use-id> <status>completed</status>",
        ),
        // Test gone: jobs, 60.
        notified(
            180,
            "<tool-use-id>o</tool-use-id> <status>completed</status>",
        ),
    ]);
    assert_eq!(
        got,
        TimeUse {
            gate_min: 40,
            test_min: 70,
            jobs_min: 70,
            ..TimeUse::default()
        }
    );
}

#[test]
fn time_use_an_open_dialog_is_you_even_with_a_gate_running() {
    let got = buckets(&[
        call(0, "g", "Bash", GATE),
        launched(0, "g", "backgroundTaskId", "tg"),
        call(0, "q", "AskUserQuestion", "{}"),
        at(
            30,
            r#""type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"q","content":"a"}]}"#,
        ),
        // The dialog is answered and the gate still runs: gate, 10.
        peer(40),
    ]);
    assert_eq!(
        got,
        TimeUse {
            gate_min: 10,
            human_min: 30,
            ..TimeUse::default()
        }
    );
}

#[test]
fn time_use_a_foreground_gate_counts_and_ends_with_its_result() {
    let got = buckets(&[
        call(0, "g", "Bash", r#"{"command":"agent-land 1"}"#),
        at(
            10,
            r#""type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"g","content":"ok"}]}"#,
        ),
        peer(30),
    ]);
    assert_eq!(
        got,
        TimeUse {
            gate_min: 10,
            parked_min: 20,
            ..TimeUse::default()
        }
    );
}

#[test]
fn time_use_a_monitor_event_does_not_end_its_watch_but_an_expiry_does() {
    let got = buckets(&[
        call(0, "m", "Monitor", r#"{"command":"agent-land 1 --item x"}"#),
        launched(0, "m", "taskId", "tm"),
        // An event, by task id and with no status: the watch stays open, gate, 10 + 10.
        notified(
            10,
            r#"<task-id>tm</task-id> <summary>Monitor event: x</summary>"#,
        ),
        peer(20),
        // The expiry ends the gap as gate, 10, and ends the watch: parked, 10.
        notified(
            30,
            r#"<task-id>tm</task-id> <event>[Monitor expired after 30m]</event>"#,
        ),
        peer(40),
    ]);
    assert_eq!(
        got,
        TimeUse {
            gate_min: 30,
            parked_min: 10,
            ..TimeUse::default()
        }
    );
}

#[test]
fn time_use_a_task_stop_ends_the_job_it_names() {
    let got = buckets(&[
        call(0, "g", "Bash", GATE),
        launched(0, "g", "backgroundTaskId", "tg"),
        peer(10),
        call(10, "t2", "Bash", TEST),
        launched(10, "t2", "backgroundTaskId", "tt"),
        call(10, "s", "TaskStop", r#"{"task_id":"tg"}"#),
        at(
            10,
            r#""type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"s","content":"ok"}]},"toolUseResult":{"task_id":"tg"}"#,
        ),
        // The gate was stopped, the test still runs: test, 20.
        peer(30),
    ]);
    assert_eq!(
        got,
        TimeUse {
            gate_min: 10,
            test_min: 20,
            ..TimeUse::default()
        }
    );
}

#[test]
fn open_job_names_the_strongest_wait_still_running_at_the_last_entry() {
    let open = |lines: &[String]| walk(&lines.join("\n"), &PATTERNS).1;
    // A sleep loop alone is `jobs`: fleet-sessions stops trusting it after FLEET_IDLE_MIN.
    assert_eq!(
        open(&[
            call(0, "o", "Bash", OTHER),
            launched(0, "o", "backgroundTaskId", "to")
        ]),
        "jobs"
    );
    // A gate beside it wins, and so does a test.
    assert_eq!(
        open(&[
            call(0, "o", "Bash", OTHER),
            launched(0, "o", "backgroundTaskId", "to"),
            call(1, "g", "Bash", GATE),
            launched(1, "g", "backgroundTaskId", "tg"),
        ]),
        "gate"
    );
    assert_eq!(
        open(&[
            call(0, "t", "Bash", TEST),
            launched(0, "t", "backgroundTaskId", "tt")
        ]),
        "test"
    );
    // A background subagent is work done elsewhere, not a wait loop.
    assert_eq!(
        open(&[
            call(0, "a", "Agent", r#"{"prompt":"x"}"#),
            launched(0, "a", "resumedAgentId", "ta")
        ]),
        "agent"
    );
    // A job whose result came back, or a job older than JOB_MAX_SECS, is not open.
    let done = at(
        1,
        r#""type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"g","content":"ok"}]}"#,
    );
    assert_eq!(open(&[call(0, "g", "Bash", GATE), done]), "none");
    assert_eq!(
        open(&[
            call(0, "o", "Bash", OTHER),
            launched(0, "o", "backgroundTaskId", "to"),
            peer(13 * 60)
        ]),
        "none"
    );
    assert_eq!(open(&[]), "none");
}

#[test]
fn open_job_counts_the_shared_ci_waiter_as_a_gate_under_the_shipped_conf() {
    let conf = include_str!("../../../../../../.config/agent-panel/time-use.conf");
    let open = |cmd: &str| {
        let input = format!(r#"{{"command":"{cmd}","run_in_background":true}}"#);
        walk(
            &[
                call(0, "w", "Bash", &input),
                launched(0, "w", "backgroundTaskId", "tw"),
            ]
            .join("\n"),
            &job_patterns(conf),
        )
        .1
    };
    assert_eq!(open("gh-run-wait 42349132239 'Release builds'"), "gate");
    assert_eq!(open("scripts/authoring/unity-method.sh RenderCli"), "build");
    // A wrapper script that is not on disk names nothing: a plain job.
    assert_eq!(open("/tmp/run-wait-1106.sh 42349132239"), "jobs");
}

#[test]
fn open_job_reads_what_a_session_written_wrapper_runs() {
    // agent-11, 2026-11-05: `bash Logs/gate-land.sh` ran scripts/test/suite.sh on the pool and read as a plain job.
    let conf = include_str!("../../../../../../.config/agent-panel/time-use.conf");
    let dir = std::env::temp_dir().join(format!("agent-core-wrapper-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir); // a failed run leaves it behind
    fs::create_dir_all(dir.join("Logs")).unwrap();
    fs::write(
        dir.join("Logs/gate-land.sh"),
        "#!/bin/bash\n# not gh run view here\nset -e\nscripts/test/suite.sh --pr 1\n",
    )
    .unwrap();
    fs::write(
        dir.join("Logs/plain.sh"),
        "sleep 600\necho 'agent-land 1'\n",
    )
    .unwrap();
    fs::write(dir.join("Logs/test.sh"), "cd x && bats tests/unit\n").unwrap();
    let open = |cwd: &str, cmd: &str| {
        let input = serde_json::json!({"command": cmd, "run_in_background": true});
        let entry = at(
            0,
            &format!(
                r#""type":"assistant","cwd":{},"message":{{"content":[{{"type":"tool_use","id":"w","name":"Bash","input":{input}}}]}}"#,
                serde_json::json!(cwd)
            ),
        );
        walk(
            &[entry, launched(0, "w", "backgroundTaskId", "tw")].join("\n"),
            &job_patterns(conf),
        )
        .1
    };
    let cwd = dir.to_str().unwrap();
    assert_eq!(open(cwd, "bash Logs/gate-land.sh; echo exit=$?"), "gate");
    assert_eq!(open(cwd, "./Logs/gate-land.sh"), "gate");
    // the strongest class of a chain wins, whichever script comes first
    assert_eq!(
        open(cwd, "bash Logs/test.sh; bash Logs/gate-land.sh"),
        "gate"
    );
    assert_eq!(open(cwd, &format!("{cwd}/Logs/test.sh")), "test");
    // negative controls: a script that runs no gate or test (a quoted or sleeping mention
    // is not a run), the same command from a directory without it, and no cwd at all.
    assert_eq!(open(cwd, "bash Logs/plain.sh"), "jobs");
    assert_eq!(open("/nonexistent", "bash Logs/gate-land.sh"), "jobs");
    assert_eq!(open("", "bash Logs/gate-land.sh"), "jobs");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn time_use_classes_follow_the_shared_golden() {
    let conf = include_str!("../../../../../../.config/agent-panel/time-use.conf");
    let golden = include_str!("../../../../../../tests/fixtures/time-use-commands.tsv");
    let mut n = 0;
    for l in golden
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let (want, command) = l.split_once('\t').expect("class<TAB>command");
        let command = command.replace("\\n", "\n");
        // The class of the command as an open background job: gate, test, build or jobs.
        let input = serde_json::json!({"command": command, "run_in_background": true});
        let lines = [
            call(0, "w", "Bash", &input.to_string()),
            launched(0, "w", "backgroundTaskId", "tw"),
        ];
        assert_eq!(
            walk(&lines.join("\n"), &job_patterns(conf)).1,
            want,
            "{command:?}"
        );
        assert_eq!(
            Commands::of(conf).class(&command, None),
            want,
            "{command:?}"
        );
        n += 1;
    }
    assert!(n >= 30, "{n} cases");
}

#[test]
fn time_use_agents_run_in_the_background_only_when_the_result_says_so() {
    let got = buckets(&[
        call(0, "a", "Agent", r#"{"prompt":"look"}"#),
        at(
            0,
            r#""type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"x"}]},"toolUseResult":{"isAsync":true,"status":"async_launched","agentId":"ag"}"#,
        ),
        // By task id alone, the way a finished agent can report: jobs, 10, then parked, 10.
        notified(10, r#"<task-id>ag</task-id> <status>completed</status>"#),
        peer(20),
        call(20, "b", "Agent", r#"{"prompt":"look"}"#),
        // Waited for: the result ends it, jobs, 10, then parked, 10.
        at(
            30,
            r#""type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"b","content":"x"}]},"toolUseResult":{"status":"completed","agentId":"ag2"}"#,
        ),
        peer(40),
    ]);
    assert_eq!(
        got,
        TimeUse {
            jobs_min: 20,
            parked_min: 20,
            ..TimeUse::default()
        }
    );
}

#[test]
fn time_use_a_job_that_never_closes_stops_counting() {
    // Older than JOB_MAX_SECS when the last gap starts: parked, not gate.
    let got = buckets(&[
        call(0, "g", "Bash", GATE),
        launched(0, "g", "backgroundTaskId", "tg"),
        peer(600),
        peer(730),
        peer(830),
    ]);
    assert_eq!(
        got,
        TimeUse {
            gate_min: 730,
            parked_min: 100,
            ..TimeUse::default()
        }
    );
}

#[test]
fn time_use_a_resume_means_the_jobs_died_with_the_old_process() {
    let ended = r#"<tool-use-id>g</tool-use-id> <status>stopped</status> <summary>Background shell command didn't finish before the previous session ended</summary>"#;
    let got = buckets(&[
        call(0, "g", "Bash", GATE),
        launched(0, "g", "backgroundTaskId", "tg"),
        // The gate "ran" to the resume, by this record, but the session was gone: parked, 300.
        notified(300, ended),
        peer(310),
    ]);
    assert_eq!(
        got,
        TimeUse {
            parked_min: 310,
            ..TimeUse::default()
        }
    );
}

#[test]
fn the_shipped_time_use_conf_names_a_gate_and_a_test_and_reads_every_line() {
    let conf = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../.config/agent-panel/time-use.conf"
    );
    let conf = fs::read_to_string(conf).unwrap();
    let patterns = job_patterns(&conf);
    let rows = conf
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .count();
    assert_eq!(
        patterns.len(),
        rows,
        "a line in time-use.conf is not `gate`, `test`, `build` or `poll` <text>"
    );
    let kind = |command: &str| {
        patterns
            .iter()
            .find(|(_, t)| command.contains(t))
            .map(|(w, _)| *w)
    };
    assert!(kind("scripts/test/suite.sh --classes Foo") == Some(Wait::Gate));
    // The playground's whole-nightly runner, a phase's proof run (2026-11-12 agent-6 read STALLED on it).
    assert!(kind("agentctl-playground-night --only test > night.log 2>&1") == Some(Wait::Test));
    assert!(kind("gh pr checks 12 --watch") == Some(Wait::Gate));
    assert!(kind("timeout -k 60 10800 bash Logs/land3.sh 2>&1 | tail -25") == Some(Wait::Gate));
    assert!(kind("scripts/gate.sh && agent-land 12 --item x") == Some(Wait::Gate));
    assert!(kind("scripts/test/run.sh Foo") == Some(Wait::Test));
    assert!(kind("make -C tests test-fast") == Some(Wait::Test));
    assert!(kind("sleep 5").is_none());
}
