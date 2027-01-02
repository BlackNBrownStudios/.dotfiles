//! `agent-core state <verb>`: the state document (agent_core::fleet_state).
//!
//! - `file`: the state document's path. `stale-secs`: its stale age from state.conf, -1 with the
//!   complaint on stderr when the conf has no number. `rows FILE NOW`: the session rows, one
//!   compact JSON object a line, exit 1 when the document is missing, corrupt or stale (stderr says which).
//! - `refresh FILE [SINCE]`: start fleet-state.service (FLEET_STATE_REFRESH, one executable,
//!   overrides it) until the document is fresh and written at or after SINCE, two starts at most.

use std::io::Write;
use std::path::Path;

use agent_core::fleet_state;
use agent_core::vocab;

use super::usage;
use crate::print_lines;
use crate::state_doc::{refresh, stale_secs};

pub(super) fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("state: no verb");
    };
    match (verb.as_str(), rest) {
        ("file", []) => print_lines([vocab::fleet_state_file().display().to_string()]),
        ("stale-secs", []) => {
            print!("{}", fleet_state::stale_or_all(stale_secs()));
            let _ = std::io::stdout().flush();
            0
        }
        ("rows", [file, now]) => {
            let Ok(now) = now.parse::<i64>() else {
                return usage("state rows FILE NOW: NOW is epoch seconds");
            };
            match fleet_state::fresh(
                Path::new(file),
                now,
                fleet_state::stale_or_all(stale_secs()),
                fleet_state::TIMER,
            ) {
                Err(why) => {
                    eprintln!("{why}");
                    1
                }
                Ok(doc) => print_lines(
                    doc.sessions()
                        .unwrap_or_default()
                        .iter()
                        .map(|r| r.to_string()),
                ),
            }
        }
        ("refresh", [file, since @ ..]) if since.len() <= 1 => {
            let since = match since.first().map(|s| s.parse::<i64>()) {
                None => 0,
                Some(Ok(n)) => n,
                Some(Err(_)) => return usage("state refresh FILE [SINCE]: SINCE is epoch seconds"),
            };
            i32::from(!refresh(Path::new(file), since))
        }
        _ => usage(&format!("state {verb}: unknown verb or wrong arguments")),
    }
}
