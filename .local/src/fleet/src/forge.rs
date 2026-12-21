//! fleet-forge's verbs, each one bash function of origin-repo.sh or forge-pr.sh, which now
//! call it (`fleet_forge`), so the rules live once, in agent-core's `forge`. The exit codes and
//! output are the functions' own:
//!
//! - `hosts`: so_forgejo_hosts, the listed hosts as one line with no newline.
//! - `forge-remote CHECKOUT`: `<remote> HOST/OWNER/REPO`;
//!   forge-remote fails 1 for GitHub, 2 for Forgejo-canonical with no remote on a listed host.
//! - `marked`, `canonical`, `failover-on CHECKOUT`: exit 0 or 1. `repo-name`, `failover-file CHECKOUT`.
//! - `store-key MAP KEY`: so_store_key, the key the PR store lists a repo under. `checkout-key MAP
//!   CHECKOUT`: so_checkout_store_key, that key for a checkout, rc 1 when it has none. MAP is the
//!   project map whose `forges.forgejo` names the store's Forgejo host.
//! - `canon-claims MAP FILE`: each JSON value in FILE, compact on its own line, with every `prs[].repo` mapped
//!   by store-key's rule (a transcript's metrics, a registry row; any other value as it is): the store
//!   keys a Forgejo repo under MAP's host, and a transcript prints the public host. A host
//!   SO_FORGEJO_HOSTS lacks is kept, so the caller's store read drops its claim. rc 1, and
//!   nothing printed, when MAP or FILE cannot be read or FILE stops being JSON. A file, not stdin, since
//!   fleet_forge's stdin carries the token.
//! - `moved OWNER/REPO [LISTED]`: repo_moved, the slug GitHub answers now (src/moved.rs); rc 1 not
//!   moved, 2 GitHub unread.
//! - `auth REPO`: the token on stdout; rc 1 no token, rc 2 a host not listed, why on stderr.
//! - `get REPO PATH [CURL ARG...]`: one call, curl's stderr and exit code, the body on stdout.
//! - `pages REPO PATH [MAX]`: every item, one JSON array.
//! - `pr REPO N`: gh's `pr view` shape, rc 3 when the forge lost the PR. `checks REPO SHA`: gh's
//!   statusCheckRollup.
//!
//! REPO is `HOST/OWNER/REPO`. Every API verb checks the host and reads the token itself: the one on
//! stdin when the caller already holds one (fleet_forge sends bash's SO_FORGEJO_TOKEN there, so it is
//! in no environment), else forgejo-token beside this checkout.

use crate::EX_USAGE;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};

use agent_core::forge::api::{self, Client, Curl, Fail};
use agent_core::forge::remote::{self, Hosts, NotForgejo};

fn usage(msg: &str) -> i32 {
    eprintln!("fleet-forge: {msg} (verbs: hosts, forge-remote, marked, canonical, repo-name, failover-file, failover-on, moved, store-key, checkout-key, canon-claims, auth, get, pages, pr, checks)");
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
        &env("SO_RBW", "rbw"),
        &env("SO_FORGEJO_ENTRY", "forgejo_repo_admin"),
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
        "marked" => one().map(|()| ok(remote::marked(&rest[0]))),
        "canonical" => one().map(|()| ok(remote::canonical(&rest[0], &state()))),
        "failover-on" => one().map(|()| ok(remote::failover_on(&rest[0], &state()))),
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
        "moved" => {
            crate::moved::verb(rest).ok_or_else(|| usage("moved takes <owner/repo> [listed]"))
        }
        "failover-file" => {
            one()?;
            println!("{}", remote::failover_file(&rest[0], &state()).display());
            Ok(0)
        }
        "canon-claims" => {
            need(verb, rest, 2)?;
            let (map, file) = (Path::new(&rest[0]), Path::new(&rest[1]));
            Ok(match canon_claims(map, file, &Hosts::from_env()) {
                Ok(out) => {
                    print!("{out}");
                    0
                }
                Err(e) => {
                    eprintln!("fleet-forge: canon-claims: {e}");
                    1
                }
            })
        }
        _ => store_verb(verb, rest),
    }
}

/// A verb that reads a PR-store key off the project map MAP (its first argument); any other goes
/// to [`api_verb`].
fn store_verb(verb: &str, rest: &[String]) -> Result<i32, i32> {
    if !matches!(verb, "store-key" | "checkout-key") {
        return api_verb(verb, rest);
    }
    need(verb, rest, 2)?;
    let (map, arg) = (Path::new(&rest[0]), &rest[1]);
    let hosts = Hosts::from_env();
    let found = if verb == "store-key" {
        Some(remote::store_key(arg, &remote::store_host(map), &hosts))
    } else {
        remote::checkout_store_key(arg, &hosts, &remote::state_dir(), map)
    };
    Ok(match found {
        Some(k) => {
            println!("{k}");
            0
        }
        None => 1,
    })
}

/// `canon-claims MAP FILE`'s output: FILE's values, each claim's repo on the PR store's key.
fn canon_claims(map: &Path, file: &Path, hosts: &Hosts) -> Result<String, String> {
    use crate::json::{self, Value};
    let store = remote::store_host_read(map)
        .ok_or_else(|| format!("{}: unreadable project map", map.display()))?;
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut out = String::new();
    for v in json::stream(&text) {
        let (mut v, _) = v.map_err(|at| format!("{}: not JSON at byte {at}", file.display()))?;
        if let Some(Value::Arr(prs)) = last_mut(&mut v, "prs") {
            for claim in prs {
                if let Some(Value::Str(r)) = last_mut(claim, "repo") {
                    *r = remote::store_key(r, &store, hosts);
                }
            }
        }
        out.push_str(&v.to_json());
        out.push('\n');
    }
    Ok(out)
}

/// An object's value for `key`, the last when it repeats, as `at` reads it (`put` edits the first).
fn last_mut<'a>(v: &'a mut crate::json::Value, key: &str) -> Option<&'a mut crate::json::Value> {
    match v {
        crate::json::Value::Obj(kv) => kv.iter_mut().rev().find(|(k, _)| k == key).map(|(_, v)| v),
        _ => None,
    }
}

/// A verb that calls the API for `REPO` (its first argument); any other is a usage error.
fn api_verb(verb: &str, rest: &[String]) -> Result<i32, i32> {
    let n = match verb {
        "auth" => 1,
        "get" | "pages" | "checks" | "pr" => 2,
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
        // the MAX parse fails before the host check or a token read
        assert_eq!(
            code(&["pages", "git.example.test/o/r", "pulls", "x"]),
            EX_USAGE
        );
    }

    // An alias host takes the store's, other values pass as they are
    #[test]
    fn canon_claims_maps_each_claim_repo_to_the_store_key() {
        let d = crate::test_util::Scratch::new("canon-claims");
        let (map, file) = (d.0.join("map.json"), d.0.join("in.jsonl"));
        std::fs::write(&map, r#"{"forges":{"forgejo":"git.example.test"}}"#).unwrap();
        let input = concat!(
            r#"{"prs":[{"repo":"git.public.test/o/r","number":1},{"repo":"o/r","number":2},{"repo":"h.other/o/r","number":3}],"x":1}"#,
            "\nnull\n",
            r#"{"prs":"none"}"#
        );
        std::fs::write(&file, input).unwrap();
        let hosts = Hosts("git.example.test GIT.public.test".into());
        assert_eq!(
            canon_claims(&map, &file, &hosts).unwrap(),
            concat!(
                r#"{"prs":[{"repo":"git.example.test/o/r","number":1},{"repo":"o/r","number":2},{"repo":"h.other/o/r","number":3}],"x":1}"#,
                "\nnull\n",
                r#"{"prs":"none"}"#,
                "\n"
            )
        );
        // no map: no store host, so nothing is rewritten
        let same = canon_claims(&d.0.join("none.json"), &file, &hosts).unwrap();
        assert!(same.starts_with(r#"{"prs":[{"repo":"git.public.test/o/r""#));
        std::fs::write(&map, "{").unwrap();
        assert!(canon_claims(&map, &file, &hosts).is_err());
        std::fs::write(&file, "{} nope").unwrap();
        assert!(canon_claims(&d.0.join("none.json"), &file, &hosts).is_err());
    }
}
