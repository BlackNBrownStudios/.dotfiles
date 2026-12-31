//! Where a GitHub PR of an item's `pr:` stands with its base's merge queue, which merges it with no session, so a lander
//! started on it has nothing to do (#6861 at position 73 of 102, 2026-12-22, ar-11443). Two readers: `standing`, for
//! own_parked_pr (parked.rs), and the pick, which holds a lander item queued before its PR entered the queue (`held`,
//! gate `merge-queue`). A Forgejo PR, one whose forge cannot be read and a bare number are in none. A GitHub read that
//! fails is None for `standing`, so one bad answer costs the item a pass, never a try; for the pick it reads as not
//! queued, so a forge outage never holds every lander.

use super::snap::cached;
use super::sys::{forge_pr, is_repo_ref, logline, pr_dir};
use crate::dispatch::key_text;
use crate::land::queue::headred::{self, Standing};
use crate::land::queue::in_queue;
use fleet_base::json::Value;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

/// The refs of the item's `pr:` that name a repo.
fn refs(it: &Value) -> Vec<String> {
    let pr = key_text(it, "pr");
    let named = pr.split_whitespace().filter(|r| is_repo_ref(r));
    named.map(String::from).collect()
}

/// Whether the PR is on GitHub: as pr_fj (lib/core.sh), 0 is a Forgejo PR, 1 and 2 GitHub's, past 2 a forge it cannot
/// read.
fn on_github(pr: &str, project: &str) -> bool {
    let read = forge_pr(&["ref-forge", pr, &pr_dir(pr, project)], false);
    matches!(read.code, 1 | 2)
}

/// Whether the GitHub PR is queued: Ok(false) for a PR on no GitHub forge, Err with gh's words for a
/// read that failed.
fn queued(pr: &str, project: &str) -> Result<bool, String> {
    if on_github(pr, project) {
        in_queue(pr)
    } else {
        Ok(false)
    }
}

/// Where the first GitHub PR of the item's `pr:` that is not free to land stands with its merge queue at HEAD, else Free;
/// None for a read that failed, logged. A removal by agent-land itself (`dequeued: <head>`) is no person's hold.
pub(super) fn standing(it: &Value, head: &str) -> Option<Standing> {
    let project = key_text(it, "project");
    for pr in refs(it).iter().filter(|pr| on_github(pr, &project)) {
        match headred::standing(pr, head) {
            Ok(Standing::Free) => {}
            Ok(Standing::ByHand(_)) if key_text(it, "dequeued") == head => {}
            Ok(at) => return Some(at),
            Err(why) => {
                logline(&format!(
                    "merge queue: whether {pr} is in its merge queue could not be read ({why}), so its item waits a pass"
                ));
                return None;
            }
        }
    }
    Some(Standing::Free)
}

/// Whether the pick asks about the item: a queued lander (`pr_owner: land`) whose last landing met no
/// conflict (GitHub cannot merge that from the queue) and that carries no human answer (`fix_human:`),
/// which starts as asked. One with `hold:` or a job is never picked (locks::split), so it is not asked.
fn lander(it: &Value) -> bool {
    *it.at("hold") == Value::Null
        && it.at("mode").as_str() != Some("job")
        && key_text(it, "pr_owner") == "land"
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

/// The scratch key of one set of landers: a kick runs several rounds in one scratch dir, so a lander
/// adopted in a later round changes the key and is asked, never missed by an earlier round's read.
fn landers_key(landers: &[&Value]) -> String {
    let mut slugs: Vec<String> = landers.iter().map(|it| key_text(it, "slug")).collect();
    slugs.sort();
    let mut h = DefaultHasher::new();
    slugs.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// The pick's `merge-queue` gate: slug -> the PR of each queued lander held for its merge queue. Each
/// lander's PR is asked once per set of landers and kept in the command's scratch dir, since a pass reads
/// the queue up to five times (runnable_read) and up to 24 landers have queued at once (2026-12-28). A
/// PR that leaves its queue while the set holds stays held until the set or the scratch dir changes.
pub(super) fn held(scratch: &str, queued_items: &[Value]) -> HashMap<String, String> {
    let landers: Vec<&Value> = queued_items.iter().filter(|it| lander(it)).collect();
    if landers.is_empty() {
        return HashMap::new();
    }
    let (_, text) = cached(scratch, "merge-queue", Some(landers_key(&landers)), || {
        let rows: Vec<String> = landers
            .iter()
            .filter_map(|it| Some(format!("{}\t{}", key_text(it, "slug"), in_its_queue(it)?)))
            .collect();
        (0, rows.iter().map(|r| format!("{r}\n")).collect())
    });
    text.lines()
        .filter_map(|l| l.split_once('\t'))
        .map(|(slug, pr)| (slug.to_string(), pr.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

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
            r#"{"pr":"o/r#7","pr_owner":"land","hold":"tag"}"#,
            r#"{"pr":"o/r#7","pr_owner":"land","mode":"job"}"#,
        ] {
            assert!(!lander(&parse(free).unwrap()), "{free}");
        }
        // A bare number names no repo, so no forge is read and nothing is held.
        let bare = [parse(r#"{"slug":"a","pr":"7","pr_owner":"land"}"#).unwrap()];
        assert!(held("", &bare).is_empty());
    }

    #[test]
    fn a_lander_adopted_in_a_later_round_is_asked_afresh() {
        let dir = std::env::temp_dir().join(format!("queued-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let scratch = dir.to_str().unwrap();
        let a = parse(r#"{"slug":"a","pr":"7","pr_owner":"land"}"#).unwrap();
        let b = parse(r#"{"slug":"b","pr":"8","pr_owner":"land"}"#).unwrap();
        // The first round's read, as the cache holds it.
        let first = dir.join(format!("merge-queue.{}", landers_key(&[&a])));
        std::fs::write(&first, "a\to/r#7\n").unwrap();
        assert_eq!(held(scratch, std::slice::from_ref(&a))["a"], "o/r#7");
        // A later round with a new lander reads again instead of the first round's map (bare refs: no forge).
        assert!(held(scratch, &[a, b]).is_empty());
        assert!(!first.exists(), "the older key's copy is dropped");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
