//! The PR reads over the files a pass writes beside its PR cache (`<key>.mq`): whether a PR waits
//! in GitHub's merge queue. `prs_store::fill` writes the files; these only read them, so a missing
//! file is "the store could not say".

pub(super) use crate::ancestry::is_ancestor;

fn lines_of(key: &str, ext: &str) -> Option<Vec<String>> {
    if key.is_empty() {
        return None;
    }
    let text = std::fs::read_to_string(format!("{key}.{ext}")).ok()?;
    Some(text.lines().map(str::to_string).collect())
}

/// The PR store row (of `rows`: `branch number state ci head red` each, newest first) of the PR
/// numbered in `own` (proof::own_prs) whose head is `head` or holds it, an open one before a
/// finished one, else of the first PR whose head is `head`, whatever its branch: a slot branch is
/// reused and its work can go out on another branch (pr_of_head). A head this clone lacks holds
/// nothing. An owned PR that only holds `head` (its head is a descendant) counts only when it heads a
/// branch in `tracked`, the one the worktree tracks: a session that left a shared branch still owns its
/// PR by transcript, and that PR is the shared branch's owner's, not work left here (ar-12712).
pub fn head_row(
    rows: &[String],
    dir: &str,
    head: &str,
    own: &[String],
    tracked: &[&str],
) -> Option<String> {
    let cells = |l: &str| -> Vec<String> { l.split('\t').map(str::to_string).collect() };
    let owned: Vec<(&String, Vec<String>)> = rows
        .iter()
        .map(|l| (l, cells(l)))
        .filter(|(_, c)| c.get(1).is_some_and(|n| own.contains(n)))
        .collect();
    for open in [true, false] {
        for (l, c) in &owned {
            let o = c.get(4).map_or("", String::as_str);
            if open == (c.get(2).map(String::as_str) == Some("OPEN"))
                && !o.is_empty()
                && (o == head || (tracked.contains(&c[0].as_str()) && is_ancestor(dir, head, o)))
            {
                return Some((*l).clone());
            }
        }
    }
    rows.iter()
        .find(|l| cells(l).get(4).map(String::as_str) == Some(head))
        .cloned()
}

/// `pr` is a line of `<key>.<ext>`.
fn listed(key: &str, ext: &str, pr: &str) -> bool {
    lines_of(key, ext).is_some_and(|l| l.iter().any(|n| n == pr))
}

/// PR `pr` sat in GitHub's merge queue at the store's last sync.
pub fn merge_queued(key: &str, pr: &str) -> bool {
    listed(key, "mq", pr)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};
    use std::process::Command;

    fn key(s: &Scratch) -> String {
        s.0.join("repo_origin").display().to_string()
    }

    #[test]
    fn the_merge_queue_read_reads_its_file() {
        let s = Scratch::new("prs-reads");
        let k = key(&s);
        assert!(!merge_queued(&k, "7"));
        assert!(!merge_queued("", "7"), "no key, no files");
        write(&s.0.join("repo_origin.mq"), "9\n");
        assert!(merge_queued(&k, "9") && !merge_queued(&k, "90"));
    }

    /// A clone with a shared commit and two stacked heads on it: (dir, shared, one, two).
    fn stacked(s: &Scratch) -> (String, String, String, String) {
        let d = s.0.display().to_string();
        let g = |a: &[&str]| {
            let o = crate::output(
                Command::new("git")
                    .arg("-C")
                    .arg(&d)
                    .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                    .args(a),
            )
            .unwrap();
            String::from_utf8(o.stdout).unwrap().trim().to_string()
        };
        g(&["init", "-q"]);
        g(&["commit", "-q", "--allow-empty", "-m", "shared"]);
        let shared = g(&["rev-parse", "HEAD"]);
        let tree = format!("{shared}^{{tree}}");
        let one = g(&["commit-tree", &tree, "-p", &shared, "-m", "one"]);
        let two = g(&["commit-tree", &tree, "-p", &shared, "-m", "two"]);
        (d, shared, one, two)
    }

    #[test]
    fn head_row_takes_the_owned_pr_holding_head_before_any_other() {
        let s = Scratch::new("head-row");
        let (d, shared, one, two) = stacked(&s);
        let rows: Vec<String> = [
            format!("b12\t12\tMERGED\tPASS\t{one}\t-"),
            format!("b11\t11\tOPEN\tFAIL\t{one}\t-"),
            format!("b10\t10\tOPEN\tFAIL\t{two}\t-"),
            format!("bh\t9\tCLOSED\tPASS\t{shared}\t-"),
        ]
        .into();
        let own = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let all = &["b10", "b11", "b12"][..];
        let n = |r: Option<String>| r.map(|r| r.split('\t').nth(1).unwrap().to_string());
        assert_eq!(
            n(head_row(&rows, &d, &shared, &own(&["11"]), all)).as_deref(),
            Some("11")
        );
        assert_eq!(
            n(head_row(&rows, &d, &shared, &own(&["10"]), all)).as_deref(),
            Some("10")
        );
        assert_eq!(
            n(head_row(&rows, &d, &shared, &own(&["12", "10"]), all)).as_deref(),
            Some("10"),
            "an open owned PR before a finished one"
        );
        assert_eq!(
            n(head_row(&rows, &d, &shared, &own(&["12"]), all)).as_deref(),
            Some("12"),
            "a finished owned PR holding HEAD"
        );
        assert_eq!(
            n(head_row(&rows, &d, &shared, &own(&[]), all)).as_deref(),
            Some("9"),
            "no owned PR: the PR whose head is HEAD"
        );
        assert_eq!(
            n(head_row(&rows, &d, &one, &own(&["10"]), all)).as_deref(),
            Some("12"),
            "an owned PR not holding HEAD yields to the head match"
        );
        let unk = "0".repeat(40);
        assert_eq!(head_row(&rows, &d, &unk, &own(&["11"]), all), None);
        assert_eq!(head_row(&[], &d, &shared, &[], all), None);
    }

    /// ar-12712: a session that left a shared branch still owns its PR by transcript; the PR holds
    /// HEAD by ancestry but heads a branch the worktree no longer tracks, so it is no work left here.
    #[test]
    fn head_row_skips_an_owned_pr_on_a_branch_the_worktree_no_longer_tracks() {
        let s = Scratch::new("head-row-untracked");
        let (d, shared, one, _) = stacked(&s);
        let rows: Vec<String> = [format!("shared\t7589\tOPEN\tPASS\t{one}\t-")].into();
        let own = vec!["7589".to_string()];
        let num = |r: Option<String>| r.map(|r| r.split('\t').nth(1).unwrap().to_string());
        assert_eq!(head_row(&rows, &d, &shared, &own, &["agent-8"]), None);
        assert_eq!(
            num(head_row(&rows, &d, &shared, &own, &["agent-8", "shared"])).as_deref(),
            Some("7589"),
            "negative control: the tracked branch keeps its PR"
        );
    }
}
