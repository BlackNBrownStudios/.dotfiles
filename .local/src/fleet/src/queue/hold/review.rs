//! How a validate item holds what waits after it: a review stacks on the PR it reviews (review_stack), and an
//! `after:` on a review releases once that PR merged, not on the review's close (unmerged_review, ar-11105).

use super::{has_word, head, Eval};
use crate::queue::admit::pr_list;
use crate::queue::{owners, store};
use std::path::Path;

impl Eval<'_> {
    /// The add under way works these PRs (its --pr, and those its headline lands), so a review of one never holds it (unmerged_review).
    pub fn owning(mut self, prs: &str) -> Self {
        self.own_prs = prs.to_string();
        self
    }

    /// unmerged_review: when `slug` is a validate item, the PR it reviews and that PR's state, unless it
    /// merged. A review closes ok on either verdict, so its close alone lets nothing after it start: a fail
    /// leaves the PR open (ar-11105). None when `own` or `owning` lists the PR: its own work never waits on
    /// its own merge.
    pub(crate) fn unmerged_review(&mut self, slug: &str, own: &str) -> Option<(String, String)> {
        let r = self.memo(&format!("review:{slug}"), |e| {
            let live = e.active_of(slug).pop();
            live.or_else(|| e.done_of(slug))
                .map(|f| store::reviewed_pr(&f))
                .unwrap_or_default()
        });
        let listed = |prs: &str| pr_list(prs).iter().any(|o| o.eq_ignore_ascii_case(&r));
        if r.is_empty() || listed(own) || listed(&self.own_prs) {
            return None;
        }
        let st = self.memo(&format!("pr:{r}"), |e| e.pr_state(&r));
        (st != "MERGED").then_some((r, st))
    }

    /// The first `after:` slug of the item at `file` that is a review closed ok whose PR closed unmerged, and
    /// that PR: the hold after_hold calls dead.
    pub(crate) fn dead_review(&mut self, file: &Path) -> Option<(String, String)> {
        let own = owners::own_refs(file);
        let after = store::field(file, "after");
        after.split_whitespace().find_map(|s| {
            if self.after_status(s) != "ok" {
                return None;
            }
            let (r, st) = self.unmerged_review(s, &own)?;
            (st == "CLOSED").then(|| (s.to_string(), r))
        })
    }

    pub(super) fn pr_open(&mut self, r: &str) -> bool {
        self.memo(&format!("pr:{r}"), |e| e.pr_state(r)) == "OPEN"
    }

    /// review_stack: `<author>=<PR>` when a validate item's review_pr: is open and its one after:
    /// slug, its author, is live or closed ok (ar-7583).
    pub(super) fn review_stack(&mut self, dep: &str, tags: &str, after: &str) -> String {
        let a: Vec<&str> = after.split_whitespace().collect();
        if dep.is_empty() || !has_word(tags, "validate") || a.len() != 1 {
            return String::new();
        }
        let r = head(dep, "review_pr");
        if r.is_empty() || !matches!(self.after_status(a[0]).as_str(), "ok" | "") {
            return String::new();
        }
        if self.pr_open(&r) {
            format!("{}={r}", a[0])
        } else {
            String::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{item, world};
    use super::super::{Eval, Hold};
    use fleet_base::test_util::{write, Scratch};

    // ar-11105: a failed review closes its validate item ok with the PR still open.
    #[test]
    fn an_after_on_a_review_releases_only_once_the_reviewed_pr_merged() {
        let s = Scratch::new("hold-review");
        let w = world(&s);
        let review = |slug: &str, head: &str| {
            write(
                &w.dir.join(format!("done/2026-12-01/1-1-{slug}.md")),
                &format!("slug: {slug}\nstatus: ok\nverdict: fail\n{head}finished: 2026-12-01T00:00:00Z\n---\n"),
            );
        };
        review("v7", "tags: validate\nreview_pr: o/r#7\n");
        review("v8", "tags: validate\nreview_pr: o/r#8\n");
        review("v0", "tags: validate\n");
        review("plain", "review_pr: o/r#7\n");
        write(&w.pr_cache.join("o_r_8"), "CLOSED\n");
        item(&w, "running", "a", "");
        let land = item(&w, "queued", "x", "title: land o/s#1 once o/r#7 merges\n");
        let own = item(&w, "queued", "y", "open_pr: O/r#7\n");
        let mut e = Eval::new(&w);
        let h = e.hold("v7", "", &land, "", false);
        assert_eq!(
            (h.why.as_str(), h.dead),
            ("pr:o/r#7 not merged, which v7 reviewed", false)
        );
        // A hand start (dep alone) and an add (neither) wait the same; a live slug is named first.
        assert!(!e.hold("v7", "", "", &land, false).why.is_empty());
        assert!(!e.hold("v7", "", "", "", false).why.is_empty());
        assert_eq!(e.hold("v7 a", "", &land, "", false).why, "after a");
        let dead = e.hold("v8", "", &land, "", false);
        assert!(dead.dead && dead.why.contains("o/r#8"), "{}", dead.why);
        // The PR's own worker, a review with no PR recorded and an item that is no review never wait on it.
        assert_eq!(e.hold("v7", "", &own, "", false), Hold::default());
        let lands = item(&w, "queued", "z", "title: land o/r#7 once reviewed\n");
        assert_eq!(e.hold("v7", "", &lands, "", false), Hold::default());
        let mut add = Eval::new(&w).owning("https://github.com/o/r/pull/7");
        assert_eq!(add.hold("v7", "", "", "", false), Hold::default());
        assert_eq!(e.hold("v0 plain", "", &land, "", false), Hold::default());
        // The merge releases it.
        write(&w.pr_cache.join("o_r_7"), "MERGED\n");
        let mut e = Eval::new(&w);
        assert_eq!(e.hold("v7", "", &land, "", false), Hold::default());
    }
}
