//! `kblab item cancel` as its caller ran it (ar-11178): the cancel goes kblab -> hub-core
//! `item-cancel` -> `System` -> `agent-queue drop`, and a session's cancel must reach agent-queue
//! with the session's id, so agent-queue records the session, not the human (ar-11240). The built
//! binary runs against the stand-in `agent-queue` in `stand-in/`, as in `comment_author.rs`.

use std::fs;
use std::process::Command;

/// Each `agent-queue drop` `kblab item cancel a-1 --yes` ran with `session` in its environment:
/// the session id that command saw, then its argv.
fn cancel_as(tag: &str, session: Option<&str>) -> String {
    let dir = std::env::temp_dir().join(format!("kblab-cancel-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let ran = dir.join("ran");
    let mut kblab = Command::new(env!("CARGO_BIN_EXE_kblab"));
    kblab
        .args(["item", "cancel", "a-1", "--yes"])
        .env_clear()
        .env("HOME", &dir)
        .env(
            "PATH",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stand-in:/usr/bin:/bin"),
        )
        .env("RAN", &ran);
    if let Some(id) = session {
        kblab.env("CLAUDE_CODE_SESSION_ID", id);
    }
    let out = kblab.output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = fs::read_to_string(&ran).unwrap_or_default();
    fs::remove_dir_all(&dir).unwrap();
    said
}

#[test]
fn a_sessions_cancel_reaches_agent_queue_drop_as_that_session() {
    assert_eq!(
        cancel_as("session", Some("sess-1")),
        "sid=sess-1 argv=drop a-1\n"
    );
}

#[test]
fn a_cancel_with_no_session_reaches_agent_queue_drop_with_no_id() {
    assert_eq!(cancel_as("human", None), "sid= argv=drop a-1\n");
}
