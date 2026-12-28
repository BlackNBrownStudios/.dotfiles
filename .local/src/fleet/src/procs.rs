//! What a process's /proc entry says, read by claude-acct, fleet-sessions and fleet-dispatch alike, so it
//! lives under all three: a use of one tool's module by another rebuilds and tests both (tests/pick.sh).

use std::path::Path;

/// The parent of `pid`: the second field of its stat after the command name, which may hold spaces, a
/// parenthesis or bytes that are no text.
pub fn ppid_of(proc: &Path, pid: &str) -> Option<String> {
    let st = std::fs::read(proc.join(pid).join("stat")).ok()?;
    let st = String::from_utf8_lossy(&st);
    let st = st.trim_end_matches('\n');
    let rest = st.rfind(") ").map_or(st, |i| &st[i + 2..]);
    Some(rest.split(' ').nth(1).unwrap_or("").to_string())
}
