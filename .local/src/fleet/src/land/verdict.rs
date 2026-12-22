//! Which commits a second agent's verdict still holds on after the head moved: one rule for the validate gate, which
//! lands on it, and for fleet-sessions' close verdict (`sessions::proof`), which waits on it. REV is the head as the
//! checkout CLONE names it, BASE the ref it lands on and SHA the commit the verdict is on.

use agent_core::forge::remote::git;

/// REV adds to SHA outside BASE no commit but merges, so a verdict on SHA still reads its diff. The caller has checked
/// that SHA is an ancestor.
pub(crate) fn only_merges_added(clone: &str, rev: &str, base: &str, sha: &str) -> bool {
    let (not_sha, not_base) = (format!("^{sha}"), format!("^{base}"));
    let list = [
        "rev-list",
        "--count",
        "--no-merges",
        rev,
        &not_sha,
        &not_base,
    ];
    git(clone, &list).as_deref() == Some("0")
}

/// Every merge REV adds to SHA outside BASE is git's own merge of its two parents (the tree `git merge-tree
/// --write-tree` makes), so it carries no line of its own: no conflict resolution, no edit. A history it cannot read, or
/// an octopus merge, is not clean.
pub(crate) fn merges_are_clean(clone: &str, rev: &str, base: &str, sha: &str) -> bool {
    let (not_sha, not_base) = (format!("^{sha}"), format!("^{base}"));
    let list = [
        "rev-list",
        "--merges",
        "--parents",
        rev,
        &not_sha,
        &not_base,
    ];
    let own = |line: &str| {
        let ids: Vec<&str> = line.split_whitespace().collect();
        let [m, p1, p2] = ids[..] else {
            return false;
        };
        let made = git(clone, &["merge-tree", "--write-tree", p1, p2]);
        let made = made.as_deref().and_then(|t| t.lines().next());
        let tree = git(clone, &["rev-parse", &format!("{m}^{{tree}}")]);
        made.is_some() && made == tree.as_deref()
    };
    git(clone, &list).is_some_and(|out| out.lines().all(own))
}
