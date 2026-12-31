//! fleet-forge's verbs, each one bash function of origin-repo.sh or forge-pr.sh, which now
//! call it (`fleet_forge`), so the rules live once, in agent-core's `forge`. The exit codes and
//! output are the functions' own:
//!
//! - `hosts`: so_forgejo_hosts, the listed hosts as one line with no newline.
//! - `forge-remote CHECKOUT`: `<remote> HOST/OWNER/REPO`;
//!   forge-remote fails 1 for GitHub, 2 for Forgejo-canonical with no remote on a listed host.
//! - `ref-forge REF CHECKOUT`: the PR's HOST/OWNER/REPO, rc 1 on GitHub, 2 when unlisted.
//! - `marked`, `canonical CHECKOUT`: exit 0 or 1. `repo-name`, `failover-file CHECKOUT`.
//! - `checkout-key MAP CHECKOUT`: so_checkout_store_key, the key the PR store lists the checkout's repo
//!   under, rc 1 when it has none. MAP is the project map whose `forges.forgejo` names the store's Forgejo host.
//! - `auth REPO`: the token on stdout; rc 1 no token, rc 2 a host not listed, why on stderr.
//! - `get REPO PATH [CURL ARG...]`: one call, curl's stderr and exit code, the body on stdout.
//! - `pages REPO PATH [MAX]`: every item, one JSON array.
//! - `pr REPO N`: gh's `pr view` shape, rc 3 when the forge lost the PR. `checks REPO SHA`: gh's
//!   statusCheckRollup. `comments REPO N`: the PR's comments, oldest first, as gh's `comments`
//!   field reads body and createdAt. `pr-files REPO N`: each path the PR changes, one a line, a rename's old path too;
//!   `pr-lines REPO N` the same, each as `<lines added and deleted> TAB <path>` (`-` for no count).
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
    eprintln!("fleet-forge: {msg} (verbs: hosts, forge-remote, ref-forge, marked, canonical, repo-name, failover-file, checkout-key, auth, get, pages, pr, pr-files, pr-lines, checks, comments)");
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

/// so_forgejo_git_env: with a bot token on file (`$FORGEJO_TOKEN_FILE`, else `~/.config/forgejo/token`),
/// the `GIT_CONFIG_*` pairs, after the caller's, that clear each of HOSTS' credential helpers and set
/// one asking this checkout's forgejo-token; none without a token. Readers: stage_check's mirror fetch
/// and wave-roll's tag fetch.
pub(crate) fn token_git_env(hosts: &[&str]) -> Vec<(String, String)> {
    let home = fleet_base::var("HOME");
    let token = crate::var_or(
        "FORGEJO_TOKEN_FILE",
        &format!("{home}/.config/forgejo/token"),
    );
    let has_token = std::fs::metadata(&token).is_ok_and(|m| m.len() > 0);
    let Ok(local) = fleet_base::checkout::local() else {
        return Vec::new();
    };
    if hosts.is_empty() || !has_token {
        return Vec::new();
    }
    let bin = local
        .join("bin/forgejo-token")
        .to_string_lossy()
        .replace('\'', "'\\''");
    let helper = format!("!f() {{ [ \"$1\" = get ] || return 0; t=$(FORGEJO_TOKEN_RBW=false '{bin}') || return 1; printf 'username=token\\npassword=%s\\n' \"$t\"; }}; f");
    let n: usize = fleet_base::var("GIT_CONFIG_COUNT").parse().unwrap_or(0);
    let pairs = hosts.iter().flat_map(|h| {
        let key = format!("credential.https://{h}.helper");
        [(key.clone(), String::new()), (key, helper.clone())]
    });
    let mut env: Vec<(String, String)> = (n..)
        .zip(pairs)
        .flat_map(|(i, (k, v))| {
            [
                (format!("GIT_CONFIG_KEY_{i}"), k),
                (format!("GIT_CONFIG_VALUE_{i}"), v),
            ]
        })
        .collect();
    env.push(("GIT_CONFIG_COUNT".into(), (n + env.len() / 2).to_string()));
    env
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

fn print_json(line: Result<String, Fail>) -> i32 {
    match line {
        Ok(s) => {
            println!("{s}");
            0
        }
        Err(f) => fail(f),
    }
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
        "ref-forge" => {
            need(verb, rest, 2)?;
            let repo = remote::ref_forge(
                &rest[0],
                &rest[1],
                &Hosts::from_env(),
                &state(),
                &crate::map_path(),
            )
            .map_err(|why| why as i32)?;
            println!("{repo}");
            Ok(0)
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
        "failover-file" => {
            one()?;
            println!("{}", remote::failover_file(&rest[0], &state()).display());
            Ok(0)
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
        "get" | "pages" | "checks" | "comments" | "pr" | "pr-files" | "pr-lines" => 2,
        _ => return Err(usage(&format!("unknown verb {verb}"))),
    };
    need(verb, rest, n)?;
    let max = rest
        .get(2)
        .filter(|_| verb == "pages")
        .map(|m| m.parse::<usize>());
    let max = max.transpose().map_err(|_| usage("pages MAX is a count"))?;
    // so_forgejo_pr fails 1 on any token failure, a host not listed too
    let mut c = client(&rest[0]).map_err(|rc| if verb == "pr" { 1 } else { rc })?;
    let (repo, arg) = (&rest[0], rest.get(1).map_or("", String::as_str));
    Ok(match verb {
        "auth" => {
            println!("{}", c.token);
            0
        }
        "get" => {
            let r = c.get(repo, arg, &rest[2..]);
            let _ = std::io::stderr().write_all(&r.err);
            let _ = std::io::stdout().write_all(&r.body);
            r.rc
        }
        "pages" => print_json(api::json_line(&c.pages(repo, arg, max).map_err(fail)?)),
        "pr-files" => {
            for path in c.pr_files(repo, arg).map_err(fail)? {
                println!("{path}");
            }
            0
        }
        "pr-lines" => {
            for (lines, path) in c.pr_file_lines(repo, arg).map_err(fail)? {
                let lines = lines.map_or("-".into(), |n| n.to_string());
                println!("{lines}\t{path}");
            }
            0
        }
        "comments" => print_json(api::json_line(&c.comments(repo, arg).map_err(fail)?)),
        "checks" => {
            let all = c.statuses(repo, arg).map_err(fail)?;
            let checks = api::checks(&all).map_err(|e| fail(Fail { rc: 1, err: e }))?;
            print_json(api::json_line(&checks))
        }
        _ => {
            let (pr, err) = c.pr(repo, arg).map_err(fail)?;
            eprint!("{err}");
            print_json(api::json_line(&pr))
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
        assert_eq!(code(&["pr", "git.example.test/o/r"]), EX_USAGE);
        assert_eq!(code(&["pr-files", "git.example.test/o/r"]), EX_USAGE);
        assert_eq!(code(&["comments", "git.example.test/o/r"]), EX_USAGE);
        // the MAX parse fails before the host check or a token read
        assert_eq!(
            code(&["pages", "git.example.test/o/r", "pulls", "x"]),
            EX_USAGE
        );
    }
}
