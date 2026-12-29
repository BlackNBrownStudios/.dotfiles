//! Whether a GitHub PR of an item's `pr:` waits in its base's merge queue, which merges it with no
//! session, so a lander started on it only waits out its landing (#6861 at position 73 of 102,
//! 2026-12-22, ar-11443). Two readers: `fleet-dispatch store pr-queued` < item exits 0 while one waits,
//! else 1 (merge_queue_parked, lib/adopt.sh), and the pick holds a lander item queued before its PR
//! entered the queue (`held`, gate `merge-queue`). A Forgejo PR, one whose forge cannot be read and a
//! bare number are in none. For pr-queued a GitHub read that fails reads as queued, so one bad answer
//! costs the item a pass, never a land try; for the pick it reads as not queued, so a forge outage never
//! holds every lander (its lander waits on the queue itself).

use super::snap::cached;
use super::sys::{forge_pr, is_repo_ref, logline, pr_dir};
use crate::dispatch::key_text;
use crate::dispatch::op::{item, verdict, Ops};
use crate::json::Value;
use crate::land::queue::in_queue;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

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

/// Whether the pick asks about the item: a queued lander (`pr_owner: land`) whose last landing met no
/// conflict (GitHub cannot merge that from the queue) and that carries no human answer (`fix_human:`),
/// which starts as asked.
fn lander(it: &Value) -> bool {
    key_text(it, "pr_owner") == "land"
        && key_text(it, "fix_human").is_empty()
        && !key_text(it, "land_tries").ends_with(" conflict")
}

/// The lander's first PR in its merge queue; a read that fails is logged and reads as not queued.
fn in_its_queue(it: &Value) -> Option<String> {
    let project = key_text(it, "project");
    refs(it).into_iter().find(|pr| {
        queued(pr, &project).unwrap_or_else(|why| {
            logline(&format!(
                "merge-queue gate: whether {pr} is in its merge queue could not be read ({why}), so its lander may start"
            ));
            false
        })
    })
}

/// The pick's `merge-queue` gate over one pass: slug -> the PR of each queued lander held for its
/// merge queue. Each lander's PR is asked once a pass, kept in the pass scratch dir under the landers it
/// asked about, since a pass reads the queue up to five times (runnable_read) and up to 24 landers have
/// queued at once (2026-12-28).
pub(super) fn held(scratch: &str, queued_items: &[Value]) -> HashMap<String, String> {
    let landers: Vec<&Value> = queued_items.iter().filter(|it| lander(it)).collect();
    if landers.is_empty() {
        return HashMap::new();
    }
    let mut h = DefaultHasher::new();
    for it in &landers {
        (key_text(it, "slug"), key_text(it, "pr")).hash(&mut h);
    }
    let (_, text) = cached(
        scratch,
        "merge-queue",
        Some(format!("{:x}", h.finish())),
        || {
            let rows: Vec<String> = landers
                .iter()
                .filter_map(|it| Some(format!("{}\t{}", key_text(it, "slug"), in_its_queue(it)?)))
                .collect();
            (0, rows.iter().map(|r| format!("{r}\n")).collect())
        },
    );
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(slug, pr)| (slug.to_string(), pr.to_string()))
        .collect()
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
        assert!(lander(
            &parse(r#"{"pr":"o/r#7","pr_owner":"land"}"#).unwrap()
        ));
        for free in [
            r#"{"pr":"o/r#7","pr_owner":"fix"}"#,
            r#"{"pr":"o/r#7","pr_owner":"land","land_tries":"1 abc conflict"}"#,
            r#"{"pr":"o/r#7","pr_owner":"land","fix_human":"abc land"}"#,
        ] {
            assert!(!lander(&parse(free).unwrap()), "{free}");
        }
        // A bare number names no repo, so no forge is read and nothing is held.
        let bare = [parse(r#"{"slug":"a","pr":"7","pr_owner":"land"}"#).unwrap()];
        assert!(held("", &bare).is_empty());
    }
}
