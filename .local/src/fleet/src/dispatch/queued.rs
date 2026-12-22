//! `fleet-dispatch store pr-queued` < item: exit 0 while a GitHub PR of the item's `pr:` waits in its
//! base's merge queue, else 1 (merge_queue_parked, lib/adopt.sh). A Forgejo PR and a bare number are in
//! none; a read that fails is logged and reads as not queued, so the item's land try counts.

use super::sys::{is_repo_ref, logline, pr_dir, ref_forge};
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

fn waits(pr: &str, project: &str) -> bool {
    if ref_forge(pr, &pr_dir(pr, project))
        .0
        .is_some_and(|fj| !fj.is_empty())
    {
        return false;
    }
    in_queue(pr).unwrap_or_else(|why| {
        logline(&format!(
            "pr-queued: whether {pr} is in its merge queue could not be read ({why}), so its land try counts"
        ));
        false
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
}
