//! Which GitHub PRs are in their base's merge queue. GitHub merges a queued PR with no session, so a
//! lander started on one only waits out its landing (#6861 at position 73 of 102 on 2026-12-22,
//! ar-11443). A queue that cannot be read is never taken for one the PR is not in: the next pass asks
//! again. The reap asks through `merge-queue --pr OWNER/REPO#N` (merge_queue_parked, lib/adopt.sh),
//! and `runnable` holds a lander item queued before its PR entered the queue ([`Queues::holds`]).

use std::collections::HashMap;

use crate::json::Value;

use super::key_text;
use super::locks::words;
use super::op::{item, lines, Ops};
use super::sys::{is_repo_ref, pr_dir, ref_forge, split_ref};
use crate::call::{need, say};
use crate::land::queue::queued_prs;

/// The queued PRs of a ref's repo as `owner/repo#N`: none for a bare number or a Forgejo PR, which
/// are not asked, and gh's words when the queue could not be read.
fn queued(pr: &str, project: &str) -> Result<Vec<String>, String> {
    let on_forgejo = || {
        let fj = ref_forge(pr, &pr_dir(pr, project)).0;
        fj.is_some_and(|fj| !fj.is_empty())
    };
    if !is_repo_ref(pr) || on_forgejo() {
        return Ok(vec![]);
    }
    let repo = split_ref(pr).0;
    let prs = queued_prs(repo)?;
    Ok(prs.iter().map(|n| format!("{repo}#{n}")).collect())
}

/// Each repo's merge queue, read at most once.
#[derive(Default)]
pub(super) struct Queues(HashMap<String, Result<Vec<String>, String>>);

impl Queues {
    /// Why a queued lander item waits: a PR its `pr:` names is in its merge queue, or that could not
    /// be read. None for any other item, one whose last landing met a conflict (GitHub cannot merge
    /// that from the queue) and one that carries the human's answer (`fix_human:`).
    pub(super) fn holds(&mut self, it: &Value) -> Option<String> {
        if !lander(it) {
            return None;
        }
        words(it, "pr").iter().find_map(|pr| {
            let repo = split_ref(pr).0.to_string();
            let read = self
                .0
                .entry(repo)
                .or_insert_with(|| queued(pr, &key_text(it, "project")));
            match read {
                Ok(prs) => prs
                    .contains(pr)
                    .then(|| format!("PR {pr} is in its merge queue")),
                Err(why) => Some(format!("PR {pr}'s merge queue could not be read: {why}")),
            }
        })
    }
}

fn lander(it: &Value) -> bool {
    key_text(it, "pr_owner") == "land"
        && key_text(it, "fix_human").is_empty()
        && !key_text(it, "land_tries").ends_with(" conflict")
}

pub(crate) const OPS: &Ops = &[("merge-queue", &["--pr"], 0, |c| {
    match queued(need(c, "--pr")?, &key_text(&item(c)?, "project")) {
        Ok(prs) => lines(prs),
        Err(why) => {
            say(super::sys::TOOL, &why);
            Ok(1)
        }
    }
})];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn a_lander_waits_on_its_queued_or_unreadable_pr_and_no_other_item_does() {
        let mut q = Queues(HashMap::from([
            ("o/r".to_string(), Ok(vec!["o/r#7".to_string()])),
            ("o/x".to_string(), Err("HTTP 502".to_string())),
        ]));
        let mut why = |s: &str| q.holds(&json::parse(s).unwrap());
        assert_eq!(
            why(r#"{"pr":"o/r#8 o/r#7","pr_owner":"land","land_tries":"1 abc"}"#).as_deref(),
            Some("PR o/r#7 is in its merge queue")
        );
        assert_eq!(
            why(r#"{"pr":"o/x#7","pr_owner":"land"}"#).as_deref(),
            Some("PR o/x#7's merge queue could not be read: HTTP 502")
        );
        for free in [
            r#"{"pr":"o/r#8","pr_owner":"land"}"#,
            r#"{"pr":"o/r#7","pr_owner":"fix"}"#,
            r#"{"pr":"o/r#7","pr_owner":"land","land_tries":"1 abc conflict"}"#,
            r#"{"pr":"o/r#7","pr_owner":"land","fix_human":"abc land"}"#,
        ] {
            assert_eq!(why(free), None, "{free}");
        }
    }
}
