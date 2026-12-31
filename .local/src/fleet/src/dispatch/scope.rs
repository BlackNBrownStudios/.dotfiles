//! workflow_scope: the tags an item needs once its GitHub PR changes `.github/workflows`, the
//! `needs:workflow-scope` tag added, which places it on a host whose gh token holds the scope.
//! adopt-prs reads it in process; reap reaches it as `fleet-dispatch store workflow-scope --pr <pr>`
//! with the item on stdin (stamp_workflow_scope, lib/adopt.sh).
//!
//! `<pr>` is `<owner>/<repo>#<n>` or a number of the item's own project repo. The list is agent-core forge's
//! `files` (gh-files on GitHub: the files API, a too-big diff read from the project's checkout), one gh
//! call a requeue, never a pass; a list it cannot read, or an item it could not read, stamps nothing
//! and says why in the log (forge_pr gh-files names its reason).

use super::sys::{forge_pr, is_repo_ref, last_line, logline, pr_dir, ref_forge, split_ref};
use crate::ask::scope::{with_tag, TAG};
use crate::dispatch::key_text;
use crate::dispatch::op::{item, line, Ops};
use crate::dispatch::pace::has_tag;
use agent_core::forge::remote::origin_repo;
use fleet_base::call::need;
use fleet_base::json::Value;

/// The item's tags with `needs:workflow-scope` added when its PR changes a workflow and the tag is
/// not there yet; None otherwise, a Forgejo PR included (the scope is a gh token's).
pub fn workflow_scope(it: &Value, pr: &str) -> Option<String> {
    if has_tag(it, TAG) {
        return None;
    }
    let dir = pr_dir(pr, &key_text(it, "project"));
    let (named, n) = split_ref(pr);
    let repo = if is_repo_ref(pr) {
        named.to_string()
    } else {
        origin_repo(&dir)
    };
    let unstamped = |why: String| {
        logline(&format!(
            "stamp_workflow_scope: {why}, so {TAG} is not stamped"
        ));
        None
    };
    if !it.at("slug").truthy() {
        return unstamped(format!("no item read for PR {pr}"));
    }
    if !repo.contains('/') {
        return unstamped(format!("PR {pr} names no repo here"));
    }
    let (forge, _) = ref_forge(&format!("{repo}#{n}"), &dir);
    if forge.is_some_and(|fj| !fj.is_empty()) {
        return None;
    }
    let remote = forge_pr(&["repo-remote", &dir, &repo], false);
    let remote = remote.out.trim_end_matches('\n');
    let files = forge_pr(&["files", &repo, n, &dir, remote], true);
    if !files.ok() {
        let why = last_line(&files);
        return unstamped(format!("the files of PR {pr} could not be read ({why})"));
    }
    if !files
        .out
        .lines()
        .any(|f| f.starts_with(".github/workflows/"))
    {
        return None;
    }
    with_tag(&key_text(it, "tags"))
}

pub(crate) const OPS: &Ops = &[("workflow-scope", &["--pr"], 0, |c| {
    let pr = need(c, "--pr")?;
    Ok(line(workflow_scope(&item(c)?, pr)))
})];
