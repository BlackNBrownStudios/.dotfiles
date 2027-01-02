//! The head and the base each of some PRs has now, read from its forge: a yes to a PR is recorded with those it had when
//! the human was asked (ask/earlier.rs), as an ask is posted (ask/post.rs) or a plan is shown (plans/merges.rs).

use super::{call, pr_dir, Sys};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long a post or a plan about to be shown waits for the forge to say where its PRs are. Past it the yes names
/// no head and the merge gate asks: nothing fails or is refused.
const HEADS_WAIT: Duration = Duration::from_secs(20); // mechanism: a third of the 60 s a hook with no timeout of its own gets

/// A whole commit sha, which git reads as that commit and nothing else.
fn full_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && agent_core::forge::is_sha(s)
}

/// A PR as a yes to it is recorded, `<owner>/<repo>#<N>@<head>:<base branch>`. The base is part of it: a PR moved to
/// another base merges other lines at the same head.
#[derive(Debug, PartialEq, Clone, Copy)]
pub struct At<'a> {
    pub pr: &'a str,
    pub head: &'a str,
    pub base: &'a str,
}

impl At<'_> {
    /// None for a record that names no whole head or no base.
    pub fn read(record: &str) -> Option<At<'_>> {
        let (pr, at) = record.split_once('@')?;
        let (head, base) = at.split_once(':')?;
        (full_sha(head) && !base.is_empty()).then_some(At { pr, head, base })
    }
}

/// Each PR as a yes to it is recorded (`At`), as its forge reads it now, or the PR alone when that did not read within
/// HEADS_WAIT, which is no yes to any content.
pub fn at_heads(prs: &[String], project: &str) -> Vec<String> {
    let (tx, rx) = mpsc::channel();
    for (i, pr) in prs.iter().enumerate() {
        let (tx, pr, project) = (tx.clone(), pr.clone(), project.to_string());
        std::thread::spawn(move || tx.send((i, live(&pr, &project))));
    }
    drop(tx);
    let mut out = prs.to_vec();
    let end = Instant::now() + HEADS_WAIT;
    while let Ok((i, at)) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
        if let Some(at) = at {
            out[i] = at;
        }
    }
    out
}

fn live(pr: &str, project: &str) -> Option<String> {
    let sys = Sys::over(crate::map_path());
    let dir = pr_dir(&sys, pr, project);
    let (fields, q) = (
        "headRefOid,baseRefName",
        ".headRefOid + \":\" + .baseRefName",
    );
    let view = call(&["view", pr, &dir, fields, q], &sys);
    let at = format!("{pr}@{}", view.out.trim());
    (view.ok() && At::read(&at).is_some()).then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_only_with_a_whole_head_and_a_base() {
        let sha = "a".repeat(40);
        let at = format!("o/r#7@{sha}:rel/1@x");
        let want = At {
            pr: "o/r#7",
            head: &sha,
            base: "rel/1@x",
        };
        assert_eq!(At::read(&at), Some(want));
        for odd in [
            "o/r#7".to_string(),
            format!("o/r#7@{sha}"),
            format!("o/r#7@{sha}:"),
            "o/r#7@aaaaaaa:main".into(),
            "o/r#7@--output=x:main".into(),
        ] {
            assert_eq!(At::read(&odd), None, "{odd}");
        }
    }
}
