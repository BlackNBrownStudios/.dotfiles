use super::steps::tail_line;
use super::{has_sheet, patch_after};
use crate::joined;
use crate::release_state::tags;
use fleet_base::test_util::Scratch;
use std::process::Command;

#[test]
fn the_patch_after_a_version_bumps_its_last_field() {
    assert_eq!(patch_after("v0.4.0"), "v0.4.1");
    assert_eq!(patch_after("v1.19.9"), "v1.19.10");
}

#[test]
fn a_sheet_is_a_readme_with_a_version_line_or_a_tasks_file() {
    let s = Scratch::new("wave-roll-sheet");
    let d = s.0.to_string_lossy().into_owned();
    std::fs::write(s.0.join("README.md"), "# demo\n  Version: v1.0.0 #beta\n").unwrap();
    assert!(has_sheet(&d));
    // NEGATIVE CONTROL: a README with no Version: line is none, until a tasks.md sits beside it.
    std::fs::write(s.0.join("README.md"), "# demo\nVersion: next\n").unwrap();
    assert!(!has_sheet(&d));
    std::fs::write(s.0.join("tasks.md"), "").unwrap();
    assert!(has_sheet(&d));
    assert!(!has_sheet(""));
}

#[test]
fn a_joined_run_keeps_both_streams_in_order_and_bash_exit_codes() {
    let (rc, out) = joined(Command::new("sh").args(["-c", "echo a; echo b >&2; echo c; exit 3"]));
    assert_eq!((rc, out.as_str()), (3, "a\nb\nc"));
    let (rc, _) = joined(&mut Command::new("wave-roll-no-such-program"));
    assert_eq!(rc, 127);
}

#[test]
fn a_failure_quotes_the_last_three_lines_each_ended_by_a_space() {
    assert_eq!(tail_line("a\nb\nc\nd"), "b c d ");
    assert_eq!(tail_line(""), " ");
}

#[test]
fn the_tags_since_a_day_are_those_created_on_it_or_after_lowest_first() {
    let s = Scratch::new("wave-roll-since");
    let repo = s.0.to_string_lossy().into_owned();
    let git = |date: &str, args: &[&str]| {
        let mut c = agent_core::forge::remote::git_cmd(
            &repo,
            &["-c", "user.name=t", "-c", "user.email=t@t"],
        );
        c.args(args)
            .env("GIT_COMMITTER_DATE", date)
            .env("GIT_AUTHOR_DATE", date);
        assert!(fleet_base::status(&mut c).unwrap().success());
    };
    git("2026-01-01T12:00:00Z", &["init", "-q"]);
    git(
        "2026-01-01T12:00:00Z",
        &["commit", "-q", "--allow-empty", "-m", "x"],
    );
    git("2026-01-01T12:00:00Z", &["tag", "-a", "-m", "x", "v1.19.1"]);
    git("2026-06-02T12:00:00Z", &["tag", "-a", "-m", "x", "v1.20.0"]);
    git("2026-06-01T12:00:00Z", &["tag", "-a", "-m", "x", "v1.19.2"]);
    assert_eq!(
        tags::tags_since(&repo, "demo", false, "", "2026-06-01"),
        ["v1.19.2", "v1.20.0"]
    );
    // NEGATIVE CONTROL: with no day there is no window, so no tag.
    assert!(tags::tags_since(&repo, "demo", false, "", "").is_empty());
}
