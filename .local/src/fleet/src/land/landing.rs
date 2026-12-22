//! Landing a PR, for a tool of this crate that lands one from its own process (fleet-dispatch's
//! direct runs). The steps are still agent-land's bash entry (ar-8091), so [`land`] runs it from this
//! checkout, never the `agent-land` on PATH; the port of the steps replaces that call here and no
//! caller changes.

use crate::front;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const EX_CONFIG: i32 = 78; // mechanism: sysexits, no bash entry to run
const EX_NO_RUN: i32 = 126; // mechanism: sh's found-but-not-executable exit

/// agent-land's entry: `$AGENT_LAND_ENTRY`, the script a test lands with, else this checkout's.
fn entry() -> Result<PathBuf, String> {
    if let Some(p) = std::env::var_os("AGENT_LAND_ENTRY").filter(|p| !p.is_empty()) {
        return Ok(p.into());
    }
    let exe =
        fleet_base::checkout::own_exe().map_err(|e| format!("cannot resolve its own path: {e}"))?;
    Ok(front::bash_dir(&exe, "agent-land")?.join("agent-land"))
}

/// Land PR `pr` for item `slug` once checks that ran are green (`--ran-checks`), with no review; what
/// the landing says is shown as it goes. Its exit is agent-land's: 0 landed, 5 waits on a second agent.
pub fn land(pr: &str, slug: &str) -> i32 {
    let entry = match entry() {
        Ok(e) => e,
        Err(e) => {
            eprintln!("agent-land: {e}");
            return EX_CONFIG;
        }
    };
    let ran = fleet_base::status(
        Command::new(&entry)
            .args([pr, "--item", slug, "--ran-checks"])
            .stdin(Stdio::null()),
    );
    match ran {
        // A signal's end has no code: a landing that did not finish is a failed one.
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("agent-land: {}: {e}", entry.display());
            EX_NO_RUN
        }
    }
}
