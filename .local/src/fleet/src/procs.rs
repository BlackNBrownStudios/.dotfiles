//! What a process's /proc entry says and the wait for one to exit, used by claude-acct, fleet-sessions,
//! fleet-dispatch, agent-queue and wt alike, so it lives under none of them.

use std::path::Path;
use std::process::{Command, Stdio};

/// The parent of `pid`: the second field of its stat after the command name, which may hold spaces, a
/// parenthesis or bytes that are no text.
pub fn ppid_of(proc: &Path, pid: &str) -> Option<String> {
    let st = std::fs::read(proc.join(pid).join("stat")).ok()?;
    let st = String::from_utf8_lossy(&st);
    let st = st.trim_end_matches('\n');
    let rest = st.rfind(") ").map_or(st, |i| &st[i + 2..]);
    Some(rest.split(' ').nth(1).unwrap_or("").to_string())
}

/// `WT_SETTLE_SECS`, else 30. mechanism: a guard on an exit wait; the caller looks at what is still
/// there afterwards.
fn settle_secs() -> String {
    crate::env_set("WT_SETTLE_SECS")
        .filter(|s| s.parse::<u32>().is_ok())
        .unwrap_or_else(|| "30".into())
}

/// Wait for `pids` to exit (util-linux waitpid, which waits on the kernel's exit event, never a
/// poll), at most [`settle_secs`].
pub fn await_exit(pids: &[String]) {
    if pids.is_empty() {
        return;
    }
    let mut c = Command::new("waitpid");
    c.args(["--exited", "--timeout", &settle_secs()])
        .args(pids)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let _ = fleet_base::status(&mut c);
}
