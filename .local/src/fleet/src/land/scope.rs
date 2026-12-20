//! workflow_scope: the tags an item needs once its GitHub PR changes `.github/workflows`, the
//! `needs:workflow-scope` tag added, which places it on a host whose gh token holds the scope.
//! adopt-prs reads it in process; reap reaches it as `fleet-dispatch store workflow-scope --pr <pr>`
//! with the item on stdin (stamp_workflow_scope, lib/adopt.sh).
//!
//! `<pr>` is `<owner>/<repo>#<n>` or a number of the item's own project repo. The list is forge-pr's
//! `files` (so_gh_pr_files: the files API, a too-big diff read from the project's checkout), one gh
//! call a requeue, never a pass; a list it cannot read, or an item it could not read, stamps nothing
//! and says why in the log (so_gh_pr_files names its reason).

use super::sys::{after_last, before_last, forge_pr, is_repo_ref, last_line, logline, pr_dir, ref_forge};
use crate::ask::sys::{run, Opt};
use crate::call::need;
use crate::dispatch::key_text;
use crate::dispatch::op::{item, line, Ops};
use crate::dispatch::pace::has_tag;
use crate::json::Value;

const TAG: &str = "needs:workflow-scope";

/// The item's tags with `needs:workflow-scope` added when its PR changes a workflow and the tag is
/// not there yet; None otherwise, a Forgejo PR included (the scope is a gh token's).
pub fn workflow_scope(it: &Value, pr: &str) -> Option<String> {
    if has_tag(it, TAG) {
        return None;
    }
    let dir = pr_dir(pr, &key_text(it, "project"));
    if is_repo_ref(pr) && ref_forge(pr, &dir).0.is_some_and(|fj| !fj.is_empty()) {
        return None;
    }
    let unstamped = |why: String| {
        logline(&format!("stamp_workflow_scope: {why}, so {TAG} is not stamped"));
        None
    };
    if !it.at("slug").truthy() {
        return unstamped(format!("no item read for PR {pr}"));
    }
    let repo = if is_repo_ref(pr) {
        before_last(pr, '#').to_string()
    } else {
        origin_repo(&dir)
    };
    if !repo.contains('/') {
        return unstamped(format!("PR {pr} names no repo here"));
    }
    let n = after_last(pr, '#');
    let remote = forge_pr(&["repo-remote", &dir, &repo], false);
    let remote = remote.out.trim_end_matches('\n');
    let files = forge_pr(&["files", &repo, n, &dir, remote], true);
    if !files.ok() {
        let why = last_line(&files);
        return unstamped(format!("the files of PR {pr} could not be read ({why})"));
    }
    if !files.out.lines().any(|f| f.starts_with(".github/workflows/")) {
        return None;
    }
    let tags = key_text(it, "tags");
    Some(if tags.is_empty() {
        TAG.to_string()
    } else {
        format!("{tags} {TAG}")
    })
}

/// The owner/repo of `dir`'s origin, empty when it has none (or `dir` is no checkout).
fn origin_repo(dir: &str) -> String {
    let dir = if dir.is_empty() { "/nonexistent" } else { dir };
    let r = run(&["git", "-C", dir, "remote", "get-url", "origin"], &Opt::quiet());
    if !r.ok() {
        return String::new();
    }
    agent_core::forge::remote::url_repo(r.out.trim())
}

pub(crate) const OPS: &Ops = &[("workflow-scope", &["--pr"], 0, |c| {
    let pr = need(c, "--pr")?;
    Ok(line(workflow_scope(&item(c)?, pr)))
})];
