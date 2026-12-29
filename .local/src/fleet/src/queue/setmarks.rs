//! A session's `set` of from= or tags= on a live item (ar-11254), split from setlink.

use super::addops::die;
use super::hold;
use super::setlink::{key, val};
use super::setverbs::who;

/// Why a session's set of from= or tags= on a live item is refused (ar-11254), or None. It would take the
/// human's mark off (from: human, or a requested tag), which the cancel and failed-close guards hold on, or add
/// `validate`, whose items pr_guard skips: either way a later close passes them. The item's own session too,
/// as its own drop is held the same.
pub(super) fn mark_refusal(slug: &str, from: &str, tags: &str, kvs: &[String]) -> Option<String> {
    let last = |k: &str| kvs.iter().rev().find(|kv| key(kv) == k).map(|kv| val(kv));
    let new_from = last("from").unwrap_or(from);
    let new_tags = last("tags").unwrap_or(tags);
    if hold::human_work(from, tags) && !hold::human_work(new_from, new_tags) {
        return Some(format!(
            "{slug} is work the human asked for: a session or script does not take that off (from: human, or the \
             requested tag), so keep it in the from= or tags= you set; to close the item, ask the human (agent-ask \
             post --options 'drop|keep', then agent-queue drop {slug} --ask <id> --why <why>)"
        ));
    }
    let validates = |t: &str| t.split_whitespace().any(|w| w == "validate");
    (validates(new_tags) && !validates(tags)).then(|| {
        format!(
            "{slug}: a session or script does not add the validate tag to a live item: a validate item owns no PR, \
             so a close would strand one; file the review as its own validate item, queued behind {slug} \
             (tags=validate, after={slug})"
        )
    })
}

/// mark_refusal over the item's header, for a session or script.
pub(super) fn marks_check(slug: &str, f: &str, kvs: &[String]) -> Result<(), i32> {
    if who().is_empty() {
        return Ok(());
    }
    let (from, tags) = (hold::head(f, "from"), hold::head(f, "tags"));
    // gate: aq-cancel-guard
    mark_refusal(slug, &from, &tags, kvs).map_or(Ok(()), |why| Err(die(why)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn a_set_takes_no_human_mark_off_and_adds_no_validate() {
        let refused = |from: &str, tags: &str, set: &str| {
            mark_refusal("s", from, tags, &words(set)).is_some()
        };
        assert!(refused("human", "", "from="));
        assert!(refused("human", "", "from=shepherd"));
        assert!(refused("board:p:p-1", "requested", "tags="));
        assert!(
            refused("human", "", "from=human from=shepherd"),
            "the last wins"
        );
        // Negative controls: the other mark still holds, or there was none.
        assert!(!refused("human", "", "tags=sprint from=human"));
        assert!(!refused("human", "requested", "tags="));
        assert!(!refused("human", "requested", "from=shepherd"));
        assert!(!refused("shepherd", "sprint", "from= tags="));
        assert!(refused("shepherd", "", "tags=validate"));
        assert!(refused("shepherd", "", "open_pr=o/r#1 tags=validate"));
        assert!(!refused("shepherd", "validate", "tags=validate"));
    }
}
