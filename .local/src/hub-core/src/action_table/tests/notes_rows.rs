//! The notes projects rows: sprint lock, stage target and release, promote and renew.

use super::*;

const DOT: [(&str, &str); 2] = [("target", "dotfiles"), ("profile", "personal")];

fn on_dot<'a>(more: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    DOT.iter().chain(more).copied().collect()
}

#[test]
fn a_sprint_lock_runs_notes_projects_commit_with_its_hours_and_queue() {
    assert_eq!(
        ran("sprint-lock", &on_dot(&[("hours", "4.5")])).unwrap(),
        ["notes projects --commit dotfiles --profile personal --hours 4.5"]
    );
    assert_eq!(
        ran(
            "sprint-lock",
            &on_dot(&[("hours", "24"), ("queue", "next")])
        )
        .unwrap(),
        ["notes projects --commit dotfiles --profile personal --hours 24 --queue"]
    );
    assert_eq!(
        ran(
            "sprint-lock",
            &on_dot(&[("hours", "24"), ("queue", "v0.5.5")])
        )
        .unwrap(),
        ["notes projects --commit dotfiles --profile personal --hours 24 --queue v0.5.5"]
    );
    for bad in [
        ("hours", "0"),
        ("hours", "-3"),
        ("hours", "inf"),
        ("hours", "x"),
        ("hours", "1e3"),
        ("hours", "+4"),
    ] {
        assert!(ran("sprint-lock", &on_dot(&[bad])).is_err(), "{bad:?}");
    }
    assert!(ran("sprint-lock", &on_dot(&[("hours", "4"), ("queue", "soon")])).is_err());
    assert!(
        ran("sprint-lock", &[("target", "dotfiles"), ("hours", "4")])
            .unwrap_err()
            .contains("needs profile")
    );
}

#[test]
fn stage_target_and_release_run_their_notes_projects_flag() {
    assert_eq!(
        ran("stage", &on_dot(&[("stage", "beta")])).unwrap(),
        ["notes projects --stage dotfiles --profile personal --set beta"]
    );
    assert_eq!(
        ran("target", &on_dot(&[("promise", "v0.6.0 2026-12-20")])).unwrap(),
        ["notes projects --target dotfiles --profile personal --set v0.6.0 2026-12-20"]
    );
    assert_eq!(
        ran("target", &on_dot(&[("promise", "none")])).unwrap(),
        ["notes projects --target dotfiles --profile personal --set none"]
    );
    for bad in ["v0.6 2026-12-20", "v0.6.0 2026-13-01", "v0.6.0", "--set x"] {
        assert!(
            ran("target", &on_dot(&[("promise", bad)])).is_err(),
            "{bad}"
        );
    }
    assert_eq!(
        ran("version-release", &DOT).unwrap(),
        ["notes projects --release dotfiles --profile personal"]
    );
    assert_eq!(
        ran("version-release", &on_dot(&[("level", "minor")])).unwrap(),
        ["notes projects --release dotfiles --profile personal --minor"]
    );
    assert!(ran("version-release", &on_dot(&[("level", "force")])).is_err());
    assert!(ran("stage", &on_dot(&[("stage", "--force")])).is_err());
    assert_eq!(find("version-release").unwrap().confirm, Confirm::Twice);
}

#[test]
fn promote_and_renew_run_their_one_cli() {
    assert_eq!(
        ran("promote", &[("target", "pace.PACE_SLACK_PCT")]).unwrap(),
        ["settings promote pace.PACE_SLACK_PCT"]
    );
    assert!(ran("promote", &[("target", "-x")]).is_err());
    assert_eq!(
        ran("renew", &[]).unwrap(),
        ["fleet-lease renew", "fleet-lease status"]
    );
    assert_eq!(find("renew").unwrap().confirm, Confirm::Once);
    assert!(ran("renew", &[("target", "x")]).is_err());
}
