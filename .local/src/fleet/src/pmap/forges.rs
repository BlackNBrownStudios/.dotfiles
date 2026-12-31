//! `project-map forges`: which forge each registered checkout lands on. Read from each checkout
//! (its remotes and committed mirror marker), never stored in the registry, so it cannot drift.

use std::path::Path;

use agent_core::forge::remote::{self, Hosts, NotForgejo};

use super::die;
use fleet_base::json;

pub(super) fn run(args: &[String]) -> i32 {
    if !args.is_empty() {
        return die("forges takes no arguments");
    }
    let map = project_map::map_path();
    let Ok(text) = std::fs::read_to_string(&map) else {
        return die(&format!("no registry at {}", map.display()));
    };
    let Some(m) = json::parse(&text) else {
        return die(&format!("{} is not valid JSON", map.display()));
    };
    // Read once, not once per row.
    let hosts = Hosts::from_env();
    let state = remote::state_dir();
    let mut paths: Vec<(String, String)> = m
        .at("paths")
        .entries()
        .iter()
        .map(|(dir, name)| (name.text(), dir.clone()))
        .collect();
    paths.sort_by(|a, b| a.0.cmp(&b.0));
    let mut rows = vec![["PROJECT", "FORGE", "REPO", "MIRROR", "REMOTES"]
        .map(String::from)
        .to_vec()];
    rows.extend(
        paths
            .iter()
            .map(|(name, dir)| row(name, dir, &hosts, &state)),
    );
    for line in crate::columns::aligned(&rows) {
        println!("{line}");
    }
    0
}

/// One checkout's row: project, forge, repo, mirror, remotes.
fn row(name: &str, dir: &str, hosts: &Hosts, state: &Path) -> Vec<String> {
    let cells = |forge: &str, repo: &str, mirror: &str, remotes: &str| {
        [name, forge, repo, mirror, remotes]
            .map(String::from)
            .to_vec()
    };
    // A checkout with no work tree (core.bare set by mistake) gets its own row, like a missing one.
    let Some(top) = remote::git(dir, &["rev-parse", "--show-toplevel"]) else {
        let forge = if remote::git(dir, &["rev-parse", "--git-dir"]).is_some() {
            "no-worktree"
        } else if Path::new(dir).is_dir() {
            "not-git"
        } else {
            "absent"
        };
        return cells(forge, dir, "-", "-");
    };
    let (forge, repo) = forge_of(dir, hosts, state);
    let mirror = if remote::canonical(&top, state) {
        "github"
    } else if remote::marked(&top) && remote::failover_on(&top, state) {
        "failover"
    } else {
        "-"
    };
    let remotes: Vec<String> = remote::git(dir, &["remote"])
        .unwrap_or_default()
        .split_whitespace()
        .map(|rn| {
            let url = remote::git(dir, &["remote", "get-url", rn]).unwrap_or_default();
            let host = remote::url_host(&url);
            format!("{rn}={}", if host.is_empty() { "local" } else { &host })
        })
        .collect();
    let remotes = if remotes.is_empty() {
        "-".to_string()
    } else {
        remotes.join(" ")
    };
    cells(&forge, &repo, mirror, &remotes)
}

/// `(forge, repo)`: Forgejo by agent-land's rule, a broken mirror marker, else the origin's host.
fn forge_of(dir: &str, hosts: &Hosts, state: &Path) -> (String, String) {
    match remote::forge_remote(dir, hosts, state) {
        Ok((_, repo)) => ("forgejo".into(), repo),
        Err(NotForgejo::Unlisted) => (
            "broken".into(),
            format!("mirror marker but no remote on {}", hosts.0),
        ),
        Err(NotForgejo::GitHub) => match remote::origin_repo(dir) {
            r if r.is_empty() => ("none".into(), "-".into()),
            r => {
                let host = remote::name_url(dir).map_or_else(String::new, |u| remote::url_host(&u));
                let host = if host.is_empty() {
                    "local".to_string()
                } else {
                    host
                };
                let repo = format!("{host}/{r}");
                let forge = if host == "github.com" {
                    "github".to_string()
                } else {
                    host
                };
                (forge, repo)
            }
        },
    }
}
