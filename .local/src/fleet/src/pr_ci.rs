//! The one reading of a PR's `statusCheckRollup`, for everything that asks whether a PR is red:
//! this module's callers in Rust, and `agent-core pr-ci <verb>` (core_cli/pr_ci.rs) for the rest.
//!
//! [`Checks::read`] is the rollup with each check's older runs dropped. A new run of a workflow on
//! the same commit (a pull_request edit or a manual run, not a re-run attempt) is a new check suite,
//! and the rollup keeps the old one beside it: platform#1551's failed `Task line` stayed next to the
//! passing one 40s later and read CI red while `gh pr checks` was all green (2026-11-14). A check is
//! its workflow plus its name, and only its entries from the newest Actions run (the run id in
//! detailsUrl) count, so matrix shards that share a name all stay; a status or an entry with no run
//! id is kept as it is. A Forgejo status (`so_forgejo_checks`) comes with its run id in detailsUrl
//! and its context as its name, so each context counts only its newest run (ar-5884). A cancelled
//! matrix job that never expanded keeps its template name (`fast (${{ matrix.n }})`), which no newer
//! entry shares: it goes once an entry of a newer run of its workflow matches the template. A PR
//! opened and pushed to in the same second gets two pull_request runs on one head and concurrency
//! cancels the older (dotfiles#2437 runs 44346646978 and 44346649779, 2026-11-18, ar-3095). It can
//! also cancel the run with the higher id, so ids do not order such twins: [`outweighed`].
//!
//! What it leaves out is set in `defaults.conf` beside this file, which says why:
//! `PR_CI_NO_VERDICT` (workflows with no say on the PR) and `REVIEW_CONTEXT` (a review, not CI).
//! The gh reads beside the rollup (a red job's steps and failure annotations) are [`jobs`].

pub mod jobs;

use crate::clock::jq_epoch;
use crate::defaults::Defaults;
use crate::ere::{re_quote, Ere};
use crate::json::{self, field, Value};

/// The words of a finished check that is red.
const RED: [&str; 5] = ["FAIL", "ERROR", "CANCEL", "TIMED_OUT", "ACTION_REQUIRED"];
/// The words of one still running; an empty conclusion is one too.
const RUNNING: [&str; 4] = ["PENDING", "QUEUED", "IN_PROGRESS", "EXPECTED"];
/// The words of a job the runners cut.
const CUT: [&str; 2] = ["CANCEL", "TIMED_OUT"];

fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

/// The settings' one home: each key's default and why.
const DEFAULTS: Defaults = Defaults(include_str!("pr_ci/defaults.conf"));

/// The settings of the reading (`defaults.conf`, which says why each is there): from the environment when set, an
/// empty one included, which turns its rule off, else the file's own value.
#[derive(Default)]
pub struct Settings {
    /// PR_CI_NO_VERDICT: an ERE over the workflow names whose checks are left out.
    pub no_verdict: String,
    /// REVIEW_CONTEXT: the commit status that is a review and no check.
    pub review: Option<String>,
    /// PR_CI_HOOK_CUT_S: the seconds a job ran for a `pullCut: "hook"` to count as a cut.
    pub hook_cut_s: String,
    /// PR_CI_REGATE: an ERE over a red job's failure lines that marks the merge gate's own re-gate.
    pub regate: String,
    /// PR_CI_PULL_CUT: an ERE over a red job's failure lines that marks a cut the runners made.
    pub pull_cut: String,
    /// PR_CI_HOOK_CUT: an ERE over a red job's failure lines, the container hook's cut exec.
    pub hook_cut: String,
    /// PR_CI_EXEC_CUT: an ERE over a red job's failure lines, the hook's exec the kubelet never answered.
    pub exec_cut: String,
    /// PR_CI_HOOK_CUT_SLACK: the seconds past a whole minute a hook-only job's failed step may run and still be cut.
    pub hook_cut_slack: String,
}

impl Settings {
    pub fn from_env() -> Settings {
        Settings::of(|k| std::env::var(k).ok())
    }

    fn of(var: impl Fn(&str) -> Option<String>) -> Settings {
        let own = |k: &str| DEFAULTS.of(k).unwrap_or_default();
        let set = |k: &str| var(k).unwrap_or_else(|| own(k));
        Settings {
            no_verdict: set("PR_CI_NO_VERDICT"),
            review: Some(set("REVIEW_CONTEXT")),
            hook_cut_s: set("PR_CI_HOOK_CUT_S"),
            regate: set("PR_CI_REGATE"),
            pull_cut: set("PR_CI_PULL_CUT"),
            hook_cut: set("PR_CI_HOOK_CUT"),
            exec_cut: set("PR_CI_EXEC_CUT"),
            hook_cut_slack: var("PR_CI_HOOK_CUT_SLACK")
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| own("PR_CI_HOOK_CUT_SLACK")),
        }
    }
}

/// A PR's checks that count, in the order the readings print them: by workflow and name, then the
/// ones with no run.
pub struct Checks<'a> {
    checks: Vec<&'a Value>,
    hook_cut_s: &'a str,
}

/// A check's conclusion, or a status's state; an empty conclusion (still running) stays empty.
fn outcome(check: &Value) -> &str {
    match check.at("conclusion") {
        Value::Null | Value::Bool(false) => field(check, "state"),
        c => c.as_str().unwrap_or(""),
    }
}

/// The digits after the first `marker` in a check's detailsUrl that has some.
fn url_id<'a>(check: &'a Value, marker: &str) -> Option<&'a str> {
    let url = field(check, "detailsUrl");
    url.match_indices(marker).find_map(|(at, _)| {
        let rest = &url[at + marker.len()..];
        let end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        (end > 0).then(|| &rest[..end])
    })
}

/// The Actions run a check came from.
fn run_of(check: &Value) -> Option<u64> {
    url_id(check, "/actions/runs/")?.parse().ok()
}

fn is_red(check: &Value) -> bool {
    has(outcome(check), &RED)
}

fn cancelled(check: &Value) -> bool {
    field(check, "conclusion").contains("CANCEL")
}

/// A matrix job that never expanded kept its template name.
fn unexpanded(check: &Value) -> bool {
    field(check, "name").contains("${{")
}

/// Whether a check is the job `of`: of its workflow and by its name, or by a name that an
/// unexpanded one's template matches once the matrix expands.
fn same_job(of: &Value) -> impl Fn(&Value) -> bool + '_ {
    let name = field(of, "name");
    let template = unexpanded(of).then(|| {
        let held = Ere::new("[$][{][{][^}]*[}][}]").replace(name, "\u{1}", true);
        let pat = re_quote(&held).replace('\u{1}', ".+");
        Ere::new(&format!("^{pat}$"))
    });
    move |c| {
        c.at("workflowName") == of.at("workflowName")
            && match &template {
                Some(t) => t.is_match(field(c, "name")),
                None => field(c, "name") == name,
            }
    }
}

/// A red that is no verdict of its own, since a twin run of its workflow on the head has the say
/// (#6713's gate guard runs 50916519708 success, 50916521236 cancelled, ar-11108). Such a red is a
/// cancelled job, or a failure that started once its run's cuts were over (an aggregate); a failure
/// beside the cuts stands. It goes while another run has that job unfinished, and once another run
/// passed whole (every job green or skipped) with that job, started no earlier than the red. An
/// aggregate that run skipped counts (an `if: failure()` one). Without real start times the id
/// order decides.
fn outweighed(check: &Value, all: &[&Value]) -> bool {
    let failed = field(check, "conclusion") == "FAILURE";
    let Some(run) = run_of(check).filter(|_| failed || cancelled(check)) else {
        return false;
    };
    let cuts = all
        .iter()
        .filter(|o| cancelled(o) && run_of(o) == Some(run))
        .map(|o| o.at("completedAt").as_str().unwrap_or("~"));
    let from = field(check, "startedAt");
    if !cuts.max().is_some_and(|cut| !failed || from >= cut) {
        return false;
    }
    let twins: Vec<(u64, &Value)> = all
        .iter()
        .filter(|o| o.at("workflowName") == check.at("workflowName"))
        .filter_map(|o| Some((run_of(o)?, *o)))
        .filter(|(r, _)| *r != run)
        .collect();
    let same = same_job(check);
    let end = |c: &Value| field(c, "conclusion").to_string();
    if twins.iter().any(|(_, o)| end(o).is_empty() && same(o)) {
        return true;
    }
    let passed_whole = |run: u64| {
        let mut ends = twins.iter().filter(|(r, _)| *r == run).map(|(_, o)| end(o));
        ends.clone().any(|e| e == "SUCCESS")
            && ends.all(|e| ["SUCCESS", "SKIPPED", "NEUTRAL"].contains(&e.as_str()))
    };
    let speaks = |o: &Value| {
        let end = end(o);
        same(o)
            && field(o, "startedAt") >= from
            && (end == "SUCCESS" || (failed && end == "SKIPPED") || unexpanded(check))
    };
    from > "2000" && twins.iter().any(|(r, o)| speaks(o) && passed_whole(*r))
}

/// A cancelled check that leaves its job to another run's real red, one that ended once the cancel
/// had begun: concurrency can cancel the higher id (ar-11108), so the lower id's failure is the
/// verdict, never a runner cut (ar-11519). A cancel that began after that red ended is the newest.
fn hides_red(check: &Value, group: &[&Value]) -> bool {
    let from = Some(field(check, "startedAt"))
        .filter(|s| *s > "2000")
        .unwrap_or_else(|| field(check, "completedAt"));
    cancelled(check)
        && group.iter().any(|o| {
            run_of(o) != run_of(check)
                && is_red(o)
                && !cancelled(o)
                && field(o, "completedAt") >= from
        })
}

/// A FAILURE of a job that ran no step (`stepCount` 0, which jobs::steps adds; the rollup itself
/// has no steps): GitHub failed it having run none, most often a runner lost before the job began
/// (ar-8164). A container or services image that cannot start looks the same and costs its head's
/// one rerun first. The one home of the rule; [`job_unstarted`] applies it to a job's own facts.
fn no_step(conclusion: &str, steps: Option<f64>) -> bool {
    conclusion == "FAILURE" && steps == Some(0.0)
}

/// [`no_step`] over an Actions job's own facts (`{conclusion, steps}`, as fleet-sessions' job_facts
/// keeps them): it failed having run no step, a missing step list being none (ar-8513).
pub fn job_unstarted(facts: &Value) -> bool {
    let steps = facts.at("steps").items().len() as f64;
    no_step(
        &field(facts, "conclusion").to_ascii_uppercase(),
        Some(steps),
    )
}

/// Seconds a check ran, 0 when its times do not read.
fn ran_s(check: &Value) -> i64 {
    let at = |k: &str| jq_epoch(field(check, k));
    match (at("startedAt"), at("completedAt")) {
        (Some(from), Some(to)) => to - from,
        _ => 0,
    }
}

impl<'a> Checks<'a> {
    /// The checks of a PR's JSON that count. Fails on what is no PR's JSON, and on a
    /// PR_CI_NO_VERDICT that is no ERE.
    pub fn read(pr: &'a Value, set: &'a Settings) -> Result<Checks<'a>, String> {
        if !matches!(pr, Value::Obj(_)) {
            return Err("not a PR's JSON".into());
        }
        let rollup = pr.at("statusCheckRollup");
        if rollup.truthy() && !matches!(rollup, Value::Arr(_)) {
            return Err("its statusCheckRollup is no list".into());
        }
        let skip = (!set.no_verdict.is_empty()).then(|| Ere::new(&set.no_verdict));
        if skip.as_ref().is_some_and(|e| !e.ok()) {
            return Err(format!("PR_CI_NO_VERDICT '{}' is no ERE", set.no_verdict));
        }
        let counted = rollup.items().iter().filter(|c| {
            let muted = skip
                .as_ref()
                .is_some_and(|e| e.is_match(field(c, "workflowName")));
            let review = c.at("context").as_str().is_some()
                && c.at("context").as_str() == set.review.as_deref();
            !muted && !review
        });
        let every: Vec<&Value> = counted.collect();
        let (ran, plain): (Vec<&Value>, Vec<&Value>) = every
            .iter()
            .copied()
            .filter(|c| !outweighed(c, &every))
            .partition(|c| run_of(c).is_some());
        let same = |c: &&Value| {
            Value::Arr(vec![
                Value::Str(field(c, "workflowName").into()),
                Value::Str(field(c, "name").into()),
            ])
        };
        let mut all: Vec<&Value> = Vec::new();
        for group in json::group_by(ran, same) {
            let newest = group
                .iter()
                .filter(|c| !hides_red(c, &group))
                .filter_map(|c| run_of(c))
                .max();
            all.extend(group.into_iter().filter(|c| run_of(c) == newest));
        }
        all.extend(plain);
        let expanded = |c: &Value| {
            let Some(run) = run_of(c).filter(|_| cancelled(c) && unexpanded(c)) else {
                return false;
            };
            let same = same_job(c);
            all.iter()
                .any(|o| run_of(o).is_some_and(|r| r > run) && same(o))
        };
        Ok(Checks {
            checks: all.iter().copied().filter(|c| !expanded(c)).collect(),
            hook_cut_s: &set.hook_cut_s,
        })
    }

    /// NONE, PENDING, FAIL or PASS: red only once every check has finished.
    pub fn ci(&self) -> &'static str {
        let mut all = self.checks.iter().map(|c| outcome(c));
        if self.checks.is_empty() {
            "NONE"
        } else if all.clone().any(|c| c.is_empty() || has(c, &RUNNING)) {
            "PENDING"
        } else if all.any(|c| has(c, &RED)) {
            "FAIL"
        } else {
            "PASS"
        }
    }

    fn reds(&self) -> impl Iterator<Item = &'a Value> + '_ {
        self.checks.iter().copied().filter(|c| is_red(c))
    }

    /// The head has checks and none is red, one still running beside them or not ([`Checks::ci`]
    /// says red only once every check has finished): its run is worth waiting on (ar-10899).
    pub fn live(&self) -> bool {
        !self.checks.is_empty() && self.reds().next().is_none()
    }

    /// The red checks' Actions job ids, comma-separated, `-` for one that is not a job
    /// (fleet-sessions' gate_ci reads their steps for a gate-line-only red); `-` for no red.
    pub fn red(&self) -> String {
        dash(self.reds().map(|c| url_id(c, "/job/").unwrap_or("-")))
    }

    /// The Actions run ids of the red checks, comma-separated, `-` for none: what a rerun reruns.
    pub fn red_runs(&self) -> String {
        let runs: std::collections::BTreeSet<String> = self
            .reds()
            .filter_map(run_of)
            .map(|r| r.to_string())
            .collect();
        dash(runs.iter().map(String::as_str))
    }

    /// The red checks as agent-land reads them: `[{name, workflow, completedAt, link, bucket}]`,
    /// bucket `cancel` or `fail`, as `gh pr checks` names them.
    pub fn red_list(&self) -> Value {
        let nameless = Value::Str("check".into());
        let one = |c: &Value| {
            let bucket = if outcome(c).contains("CANCEL") {
                "cancel"
            } else {
                "fail"
            };
            Value::obj(vec![
                ("name", c.or("name", c.or("context", &nameless)).clone()),
                ("workflow", Value::Str(field(c, "workflowName").into())),
                ("completedAt", c.at("completedAt").clone()),
                ("link", c.at("detailsUrl").clone()),
                ("bucket", Value::Str(bucket.into())),
            ])
        };
        Value::Arr(self.reds().map(one).collect())
    }

    /// A FAILURE that carries pullCut (jobs::steps adds it): every failure annotation of the job is
    /// PR_CI_PULL_CUT's, the test image the registry did not serve, so the job stopped before any
    /// test ran (PR 5268 run 48233639630 spent fix-ci tries on it, ar-8724), or the fast shard's
    /// or a notes part's test step, or a binary job's build or upload step (ar-11447), cut at its own
    /// timeout-minutes, the guard since the job's stopped counting the pod's start and stop (ar-10263); or `"hook"`, the same cut on an ARC pod, which ends with
    /// PR_CI_HOOK_CUT's line alone and no runner "timed out" line, and only when the job ran
    /// PR_CI_HOOK_CUT_S or longer (ar-10623: #6377 run 50461303789, shards 16/64 and 20/64 at 600 s);
    /// one whose failed step ran whole minutes comes in as true (ar-11188, PR_CI_HOOK_CUT_SLACK).
    fn pull_cut(&self, check: &Value) -> Result<bool, String> {
        if outcome(check) != "FAILURE" {
            return Ok(false);
        }
        match check.at("pullCut") {
            Value::Bool(true) => Ok(true),
            Value::Str(s) if s == "hook" => {
                let guard: f64 = self
                    .hook_cut_s
                    .parse()
                    .map_err(|_| format!("PR_CI_HOOK_CUT_S '{}' is no number", self.hook_cut_s))?;
                Ok(ran_s(check) as f64 >= guard)
            }
            _ => Ok(false),
        }
    }

    /// The runners cut this red check: it concluded CANCELLED or TIMED_OUT (a job cut at its
    /// timeout-minutes on a starved node), ran no step, or stopped at a pull.
    fn cut(&self, check: &Value) -> Result<bool, String> {
        Ok(has(outcome(check), &CUT)
            || no_step(outcome(check), check.at("stepCount").as_f64())
            || self.pull_cut(check)?)
    }

    /// A FAIL that is the runners' and not the code's: every red check was cut, apart from one that
    /// started only after every cut check of its own run had finished, which is an aggregate reading
    /// its cancelled needs (dotfiles `gate`, needs: all). One other red beside them is a code red.
    /// On 2026-11-25 #3516, #3538 and #3576 read red with every job cancelled at ~617s on starved
    /// ARC runners, spent two fix-ci tries each and sat escalated with nothing to fix (fleet-dispatch
    /// own_parked_pr reruns them now).
    pub fn infra(&self) -> Result<bool, String> {
        if self.ci() != "FAIL" {
            return Ok(false);
        }
        let (mut cuts, mut rest) = (Vec::new(), Vec::new());
        for c in self.reds() {
            if self.cut(c)? {
                cuts.push(c);
            } else {
                rest.push(c);
            }
        }
        let after_its_cuts = |c: &Value| {
            let Some(run) = run_of(c) else { return false };
            // A cut with no end time is one still open: nothing started after it.
            let ends = cuts
                .iter()
                .filter(|o| run_of(o) == Some(run))
                .map(|o| o.at("completedAt").as_str().unwrap_or("~"));
            ends.max().is_some_and(|end| field(c, "startedAt") >= end)
        };
        Ok(!cuts.is_empty() && rest.into_iter().all(after_its_cuts))
    }
}

fn dash<'s>(ids: impl Iterator<Item = &'s str>) -> String {
    let ids: Vec<&str> = ids.collect();
    if ids.is_empty() {
        "-".into()
    } else {
        ids.join(",")
    }
}

/// One line on an item's PR, which fleet-dispatch settles by: `<state> <merge oid> <head oid> <ci>
/// <mergeable> <red runs> <red jobs>`, `-` for a missing oid or mergeable, ci as [`Checks::ci`] but
/// INFRA for a FAIL the runners caused, mergeable as gh reads it (MERGEABLE, CONFLICTING, UNKNOWN).
pub fn state_line(pr: &Value, set: &Settings) -> Result<String, String> {
    let checks = Checks::read(pr, set)?;
    let ci = if checks.infra()? {
        "INFRA"
    } else {
        checks.ci()
    };
    let or_dash = |v: &Value| if v.truthy() { v.text() } else { "-".into() };
    Ok([
        field(pr, "state").to_string(),
        or_dash(pr.at("mergeCommit").at("oid")),
        or_dash(pr.at("headRefOid")),
        ci.to_string(),
        or_dash(pr.at("mergeable")),
        checks.red_runs(),
        checks.red(),
    ]
    .join(" "))
}

/// A `gh pr list` answer with each PR's `ci` added to it.
pub fn list_with_ci(prs: &Value, set: &Settings) -> Result<Value, String> {
    let Value::Arr(prs) = prs else {
        return Err("not a list of PRs".into());
    };
    let one = |pr: &Value| {
        let ci = Checks::read(pr, set)?.ci();
        let mut pr = pr.clone();
        pr.put("ci", Value::Str(ci.into()));
        Ok(pr)
    };
    Ok(Value::Arr(
        prs.iter().map(one).collect::<Result<_, String>>()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// defaults.conf's own settings, which a caller with nothing in its environment reads (fleet-sessions).
    pub(super) fn settings() -> Settings {
        Settings::of(|_| None)
    }

    #[test]
    fn with_none_set_the_libs_own_settings_hold_and_a_set_one_wins_even_empty() {
        let own = settings();
        assert_eq!(own.no_verdict, "^Drop closed gates$");
        assert_eq!(own.review.as_deref(), Some("review"));
        assert_eq!(own.hook_cut_s, "600");
        assert_eq!(own.regate, "^re-gate:[ ]");
        assert_eq!(own.hook_cut_slack, "5");
        for ere in [&own.regate, &own.pull_cut, &own.hook_cut, &own.exec_cut] {
            assert!(!ere.is_empty() && Ere::new(ere).ok(), "{ere}");
        }
        let off = Settings::of(|k| (k == "PR_CI_NO_VERDICT").then(String::new));
        assert_eq!(off.no_verdict, "");
        assert_eq!(off.review.as_deref(), Some("review"));
        let blank = Settings::of(|k| (k == "PR_CI_HOOK_CUT_SLACK").then(String::new));
        assert_eq!(blank.hook_cut_slack, "5");
    }

    fn pr(checks: &[String]) -> Value {
        json::parse(&format!(
            r#"{{"statusCheckRollup":[{}]}}"#,
            checks.join(",")
        ))
        .unwrap()
    }

    /// `<ci> <infra> <red_runs>` of a PR with those checks.
    fn verdict(checks: &[String]) -> String {
        let (pr, set) = (pr(checks), settings());
        let c = Checks::read(&pr, &set).unwrap();
        format!("{} {} {}", c.ci(), c.infra().unwrap(), c.red_runs())
    }

    /// `<ci> <red>` of a PR with those checks.
    fn ci_red(checks: &[String]) -> String {
        let (pr, set) = (pr(checks), settings());
        let c = Checks::read(&pr, &set).unwrap();
        format!("{} {}", c.ci(), c.red())
    }

    /// One check run: its workflow, name, conclusion, run, job, and the clock times it ran between.
    fn check(
        flow: &str,
        name: &str,
        end: &str,
        run: u32,
        job: u32,
        from: &str,
        to: &str,
    ) -> String {
        format!(
            r#"{{"__typename":"CheckRun","name":"{name}","workflowName":"{flow}","status":"COMPLETED","conclusion":"{end}","startedAt":"2026-11-25T{from}Z","completedAt":"2026-11-25T{to}Z","detailsUrl":"https://github.com/o/r/actions/runs/{run}/job/{job}"}}"#
        )
    }

    fn job(name: &str, end: &str, run: u32, from: &str, to: &str) -> String {
        check("shell tests", name, end, run, 1, from, to)
    }

    /// `check` with one more field, as jobs::steps adds stepCount and pullCut.
    fn with(check: &str, extra: &str) -> String {
        format!("{},{extra}}}", check.strip_suffix('}').unwrap())
    }

    fn status(context: &str, state: &str) -> String {
        format!(r#"{{"__typename":"StatusContext","context":"{context}","state":"{state}"}}"#)
    }

    #[test]
    fn every_job_cut_and_the_aggregate_failing_after_them_is_the_runners_red() {
        let cut = job("fast (1/2)", "CANCELLED", 7, "15:54:24", "16:04:41");
        let gate = job("gate", "FAILURE", 7, "16:08:00", "16:08:04");
        let lint = job("lint", "SUCCESS", 7, "15:54:24", "15:55:00");
        let late = job("fast (2/2)", "TIMED_OUT", 7, "15:54:24", "16:04:40");
        assert_eq!(
            verdict(&[cut.clone(), late, lint, gate.clone()]),
            "FAIL true 7"
        );
        // NEGATIVE CONTROL: ui failed while the shards still ran, so it is no aggregate of them
        let ui = job("ui", "FAILURE", 7, "15:54:30", "15:59:06");
        assert_eq!(verdict(&[cut, ui.clone(), gate.clone()]), "FAIL false 7");
        assert_eq!(verdict(&[ui, gate]), "FAIL false 7");
    }

    #[test]
    fn an_aggregate_reads_only_its_own_runs_cuts_and_a_status_with_no_run_is_a_code_red() {
        let cut = job("fast (1/2)", "CANCELLED", 7, "15:54:24", "16:04:41");
        let other = job("E2E Summary", "FAILURE", 8, "16:08:00", "16:08:04");
        assert_eq!(verdict(&[cut.clone(), other]), "FAIL false 7,8");
        assert_eq!(
            verdict(&[cut.clone(), status("ci/legacy", "ERROR")]),
            "FAIL false 7"
        );
        // a cut whose end did not read is still open, so nothing is its aggregate
        let open = cut.replace("\"2026-11-25T16:04:41Z\"", "null");
        let gate = job("gate", "FAILURE", 7, "16:08:00", "16:08:04");
        assert_eq!(verdict(&[open, gate]), "FAIL false 7");
    }

    #[test]
    fn green_running_and_no_checks_are_never_infra() {
        assert_eq!(
            verdict(&[job("lint", "SUCCESS", 7, "15:54:24", "15:55:00")]),
            "PASS false -"
        );
        let cut = job("fast (1/2)", "CANCELLED", 7, "15:54:24", "16:04:41");
        let running = job("gate", "", 7, "16:08:00", "16:08:04");
        assert_eq!(verdict(&[cut, running]), "PENDING false 7");
        assert_eq!(verdict(&[]), "NONE false -");
        let (none, set) = (json::parse("{}").unwrap(), settings());
        assert_eq!(Checks::read(&none, &set).unwrap().ci(), "NONE");
    }

    #[test]
    fn a_review_status_is_no_ci_and_any_other_status_still_counts() {
        // ar-5450: agent-land --verdict fail posts a failure review status; read as red Checks it
        // drew fix-ci to a PR with nothing to fix
        let lint = job("lint", "SUCCESS", 7, "15:54:24", "15:55:00");
        let with_status = |s: String| verdict(&[lint.clone(), s]);
        assert_eq!(with_status(status("review", "FAILURE")), "PASS false -");
        // a Forgejo status (name and context, no __typename) is dropped the same way
        let fj = r#"{"name":"review","context":"review","state":"FAILURE"}"#;
        assert_eq!(with_status(fj.into()), "PASS false -");
        // NEGATIVE CONTROL: another status context failing is still a red
        assert_eq!(with_status(status("reviewer", "FAILURE")), "FAIL false -");
    }

    #[test]
    fn a_job_that_failed_with_no_step_or_at_its_pull_is_a_cut() {
        let ran = job("fast (1/2)", "FAILURE", 7, "10:00:00", "10:10:00");
        let gate = with(
            &job("gate", "FAILURE", 7, "10:10:05", "10:10:09"),
            r#""stepCount":2"#,
        );
        let red = |extra: &str| verdict(&[with(&ran, extra), gate.clone()]);
        assert_eq!(red(r#""stepCount":0"#), "FAIL true 7");
        assert_eq!(red(r#""stepCount":3,"pullCut":true"#), "FAIL true 7");
        assert_eq!(red(r#""stepCount":3,"pullCut":"hook""#), "FAIL true 7");
        // NEGATIVE CONTROL: a failed step, a pull verdict nobody read, a hook line on a job under
        // its guard, and a failure whose steps nobody read are the code's
        assert_eq!(red(r#""stepCount":5"#), "FAIL false 7");
        assert_eq!(red(r#""stepCount":3,"pullCut":"unread""#), "FAIL false 7");
        assert_eq!(verdict(&[ran, gate.clone()]), "FAIL false 7");
        let quick = job("fast (1/2)", "FAILURE", 7, "10:00:00", "10:05:00");
        assert_eq!(
            verdict(&[with(&quick, r#""stepCount":3,"pullCut":"hook""#), gate]),
            "FAIL false 7"
        );
    }

    #[test]
    fn a_failed_job_with_no_step_is_unstarted_and_a_step_or_a_cancel_is_not() {
        // ar-8513: jobs_unstarted reads a job's facts through the same 0-step rule infra does
        let read = |t: &str| job_unstarted(&json::parse(t).unwrap());
        assert!(read(r#"{"conclusion":"failure","steps":[]}"#));
        assert!(read(r#"{"conclusion":"failure"}"#));
        for no in [
            r#"{"conclusion":"failure","steps":[{"name":"s","conclusion":"failure"}]}"#,
            r#"{"conclusion":"cancelled","steps":[]}"#,
            r#"{"conclusion":"timed_out","steps":[]}"#,
            r#"{"conclusion":"success","steps":[]}"#,
            "{}",
            "null",
        ] {
            assert!(!read(no), "{no}");
        }
    }

    #[test]
    fn a_workflow_with_no_verdict_is_neither_red_nor_pending() {
        // 2026-11-18 ucp#2870 (ar-3499): Checks passed, and Drop closed gates' job, which acts on
        // other PRs, was cancelled by its concurrency group on this PR's head
        let green = check("Checks", "Checks", "SUCCESS", 1, 1, "10:00:00", "10:01:00");
        for end in ["CANCELLED", "FAILURE", ""] {
            let drop = check(
                "Drop closed gates",
                "Run",
                end,
                2,
                2,
                "10:00:00",
                "10:01:00",
            );
            assert_eq!(ci_red(&[green.clone(), drop.clone()]), "PASS -", "{end}");
            // NEGATIVE CONTROL: with the list off, the same check counts
            let (pr, off) = (pr(&[green.clone(), drop]), Settings::default());
            let want = if end.is_empty() { "PENDING" } else { "FAIL" };
            assert_eq!(Checks::read(&pr, &off).unwrap().ci(), want, "{end}");
        }
        let near = check(
            "Drop closed gates x",
            "Lint",
            "CANCELLED",
            2,
            2,
            "10:00:00",
            "10:01:00",
        );
        assert_eq!(ci_red(&[green, near]), "FAIL 2");
    }

    #[test]
    fn a_check_superseded_by_a_later_run_of_it_does_not_count() {
        // 2026-11-14 platform#1551 (ar-2426)
        let task = |flow: &str, end: &str, run: u32| {
            check(flow, "Task line", end, run, run, "17:26:46", "17:27:00")
        };
        let (old, new) = (11, 13);
        let gate = "Task PR gate";
        assert_eq!(
            ci_red(&[task(gate, "FAILURE", old), task(gate, "SUCCESS", new)]),
            "PASS -"
        );
        // NEGATIVE CONTROL: the newer run red, and a red check of another workflow, are still red
        assert_eq!(
            ci_red(&[task(gate, "SUCCESS", old), task(gate, "FAILURE", new)]),
            "FAIL 13"
        );
        assert_eq!(
            ci_red(&[
                task(gate, "SUCCESS", new),
                task("Other gate", "FAILURE", old)
            ]),
            "FAIL 11"
        );
        // a newer run still queued is running, not the older red
        assert_eq!(
            ci_red(&[task(gate, "FAILURE", old), task(gate, "", new)]),
            "PENDING -"
        );
        // red names only the newest run's job
        assert_eq!(
            ci_red(&[task(gate, "FAILURE", old), task(gate, "FAILURE", new)]),
            "FAIL 13"
        );
        // matrix shards share a name in one run: a failed one is red whatever a later one did
        let shard = |end: &str, job: u32| check("CI", "Test", end, 20, job, "17:26:46", "17:27:00");
        assert_eq!(
            ci_red(&[shard("FAILURE", 21), shard("SUCCESS", 22)]),
            "FAIL 21"
        );
    }

    #[test]
    fn a_higher_ids_cancel_leaves_the_lower_ids_real_failure_the_verdict() {
        // ar-11519: concurrency cancelled the higher id's job while the lower id's ran and failed
        let failed = job("lint", "FAILURE", 11, "10:00:00", "10:05:00");
        let cut = job("lint", "CANCELLED", 13, "10:00:01", "10:00:02");
        assert_eq!(verdict(&[failed.clone(), cut]), "FAIL false 11");
        let queued = job("lint", "CANCELLED", 13, "00:00:00", "10:00:02")
            .replace("2026-11-25T00:00:00Z", "0001-01-01T00:00:00Z");
        assert_eq!(verdict(&[failed.clone(), queued]), "FAIL false 11");
        // NEGATIVE CONTROL: a cancel begun after the failure ended is the newest run's verdict
        let later = job("lint", "CANCELLED", 13, "10:10:00", "10:10:01");
        assert_eq!(verdict(&[failed, later]), "FAIL true 13");
    }

    #[test]
    fn a_cancelled_matrix_job_kept_under_its_template_name_goes_once_a_newer_run_expands_it() {
        // dotfiles#2437 (ar-3095)
        let ci = |name: &str, end: &str, run: u32| {
            check("CI", name, end, run, run + 1, "17:26:46", "17:27:00")
        };
        let template = "fast (${{ matrix.n }})";
        assert_eq!(
            ci_red(&[ci(template, "CANCELLED", 30), ci("fast (1)", "SUCCESS", 40)]),
            "PASS -"
        );
        // NEGATIVE CONTROL: one of the newest run, cancelled after the older run's job started, and one
        // no newer entry matches, still count (one the older id's pass started after: unit/pr_ci.bats)
        let before = check("CI", "fast (1)", "SUCCESS", 30, 31, "17:26:00", "17:26:30");
        assert_eq!(ci_red(&[ci(template, "CANCELLED", 40), before]), "FAIL 41");
        assert_eq!(
            ci_red(&[ci(template, "CANCELLED", 30), ci("fast 1", "SUCCESS", 40)]),
            "FAIL 31"
        );
    }

    #[test]
    fn the_red_list_names_each_red_with_its_bucket() {
        let cut = job("b", "CANCELLED", 7, "10:00:00", "10:01:00");
        let checks = [
            cut,
            status("ci/legacy", "ERROR"),
            r#"{"state":"FAILURE"}"#.into(),
        ];
        let (pr, set) = (pr(&checks), settings());
        assert_eq!(
            Checks::read(&pr, &set).unwrap().red_list().to_json(),
            concat!(
                r#"[{"name":"b","workflow":"shell tests","completedAt":"2026-11-25T10:01:00Z","link":"https://github.com/o/r/actions/runs/7/job/1","bucket":"cancel"},"#,
                r#"{"name":"ci/legacy","workflow":"","completedAt":null,"link":null,"bucket":"fail"},"#,
                r#"{"name":"check","workflow":"","completedAt":null,"link":null,"bucket":"fail"}]"#
            )
        );
    }

    #[test]
    fn the_state_line_says_infra_for_the_runners_red_and_dashes_what_is_missing() {
        let line = |t: &str| state_line(&json::parse(t).unwrap(), &settings()).unwrap();
        let cut = job("fast", "CANCELLED", 7, "10:00:00", "10:10:00");
        let red = job("lint", "FAILURE", 7, "10:00:00", "10:01:00");
        let open = |checks: &str| {
            line(&format!(
                r#"{{"state":"OPEN","mergeCommit":null,"headRefOid":"abc","mergeable":"MERGEABLE","statusCheckRollup":[{checks}]}}"#
            ))
        };
        assert_eq!(open(&cut), "OPEN - abc INFRA MERGEABLE 7 1");
        assert_eq!(open(&red), "OPEN - abc FAIL MERGEABLE 7 1");
        assert_eq!(
            line(r#"{"state":"MERGED","mergeCommit":{"oid":"def"}}"#),
            "MERGED def - NONE - - -"
        );
    }

    #[test]
    fn a_listed_pr_gains_its_ci_and_keeps_its_fields() {
        let prs =
            json::parse(r#"[{"number":1,"statusCheckRollup":[{"state":"SUCCESS"}]},{"number":2}]"#);
        assert_eq!(
            list_with_ci(&prs.unwrap(), &settings()).unwrap().to_json(),
            r#"[{"number":1,"statusCheckRollup":[{"state":"SUCCESS"}],"ci":"PASS"},{"number":2,"ci":"NONE"}]"#
        );
    }

    #[test]
    fn what_is_no_prs_json_or_a_broken_setting_is_an_error_and_never_a_verdict() {
        let set = settings();
        for bad in ["null", "[]", r#""FAIL""#, r#"{"statusCheckRollup":"x"}"#] {
            let v = json::parse(bad).unwrap();
            assert!(Checks::read(&v, &set).is_err(), "{bad}");
        }
        assert!(list_with_ci(&json::parse("{}").unwrap(), &set).is_err());
        let hook = with(
            &job("fast", "FAILURE", 7, "10:00:00", "10:10:00"),
            r#""pullCut":"hook""#,
        );
        let (pr, off) = (pr(&[hook]), Settings::default());
        assert!(Checks::read(&pr, &off).unwrap().infra().is_err());
    }
}
