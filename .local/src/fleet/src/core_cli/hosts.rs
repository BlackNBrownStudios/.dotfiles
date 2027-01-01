//! `agent-core hosts <verb>`: the fleet roster reads, over
//! [`crate::hosts`]. Each setting (FLEET_HOSTS_GROUP, FLEET_CI_HOSTS_GROUP, FLEET_FETCH_SECS) is read
//! from the environment, else [`crate::hosts::DEFAULTS`]. The one ssh path to a worker is
//! `fleet-host-run` (`host_ssh.rs`).
//!
//! - `stamp CHECKOUT`, `inventory`: the roster's fetch stamp and where it is read from; exit 1 when
//!   there is none
//! - `fetch`: fetch the roster now, exit 1 on failure
//! - `list`: the roster's workers, one JSON object a line (nothing when it does not read)
//! - `ssh-why HOST STDERR`: why an ssh call failed; exit 0 when the cause is lasting, 1 when passing
//! - `worker-panel`: this machine's agent-panel rows with their git and process facts, run over ssh
//!   by the machine that reads them (`sessions/worker_panel.rs`)

use super::{print_lines, usage};
use crate::hosts::{self, Cfg};
use crate::sessions::worker_panel;

fn need<T: Clone>(v: &Result<T, String>) -> Result<T, i32> {
    v.clone().map_err(|e| {
        eprintln!("fleet-hosts: {e}");
        fleet_base::EX_USAGE
    })
}

fn line(v: Option<String>) -> i32 {
    match v {
        Some(s) => print_lines([s]),
        None => 1,
    }
}

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("hosts: no verb");
    };
    let a: Vec<&str> = rest.iter().map(String::as_str).collect();
    let cfg = Cfg::from_env();
    let rc = (|| -> Result<i32, i32> {
        Ok(match (verb.as_str(), a.as_slice()) {
            ("stamp", [hc]) => line(hosts::stamp(hc).map(|p| p.to_string_lossy().into_owned())),
            ("inventory", []) => line(hosts::inventory(&cfg)),
            ("fetch", []) => i32::from(!hosts::fetch(&cfg, need(&cfg.timing)?.fetch_secs)),
            ("list", []) => print_lines(hosts::list(&cfg, &cfg.group).iter().map(|h| h.to_json())),
            ("ssh-why", [host, err]) => {
                let (why, lasting) = hosts::ssh_why(host, err, &cfg.group, hosts::agent_state);
                print_lines([why]);
                i32::from(!lasting)
            }
            ("worker-panel", []) => worker_panel::main(),
            (v, _) => usage(&format!("hosts: unknown verb or wrong arguments '{v}'")),
        })
    })();
    rc.unwrap_or_else(|e| e)
}
