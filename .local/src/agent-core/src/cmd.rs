//! How a tool runs a command for its answer: the forge client's git reads and the fleet crate's
//! park checks share this one rule.

use std::process::{Command, Stdio};

/// A command's stdout without the trailing newline, or None when it fails (stdin and stderr shut).
pub fn stdout_of(cmd: &mut Command) -> Option<String> {
    let out = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| {
        String::from_utf8_lossy(&out.stdout)
            .trim_end_matches('\n')
            .to_string()
    })
}

/// `systemd-escape -- <s>`, one unit-name part, so a literal `-` only separates the parts (the scope
/// claude-acct names a session by, which reap looks up). Empty when it cannot run.
pub fn unit_part(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    stdout_of(Command::new("systemd-escape").args(["--", s])).unwrap_or_default()
}

/// A command as a runner takes it: the words, owned.
pub fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|w| w.to_string()).collect()
}
