//! A dotfiles item is split across the two repos, and the other half may be pushed with no PR yet, which no open-PR
//! search sees. So before a full landing, a branch named for the item (<item> or <item>-*) on the pair checkout's origin
//! with no PR in any state (agent-core forge branch-prs reads the forge live) refuses it: the landing would close the item and its
//! private queue doc turns red until that half lands. Why: ar-8413 closed on public #5420 while its private half sat on
//! ar-8413-compact-bound with no PR, so queue doc stayed red on every private PR until #385 merged it (2026-12-10,
//! ar-8778). A pair checkout that is absent is said and skipped; one whose origin or PRs cannot be read refuses, as every
//! split gate does, and --partial is the way out. A Forgejo pair whose origin cannot be listed while the forgejo hold
//! stands for the item (the private forge is down) is read from its last snapshot instead: the checkout's cached origin
//! heads and the PR store's PRs of each branch, never the forge, so a public landing goes through while it is down
//! (ar-9975). Either one missing, or no hold, refuses as before.

use std::path::Path;
use std::process::{Command, Stdio};

use super::ctx::{git, opt, out_or_why, run, Ctx};
use super::{die, hold, Gate};
use crate::land::plumb::lastline;
use fleet_base::json::{self, Value};

// gate: al-split-gate
pub fn gate(c: &Ctx) -> Gate {
    let pair = match c.nwo() {
        Some(r) if r.ends_with("/.dotfiles") => &c.priv_dir,
        Some(r) if r.ends_with("/.dotfiles-private") => &c.pub_dir,
        _ => return Ok(()),
    };
    let item = &c.item;
    if !is_repo_root(pair) {
        eprintln!("split: no checkout of the pair repo at {pair}, so its pushed branches for {item} are unread");
        return Ok(());
    }
    let (heads, store) = heads(c, pair)?;
    let mut bare = Vec::new();
    for b in heads.lines().filter_map(|l| branch(l, item)) {
        let got = match &store {
            Some(s) => store_prs(s, b),
            None => c.forge_pr(&["branch-prs", pair, b]).and_then(|t| rows(&t)),
        };
        let prs = got.or_else(|e| {
            let from = store.as_ref().map(|_| format!("the PR store: {e}")).unwrap_or_default();
            hold::pair_held(c, &format!("reading the PRs of {pair}'s branch {b}"), &from)?;
            let from = crate::text::paren(&from);
            // gate: al-split-gate
            die(format!("split: reading the PRs of {pair}'s branch {b} failed, nothing touched{from}; re-run"))
        })?;
        if prs.is_empty() {
            bare.push(b);
        }
    }
    if bare.is_empty() {
        return Ok(());
    }
    let (pr, repo) = (&c.pr, opt(" --repo ", &c.repo));
    let name = pair.rsplit('/').next().unwrap_or(pair);
    // gate: al-split-gate
    die(format!("{name} has {} pushed with no PR, so {item}'s other half is not open, and a full landing would close it: open that PR with \"Item: {item}\" on its first line (or delete the branch if it is no work of {item}'s), then re-run; or land #{pr} --partial (agent-land {pr}{repo} --item {item} --partial) and finish the item with that PR", bare.join(" ")))
}

/// DIR is a checkout's toplevel, not a directory inside one.
fn is_repo_root(dir: &str) -> bool {
    let real = |p: &str| std::fs::canonicalize(p).ok();
    Path::new(dir).is_dir()
        && git(&["-C", dir, "rev-parse", "--show-toplevel"]).is_ok_and(|t| real(&t) == real(dir))
}

/// The branch an `ls-remote` line names, when it is named for ITEM. ls-remote matches a pattern against the tail of a
/// ref, so wip/<item> and the like come back too.
fn branch<'a>(line: &'a str, item: &str) -> Option<&'a str> {
    let b = fleet_base::field(line, 1).strip_prefix("refs/heads/")?;
    let rest = b.strip_prefix(item)?;
    (rest.is_empty() || rest.starts_with('-')).then_some(b)
}

/// PAIR's heads named for the item, and the PR store that stands in for its forge when they are the cached ones.
fn heads(c: &Ctx, pair: &str) -> Gate<(String, Option<String>)> {
    let item = &c.item;
    let mut ls = agent_core::forge::remote::git_cmd(
        pair,
        &["ls-remote", "--heads", "origin", item, &format!("{item}-*")],
    );
    let why = match out_or_why(&mut ls) {
        Ok(out) => return Ok((out, None)),
        Err(e) => e,
    };
    let res = hold::pair();
    let mut none = String::new();
    if hold::held(c, &res, &[]).is_some() {
        match cached(pair) {
            Ok((repo, refs)) => {
                eprintln!("split: listing the branches of {pair} failed ({why}) under the {res} hold, so the gate reads its cached origin heads and their PRs from the PR store");
                return Ok((refs, Some(repo)));
            }
            Err(e) => none = e,
        }
    }
    hold::pair_held(c, &format!("listing the branches of {pair}"), &none)?;
    // gate: al-split-gate
    die(format!("split: listing the branches of {pair} named for {item} failed, nothing touched: {why}{}; re-run", opt("; ", &none)))
}

/// The forge-down read of PAIR's heads: its PR store name (HOST/OWNER/REPO) and the refs its last fetch cached
/// (refs/remotes/origin/*: dotfiles-autopull fetches every head of both checkouts), as ls-remote prints them. Err when
/// PAIR is not on Forgejo (GitHub's PRs have no stand-in here) or has no cached head at all (never fetched). While its
/// forge is down nothing can push to it, so the cache lags only by what was pushed after the last good fetch
/// (dotfiles-autopull's timer, every 15 minutes); a deleted branch it still holds refuses, as the gate says. No fetch
/// time is named: a failed fetch rewrites FETCH_HEAD empty, so its mtime is the outage's, and git records no time of the
/// last good one.
fn cached(pair: &str) -> Result<(String, String), String> {
    use agent_core::forge::remote::{forge_remote, state_dir, Hosts};
    let (_, repo) = forge_remote(pair, &Hosts::from_env(), &state_dir())
        .map_err(|_| format!("{pair} is not on Forgejo, so it has no PR store stand-in"))?;
    let shape = "--format=%(objectname)%09refs/heads/%(refname:lstrip=3)";
    let refs =
        git(&["-C", pair, "for-each-ref", shape, "refs/remotes/origin/"]).unwrap_or_default();
    if refs.is_empty() {
        return Err(format!("{pair} has no cached origin heads"));
    }
    Ok((repo, refs))
}

/// BRANCH's PRs in any state from the PR store's last snapshot of REPO; stderr names a snapshot past 30 minutes. A store
/// with no answer fails.
fn store_prs(repo: &str, branch: &str) -> Result<Vec<Value>, String> {
    let mut cmd = Command::new(crate::var_or("SCHEDULES_SYNC", "schedules-sync"));
    cmd.args([
        "prs",
        repo,
        "--state",
        "all",
        "--branch",
        branch,
        "--stale-ok",
    ]);
    let (rc, out, err) = run(cmd.stdin(Stdio::null()));
    let said = lastline(&err);
    if rc != 0 || out.is_empty() {
        return Err(match said {
            "" => format!("schedules-sync prs {repo} exited {rc} with no answer"),
            _ => said.to_string(),
        });
    }
    if !said.is_empty() {
        eprintln!("split: {said}");
    }
    rows(&out).map_err(|_| format!("schedules-sync prs {repo}: not a PR list"))
}

fn rows(text: &str) -> Result<Vec<Value>, String> {
    match json::parse(text.trim()) {
        Some(Value::Arr(rows)) => Ok(rows),
        _ => Err("not a PR list".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn only_a_head_named_for_the_item_is_its_branch() {
        let b = |r: &str| branch(&format!("abc\trefs/heads/{r}"), "ar-1").map(str::to_string);
        assert_eq!(b("ar-1").as_deref(), Some("ar-1"));
        assert_eq!(b("ar-1-fix").as_deref(), Some("ar-1-fix"));
        assert_eq!(b("wip/ar-1"), None);
        assert_eq!(b("ar-12"), None);
    }

    #[test]
    fn a_directory_inside_a_checkout_is_not_its_root() {
        let s = fleet_base::test_util::Scratch::new("gate-pair");
        let top = s.0.to_string_lossy().to_string();
        assert!(!is_repo_root(&top));
        agent_core::git_fixture::git(&top, &["init", "-q"]);
        std::fs::create_dir(s.0.join("in")).unwrap();
        assert!(is_repo_root(&top) && !is_repo_root(&format!("{top}/in")));
    }

    #[test]
    fn a_store_answer_that_is_no_list_is_not_read_as_no_prs() {
        let read = |rc: i32, out: &str, err: &str| {
            let s = Script::new();
            s.env("SCHEDULES_SYNC", "schedules-sync");
            s.on(
                "schedules-sync prs h/o/r --state all --branch ship --stale-ok",
                rc,
                out,
                err,
            );
            store_prs("h/o/r", "ship").map(|rows| rows.len())
        };
        assert_eq!(read(0, "[]\n", ""), Ok(0));
        // an aged snapshot is said, and still read
        assert_eq!(read(0, "[{\"number\":1}]\n", "an hour old\n"), Ok(1));
        assert_eq!(read(1, "[]\n", "gone\n"), Err("gone".into()));
        assert_eq!(
            read(0, "", ""),
            Err("schedules-sync prs h/o/r exited 0 with no answer".into())
        );
        assert_eq!(
            read(0, "{}\n", ""),
            Err("schedules-sync prs h/o/r: not a PR list".into())
        );
    }

    #[test]
    fn a_pair_on_github_has_no_cached_stand_in() {
        let s = fleet_base::test_util::Scratch::new("gate-pair-gh");
        let top = s.0.to_string_lossy().to_string();
        agent_core::git_fixture::git(&top, &["init", "-q"]);
        agent_core::git_fixture::git(
            &top,
            &["remote", "add", "origin", "https://github.com/o/r.git"],
        );
        assert_eq!(
            cached(&top),
            Err(format!(
                "{top} is not on Forgejo, so it has no PR store stand-in"
            ))
        );
    }
}
