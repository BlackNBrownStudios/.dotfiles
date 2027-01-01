//! The PR reads over the files a pass writes beside its PR cache (`<key>.mq`, `<key>.redwf`):
//! whether a PR waits in GitHub's merge queue, and the workflows red on its head. `prs_store::fill` writes the files; these only read them, so a missing
//! file is "the store could not say".

pub(super) use crate::ancestry::is_ancestor;

fn lines_of(key: &str, ext: &str) -> Option<Vec<String>> {
    if key.is_empty() {
        return None;
    }
    let text = std::fs::read_to_string(format!("{key}.{ext}")).ok()?;
    Some(text.lines().map(str::to_string).collect())
}

/// The PR store row (of `rows`: `branch number state ci head red draft base` each, newest first) of the PR
/// numbered in `own` (proof::own_prs) whose head is `head` or holds it, an open one before a
/// finished one, else of the first PR whose head is `head`, whatever its branch: a slot branch is
/// reused and its work can go out on another branch (pr_of_head). A head this clone lacks holds
/// nothing.
pub fn head_row(rows: &[String], dir: &str, head: &str, own: &[String]) -> Option<String> {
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
                && (o == head || is_ancestor(dir, head, o))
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

/// The workflow files red on open PR `pr`'s head at the store's last sync, empty for none.
pub fn red_workflows(key: &str, pr: &str) -> Vec<String> {
    lines_of(key, "redwf")
        .unwrap_or_default()
        .iter()
        .filter_map(|l| l.split_once('\t'))
        .filter(|(n, _)| *n == pr)
        .map(|(_, wf)| wf.to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::git_fixture::git;
    use fleet_base::test_util::{write, Scratch};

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

    #[test]
    fn the_red_workflows_read_is_the_prs_own_lines() {
        let s = Scratch::new("prs-redwf");
        let k = key(&s);
        assert!(red_workflows(&k, "9").is_empty(), "no file, none");
        write(
            &s.0.join("repo_origin.redwf"),
            "9\ta.yml\n90\tb.yml\n9\tc d.yml\n",
        );
        assert_eq!(red_workflows(&k, "9"), ["a.yml", "c d.yml"]);
    }

    /// A clone with a shared commit and two stacked heads on it: (dir, shared, one, two).
    fn stacked(s: &Scratch) -> (String, String, String, String) {
        let d = s.0.display().to_string();
        let g = |a: &[&str]| git(&d, a);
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
        let n = |r: Option<String>| r.map(|r| r.split('\t').nth(1).unwrap().to_string());
        assert_eq!(
            n(head_row(&rows, &d, &shared, &own(&["11"]))).as_deref(),
            Some("11")
        );
        assert_eq!(
            n(head_row(&rows, &d, &shared, &own(&["10"]))).as_deref(),
            Some("10")
        );
        assert_eq!(
            n(head_row(&rows, &d, &shared, &own(&["12", "10"]))).as_deref(),
            Some("10"),
            "an open owned PR before a finished one"
        );
        assert_eq!(
            n(head_row(&rows, &d, &shared, &own(&["12"]))).as_deref(),
            Some("12"),
            "a finished owned PR holding HEAD"
        );
        assert_eq!(
            n(head_row(&rows, &d, &shared, &own(&[]))).as_deref(),
            Some("9"),
            "no owned PR: the PR whose head is HEAD"
        );
        assert_eq!(
            n(head_row(&rows, &d, &one, &own(&["10"]))).as_deref(),
            Some("12"),
            "an owned PR not holding HEAD yields to the head match"
        );
        let unk = "0".repeat(40);
        assert_eq!(head_row(&rows, &d, &unk, &own(&["11"])), None);
        assert_eq!(head_row(&[], &d, &shared, &[]), None);
    }
}
