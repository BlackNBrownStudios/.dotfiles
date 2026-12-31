use super::*;
use fleet_base::test_util::{write, Scratch};
use std::path::Path;

fn ranges(diff: &str) -> Vec<(String, Vec<String>)> {
    rewritten(diff, &Ere::new(NONCODE)).into_iter().collect()
}

fn one(path: &str, ranges: &[&str]) -> (String, Vec<String>) {
    let ranges = ranges.iter().map(|r| r.to_string()).collect();
    (path.to_string(), ranges)
}

#[test]
fn a_diff_gives_blame_the_old_lines_of_each_code_file() {
    let diff = "diff --git a/a.sh b/b.sh\n--- a/a.sh\n+++ b/b.sh\n@@ -3 +3 @@\n-x\n+y\n@@ -7,2 +7,0 @@ fn\n-p\n-q\n@@ -9,0 +8,2 @@\n+n\n+m\n";
    assert_eq!(ranges(diff), [one("a.sh", &["3,3", "7,8"])]);
    // a new file has no old line, and docs, data and lockfiles are not code
    let new = "diff --git a/n.sh b/n.sh\n--- /dev/null\n+++ b/n.sh\n@@ -0,0 +1 @@\n+x\n";
    assert_eq!(ranges(new), []);
    for skip in [
        "README.md",
        "web/pnpm-lock.yaml",
        "Cargo.lock",
        "go.sum",
        "a b.md\t",
    ] {
        let diff = format!("diff --git a/x b/x\n--- a/{skip}\n+++ b/x\n@@ -1 +1 @@\n-x\n+y\n");
        assert_eq!(ranges(&diff), [], "{skip}");
    }
}

#[test]
fn a_deleted_line_that_looks_like_a_header_is_not_one() {
    let diff = "diff --git a/q.sql b/q.sql\n--- a/q.sql\n+++ b/q.sql\n@@ -1 +0,0 @@\n--- a/other.sql\n@@ -5 +4 @@\n-x\n+y\n";
    assert_eq!(ranges(diff), [one("q.sql", &["1,1", "5,5"])]);
}

#[test]
fn a_path_with_a_space_loses_the_tab_git_ends_it_with() {
    let diff =
        "diff --git a/a b.sh b/a b.sh\n--- a/a b.sh\t\n+++ b/a b.sh\t\n@@ -1 +1 @@\n-x\n+y\n";
    assert_eq!(ranges(diff), [one("a b.sh", &["1,1"])]);
}

fn commit(sha: &str, at: i64, subject: &str) -> Commit {
    let (sha, subject) = (sha.to_string(), subject.to_string());
    Commit { sha, at, subject }
}

#[test]
fn a_fix_names_a_change_by_its_pr_or_its_sha() {
    let change = commit("abcdef1234567890", 0, "feat: a (#12)");
    for yes in [
        "fix: after #12",
        "fix (#12): a",
        "broken by abcdef1",
        "since abcdef1234567890.",
    ] {
        assert!(names(yes, &change), "{yes}");
    }
    for no in [
        "fix: after #123",
        "fix: 12",
        "since abcdef",
        "since bcdef12",
        "xabcdef1",
    ] {
        assert!(!names(no, &change), "{no}");
    }
    let direct = commit("abcdef1234567890", 0, "feat: see #12 for why");
    assert!(!names("fix: after #12", &direct));
}

#[test]
fn a_fix_counts_after_the_change_and_inside_the_window() {
    let fix = |sha: &str, at| Fix {
        sha: sha.to_string(),
        at,
        msg: "fix: a, after #1\n\nbody".to_string(),
        intros: BTreeSet::from(["c1".to_string(), "unread".to_string()]),
    };
    let changes = [commit("c1", 1000, "feat: a (#1)")];
    let fixes = [
        fix("same", 1000),
        fix("soon", 1000 + DAY / 2 + 1),
        fix("last", 1000 + 30 * DAY),
        fix("late", 1001 + 30 * DAY),
    ];
    assert_eq!(
        index(&fixes, &changes, 30).to_json(),
        r#"{"c1":[{"fix":"soon","subject":"fix: a, after #1","days":0.6,"named":true},{"fix":"last","subject":"fix: a, after #1","days":30,"named":true}]}"#
    );
}

/// `git args` in `dir`, committed at `at`, with no config of this machine read.
fn sh(dir: &Path, at: i64, args: &[&str]) {
    let date = format!("@{at} +0000");
    let mut git = std::process::Command::new("git");
    git.arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date);
    assert!(
        fleet_base::status(&mut git).unwrap().success(),
        "git {args:?}"
    );
}

#[test]
fn blame_finds_the_change_a_fix_rewrote_and_no_other() {
    let d = Scratch::new("so-rework");
    let dir = d.0.as_path();
    sh(dir, 0, &["init", "-q", "-b", "main"]);
    let save = |at: i64, subject: &str, files: &[(&str, &str)]| {
        for (path, body) in files {
            write(&dir.join(path), body);
        }
        sh(dir, at, &["add", "."]);
        sh(dir, at, &["commit", "-q", "-m", subject]);
    };
    let base = 1_792_000_000;
    save(
        base,
        "feat: a (#1)",
        &[("a.sh", "one\n"), ("n.md", "one\n")],
    );
    save(base + 10, "feat: b (#2)", &[("a.sh", "one\ntwo\n")]);
    save(base + 20, "feat: b grows (#3)", &[("a.sh", "one\nTWO\n")]);
    save(
        base + 30,
        "fix: a, after #1 (#4)",
        &[("a.sh", "ONE\nTWO\n")],
    );
    save(base + 40, "fix: words, after #1 (#5)", &[("n.md", "two\n")]);
    let at = dir.display().to_string();
    let got = read(&at, "main", (base - 1, base + 100), 30).unwrap();
    // only #1: its line is the one the code fix rewrote, #3 is no fix and #5 touched docs
    assert_eq!(got.entries().len(), 1, "{}", got.to_json());
    let fixes = got.entries()[0].1.items();
    assert_eq!(fixes.len(), 1);
    assert_eq!(fixes[0].at("subject").text(), "fix: a, after #1 (#4)");
    assert!(fixes[0].at("named").truthy());
    let first = commits(&at, &["main", "--grep=(#1)", "-F"], None).unwrap();
    assert!(first
        .iter()
        .any(|c| c.sha == got.entries()[0].0 && c.subject == "feat: a (#1)"));
    // a window with no fix is measured and empty; a ref that does not read is not measured
    assert_eq!(
        read(&at, "main", (base - 1, base + 25), 30),
        Some(Value::obj(vec![]))
    );
    assert_eq!(read(&at, "gone", (base - 1, base + 100), 30), None);
}
