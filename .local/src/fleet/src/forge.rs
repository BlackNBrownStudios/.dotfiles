//! fleet-forge's verbs, each one bash function of origin-repo.sh or session-outcomes.sh, which now
//! call it (`fleet_forge`), so the rules live once, in agent-core's `forge`. The exit codes and
//! output are the functions' own:
//!
//! - `hosts`: so_forgejo_hosts, the listed hosts as one line with no newline.
//! - `forgejo-remote CHECKOUT [REMOTE...]`, `forge-remote CHECKOUT`: `<remote> HOST/OWNER/REPO`;
//!   forge-remote fails 1 for GitHub, 2 for Forgejo-canonical with no remote on a listed host.
//! - `marked`, `canonical`, `failover-on CHECKOUT`: exit 0 or 1. `repo-name`, `failover-file CHECKOUT`.
//! - `auth REPO`: the token on stdout; rc 1 no token, rc 2 a host not listed, why on stderr.
//! - `get REPO PATH [CURL ARG...]`: one call, curl's stderr and exit code, the body on stdout.
//! - `pages REPO PATH [MAX]`, `statuses REPO SHA`: every item, one JSON array.
//! - `pr REPO N`: gh's `pr view` shape, rc 3 when the forge lost the PR. `checks REPO SHA`: gh's
//!   statusCheckRollup.
//!
//! REPO is `HOST/OWNER/REPO`. Every API verb checks the host and reads the token itself (from
//! `SO_FORGEJO_TOKEN` when the caller already holds one, else forgejo-token beside this checkout).

use std::io::Write;
use std::path::PathBuf;

use agent_core::forge::api::{self, Client, Curl, Fail};
use agent_core::forge::remote::{self, Hosts, NotForgejo};

/// The usage error (sysexits EX_USAGE).
const EX_USAGE: i32 = 64; // mechanism: the sysexits code, an exit contract

fn usage(msg: &str) -> i32 {
    eprintln!("fleet-forge: {msg} (verbs: hosts, forgejo-remote, forge-remote, marked, canonical, repo-name, failover-file, failover-on, auth, get, pages, statuses, pr, checks)");
    EX_USAGE
}

fn env(k: &str, default: &str) -> String {
    std::env::var(k)
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// forgejo-token in this binary's checkout: `<checkout>/.local/bin`, from
/// `<checkout>/.local/src/fleet/target/release/fleet-forge`, resolved from the binary itself so a
/// CI artifact built in one checkout reads the token tool of the one it runs in.
fn token_bin() -> PathBuf {
    std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .ok()
        .and_then(|exe| exe.ancestors().nth(5).map(|d| d.join("bin/forgejo-token")))
        .unwrap_or_else(|| PathBuf::from("forgejo-token"))
}

fn fail(f: Fail) -> i32 {
    eprint!("{}", f.err);
    if !f.err.is_empty() && !f.err.ends_with('\n') {
        eprintln!();
    }
    f.rc
}

/// A client for `repo` with its token, or the exit code of the failed check.
fn client(repo: &str) -> Result<Client<Curl>, i32> {
    let token = api::auth(
        repo,
        &Hosts::from_env(),
        &std::env::var("SO_FORGEJO_TOKEN").unwrap_or_default(),
        &token_bin(),
        &env("SO_RBW", "rbw"),
        &env("SO_FORGEJO_ENTRY", "forgejo_repo_admin"),
    )
    .map_err(fail)?;
    Ok(Client {
        net: Curl::from_env(),
        token,
        gate_wait: api::gate_wait_from_env(),
    })
}

fn ok(b: bool) -> i32 {
    i32::from(!b)
}

fn print_json(line: Result<String, Fail>) -> i32 {
    match line {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(f) => fail(f),
    }
}

/// One verb; its exit code.
pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("no verb");
    };
    let arg = |i: usize| rest.get(i).map(String::as_str);
    let need = |n: usize| -> Result<(), i32> {
        if rest.len() < n {
            Err(usage(&format!("{verb} takes {n} argument(s)")))
        } else {
            Ok(())
        }
    };
    let state = remote::state_dir;
    let res: Result<i32, i32> = (|| match verb.as_str() {
        "hosts" => {
            print!("{}", Hosts::from_env().0);
            Ok(0)
        }
        "forgejo-remote" => {
            need(1)?;
            Ok(
                match remote::forgejo_remote(&rest[0], &rest[1..], &Hosts::from_env()) {
                    Some((name, repo)) => {
                        println!("{name} {repo}");
                        0
                    }
                    None => 1,
                },
            )
        }
        "forge-remote" => {
            need(1)?;
            Ok(
                match remote::forge_remote(&rest[0], &Hosts::from_env(), &state()) {
                    Ok((name, repo)) => {
                        println!("{name} {repo}");
                        0
                    }
                    Err(NotForgejo::GitHub) => 1,
                    Err(NotForgejo::Unlisted) => 2,
                },
            )
        }
        "marked" => {
            need(1)?;
            Ok(ok(remote::marked(&rest[0])))
        }
        "canonical" => {
            need(1)?;
            Ok(ok(remote::canonical(&rest[0], &state())))
        }
        "failover-on" => {
            need(1)?;
            Ok(ok(remote::failover_on(&rest[0], &state())))
        }
        "repo-name" => {
            need(1)?;
            Ok(match remote::repo_name(&rest[0]) {
                Some(n) => {
                    println!("{n}");
                    0
                }
                None => 1,
            })
        }
        "failover-file" => {
            need(1)?;
            println!("{}", remote::failover_file(&rest[0], &state()).display());
            Ok(0)
        }
        "auth" => {
            need(1)?;
            let c = client(&rest[0])?;
            println!("{}", c.token);
            Ok(0)
        }
        "get" => {
            need(2)?;
            let mut c = client(&rest[0])?;
            let r = c.get(&rest[0], &rest[1], &rest[2..]);
            let _ = std::io::stderr().write_all(&r.err);
            let _ = std::io::stdout().write_all(&r.body);
            Ok(r.rc)
        }
        "pages" => {
            need(2)?;
            let max = match arg(2) {
                None => None,
                Some(m) => Some(
                    m.parse::<usize>()
                        .map_err(|_| usage("pages MAX is a count"))?,
                ),
            };
            let mut c = client(&rest[0])?;
            let all = c.pages(&rest[0], &rest[1], max).map_err(fail)?;
            Ok(print_json(api::json_line(&all)))
        }
        "statuses" => {
            need(2)?;
            let mut c = client(&rest[0])?;
            let all = c.statuses(&rest[0], &rest[1]).map_err(fail)?;
            Ok(print_json(api::json_line(&all)))
        }
        "checks" => {
            need(2)?;
            let mut c = client(&rest[0])?;
            let all = c.statuses(&rest[0], &rest[1]).map_err(fail)?;
            let checks = api::checks(&all).map_err(|e| fail(Fail { rc: 1, err: e }))?;
            Ok(print_json(api::json_line(&checks)))
        }
        "pr" => {
            need(2)?;
            // so_forgejo_pr fails 1 on any token failure, a host not listed too
            let mut c = client(&rest[0]).map_err(|_| 1)?;
            let (pr, err) = c.pr(&rest[0], &rest[1]).map_err(fail)?;
            eprint!("{err}");
            Ok(print_json(api::json_line(&pr)))
        }
        _ => Err(usage(&format!("unknown verb {verb}"))),
    })();
    let code = res.unwrap_or_else(|c| c);
    let _ = std::io::stdout().flush();
    code
}
