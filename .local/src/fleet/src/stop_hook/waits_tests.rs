use super::*;
use crate::stop_hook::tests::{hold_open, stop_at};
use crate::test_util::calls::Script;
use crate::test_util::{write, Scratch};
use std::path::Path;

const PROMPT: &str = r#"{"type":"user","message":{"role":"user","content":"what now"}}"#;
const QUESTION: &str = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Merge it?"}]}}"#;
const DIALOG: &str = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"AskUserQuestion","input":{}}]}}"#;
const ANSWER: &str = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"a"}]}}"#;

fn attended() -> Script {
    let s = Script::new();
    s.env("CLAUDE_CODE_SESSION_ATTENDED", "1")
        .env("AGENT_QUEUE_ITEM", "ar-1")
        .env("TMUX", "");
    s
}

fn ask(dir: &Path, name: &str, body: &str) {
    write(
        &dir.join("asks/demo").join(name),
        &format!("status: pending\n{body}\n"),
    );
}

#[test]
fn ask_filed_blocks_a_turn_ending_on_a_question_until_this_session_files_one() {
    let s = Scratch::new("ask-filed");
    let _sc = attended();
    write(&s.0.join("t.jsonl"), &format!("{PROMPT}\n{QUESTION}\n"));
    let r = ask_filed(&mut stop_at(&s.0, "")).unwrap();
    assert!(
        r.starts_with("ask-filed: Your turn ended waiting on the human"),
        "{r}"
    );
    ask(&s.0, "a.md", "claude_session: sid-2");
    assert!(
        ask_filed(&mut stop_at(&s.0, "")).is_some(),
        "another session's ask does not count"
    );
    for mode in ["plan", "default"] {
        let extra = format!(r#","permission_mode":"{mode}""#);
        assert!(ask_filed(&mut stop_at(&s.0, &extra)).is_none(), "{mode}");
    }
    ask(&s.0, "b.md", "claude_session: sid-1");
    assert!(ask_filed(&mut stop_at(&s.0, "")).is_none());
}

#[test]
fn ask_filed_passes_a_dialog_this_turn_and_an_unattended_session() {
    let s = Scratch::new("ask-dialog");
    let sc = attended();
    write(
        &s.0.join("t.jsonl"),
        &format!("{PROMPT}\n{DIALOG}\n{ANSWER}\n{QUESTION}\n"),
    );
    assert!(ask_filed(&mut stop_at(&s.0, "")).is_none());
    write(
        &s.0.join("t.jsonl"),
        &format!("{DIALOG}\n{ANSWER}\n{PROMPT}\n{QUESTION}\n"),
    );
    assert!(
        ask_filed(&mut stop_at(&s.0, "")).is_some(),
        "a dialog before the prompt is an earlier turn's"
    );
    sc.env("CLAUDE_CODE_SESSION_ATTENDED", "");
    assert!(ask_filed(&mut stop_at(&s.0, "")).is_none());
}

#[test]
fn coord_watch_tells_a_coordinator_with_no_live_watch_to_arm_one_or_to_close() {
    let s = Scratch::new("coord");
    let _sc = attended();
    assert!(
        coord_watch(&mut stop_at(&s.0, "")).is_none(),
        "no coordinator label"
    );
    write(&s.0.join("labels/sid-1"), "stay\ncoordinator\n");
    let r = coord_watch(&mut stop_at(&s.0, "")).unwrap();
    assert!(r.contains("Write the `## Follow-through` ledger"), "{r}");
    let plan = s.0.join("plan.md");
    write(&plan, "# p\n");
    write(
        &s.0.join("coord/session-sid-1.pid"),
        &format!("77 {}\n", plan.display()),
    );
    write(
        &s.0.join("proc/77/cmdline"),
        &format!("bash\0/x/coord-watch\0{}\0", plan.display()),
    );
    assert!(
        coord_watch(&mut stop_at(&s.0, "")).is_none(),
        "a live watch follows the plan"
    );
    write(&s.0.join("proc/77/cmdline"), "bash\0/x/coord-watch\0ids\0");
    let r = coord_watch(&mut stop_at(&s.0, "")).unwrap();
    assert!(
        r.contains(&format!("Run `coord-watch --until {}`", plan.display())),
        "{r}"
    );
    write(&plan, "# p\n## Follow-through\n");
    let r = coord_watch(&mut stop_at(&s.0, "")).unwrap();
    assert!(r.starts_with("coord-watch: every line in"), "{r}");
}

fn item(state: &str, extra: &str) -> String {
    format!(r#"{{"state":"{state}","sessions":"sid-0 sid-1"{extra}}}"#)
}

#[test]
fn item_open_blocks_a_running_item_with_nothing_that_closes_it() {
    let s = Scratch::new("item-open");
    let sc = attended();
    sc.ok(
        "agent-queue show ar-1 --json --sid sid-1",
        &item("running", ""),
    );
    let r = item_open(&mut stop_at(&s.0, "")).unwrap();
    assert!(
        r.starts_with("item-open: your queue item ar-1 still reads running"),
        "{r}"
    );
    hold_open(&s.0, "9", "/x/sid-1/tasks/a.output");
    assert!(
        item_open(&mut stop_at(&s.0, "")).is_none(),
        "a background run is going"
    );
}

#[test]
fn item_open_passes_a_pr_a_train_an_ask_on_the_item_and_a_coordinator() {
    let s = Scratch::new("item-pass");
    let sc = attended();
    let show = "agent-queue show ar-1 --json --sid sid-1";
    sc.ok(show, &item("running", r#","pr":"o/r#4""#))
        .ok(show, &item("running", r#","from":"auto:train""#))
        .ok(show, &item("done", ""))
        .on(show, 3, &item("", ""), "");
    for _ in 0..3 {
        assert!(item_open(&mut stop_at(&s.0, "")).is_none());
    }
    assert!(
        item_open(&mut stop_at(&s.0, "")).is_some(),
        "exit 3 is an item that lost its session"
    );
    ask(&s.0, "a.md", "task: ar-1");
    assert!(item_open(&mut stop_at(&s.0, "")).is_none());
    fs::remove_dir_all(s.0.join("asks")).unwrap();
    write(&s.0.join("labels/sid-1"), "coordinator\n");
    assert!(item_open(&mut stop_at(&s.0, "")).is_none());
}

#[test]
fn self_close_tells_a_session_whose_item_is_done_to_wind_down_once() {
    let s = Scratch::new("self-close");
    let sc = attended();
    sc.ok(
        "agent-queue show ar-1 --json --sid sid-1",
        &item("done", ""),
    )
    .ok(
        "fleet-sessions close --self sid-1",
        "now\nits item is done\n",
    );
    let r = self_close(&mut stop_at(&s.0, "")).unwrap();
    assert!(r.contains("your close verdict reads now"), "{r}");
    assert!(s.0.join("marks/sid-1").exists());
    assert!(
        self_close(&mut stop_at(&s.0, "")).is_none(),
        "once a session"
    );
    assert_eq!(sc.count("fleet-sessions close"), 1);
}

#[test]
fn self_close_logs_why_it_could_not_close_once_a_day() {
    let s = Scratch::new("self-close-why");
    let sc = attended();
    sc.ok(
        "agent-queue show ar-1 --json --sid sid-1",
        &item("review", ""),
    );
    for _ in 0..2 {
        assert!(self_close(&mut stop_at(&s.0, "")).is_none());
    }
    let log =
        s.0.join("marks")
            .join(format!("why-{}.log", crate::clock::today()));
    let t = fs::read_to_string(log).unwrap();
    assert_eq!(t.lines().count(), 1, "{t}");
    assert!(t.ends_with(" sid-1 ar-1 item is review, not done: its PR has not landed or its close has not run\n"), "{t}");
    write(&s.0.join("spin/sid-1.request"), "");
    assert!(
        self_close(&mut stop_at(&s.0, "")).is_none(),
        "an armed wind-down needs no telling"
    );
}
