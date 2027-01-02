//! `kblab item cancel` as its caller ran it (ar-11178): the cancel goes kblab -> hub-core
//! `item-cancel` -> `System` -> `agent-queue drop`, and a session's cancel must reach agent-queue
//! with the ids agent-queue names its caller by (`CLAUDE_CODE_SESSION_ID`, else a dispatched lane's
//! `AGENT_QUEUE_ITEM`), so it records the session, not the human (ar-11240). The built binary runs
//! against the stand-in `agent-queue` in `stand-in/`, as in `comment_author.rs`.

#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap in a test helper fails the test that called it"
)]

use std::fs;
use std::process::Command;

/// Each `agent-queue drop` `kblab item cancel a-1 --yes` ran with `ids` in its environment: the
/// ids that command saw, then its argv.
fn cancel_as(tag: &str, ids: &[(&str, &str)]) -> String {
    let dir = std::env::temp_dir().join(format!("kblab-cancel-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let ran = dir.join("ran");
    let out = fleet_base::output(
        Command::new(env!("CARGO_BIN_EXE_kblab"))
            .args(["item", "cancel", "a-1", "--yes"])
            .env_clear()
            .env("HOME", &dir)
            .env(
                "PATH",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stand-in:/usr/bin:/bin"),
            )
            .env("RAN", &ran)
            .envs(ids.iter().copied()),
    )
    .unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = fs::read_to_string(&ran).unwrap_or_default();
    fs::remove_dir_all(&dir).unwrap();
    said
}

#[test]
fn a_sessions_cancel_reaches_agent_queue_drop_as_that_session() {
    assert_eq!(
        cancel_as("session", &[("CLAUDE_CODE_SESSION_ID", "sess-1")]),
        "sid=sess-1 item= argv=drop a-1\n"
    );
}

#[test]
fn a_dispatched_lanes_cancel_reaches_agent_queue_drop_as_its_item() {
    assert_eq!(
        cancel_as("lane", &[("AGENT_QUEUE_ITEM", "a-9")]),
        "sid= item=a-9 argv=drop a-1\n"
    );
}

#[test]
fn a_cancel_with_no_session_reaches_agent_queue_drop_with_no_id() {
    assert_eq!(cancel_as("human", &[]), "sid= item= argv=drop a-1\n");
}
