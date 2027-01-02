//! The runners holds (agent-hold) that stop oneshot runner starts: which resources, which agent-hold
//! reads them, and whether one is held. agentctl, fleet-dispatch and the stage hold all read them, so
//! they live under none of the three.

use std::process::{Command, Stdio};

/// The agent-hold resources that stop oneshot runner starts (.local/lib/runners-hold.sh): `runners`
/// for every machine, `runners.<host>` for this one.
pub(crate) fn holds() -> [String; 2] {
    [
        "runners".into(),
        format!("runners.{}", crate::hosts::short_name()),
    ]
}

/// The agent-hold that reads them: RUNNERS_HOLD_BIN, else the one beside this binary's checkout (as the
/// settings tool is), else the one on PATH when the binary cannot find its own path.
pub(crate) fn hold_bin() -> String {
    crate::env_set("RUNNERS_HOLD_BIN").unwrap_or_else(|| {
        fleet_base::checkout::local()
            .map(|l| l.join("bin/agent-hold").to_string_lossy().into_owned())
            .unwrap_or_else(|_| "agent-hold".into())
    })
}

/// The runners holds' state.
pub(crate) enum Hold {
    /// One is held: agent-hold's `held: ...` line, the resource that line names (for `kblab hold
    /// release`) and the runners hold checked (bash's RUNNERS_HELD, the status detail's `held: <name>`).
    Held {
        line: String,
        res: String,
        name: String,
    },
    Free,
    /// A check could not run (said on stderr when the caller asks).
    Failed,
}

/// Whether a runners hold stops oneshot starts. Only check's exit 1 is a hold, as in agentctl@.service,
/// so a broken agent-hold stops no start, and liveness reports it. `say` prints each failed check.
pub(crate) fn runners_held(say: bool) -> Hold {
    let bin = hold_bin();
    let mut failed = false;
    for r in holds() {
        let (rc, out) = fleet_base::code_and_out(
            Command::new(&bin)
                .args(["check", &r, "--no-caller"])
                .stdin(Stdio::null())
                .stderr(Stdio::null()),
        );
        match rc {
            0 => {}
            1 => {
                let line = out.trim_end_matches('\n').to_string();
                let res = line
                    .strip_prefix("held: ")
                    .unwrap_or(&line)
                    .split_whitespace()
                    .next()
                    .unwrap_or(&r)
                    .to_string();
                return Hold::Held { line, res, name: r };
            }
            _ => {
                if say {
                    eprintln!("agent-hold check {r} failed (exit {rc})");
                }
                failed = true;
            }
        }
    }
    if failed {
        Hold::Failed
    } else {
        Hold::Free
    }
}
