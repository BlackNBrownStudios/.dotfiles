//! forgejo_blocker: the open blocker a red Forgejo PR waits on, read from its item's `after:` and from the
//! gates of the board row the item (or the returned item a keeper `keeps:`) works. A fix-ci session on such
//! a PR finds nothing of its branch's to fix: .dotfiles-private#864 spent three tries and an ask on reds
//! that waited on unmerged public verbs (ar-12972). own_parked_pr (prreds.rs stack_held) and adopt-prs'
//! keepers (adopt.rs) both ask it. Forgejo PRs only: a GitHub PR is judged by its base's own reds.

use super::adopt::row_key;
use super::{key_text, sys};
use agent_core::forge::remote::url_repo;
use fleet_base::json::{self, Value};
use fleet_store::queue::board::{self, NOTES};
use fleet_store::queue::gatetag::Gate;

/// What PR `pr`, which `it` records or returned with, waits on while that is open: the word of `it`'s
/// `after:`, else the `#gate` of its row, else the kept item's. None on GitHub, for a `pr:` of several PRs,
/// when nothing it waits on is open, and when the board does not read, so the red gets its fix-ci try.
pub(super) fn forgejo_blocker(pr: &str, project: &str, it: &Value) -> Option<String> {
    if pr.is_empty() || pr.contains(' ') {
        return None;
    }
    let repo = sys::ref_forge(pr, &sys::pr_dir(pr, project)).0?;
    let own = Own {
        pr: format!("{}#{}", url_repo(&repo), sys::split_ref(pr).1),
        row: row_key(it),
    };
    let on = sys::queue_read(&["after-open", &key_text(it, "slug")]);
    if on.ok() {
        return Some(on.out);
    }
    row_blocker(it, &own).or_else(|| {
        let keeps = key_text(it, "keeps");
        let kept = (!keeps.is_empty()).then(|| sys::show(&keeps)).flatten()?;
        row_blocker(&kept, &own)
    })
}

/// The PR asked about, as `owner/repo#N`, and its item's row: a gate on either clears only once the PR is
/// fixed, so it is never what the fix waits for.
struct Own {
    pr: String,
    row: String,
}

impl Own {
    /// Whether the board tag `t` is a gate on other work: a row, a follow-up not filed yet, or another PR.
    /// A clock, a credential, an ask or a hold says nothing of why the PR is red.
    fn blocked_by(&self, t: &str) -> bool {
        if let Some(row) = t.strip_prefix("after/") {
            return row != self.row;
        }
        match Gate::parse(t) {
            Some(Gate::Pr(pr)) => !pr.eq_ignore_ascii_case(&self.pr),
            _ => t.starts_with("outbox/"),
        }
    }
}

/// The first of those gates still pending on the open board row `it` works, as `#<tag>`. A dead gate (its
/// row dropped) never clears, so it holds nothing.
fn row_blocker(it: &Value, own: &Own) -> Option<String> {
    let id = row_key(it);
    if id.is_empty() {
        return None;
    }
    let feed = board::read(NOTES, &key_text(it, "profile"), std::slice::from_ref(&id))?;
    let row = feed
        .rows
        .iter()
        .find(|r| r.open() && r.id.as_deref() == Some(id.as_str()))?;
    let tags = row.tags.iter().map(String::as_str);
    let gates: Vec<&str> = tags.filter(|t| own.blocked_by(t)).collect();
    if gates.is_empty() {
        return None;
    }
    let mut words = vec!["gate", "--json"];
    words.extend(gates);
    let read = sys::queue_read(&words);
    json::values(&read.out)
        .iter()
        .find(|g| g.at("state").as_str() == Some("pending"))
        .map(|g| format!("#{}", g.at("tag").text()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_an_unfiled_follow_up_and_another_pr_block_and_the_prs_own_gates_do_not() {
        let own = Own {
            pr: "o/game#12".into(),
            row: "gm-9".into(),
        };
        for t in [
            "after/gm-2",
            "outbox/fix-x",
            "pr/o/game/13",
            "pr/o/other/12",
        ] {
            assert!(own.blocked_by(t), "{t}");
        }
        // NEGATIVE CONTROLS: the PR's own gates, and tags that name no other work
        for t in [
            "after/gm-9",
            "pr/O/game/12",
            "ask/abc123/retry",
            "at/2026-12-31/0900",
            "hold/x",
            "size/m",
            "of/gm-1",
        ] {
            assert!(!own.blocked_by(t), "{t}");
        }
    }
}
