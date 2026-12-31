//! `agent-core forge <verb>`: read one PR on the forge its repo lives on, and run git over this
//! host's credentials. A GitHub repo is read with gh, a Forgejo one through agent-core's forge
//! client in gh's shape. fleet's own callers (dispatch, agent-land, agent-queue's glue, fleet-bench)
//! call [`call`] in process; bash calls the CLI (core_cli/forge.rs). Verbs, each with the exit code
//! its callers read:
//!
//! - `dir <ref> [<project>]`: the checkout the PR's repo has here, nothing for none.
//! - `view <ref> <checkout> <fields> <jq>`: `<jq>` over the PR's `<fields>`, as `gh pr view -q`
//!   prints it; 1 when its forge cannot be read, 3 when the forge says the PR does not exist.
//! - `ref-forge <ref> <checkout>`: HOST/OWNER/REPO on Forgejo; 1 for GitHub, 2 or 3 a forge it
//!   could not read.
//! - `files [--lines] <owner/repo> <N> [checkout] [remote]`: every path PR N changes, one a line, a
//!   rename's old path too; with --lines each as `<lines added and deleted> TAB <path>`.
//! - `gh-files [--lines] <owner/repo> <N> <checkout> <remote>`: the same of a PR known to be GitHub's.
//! - `branch-prs <checkout> <branch> [sha] [since]`: the PRs whose head is the branch, a JSON array.
//! - `repo-remote <checkout> <owner/repo>`: the remote of the checkout that is that repo, 1 for none.
//! - `fetch <dir> <secs> [args...]`: one git fetch in its turn; on a failure its cause on stdout.
//! - `creds <command> [args...]`: one command with this host's git credentials.
//! - `failover on|off|status [<checkout or project>]`: land a Forgejo-canonical repo on GitHub
//!   while Forgejo is down, and back.
//!
//! A ref is `owner/repo#N` (as a recorded `pr:` names it) or a bare number read in the checkout.

mod branch;
mod failover;
mod fetch;
mod files;
mod view;

pub use fetch::creds_env;

use crate::ask::sys::{run, Opt, Ran};
use agent_core::forge::remote::{self, Hosts, NotForgejo};
use fleet_base::json::Value;
use std::path::{Path, PathBuf};

/// The usage error's exit code.
pub const EX_USAGE: i32 = 2; // mechanism: the exit code forge-pr.sh callers test for a bad call

const USAGE: &str = "usage: agent-core forge dir <ref> [<project>] | view <ref> <checkout> <fields> <jq> | ref-forge <ref> <checkout> | files [--lines] <owner/repo> <N> [checkout] [remote] | gh-files [--lines] <owner/repo> <N> <checkout> <remote> | branch-prs <checkout> <branch> [sha] [since] | repo-remote <checkout> <owner/repo> | fetch <dir> <secs> [args...] | creds <command> [args...] | failover on|off|status [<checkout or project>]";

/// Where a call runs: the project map it reads, and the directory and variables of every child it
/// starts (agent-land runs a reaped worktree's reads from `/` with `GH_REPO` set, land::pr::reaped).
#[derive(Clone, Debug, Default)]
pub struct Sys {
    pub map: PathBuf,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
}

impl Sys {
    /// A call over the project map MAP, run where this process runs.
    pub fn over(map: PathBuf) -> Sys {
        Sys {
            map,
            ..Sys::default()
        }
    }

    /// WORDS run with stdout and stderr captured, in DIR when given (else the call's own), stdin
    /// STDIN when given.
    fn run_in(
        &self,
        dir: Option<&Path>,
        words: &[&str],
        stdin: Option<&str>,
        extra: &[(String, String)],
    ) -> Ran {
        let env: Vec<(&str, &str)> = self
            .env
            .iter()
            .chain(extra)
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        run(
            words,
            &Opt {
                stdin,
                capture_err: true,
                cwd: dir.or(self.cwd.as_deref()),
                env: &env,
                ..Opt::default()
            },
        )
    }

    fn run(&self, words: &[&str]) -> Ran {
        self.run_in(None, words, None, &[])
    }

    /// `git -C DIR ARGS`.
    fn git(&self, dir: &str, args: &[&str]) -> Ran {
        let mut w = vec!["git", "-C", dir];
        w.extend_from_slice(args);
        self.run(&w)
    }

    /// `git -C DIR ARGS`'s stdout less its trailing newline, None when it fails.
    fn git_out(&self, dir: &str, args: &[&str]) -> Option<String> {
        let r = self.git(dir, args);
        r.ok().then(|| r.out.trim_end_matches('\n').to_string())
    }

    /// The project map, null when unreadable.
    fn project_map(&self) -> Value {
        let text = std::fs::read_to_string(&self.map).unwrap_or_default();
        fleet_base::json::parse(&text).unwrap_or(Value::Null)
    }
}

/// An answer: CODE, OUT on stdout.
fn said(code: i32, out: String) -> Ran {
    Ran {
        code,
        out,
        err: String::new(),
    }
}

/// A failure that says why on stderr.
fn failed(code: i32, why: &str) -> Ran {
    Ran {
        code,
        out: String::new(),
        err: format!("{why}\n"),
    }
}

/// Lines as program output: each newline-ended, nothing for none.
fn lines<S: AsRef<str>>(all: &[S]) -> String {
    all.iter().map(|l| format!("{}\n", l.as_ref())).collect()
}

/// S as one line of output, nothing when empty.
fn line(s: String) -> String {
    if s.is_empty() {
        s
    } else {
        s + "\n"
    }
}

/// A PR ref's repo and number, `${pr%#*}` and `${pr##*#}`: each all of it with no `#`.
pub fn split_ref(pr: &str) -> (&str, &str) {
    pr.rsplit_once('#').unwrap_or((pr, pr))
}

/// Whether `s` has the shape `*/*#*`: a `/`, then a `#` after it.
pub fn is_repo_ref(s: &str) -> bool {
    s.split_once('/')
        .is_some_and(|(_, rest)| rest.contains('#'))
}

/// One verb, as `agent-core forge WORDS` runs it. A test's held script answers the call as that
/// command line (test_util::calls), so a caller's test scripts `agent-core forge <verb> ...`; with
/// none held, or a [`Script::real`](fleet_base::test_util::calls::Script::real) needle taking it, it
/// runs here, its children scripted as any other.
pub fn call(words: &[&str], sys: &Sys) -> Ran {
    #[cfg(test)]
    {
        let mut cmd = std::process::Command::new("agent-core");
        cmd.arg("forge").args(words);
        if let Some(o) = fleet_base::test_util::calls::ran(&mut cmd) {
            return crate::ask::sys::ran_of(o);
        }
    }
    verb(words, sys)
}

fn usage() -> Ran {
    failed(EX_USAGE, USAGE)
}

fn verb(words: &[&str], sys: &Sys) -> Ran {
    let Some((&verb, rest)) = words.split_first() else {
        return usage();
    };
    let lines_flag = rest.first() == Some(&"--lines");
    match (verb, rest) {
        ("dir", [r]) => said(0, line(pr_dir(sys, r, ""))),
        ("dir", [r, project]) => said(0, line(pr_dir(sys, r, project))),
        ("view", [r, dir, fields, jq]) => view::view(sys, r, dir, fields, jq),
        ("ref-forge", [r, dir]) => match ref_forgejo(sys, r, dir) {
            Ok(repo) => said(0, format!("{repo}\n")),
            Err(rc) => Ran::none(rc),
        },
        ("files", _) if (2..=4).contains(&rest.len()) || (rest.len() == 5 && lines_flag) => {
            files::files(sys, rest)
        }
        ("gh-files", _) if rest.len() == 4 + usize::from(lines_flag) => {
            let r = &rest[usize::from(lines_flag)..];
            files::gh_files(
                sys,
                files::Req {
                    with: lines_flag,
                    repo: r[0],
                    n: r[1],
                    checkout: r[2],
                    remote: r[3],
                },
            )
        }
        ("branch-prs", [dir, branch, more @ ..]) if more.len() <= 2 => branch::branch_prs(
            sys,
            dir,
            branch,
            more.first().copied().unwrap_or(""),
            more.get(1).copied().unwrap_or(""),
        ),
        ("repo-remote", [dir, repo]) => match repo_remote(sys, dir, repo) {
            Some(name) => said(0, format!("{name}\n")),
            None => Ran::none(1),
        },
        ("fetch", [dir, secs, args @ ..]) => match secs.parse::<u64>() {
            Ok(secs) => fetch::fetch(sys, dir, secs, args),
            Err(_) => usage(),
        },
        ("creds", [_, ..]) => fetch::creds(sys, rest),
        ("failover", [how, at @ ..]) if at.len() <= 1 => {
            failover::failover(sys, how, at.first().copied().unwrap_or("."))
        }
        _ => usage(),
    }
}

/// dir: the checkout the repo of `owner/repo#N` has here (the project map's path of the
/// project that repo is, when that checkout has a remote of that repo name), nothing for none; a
/// ref of any other shape names PROJECT's checkout, when given.
pub fn pr_dir(sys: &Sys, r: &str, project: &str) -> String {
    let map = sys.project_map();
    let Some(name) = ref_repo_name(r) else {
        return if project.is_empty() {
            String::new()
        } else {
            crate::dispatch::trainee_gate::repo_path(&map, project)
        };
    };
    let canon = project_map::Registry::from_path(&sys.map)
        .map_or_else(|| name.to_string(), |reg| reg.canonical(name));
    let dir = crate::dispatch::trainee_gate::repo_path(&map, &canon);
    if dir.is_empty() || dir_repo(sys, &dir, &name.to_lowercase()) != 0 {
        return String::new();
    }
    dir
}

/// The repo name of a ref shaped `^[^/]+/([^/#]+)#[0-9]+$`, None for any other.
fn ref_repo_name(r: &str) -> Option<&str> {
    let (repo, n) = r.rsplit_once('#')?;
    let (owner, name) = repo.split_once('/')?;
    let digits = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    let ok = digits && !owner.is_empty() && !name.is_empty() && !name.contains('/');
    ok.then_some(name)
}

/// The remotes of DIR, each with its URL (none for a remote with no readable URL).
fn remotes(sys: &Sys, dir: &str) -> Vec<(String, String)> {
    let names = sys.git_out(dir, &["remote"]).unwrap_or_default();
    names
        .split_whitespace()
        .map(|n| {
            let url = sys
                .git_out(dir, &["remote", "get-url", n])
                .unwrap_or_default();
            (n.to_string(), url)
        })
        .collect()
}

/// 0 when a remote of DIR is repo NAME (lower case), 1 when none is, 2 when DIR has no
/// remote with a URL.
fn dir_repo(sys: &Sys, dir: &str, name: &str) -> i32 {
    let mut rc = 2;
    for (_, url) in remotes(sys, dir) {
        if url.is_empty() {
            continue;
        }
        rc = 1;
        let repo = remote::url_repo(&url).to_lowercase();
        if repo.rsplit('/').next() == Some(name) {
            return 0;
        }
    }
    rc
}

/// The remote of CHECKOUT whose URL is REPO (`owner/repo`), on any host, in any case.
pub fn repo_remote(sys: &Sys, checkout: &str, repo: &str) -> Option<String> {
    if checkout.is_empty() {
        return None;
    }
    let want = repo.to_lowercase();
    remotes(sys, checkout)
        .into_iter()
        .find(|(_, url)| remote::url_repo(url).to_lowercase() == want)
        .map(|(name, _)| name)
}

/// HOST/OWNER/REPO of the Forgejo remote CHECKOUT lands on; Err 1 when it lands on
/// GitHub (or there is no checkout), 2 when it is Forgejo-canonical with no remote on a listed host.
fn forgejo_repo(checkout: &str) -> Result<String, i32> {
    if checkout.is_empty() {
        return Err(1);
    }
    match remote::forge_remote(checkout, &Hosts::from_env(), &remote::state_dir()) {
        Ok((_, repo)) => Ok(repo),
        Err(NotForgejo::GitHub) => Err(1),
        Err(NotForgejo::Unlisted) => Err(2),
    }
}

/// ref-forge: HOST/OWNER/REPO to read REF on; Err 1 for gh, 2 or 3 a forge it could not read.
/// A ref is the owner/repo of its PR's URL, case and all, so a remote of CHECKOUT whose URL names
/// exactly that repo names the ref's forge, whichever forge the checkout lands on now:
/// .dotfiles-private flipped to Forgejo and its GitHub-era ref Kblack0610/.dotfiles-private#1488 was
/// read as Forgejo PR 1488 (ar-7566); a failover is the same in reverse. Only a remote on a listed
/// Forgejo host or a GitHub host names a forge, so no token goes to a host not listed. Case is the
/// forge's mark, so the match is exact. A ref no such remote names exactly, or one remotes on both
/// forges name, and a bare number are read where the checkout lands. A GitHub-named ref on a
/// Forgejo-canonical clone with no Forgejo remote is 2, unread: a mirror-only clone cannot tell a
/// pre-flip PR from a mirror ref. With no checkout the project map names the forge
/// ([`map_forgejo`]): audio is not cloned on razer-laptop, and gh could not resolve its PR (au-33).
pub fn ref_forgejo(sys: &Sys, r: &str, checkout: &str) -> Result<String, i32> {
    if is_repo_ref(r) && !checkout.is_empty() {
        let want = split_ref(r).0;
        let hosts = Hosts::from_env();
        let (mut fj, mut gh) = (None, false);
        let urls = sys
            .git_out(checkout, &["config", "--get-regexp", "^remote\\..*\\.url$"])
            .unwrap_or_default();
        for url in urls
            .lines()
            .filter_map(|l| l.split_once(' ').map(|(_, u)| u.trim()))
        {
            if remote::url_repo(url) != want {
                continue;
            }
            let host = remote::url_host(url);
            if host.is_empty() {
                continue;
            }
            if hosts.listed(&host) {
                fj = Some(format!("{host}/{want}"));
            } else if remote::host_is_github(&host) {
                gh = true;
            }
        }
        match (fj, gh) {
            (Some(fj), false) => return Ok(fj),
            (None, true) => {
                return match forgejo_repo(checkout) {
                    Ok(_) | Err(1) => Err(1),
                    Err(2) => Err(2),
                    Err(_) => Err(3),
                }
            }
            _ => {}
        }
    }
    if is_repo_ref(r) && checkout.is_empty() {
        return map_forgejo(sys, split_ref(r).0).ok_or(1);
    }
    forgejo_repo(checkout)
}

/// HOST/OWNER/REPO when a tracker of the project map has REPO exactly as its `forgejo` repo, the map
/// names a Forgejo host and that host is listed; None otherwise (gh). Exact, as ref_forgejo matches
/// remotes: case is the forge's mark, and a ref differing only in case is a GitHub one.
fn map_forgejo(sys: &Sys, repo: &str) -> Option<String> {
    let map = sys.project_map();
    let host = map
        .at("forges")
        .at("forgejo")
        .as_str()
        .filter(|h| !h.is_empty())?;
    let trackers = map.at("trackers").entries();
    trackers
        .iter()
        .find(|(_, t)| matches!(t, Value::Obj(_)) && t.at("forgejo").as_str() == Some(repo))?;
    Hosts::from_env()
        .listed(host)
        .then(|| format!("{host}/{repo}"))
}

#[cfg(test)]
mod tests;
