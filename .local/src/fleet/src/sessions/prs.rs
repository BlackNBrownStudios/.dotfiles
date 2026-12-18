//! The PR-queue reads over the files a pass writes beside its PR cache (`<key>.trains`,
//! `<key>.queued`, `<key>.slot`, `<key>.mq`, `<key>.items`, `<key>.refused`): the landing train a
//! PR rides, whether it waits for the landing slot or GitHub's merge queue, where it stands, the
//! item it is seated by, and the slot holder that refused it. `prs_store::fill` writes the files;
//! these only read them, so a missing file is "the store could not say".

use std::path::Path;
use std::process::{Command, Stdio};

fn lines_of(key: &str, ext: &str) -> Option<Vec<String>> {
    if key.is_empty() {
        return None;
    }
    let text = std::fs::read_to_string(format!("{key}.{ext}")).ok()?;
    Some(text.lines().map(str::to_string).collect())
}

/// The number of the open landing train that names PR `pr` and whose head holds `oid`: a member's
/// head is merged into the train, so a head pushed since the train was built is not on it, and
/// that PR is its session's again. A train head this clone lacks holds nothing. Each line of
/// `<key>.trains` is `number TAB head TAB member numbers`.
pub fn train_of(key: &str, dir: &str, pr: &str, oid: &str) -> Option<String> {
    for line in lines_of(key, "trains")? {
        let mut f = line.split('\t');
        let (n, head, members) = (
            f.next()?,
            f.next().unwrap_or_default(),
            f.next().unwrap_or_default(),
        );
        if members.split(' ').any(|m| m == pr) && is_ancestor(dir, oid, head) {
            return Some(n.to_string());
        }
    }
    None
}

/// The PR store row (`key`: `branch number state ci head red` a line, newest first) of the PR
/// numbered in `own` (proof::own_prs) whose head is `head` or holds it, an open one before a
/// finished one, else of the first PR whose head is `head`, whatever its branch: a slot branch is
/// reused and its work can go out on another branch (pr_of_head). A head this clone lacks holds
/// nothing.
pub fn head_row(key: &str, dir: &str, head: &str, own: &[String]) -> Option<String> {
    let text = std::fs::read_to_string(key).ok()?;
    let cells = |l: &str| -> Vec<String> { l.split('\t').map(str::to_string).collect() };
    let owned: Vec<(&str, Vec<String>)> = text
        .lines()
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
                return Some(l.to_string());
            }
        }
    }
    text.lines()
        .find(|l| cells(l).get(4).map(String::as_str) == Some(head))
        .map(str::to_string)
}

/// GIT_NO_LAZY_FETCH=1: in a blob:none clone a missing commit reads absent instead of
/// lazy-fetching a pack (facts.sh has_commit, ar-8487).
pub(super) fn is_ancestor(dir: &str, oid: &str, head: &str) -> bool {
    crate::status(
        Command::new("git")
            .env("GIT_NO_LAZY_FETCH", "1")
            .arg("-C")
            .arg(Path::new(dir))
            .args(["merge-base", "--is-ancestor", oid, head])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .is_ok_and(|s| s.success())
}

/// `pr` is a line of `<key>.<ext>`.
fn listed(key: &str, ext: &str, pr: &str) -> bool {
    lines_of(key, ext).is_some_and(|l| l.iter().any(|n| n == pr))
}

/// PR `pr` carries the queue label in the PR store.
pub fn queued_in(key: &str, pr: &str) -> bool {
    listed(key, "queued", pr)
}

/// How many open PRs carry the queue label; None when the store could not say.
fn queue_depth(key: &str) -> Option<usize> {
    lines_of(key, "queued").map(|l| l.iter().filter(|n| !n.is_empty()).count())
}

/// Where PR `pr` stands for the landing slot: it holds it, or its place in the queue's order
/// (approximate: gate-line.py seats by claim time, which the store lacks), or it waits its turn.
pub fn queue_place(key: &str, pr: &str) -> String {
    if listed(key, "slot", pr) {
        return "holds the landing slot".to_string();
    }
    if let Some(queued) = lines_of(key, "queued") {
        if let Some(k) = queued.iter().position(|n| n == pr) {
            let n = queued.iter().filter(|n| !n.is_empty()).count();
            return format!("about {} of {n} in the landing queue", k + 1);
        }
    }
    "waiting its landing turn".to_string()
}

/// `<depth>\t<slot>` of the landing line: how many open PRs carry the queue label, and the slot
/// holders comma-joined (every line of `<key>.slot`, as `paste -sd,`); each "-" when the store
/// cannot say.
pub fn landing(key: &str) -> String {
    let d = queue_depth(key).map_or("-".to_string(), |n| n.to_string());
    let s = lines_of(key, "slot")
        .map(|l| l.join(","))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "-".to_string());
    format!("{d}\t{s}")
}

/// PR `pr` sat in GitHub's merge queue at the store's last sync.
pub fn merge_queued(key: &str, pr: &str) -> bool {
    listed(key, "mq", pr)
}

/// The second fields of the `<key>.<ext>` lines whose first field is `pr`, in file order.
fn seconds(key: &str, ext: &str, pr: &str) -> Vec<String> {
    let lines = lines_of(key, ext).unwrap_or_default();
    let of = |l: &String| {
        let mut f = l.split('\t');
        (f.next() == Some(pr)).then(|| f.next().unwrap_or_default().to_string())
    };
    lines.iter().filter_map(of).collect()
}

/// The second field of the first `<key>.items` line for PR `pr` (the slug of its first `Item:`
/// line), "-" for none or a PR of "-".
pub fn pr_item(key: &str, pr: &str) -> String {
    let first = (pr != "-").then(|| seconds(key, "items", pr).into_iter().next());
    first
        .flatten()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "-".into())
}

/// The slot holder the last `<key>.refused` line for PR `pr` names, None for none.
pub fn refused_wait(key: &str, pr: &str) -> Option<String> {
    seconds(key, "refused", pr).pop().filter(|h| !h.is_empty())
}

/// `text` with the characters an extended regex reads as syntax escaped.
pub fn re_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "[]\\.*^$+?(){}|".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn key(s: &Scratch) -> String {
        s.0.join("repo_origin").display().to_string()
    }

    #[test]
    fn the_queue_reads_say_nothing_when_the_store_could_not() {
        let s = Scratch::new("prs-none");
        let k = key(&s);
        assert!(!queued_in(&k, "7"));
        assert_eq!(queue_depth(&k), None);
        assert_eq!(queue_place(&k, "7"), "waiting its landing turn");
        assert_eq!(train_of(&k, ".", "7", "abc"), None);
        assert_eq!(queue_depth(""), None, "no key, no files");
    }

    #[test]
    fn a_queued_pr_reads_its_line_of_the_queue_and_a_slot_holder_the_slot() {
        let s = Scratch::new("prs-queue");
        let k = key(&s);
        write(&s.0.join("repo_origin.queued"), "5\n9\n12\n");
        write(&s.0.join("repo_origin.slot"), "5\n");
        assert!(queued_in(&k, "9") && !queued_in(&k, "1") && !queued_in(&k, "90"));
        assert_eq!(queue_depth(&k), Some(3));
        assert_eq!(queue_place(&k, "9"), "about 2 of 3 in the landing queue");
        assert_eq!(queue_place(&k, "5"), "holds the landing slot");
        assert_eq!(queue_place(&k, "40"), "waiting its landing turn");
        write(&s.0.join("repo_origin.queued"), "");
        assert_eq!(
            queue_depth(&k),
            Some(0),
            "an empty queue is a count of none, not unknown"
        );
    }

    #[test]
    fn a_train_is_the_one_naming_the_pr_whose_head_holds_the_pr_head() {
        let s = Scratch::new("prs-train");
        let d = s.0.join("w");
        let g = |a: &[&str]| {
            let o = crate::output(
                Command::new("git")
                    .arg("-C")
                    .arg(&d)
                    .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                    .args(a),
            )
            .unwrap();
            assert!(o.status.success(), "{a:?}");
            String::from_utf8(o.stdout).unwrap().trim().to_string()
        };
        std::fs::create_dir_all(&d).unwrap();
        g(&["init", "-q"]);
        g(&["commit", "-q", "--allow-empty", "-m", "member"]);
        let member = g(&["rev-parse", "HEAD"]);
        g(&["commit", "-q", "--allow-empty", "-m", "train"]);
        let train = g(&["rev-parse", "HEAD"]);
        g(&["checkout", "-q", "--orphan", "other"]);
        g(&["commit", "-q", "--allow-empty", "-m", "pushed since"]);
        let later = g(&["rev-parse", "HEAD"]);
        let k = key(&s);
        write(
            &s.0.join("repo_origin.trains"),
            &format!("90\tdeadbeef\t7 8\n91\t{train}\t3 7 4\n"),
        );
        let dir = d.to_str().unwrap();
        assert_eq!(train_of(&k, dir, "7", &member).as_deref(), Some("91"));
        assert_eq!(train_of(&k, dir, "9", &member), None, "not a member");
        assert_eq!(
            train_of(&k, dir, "7", &later),
            None,
            "its head is not on the train"
        );
        assert_eq!(
            train_of(&k, dir, "70", &member),
            None,
            "a number is a word, not a prefix"
        );
    }

    #[test]
    fn the_landing_line_items_merge_queue_and_refusals_read_their_files() {
        let s = Scratch::new("prs-reads");
        let k = key(&s);
        assert_eq!(landing(&k), "-\t-", "no store, no counts");
        assert_eq!(pr_item(&k, "7"), "-");
        assert!(!merge_queued(&k, "7"));
        assert_eq!(refused_wait(&k, "7"), None);
        write(&s.0.join("repo_origin.queued"), "5\n9\n");
        write(&s.0.join("repo_origin.slot"), "3\n4\n");
        write(&s.0.join("repo_origin.mq"), "9\n");
        write(&s.0.join("repo_origin.items"), "9\tar-1\n7\t\n9\tar-2\n");
        write(&s.0.join("repo_origin.refused"), "9\t3\n9\t4\n7\t\n");
        assert_eq!(landing(&k), "2\t3,4");
        write(&s.0.join("repo_origin.slot"), "");
        assert_eq!(landing(&k), "2\t-", "an empty slot file is no holder");
        assert!(merge_queued(&k, "9") && !merge_queued(&k, "90"));
        assert_eq!(pr_item(&k, "9"), "ar-1", "the first line wins");
        assert_eq!(pr_item(&k, "7"), "-", "an empty slug is none");
        assert_eq!(pr_item(&k, "-"), "-");
        assert_eq!(
            refused_wait(&k, "9").as_deref(),
            Some("4"),
            "the last line wins"
        );
        assert_eq!(refused_wait(&k, "7"), None);
    }

    #[test]
    fn a_regex_metacharacter_is_escaped_and_a_word_is_not() {
        assert_eq!(re_quote("o/r.git"), "o/r\\.git");
        assert_eq!(
            re_quote("a[b]c\\d*e^f$g+h?i(j)k{l}m|n"),
            "a\\[b\\]c\\\\d\\*e\\^f\\$g\\+h\\?i\\(j\\)k\\{l\\}m\\|n"
        );
        assert_eq!(re_quote("feature-x_1"), "feature-x_1");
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
        let key = s.0.join("prs").display().to_string();
        let rows = format!(
            "b12\t12\tMERGED\tPASS\t{one}\t-\nb11\t11\tOPEN\tFAIL\t{one}\t-\nb10\t10\tOPEN\tFAIL\t{two}\t-\nbh\t9\tCLOSED\tPASS\t{shared}\t-\n"
        );
        write(&s.0.join("prs"), &rows);
        let own = |n: &[&str]| n.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let n = |r: Option<String>| r.map(|r| r.split('\t').nth(1).unwrap().to_string());
        assert_eq!(
            n(head_row(&key, &d, &shared, &own(&["11"]))).as_deref(),
            Some("11")
        );
        assert_eq!(
            n(head_row(&key, &d, &shared, &own(&["10"]))).as_deref(),
            Some("10")
        );
        assert_eq!(
            n(head_row(&key, &d, &shared, &own(&["12", "10"]))).as_deref(),
            Some("10"),
            "an open owned PR before a finished one"
        );
        assert_eq!(
            n(head_row(&key, &d, &shared, &own(&["12"]))).as_deref(),
            Some("12"),
            "a finished owned PR holding HEAD"
        );
        assert_eq!(
            n(head_row(&key, &d, &shared, &own(&[]))).as_deref(),
            Some("9"),
            "no owned PR: the PR whose head is HEAD"
        );
        assert_eq!(
            n(head_row(&key, &d, &one, &own(&["10"]))).as_deref(),
            Some("12"),
            "an owned PR not holding HEAD yields to the head match"
        );
        let unk = "0".repeat(40);
        assert_eq!(head_row(&key, &d, &unk, &own(&["11"])), None);
        assert_eq!(
            head_row(&s.0.join("none").display().to_string(), &d, &shared, &[]),
            None
        );
    }
}
