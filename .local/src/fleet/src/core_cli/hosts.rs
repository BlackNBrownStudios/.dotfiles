//! `agent-core hosts <verb>`: the fleet roster reads, over
//! [`crate::hosts`]. Each setting (FLEET_HOSTS_GROUP, FLEET_CI_HOSTS_GROUP, FLEET_FETCH_SECS) is read
//! from the environment, else [`crate::hosts::DEFAULTS`].
//!
//! - `stamp CHECKOUT`, `inventory`: the roster's fetch stamp and where it is read from; exit 1 when
//!   there is none
//! - `fetch`: fetch the roster now, exit 1 on failure
//! - `list`, `cap`, `ci-only`: the roster's workers, every host with agent_cpus, and the
//!   CI-only host names, one a line (nothing when it does not read)
//! - `default NAME`: the default of one of those settings; exit 1 for any other name
//! - `ssh-why HOST STDERR`: why an ssh call failed; exit 0 when the cause is lasting, 1 when passing
//! - `ssh DEST [OPTS...] -- CMD...`: the one ssh path to a host (`host_ssh.rs`), as `fleet-host-run` takes to a worker; the command's exit, 255 for a host that did not answer
//! - `worker-panel`: this machine's agent-panel rows with their git and process facts, run over ssh
//!   by the machine that reads them (`sessions/worker_panel.rs`)
//! - `panel-snapshot`: the published panel docs (exit 1 when there is none within its ttl); fleet-sessions'
//!   pass publishes them (`sessions/collect/remote.rs`)

use super::{print_lines, usage};
use crate::host_ssh;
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

/// `panel-snapshot`: the fresh panel docs one per line, 1 when there are none.
fn snapshot() -> i32 {
    let docs = hosts::panel_snapshot();
    if docs.is_empty() {
        1
    } else {
        print_lines(docs)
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
            ("cap", []) => print_lines(hosts::cap(&cfg).iter().map(|h| h.to_json())),
            ("ci-only", []) => print_lines(hosts::ci_only(&cfg, &cfg.group, &cfg.ci_group)),
            ("default", [name]) => line(hosts::default_of(name).map(String::from)),
            ("ssh-why", [host, err]) => {
                let (why, lasting) = hosts::ssh_why(host, err, &cfg.group, hosts::agent_state);
                print_lines([why]);
                i32::from(!lasting)
            }
            ("panel-snapshot", []) => snapshot(),
            ("worker-panel", []) => worker_panel::main(),
            ("ssh", [dest, rest @ ..]) => {
                let at = rest.iter().position(|w| *w == "--").unwrap_or(rest.len());
                let words = |s: &[&str]| s.iter().map(|w| w.to_string()).collect::<Vec<_>>();
                let cmd = words(rest.get(at + 1..).unwrap_or(&[]));
                host_ssh::ssh(dest, &words(&rest[..at]), &cmd, &host_ssh::Env::from_env())
            }
            (v, _) => usage(&format!("hosts: unknown verb or wrong arguments '{v}'")),
        })
    })();
    rc.unwrap_or_else(|e| e)
}
