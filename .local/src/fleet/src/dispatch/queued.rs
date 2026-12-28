//! Whether a GitHub PR of an item's `pr:` waits in its base's merge queue, which merges it with no
//! session, so a lander started on it only waits out its landing (#6861 at position 73 of 102,
//! 2026-12-22, ar-11443). Two readers: `fleet-dispatch store pr-queued` < item exits 0 while one waits,
//! else 1 (merge_queue_parked, lib/adopt.sh), and the pick holds a lander item queued before its PR
//! entered the queue (`holds`, gate `merge-queue`). A Forgejo PR, one whose forge cannot be read and a
//! bare number are in none; a GitHub read that fails reads as queued, so one bad answer costs the item
//! a pass, never a land try.

use super::sys::{forge_pr, is_repo_ref, logline, pr_dir};
use crate::dispatch::key_text;
use crate::dispatch::op::{item, verdict, Ops};
use crate::json::Value;
use crate::land::queue::in_queue;

/// The refs of the item's `pr:` that name a repo.
fn refs(it: &Value) -> Vec<String> {
    let pr = key_text(it, "pr");
    let named = pr.split_whitespace().filter(|r| is_repo_ref(r));
    named.map(String::from).collect()
}

/// Whether the GitHub PR is queued: Ok(false) for a PR on no GitHub forge, Err with gh's words for a
/// read that failed.
fn queued(pr: &str, project: &str) -> Result<bool, String> {
    // As pr_fj (lib/core.sh): 0 is a Forgejo PR, 1 and 2 GitHub's, past 2 a forge it cannot read.
    if !matches!(
        forge_pr(&["ref-forge", pr, &pr_dir(pr, project)], false).code,
        1 | 2
    ) {
        return Ok(false);
    }
    in_queue(pr)
}

fn waits(pr: &str, project: &str) -> bool {
    queued(pr, project).unwrap_or_else(|why| {
        logline(&format!(
            "pr-queued: whether {pr} is in its merge queue could not be read ({why}), so its item waits a pass"
        ));
        true
    })
}

/// Why the pick holds a queued lander item (`pr_owner: land`): a PR its `pr:` names is in its merge
/// queue, or that read failed. None for any other item, one whose last landing met a conflict (GitHub
/// cannot merge that from the queue) and one that carries the human's answer (`fix_human:`), which
/// starts as asked.
pub(super) fn holds(it: &Value) -> Option<String> {
    let lander = key_text(it, "pr_owner") == "land"
        && key_text(it, "fix_human").is_empty()
        && !key_text(it, "land_tries").ends_with(" conflict");
    if !lander {
        return None;
    }
    let project = key_text(it, "project");
    refs(it).iter().find_map(|pr| match queued(pr, &project) {
        Ok(true) => Some(format!("PR {pr} is in its merge queue")),
        Ok(false) => None,
        Err(why) => Some(format!("PR {pr}'s merge queue could not be read: {why}")),
    })
}

pub(crate) const OPS: &Ops = &[("pr-queued", &[], 0, |c| {
    let it = item(c)?;
    let project = key_text(&it, "project");
    Ok(verdict(refs(&it).iter().any(|pr| waits(pr, &project))))
})];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    #[test]
    fn only_a_ref_that_names_its_repo_is_asked_about() {
        let of = |s: &str| refs(&parse(s).unwrap());
        assert_eq!(of(r#"{"pr":"o/r#5 o/q#6"}"#), ["o/r#5", "o/q#6"]);
        assert!(of(r#"{"pr":"5"}"#).is_empty());
        assert!(of("{}").is_empty());
    }

    #[test]
    fn only_a_lander_that_can_merge_from_the_queue_is_asked_about() {
        // Each reads no forge: a bare number names no repo, so a hold here would be a lander's read.
        for free in [
            r#"{"pr":"o/r#7","pr_owner":"fix"}"#,
            r#"{"pr":"o/r#7","pr_owner":"land","land_tries":"1 abc conflict"}"#,
            r#"{"pr":"o/r#7","pr_owner":"land","fix_human":"abc land"}"#,
            r#"{"pr":"7","pr_owner":"land"}"#,
        ] {
            assert_eq!(holds(&parse(free).unwrap()), None, "{free}");
        }
    }
}
