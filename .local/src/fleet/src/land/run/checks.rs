//! The checks step: the wait for the PR's checks to run green on the head, on GitHub or Forgejo.

use super::{names, Gate, Land};
use crate::land::checks::TIMED_OUT;
use crate::land::gate::ctx::last;
use crate::land::gate::fail;
use crate::land::plumb::{lastline, net_error};
use crate::pr_ci::{Checks, Settings};
use fleet_base::json::{self, Value};

/// The wait: its tries at a head with no check, the second it began (its reads of a pending check slow as it
/// grows, `gh_wrap::poll_gap`) and the second it gives up at.
pub(super) struct Wait {
    pub tries: u32,
    pub start: u64,
    pub deadline: u64,
}

/// What one read of the checks says.
enum Read {
    Green,
    /// Something is running: read again, and count the tries at no check anew.
    Fresh,
    /// Read again.
    Again,
    /// No check is reported.
    None,
}

/// The one reading of a rollup (`pr_ci`).
#[derive(Default)]
pub(super) struct Ci {
    /// PASS, PENDING, FAIL or NONE; empty when the rollup does not read, which is no verdict and never "no checks".
    pub verdict: &'static str,
    /// The red checks as `gh pr checks` rows.
    pub reds: Vec<Value>,
    /// The job ids of the red ones, `-` for none.
    pub red_ids: String,
    /// It has checks and none is red; a rollup that does not read counts as live.
    pub live: bool,
}

impl Ci {
    /// The reading of ROLLUP, `{"statusCheckRollup": [...]}`.
    pub(super) fn of(rollup: &str) -> Ci {
        let set = Settings::from_env();
        let read = json::parse(rollup)
            .ok_or_else(|| "the rollup is not JSON".to_string())
            .and_then(|v| {
                Checks::read(&v, &set).map(|c| Ci {
                    verdict: c.ci(),
                    reds: c.red_list().items().to_vec(),
                    red_ids: c.red(),
                    live: c.live(),
                })
            });
        read.unwrap_or_else(|why| {
            eprintln!("checks: {why}");
            Ci {
                live: true,
                ..Ci::default()
            }
        })
    }

    /// The reading of a Forgejo head's statuses, `head_checks`' array.
    pub(super) fn of_statuses(statuses: &str) -> Ci {
        Ci::of(&format!("{{\"statusCheckRollup\":{}}}", statuses.trim()))
    }
}

fn bucket<'a>(checks: &'a [Value], want: &'a str) -> impl Iterator<Item = &'a Value> {
    checks.iter().filter(move |c| c.str_at("bucket") == want)
}

/// Whether ROLLUP lists every one of CHECKS by name.
fn lists_all(rollup: &Value, checks: &[Value]) -> bool {
    let rolled = rollup.at("statusCheckRollup").items();
    checks
        .iter()
        .all(|c| rolled.iter().any(|r| r.str_at("name") == c.str_at("name")))
}

impl Land {
    /// The `checks` gate: the checks, on a head the base has not moved under; the gates after it judge that head.
    pub(super) fn checks_gate(&mut self) -> Gate {
        if self.c.outage {
            self.outage_run()?;
        } else {
            self.checks_caught_up()?;
        }
        self.c.head = self.here();
        Ok(())
    }

    /// The wait for the PR's checks, on whichever forge holds it.
    pub(super) fn wait_checks(&mut self) -> Gate {
        let start = self.secs();
        let mut w = Wait {
            tries: 0,
            start,
            deadline: start + self.k.wait_timeout,
        };
        self.unlisted = 0;
        loop {
            w.tries += 1;
            self.wait_handoff("checks")?;
            if self.secs() >= w.deadline {
                // gate: none
                return fail(
                    "checks",
                    format!(
                        "timed out waiting for checks after {}s",
                        self.k.wait_timeout
                    ),
                );
            }
            let read = if self.c.fj.is_empty() {
                self.gh_checks(&w)?
            } else {
                self.fj_checks(&w)?
            };
            match read {
                Read::Green => {
                    self.had_checks = true;
                    return Ok(());
                }
                Read::Fresh => w.tries = 0,
                Read::Again => {}
                Read::None if w.tries < self.k.tries => self.nap(self.k.poll),
                Read::None => {
                    if self.checks_spent(&mut w)? {
                        return Ok(());
                    }
                }
            }
        }
    }

    /// Past the tries with no check and no open run, whether `no_checks` decided. Else read again, after a first-run
    /// wait or, on a land that would refuse none, an outage wait, which holds the deadline off.
    fn checks_spent(&mut self, w: &mut Wait) -> Gate<bool> {
        if self.first_run_wait(w.tries) {
            return Ok(false);
        }
        if self.c.fj.is_empty() && self.no_checks_refusal().is_some() && self.outage_wait(w)? {
            w.deadline = self.secs() + self.k.wait_timeout;
            return Ok(false);
        }
        if let Some(why) = self.no_checks_refusal() {
            // gate: al-no-checks
            return fail("checks", why);
        }
        println!("checks: none reported");
        Ok(true)
    }

    /// One read of a Forgejo head's statuses. Forgejo has no watch, and no event a script can await, so the head is read
    /// once a pending gap while a status is pending. A warning passes, each context by its newest run.
    fn fj_checks(&mut self, w: &Wait) -> Gate<Read> {
        let got = self.c.head_checks_ran(&self.here());
        if got.rc != 0 {
            let why = format!("{}{}", got.out, got.err);
            if !net_error(why.trim_end()) {
                // gate: none
                return fail("checks", format!("Forgejo status read: {}", last(&got)));
            }
            self.net_retry(why.trim_end())?;
            return Ok(Read::Fresh);
        }
        self.net = 0; // a read that answered ends the run of lost ones: a long wait meets several separate bursts
        let ci = Ci::of_statuses(&got.out);
        // A red status ends the wait at once, whatever else still runs: a reusable workflow's caller status stays
        // pending ("Blocked by required conditions") after its job fails, so the verdict never leaves PENDING
        // (private #654 waited 3600 s, ar-11494). The reading keeps only the newest run of each context, so a red here is current.
        let verdict = if ci.reds.is_empty() {
            ci.verdict
        } else {
            "FAIL"
        };
        Ok(match verdict {
            "PASS" => {
                println!("checks: green");
                Read::Green
            }
            // gate: none
            "FAIL" => return fail("checks", names(&ci.reds)),
            "PENDING" => {
                self.nap(self.pending_gap(w));
                Read::Fresh
            }
            "NONE" => Read::None,
            // gate: none
            _ => {
                return fail(
                    "checks",
                    format!(
                        "Forgejo status read: the statuses gave no verdict: {}",
                        lastline(got.out.trim_end())
                    ),
                )
            }
        })
    }

    /// The seconds between two reads of a pending check, by how long this wait has run.
    fn pending_gap(&self, w: &Wait) -> u64 {
        crate::gh_wrap::poll_gap(self.secs().saturating_sub(w.start))
    }

    /// One watch of a GitHub PR's checks, and what it ended on.
    fn gh_checks(&mut self, w: &Wait) -> Gate<Read> {
        let left = w
            .deadline
            .saturating_sub(self.secs())
            .min(self.k.watch_timeout);
        let got = self.c.checks_watch(left, self.pending_gap(w));
        let out = got.out.trim_end_matches('\n').to_string();
        let read = match got.rc {
            0 => return self.after_watch(w),
            TIMED_OUT => self.by_conclusion()?,
            _ if out.contains("no checks reported") => Read::None,
            _ => self.after_red_watch(&out)?,
        };
        let Read::None = read else {
            return Ok(read);
        };
        // A failed read is not "0 queued": it would reach no_checks and land on the local gate with a run still queued.
        match self.head_open_runs() {
            Ok(0) => Ok(Read::None),
            Ok(_) => {
                self.nap(self.k.queued_poll);
                Ok(Read::Fresh)
            }
            Err(why) => self
                .reread("reading the runs on the head", &why)
                .map(|()| Read::Fresh),
        }
    }

    /// WHY a read failed: a lost connection waits for its retry, anything else stops at checks saying WHAT was read.
    fn reread(&mut self, what: &str, why: &str) -> Gate {
        if net_error(why) {
            return self.net_retry(why);
        }
        // gate: none
        fail("checks", format!("{what}: {}", lastline(why)))
    }

    /// The verdict of a watch that ended with no red. gh counts a cancelled check as neither failed nor pending, so a
    /// watch whose only Checks is a cancelled run exits 0 while the newer run on the head has no check yet, and GitHub
    /// then refuses the merge (unity-core-playground#2166). An open run of its workflow on HEAD is that newer run: wait
    /// on it. With none, GitHub may not have registered the replacement yet, so it is read a number of times before the
    /// cancelled check is the verdict.
    fn after_watch(&mut self, w: &Wait) -> Gate<Read> {
        let got = self.pr_checks("name,bucket,workflow", "");
        let listed = match json::parse(&got.out) {
            Some(Value::Arr(l)) => l,
            _ if !got.ok => {
                return self
                    .reread("reading the checks after the watch", &got.err)
                    .map(|()| Read::Again)
            }
            // gate: none
            _ => {
                return fail(
                    "checks",
                    format!(
                        "reading the checks after the watch: not a check list: {}",
                        lastline(&got.out)
                    ),
                )
            }
        };
        // A check that registered after the watch ended is watched, never green.
        if bucket(&listed, "pending")
            .chain(bucket(&listed, "fail"))
            .next()
            .is_some()
        {
            return Ok(Read::Fresh);
        }
        let cancelled: Vec<Value> = bucket(&listed, "cancel").cloned().collect();
        if cancelled.is_empty() {
            if self.green_held(&listed)? {
                return Ok(Read::Fresh);
            }
            println!("checks: green");
            return Ok(Read::Green);
        }
        match self.newer_runs(&cancelled) {
            Err(why) => {
                return self
                    .reread("reading the runs on the head", &why)
                    .map(|()| Read::Again)
            }
            Ok(0) => {}
            Ok(_) => {
                println!(
                    "checks: cancelled: {}; waiting on the newer run of its workflow on the head",
                    names(&cancelled)
                );
                self.nap(self.k.queued_poll);
                return Ok(Read::Fresh);
            }
        }
        self.other_run(&listed, &cancelled, w)
    }

    /// The verdict on CANCELLED checks with no newer run open. A cancelled matrix job of another run of its workflow on
    /// the head, which never expanded and kept its template name, stays listed after that run went green; the reading
    /// of the rollup drops it (dotfiles#2437, ar-3095). Green only when the rollup lists every cancelled name; a
    /// lost connection reads again, and any other failed read leaves the cancelled check as the verdict.
    fn other_run(&mut self, listed: &[Value], cancelled: &[Value], w: &Wait) -> Gate<Read> {
        let named = names(cancelled);
        let got = self.rollup();
        if !got.ok && net_error(&got.err) {
            return self.net_retry(&got.err).map(|()| Read::Again);
        }
        let all = got.ok && json::parse(&got.out).is_some_and(|r| lists_all(&r, cancelled));
        if all && Ci::of(&got.out).verdict == "PASS" {
            if self.green_held(listed)? {
                return Ok(Read::Fresh);
            }
            println!("checks: green (cancelled: {named}, another run of its workflow on the head passed for it)");
            return Ok(Read::Green);
        }
        if w.tries >= self.k.tries {
            // gate: none
            return fail("checks", format!("cancelled: {named}, and no run of its workflow is left on the head to replace it: gh run rerun it, then re-run"));
        }
        self.nap(self.k.poll);
        Ok(Read::Again)
    }

    /// The verdict of a watch that timed out, e.g. on a check run left IN_PROGRESS with a conclusion set
    /// (unity-core-playground#3115), or whose only red was the review status: each check by its conclusion in the
    /// PR's rollup.
    fn by_conclusion(&mut self) -> Gate<Read> {
        let rollup = loop {
            let got = self.rollup();
            if got.ok {
                break got.out;
            }
            self.reread("reading the rollup after the watch", &got.err)?;
        };
        let ci = Ci::of(&rollup);
        match ci.verdict {
            "PASS" => {
                let Some(runs) = self.head_runs()? else {
                    return Ok(Read::Fresh);
                };
                let listed = json::parse(&rollup).unwrap_or_default();
                let listed = listed.at("statusCheckRollup").items();
                let held = self.rerun_stuck(&runs)? || self.required_unlisted(listed)?;
                if held {
                    return Ok(Read::Fresh);
                }
                println!("checks: green");
                Ok(Read::Green)
            }
            "PENDING" => {
                let merged = match self.head_runs()? {
                    Some(runs) => self.stale_workflow_run(&runs)?,
                    None => false,
                };
                if !merged {
                    println!("checks: the watch timed out with checks still pending; continuing");
                }
                Ok(Read::Fresh)
            }
            "NONE" => Ok(Read::None),
            "FAIL" => self.red_or_replaced(&ci, &rollup),
            // gate: none
            _ => fail(
                "checks",
                "reading the rollup after the watch: it gave no verdict",
            ),
        }
    }

    /// CI's reds: superseded by a newer run on HEAD, else the verdict.
    fn red_or_replaced(&mut self, ci: &Ci, rollup: &str) -> Gate<Read> {
        let red = &ci.reds;
        let named = names(red);
        match self.newer_runs(red) {
            Err(why) if net_error(&why) => self.net_retry(&why)?,
            // gate: none
            Err(why) => {
                return fail(
                    "checks",
                    format!("{named} (reading the runs on the head: {})", lastline(&why)),
                )
            }
            // gate: none
            Ok(0) => {
                return fail(
                    "checks",
                    format!("{named}{}", self.lost_runner_note(rollup)),
                )
            }
            Ok(_) => {
                println!(
                    "checks: red: {named}; waiting on the newer run of its workflow on the head"
                );
                self.nap(self.k.queued_poll);
            }
        }
        Ok(Read::Fresh)
    }

    /// The verdict of a watch that ended non-zero with OUT. One that died on a 403, or a names read that failed, names
    /// no red check: it stops as a read error, so nobody goes to fix CI that is green. A second agent's fail is a
    /// review status gh lists as a red check, which the rollup's reading drops (`pr_ci`): with no other red the watch
    /// is read by the rollup, so the validate gate rules on that fail, a body-only one included (ar-12647).
    fn after_red_watch(&mut self, out: &str) -> Gate<Read> {
        let query = r#"[.[] | select(.bucket == "fail" or .bucket == "cancel") | .name]"#;
        let got = self.pr_checks("name,bucket", query);
        let red = match reds(&got.out, got.ok, Settings::from_env().review.as_deref()) {
            Ok(red) => red,
            // gate: none
            Err(why) => return fail("checks", why),
        };
        match red {
            Reds::Named(failed) => return self.failed_or_replaced(&failed),
            Reds::Review => {
                println!("checks: the only red is the review status, which is no check; reading the rollup");
                return self.by_conclusion();
            }
            Reds::Unnamed => {}
        }
        let read_err = if got.ok { "" } else { &got.err };
        if net_error(out) || net_error(read_err) {
            self.net_retry(if read_err.is_empty() { out } else { read_err })?;
            return Ok(Read::Fresh);
        }
        if !read_err.is_empty() {
            // gate: none
            return fail(
                "checks",
                format!("reading the failed checks: {}", lastline(read_err)),
            );
        }
        // Only skipping checks is no verdict: the run that reports the real check may not have a check yet (playground
        // #2682). Read as none reported, so the open-runs count waits on it.
        let got = self.pr_checks("bucket", r#"length > 0 and all(.bucket == "skipping")"#);
        if !got.ok && got.out.is_empty() {
            return self
                .reread("reading the checks", &got.err)
                .map(|()| Read::Fresh);
        }
        if got.out != "true" {
            // gate: none
            return fail(
                "checks",
                format!(
                    "the watch ended with no failed check to name: {}",
                    lastline(out)
                ),
            );
        }
        println!("checks: only skipping reported; waiting");
        Ok(Read::None)
    }

    /// FAILED checks: one whose workflow has a newer run on HEAD is superseded. A body edit re-runs Checks, and a watch
    /// read seconds later still sees the old red (unity-core-playground#2492). An unreadable look leaves the red as the verdict.
    fn failed_or_replaced(&mut self, failed: &str) -> Gate<Read> {
        // gh exits non-zero while a check fails, so a read that printed JSON still has its answer.
        let query = r#"map(select(.bucket == "fail"))"#;
        let stale = json::parse(
            &self
                .pr_checks("name,bucket,workflow,event,completedAt,link", query)
                .out,
        );
        let stale = stale.as_ref().map_or(&[][..], Value::items);
        if !stale.is_empty() {
            match self.newer_runs(stale) {
                Err(why) if net_error(&why) => {
                    self.net_retry(&why)?;
                    return Ok(Read::Again);
                }
                // gate: none
                Err(why) => {
                    return fail(
                        "checks",
                        format!(
                            "{failed} (reading the runs on the head: {})",
                            lastline(&why)
                        ),
                    )
                }
                Ok(0) => {}
                Ok(_) => {
                    println!(
                        "checks: failed: {}; waiting on the newer run of its workflow on the head",
                        names(stale)
                    );
                    self.nap(self.k.queued_poll);
                    return Ok(Read::Fresh);
                }
            }
        }
        // gate: none
        fail("checks", format!("{failed}{}", self.lost_runner_note("")))
    }

    /// Whether a green read waits instead: on an open run on HEAD with no check for its jobs yet or a re-run that never
    /// started, or on a check the base requires that the head does not list.
    fn green_held(&mut self, listed: &[Value]) -> Gate<bool> {
        if self.rerun_pending(listed)? {
            self.unlisted = 0;
            return Ok(true);
        }
        self.required_unlisted(listed)
    }

    /// Whether none of the last PRs merged into the base reported any of MISSING, so its app is gone and the ruleset
    /// only names it: fleet-platform's main kept "GitGuardian Security Checks" after the app stopped reporting. Read
    /// once per run; a failed read is retried next poll, never cached. Only --admin merges past one, as GitHub's does; a
    /// check that reports and fails is listed, so it never reaches this.
    fn dead_required(&mut self, missing: &[String]) -> bool {
        if self.dead_seen.is_none() {
            let (base, n) = (self.c.base.clone(), self.k.dead_prs.to_string());
            let tail = [
                "--base",
                &base,
                "--search",
                "is:merged",
                "--limit",
                &n,
                "--json",
                "statusCheckRollup",
            ];
            let got = self.gh_r(&["pr", "list"], &tail);
            if !got.ok {
                println!(
                    "checks: reading {}'s last merged PRs for a dead check failed: {}",
                    self.c.onto(),
                    lastline(&got.both())
                );
                return false;
            }
            self.dead_seen = json::parse(&got.out);
        }
        let prs = self.dead_seen.as_ref().map_or(&[][..], Value::items);
        let seen = |name: &String| {
            let mut all = prs.iter().flat_map(|p| p.at("statusCheckRollup").items());
            all.any(|s| s.or("name", s.at("context")).as_str() == Some(name))
        };
        !prs.is_empty() && !missing.iter().any(seen)
    }

    /// Whether the head has not registered a check the base requires, after its wait.
    fn required_unlisted(&mut self, listed: &[Value]) -> Gate<bool> {
        let have = |n: &String| {
            listed
                .iter()
                .any(|c| c.or("name", c.at("context")).as_str() == Some(n))
        };
        let missing: Vec<String> = self
            .policy()
            .names
            .iter()
            .filter(|n| !have(n))
            .cloned()
            .collect();
        if missing.is_empty() {
            return Ok(false);
        }
        let (onto, named) = (self.c.onto(), missing.join(", "));
        // unlisted > 0: one poll has passed with every listed check done, so a late-registering workflow had its chance.
        if self.admin && self.unlisted > 0 && self.dead_required(&missing) {
            println!("checks: {onto} requires {named}, which none of its last {} merged PRs reported (a removed app); --admin merges past it", self.k.dead_prs);
            return Ok(false);
        }
        self.unlisted += 1;
        if self.unlisted > self.k.first_run_tries {
            // gate: none
            return fail("checks", format!("required check {named} never registered on the head {} in {} x {}s, so {onto} would refuse the merge: gh run list --commit {} shows whether its workflow ran", self.short(), self.k.first_run_tries, self.k.queued_poll, self.here()));
        }
        println!("checks: green so far, but {onto} requires {named}, which the head has not registered yet; waiting on it");
        self.nap(self.k.queued_poll);
        Ok(true)
    }

    /// "; " and ci-lost-runner's line for each red job of the PR that lost its runner: its machine and that machine's
    /// boot. Nothing for a red that lost none, or when a read fails. Why: a red a reboot cut read like a code red
    /// (ar-7471).
    fn lost_runner_note(&self, rollup: &str) -> String {
        let mut rollup = rollup.to_string();
        if rollup.is_empty() {
            let got = self.rollup();
            if !got.ok {
                return String::new();
            }
            rollup = got.out;
        }
        let ids = Ci::of(&rollup).red_ids;
        if ids.is_empty() || ids == "-" {
            return String::new();
        }
        let bin = crate::var_or(
            "LOST_RUNNER_BIN",
            &format!("{}/ci-lost-runner", self.c.land_bin),
        );
        let repo = self.c.nwo().unwrap_or("{owner}/{repo}");
        let (_, out, _) =
            crate::land::gate::ctx::run(std::process::Command::new(bin).args([repo, &ids]));
        out.lines().map(|l| format!("; {l}")).collect()
    }

    /// Why a land with no check reported on the head is refused, after its tries and any first-run wait; None lands on
    /// the local gate.
    pub(super) fn no_checks_refusal(&mut self) -> Option<String> {
        if self.c.tier == "3" {
            return Some(
                "none reported, and a tier-3 item lands only on checks that ran green".into(),
            );
        }
        if self.ran_checks {
            return Some(
                "none reported, and --ran-checks lands only on checks that ran green".into(),
            );
        }
        if self.had_checks {
            // A head pushed by catch_up gets the runs the gate's head had; none yet means they have not started, and
            // landing it would merge a tree no check has seen (dotfiles #1504).
            return Some(format!("none reported on the pushed head {}, though the gate's head ran green: re-run once its checks start", self.short()));
        }
        if !self.policy().required {
            return None;
        }
        // A Checks run that ends with no job reports no check and has nothing left to wait on (#2141), and GitHub
        // refuses the merge while a required check is missing on the head.
        let runs = if self.c.fj.is_empty() {
            format!("gh run list --commit {} shows whether a run exists (none yet: re-run once it does; one that ended with no job never started: gh run rerun it)", self.here())
        } else {
            format!(
                "the repo's Actions page shows whether a run exists for {}",
                self.short()
            )
        };
        // gate: al-no-checks
        Some(format!("none reported on the head, and {} requires checks, so {} would refuse the merge: {runs}, then re-run", self.c.onto(), self.forge()))
    }

    /// Whether a land with no check that no_checks_refusal would refuse waited for the head's first run, once a queued
    /// poll up to a number of times past TRIES. Only a head with workflow files waits: in a repo with none, no run is
    /// coming.
    fn first_run_wait(&mut self, tries: u32) -> bool {
        let extra = tries.saturating_sub(self.k.tries);
        if extra >= self.k.first_run_tries
            || self.no_checks_refusal().is_none()
            || !self.has_workflows(&super::WORKFLOWS)
        {
            return false;
        }
        if extra == 0 {
            println!("checks: none reported yet, which this land would refuse; waiting up to {} x {}s for the head's first run", self.k.first_run_tries, self.k.queued_poll);
        }
        self.nap(self.k.queued_poll);
        true
    }
}

#[cfg(test)]
pub(super) mod flow;
#[cfg(test)]
mod forgejo;
#[cfg(test)]
mod handoff;
#[cfg(test)]
mod none;
#[cfg(test)]
mod reds;

/// What a watch's red names, from the failed-and-cancelled name list OUT.
#[derive(Debug, PartialEq)]
enum Reds {
    /// These checks, joined.
    Named(String),
    /// Only the review status REVIEW_CONTEXT, which is no check.
    Review,
    /// None: the read failed or nothing is red.
    Unnamed,
}

/// The reds in OUT, a JSON list of names that read OK; a failed read with no list names none, so its error is the
/// verdict. REVIEW is the review status's context, dropped from the names (ar-12647).
fn reds(out: &str, ok: bool, review: Option<&str>) -> Result<Reds, String> {
    let list = match json::parse(out) {
        Some(Value::Arr(l)) => l,
        _ if out.is_empty() || !ok => return Ok(Reds::Unnamed),
        _ => {
            return Err(format!(
                "reading the failed checks: not a name list: {}",
                lastline(out)
            ))
        }
    };
    let (reviews, named): (Vec<&str>, Vec<&str>) = list
        .iter()
        .filter_map(Value::as_str)
        .partition(|n| Some(*n) == review);
    Ok(match (named.is_empty(), reviews.is_empty()) {
        (false, _) => Reds::Named(named.join(", ")),
        (true, false) => Reds::Review,
        (true, true) => Reds::Unnamed,
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::scripted;
    use super::*;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn statuses_that_do_not_read_are_no_verdict_and_never_no_checks() {
        let of = |s: &str| {
            let ci = Ci::of_statuses(s);
            (ci.verdict, ci.live)
        };
        assert_eq!(of("[]"), ("NONE", false));
        assert_eq!(of("<html>"), ("", true));
        assert_eq!(
            of(r#"[{"context":"a","state":"FAILURE"}]"#),
            ("FAIL", false)
        );
        // a second agent's fail verdict is a review and no red check
        assert_eq!(of(r#"[{"context":"review","state":"FAILURE"}]"#).0, "NONE");
    }

    #[test]
    fn a_cancelled_check_the_rollup_does_not_list_is_not_covered_by_it() {
        let rollup = json::parse(r#"{"statusCheckRollup":[{"name":"a"}]}"#).unwrap();
        let c = |n: &str| vec![json::parse(&format!(r#"{{"name":"{n}"}}"#)).unwrap()];
        assert!(lists_all(&rollup, &c("a")) && !lists_all(&rollup, &c("b")));
    }

    /// One merged PR whose one check goes by KEY (`name` or `context`) NAME.
    fn merged_with(key: &str, name: &str) -> String {
        format!(r#"[{{"statusCheckRollup":[{{"{key}":"{name}"}}]}}]"#)
    }

    #[test]
    fn a_required_check_is_dead_only_when_merged_prs_read_and_none_reported_it() {
        let missing = ["Guard".to_string(), "Scan".to_string()];
        for (prs, dead) in [
            (merged_with("name", "test"), true),
            (merged_with("name", "Guard"), false),
            (merged_with("context", "Scan"), false),
            ("[]".to_string(), false),
        ] {
            let s = Script::new();
            s.ok("pr list", &prs);
            assert_eq!(scripted(&s, "").dead_required(&missing), dead, "{prs}");
        }
    }

    #[test]
    fn a_failed_read_of_the_merged_prs_is_made_again_and_a_good_one_is_kept() {
        let s = Script::new();
        s.on("pr list", 1, "", "HTTP 404: Not Found")
            .ok("pr list", &merged_with("name", "test"));
        let mut l = scripted(&s, "");
        let missing = ["Guard".to_string()];
        assert!(!l.dead_required(&missing));
        assert!(l.dead_required(&missing) && l.dead_required(&missing));
        assert_eq!(s.count("pr list"), 2);
    }

    #[test]
    fn a_lost_runner_is_looked_up_only_for_a_red_check_with_a_job() {
        let rollup = |end: &str, url: &str| {
            format!(
                r#"{{"statusCheckRollup":[{{"name":"t","status":"COMPLETED","conclusion":"{end}","detailsUrl":"{url}"}}]}}"#
            )
        };
        let job = "https://github.com/o/r/actions/runs/5/job/77";
        let note = |read: &str, rc: i32, given: &str| {
            let s = Script::new();
            s.ok("ci-lost-runner", "job 77 lost m1\nm1 rebooted\n").on(
                "pr view 42 --json statusCheckRollup",
                rc,
                read,
                "",
            );
            (
                scripted(&s, "").lost_runner_note(given),
                s.count("ci-lost-runner"),
                s.count("pr view"),
            )
        };
        let red = rollup("FAILURE", job);
        let said = "; job 77 lost m1; m1 rebooted".to_string();
        assert_eq!(note("", 1, &red), (said.clone(), 1, 0));
        assert_eq!(note(&red, 0, ""), (said, 1, 1), "no rollup given: read");
        assert_eq!(note("", 1, ""), (String::new(), 0, 1));
        for none in [rollup("SUCCESS", job), rollup("FAILURE", "https://x/y")] {
            assert_eq!(note("", 1, &none), (String::new(), 0, 0), "{none}");
        }
    }
}
