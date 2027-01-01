//! Where a start's worktree is cut (plan P233): the head of the open PR a validate item is stacked on,
//! the checkout of that PR's repo, and whether a fleet worker's kit can take the start.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! stack-base --cwd D [--host H] SLUG PROJECT < item   `<sha>\x1f<cwd>` a stacked item's worktree is cut from, or nothing; exit 1 its head is unreadable, 2 no checkout here holds the PR's repo (startfresh.rs)
//! start-host-checks --host H --harness X --cwd D --hjson J --harnesses F --codex-sessions DIR [--lacks 1] SLUG < item   exit 2, said, when the worker cannot take the start (startfresh.rs)

use super::op::{item, json_of, text_out, Ops};
use super::routing::last_thread;
use super::sys::{self, TOOL};
use super::{key_text, ladder};
use agent_core::forge::remote::{git, url_repo};
use fleet_base::call::{need, say};
use fleet_base::json::Value;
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

/// The PR of the item's `stacked_on` (`<item>=<pr>`), empty when it is not stacked.
pub(super) fn stacked_pr(it: &Value) -> String {
    let on = key_text(it, "stacked_on");
    on.split_once('=')
        .map_or(on.as_str(), |(_, pr)| pr)
        .to_string()
}

/// The checkout an item's worktree is cut in, by the project map alone (its paths are the same on
/// every machine): the PR's repo's for an item stacked on an open PR, else `own`, its project's. None
/// when the map gives the PR's repo no checkout. The repo is named by a tracker's slug, else by the
/// checkout's own directory name.
pub(super) fn cut_dir(map: &Value, it: &Value, own: &str) -> Option<String> {
    let Some(repo) = repo_of(&stacked_pr(it)) else {
        return Some(own.to_string());
    };
    let named = |s: &str| s.rsplit('/').next().unwrap_or(s).to_lowercase() == repo;
    let trackers = map.at("trackers").entries();
    let tracked = trackers.iter().filter(|(_, t)| {
        let slugs = [t.str_at("github"), t.str_at("forgejo")];
        slugs.iter().any(|s| !s.is_empty() && named(s))
    });
    let mut dirs = tracked
        .map(|(project, _)| super::trainee_gate::repo_path(map, project))
        .filter(|d| !d.is_empty());
    let paths = map.at("paths").entries();
    dirs.next()
        .or_else(|| paths.iter().map(|(d, _)| d.clone()).find(|d| named(d)))
}

/// The head commit of the open PR a validate item reviews (`stacked_on`, agent-queue's review_stack in
/// src/queue/hold.rs), the base its worktree is cut from, and that PR's checkout when it is another
/// repo than `cwd`: the head is a commit of the PR's repo, and a validate item lands the PR from its
/// worktree. On a worker (`host`) `cwd` is already that checkout (startfresh.rs, cut_dir). None for an
/// item that is not stacked. Exit 1, and the item stays queued, when the head cannot be read, and 2 when
/// no checkout here holds that PR's repo, which a run pass holds before a start (own_checkout_why). A
/// worker's `wt new --base` cuts from the head read here. Why: validate-ask-du3ev0 (agent-runtime), stacked on home-config#1666, was cut in its
/// project's repo, where wt found no such commit, and failed every pass (2026-11-27, ar-2940).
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
    let dir = match host {
        "" => stack_dir(pr, project, cwd),
        _ => Some(cwd.to_string()),
    };
    let Some(dir) = dir else {
        let repo = pr.rsplit_once('#').map_or(pr, |(r, _)| r);
        return Err((2, format!("{stacked}, and this machine has no checkout of {repo} to cut its worktree in; it stays queued")));
    };
    // With no checkout of it here, the project map names its forge (agent-core forge ref-forge with no dir).
    let at = if Path::new(&dir).is_dir() {
        dir.as_str()
    } else {
        ""
    };
    let head = sys::forge_pr(&["view", pr, at, "headRefOid", ".headRefOid"], true);
    let sha = head.out.trim_end_matches('\n').to_string();
    if !head.ok() || sha.is_empty() {
        return Err((
            1,
            format!("could not read the head of {pr}, which {slug} is stacked on; it stays queued"),
        ));
    }
    let cut = format!("{stacked}, so its worktree is cut from {:.12}", sha);
    let moved = matches!((repo_key(&dir), repo_key(cwd)), (Some(a), Some(b)) if a != b);
    let (why, cwd) = if moved {
        (format!("{cut} in {dir}, that PR's repo"), dir)
    } else {
        (cut, cwd.to_string())
    };
    Ok(Some(Base { why, sha, cwd }))
}

/// forge_pr::pr_dir's checkout of the PR's repo, or empty when `cwd` is to hold it. None when the ref names
/// its repo (`<owner>/<repo>#<N>`) and neither holds it: forge_pr::pr_dir found none and no remote of `cwd`
/// has that repo's name. By name alone, as forge_pr::pr_dir trusts a checkout (ar-6805): a remote under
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
    use fleet_base::json;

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
    fn a_stacked_item_is_cut_in_its_pr_s_checkout_by_the_map() {
        let map = json::parse(
            r#"{"paths":{"/r/dot":"dot","/r/games":"games","/r/Tools":"t"},"trackers":{"games":{"forgejo":"me/Game"},"bare":{"github":"o/lost"},"note":"x"}}"#,
        )
        .unwrap();
        let cut = |on: &str| {
            let it = json::parse(&format!(r#"{{"stacked_on":"{on}"}}"#)).unwrap();
            cut_dir(&map, &it, "/r/dot")
        };
        // By a tracker's slug, by the directory's name, and the project's own for a bare number.
        assert_eq!(cut("a-1=o/game#7").as_deref(), Some("/r/games"));
        assert_eq!(cut("a-1=o/tools#7").as_deref(), Some("/r/Tools"));
        assert_eq!(cut("a-1=#7").as_deref(), Some("/r/dot"));
        assert_eq!(cut("").as_deref(), Some("/r/dot"));
        // NEGATIVE CONTROL: a repo with no path, tracked or not, has none.
        assert_eq!(cut("a-1=o/lost#7"), None);
        assert_eq!(cut("a-1=o/harness#7"), None);
    }

    #[test]
    fn an_unstacked_item_has_no_base_on_a_worker_either() {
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
