use super::*;
use fleet_base::test_util::{write, Scratch};
use std::os::unix::fs::symlink;

/// A Stop of session `sid-1` whose stores all sit under `dir`, its transcript `dir/t.jsonl`.
pub(crate) fn stop_at(dir: &Path, extra: &str) -> Stop {
    let t = dir.join("t.jsonl");
    let payload = format!(
        r#"{{"session_id":"sid-1","transcript_path":"{}"{extra}}}"#,
        t.display()
    );
    let at = Roots {
        proc: dir.join("proc"),
        asks: dir.join("asks"),
        labels: dir.join("labels"),
        spin: dir.join("spin"),
        marks: dir.join("marks"),
        coord: dir.join("coord"),
        events: dir.join("ingest.jsonl"),
        placed: dir.join("placed"),
    };
    Stop::new(&payload, "demo".into(), at)
}

/// Make process `pid` under `dir/proc` hold `target` open.
pub(crate) fn hold_open(dir: &Path, pid: &str, target: &str) {
    let fd = dir.join("proc").join(pid).join("fd");
    fs::create_dir_all(&fd).unwrap();
    symlink(target, fd.join("3")).unwrap();
}

#[test]
fn a_background_run_is_a_live_process_holding_one_of_its_task_outputs_open() {
    let s = Scratch::new("inflight");
    let stop = stop_at(&s.0, "");
    assert!(!stop.inflight());
    hold_open(&s.0, "41", "/tmp/x/sid-2/tasks/b1.output");
    hold_open(&s.0, "self", "/tmp/x/sid-1/tasks/b1.output");
    hold_open(&s.0, "42", "/tmp/x/sid-1/tasks/b1.log");
    assert!(
        !stop.inflight(),
        "another session's run, a non-pid dir or a non-output file is none"
    );
    hold_open(&s.0, "43", "/tmp/x/sid-1/tasks/b2.output");
    assert!(stop.inflight());
}

#[test]
fn a_session_id_that_cannot_be_a_file_name_is_none() {
    let s = Scratch::new("safe-sid");
    let mut stop = stop_at(&s.0, "");
    assert_eq!(stop.safe_sid(), Some("sid-1"));
    for bad in ["", ".", "..", "a/b"] {
        stop.sid = bad.into();
        assert_eq!(stop.safe_sid(), None, "{bad}");
    }
}

#[test]
fn prune_deletes_only_the_old_files_it_is_told_to() {
    let s = Scratch::new("prune");
    let old = SystemTime::now() - DAY * 2;
    for n in ["a.request", "b.request", "c.keep"] {
        write(&s.0.join(n), "x");
    }
    for n in ["a.request", "c.keep"] {
        File::options()
            .write(true)
            .open(s.0.join(n))
            .unwrap()
            .set_modified(old)
            .unwrap();
    }
    prune(&s.0, |n| n.ends_with(".request"), DAY);
    assert!(!s.0.join("a.request").exists());
    assert!(s.0.join("b.request").exists(), "a fresh one stays");
    assert!(s.0.join("c.keep").exists(), "one keep does not pass stays");
}

/// The session eval is session-outcomes, never a Stop-time judge: no Stop step starts a model.
#[test]
fn no_stop_step_calls_a_model() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/stop_hook");
    let mut read = 0;
    for e in fs::read_dir(&dir).unwrap().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.ends_with("_tests.rs") {
            continue;
        }
        let text = fs::read_to_string(e.path()).unwrap();
        for bad in ["\"claude\"", "agentctl-run", "agent_run"] {
            assert!(!text.contains(bad), "{name} names {bad}");
        }
        read += 1;
    }
    assert!(read >= 5);
    // Nor does what counts a session's quality: session-outcomes, and the KPIs over its rows.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut counted = vec![src.join("bench/kpi.rs")];
    sources(&src.join("session_outcomes"), &mut counted);
    assert!(counted.len() >= 20, "{counted:?}");
    for p in counted {
        let text = fs::read_to_string(&p).unwrap();
        for bad in LAUNCHES {
            assert!(!text.contains(bad), "{} holds {bad}", p.display());
        }
    }
}

/// How a program here starts a model; a bare `"claude"` is also an agent's name in a row. A shell line that starts one
/// is the launch scan's (`fleet-bench ledger --unlisted`).
const LAUNCHES: [&str; 4] = [
    "new(\"claude\"",
    "\"claude\", ",
    "\"agentctl-run",
    "ask-local",
];

/// Every Rust file under DIR that is no test, into OUT.
fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        let (p, name) = (e.path(), e.file_name().to_string_lossy().into_owned());
        if p.is_dir() {
            if name != "tests" {
                sources(&p, out);
            }
        } else if name.ends_with(".rs") && !name.ends_with("tests.rs") {
            out.push(p);
        }
    }
}

thread_local!(static POSTED: std::cell::Cell<Option<(bool, bool)>> = const { std::cell::Cell::new(None) });

fn posted(stop: &mut Stop, armed: bool, failed: bool) {
    assert_eq!(
        stop.held, failed,
        "a failed check holds what a step tells once"
    );
    POSTED.with(|p| p.set(Some((armed, failed))));
}

/// The armed wind-down retry runs the git check again, so unpushed work holds the teardown, and
/// it exits clean where the first Stop blocked.
#[test]
fn an_armed_retry_runs_the_git_check_and_hands_wind_down_its_verdict_without_blocking() {
    let s = Scratch::new("stop-armed");
    let sc = fleet_base::test_util::calls::Script::new();
    sc.env("AGENT_QUEUE_ITEM", "")
        .ok("python3", "a.rs\n")
        .ok("git branch --show-current", "feat\n")
        .ok("git rev-list", "2\n")
        .on("git rev-parse --abbrev-ref", 128, "", "no upstream");
    let log = s.0.join("last.log");
    for (armed, rc) in [(false, 2), (true, 0)] {
        let mut stop = stop_at(&s.0, "");
        assert_eq!(finish(&mut stop, &s.0, armed, false, &log, posted), rc);
        assert_eq!(POSTED.with(|p| p.take()), Some((armed, true)));
    }
}
