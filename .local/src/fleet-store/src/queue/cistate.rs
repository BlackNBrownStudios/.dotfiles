//! `agent-queue glue ci-state <owner>/<repo>/<workflow file>/<sha>`: whether a successful run of that
//! GitHub workflow on the repo's default branch is at the commit or a later one. One line: [`GREEN`],
//! [`PENDING`] and why, or [`DEAD`] and why it never can be; exit 1 with none when GitHub did not say.
//! hold/ci.rs caches it.

use super::add::Setting;
use super::addops::die;
use super::gatetag::ci_parts;
use super::glue::{forge, pr_dir};
use std::process::{Command, Stdio};

pub(super) const USAGE: &str =
    "usage: agent-queue glue ci-state <owner>/<repo>/<workflow file>/<sha>";

pub(super) const GREEN: &str = "GREEN"; // mechanism: the words of the ci-state line
pub(super) const PENDING: &str = "PENDING "; // mechanism: as GREEN
pub(super) const DEAD: &str = "DEAD "; // mechanism: as GREEN

/// The newest successful run's commit. A pull_request run is no build of the default branch: a fork's
/// PR from its own `main` lists under that branch name.
const NEWEST: &str = r#"[.workflow_runs[] | select(.event | startswith("pull_request") | not) | .head_sha][0] // """#;

/// One GitHub read: what its jq printed, that there is no such thing (404), or that it failed.
enum Got {
    Said(String),
    Missing,
    Unread,
}

/// `gh api <path> --jq <jq>`.
fn gh(path: &str, jq: &str) -> Got {
    let mut cmd = Command::new("gh");
    cmd.args(["api", path, "--jq", jq]).stdin(Stdio::null());
    match fleet_base::output(&mut cmd) {
        Ok(o) if o.status.success() => {
            Got::Said(String::from_utf8_lossy(&o.stdout).trim().to_string())
        }
        Ok(o) if String::from_utf8_lossy(&o.stderr).contains("(HTTP 404)") => Got::Missing,
        _ => Got::Unread,
    }
}

pub(super) fn verb(s: &Setting, spec: &str) -> i32 {
    let Some((repo, wf, sha)) = ci_parts(spec) else {
        return die(USAGE);
    };
    // ref-forge reads a PR ref; only its repo counts here.
    let r = format!("{repo}#1");
    let dir = pr_dir(s, &r, "").out;
    let line = match on_github(forge(s, &["ref-forge", &r, &dir], true).code) {
        Some(true) => state(&gh, repo, wf, sha),
        Some(false) => Some(format!(
            "{DEAD}{repo} is on Forgejo, and a ci gate reads GitHub Actions"
        )),
        None => None,
    };
    match line {
        Some(l) => {
            println!("{l}");
            0
        }
        None => 1,
    }
}

/// Whether ref-forge's exit code says GitHub: 0 is Forgejo's, 1 and 2 GitHub's, past 2 a forge it cannot read.
fn on_github(code: i32) -> Option<bool> {
    match code {
        0 => Some(false),
        1 | 2 => Some(true),
        _ => None,
    }
}

/// The line for one gate, None when a read failed. `get` is [`gh`].
fn state(get: &dyn Fn(&str, &str) -> Got, repo: &str, wf: &str, sha: &str) -> Option<String> {
    let short = &sha[..7];
    let Got::Said(branch) = get(&format!("repos/{repo}"), ".default_branch") else {
        return None;
    };
    // Whether `to` holds the commit; None when it cannot be read. Page 2 leaves the file list out.
    let holds = |to: &str| {
        let path = format!("repos/{repo}/compare/{sha}...{to}?per_page=1&page=2");
        match get(&path, ".status") {
            Got::Said(s) => Some(s == "ahead" || s == "identical"),
            Got::Missing => Some(false),
            Got::Unread => None,
        }
    };
    if !holds(&branch)? {
        return Some(format!("{DEAD}{short} is not on {branch} of {repo}"));
    }
    let runs = format!(
        "repos/{repo}/actions/workflows/{wf}/runs?branch={branch}&status=success&per_page=20"
    );
    let head = match get(&runs, NEWEST) {
        Got::Said(h) => h,
        Got::Missing => return Some(format!("{DEAD}{repo} has no workflow {wf}")),
        Got::Unread => return None,
    };
    Some(if !head.is_empty() && holds(&head)? {
        GREEN.into()
    } else {
        format!("{PENDING}no green {wf} run on {branch} at {short} or later yet")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";

    fn said(s: &str) -> Got {
        match s {
            "404" => Got::Missing,
            "fail" => Got::Unread,
            s => Got::Said(s.into()),
        }
    }

    /// The line when the default branch compares to the commit as `on`, the newest green run's commit is
    /// `green`, and that one compares as `at`.
    fn line(on: &str, green: &str, at: &str) -> Option<String> {
        let get = |path: &str, _: &str| {
            if path == "repos/o/r" {
                said("main")
            } else if path.starts_with(&format!("repos/o/r/compare/{SHA}...main?")) {
                said(on)
            } else if path.starts_with(&format!("repos/o/r/compare/{SHA}...beef?")) {
                said(at)
            } else {
                // Only successful runs are asked for, so a failed or cancelled one never clears.
                assert_eq!(
                    path,
                    "repos/o/r/actions/workflows/t.yml/runs?branch=main&status=success&per_page=20"
                );
                said(green)
            }
        };
        state(&get, "o/r", "t.yml", SHA)
    }

    #[test]
    fn a_green_run_at_the_commit_or_later_clears() {
        for at in ["identical", "ahead"] {
            assert_eq!(line("ahead", "beef", at).as_deref(), Some(GREEN));
        }
    }

    #[test]
    fn none_or_only_an_older_green_run_is_pending() {
        // No run, or only failed and cancelled ones, lists none; an older green one is behind.
        for (green, at) in [("", "fail"), ("beef", "behind"), ("beef", "diverged")] {
            assert_eq!(
                line("ahead", green, at).as_deref(),
                Some("PENDING no green t.yml run on main at 0a1b2c3 or later yet")
            );
        }
    }

    #[test]
    fn a_commit_off_the_branch_or_no_such_workflow_is_dead() {
        for on in ["behind", "diverged", "404"] {
            assert_eq!(
                line(on, "beef", "identical").as_deref(),
                Some("DEAD 0a1b2c3 is not on main of o/r")
            );
        }
        assert_eq!(
            line("identical", "404", "").as_deref(),
            Some("DEAD o/r has no workflow t.yml")
        );
    }

    #[test]
    fn an_unlisted_checkout_is_githubs_and_an_unread_forge_is_neither() {
        let read = [0, 1, 2, 3, -1].map(on_github);
        assert_eq!(read, [Some(false), Some(true), Some(true), None, None]);
    }

    #[test]
    fn a_read_that_fails_says_nothing() {
        assert_eq!(line("fail", "beef", "ahead"), None);
        assert_eq!(line("ahead", "fail", "ahead"), None);
        assert_eq!(line("ahead", "beef", "fail"), None);
    }
}
