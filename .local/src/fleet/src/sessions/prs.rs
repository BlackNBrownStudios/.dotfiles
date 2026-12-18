//! The PR-queue reads over the files a pass writes beside its PR cache (`<key>.trains`,
//! `<key>.queued`, `<key>.slot`): the landing train a PR rides, whether it waits for the landing
//! slot, and where it stands. The bash fills the files (`prs_for_fill`); these only read them, so
//! a missing file is "the store could not say".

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

fn is_ancestor(dir: &str, oid: &str, head: &str) -> bool {
    crate::status(
        Command::new("git")
            .arg("-C")
            .arg(Path::new(dir))
            .args(["merge-base", "--is-ancestor", oid, head])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    )
    .is_ok_and(|s| s.success())
}

/// PR `pr` carries the queue label in the PR store.
pub fn queued_in(key: &str, pr: &str) -> bool {
    lines_of(key, "queued").is_some_and(|l| l.iter().any(|n| n == pr))
}

/// How many open PRs carry the queue label; None when the store could not say.
pub fn queue_depth(key: &str) -> Option<usize> {
    lines_of(key, "queued").map(|l| l.iter().filter(|n| !n.is_empty()).count())
}

/// Where PR `pr` stands for the landing slot: it holds it, or its place in the queue's order
/// (approximate: gate-line.py seats by claim time, which the store lacks), or it waits its turn.
pub fn queue_place(key: &str, pr: &str) -> String {
    if lines_of(key, "slot").is_some_and(|l| l.iter().any(|n| n == pr)) {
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
    fn a_regex_metacharacter_is_escaped_and_a_word_is_not() {
        assert_eq!(re_quote("o/r.git"), "o/r\\.git");
        assert_eq!(
            re_quote("a[b]c\\d*e^f$g+h?i(j)k{l}m|n"),
            "a\\[b\\]c\\\\d\\*e\\^f\\$g\\+h\\?i\\(j\\)k\\{l\\}m\\|n"
        );
        assert_eq!(re_quote("feature-x_1"), "feature-x_1");
    }
}
