//! Where a start's worktree is cut (plan P233): the head of the open PR a validate item is stacked on,
//! the checkout of that PR's repo, and whether a fleet worker's kit can take the start.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! stack-base --cwd D [--host H] SLUG PROJECT < item   `<sha>\x1f<cwd>` a stacked item's worktree is cut from, or nothing; exit 1 its head is unreadable, 2 no checkout here holds the PR's repo, or with --host it is not the item's own (startfresh.rs)
//! start-host-checks --host H --harness X --cwd D --hjson J --harnesses F --codex-sessions DIR [--lacks 1] SLUG < item   exit 2, said, when the worker cannot take the start (startfresh.rs)

use super::op::{item, json_of, text_out, Ops};
use super::routing::last_thread;
use super::sys::{self, TOOL};
use super::{key_text, ladder};
use crate::call::{need, say};
use crate::json::Value;
use agent_core::forge::remote::{git, url_repo};
use std::path::Path;

pub(crate) const OPS: &Ops = &[
    ("stack-base", &["--cwd", "--host"], 2, |c| {
        let slug = c.word(0, "the item's slug")?;
        let project = c.word(1, "the item's project")?;
        let host = c.flag("--host").unwrap_or("");
        let base = stack_base(slug, project, &item(c)?, need(c, "--cwd")?, host);
        Ok(match base {
            Ok(None) => 0,
            Ok(Some(b)) => {
                said(&b.why);
                text_out(&format!("{}\u{1f}{}", b.sha, b.cwd))
            }
            Err((rc, why)) => {
                said(&why);
                rc
            }
        })
    }),
    (
        "start-host-checks",
        &[
            "--host",
            "--harness",
            "--cwd",
            "--hjson",
            "--harnesses",
            "--codex-sessions",
            "--lacks",
        ],
        1,
        |c| {
            let slug = c.word(0, "the item's slug")?;
            let (host, harness) = (need(c, "--host")?, need(c, "--harness")?);
            let (cwd, kit) = (need(c, "--cwd")?, json_of(c, "--hjson")?);
            let map = ladder::harness_map(need(c, "--harnesses")?);
            let threads = Path::new(need(c, "--codex-sessions")?);
            let resumes = last_thread(&map, &item(c)?, harness, threads).is_some();
            let lacks = c.flag("--lacks").is_some();
            Ok(
                match host_why(host, harness, cwd, &kit, resumes, lacks, slug) {
                    None => 0,
                    Some(why) => {
                        said(&why);
                        2
                    }
                },
            )
        },
    ),
];

pub(super) fn said(why: &str) {
    say(TOOL, &format!("start: {why}"));
}

/// A stacked item's base, and what is said of it.
pub(super) struct Base {
    pub sha: String,
    pub cwd: String,
    pub why: String,
}

/// The head commit of the open PR a validate item reviews (`stacked_on`, agent-queue's review_stack in
/// src/queue/hold.rs), the base its worktree is cut from, and that PR's checkout when it is another
/// repo than `cwd`: the head is a commit of the PR's repo, and a validate item lands the PR from its
/// worktree. None for an item that is not stacked. Exit 1, and the item stays queued, when the head
/// cannot be read, and 2 when no checkout here holds that PR's repo, which a run pass holds before a
/// start (own_checkout_why). Why: validate-ask-du3ev0 (agent-runtime), stacked on home-config#1666, was
/// cut in its project's repo, where wt found no such commit, and failed every pass (2026-11-27, ar-2940).
/// On a worker (`host`) the head is read here and the worker's wt fetches and cuts from it, so the PR
/// must be of the item's own repo, the one checkout the worker is known to hold at `cwd` (host_why);
/// one in another repo is refused, exit 2. Why: every review waited on a lease holder slot while a
/// worker sat idle (validate-ucp-4712-514b5798, 2026-12-30, ar-12596).
pub(super) fn stack_base(
    slug: &str,
    project: &str,
    it: &Value,
    cwd: &str,
    host: &str,
) -> Result<Option<Base>, (i32, String)> {
    let on = key_text(it, "stacked_on"); // <item>=<pr>
    if on.is_empty() {
        return Ok(None);
    }
    let (author, pr) = on.split_once('=').unwrap_or((&on, &on));
    let stacked = format!("{slug} is stacked on {author}'s open PR {pr}");
    let repo = pr.rsplit_once('#').map_or(pr, |(r, _)| r);
    let place = stack_place(pr, project, cwd);
    if !host.is_empty() && !matches!(place, Some(Stack::Own(_))) {
        return Err((2, format!("{stacked}, of another repo than {cwd}, the one checkout {host} is known to hold for it; start it without --host")));
    }
    let Some(place) = place else {
        return Err((2, format!("{stacked}, and this machine has no checkout of {repo} to cut its worktree in; it stays queued")));
    };
    let read_in = match &place {
        Stack::Own(d) | Stack::Unread(d) | Stack::Moved(d) => d.as_str(),
    };
    let head = sys::forge_pr(&["view", pr, read_in, "headRefOid", ".headRefOid"], true);
    let sha = head.out.trim_end_matches('\n').to_string();
    if !head.ok() || sha.is_empty() {
        return Err((
            1,
            format!("could not read the head of {pr}, which {slug} is stacked on; it stays queued"),
        ));
    }
    let cut = format!("{stacked}, so its worktree is cut from {:.12}", sha);
    let (why, cwd) = match place {
        Stack::Moved(dir) => (format!("{cut} in {dir}, that PR's repo"), dir),
        _ if !host.is_empty() => (format!("{cut} on {host}"), cwd.to_string()),
        _ => (cut, cwd.to_string()),
    };
    Ok(Some(Base { why, sha, cwd }))
}

/// Where the open PR's repo is held, by stack_dir's checkout `d` (empty: `cwd` itself).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Stack {
    /// The item's own repo: a remote of `cwd` names it, or `d` is `cwd` or shares its git common dir.
    Own(String),
    /// Another repo, checked out at `d`.
    Moved(String),
    /// `d`, which cannot be told apart from `cwd` (either is no git checkout here, or `cwd` has no
    /// remote URL to read): a start here moves nothing, and a worker takes none.
    Unread(String),
}

/// stack_dir's checkout of the PR's repo, told apart from `cwd`'s; None when none holds it.
pub(super) fn stack_place(pr: &str, project: &str, cwd: &str) -> Option<Stack> {
    let named = || !remote_urls(cwd).is_empty();
    stack_dir(pr, project, cwd).map(|dir| told_apart(dir, cwd, &repo_key, &named))
}

/// Checkout `dir` against `cwd` by `key`, the repo each is in (repo_key). An empty `dir` is stack_dir
/// trusting `cwd`, which is its own repo only when `named` (a remote URL of `cwd` was read): with
/// none, stack_dir trusts it blind, as a lease holder with no clone of the project does (ar-4554).
fn told_apart(
    dir: String,
    cwd: &str,
    key: &dyn Fn(&str) -> Option<String>,
    named: &dyn Fn() -> bool,
) -> Stack {
    if dir.is_empty() {
        return if named() {
            Stack::Own(dir)
        } else {
            Stack::Unread(dir)
        };
    }
    if dir == cwd {
        return Stack::Own(dir);
    }
    match (key(&dir), key(cwd)) {
        (Some(a), Some(b)) if a == b => Stack::Own(dir),
        (Some(_), Some(_)) => Stack::Moved(dir),
        _ => Stack::Unread(dir),
    }
}

/// so_pr_dir's checkout of the PR's repo, or empty when `cwd` is to hold it. None when the ref names
/// its repo (`<owner>/<repo>#<N>`) and neither holds it: so_pr_dir found none and no remote of `cwd`
/// has that repo's name. By name alone, as so_pr_dir trusts a checkout (ar-6805): a remote under
/// another name (a renamed repo) holds the item until the map names its checkout. A `cwd` with no
/// remote URL to read counts as holding it, so it moves nothing it cannot tell apart.
/// Why: validate-ar-8622-27e53e17 (agent-runtime) stacked on unity-core-harness#49, which no machine
/// has cloned, was cut in ~/.dotfiles, where wt found no such commit, and failed every pass
/// (2026-12-11, ar-9037).
pub(super) fn stack_dir(pr: &str, project: &str, cwd: &str) -> Option<String> {
    let dir = sys::pr_dir(pr, project);
    if !dir.is_empty() {
        return Some(dir);
    }
    let holds = repo_of(pr).is_none_or(|repo| holds_repo(&remote_urls(cwd), &repo));
    holds.then(String::new)
}

/// The repo name, lowercase, of a full `<owner>/<repo>#<N>` ref; None for a shorter one.
fn repo_of(pr: &str) -> Option<String> {
    let (path, n) = pr.rsplit_once('#')?;
    let (owner, repo) = path.split_once('/')?;
    let full = !owner.is_empty()
        && !repo.is_empty()
        && !repo.contains(['/', '#'])
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit());
    full.then(|| repo.to_lowercase())
}

fn remote_urls(dir: &str) -> Vec<String> {
    let names = git(dir, &["remote"]).unwrap_or_default();
    names
        .split_whitespace()
        .filter_map(|r| git(dir, &["remote", "get-url", r]))
        .filter(|u| !u.is_empty())
        .collect()
}

/// Whether a checkout with these remotes is one of `repo`; one with no URL to read counts as it.
fn holds_repo(urls: &[String], repo: &str) -> bool {
    urls.is_empty()
        || urls.iter().any(|u| {
            let own = url_repo(u).to_lowercase();
            own.rsplit('/').next() == Some(repo)
        })
}

/// One name for the repo `dir` is in: its git common dir, which its worktrees share. None when `dir`
/// is no git checkout, so stack_base moves nothing it cannot tell apart.
fn repo_key(dir: &str) -> Option<String> {
    if dir.is_empty() {
        return None;
    }
    git(
        dir,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
}

/// Why the worker's kit cannot take this start: a harness its fleet_harnesses does not list, a codex
/// thread that lives on this machine (its resume runs here), a repo it has no clone of (`lacks`: the
/// probe found no checkout where its roster lists one).
pub(super) fn host_why(
    host: &str,
    harness: &str,
    cwd: &str,
    kit: &Value,
    resumes: bool,
    lacks: bool,
    slug: &str,
) -> Option<String> {
    let lists = |key: &str, x: &str| kit.at(key).items().iter().any(|v| v.as_str() == Some(x));
    if harness != "claude" && !lists("harnesses", harness) {
        return Some(format!(
            "{slug} would run on {harness}, which {host} does not list in fleet_harnesses"
        ));
    }
    if resumes {
        return Some(format!("{slug} resumes its last {harness} thread, which is on this machine; start it here, without --host"));
    }
    if !lists("repos", cwd) {
        return Some(format!(
            "{host} has no clone of {cwd} (fleet_repos or fleet_repos_extra); {slug} stays queued"
        ));
    }
    lacks.then(|| format!("{host} lists {cwd} but has no checkout there (its probe): run the fleet-worker play for it (home-config docs/runbooks/fleet-worker.md); {slug} stays queued"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn a_full_ref_names_its_repo_and_a_short_one_none() {
        assert_eq!(
            repo_of("Own/Core-Harness#49").as_deref(),
            Some("core-harness")
        );
        for short in [
            "#49",
            "repo#49",
            "Own/Repo",
            "Own/Repo#",
            "Own/Repo#4x",
            "a/b/c#4",
        ] {
            assert_eq!(repo_of(short), None, "{short}");
        }
    }

    #[test]
    fn a_checkout_holds_the_repo_a_remote_of_it_names_or_when_no_url_reads() {
        let urls = ["git@github.com:Own/.Dotfiles.git".to_string()];
        assert!(holds_repo(&urls, ".dotfiles"));
        assert!(!holds_repo(&urls, "dotfiles"));
        assert!(holds_repo(&[], "core-harness"));
    }

    #[test]
    fn a_pr_checkout_is_the_items_own_repo_another_or_unread() {
        let key = |d: &str| match d {
            "/own" | "/own-wt" => Some("/own/.git".to_string()),
            "/other" => Some("/other/.git".to_string()),
            _ => None,
        };
        let at = |dir: &str, cwd: &str| told_apart(dir.to_string(), cwd, &key, &|| cwd != "/gone");
        assert_eq!(at("", "/own"), Stack::Own(String::new()));
        // stack_dir trusted a cwd with no remote to read (no clone here): no repo is known.
        assert_eq!(at("", "/gone"), Stack::Unread(String::new()));
        assert_eq!(at("/own", "/own"), Stack::Own("/own".into()));
        assert_eq!(at("/own-wt", "/own"), Stack::Own("/own-wt".into()));
        assert_eq!(at("/other", "/own"), Stack::Moved("/other".into()));
        // A side no git reads moves nothing here, and gives a worker no repo it is known to hold.
        assert_eq!(at("/other", "/gone"), Stack::Unread("/other".into()));
    }

    #[test]
    fn an_unstacked_item_has_no_base_here_or_on_a_worker() {
        let it = json::parse("{}").unwrap();
        assert!(matches!(stack_base("v", "p", &it, "/x", ""), Ok(None)));
        assert!(matches!(stack_base("v", "p", &it, "/x", "razer"), Ok(None)));
    }

    #[test]
    fn a_worker_is_refused_for_what_its_kit_lacks() {
        let kit = json::parse(r#"{"harnesses":["codex"],"repos":["/r"]}"#).unwrap();
        let why =
            |h: &str, cwd: &str, resumes, lacks| host_why("rz", h, cwd, &kit, resumes, lacks, "i");
        assert_eq!(why("claude", "/r", false, false), None);
        assert_eq!(why("codex", "/r", false, false), None);
        assert!(why("agy", "/r", false, false)
            .unwrap()
            .contains("does not list in fleet_harnesses"));
        assert!(why("codex", "/r", true, false)
            .unwrap()
            .contains("resumes its last codex thread"));
        assert!(why("claude", "/q", false, false)
            .unwrap()
            .contains("rz has no clone of /q"));
        assert!(why("claude", "/r", false, true)
            .unwrap()
            .contains("no checkout there"));
    }
}
