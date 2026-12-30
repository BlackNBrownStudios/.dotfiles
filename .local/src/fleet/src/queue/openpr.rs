//! agent-queue set's `open_pr="+<ref> -<ref>"`: an edit of the item's open PR list, applied under the queue lock so two
//! landings on one item's two PRs never drop each other's (ar-11430). Any other open_pr= replaces the list.

use super::admit;
use super::setlink::ref_id;

/// An open_pr= of `+<ref>` and `-<ref>` words edits the item's list where any other replaces it: the refs it
/// adds and those it drops. None for a plain list; a mix of the two is refused.
type PrEdit = (Vec<String>, Vec<String>);
fn pr_edit(v: &str) -> Result<Option<PrEdit>, String> {
    let (mut adds, mut drops, mut plain) = (Vec::new(), Vec::new(), false);
    for w in v.split_whitespace() {
        match (w.strip_prefix('+'), w.strip_prefix('-')) {
            (Some(r), _) => adds.extend(admit::pr_list(r)),
            (_, Some(r)) => drops.extend(admit::pr_list(r)),
            _ => plain = true,
        }
    }
    match (adds.is_empty() && drops.is_empty(), plain) {
        (true, _) => Ok(None),
        (_, true) => Err(format!("open_pr={v}: mixes +<ref> or -<ref>, which edit the list, with a plain ref, which replaces it")),
        _ => Ok(Some((adds, drops))),
    }
}

/// The refs an open_pr= names as the item's: those an edit adds, or the whole list.
pub(super) fn open_pr_named(v: &str) -> Result<Vec<String>, String> {
    Ok(pr_edit(v)?.map_or_else(|| admit::pr_list(v), |(adds, _)| adds))
}

/// The item's open_pr: after an open_pr= (`v`): an edit puts the refs it adds first, since a reader of one ref takes
/// the first, and keeps `old`'s others less those it drops. Applied under the lock, so two landings on one item's two
/// PRs never drop each other's (ar-11430).
pub(super) fn open_pr_list(v: &str, old: &str) -> Vec<String> {
    let Ok(Some((adds, drops))) = pr_edit(v) else {
        return admit::pr_list(v);
    };
    let mut out: Vec<String> = Vec::new();
    for r in adds.into_iter().chain(admit::pr_list(old)) {
        let i = ref_id(&r);
        if !drops.iter().chain(&out).any(|o| ref_id(o) == i) {
            out.push(r);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_pr_edit_keeps_the_items_other_prs_and_a_plain_list_replaces_them() {
        let list = |v: &str, old: &str| open_pr_list(v, old).join(" ");
        assert_eq!(list("+o/r#42", "o/r#42 o/p#9"), "o/r#42 o/p#9");
        assert_eq!(list("+o/r#42", "o/p#9"), "o/r#42 o/p#9");
        assert_eq!(list("+o/r#42 -o/p#9", "o/p#9 o/q#1"), "o/r#42 o/q#1");
        assert_eq!(list("-o/r#42", "o/r#42"), "");
        // A partial landing of the first of two PRs keeps the second (ar-11487).
        assert_eq!(list("-o/r#42", "o/r#42 o/r#9"), "o/r#9");
        assert_eq!(list("-o/r#42 +o/r#9", "o/r#42 o/r#9"), "o/r#9");
        // One repo under the owner it had before a rename.
        assert_eq!(list("+new/r#42", "old/R#42 o/p#9"), "new/r#42 o/p#9");
        assert_eq!(list("o/r#42", "o/p#9"), "o/r#42");
        assert_eq!(list("", "o/p#9"), "");
        assert_eq!(open_pr_named("+o/r#42 -o/p#9").unwrap(), ["o/r#42"]);
        assert!(pr_edit("+o/r#42 o/p#9").is_err());
    }
}
