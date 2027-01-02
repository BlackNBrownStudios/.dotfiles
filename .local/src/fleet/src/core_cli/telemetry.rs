//! `agent-core telemetry <verb>`: Claude Code's launch environment ([`crate::telemetry`]) for a shell.
//!
//! - `env`: `export NAME=<%q value>` lines for this process's environment and, on the LAN, the shell
//!   function `claude_telemetry_launch [dir]` that prints the labels of one start (`launch` below)
//! - `launch CURRENT ITEM DIR`: CURRENT labelled for one claude start in DIR: project= for DIR and
//!   queue.item= for ITEM, and with an ITEM service.name=claude-agentctl, agentctl.runner=fleet-dispatch
//! - `launch-env DIR`: the launch-line prefix for a claude started in DIR as a tmux pane command, on the
//!   queue item AGENT_QUEUE_ITEM names
//!
//! Each exits 0.

use super::usage;
use crate::print_lines;
use crate::telemetry::{computed, env_text, home_answers, launch, project_of, sourced};

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let line = match a.as_slice() {
        ["env"] => {
            let get = |k: &str| std::env::var(k).ok();
            let c = computed(&get, home_answers(&agent_core::session::home()));
            let exe = fleet_base::checkout::own_exe().unwrap_or_else(|_| "agent-core".into());
            crate::out(&env_text(&c, &exe.to_string_lossy()));
            return 0;
        }
        ["launch", current, item, dir] => launch(current, item, &project_of(dir)),
        ["launch-env", dir] => {
            let item = std::env::var("AGENT_QUEUE_ITEM").unwrap_or_default();
            sourced(&agent_core::session::home()).prefix(dir, &item)
        }
        [verb, ..] => {
            return usage(&format!(
                "telemetry: unknown verb or wrong arguments '{verb}'"
            ))
        }
        [] => return usage("telemetry: no verb"),
    };
    print_lines([line])
}
