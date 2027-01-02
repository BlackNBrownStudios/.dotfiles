//! The runners holds (agent-hold) that stop oneshot runner starts: which resources, which agent-hold
//! reads them, and whether one is held. agentctl, fleet-dispatch and the stage hold all read them, so
//! they live under none of the three.

use std::process::{Command, Stdio};

/// The agent-hold resources that stop oneshot runner starts: `runners`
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
    held_by(&hold_bin(), |failed| {
        if say {
            eprintln!("{failed}");
        }
    })
}

/// [`runners_held`] through the agent-hold `bin`, each failed check's line handed to `note`.
fn held_by(bin: &str, mut note: impl FnMut(String)) -> Hold {
    let mut failed = false;
    for r in holds() {
        let (rc, out) = fleet_base::code_and_out(
            Command::new(bin)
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
                note(format!("agent-hold check {r} failed (exit {rc})"));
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

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    /// What [`held_by`] answers, and the lines it notes, through an agent-hold whose `check` runs `host`
    /// for this machine's hold and exits 3 for `runners`.
    fn with_runners_broken(name: &str, host: &str) -> (Hold, Vec<String>) {
        let s = Scratch::new(name);
        let bin = s.0.join("agent-hold");
        let body = format!("#!/bin/sh\n[ \"$2\" = runners ] && exit 3\n{host}\n");
        agent_core::exec_stub::write_exec(&bin, &body);
        let mut said = Vec::new();
        let hold = held_by(&bin.display().to_string(), |l| said.push(l));
        (hold, said)
    }

    /// A broken agent-hold stops no start, and says which check failed.
    #[test]
    fn a_check_that_cannot_run_is_failed_and_says_so() {
        let (hold, said) = with_runners_broken("hold-broken", "exit 0");
        assert!(matches!(hold, Hold::Failed));
        assert_eq!(said, ["agent-hold check runners failed (exit 3)"]);
    }

    #[test]
    fn a_failed_check_does_not_hide_the_other_hold() {
        let (hold, said) = with_runners_broken(
            "hold-other",
            "echo \"held: $2 since now by test: reboot\"; exit 1",
        );
        let Hold::Held { line, res, name } = hold else {
            panic!("the host hold is held");
        };
        let [_, host] = holds();
        assert_eq!(line, format!("held: {host} since now by test: reboot"));
        assert_eq!((res, name), (host.clone(), host));
        assert_eq!(said, ["agent-hold check runners failed (exit 3)"]);
    }
}
