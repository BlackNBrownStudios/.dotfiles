//! A frozen project version note and what a roll owes it: `notes-roll` cuts the version through
//! `notes projects --release` behind the tag guard and appends the agent changelog ([`roll`]), and
//! `notes-version-summary` writes the plain-ASCII summary block a local model drafts ([`summary`]).
//! The registry and tag reads are release-state's ([`crate::release_state`]); `notes`,
//! `agent-usage`, `agentctl-run` and `schedules-sync` run as programs.

pub mod roll;
pub mod summary;

use std::path::Path;
use std::process::{Command, Stdio};

/// A text's lines as awk reads its records: split on `\n`, a final newline ending the last
/// record rather than opening an empty one.
fn records(text: &str) -> Vec<&str> {
    let mut r: Vec<&str> = text.split('\n').collect();
    if r.last() == Some(&"") {
        r.pop();
    }
    r
}

/// `$(prog args...)` with stderr dropped and stdin closed: whether it exited 0 and its stdout,
/// trailing newlines dropped. A program that cannot start fails with no output.
fn capture(prog: &str, args: &[&str]) -> (bool, String) {
    let (rc, out) = crate::code_and_out(
        Command::new(prog)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    );
    (rc == 0, out.trim_end_matches('\n').to_string())
}

/// `notes --profile <p> projects`: one `name<TAB>summary path<TAB>...` row a project.
fn projects(profile: &str) -> String {
    capture("notes", &["--profile", profile, "projects"]).1
}

/// A path's last component, the path itself when it has none.
fn basename(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned())
}
