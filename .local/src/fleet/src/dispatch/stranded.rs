//! A row adopt-prs filed for a stranded PR that merged since: promote closes it with the merge as proof and
//! starts nothing.

use super::feed::candidates_drop;
use super::promote::Row;
use super::promote_tags::words_of;
use super::sys;
use crate::ere::Ere;
use crate::queue::itemevent::chain_event;
use agent_core::forge::remote::{forge_remote, state_dir, Hosts, NotForgejo};
use agent_core::merge_proof;

/// The PR a row titled "land or close stranded PR <owner>/<repo>#<N>" names; the title is `notes row parse`'s,
/// the grammar's home.
fn stranded_pr(line: &str) -> Option<String> {
    if !line.contains("land or close stranded PR ") {
        return None;
    }
    let words = words_of(line).replace('\n', " ");
    let parsed = sys::read(&["notes", "row", "parse"], Some(&format!("{words}\n"))).out;
    let f: Vec<&str> = parsed.split('\t').collect();
    let [_, _, title, "1"] = f[..] else {
        return None;
    };
    let pr = Ere::new(
        "^land or close stranded PR ([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+)[[:space:]]*$",
    )
    .group(title, 1);
    (!pr.is_empty()).then_some(pr)
}

/// Whether the merge commit is on the default branch of the PR's checkout, as reap proves an item's; Err is why
/// it is not proven.
fn proven(pr: &str, dir: &str, oid: &str) -> Result<(), String> {
    if oid.is_empty() {
        return Err("no merge commit".into());
    }
    let nowhere = || format!("no checkout of {pr} to prove it on");
    if dir.is_empty() {
        return Err(nowhere());
    }
    let remote = match forge_remote(dir, &Hosts::from_env(), &state_dir()) {
        Ok((remote, _)) => remote,
        Err(NotForgejo::GitHub) => "origin".into(),
        Err(NotForgejo::Unlisted) => return Err(nowhere()),
    };
    let branch = merge_proof::merge_proof_branch(dir, &remote, &merge_proof::env_branch())
        .ok_or_else(|| format!("no {remote} branch to prove on in {dir}"))?;
    merge_proof::evidence(dir, &remote, &branch, oid)
}

/// Whether the row was closed: its PR reads merged on the forge and its merge commit is proven. ar-9348 was
/// promoted 3.5h after its PR merged, and a session started only to record it (ar-9574). Any other state, a read or
/// proof that fails, or a close the board refuses, leaves the row to promote, with a log line.
pub(super) fn closed(r: &Row, line: &str) -> bool {
    let Some(pr) = stranded_pr(line) else {
        return false;
    };
    let (project, key) = (&r.project, &r.key);
    let dir = sys::pr_dir(&pr, project);
    let jq = r#""\(.state) \(.mergeCommit.oid // "")""#;
    let info = sys::forge_pr(&["view", &pr, &dir, "state,mergeCommit", jq], false);
    let info = Some(info.out.trim()).filter(|t| info.ok() && !t.is_empty());
    let Some(info) = info else {
        sys::logline(&format!(
            "promote {project} {key}: its stranded PR {pr} could not be read, so it promotes"
        ));
        return false;
    };
    let (state, oid) = info.split_once(' ').unwrap_or((info, ""));
    if state != "MERGED" {
        return false;
    }
    let done = proven(&pr, &dir, oid).and_then(|()| {
        let proof = format!("pr:{pr} commit:{}", &oid[..oid.len().min(12)]);
        r.ptask(&["done", key, "--proof", &proof])
    });
    if let Err(why) = done {
        sys::logline(&format!("promote {project} {key}: its stranded PR {pr} reads merged, but its row did not close ({why}), so it promotes"));
        return false;
    }
    candidates_drop(project, &r.lane, key);
    sys::logline(&format!(
        "closed {project} {} row, its stranded PR already merged: {key} ({pr})",
        r.lane
    ));
    let flags = [
        ("--id", key.as_str()),
        ("--pr", &pr),
        ("--sha", oid),
        ("--by", sys::TOOL),
    ];
    let text = "row closed: stranded PR already merged";
    chain_event("land", "settled", project, text, &flags);
    // stderr, which every caller shows: a start drops promote's stdout, pull-after logs its stderr
    eprintln!("closed {project}: {key} (PR {pr} already merged, nothing to promote)");
    true
}
