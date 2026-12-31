use super::*;
use crate::stop_hook::tests::{hold_open, stop_at};
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::Scratch;

/// A branch `feat` two commits ahead of `upstream` ("" for none), for a session running `item`.
fn ahead(item: &str, upstream: &str) -> Script {
    let s = Script::new();
    s.env("AGENT_QUEUE_ITEM", item)
        .ok("git branch --show-current", "feat\n")
        .ok("git rev-list", "2\n")
        .on("git config core.sshCommand", 1, "", "")
        .ok("git rev-parse HEAD", "abc\n")
        .ok("git remote get-url origin", "git@x:o/r\n");
    match upstream {
        "" => s.on("git rev-parse --abbrev-ref", 128, "", "no upstream"),
        u => s.ok("git rev-parse --abbrev-ref", &format!("{u}\n")),
    };
    s
}

fn check(stop: &mut Stop) -> (bool, Vec<String>) {
    let mut c = Check {
        stop,
        lines: Vec::new(),
        failed: false,
    };
    c.check();
    (c.failed, c.lines)
}

#[test]
fn unpushed_commits_fail_a_session_with_no_item_and_warn_while_a_run_goes_on() {
    let s = Scratch::new("git-unpushed");
    let _sc = ahead("", "");
    let (failed, lines) = check(&mut stop_at(&s.0, ""));
    assert!(failed);
    assert_eq!(
        lines,
        ["FAILED: Branch 'feat' has 2 unpushed commit(s) with no remote tracking branch"]
    );
    hold_open(&s.0, "5", "/x/sid-1/tasks/a.output");
    let (failed, lines) = check(&mut stop_at(&s.0, ""));
    assert!(!failed);
    assert!(
        lines[0].ends_with(
            "; a background run of this session is still going, so the next Stop checks again"
        ),
        "{lines:?}"
    );
}

#[test]
fn an_item_session_pushes_to_origin_and_records_the_branch() {
    let s = Scratch::new("git-push");
    let sc = ahead("ar-1", "");
    sc.ok(
        "agent-queue show ar-1 --json",
        r#"{"lost":"","salvage":"x"}"#,
    )
    .ok("timeout 30 store-sync --now", "")
    .ok("timeout 900 git", "")
    .ok("agent-queue set ar-1", "");
    let (failed, lines) = check(&mut stop_at(&s.0, ""));
    assert!(!failed, "{lines:?}");
    assert_eq!(lines, ["Pushed Branch 'feat' has 2 unpushed commit(s) with no remote tracking branch to origin/feat for queue item ar-1"]);
    let log = sc.log();
    assert!(
        log.iter()
            .any(|l| l.contains("push -q -u origin HEAD:refs/heads/feat")),
        "{log:?}"
    );
    assert!(
        log.iter()
            .any(|l| l == "agent-queue set ar-1 branch=feat@abc salvage=feat@abc"),
        "{log:?}"
    );
}

#[test]
fn a_push_cut_by_the_limit_fails_and_says_so() {
    let s = Scratch::new("git-cut");
    let sc = ahead("ar-1", "fork/feat");
    sc.ok("agent-queue show ar-1 --json", "{}")
        .ok("timeout 30 store-sync --now", "")
        .on("timeout 900 git", 124, "", "");
    let (failed, lines) = check(&mut stop_at(&s.0, ""));
    assert!(failed);
    assert_eq!(lines, ["FAILED: Branch 'feat' has 2 unpushed commit(s), and pushing it to fork/feat failed (git push exit 124, cut by the Stop check time limit after 900s: push it by hand)"]);
    assert!(sc
        .log()
        .iter()
        .any(|l| l.ends_with("push -q fork HEAD:refs/heads/feat")));
}

#[test]
fn a_session_whose_item_was_given_up_for_lost_fails_before_it_pushes() {
    let s = Scratch::new("git-lost");
    let sc = ahead("ar-1", "");
    sc.ok(
        "agent-queue show ar-1 --json",
        r#"{"lost":"razer sid-1 2026-12-30"}"#,
    );
    let (failed, lines) = check(&mut stop_at(&s.0, ""));
    assert!(failed);
    assert!(
        lines[0].starts_with(
            "FAILED: queue item ar-1 was re-queued: this session's run on razer was given up"
        ),
        "{lines:?}"
    );
    assert_eq!(sc.count("push"), 0);
}
