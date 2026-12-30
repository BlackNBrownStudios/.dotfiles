//! `agent-core hosts <verb>`: the fleet roster reads fleet-hosts.sh's functions wrap, over
//! [`crate::hosts`]. Each setting (FLEET_HOSTS_GROUP, FLEET_CI_HOSTS_GROUP, FLEET_FETCH_SECS) is read
//! from the environment, else [`crate::hosts::DEFAULTS`].
//!
//! - `repo`, `ref CHECKOUT`, `stamp CHECKOUT`, `inventory`: the roster's home-config checkout, the ref
//!   it is read at, its fetch stamp, and where it is read from; exit 1 when there is none
//! - `fresh CHECKOUT`: fetch the roster when due (always exit 0); `fetch`: fetch it now, exit 1 on failure
//! - `list`, `cap`, `ci-only`: the roster's workers, every host with agent_cpus, and the
//!   CI-only host names, one a line (nothing when it does not read)
//! - `default NAME`: the default of one of those settings; exit 1 for any other name
//! - `ssh-why HOST STDERR`: why an ssh call failed; exit 0 when the cause is lasting, 1 when passing
//! - `run WORKER CMD...`, `ssh DEST [OPTS...] -- CMD...`: the one ssh path to a worker (`host_ssh.rs`); the command's exit, 255 for a host that did not answer
//! - `put WORKER PATH [STALE...]`: stdin written on the worker as PATH under its state root (`host_ssh::put`)
//! - `panel-snapshot`: the published panel docs (exit 1 when there is none within its ttl); fleet-sessions'
//!   pass publishes them (`sessions/collect/remote.rs`)

use super::{print_lines, usage};
use crate::host_ssh;
use crate::hosts::{self, Cfg};

fn need<T: Clone>(v: &Result<T, String>) -> Result<T, i32> {
    v.clone().map_err(|e| {
        eprintln!("fleet-hosts: {e}");
        crate::EX_USAGE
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
            ("repo", []) => line(hosts::inventory_repo()),
            ("ref", [hc]) => line(hosts::roster_ref(hc)),
            ("stamp", [hc]) => line(hosts::stamp(hc).map(|p| p.to_string_lossy().into_owned())),
            ("inventory", []) => line(hosts::inventory(&cfg)),
            ("fresh", [hc]) => {
                let t = need(&cfg.timing)?;
                if let Some(rf) = hosts::roster_ref(hc) {
                    hosts::fresh(hc, &rf, &t);
                }
                0
            }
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
            ("run", [worker, cmd @ ..]) => {
                let cmd = cmd.iter().map(|w| w.to_string()).collect();
                host_ssh::run(worker, cmd, &host_ssh::Env::from_env())
            }
            ("put", [worker, path, stale @ ..]) => {
                host_ssh::put(worker, path, stale, &crate::stdin(), None)
            }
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
