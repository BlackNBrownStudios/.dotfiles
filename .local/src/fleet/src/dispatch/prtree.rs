//! A PR's commits in its project's checkout, its base and heads fetched from the PR's own forge: what
//! lateconflict.rs and mergeask.rs read a PR's history through.

use super::key_text;
use super::sys::{forge_fetch, forge_pr, pr_dir};
use crate::ask::consent;
use crate::child::{run, Opt, Ran};
use agent_core::forge::remote::{forge_remote, state_dir, Hosts, NotForgejo};
use fleet_base::json::{self, Value};

/// mechanism: a hung forge holds the reap this long per fetch, then the caller gets the fetch's error.
const FETCH_SECS: &str = "60";

/// The checkout of an item's PR and where its base lives there.
pub(super) struct Tree {
    dir: String,
    remote: String,
    pr: String,
    /// The PR's base branch.
    base: String,
}

/// Why an item's PR has no Tree.
pub(super) enum NoTree {
    /// This machine has none for it, and the next pass will find none either.
    Absent(&'static str),
    /// Its forge did not answer this time.
    Unread(&'static str),
}

impl NoTree {
    pub(super) fn why(self) -> String {
        let (NoTree::Absent(why) | NoTree::Unread(why)) = self;
        why.into()
    }
}

impl Tree {
    /// The item's PR in its checkout, nothing fetched yet.
    pub(super) fn of(it: &Value) -> Result<Tree, NoTree> {
        let pr = key_text(it, "pr");
        let dir = pr_dir(&pr, &key_text(it, "project"));
        if dir.is_empty() {
            return Err(NoTree::Absent("its repo has no checkout here"));
        }
        let view = forge_pr(&["view", &pr, &dir, "baseRefName", "."], false);
        let base = json::parse(&view.out)
            .filter(|_| view.ok())
            .map(|v| v.at("baseRefName").text())
            .filter(|b| !b.is_empty())
            .ok_or(NoTree::Unread("its base branch did not read"))?;
        let remote = match forge_remote(&dir, &Hosts::from_env(), &state_dir()) {
            Ok((r, _)) => r,
            Err(NotForgejo::GitHub) => "origin".into(),
            // Its origin is a mirror, which may lag the base.
            Err(_) => {
                return Err(NoTree::Absent(
                    "no remote of its checkout is a listed Forgejo host",
                ))
            }
        };
        Ok(Tree {
            dir,
            remote,
            pr,
            base,
        })
    }

    /// The branch the PR merges into, as its forge reads it now.
    pub(super) fn base(&self) -> &str {
        &self.base
    }

    /// The ref its base is fetched to.
    pub(super) fn base_ref(&self) -> String {
        format!("refs/remotes/{}/{}", self.remote, self.base)
    }

    /// The base branch fetched, and the PR's head when the checkout lacks it.
    pub(super) fn fetch(&self, head: &str) -> Result<(), String> {
        let get = |what: &str| {
            let r = forge_fetch(&self.dir, FETCH_SECS, &[&self.remote, what]);
            let why = || {
                format!(
                    "{what} did not fetch from {}: {}",
                    self.remote,
                    r.out.trim()
                )
            };
            r.ok().then_some(()).ok_or_else(why)
        };
        get(&format!("+refs/heads/{}:{}", self.base, self.base_ref()))?;
        if self.has(head) {
            return Ok(());
        }
        let num = self.pr.rsplit('#').next().unwrap_or_default();
        get(&format!("refs/pull/{num}/head"))
    }

    pub(super) fn has(&self, sha: &str) -> bool {
        self.git(&["cat-file", "-e", &format!("{sha}^{{commit}}")])
            .ok()
    }

    pub(super) fn git(&self, args: &[&str]) -> Ran {
        let mut w = vec!["git", "-C", &self.dir];
        w.extend_from_slice(args);
        run(&w, &Opt::quiet())
    }

    /// Whether the PR's own lines on its base are the same at two heads, by the token a yes to a change
    /// is held to (consent.rs). False whenever that cannot be proven: a commit the checkout lacks, a
    /// history with several merge bases (a diff from one can miss a change), a byte that is not UTF-8.
    pub(super) fn same_lines(&self, old: &str, new: &str) -> bool {
        let at_old = self.own_lines(old);
        at_old.is_some() && at_old == self.own_lines(new)
    }

    /// The token of the lines `head` adds to and removes from its base.
    fn own_lines(&self, head: &str) -> Option<String> {
        let bases = self.git(&["merge-base", "--all", &self.base_ref(), head]);
        let mut from = bases.out.lines();
        let (Some(from), None, true) = (from.next(), from.next(), bases.ok()) else {
            return None;
        };
        let diff = self.git(&[&consent::DIFF[..], &[from, head, "--"]].concat());
        (diff.ok() && !diff.out.contains(char::REPLACEMENT_CHARACTER))
            .then(|| consent::token(&diff.out, &self.pr))
    }

    /// A tree of the repo at `dir` whose base is its remote-tracking `main`.
    #[cfg(test)]
    pub(super) fn test_at(dir: &str) -> Tree {
        Tree {
            dir: dir.into(),
            remote: "origin".into(),
            pr: "o/r#1".into(),
            base: "main".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::git_fixture::git as g;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_merge_of_the_base_keeps_the_prs_lines_and_an_edit_does_not() {
        let s = Scratch::new("pr-tree");
        let d = s.0.to_string_lossy().to_string();
        let commit = |file: &str, text: &[u8]| {
            std::fs::write(format!("{d}/{file}"), text).unwrap();
            g(&d, &["add", file]);
            g(&d, &["commit", "-q", "-m", file]);
            g(&d, &["rev-parse", "HEAD"]).trim().to_string()
        };
        let base_is = |at: &str| g(&d, &["update-ref", "refs/remotes/origin/main", at]);
        g(&d, &["init", "-q", "-b", "main"]);
        commit("login", b"one\ntwo\nthree\nfour\nfive\n");
        base_is("main");
        g(&d, &["checkout", "-q", "-b", "pr"]);
        let approved = commit("login", b"one\ntwo\nthree\nfour\nFIVE\n");
        // the base moves in the same file, above the PR's line, and the PR merges it in
        g(&d, &["checkout", "-q", "main"]);
        commit("login", b"zero\none\ntwo\nthree\nfour\nfive\n");
        base_is("main");
        g(&d, &["checkout", "-q", "pr"]);
        g(&d, &["merge", "-q", "--no-edit", "main"]);
        let merged = g(&d, &["rev-parse", "HEAD"]).trim().to_string();
        let tree = Tree::test_at(&d);
        assert_ne!(approved, merged);
        assert!(tree.same_lines(&approved, &merged));
        // NEGATIVE CONTROL: a line of the PR's own changes, in its file or in another
        let edited = commit("login", b"zero\none\ntwo\nthree\nfour\nSIX\n");
        assert!(!tree.same_lines(&approved, &edited));
        g(&d, &["checkout", "-q", "-b", "wider", &merged]);
        let wider = commit("other", b"x\n");
        assert!(!tree.same_lines(&approved, &wider));
        // what cannot be proven the same is not: a commit the checkout lacks, two bytes that both read U+FFFD
        let gone = "1".repeat(40);
        assert!(!tree.same_lines(&gone, &gone));
        let latin = commit("other", b"\xe9\n");
        assert!(!tree.same_lines(&latin, &latin));
    }
}
