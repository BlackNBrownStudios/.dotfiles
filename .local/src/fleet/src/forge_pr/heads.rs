//! The head each of some PRs is at now, read from its forge: a yes to a PR is recorded with the head it had when the
//! human was asked (ask/earlier.rs), by an ask as it is posted and by a plan's approval.

use super::{call, pr_dir, Sys};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long a post or a plan's approval waits for the forge to say which heads its PRs are at. Past it the yes names
/// no head and the merge gate asks: nothing fails or is refused.
const HEADS_WAIT: Duration = Duration::from_secs(20); // mechanism: with the chain add's 65 s and its report's 30 s, under the plan-approved hook's 120 s

/// A whole commit sha, which git reads as that commit and nothing else.
pub fn full_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && agent_core::forge::is_sha(s)
}

/// Each PR as a yes to it is recorded, `<pr>@<head>`: the head its forge reads now, or the PR alone when that did not
/// read within HEADS_WAIT, which is no yes to any content.
pub fn at_heads(prs: &[String], project: &str) -> Vec<String> {
    let (tx, rx) = mpsc::channel();
    for (i, pr) in prs.iter().enumerate() {
        let (tx, pr, project) = (tx.clone(), pr.clone(), project.to_string());
        std::thread::spawn(move || tx.send((i, live_head(&pr, &project))));
    }
    drop(tx);
    let mut out = prs.to_vec();
    let end = Instant::now() + HEADS_WAIT;
    while let Ok((i, head)) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        if let Some(head) = head {
            out[i] = format!("{}@{head}", prs[i]);
        }
    }
    out
}

fn live_head(pr: &str, project: &str) -> Option<String> {
    let sys = Sys::over(crate::map_path());
    let dir = pr_dir(&sys, pr, project);
    let view = call(&["view", pr, &dir, "headRefOid", ".headRefOid"], &sys);
    let head = view.out.trim().to_string();
    (view.ok() && full_sha(&head)).then_some(head)
}
