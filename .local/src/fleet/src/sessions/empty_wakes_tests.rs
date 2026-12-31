//! A session waking on empty Monitor expiries is told to stop re-arming. 2026-11-22 a coordinator re-armed a watch on an all-ticked
//! ledger 58 times over 29h.

use super::*;
use fleet_base::test_util::{write, Scratch};
use std::cell::Cell;

thread_local! {
    static PAGES: Cell<usize> = const { Cell::new(0) };
}

fn page(_: &str, _: &str) -> bool {
    PAGES.with(|p| p.set(p.get() + 1));
    true
}

fn pages() -> usize {
    PAGES.with(Cell::get)
}

/// A sandbox with a transcript, the shepherd ledger, the marker dir, EMPTY_WAKE_MAX 3.
struct Sb {
    s: Scratch,
    tx: PathBuf,
}

impl Sb {
    fn new(name: &str) -> Sb {
        let s = Scratch::new(name);
        fs::create_dir_all(s.0.join("shep/labels")).unwrap();
        let tx = s.0.join("t.jsonl");
        write(&tx, "");
        Sb { s, tx }
    }
    fn push(&self, line: String) {
        agent_core::files::append(&self.tx, format!("{line}\n")).unwrap();
    }
    fn user(&self, t: &str) {
        let v = Value::obj(vec![
            ("type", Value::Str("user".into())),
            ("isSidechain", Value::Bool(false)),
            (
                "message",
                Value::obj(vec![
                    ("role", Value::Str("user".into())),
                    ("content", Value::Str(t.into())),
                ]),
            ),
        ]);
        self.push(v.to_json());
    }
    fn wake(&self) {
        self.user("<task-notification>\n<task-id>b1</task-id>\n<summary>Monitor event: \"w\"</summary>\n<event>[Monitor expired after 30m with no events delivered. Re-arm it if you still need the watch.]</event>\n</task-notification>");
        self.push(r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"Monitor started (task b2)"}]}}"#.into());
    }
    fn compaction(&self) {
        self.push(r#"{"type":"user","isSidechain":false,"isCompactSummary":true,"message":{"role":"user","content":"This session is being continued from a previous conversation that ran out of context."}}"#.into());
    }
    fn labels_file(&self) -> PathBuf {
        self.s.0.join("shep/labels/sid-1")
    }
    fn labels(&self) -> String {
        fs::read_to_string(self.labels_file()).unwrap_or_default()
    }
    /// One Stop: the block's reason, or None.
    fn check(&self) -> Option<String> {
        let d = self.s.0.join("shep");
        let (closed, nudges, labels, state) = (
            d.join(".closed"),
            d.join("nudges.jsonl"),
            d.join("labels"),
            d.join("no-state"),
        );
        let live = || Live {
            rows: vec![Value::obj(vec![("session_id", Value::Str("sid-1".into()))])],
            tmux: None,
            tmux_pane: None,
            env_sid: None,
        };
        let run = Run {
            ledger: Ledger {
                dir: &d,
                closed: &closed,
                nudges: &nudges,
                labels: &labels,
                state: &state,
            },
            live: &live,
            state: self.s.0.join("ew"),
            max: 3,
            notify: page,
        };
        let out = run.check("sid-1", &self.tx, "/r/dotfiles")?;
        let v = json::parse(&out).unwrap();
        assert_eq!(v.str_at("decision"), "block");
        assert!(
            out.contains("\"decision\": \"block\""),
            "pre-stop-checks greps the pretty form"
        );
        Some(v.str_at("reason").to_string())
    }
}

#[test]
fn the_limit_of_empty_expiries_blocks_once_with_the_step_and_labels_spinning() {
    let sb = Sb::new("ew-limit");
    sb.user("please watch the PR");
    (0..3).for_each(|_| sb.wake());
    let r = sb.check().expect("blocked");
    assert!(r.starts_with("empty-wakes: this is wake 3 in a row"), "{r}");
    for part in ["TaskStop", "reopen-on-answer", "background Bash"] {
        assert!(r.contains(part), "{part}");
    }
    assert!(sb.labels().lines().any(|l| l == "spinning"));
    assert_eq!(pages(), 0);
}

// A run's first block pages nothing, even past twice the limit: the guard fired first on loops already
// 41 to 66 wakes long (2026-11-23), and a page then is about a block nobody has seen yet.
#[test]
fn from_twice_the_limit_once_a_block_did_not_take_the_human_is_paged_once_per_run() {
    let sb = Sb::new("ew-page");
    sb.user("go");
    (0..5).for_each(|_| sb.wake());
    assert!(sb.check().is_some());
    assert_eq!(pages(), 0);
    sb.wake();
    sb.check();
    assert_eq!(pages(), 1);
    sb.wake();
    sb.check();
    sb.wake();
    sb.check();
    assert_eq!(pages(), 1);
    sb.user("keep going");
    assert!(sb.check().is_none());
    (0..6).for_each(|_| sb.wake());
    sb.check();
    assert_eq!(pages(), 1);
    sb.wake();
    sb.check();
    assert_eq!(pages(), 2);
}

#[test]
fn a_compaction_a_skill_load_and_a_stop_hook_note_neither_count_nor_reset() {
    let sb = Sb::new("ew-quiet");
    sb.user("go");
    sb.wake();
    sb.compaction();
    sb.user("Base directory for this skill: /x");
    sb.wake();
    sb.user("Stop hook feedback: x");
    sb.wake();
    sb.user("<system-reminder>only a reminder</system-reminder>\n");
    assert!(sb.check().is_some());
}

#[test]
fn negative_control_under_the_limit_a_real_prompt_resets_and_spinning_is_removed() {
    let sb = Sb::new("ew-reset");
    sb.user("go");
    sb.wake();
    sb.wake();
    assert!(sb.check().is_none());
    sb.wake();
    sb.user("ok stop");
    sb.wake();
    write(&sb.labels_file(), "spinning\n");
    assert!(sb.check().is_none());
    assert!(!sb.labels().lines().any(|l| l == "spinning"));
    sb.wake();
    sb.wake();
    sb.user("<task-notification>\n<task-id>b3</task-id>\n<status>completed</status>\n</task-notification>");
    sb.wake();
    assert!(sb.check().is_none());
}

// 2026-11-23: `tail | grep -q` under pipefail SIGPIPEd tail on real transcripts, whose lines run to
// hundreds of KB, so the guard never fired outside the bats tests' small files.
#[test]
fn a_transcript_with_large_lines_after_the_expiries_still_blocks() {
    let sb = Sb::new("ew-large");
    sb.user("go");
    (0..3).for_each(|_| sb.wake());
    sb.push(format!(
        r#"{{"type":"assistant","message":{{"content":[{{"type":"text","text":"{}"}}]}}}}"#,
        "x".repeat(3_000_000)
    ));
    assert!(sb.check().is_some());
}

// 2026-11-23: four coordinators were exempt and looped 4 to 221 times while their lines waited on asks.
#[test]
fn a_coordinator_still_re_arming_is_blocked_and_told_the_background_coord_watch() {
    let sb = Sb::new("ew-coord");
    sb.user("go");
    (0..3).for_each(|_| sb.wake());
    write(&sb.labels_file(), "manual\ncoordinator\n");
    let r = sb.check().expect("blocked");
    assert!(
        r.contains("run_in_background on `coord-watch --until <plan>`"),
        "{r}"
    );
}

#[test]
fn negative_control_a_non_coordinators_block_does_not_name_coord_watch() {
    let sb = Sb::new("ew-nocoord");
    sb.user("go");
    (0..3).for_each(|_| sb.wake());
    assert!(!sb.check().expect("blocked").contains("coord-watch"));
}

#[test]
fn the_expiry_pattern_wants_no_events_before_the_closing_bracket() {
    assert!(empty_expiry(
        "[Monitor expired after 30m with no events delivered.]"
    ));
    assert!(!empty_expiry("[Monitor expired after 30m] with no events"));
    assert!(!empty_expiry("Monitor expired after 30m with 2 events"));
    assert_eq!(
        without_reminders("a<system-reminder>x</system-reminder>b<system-reminder>y"),
        "ab<system-reminder>y"
    );
}

#[test]
fn the_tail_is_the_last_lines_across_read_blocks() {
    let sb = Sb::new("ew-tail");
    let body: String = (0..5000)
        .map(|i| format!("{i}{}\n", "y".repeat(500)))
        .collect();
    write(&sb.tx, &body);
    let t = tail_lines(&sb.tx, TAIL_LINES);
    assert_eq!(t.len(), TAIL_LINES);
    assert!(t[0].starts_with("1000y") && t[TAIL_LINES - 1].starts_with("4999y"));
}
