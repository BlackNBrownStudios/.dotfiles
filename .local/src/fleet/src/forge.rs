//! fleet-forge's verbs, each once a bash function of origin-repo.sh; origin-repo.sh now
//! calls them (`fleet_forge`), so the rules live once, in agent-core's `forge`. The exit codes and
//! output are the functions' own:
//!
//! - `hosts`: so_forgejo_hosts, the listed hosts as one line with no newline.
//! - `forge-remote CHECKOUT`: `<remote> HOST/OWNER/REPO`;
//!   forge-remote fails 1 for GitHub, 2 for Forgejo-canonical with no remote on a listed host.
//! - `marked`, `canonical CHECKOUT`: exit 0 or 1. `repo-name`.
//! - `checkout-key MAP CHECKOUT`: so_checkout_store_key, the key the PR store lists the checkout's repo
//!   under, rc 1 when it has none. MAP is the project map whose `forges.forgejo` names the store's Forgejo host.
//! - `auth REPO`: the token on stdout; rc 1 no token, rc 2 a host not listed, why on stderr.
//! - `get REPO PATH [CURL ARG...]`: one call, curl's stderr and exit code, the body on stdout.
//!
//! REPO is `HOST/OWNER/REPO`. Every API verb checks the host and reads the token itself: the one on
//! stdin when the caller already holds one (fleet_forge sends bash's SO_FORGEJO_TOKEN there, so it is
//! in no environment), else forgejo-token beside this checkout.

use fleet_base::EX_USAGE;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use agent_core::forge::api::{self, Client, Curl, Fail};
use agent_core::forge::remote::{self, Hosts, NotForgejo};

fn usage(msg: &str) -> i32 {
    eprintln!("fleet-forge: {msg} (verbs: hosts, forge-remote, marked, canonical, repo-name, checkout-key, auth, get)");
    EX_USAGE
}

/// forgejo-token in this binary's checkout: `<checkout>/.local/bin`, from
/// `<checkout>/.local/src/target/release/fleet-forge`, resolved from the binary itself so a
/// CI artifact built in one checkout reads the token tool of the one it runs in.
fn token_bin() -> PathBuf {
    fleet_base::checkout::own_path()
        .ok()
        .and_then(|exe| exe.ancestors().nth(4).map(|d| d.join("bin/forgejo-token")))
        .unwrap_or_else(|| PathBuf::from("forgejo-token"))
}

/// A failed forge read: its why on stderr (newline-ended), its exit code.
pub(crate) fn fail(f: Fail) -> i32 {
    eprint!("{}", f.err);
    if !f.err.is_empty() && !f.err.ends_with('\n') {
        eprintln!();
    }
    f.rc
}

/// The token the caller already holds, the first line of stdin (empty when it holds none or stdin is
/// a terminal). One line, never to EOF: a caller's open pipe would hold the call until it closed.
pub(crate) fn held_token() -> String {
    let mut t = String::new();
    let stdin = std::io::stdin();
    if !stdin.is_terminal() {
        let _ = stdin.lock().read_line(&mut t);
    }
    t.trim().to_string()
}

/// A client for `repo` with its token, or the exit code of the failed check.
fn client(repo: &str) -> Result<Client<Curl>, i32> {
    client_for(repo, &held_token()).map_err(fail)
}

/// A client for `repo` (`HOST/OWNER/REPO`) with `have`, the token the caller holds, else the one
/// forgejo-token reads; the failed check when the host is not listed or no token is read. agent-land's
/// Forgejo reads (land/open_prs.rs) build theirs here too, so the auth rules stay in one place.
pub(crate) fn client_for(repo: &str, have: &str) -> Result<Client<Curl>, Fail> {
    let token = api::auth(
        repo,
        &Hosts::from_env(),
        have,
        &token_bin(),
        &crate::var_or("SO_RBW", "rbw"),
        &crate::var_or("SO_FORGEJO_ENTRY", "forgejo_repo_admin"),
    )?;
    Ok(Client {
        net: Curl::from_env(),
        token,
        gate_wait: api::gate_wait_from_env(),
        gate_tries: api::gate_tries_from_env(),
    })
}

fn ok(b: bool) -> i32 {
    i32::from(!b)
}

/// `n` arguments at least, else the usage error.
fn need(verb: &str, rest: &[String], n: usize) -> Result<(), i32> {
    if rest.len() < n {
        Err(usage(&format!("{verb} takes {n} argument(s)")))
    } else {
        Ok(())
    }
}

/// A `<remote> HOST/OWNER/REPO` answer on stdout, 0; `none` when there is no answer.
fn named(found: Option<(String, String)>, none: i32) -> i32 {
    match found {
        Some((name, repo)) => {
            println!("{name} {repo}");
            0
        }
        None => none,
    }
}

/// A verb that reads only the checkout and local state; any other goes to [`store_verb`].
fn local_verb(verb: &str, rest: &[String]) -> Result<i32, i32> {
    let state = remote::state_dir;
    let one = || need(verb, rest, 1);
    match verb {
        "hosts" => {
            print!("{}", Hosts::from_env().0);
            Ok(0)
        }
        "forge-remote" => {
            one()?;
            Ok(
                match remote::forge_remote(&rest[0], &Hosts::from_env(), &state()) {
                    Ok(found) => named(Some(found), 1),
                    Err(NotForgejo::GitHub) => 1,
                    Err(NotForgejo::Unlisted) => 2,
                },
            )
        }
        "marked" => one().map(|()| ok(remote::marked(&rest[0]))),
        "canonical" => one().map(|()| ok(remote::canonical(&rest[0], &state()))),
        "repo-name" => {
            one()?;
            Ok(match remote::repo_name(&rest[0]) {
                Some(n) => {
                    println!("{n}");
                    0
                }
                None => 1,
            })
        }
        _ => store_verb(verb, rest),
    }
}

/// A verb that reads a PR-store key off the project map MAP (its first argument); any other goes
/// to [`api_verb`].
fn store_verb(verb: &str, rest: &[String]) -> Result<i32, i32> {
    if verb != "checkout-key" {
        return api_verb(verb, rest);
    }
    need(verb, rest, 2)?;
    let (map, arg) = (Path::new(&rest[0]), &rest[1]);
    let hosts = Hosts::from_env();
    let found = remote::checkout_store_key(arg, &hosts, &remote::state_dir(), map);
    Ok(match found {
        Some(k) => {
            println!("{k}");
            0
        }
        None => 1,
    })
}

/// A verb that calls the API for `REPO` (its first argument); any other is a usage error.
fn api_verb(verb: &str, rest: &[String]) -> Result<i32, i32> {
    let n = match verb {
        "auth" => 1,
        "get" => 2,
        _ => return Err(usage(&format!("unknown verb {verb}"))),
    };
    need(verb, rest, n)?;
    let mut c = client(&rest[0])?;
    let (repo, arg) = (&rest[0], rest.get(1).map_or("", String::as_str));
    Ok(match verb {
        "auth" => {
            println!("{}", c.token);
            0
        }
        _ => {
            let r = c.get(repo, arg, &rest[2..]);
            let _ = std::io::stderr().write_all(&r.err);
            let _ = std::io::stdout().write_all(&r.body);
            r.rc
        }
    })
}

/// One verb; its exit code.
pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("no verb");
    };
    let code = local_verb(verb, rest).unwrap_or_else(|c| c);
    let _ = std::io::stdout().flush();
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(args: &[&str]) -> i32 {
        run(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        assert_eq!(code(&[]), EX_USAGE);
        assert_eq!(code(&["bogus"]), EX_USAGE);
        assert_eq!(code(&["marked"]), EX_USAGE);
        assert_eq!(code(&["get", "git.example.test/o/r"]), EX_USAGE);
        assert_eq!(code(&["pr", "git.example.test/o/r", "1"]), EX_USAGE);
    }
}
