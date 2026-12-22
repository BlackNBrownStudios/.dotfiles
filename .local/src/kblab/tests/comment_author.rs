//! `kblab item comment` as its caller ran it (ar-11240): a session's comment reaches agent-queue
//! with the session's id and no `--by`, so agent-queue records the session; only a caller with no
//! session is `human`. The built binary runs against a stand-in `agent-queue` on its PATH.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

/// Each `agent-queue comment` `kblab item comment a-1 ...` ran with `session` in its environment:
/// the session id that command saw, then its argv.
fn comment_as(tag: &str, session: Option<&str>) -> String {
    let dir = std::env::temp_dir().join(format!("kblab-comment-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let ran = dir.join("ran");
    let stand_in = dir.join("agent-queue");
    fs::write(
        &stand_in,
        "#!/bin/sh\n[ \"$1\" = comment ] && echo \"sid=$CLAUDE_CODE_SESSION_ID argv=$*\" >>\"$RAN\"\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755)).unwrap();
    let mut kblab = Command::new(env!("CARGO_BIN_EXE_kblab"));
    kblab
        .args(["item", "comment", "a-1", "text=use the new flag"])
        .env_clear()
        .env("HOME", &dir)
        .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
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
fn a_sessions_comment_reaches_agent_queue_as_that_session() {
    assert_eq!(
        comment_as("session", Some("sess-1")),
        "sid=sess-1 argv=comment a-1 -- use the new flag\n"
    );
}

#[test]
fn a_comment_with_no_session_is_the_humans() {
    assert_eq!(
        comment_as("human", None),
        "sid= argv=comment a-1 --by human -- use the new flag\n"
    );
}
