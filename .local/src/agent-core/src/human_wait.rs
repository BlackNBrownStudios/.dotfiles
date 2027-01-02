//! Whether a PR waits on the human, the one rule `fleet-bench prs` (pr-stranded, pr-blocked),
//! `fleet-sessions` and dispatch's human_merges_pr read: who merges an item's PR, which pending
//! approval ask holds it, and whether an agent still has it to land.

use crate::asks::{self, Ask, Scope};
use std::path::Path;

/// Whether a queue item's `tags` make its PR the human's to approve whatever its `pr_owner`: a
/// `legal-pr` or `auth-pr` item.
pub fn human_approves(tags: &str) -> bool {
    tags.split_whitespace()
        .any(|t| t == "legal-pr" || t == "auth-pr")
}

/// Whether the human merges an item's PR: stamped `pr_owner: human`, a PR held on the human's no
/// (`held_prs`, which a fix-ci restamp of pr_owner leaves), or an item they approve ([`human_approves`]).
pub fn human_merges(tags: &str, pr_owner: &str, held_prs: &str) -> bool {
    pr_owner == "human" || !held_prs.trim().is_empty() || human_approves(tags)
}

/// What is known of the PR of a review or running item.
pub struct Wait {
    /// A session works the item, so no merge ask need be filed yet.
    pub running: bool,
    /// [`human_merges`].
    pub human_merges: bool,
    /// Dispatch recorded the merge ask it filed (`merge_ask: <id> <head>`).
    pub merge_ask: bool,
    /// A pending approval ask holds it ([`Approvals::of_item`]).
    pub approval_ask: bool,
}

impl Wait {
    /// The PR waits on the human, not an agent. One in review that the human merges waits on them only
    /// once asked: with no ask recorded nobody was, so it is still stranded (ar-11823).
    pub fn on_human(&self) -> bool {
        self.approval_ask || self.human_merges && (self.running || self.merge_ask)
    }
}

/// The PR (`owner/repo#7`) a protected-file ask is for, read from the tail of the token that ends its
/// context (the fleet's ask/consent.rs writes it); None for any other ask.
pub fn consent_pr(a: &Ask) -> Option<&str> {
    let (_, t) = a.get("context").rsplit_once("(change ")?;
    let of = t.strip_suffix(')')?.get(12..)?.strip_prefix(" of ")?;
    (a.get("kind") == "approval").then_some(of)
}

/// A PR ref's repo and number, lowercased, with no forge host: a protected-file ask names a Forgejo PR
/// as `owner/repo#N` while its item records `host/owner/repo#N`.
fn bare_ref(r: &str) -> String {
    let r = r.to_ascii_lowercase();
    match r.split_once('/') {
        Some((_, rest)) if rest.contains('/') => rest.to_string(),
        _ => r,
    }
}

/// One pending approval ask: its id, the item it was posted for, the PR a protected-file ask is for.
struct Approval {
    id: String,
    task: String,
    pr: Option<String>,
}

/// The pending approval asks, parked or not. Only an approval counts: a question filed for an item says
/// nothing about who merges its PR.
pub struct Approvals(Vec<Approval>);

impl Approvals {
    /// Those under `root`, by path; none when it cannot be read, so their PRs read as an agent's.
    pub fn read(root: &Path) -> Approvals {
        let mut files = asks::files(root, Scope::All);
        files.sort();
        let asks = files.iter().filter_map(|f| {
            let a = Ask::read(f)?;
            (a.get("status") == "pending" && a.get("kind") == "approval").then(|| Approval {
                id: a.id_or(f).to_string(),
                task: a.get("task").to_string(),
                pr: consent_pr(&a).map(bare_ref),
            })
        });
        Approvals(asks.collect())
    }

    /// Whether any is a protected-file ask, which alone names a PR.
    pub fn names_a_pr(&self) -> bool {
        self.0.iter().any(|a| a.pr.is_some())
    }

    /// The protected-file ask the PR `of` waits on.
    pub fn of_pr(&self, of: &str) -> Option<&str> {
        let of = bare_ref(of);
        let hit = self.0.iter().find(|a| a.pr.as_ref() == Some(&of))?;
        Some(&hit.id)
    }

    /// The ask the PR of item `slug` waits on, `refs` being the PRs the item names: one for a PR of
    /// them, since the ask is the change's whichever item took the PR over (ar-12281). A review item
    /// also takes one posted for it by task (ar-11823); a running item does not, since an approval of
    /// anything else says nothing about why its green PR has not landed. An item in any other `state`
    /// has no lander to wait.
    pub fn of_item(&self, state: &str, slug: &str, refs: &[String]) -> Option<&str> {
        if !matches!(state, "review" | "running") {
            return None;
        }
        let refs: Vec<String> = refs.iter().map(|r| bare_ref(r)).collect();
        let hit = self.0.iter().find(|a| {
            (state == "review" && !slug.is_empty() && a.task == slug)
                || a.pr.as_ref().is_some_and(|p| refs.contains(p))
        })?;
        Some(&hit.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_legal_or_auth_pr_item_is_the_humans_to_approve() {
        for (tags, want) in [
            ("agent auth-pr", true),
            ("legal-pr", true),
            ("red legal-prose", false),
            ("", false),
        ] {
            assert_eq!(human_approves(tags), want, "{tags}");
        }
    }

    #[test]
    fn the_human_merges_a_stamped_held_or_tagged_pr_and_no_other() {
        assert!(human_merges("", "human", ""));
        assert!(human_merges("", "fix", "o/a#1"));
        assert!(human_merges("auth-pr", "fix", ""));
        // NEGATIVE CONTROL: an agent's PR, a blank hold on it
        assert!(!human_merges("tier3", "fix", " "));
    }

    #[test]
    fn a_pr_waits_on_the_human_once_asked_or_while_its_item_runs_to_their_merge() {
        let on = |running, human_merges, merge_ask, approval_ask| {
            Wait {
                running,
                human_merges,
                merge_ask,
                approval_ask,
            }
            .on_human()
        };
        assert!(on(false, false, false, true));
        assert!(on(true, false, false, true));
        assert!(on(false, true, true, false));
        assert!(on(true, true, false, false));
        // NEGATIVE CONTROLS: no ask at all, a merge the human was never asked for, and a merge ask on a
        // PR that is not theirs to merge
        assert!(!on(false, false, false, false));
        assert!(!on(true, false, false, false));
        assert!(!on(false, true, false, false));
        assert!(!on(false, false, true, false));
    }

    #[test]
    fn a_pending_approval_ask_holds_the_pr_it_names_or_the_review_item_it_was_posted_for() {
        let d = crate::scratch::Scratch::new("human-wait");
        let dir = d.0.join("p");
        std::fs::create_dir_all(&dir).unwrap();
        let ask = |id: &str, status: &str, kind: &str, task: &str, pr: &str| {
            let text = format!("id: {id}\nstatus: {status}\nkind: {kind}\ntask: {task}\ncontext: x (change 0123456789ab of {pr})\n");
            std::fs::write(dir.join(format!("{id}.md")), text).unwrap();
        };
        assert!(!Approvals::read(&d.0).names_a_pr());
        ask("HGfflO", "pending", "approval", "ar-12886", "o/p#884");
        ask("N0xMTG", "pending", "approval", "ar-12226", "Own/.dot#7521");
        ask("Rev123", "pending", "approval", "r2", "o/other#2");
        ask("Done12", "answered", "approval", "r3", "o/done#3");
        ask("Quest1", "pending", "question", "r4", "o/quest#4");
        let a = Approvals::read(&d.0);
        assert!(a.names_a_pr());
        let of = |state: &str, slug: &str, refs: &[&str]| {
            let refs: Vec<String> = refs.iter().map(|r| r.to_string()).collect();
            a.of_item(state, slug, &refs).map(str::to_owned)
        };
        let id = |s: &str| Some(s.to_string());
        // by the PR it is for, a host or case apart, whichever item holds it (ar-12281)
        assert_eq!(of("running", "x", &["forge.e/o/p#884"]), id("HGfflO"));
        assert_eq!(of("running", "ar-12918", &["own/.dot#7521"]), id("N0xMTG"));
        assert_eq!(of("running", "c", &["o/a#9", "o/p#884"]), id("HGfflO"));
        assert_eq!(a.of_pr("OWN/.dot#7521"), Some("N0xMTG"));
        // by task for a review item (ar-11823)
        assert_eq!(of("review", "r2", &["o/a#4"]), id("Rev123"));
        // NEGATIVE CONTROLS: a running item's ask about another PR, a queued item, #75 is not #7521,
        // an answered ask, a question
        assert_eq!(of("running", "r2", &["o/a#4"]), None);
        assert_eq!(of("queued", "q", &["own/.dot#7521"]), None);
        assert_eq!(of("review", "r", &["own/.dot#75"]), None);
        assert_eq!(a.of_pr("own/.dot#75"), None);
        assert_eq!(of("review", "r3", &["o/done#3"]), None);
        assert_eq!(of("review", "r4", &["o/quest#4"]), None);
    }
}
