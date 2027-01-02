//! `kblab item comment` as its caller ran it (ar-11240): a session's comment reaches agent-queue
//! with the session's id and no `--by`, so agent-queue records the session; only a caller with no
//! session is `human`. The built binary runs against the stand-in `agent-queue` in `stand-in/`,
//! committed executable: a test that writes its own can lose the exec to ETXTBSY.

#![allow(
    clippy::unwrap_used,
    reason = "a failed unwrap in a test helper fails the test that called it"
)]

use std::fs;
use std::process::Command;

/// Each `agent-queue comment` `kblab item comment a-1 ...` ran with `caller` (a name and value) in its
/// environment: the session id that command saw, then its argv.
fn comment_as(tag: &str, caller: Option<(&str, &str)>) -> String {
    let dir = std::env::temp_dir().join(format!("kblab-comment-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let ran = dir.join("ran");
    let mut kblab = Command::new(env!("CARGO_BIN_EXE_kblab"));
    kblab
        .args(["item", "comment", "a-1", "text=use the new flag"])
        .env_clear()
        .env("HOME", &dir)
        .env(
            "PATH",
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/stand-in:/usr/bin:/bin"),
        )
        .env("RAN", &ran);
    if let Some((var, value)) = caller {
        kblab.env(var, value);
    }
    let out = fleet_base::output(&mut kblab).unwrap();
    assert!(out.status.success(), "{out:?}");
    let said = fs::read_to_string(&ran).unwrap_or_default();
    fs::remove_dir_all(&dir).unwrap();
    said
}

#[test]
fn a_sessions_comment_reaches_agent_queue_as_that_session() {
    assert_eq!(
        comment_as("session", Some(("CLAUDE_CODE_SESSION_ID", "sess-1"))),
        "sid=sess-1 item= argv=comment a-1 -- use the new flag\n"
    );
}

#[test]
fn a_comment_with_no_session_is_the_humans() {
    assert_eq!(
        comment_as("human", None),
        "sid= item= argv=comment a-1 --by human -- use the new flag\n"
    );
}

// An agent CLI that is not Claude has no session or item id to pass on, and is no human either.
#[test]
fn a_comment_from_another_agent_cli_is_not_the_humans() {
    for (var, value) in [("CODEX_THREAD_ID", "t-1"), ("GEMINI_CLI", "1")] {
        assert_eq!(
            comment_as(var, Some((var, value))),
            "sid= item= argv=comment a-1 -- use the new flag\n"
        );
    }
}
