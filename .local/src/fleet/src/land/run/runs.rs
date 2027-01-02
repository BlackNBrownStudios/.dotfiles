//! The workflow runs on the head: the newer run a red gave way to, a re-run that dropped its checks or
//! never started, and a run held on a workflow the base has since fixed.

use super::jobs::moved;
use super::{since, Gate, Land};
use crate::gh_wrap::FIXED_SHARE_S;
use crate::land::gate::ctx::{git, word};
use crate::land::gate::fail;
use crate::land::plumb::{lastline, net_error};
use fleet_base::clock::{epoch_of, now};
use fleet_base::json::{self, Value};

/// An open run: not completed, no conclusion. A pass left "in progress" with a conclusion set is done.
fn open(run: &Value) -> bool {
    run.str_at("status") != "completed" && run.str_at("conclusion").is_empty()
}

/// The run id a check's link names, 0 for none.
fn run_id(check: &Value) -> f64 {
    let link = check.str_at("link");
    let Some((_, rest)) = link.split_once("/actions/runs/") else {
        return 0.0;
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().unwrap_or(0.0)
}

/// Whether the open run RUN replaces CHECK. A cancelled check's replacement can start before the cancel lands, so any
/// open run of its workflow counts. A failed check counts only a run of its own event created or (re-)started after it
/// completed, or with a higher run id than the run its link names, never the open run it failed in; a queued run's
/// startedAt can be empty or zero, so createdAt counts too. The id: a body edit's re-run can open before the run it
/// cancels fails its aggregate check, so it predates that red (unity-core-playground#3108, ar-2940).
fn replaces(run: &Value, check: &Value) -> bool {
    if check.str_at("workflow") != run.str_at("workflowName") {
        return false;
    }
    if check.str_at("bucket") != "fail" {
        return true;
    }
    let event = run.str_at("event");
    if !event.is_empty() && check.str_at("event") != event {
        return false;
    }
    let began = run.str_at("createdAt").max(run.str_at("startedAt"));
    let id = run_id(check);
    let done = check.at("completedAt").as_str().unwrap_or("~");
    began > done || (id > 0.0 && run.at("databaseId").f() > id)
}

/// How many open runs of RUNS replace a check of CHECKS.
fn replacing(runs: &Value, checks: &[Value]) -> usize {
    let of_one = |r: &&Value| open(r) && checks.iter().any(|c| replaces(r, c));
    runs.items().iter().filter(of_one).count()
}

/// Whether RUN holds a green read: a re-run (attempt 2 or later) of a listed check's workflow, or a run of a workflow no
/// check lists. A first attempt of a listed workflow (another event's run, one held by concurrency) and a run waiting on
/// an environment's approval hold nothing.
fn holds_green(run: &Value, listed: &[Value]) -> bool {
    if !open(run) || run.str_at("status") == "waiting" {
        return false;
    }
    let name = run.str_at("workflowName");
    run.at("attempt").as_f64().unwrap_or(1.0) > 1.0
        || !listed.iter().any(|c| c.str_at("workflow") == name)
}

/// A re-run GitHub took but never started.
struct Stuck {
    age: i64,
    id: String,
    workflow: String,
    attempt: String,
    failed: String,
}

/// RUN as a re-run that never started: it reads queued with its startedAt moved to the request, yet every job it lists
/// was done before the request, so they are the old attempt's.
fn stuck(run: &Value, jobs: &Value, now: i64) -> Option<Stuck> {
    let jobs = jobs.at("jobs").items();
    let asked = run.str_at("startedAt");
    let last = jobs.iter().map(|j| j.str_at("completedAt")).max()?;
    if asked <= last || jobs.iter().any(|j| j.str_at("status") != "completed") {
        return None;
    }
    let failed: Vec<&str> = jobs
        .iter()
        .filter(|j| !matches!(j.str_at("conclusion"), "success" | "skipped" | "neutral"))
        .map(|j| j.str_at("name"))
        .collect();
    Some(Stuck {
        age: now - epoch_of(asked)?,
        id: run.at("databaseId").text(),
        workflow: run.str_at("workflowName").to_string(),
        attempt: json::num(run.at("attempt").as_f64().unwrap_or(1.0)),
        failed: failed.join(", "),
    })
}

/// The jobs of a run made at MADE queued for BUDGET seconds or more, longest first: each one's wait and name.
fn overdue(jobs: &Value, made: i64, now: i64, budget: i64) -> Vec<(i64, String)> {
    // A queued job's startedAt can be empty or zero, so the run's createdAt stands in.
    let from = |j: &Value| match j.str_at("startedAt") {
        s if s > "2000" => epoch_of(s).unwrap_or(made),
        _ => made,
    };
    let queued = |j: &&Value| matches!(j.str_at("status"), "queued" | "pending" | "requested");
    let waits = jobs.at("jobs").items().iter().filter(queued);
    let mut late: Vec<(i64, String)> = waits
        .map(|j| (now - from(j), j.str_at("name").to_string()))
        .filter(|(age, _)| *age >= budget)
        .collect();
    late.sort_by_key(|(age, _)| -age);
    late
}

/// The local workflows a workflow's text calls: each `uses: ./.github/workflows/<file>`.
fn called(text: &str) -> Vec<String> {
    let mut paths: Vec<String> = text
        .lines()
        .filter_map(|l| {
            let l = l.trim_start_matches([' ', '\t', '-']);
            let l = l.strip_prefix("uses:")?.trim_start();
            let l = l
                .strip_prefix(['\'', '"'])
                .unwrap_or(l)
                .strip_prefix("./")?;
            let end = l.find(|c: char| "'\"@".contains(c) || c.is_whitespace());
            Some(l[..end.unwrap_or(l.len())].to_string())
        })
        .filter(|p| p.starts_with(".github/workflows/"))
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

/// Whether the base commit on LINE (`%H %ct %s`) changed the job JOB of the workflow at PATH. A file the commit or its
/// parent lacks holds no job; one that is not YAML is named and counts as no change.
fn changed(line: &str, path: &str, job: &str) -> bool {
    let sha = word(line, 0);
    let at = |rev: &str, p: &str| git(&["show", &format!("{rev}:{p}")]).unwrap_or_default();
    let (before, after) = (|p: &str| at(&format!("{sha}^"), p), |p: &str| at(sha, p));
    moved(&before, &after, path, job).unwrap_or_else(|e| {
        println!(
            "checks: reading the job {job} at base commit {} for a stale workflow failed: {}",
            json::head(sha, 10),
            lastline(&e)
        );
        false
    })
}

/// An open first-attempt run whose job no runner takes, and the base's commit that changed that job since.
struct Stale {
    id: String,
    line: String,
    workflow: String,
}

impl Land {
    /// How many runs on HEAD that replace one of CHECKS are open; Err is why the runs cannot be read.
    pub(super) fn newer_runs(&self, checks: &[Value]) -> Result<usize, String> {
        Ok(replacing(&self.runs_here()?, checks))
    }

    fn runs_here(&self) -> Result<Value, String> {
        let fields = "databaseId,status,conclusion,workflowName,event,createdAt,startedAt";
        let got = self.gh_r(
            &["run", "list"],
            &["--commit", &self.here(), "--json", fields],
        );
        if !got.ok {
            return Err(got.both());
        }
        json::parse(&got.out).ok_or_else(|| format!("not a run list: {}", lastline(&got.out)))
    }

    /// The runs on HEAD, None after a read that lost its connection and its retry wait; any other failed read stops at
    /// checks.
    pub(super) fn head_runs(&mut self) -> Gate<Option<Value>> {
        let fields = "databaseId,status,conclusion,workflowName,attempt,startedAt,createdAt";
        let got = self.gh_r(
            &["run", "list"],
            &["--commit", &self.here(), "--limit", "100", "--json", fields],
        );
        if !got.ok {
            if !net_error(&got.err) {
                // gate: none
                return fail(
                    "checks",
                    format!("reading the runs on the head: {}", lastline(&got.err)),
                );
            }
            self.net_retry(&got.err)?;
            return Ok(None);
        }
        match json::parse(&got.out) {
            Some(runs) if matches!(runs, Value::Arr(_)) => Ok(Some(runs)),
            // gate: none
            _ => fail(
                "checks",
                format!(
                    "reading the runs on the head: not a run list: {}",
                    lastline(&got.out)
                ),
            ),
        }
    }

    /// How many runs on HEAD are open: what the wait waits on while no check is listed. Err is why it cannot be read.
    pub(super) fn head_open_runs(&self) -> Result<usize, String> {
        let query =
            r#"[.[] | select(.status != "completed" and (.conclusion // "") == "")] | length"#;
        let got = self.gh_r(
            &["run", "list"],
            &[
                "--commit",
                &self.here(),
                "--json",
                "status,conclusion",
                "-q",
                query,
            ],
        );
        if !got.ok {
            return Err(got.err);
        }
        got.out
            .parse()
            .map_err(|_| format!("not a count: {}", got.out))
    }

    /// Whether a green read waited, on an open run on HEAD whose jobs have no check yet. `gh run rerun --failed` drops
    /// the failed jobs' checks until the re-run registers new ones, so a watch started seconds later lists only the
    /// passed jobs and exits green, and GitHub refuses the merge BLOCKED (dotfiles#3546, ar-6084); a run held pending
    /// beside another workflow's green check is the same gap (#3709). Not asked after a timed-out watch: a check left
    /// IN_PROGRESS keeps its run open.
    pub(super) fn rerun_pending(&mut self, listed: &[Value]) -> Gate<bool> {
        let Some(runs) = self.head_runs()? else {
            return Ok(true);
        };
        if self.rerun_stuck(&runs)? {
            return Ok(true);
        }
        if !runs.items().iter().any(|r| holds_green(r, listed)) {
            return Ok(false);
        }
        println!("checks: green so far, but a run on the head has no check for its jobs yet (a re-run, or a workflow with none listed); waiting on it");
        self.nap(self.k.queued_poll);
        Ok(true)
    }

    /// Whether an open run on HEAD is a re-run GitHub took but never started. Meanwhile `gh pr checks` drops the failed
    /// jobs' checks and the run's job list reads all green: #4530's run sat that way for hours, and agent-land blamed a
    /// required check that "never registered" (ar-7472). True after one poll's wait while the oldest such request is
    /// younger than the start budget; past it, it stops at checks naming the run. A job read that fails counts as none.
    pub(super) fn rerun_stuck(&mut self, runs: &Value) -> Gate<bool> {
        let now = now();
        let queued = |r: &&Value| {
            matches!(r.str_at("status"), "queued" | "requested" | "pending")
                && r.at("databaseId").f() > 0.0
        };
        let oldest = runs.items().iter().filter(queued).filter_map(|r| {
            let id = r.at("databaseId").text();
            let got = self.gh_r(&["run", "view", &id], &["--json", "jobs"]);
            stuck(r, &json::parse(&got.out).filter(|_| got.ok)?, now)
        });
        let Some(s) = oldest.max_by_key(|s| s.age) else {
            return Ok(false);
        };
        let cap = self.start_cap();
        let what = format!(
            "the re-run of {} run {}, asked for {} ago",
            s.workflow,
            s.id,
            since(s.age)
        );
        if s.age >= self.k.start_budget as i64 {
            let r = self.r_words();
            let failed = if s.failed.is_empty() {
                "none named"
            } else {
                &s.failed
            };
            let (id, att) = (&s.id, &s.attempt);
            // gate: none
            return fail("checks", format!("{what}, never started: it is still attempt {att} with no new job, past the {cap} CI budget, so its failed jobs stand: {failed}. gh run cancel {id}{r}, then gh run rerun {id}{r} --failed (or push), and re-run"));
        }
        println!("checks: not green: {what}, has not started (still attempt {}, no new job); waiting up to {cap}", s.attempt);
        self.nap(self.k.queued_poll);
        Ok(true)
    }

    /// The start budget as the stop lines read it, "9.5m" for 570.
    fn start_cap(&self) -> String {
        let b = self.k.start_budget;
        format!("{}.{}m", b / 60, b % 60 / 6)
    }

    /// Whether an open first-attempt run on HEAD had a job queued past the start budget while the base changed that job,
    /// in the run's workflow or a local one it calls (one level deep), after the run was created; then the base is merged
    /// up and pushed and that run cancelled, so the new run reads the fixed file. A pull_request run reads its
    /// workflows from the merge ref of its push, so a job asking for a runner label no runner has never starts until the
    /// head is pushed again (ar-8382). A base edit to any other job leaves the run its place in a full pool (ar-13309), and
    /// one to this job that fixed nothing costs one push to the back of it, so this fires once per land.
    pub(super) fn stale_workflow_run(&mut self, runs: &Value) -> Gate<bool> {
        let Some(repo) = self
            .c
            .nwo()
            .map(str::to_string)
            .filter(|_| !self.stale_done)
        else {
            return Ok(false);
        };
        let (now, budget) = (now(), self.k.start_budget as i64);
        for run in runs.items() {
            let made = epoch_of(run.str_at("createdAt")).unwrap_or(now);
            let first = run.at("attempt").as_f64().unwrap_or(1.0) <= 1.0;
            if !open(run) || !first || run.at("databaseId").f() <= 0.0 || made > now - budget {
                continue;
            }
            let Some(s) = self.stale(run, made, &repo) else {
                continue;
            };
            self.stale_done = true;
            println!("{}", s.line);
            // The cancel waits for the push: a merge that conflicts or a push refused stops here, and the run stands.
            self.catch_up(super::base::Up::Workflow)?;
            let got = self.gh_r(&["run", "cancel", &s.id], &[]);
            let end = if got.ok {
                "cancelled it".to_string()
            } else {
                format!("its cancel failed ({})", lastline(&got.both()))
            };
            let (head, onto) = (
                git(&["rev-parse", "--short", "HEAD"]).unwrap_or_default(),
                self.c.onto(),
            );
            println!(
                "checks: pushed the merge {head} of {onto} for {} run {}, and {end}",
                s.workflow, s.id
            );
            return Ok(true);
        }
        Ok(false)
    }

    /// The workflow file of WF's run ID, one the repo holds. A failed read is named and counts as none.
    fn workflow_file(&self, repo: &str, id: &str, wf: &str) -> Option<String> {
        let run = format!("repos/{repo}/actions/runs/{id}");
        let got = self.gh_aged(&["api", &run, "--jq", ".path"], FIXED_SHARE_S);
        if !got.ok {
            println!(
                "checks: reading the workflow file of {wf} run {id} failed: {}",
                lastline(&got.err)
            );
            return None;
        }
        let path = got.out.split('@').next().unwrap_or("");
        path.starts_with(".github/").then(|| path.to_string())
    }

    /// RUN, made at MADE, when the base has changed a job it has queued past the start budget since. A failed read is named and
    /// counts as none.
    fn stale(&mut self, run: &Value, made: i64, repo: &str) -> Option<Stale> {
        let id = run.at("databaseId").text();
        let wf = json::or_dash(run.at("workflowName"));
        let jobs = self.gh_r(&["run", "view", &id], &["--json", "jobs"]);
        if !jobs.ok {
            println!(
                "checks: reading the jobs of {wf} run {id} for a stale workflow failed: {}",
                lastline(&jobs.err)
            );
            return None;
        }
        let budget = self.k.start_budget as i64;
        let late = overdue(&json::parse(&jobs.out)?, made, now(), budget);
        if late.is_empty() {
            return None;
        }
        let path = self.workflow_file(repo, &id, &wf)?;
        // The wait may have outlived the land's own fetch, and the fix may be newer.
        if let Err(e) = self.c.fetch(".", &[&self.c.remote]) {
            println!(
                "checks: fetching {} for a stale workflow failed: {e}",
                self.c.remote
            );
        }
        let onto = self.c.onto();
        let calls = called(&git(&["show", &format!("{onto}:{path}")]).unwrap_or_default());
        let range = format!("HEAD..{onto}");
        let mut args = vec!["log", "--format=%H %ct %s", &range, "--"];
        args.extend(calls.iter().map(String::as_str));
        args.push(&path);
        let log = git(&args).ok()?;
        // Newest first: the base is linear, so the first commit that landed before the run ends the search.
        for l in log.lines() {
            match self.landed(repo, l) {
                Some(t) if t > made => {}
                Some(_) => break,
                None => continue,
            }
            let Some((age, job)) = late.iter().find(|(_, job)| changed(l, &path, job)) else {
                continue;
            };
            let (sha, subject) = (json::head(l, 10), l.splitn(3, ' ').nth(2).unwrap_or(""));
            let line = format!("checks: {wf} run {id} on the head has had its job {job} queued {}, past the {} CI budget, and {onto} changed that job in {path} or what it calls after the run was created ({sha} {subject}): merging {onto} up for a run on the fixed workflow", since(*age), self.start_cap());
            return Some(Stale {
                id,
                line,
                workflow: wf,
            });
        }
        None
    }

    /// When the base commit on LINE (`%H %ct %s`) landed: the merged_at of the PR that merged it (its merge_commit_sha),
    /// else the earliest merged PR carrying it, since a merge queue builds the commit before the run and merges it after
    /// (ar-11462). A commit with no merged PR is a direct push, dated by its commit time and said so, unless its subject
    /// names a PR (`(#N)`): then GitHub has not indexed it yet, read as failed. A failed read is named and counts as none.
    fn landed(&mut self, repo: &str, line: &str) -> Option<i64> {
        let sha = word(line, 0);
        if let Some(t) = self.landed_at.get(sha) {
            return Some(*t);
        }
        let pulls = format!("repos/{repo}/commits/{sha}/pulls");
        let jq = format!(
            "(map(select(.merge_commit_sha == \"{sha}\")) + sort_by(.merged_at // \"~\")) | [.[].merged_at | strings] | .[0] // empty"
        );
        let got = self.gh(&["api", &pulls, "--jq", &jq]);
        let short = json::head(sha, 10);
        let fail = |why: &str| {
            println!(
                "checks: reading the PR of base commit {short} for a stale workflow failed: {why}"
            );
            None
        };
        if !got.ok {
            return fail(lastline(&got.err));
        }
        let t = match got.out.trim() {
            "" if line.contains("(#") => return fail("GitHub lists no merged PR for it yet"),
            "" => {
                println!(
                    "checks: base commit {short} has no merged PR; dating it by its commit time"
                );
                word(line, 1).parse().ok()?
            }
            at => epoch_of(at)?,
        };
        self.landed_at.insert(sha.to_string(), t);
        Some(t)
    }

    /// Why a head whose checks read `none`, or failed or cancelled (`stale`), still has its run coming: an open run on
    /// the head when none is listed, or for each failed or cancelled check a newer open run of its workflow. Under a full
    /// runner pool that state lasts as long as the queue: a re-run drops a failed job's check, and a merge-up here would
    /// cancel the queued run for one at the back of the pool. None, the merge-up side, when nothing replaces them or a
    /// read fails.
    pub(super) fn run_replaces(&self, live: &str) -> Option<String> {
        match live {
            "none" => (self.head_open_runs().ok()? > 0)
                .then(|| "no check listed yet, but a run is open on the head".to_string()),
            "stale" => {
                let query = r#"map(select(.bucket == "cancel")) + map(select(.bucket == "fail"))"#;
                // gh exits 1 while a check fails, so the answer is what it printed.
                let bad = json::parse(
                    &self
                        .pr_checks("name,bucket,workflow,event,completedAt,link", query)
                        .out,
                )?;
                let bad = bad.items();
                if bad.is_empty() {
                    return None;
                }
                let runs = self.runs_here().ok()?;
                let replaced = |c: &Value| replacing(&runs, std::slice::from_ref(c)) > 0;
                bad.iter().all(replaced).then(|| {
                    format!("{} failed or cancelled, and a newer run of its workflow is open on the head", super::names(bad))
                })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{failed, scripted};
    use super::*;
    use fleet_base::test_util::calls::Script;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

    #[test]
    fn a_red_gives_way_only_to_a_later_run_of_its_own_event() {
        let red = r#"{"workflow":"CI","bucket":"fail","event":"pull_request","completedAt":"2026-01-01T00:10:00Z","link":"https://x/actions/runs/50/job/1"}"#;
        let n = |run: &str| replacing(&v(&format!("[{run}]")), &[v(red)]);
        assert_eq!(
            n(
                r#"{"status":"queued","workflowName":"CI","event":"pull_request","createdAt":"2026-01-01T00:11:00Z","databaseId":1}"#
            ),
            1
        );
        assert_eq!(
            n(
                r#"{"status":"queued","workflowName":"CI","event":"push","createdAt":"2026-01-01T00:11:00Z","databaseId":99}"#
            ),
            0
        );
        assert_eq!(
            n(
                r#"{"status":"queued","workflowName":"CI","event":"pull_request","createdAt":"2026-01-01T00:09:00Z","databaseId":51}"#
            ),
            1
        );
        assert_eq!(
            n(
                r#"{"status":"in_progress","workflowName":"CI","event":"pull_request","createdAt":"2026-01-01T00:09:00Z","databaseId":50}"#
            ),
            0
        );
        assert_eq!(
            n(
                r#"{"status":"in_progress","conclusion":"success","workflowName":"CI","createdAt":"2027-01-01T00:00:00Z"}"#
            ),
            0
        );
    }

    #[test]
    fn a_cancelled_check_gives_way_to_any_open_run_of_its_workflow() {
        let runs = v(
            r#"[{"status":"pending","workflowName":"CI","createdAt":"2020-01-01T00:00:00Z"},{"status":"pending","workflowName":"Lint"}]"#,
        );
        assert_eq!(
            replacing(&runs, &[v(r#"{"workflow":"CI","bucket":"cancel"}"#)]),
            1
        );
    }

    #[test]
    fn a_green_read_is_held_by_a_rerun_or_a_workflow_with_no_check() {
        let listed = [v(r#"{"workflow":"CI"}"#)];
        let h = |s: &str| holds_green(&v(s), &listed);
        assert!(h(r#"{"status":"queued","workflowName":"CI","attempt":2}"#));
        assert!(h(r#"{"status":"pending","workflowName":"Shell tests"}"#));
        assert!(!h(r#"{"status":"queued","workflowName":"CI","attempt":1}"#));
        assert!(!h(r#"{"status":"waiting","workflowName":"Deploy"}"#));
        assert!(!h(
            r#"{"status":"completed","workflowName":"Deploy","conclusion":"success"}"#
        ));
    }

    #[test]
    fn a_rerun_is_stuck_when_every_job_it_lists_ended_before_it_was_asked_for() {
        let run = v(
            r#"{"databaseId":7,"workflowName":"CI","attempt":1,"startedAt":"2026-01-01T00:10:00Z"}"#,
        );
        let jobs = |end: &str| {
            v(&format!(
                r#"{{"jobs":[{{"name":"a","status":"completed","conclusion":"failure","completedAt":"{end}"}},{{"name":"b","status":"completed","conclusion":"success","completedAt":"2026-01-01T00:01:00Z"}}]}}"#
            ))
        };
        let now = epoch_of("2026-01-01T00:11:00Z").unwrap();
        let s = stuck(&run, &jobs("2026-01-01T00:09:00Z"), now).unwrap();
        assert_eq!(
            (s.age, s.id.as_str(), s.failed.as_str(), s.attempt.as_str()),
            (60, "7", "a", "1")
        );
        assert!(stuck(&run, &jobs("2026-01-01T00:10:30Z"), now).is_none());
        assert!(stuck(&run, &v(r#"{"jobs":[]}"#), now).is_none());
    }

    #[test]
    fn a_workflows_local_calls_are_its_uses_lines() {
        let text = "jobs:\n  a:\n    uses: ./.github/workflows/b.yml\n    steps:\n      - uses: './.github/actions/x'\n      - uses: actions/checkout@v4\n";
        assert_eq!(called(text), [".github/workflows/b.yml"]);
    }

    #[test]
    fn the_overdue_jobs_are_the_queued_ones_past_the_budget_longest_first() {
        let jobs = v(
            r#"{"jobs":[{"name":"a","status":"queued","startedAt":"0001-01-01T00:00:00Z"},{"name":"b","status":"completed"},{"name":"c","status":"queued","startedAt":"1970-01-01T00:00:00Z"}]}"#,
        );
        let late = [(600, "a".to_string()), (600, "c".to_string())];
        assert_eq!(overdue(&jobs, 100, 700, 600), late);
        assert!(overdue(&jobs, 100, 700, 601).is_empty());
        let jobs = v(
            r#"{"jobs":[{"name":"a","status":"queued","startedAt":"2026-01-01T00:05:00Z"},{"name":"b","status":"queued","startedAt":"2026-01-01T00:00:00Z"}]}"#,
        );
        let now = epoch_of("2026-01-01T00:10:00Z").unwrap();
        let late = [(600, "b".to_string()), (300, "a".to_string())];
        assert_eq!(overdue(&jobs, 0, now, 300), late);
    }

    #[test]
    fn a_run_list_that_cannot_be_read_or_is_no_list_stops_at_checks() {
        let read = |rc: i32, out: &str, err: &str| {
            let s = Script::new();
            s.on("run list", rc, out, err);
            scripted(&s, "").head_runs()
        };
        let got = read(0, r#"[{"databaseId":5}]"#, "");
        assert!(matches!(&got, Ok(Some(runs)) if runs.items().len() == 1));
        let (step, why) = failed(read(0, r#"{"message":"gone"}"#, ""));
        assert_eq!(step, "checks");
        assert!(why.contains("not a run list"), "{why}");
        let (step, why) = failed(read(1, "", "HTTP 404: Not Found"));
        assert_eq!(step, "checks");
        assert!(
            why.starts_with("reading the runs on the head: HTTP 404"),
            "{why}"
        );
    }

    #[test]
    fn the_start_budget_reads_in_minutes_to_one_decimal() {
        let mut l = super::super::tests::landing();
        for (secs, shown) in [(570, "9.5m"), (600, "10.0m")] {
            l.k.start_budget = secs;
            assert_eq!(l.start_cap(), shown);
        }
    }
}
