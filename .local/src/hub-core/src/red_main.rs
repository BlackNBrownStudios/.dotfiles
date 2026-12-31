//! Main read red from the merge queue's own runs in the case ledger (`cases`): `hub-cases
//! red-main`, which agent-land's red-main gate asks before it enqueues a PR (ar-10273).
//!
//! With main red, every queue head fails in turn and each failure cancels and rebuilds the entries
//! behind it (2026-12-17: two red mains made all 17 failed queue runs of the day). A test reads red
//! when it failed on the queue runs of two different PRs built on one base sha, and clears when a
//! later run on the base branch (a queue run, a push or the schedule) passed it, or when two later
//! runs ran its file in its tier with no failure and no result of that name: the fix renamed,
//! deleted or skipped it, so no run can ever pass it (2026-12-30: #7767 renamed the test it fixed,
//! and the old name held every PR). Two, as for a red: one run may have cut the test short. A red
//! whose file the fix deleted or renamed clears on one later run of its tier that ran no file of that
//! name, once git shows the base deleted or renamed it since the red's base sha (`Gone`): with no
//! file left, no run can ever show the file clean, and the ledger alone cannot tell a deleted file
//! from one a run skipped. Any
//! later run, not only one on a newer base: the fix PR's own queue run sits on the red base, and
//! nothing else enqueues meanwhile; the schedule's full suite, every three hours, passes a test no
//! queue run picks. A queue entry is built on the group ahead of it, so the entries a broken head
//! takes down each have their own base: two PRs on one base are two heads, each built on main
//! itself (the ledger of 2026-12-17). A red the ledger never sees cleared ends with the window.
//!
//! A PR is the fix and is not held when it changes the red test's file or its subject (`fixes`), or
//! when its own pull_request run passed the test after the red began: that run tested the PR on a
//! main that held the red (`passed_since`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::cases::{self, Row};

/// How far back a red is read, hours: a backstop on a hold no pass in the ledger clears. The two red
/// mains of 2026-12-17 lasted 45 and 43 minutes.
pub const WINDOW_HOURS: i64 = 6; // mechanism: a stale-ledger backstop 8x the longest red seen, not a tuning knob (--hours)

/// One test red on main.
#[derive(Debug, Clone, PartialEq)]
pub struct Red {
    /// The test file's name, without the shard's path (`fleet_bench_kpi.bats`).
    pub file: String,
    pub test: String,
    /// The tiers it failed in: two tiers may each hold a file of one name.
    pub tiers: BTreeSet<String>,
    /// The base sha its failures were built on.
    pub base: String,
    /// The PRs whose queue runs failed it there, ascending.
    pub prs: Vec<u64>,
    /// The start of the first failing run, unix seconds.
    pub from: i64,
    /// The start of the last failing run, unix seconds.
    pub at: i64,
}

impl Red {
    pub fn line(&self) -> String {
        let prs: Vec<String> = self.prs.iter().map(|p| format!("#{p}")).collect();
        format!(
            "{}: {} failed on the merge queue runs of {} built on {}",
            self.file,
            self.test,
            prs.join(", "),
            &self.base[..self.base.len().min(8)]
        )
    }
}

/// The PR and base sha of a queue run's branch `gh-readonly-queue/<base>/pr-<n>-<sha>`.
fn queue_ref<'a>(branch: &'a str, base: &str) -> Option<(u64, &'a str)> {
    let rest = branch
        .strip_prefix("gh-readonly-queue/")?
        .strip_prefix(base)?
        .strip_prefix("/pr-")?;
    let (n, sha) = rest.split_once('-')?;
    Some((n.parse().ok()?, sha))
}

/// A row's test: its file's name and the test's name. A shard writes the class as the path it ran
/// the file from (`/work/tests/unit/x/y.bats`, `x/y.bats`, `y.bats`), so only the name is kept.
pub(crate) fn test_of(r: &Row) -> (String, String) {
    let file = r.class.rsplit('/').next().unwrap_or(&r.class).to_string();
    let name = r
        .fullname
        .strip_prefix(r.class.as_str())
        .and_then(|n| n.strip_prefix('.'))
        .unwrap_or(&r.fullname)
        .to_string();
    (file, name)
}

/// Whether a run on `base` tested main: a queue run, or a run of the branch itself.
pub(crate) fn on_base(r: &Row, base: &str) -> bool {
    on_main(r, base) || (r.event == "merge_group" && queue_ref(&r.branch, base).is_some())
}

/// Whether a run is a push, schedule or dispatch run of the branch `base` itself.
pub(crate) fn on_main(r: &Row, base: &str) -> bool {
    matches!(r.event.as_str(), "push" | "schedule" | "workflow_dispatch") && r.branch == base
}

/// The test files' names the base deleted or renamed since a sha (`gone_since`); empty when unknown.
pub type Gone<'a> = &'a dyn Fn(&str) -> BTreeSet<String>;

/// The names of the files `git diff --name-status -M --diff-filter=DR` deleted or renamed away:
/// `D\tpath` and `R<score>\told\tnew`, each its old path's name.
pub fn gone_files(name_status: &str) -> BTreeSet<String> {
    name_status
        .lines()
        .filter_map(|l| {
            let mut cols = l.split('\t');
            let status = cols.next()?;
            (status == "D" || status.starts_with('R')).then_some(())?;
            let old = cols.next()?;
            Some(old.rsplit('/').next().unwrap_or(old).to_string())
        })
        .filter(|n| !n.is_empty())
        .collect()
}

/// The files the base `tip` (`origin/main`) deleted or renamed since `sha`, by git in the checkout
/// `dir`; empty when git cannot say (a sha this clone lacks), so the red stays.
pub fn gone_since(dir: &Path, tip: &str, sha: &str) -> BTreeSet<String> {
    fleet_base::output(
        std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "diff",
                "--name-status",
                "-M",
                "--diff-filter=DR",
                sha,
                tip,
                "--",
            ])
            .stderr(std::process::Stdio::null()),
    )
    .ok()
    .filter(|o| o.status.success())
    .map(|o| gone_files(&String::from_utf8_lossy(&o.stdout)))
    .unwrap_or_default()
}

/// One test's failures on one base sha: PR -> its first and last failing start.
type Failures = BTreeMap<u64, (i64, i64)>;

/// The tests red on `base` in `rows` started at or after `since`; `gone` names the files deleted or
/// renamed since a red's base sha.
pub fn reds(rows: &[Row], base: &str, since: i64, gone: Gone) -> Vec<Red> {
    let mut failed: BTreeMap<(String, String, String), Failures> = BTreeMap::new();
    for r in rows
        .iter()
        .filter(|r| r.started >= since && r.result == "failed")
    {
        let Some((pr, sha)) = (r.event == "merge_group")
            .then(|| queue_ref(&r.branch, base))
            .flatten()
        else {
            continue;
        };
        let (file, name) = test_of(r);
        let span = failed
            .entry((file, name, sha.to_string()))
            .or_default()
            .entry(pr)
            .or_insert((r.started, r.started));
        *span = (span.0.min(r.started), span.1.max(r.started));
    }
    let mut out: Vec<Red> = failed
        .into_iter()
        .filter(|(_, prs)| prs.len() >= 2)
        .map(|((file, name, sha), prs)| Red {
            from: prs.values().map(|s| s.0).min().unwrap_or(0),
            at: prs.values().map(|s| s.1).max().unwrap_or(0),
            prs: prs.into_keys().collect(),
            tiers: rows
                .iter()
                .filter(|r| r.started >= since && r.result == "failed" && on_base(r, base))
                .filter(|r| test_of(r) == (file.clone(), name.clone()))
                .map(|r| r.tier.clone())
                .collect(),
            file,
            test: name,
            base: sha,
        })
        .filter(|red| !cleared(rows, red, base, gone))
        .collect();
    // one red a test: the newest base's
    out.sort_by(|a, b| (&a.file, &a.test, b.at).cmp(&(&b.file, &b.test, a.at)));
    out.dedup_by(|b, a| a.file == b.file && a.test == b.test);
    out
}

/// Later runs of the red's file, clean and without the test, that show it renamed, deleted or skipped.
const GONE_RUNS: usize = 2; // mechanism: the two runs a red takes, not a tuning knob

/// Whether runs on `base` started after the red's last failure show it over: one passed the test, or
/// `GONE_RUNS` ran the file in the red's tier with no failure, all of them after the test last failed
/// on any base. The ledger keeps no skipped or cut case, so a clean run without a row of the test
/// means it is gone, or that run lost it. Or one later run of the red's tier ran no file of its name
/// and `gone` says the base deleted or renamed that file since the red's base sha.
fn cleared(rows: &[Row], red: &Red, base: &str, gone: Gone) -> bool {
    // each later run of the file in that tier: its start, and whether all of it passed
    let mut runs: BTreeMap<u64, (i64, bool)> = BTreeMap::new();
    // each later run of the red's tier: its start, and whether it ran a file of the red's name
    let mut tier_runs: BTreeMap<u64, (i64, bool)> = BTreeMap::new();
    let mut failed_at = red.at;
    for r in rows {
        if r.started <= red.at || !on_base(r, base) {
            continue;
        }
        let (file, name) = test_of(r);
        if red.tiers.contains(&r.tier) {
            tier_runs.entry(r.run).or_insert((r.started, false)).1 |= file == red.file;
        }
        if file != red.file {
            continue;
        }
        let passed = r.result == "passed";
        if name == red.test {
            if passed {
                return true;
            }
            failed_at = failed_at.max(r.started);
        }
        if red.tiers.contains(&r.tier) {
            runs.entry(r.run).or_insert((r.started, true)).1 &= passed;
        }
    }
    let renamed = |&(at, clean): &(i64, bool)| clean && at > failed_at;
    if runs.into_values().filter(renamed).count() >= GONE_RUNS {
        return true;
    }
    tier_runs
        .into_values()
        .any(|(at, ran)| !ran && at > failed_at)
        && gone(&red.base).contains(&red.file)
}

fn stem(file: &str) -> String {
    let f = file.rsplit('/').next().unwrap_or(file);
    let s = f.split_once('.').map_or(f, |(s, _)| s);
    s.to_ascii_lowercase().replace('-', "_")
}

/// Whether a PR changing `path` is the red's fix: it changes the test file, or its subject, a file
/// whose stem the test file's stem starts with (`fleet-bench` for `fleet_bench_kpi.bats`) or one the
/// test's name mentions (`rust-inputs.txt`).
pub fn fixes(red: &Red, path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.is_empty() {
        return false;
    }
    let (test, subject) = (stem(&red.file), stem(name));
    name == red.file
        || (subject.len() >= 3 && (test == subject || test.starts_with(&format!("{subject}_"))))
        || (name.contains('.') && red.test.contains(name))
}

/// The rows of `repo`'s ledger files written in the last `hours`: a run's file is written once it
/// finished, so an older file holds only older runs.
pub fn recent_rows(root: &Path, repo: &str, hours: i64) -> Result<Vec<Row>, String> {
    let cut = SystemTime::now() - Duration::from_secs(hours.max(0) as u64 * 3600);
    let mut rows = Vec::new();
    for f in cases::files(root, repo) {
        let fresh = std::fs::metadata(&f)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t >= cut);
        if fresh {
            rows.extend(cases::read_file(&f)?);
        }
    }
    Ok(rows)
}

/// Whether a pull_request run of the PR branch `head` passed the red's test at or after the red
/// began: the run tested the PR merged onto a main that already held the red.
pub fn passed_since(rows: &[Row], red: &Red, head: &str) -> bool {
    !head.is_empty()
        && rows.iter().any(|r| {
            r.event == "pull_request"
                && r.branch == head
                && r.result == "passed"
                && r.started >= red.from
                && test_of(r) == (red.file.clone(), red.test.clone())
        })
}

/// The reds of `repo`'s main that none of `files` fixes and the PR branch `head` has not passed.
pub fn held(
    rows: &[Row],
    base: &str,
    since: i64,
    files: &BTreeSet<String>,
    head: &str,
    gone: Gone,
) -> Vec<Red> {
    reds(rows, base, since, gone)
        .into_iter()
        .filter(|red| !files.iter().any(|p| fixes(red, p)) && !passed_since(rows, red, head))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "d72bc04c8e9d8f960d77018ed9896c1abae34750";
    const NEWER: &str = "5e0ca85605181871e7c8ba7b42dfff1e1f196b34";
    const KPI: &str = "kpi: a dark host leaves worktrees_held unreadable";

    /// A base that deleted or renamed no file.
    fn none(_: &str) -> BTreeSet<String> {
        BTreeSet::new()
    }

    /// A queue run's row of PR `pr` on base `sha`, started at `t`, the class given as `class`.
    fn queue(pr: u64, sha: &str, t: i64, class: &str, name: &str, result: &str) -> Row {
        Row {
            run: t as u64,
            attempt: 1,
            started: t,
            event: "merge_group".into(),
            branch: format!("gh-readonly-queue/main/pr-{pr}-{sha}"),
            class: class.into(),
            fullname: format!("{class}.{name}"),
            result: result.into(),
            ..Row::default()
        }
    }

    fn kpi(pr: u64, sha: &str, t: i64, class: &str, result: &str) -> Row {
        queue(pr, sha, t, class, KPI, result)
    }

    #[test]
    fn two_queue_heads_failing_one_test_on_one_base_read_red_and_name_it() {
        // the class path differs by shard, as in the ledger of 2026-12-17
        let rows = [
            kpi(
                6060,
                BASE,
                100,
                "/work/tests/unit/fleet_bench/fleet_bench_kpi.bats",
                "failed",
            ),
            kpi(5930, BASE, 200, "fleet_bench_kpi.bats", "failed"),
        ];
        let red = reds(&rows, "main", 0, &none);
        assert_eq!(red.len(), 1, "{red:?}");
        assert_eq!(red[0].file, "fleet_bench_kpi.bats");
        assert_eq!(red[0].test, KPI);
        assert_eq!(red[0].prs, vec![5930, 6060]);
        assert_eq!(red[0].at, 200);
        assert!(red[0].line().contains(KPI), "{}", red[0].line());
        assert!(red[0].line().contains("#5930, #6060"), "{}", red[0].line());
    }

    #[test]
    fn a_single_failure_or_one_pr_failing_twice_does_not_read_red() {
        let one = [kpi(6060, BASE, 100, "fleet_bench_kpi.bats", "failed")];
        assert!(reds(&one, "main", 0, &none).is_empty());
        let same_pr = [
            kpi(6060, BASE, 100, "fleet_bench_kpi.bats", "failed"),
            kpi(6060, BASE, 300, "fleet_bench_kpi.bats", "failed"),
        ];
        assert!(reds(&same_pr, "main", 0, &none).is_empty());
    }

    #[test]
    fn failures_on_two_bases_or_another_branch_do_not_read_red() {
        let bases = [
            kpi(6060, BASE, 100, "fleet_bench_kpi.bats", "failed"),
            kpi(5930, NEWER, 200, "fleet_bench_kpi.bats", "failed"),
        ];
        assert!(reds(&bases, "main", 0, &none).is_empty());
        assert!(reds(
            &[bases[0].clone(), kpi(5930, BASE, 200, "x.bats", "failed")],
            "main",
            0,
            &none
        )
        .is_empty());
        let mut pr_run = kpi(5930, BASE, 200, "fleet_bench_kpi.bats", "failed");
        pr_run.event = "pull_request".into();
        assert!(reds(&[bases[0].clone(), pr_run], "main", 0, &none).is_empty());
        assert!(reds(
            &[
                bases[0].clone(),
                kpi(5930, BASE, 200, "fleet_bench_kpi.bats", "failed")
            ],
            "release",
            0,
            &none
        )
        .is_empty());
    }

    #[test]
    fn two_later_clean_runs_of_the_file_without_the_test_clear_a_renamed_one() {
        let file = "notes_find.bats";
        let row = |pr, t, name: &str, result: &str, tier: &str| Row {
            tier: tier.into(),
            ..queue(pr, NEWER, t, file, name, result)
        };
        let red = [100, 200].map(|t| Row {
            tier: "ui".into(),
            ..queue(t as u64, BASE, t, file, KPI, "failed")
        });
        let with = |more: &[Row]| reds(&[&red[..], more].concat(), "main", 0, &none).len();
        let new = |t, result| row(6070, t, "its new name", result, "ui");
        let clean = [new(300, "passed"), new(400, "passed")];
        assert_eq!(with(&clean), 0, "the fix renamed the test");
        assert_eq!(with(&clean[..1]), 1, "one run may have cut the test short");
        let early = [new(150, "passed"), new(300, "passed")];
        assert_eq!(with(&early), 1, "an earlier run says nothing");
        let bad = [new(300, "passed"), new(400, "failed")];
        assert_eq!(with(&bad), 1, "the file still fails");
        let still = [row(6070, 500, KPI, "failed", "ui")];
        assert_eq!(
            with(&[&clean[..], &still].concat()),
            1,
            "a later run shows the test is still there and red"
        );
        let after = [new(600, "passed"), new(700, "passed")];
        assert_eq!(
            with(&[&still[..], &after].concat()),
            0,
            "two clean runs after that failure"
        );
        let twin = [300, 400].map(|t| row(6070, t, "x", "passed", "integ"));
        assert_eq!(with(&twin), 1, "another tier's file of the same name");
        let pr_runs = clean.clone().map(|r| Row {
            event: "pull_request".into(),
            ..r
        });
        assert_eq!(with(&pr_runs), 1, "a PR's own run is not main");
    }

    #[test]
    fn a_later_pass_clears_the_red_and_an_earlier_one_does_not() {
        let mut rows = vec![
            kpi(6060, BASE, 100, "fleet_bench_kpi.bats", "failed"),
            kpi(5930, BASE, 200, "fleet_bench_kpi.bats", "failed"),
            kpi(6020, BASE, 50, "fleet_bench_kpi.bats", "passed"),
        ];
        assert_eq!(
            reds(&rows, "main", 0, &none).len(),
            1,
            "a pass before the failures is no clear"
        );
        rows.push(kpi(
            6061,
            NEWER,
            300,
            "/work/tests/unit/fleet_bench/fleet_bench_kpi.bats",
            "passed",
        ));
        assert!(
            reds(&rows, "main", 0, &none).is_empty(),
            "a pass on a newer base clears it"
        );
        // the fix PR's own queue run, on the red base, clears it too
        rows.pop();
        rows.push(kpi(6057, BASE, 300, "fleet_bench_kpi.bats", "passed"));
        assert!(reds(&rows, "main", 0, &none).is_empty());
        // a pull_request run's pass is not main's
        rows.pop();
        let mut pr_run = kpi(6057, BASE, 300, "fleet_bench_kpi.bats", "passed");
        pr_run.event = "pull_request".into();
        rows.push(pr_run);
        assert_eq!(reds(&rows, "main", 0, &none).len(), 1);
    }

    #[test]
    fn failures_before_the_window_do_not_read_red() {
        let rows = [
            kpi(6060, BASE, 100, "fleet_bench_kpi.bats", "failed"),
            kpi(5930, BASE, 200, "fleet_bench_kpi.bats", "failed"),
        ];
        assert!(reds(&rows, "main", 150, &none).is_empty());
    }

    #[test]
    fn a_pr_changing_the_test_file_or_its_subject_is_not_held() {
        let rows = [
            kpi(6060, BASE, 100, "fleet_bench_kpi.bats", "failed"),
            kpi(5930, BASE, 200, "fleet_bench_kpi.bats", "failed"),
        ];
        // the reds still held when the PR changes FILES
        let n = |files: &[&str]| {
            let set = files.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
            held(&rows, "main", 0, &set, "", &none).len()
        };
        assert_eq!(n(&["docs/x.md", ".local/bin/agent-land"]), 1);
        assert_eq!(n(&["tests/unit/fleet_bench/fleet_bench_kpi.bats"]), 0);
        assert_eq!(n(&[".local/src/fleet-bench/fleet-bench"]), 0);
        assert_eq!(n(&[".local/src/fleet/src/lib.rs"]), 1);
        assert_eq!(n(&[".local/bin/fleet-benchmark"]), 1);
        let named = Red {
            tiers: BTreeSet::new(),
            file: "pick_part3.bats".into(),
            test: "rust-inputs.txt lists every outside path a crate reads".into(),
            base: BASE.into(),
            prs: vec![6030, 6032],
            from: 1,
            at: 1,
        };
        assert!(fixes(&named, "tests/rust-inputs.txt"));
        assert!(fixes(&named, "tests/pick.awk"));
        assert!(!fixes(&named, "tests/lint.sh"));
    }

    #[test]
    fn a_pr_whose_own_run_passed_the_test_after_the_red_began_is_not_held() {
        let pr_run = |branch: &str, t: i64, result: &str| Row {
            event: "pull_request".into(),
            branch: branch.into(),
            ..kpi(0, BASE, t, "/work/tests/unit/fleet_bench_kpi.bats", result)
        };
        let fix = ".local/src/fleet/src/lib.rs";
        let no_files = BTreeSet::new();
        let red = vec![
            kpi(6060, BASE, 100, "fleet_bench_kpi.bats", "failed"),
            kpi(5930, BASE, 200, "fleet_bench_kpi.bats", "failed"),
        ];
        // the reds still held with one pull_request run on BRANCH at T, asked for HEAD
        let n = |branch: &str, t: i64, result: &str, head: &str| {
            let rows = [red.clone(), vec![pr_run(branch, t, result)]].concat();
            held(&rows, "main", 0, &no_files, head, &none).len()
        };
        // the fix lives in a file no name matches; its own run on the red main passed the test
        assert_eq!(n("agent-3-fix", 150, "passed", "agent-3-fix"), 0);
        // controls: a pass before the red began, another branch's pass, a failed run, no head
        assert_eq!(n("agent-3-fix", 50, "passed", "agent-3-fix"), 1);
        assert_eq!(n("agent-9-x", 150, "passed", "agent-3-fix"), 1);
        assert_eq!(n("agent-3-fix", 150, "failed", "agent-3-fix"), 1);
        assert_eq!(n("", 150, "passed", ""), 1);
        assert!(!fixes(&reds(&red, "main", 0, &none)[0], fix));
    }

    const GONE_FILE: &str = "artifact_download_action.bats";

    /// The reds left with a red of `GONE_FILE` in tier ui, `more` rows and `gone`.
    fn gone_reds(more: &[Row], gone: Gone) -> usize {
        let red = [100, 200].map(|t| Row {
            tier: "ui".into(),
            ..queue(t as u64, BASE, t, GONE_FILE, KPI, "failed")
        });
        reds(&[&red[..], more].concat(), "main", 0, gone).len()
    }

    /// A passing main run at `t` of a file other than `GONE_FILE` in `tier`.
    fn other_file(t: i64, tier: &str) -> Row {
        Row {
            tier: tier.into(),
            ..queue(6070, NEWER, t, "notes_find.bats", "x", "passed")
        }
    }

    /// The `gone` of a base that deleted or renamed, since BASE, the files `name_status` names.
    fn gone_by(name_status: &str) -> impl Fn(&str) -> BTreeSet<String> {
        let names = gone_files(name_status);
        move |sha: &str| {
            if sha == BASE {
                names.clone()
            } else {
                BTreeSet::new()
            }
        }
    }

    const DELETED: &str = "M\ttests/unit/lint.sh\nD\ttests/unit/ci/artifact_download_action.bats\n";

    #[test]
    fn a_red_whose_file_the_fix_deleted_or_renamed_clears_on_a_later_run_of_its_tier() {
        let later = [other_file(300, "ui")];
        assert_eq!(
            gone_reds(&later, &gone_by(DELETED)),
            0,
            "the fix deleted the file"
        );
        let renamed =
            "R087\ttests/unit/ci/artifact_download_action.bats\ttests/unit/ci/fetch.bats\n";
        assert_eq!(
            gone_reds(&later, &gone_by(renamed)),
            0,
            "the fix renamed the file"
        );
        assert_eq!(
            gone_reds(&later, &none),
            1,
            "skipped, with no delete or rename in the fix"
        );
        assert!(gone_files("M\ta.bats\nA\tb.bats\n").is_empty());
    }

    #[test]
    fn a_deleted_file_stays_red_until_a_later_main_run_of_its_tier_ran_no_file_of_that_name() {
        let deleted = gone_by(DELETED);
        assert_eq!(
            gone_reds(&[], &deleted),
            1,
            "no later run shows it gone from main"
        );
        let integ = [other_file(300, "integ")];
        assert_eq!(gone_reds(&integ, &deleted), 1, "another tier says nothing");
        let early = [other_file(150, "ui")];
        assert_eq!(
            gone_reds(&early, &deleted),
            1,
            "an earlier run says nothing"
        );
        let twin = Row {
            tier: "ui".into(),
            ..queue(6070, NEWER, 300, GONE_FILE, "y", "passed")
        };
        let twin = [other_file(300, "ui"), twin];
        assert_eq!(
            gone_reds(&twin, &deleted),
            1,
            "a file of that name still ran in the tier"
        );
        let pr_run = Row {
            event: "pull_request".into(),
            ..other_file(300, "ui")
        };
        assert_eq!(
            gone_reds(&[pr_run], &deleted),
            1,
            "a PR's own run is not main"
        );
    }

    #[test]
    fn gone_since_reads_the_deletes_and_renames_git_shows_since_a_sha() {
        let dir = std::env::temp_dir().join(format!("red-main-git-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("t")).unwrap();
        let git = |args: &[&str]| {
            let o = fleet_base::output(
                std::process::Command::new("git")
                    .arg("-C")
                    .arg(&dir)
                    .args([
                        "-c",
                        "user.name=t",
                        "-c",
                        "user.email=t@t",
                        "-c",
                        "commit.gpgsign=false",
                    ])
                    .args(args),
            )
            .unwrap();
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            String::from_utf8_lossy(&o.stdout).trim().to_string()
        };
        git(&["init", "-q"]);
        for (f, text) in [
            ("t/a.bats", "a\n"),
            ("t/b.bats", "b b b b\n"),
            ("t/c.bats", "c\n"),
        ] {
            std::fs::write(dir.join(f), text).unwrap();
        }
        git(&["add", "."]);
        git(&["commit", "-qm", "one"]);
        let red_base = git(&["rev-parse", "HEAD"]);
        git(&["rm", "-q", "t/a.bats"]);
        git(&["mv", "t/b.bats", "t/renamed.bats"]);
        std::fs::write(dir.join("t/c.bats"), "c changed\n").unwrap();
        git(&["commit", "-qam", "two"]);
        let want: BTreeSet<String> = ["a.bats", "b.bats"].map(String::from).into();
        assert_eq!(gone_since(&dir, "HEAD", &red_base), want);
        assert!(gone_since(&dir, "HEAD", "0123456789abcdef0123456789abcdef01234567").is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn recent_rows_reads_the_ledger_written_in_the_window() {
        let root = std::env::temp_dir().join(format!("red-main-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = cases::repo_dir(&root, "o/r");
        std::fs::create_dir_all(&dir).unwrap();
        let text = format!("{}\n", kpi(6060, BASE, 100, "a.bats", "failed").to_line());
        let gz = fleet_base::spawn(
            std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("gzip -c > '{}'", dir.join("1-1.tsv.gz").display()))
                .stdin(std::process::Stdio::piped()),
        )
        .and_then(|mut c| {
            use std::io::Write;
            c.stdin.take().unwrap().write_all(text.as_bytes())?;
            c.wait()
        })
        .unwrap();
        assert!(gz.success());
        let rows = recent_rows(&root, "o/r", WINDOW_HOURS).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(test_of(&rows[0]), ("a.bats".to_string(), KPI.to_string()));
        assert!(recent_rows(&root, "o/none", WINDOW_HOURS)
            .unwrap()
            .is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
