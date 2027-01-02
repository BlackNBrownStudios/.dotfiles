//! Whether a parked PR's conflict came after the run that left it ended (ar-13460). Nothing reads a PR's mergeable
//! at that moment, and the reap's first read of it may be minutes later, so the merge is tried again in the
//! project's checkout: the PR's head with its base as it stood at the item's `review:` stamp.

use super::key_text;
use super::sys::{forge_fetch, forge_pr, logline, pr_dir};
use crate::ask::sys::{run, Opt, Ran};
use agent_core::forge::remote::{forge_remote, state_dir, Hosts, NotForgejo};
use fleet_base::json::{self, Value};

/// mechanism: a hung forge holds the reap this long per fetch, then the conflict is filed as one that cannot be told.
const FETCH_SECS: &str = "60";

/// The cause a requeue of a conflicting PR files on its run's outcome (MOVE_CAUSES, lib/end-reasons.conf): `conflict`,
/// a redo, when the run left it conflicting or that cannot be told; `late-conflict`, unrated, when it merged
/// clean as the run ended; `fix-ci`, a redo, when it merged clean but its checks are red, as that red is the run's.
pub(super) fn cause(slug: &str, it: &Value, head: &str, ci: &str) -> &'static str {
    match clean_at_end(it, head) {
        Ok(true) if ci == "FAIL" => "fix-ci",
        Ok(true) => "late-conflict",
        Ok(false) => "conflict",
        Err(why) => {
            logline(&format!("queue item {slug}: whether PR {} conflicted as its run ended could not be told ({why}); filed as the run's conflict", key_text(it, "pr")));
            "conflict"
        }
    }
}

/// Whether `head` merged clean with the PR's base as it stood when the run ended; Err says what could not be read.
fn clean_at_end(it: &Value, head: &str) -> Result<bool, String> {
    let (pr, ended) = (key_text(it, "pr"), key_text(it, "review"));
    if ended.is_empty() {
        return Err("the item has no review: time".into());
    }
    let dir = pr_dir(&pr, &key_text(it, "project"));
    if dir.is_empty() {
        return Err("its repo has no checkout here".into());
    }
    let view = forge_pr(&["view", &pr, &dir, "baseRefName", "."], false);
    let base = json::parse(&view.out)
        .filter(|_| view.ok())
        .map(|v| v.at("baseRefName").text())
        .filter(|b| !b.is_empty())
        .ok_or("its base branch did not read")?;
    let remote = match forge_remote(&dir, &Hosts::from_env(), &state_dir()) {
        Ok((r, _)) => r,
        Err(NotForgejo::GitHub) => "origin".into(),
        // Its origin is a mirror, which may lag the base.
        Err(_) => return Err("no remote of its checkout is a listed Forgejo host".into()),
    };
    let num = pr.rsplit('#').next().unwrap_or_default();
    fetch(&dir, &remote, &base, num, head)?;
    merged_clean(&dir, &format!("refs/remotes/{remote}/{base}"), head, &ended)
}

/// The base branch fetched, and the PR's head when the checkout lacks it.
fn fetch(dir: &str, remote: &str, base: &str, num: &str, head: &str) -> Result<(), String> {
    let get = |what: &str| {
        let r = forge_fetch(dir, FETCH_SECS, &[remote, what]);
        let why = || format!("{what} did not fetch from {remote}: {}", r.out.trim());
        r.ok().then_some(()).ok_or_else(why)
    };
    get(&format!("+refs/heads/{base}:refs/remotes/{remote}/{base}"))?;
    if has(dir, head) {
        return Ok(());
    }
    get(&format!("refs/pull/{num}/head"))
}

/// Whether `head` merges clean with `base` as it stood at `ended`: its newest first-parent commit up to then.
/// Only merge-tree's status 1 is a conflict, and it is also what git exits for a commit it lacks, so both are checked first.
fn merged_clean(dir: &str, base: &str, head: &str, ended: &str) -> Result<bool, String> {
    if !has(dir, head) {
        return Err(format!("the checkout cannot get its head {head}"));
    }
    let before = format!("--before={ended}");
    let tip = git(dir, &["rev-list", "-1", "--first-parent", &before, base]);
    let then = tip.out.trim();
    if !tip.ok() || then.is_empty() {
        return Err(format!("{base} has no commit before {ended}"));
    }
    match git(dir, &["merge-tree", "--write-tree", head, then]).code {
        0 => Ok(true),
        1 => Ok(false),
        rc => Err(format!("git merge-tree exited {rc}")),
    }
}

fn has(dir: &str, sha: &str) -> bool {
    git(dir, &["cat-file", "-e", &format!("{sha}^{{commit}}")]).ok()
}

fn git(dir: &str, args: &[&str]) -> Ran {
    let mut w = vec!["git", "-C", dir];
    w.extend_from_slice(args);
    run(&w, &Opt::quiet())
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::git_fixture::{command, git as g, run as run_git};
    use fleet_base::test_util::Scratch;

    /// main moves from `1` to `main` on 2026-01-03; `pr` changes the same line, `other` another file.
    fn repo(d: &str) {
        let commit = |file: &str, text: &str, at: &str| {
            std::fs::write(format!("{d}/{file}"), text).unwrap();
            g(d, &["add", file]);
            let mut c = command(d, &["commit", "-q", "-m", text]);
            run_git(c.env("GIT_COMMITTER_DATE", at));
        };
        g(d, &["init", "-q", "-b", "main"]);
        commit("f", "1\n", "2026-01-01T00:00:00Z");
        g(d, &["checkout", "-q", "-b", "pr"]);
        commit("f", "pr\n", "2026-01-01T01:00:00Z");
        g(d, &["checkout", "-q", "-b", "other", "main"]);
        commit("g", "other\n", "2026-01-01T01:00:00Z");
        g(d, &["checkout", "-q", "main"]);
        commit("f", "main\n", "2026-01-03T00:00:00Z");
    }

    #[test]
    fn a_conflict_is_the_runs_only_when_its_base_had_moved_by_its_end() {
        let s = Scratch::new("late-conflict");
        let d = s.0.to_string_lossy().to_string();
        repo(&d);
        let of = |head: &str, ended: &str| merged_clean(&d, "main", head, ended);
        assert_eq!(of("pr", "2026-01-02T00:00:00Z"), Ok(true));
        assert_eq!(of("pr", "2026-01-04T00:00:00Z"), Ok(false));
        assert_eq!(of("other", "2026-01-04T00:00:00Z"), Ok(true));
        // a head the checkout lacks, or a base with no commit that old, is no verdict
        let gone = "1".repeat(40);
        assert!(of(&gone, "2026-01-04T00:00:00Z").is_err());
        assert!(of("pr", "2020-01-01T00:00:00Z").is_err());
    }
}
