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
