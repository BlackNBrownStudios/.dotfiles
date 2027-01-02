//! The run that built a PR another run lands. A run that stops at an open PR (a headless tier-3 run, a trainee)
//! is filed unrated when its green PR goes back to the queue for a lander (cause land), and that requeue drops its
//! `lane_run:`. `built_run: <run> <pr>...` keeps it until the close, the one point that knows the PR landed with no
//! redo in between, which rates it ok (ar-13463). Without it such a run could only lose: a red PR files it redo.

use super::moveverbs::Ends;
use super::store;
use crate::store::set::{pair, Pair};
use std::path::Path;

pub(super) const KEY: &str = "built_run";

/// What `built_run:` reads after a requeue of class `class`, `was` its value now; empty drops it. A land requeue
/// names the run and its PR, and a later land of the same PR keeps the first: the run between was its lander. A
/// requeue rated against its run (fix-ci, conflict, reject) means the PR needed a redo, so it lands for no earlier
/// run; an unrated one (a lander's lost host, a limit) says nothing about the diff and keeps it. A late-conflict
/// one names no builder: a PR in conflict runs no checks, so nothing showed its diff green.
fn after_requeue(ends: &Ends, was: &str, run: &str, pr: &str, class: &str, end: &str) -> String {
    if !ends.unrated_end(end) && !ends.unrated_cause(class) {
        return String::new();
    }
    let same = was.split_once(' ').is_some_and(|(_, built)| built == pr);
    if class != "land" || same {
        return was.to_string();
    }
    if run.is_empty() || pr.is_empty() {
        return String::new();
    }
    format!("{run} {pr}")
}

/// A requeue's write of `built_run:`, from the item as it stands: the pair to set, or None to drop the header.
pub(super) fn requeue_pair(ends: &Ends, f: &Path, class: &str, end: &str) -> Option<Pair> {
    let field = |k: &str| store::field(f, k);
    let v = after_requeue(
        ends,
        &field(KEY),
        &field("lane_run"),
        &field("pr"),
        class,
        end,
    );
    (!v.is_empty()).then(|| pair(KEY, &v))
}

/// The run a done ok close rates ok beside its own `run`: the builder, when every PR it built is among the PRs the
/// item landed (`pr`). None for an end that rates nothing (landed_by_other) and for a PR that was replaced.
pub(super) fn landed<'a>(
    ends: &Ends,
    built: &'a str,
    run: &str,
    pr: &str,
    status: &str,
    end: &str,
) -> Option<&'a str> {
    let (id, prs) = built.split_once(' ')?;
    let all = prs
        .split_whitespace()
        .all(|b| pr.split_whitespace().any(|p| p == b));
    (status == "ok" && !ends.unrated_end(end) && id != run && all).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ends() -> Ends {
        Ends::parse(include_str!("../../../../lib/end-reasons.conf"))
    }

    #[test]
    fn a_land_requeue_names_the_builder_and_a_redo_drops_it() {
        let e = ends();
        let of =
            |was: &str, class: &str, end: &str| after_requeue(&e, was, "r2", "o/r#1", class, end);
        assert_eq!(of("", "land", ""), "r2 o/r#1");
        // the lander stopped short and its PR is still green: the first run built it
        assert_eq!(of("r1 o/r#1", "land", ""), "r1 o/r#1");
        // another PR took its place, so its builder is the run that opened that one
        assert_eq!(of("r1 o/r#9", "land", ""), "r2 o/r#1");
        for redo in ["fix-ci", "conflict", "reject", "hand", "unclassed"] {
            assert_eq!(of("r1 o/r#1", redo, ""), "", "{redo}");
        }
        for unrated in ["lost", "deferred", "blocked", "late-conflict"] {
            assert_eq!(of("r1 o/r#1", unrated, ""), "r1 o/r#1", "{unrated}");
            assert_eq!(of("", unrated, ""), "", "{unrated}");
        }
        assert_eq!(of("r1 o/r#1", "limit", "limit"), "r1 o/r#1");
        // no run logged, or no PR: nothing to rate at the close
        assert_eq!(after_requeue(&e, "", "", "o/r#1", "land", ""), "");
        assert_eq!(after_requeue(&e, "", "r1", "", "land", ""), "");
    }

    #[test]
    fn a_close_ok_rates_the_builder_of_the_pr_it_landed() {
        let e = ends();
        let of = |built: &'static str, pr: &str, status: &str, end: &str| {
            landed(&e, built, "r2", pr, status, end)
        };
        assert_eq!(of("r1 o/r#1", "o/r#1", "ok", ""), Some("r1"));
        assert_eq!(of("r1 o/r#1", "o/r#1 o/p#2", "ok", ""), Some("r1"));
        // the PR it built was replaced, or one of its two did not land
        assert_eq!(of("r1 o/r#1", "o/r#3", "ok", ""), None);
        assert_eq!(of("r1 o/r#1 o/p#2", "o/r#1", "ok", ""), None);
        // nothing landed for it, or the close rates its own run already
        assert_eq!(of("r1 o/r#1", "o/r#1", "failed", ""), None);
        assert_eq!(of("r1 o/r#1", "o/r#1", "cancelled", ""), None);
        assert_eq!(of("r1 o/r#1", "o/r#1", "ok", "landed_by_other"), None);
        assert_eq!(of("r2 o/r#1", "o/r#1", "ok", ""), None);
        assert_eq!(of("", "o/r#1", "ok", ""), None);
    }
}
