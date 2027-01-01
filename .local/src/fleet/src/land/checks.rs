//! agent-land's check reads, functions a landing calls (`gate::facts`, `gate::writes`) on its PR (`pr::Pr`). GitHub
//! only: Forgejo has no run list or check watch a script reads here (its checks are `pr::head_checks`).
//!
//! - `watch_live SECONDS POLL`: wait up to SECONDS on the PR's checks, as `gh pr checks --watch
//!   --fail-fast` did: the last read's output on stdout; exit 0 all green, 1 a failed check or a failed read,
//!   124 at SECONDS.
//! - `reopen`: close and reopen the PR; a failure's line on stdout, for `fail checks`, exit 1.
//! - `open_pending BASE`: the open, non-draft PRs on BASE other than this one whose run is in flight, one
//!   `NUMBER HEAD-OID` a line; exit 1 when gh could not list them, and no answer with `fj` set.
//!
//! Why each piece is here:
//! - gh's stderr is held back on a success: gh 2.105 writes an "event listen" hint to stderr on a successful
//!   `pr view` and `api` call, which read into the PR fields and the attributed file list (2026-11-19).
//! - gh from a checkout reaped under a running landing runs from / (`pr::reaped`, ar-9819).
//! - The watch is the one sampling loop: GitHub sends no event the CLI can await, so a plain `gh pr checks`
//!   (exit 8 while one is pending) runs every POLL seconds (the caller's `gh_wrap::poll_gap`, which slows as its
//!   wait grows), which the gh wrapper routes to the App. The
//!   wrapper never routes a `--watch`, so each watcher spent 4 GraphQL calls per 30 s of the human's own
//!   budget. Each PR has one watcher, so a poll first asks what every landing on the repo asks ([`rolls_args`]), one
//!   shared answer a POLL_SHARE_S: 7513 polls on 2027-01-01 were 1544 such questions (ar-13439). It only says "still
//!   pending"; a verdict is always the PR's own fresh `gh pr checks`. The clock is AGENT_LAND_CLOCK's file when set,
//!   so a test moves it without sleeping, else wall time.
//! - A required status nobody has posted (EXPECTED) may wait on a person, so it is not in flight.

use std::process::{Command, Output, Stdio};
use std::time::Instant;

use super::cli::NO_ANSWER;
use super::plumb::lastline;
use super::pr::{gh, gh_aged, pause, reaped, Pr};
use crate::gh_wrap::{POLL_SHARE_S, SHARE_ENV};
use crate::pr_ci::{Checks, Settings};
use fleet_base::call::{emit, strs};
use fleet_base::json::{self, Value};
use fleet_base::kept::Ran;
use fleet_base::kept::Ran;

/// The exit `gh pr checks` gives while a check is pending.
const PENDING: i32 = 8; // mechanism: gh's own exit for a pending check
/// The exit `timeout` gives at its limit, which the caller reads as "still pending".
pub(super) const TIMED_OUT: i32 = 124; // mechanism: coreutils timeout's exit

/// What the watch reads and does, so the tests script it.
trait Watch {
    /// The repo's shared read, bounded by LEFT seconds, shows the PR pending with nothing red.
    fn still_pending(&mut self, left: u64) -> bool;
    /// One `gh pr checks`, bounded by LEFT seconds: its exit and its output (stdout, then stderr).
    fn checks(&mut self, left: u64) -> (i32, String);
    /// Seconds on the landing's clock.
    fn waited(&mut self) -> Result<u64, String>;
    fn sleep(&mut self, s: u64);
}

/// The seconds left to END on the landing's clock, or how the watch ends.
fn rest_of(w: &mut impl Watch, end: u64) -> Result<u64, (i32, Option<String>)> {
    match w.waited() {
        Err(why) => Err((NO_ANSWER, Some(why))),
        Ok(now) if now >= end => Err((TIMED_OUT, None)),
        Ok(now) => Ok(end - now),
    }
}

/// The watch: one read per POLL while a check is pending, until SECS are spent: the repo's shared one, and the PR's own
/// when that does not show it pending. Its exit and the output to print (none at the limit when no read is left to time).
fn watch(w: &mut impl Watch, secs: u64, poll: u64) -> (i32, Option<String>) {
    let t0 = match w.waited() {
        Ok(t) => t,
        Err(why) => return (NO_ANSWER, Some(why)),
    };
    let end = secs + t0;
    loop {
        let mut rest = match rest_of(w, end) {
            Ok(s) => s,
            Err(ended) => return ended,
        };
        if !w.still_pending(rest) {
            // The shared read spent some of it.
            rest = match rest_of(w, end) {
                Ok(s) => s,
                Err(ended) => return ended,
            };
            let (rc, out) = w.checks(rest);
            if rc != PENDING {
                return (rc, Some(out));
            }
        }
        w.sleep(rest.min(poll));
    }
}

/// The question every landing on PR's repo asks alike: each open PR's checks. None when the landing names no repo, whose
/// answer would not be shared.
fn rolls_args(pr: &Pr) -> Option<Vec<String>> {
    let repo = [pr.repo.as_str(), pr.owner_repo()]
        .into_iter()
        .find(|r| r.contains('/'))?;
    Some(strs(&[
        "pr",
        "list",
        "-R",
        repo,
        "--state",
        "open",
        "--limit",
        "100",
        "--json",
        "number,statusCheckRollup",
    ]))
}

/// LIST, the answer to [`rolls_args`], shows PR N with a check pending and none red. A PR it does not hold, or one with
/// no check yet, is not. A red `pr_ci` gives no say on the PR (PR_CI_NO_VERDICT, the review status) does not end the wait
/// while a check that counts runs; the PR's own read still sees it once none does.
fn pending_in(list: &[u8], n: &str) -> bool {
    let Some(list) = json::parse(&String::from_utf8_lossy(list)) else {
        return false;
    };
    let Some(p) = list.items().iter().find(|p| p.at("number").text() == n) else {
        return false;
    };
    let set = Settings::from_env();
    let read = Checks::read(p, &set);
    read.is_ok_and(|c| c.live() && c.ci() == "PENDING")
}

/// The watch on the live forge: gh through the `timeout` program, the landing's clock.
struct Live<'a> {
    pr: &'a Pr,
    clock: String,
    t0: Instant,
}

impl Live<'_> {
    /// `gh ARGS` for at most LEFT seconds.
    fn gh(&self, left: u64, args: &[String], share: Option<u64>) -> std::io::Result<Output> {
        // timeout runs the gh on PATH, so it leaves a reaped cwd itself.
        let mut cmd = Command::new("timeout");
        cmd.arg(left.to_string()).arg("gh").args(args);
        cmd.stdin(Stdio::null());
        reaped(&mut cmd, self.pr);
        if let Some(secs) = share {
            cmd.env(SHARE_ENV, secs.to_string());
        }
        fleet_base::output(&mut cmd)
    }
}

impl Watch for Live<'_> {
    fn still_pending(&mut self, left: u64) -> bool {
        // A list that could not be read says nothing: the PR's own read follows, and says why if it fails too.
        rolls_args(self.pr)
            .and_then(|a| self.gh(left, &a, Some(POLL_SHARE_S)).ok())
            .is_some_and(|o| o.status.success() && pending_in(&o.stdout, &self.pr.n))
    }

    fn checks(&mut self, left: u64) -> (i32, String) {
        let mut a = strs(&["pr", "checks", &self.pr.n]);
        a.extend(self.pr.r());
        match self.gh(left, &a, None) {
            Ok(o) => (
                o.status.code().unwrap_or(NO_ANSWER),
                format!(
                    "{}{}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                ),
            ),
            Err(e) => (NO_ANSWER, format!("timeout: {e}")),
        }
    }

    fn waited(&mut self) -> Result<u64, String> {
        if self.clock.is_empty() {
            return Ok(self.t0.elapsed().as_secs());
        }
        std::fs::read_to_string(&self.clock)
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .ok_or(format!(
                "agent-land: AGENT_LAND_CLOCK {} holds no seconds",
                self.clock
            ))
    }

    fn sleep(&mut self, s: u64) {
        pause(s);
    }
}

/// The watch of PR's checks for up to SECS, read every POLL: gh's own 0 and 1, `timeout`'s 124, and 1 for any other.
pub(super) fn watch_live(pr: &Pr, secs: u64, poll: u64) -> i32 {
    let mut live = Live {
        pr,
        clock: fleet_base::var("AGENT_LAND_CLOCK"),
        t0: Instant::now(),
    };
    let (rc, out) = watch(&mut live, secs, poll);
    if let Some(out) = out {
        emit(out.trim_end_matches('\n'));
    }
    match rc {
        0 | TIMED_OUT => rc,
        _ => NO_ANSWER,
    }
}

/// Close and reopen, so GitHub sends a reopened event and starts the PR's pull_request runs
/// (outage_retrigger). A reopen that fails leaves the PR closed, so its line names the command that reopens it.
pub(super) fn reopen(pr: &Pr) -> i32 {
    match reopened(pr) {
        Ok(()) => 0,
        Err(why) => {
            emit(why);
            NO_ANSWER
        }
    }
}

/// [`reopen`]'s close and reopen, or the line that says which failed.
fn reopened(pr: &Pr) -> Result<(), String> {
    let n = &pr.n;
    let call = |verb: &str| {
        let mut a = strs(&["pr", verb, n]);
        a.extend(pr.r());
        gh(&a, None, pr)
    };
    call("close")
        .map_err(|f| format!("closing #{n} to re-trigger its CI: {}", lastline(&f.text())))?;
    call("reopen").map_err(|f| {
        let r = pr.r();
        let r = if r.is_empty() {
            String::new()
        } else {
            format!(" {}", r.join(" "))
        };
        format!(
            "#{n} is closed and its reopen failed ({}): gh pr reopen {n}{r}, then re-run",
            lastline(&f.text())
        )
    })?;
    Ok(())
}

/// The `NUMBER HEAD-OID` rows of the PRs in LIST (gh's `pr list --json number,isDraft,headRefOid,
/// statusCheckRollup`) other than N and not drafts whose run is in flight: a check run not completed, a
/// status posted pending, or no check on the head yet (a push seconds old registers its runs after it).
fn pending_rows(list: &Value, n: &str) -> Vec<String> {
    let in_flight = |c: &Value| match c.at("__typename").text().as_str() {
        "CheckRun" => c.at("status").text() != "COMPLETED",
        "StatusContext" => c.at("state").text() == "PENDING",
        _ => false,
    };
    list.items()
        .iter()
        .filter(|p| p.at("number").text() != n && !p.at("isDraft").truthy())
        .filter(|p| {
            let roll = p.at("statusCheckRollup").items();
            roll.is_empty() || roll.iter().any(in_flight)
        })
        .map(|p| format!("{} {}", p.at("number").text(), p.at("headRefOid").text()))
        .collect()
}

/// The `NUMBER HEAD-OID` rows of the open PRs on BASE whose run is in flight (see [`pending_rows`]), one a line, as
/// another landing read them up to SECS seconds ago.
pub(super) fn open_pending(pr: &Pr, base: &str, secs: u64) -> Ran {
    let said = |rc: i32, out: String| Ran {
        rc,
        out,
        err: String::new(),
    };
    if !pr.fj.is_empty() {
        return said(0, String::new());
    }
    let mut a = strs(&["pr", "list"]);
    a.extend(pr.r());
    a.extend(strs(&[
        "--base",
        base,
        "--state",
        "open",
        "--limit",
        "100",
        "--json",
        "number,isDraft,headRefOid,statusCheckRollup",
    ]));
    let Ok(out) = gh_aged(&a, pr, secs) else {
        return said(NO_ANSWER, String::new());
    };
    let Some(list) = json::parse(&String::from_utf8_lossy(&out)) else {
        return said(NO_ANSWER, String::new());
    };
    said(
        0,
        pending_rows(&list, &pr.n)
            .iter()
            .map(|row| format!("{row}\n"))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// Reads in order; each sleep moves the clock on by its seconds, each read by none.
    struct Fake {
        reads: VecDeque<(i32, &'static str)>,
        clock: u64,
        slept: Vec<u64>,
        lefts: Vec<u64>,
        /// The shared read's answers in order, each taking 2 s; none left is "not shown pending", at no time.
        shared: VecDeque<bool>,
    }

    impl Fake {
        fn new(reads: &[(i32, &'static str)]) -> Fake {
            Fake {
                reads: reads.iter().copied().collect(),
                clock: 0,
                slept: vec![],
                lefts: vec![],
                shared: VecDeque::new(),
            }
        }
    }

    impl Watch for Fake {
        fn still_pending(&mut self, _: u64) -> bool {
            let said = self.shared.pop_front();
            self.clock += if said.is_some() { 2 } else { 0 };
            said.unwrap_or(false)
        }
        fn checks(&mut self, left: u64) -> (i32, String) {
            self.lefts.push(left);
            let (rc, out) = self.reads.pop_front().expect("an unexpected read");
            (rc, out.to_string())
        }
        fn waited(&mut self) -> Result<u64, String> {
            Ok(self.clock)
        }
        fn sleep(&mut self, s: u64) {
            self.slept.push(s);
            self.clock += s;
        }
    }

    #[test]
    fn a_watch_reads_again_while_a_check_is_pending_and_returns_the_read_that_is_not() {
        let mut w = Fake::new(&[(8, "a\tpending"), (8, "a\tpending"), (0, "a\tpass")]);
        assert_eq!(watch(&mut w, 600, 60), (0, Some("a\tpass".into())));
        assert_eq!(w.slept, vec![60, 60]);
        assert_eq!(w.lefts, vec![600, 540, 480]);
        // A failed check or a failed read is the verdict, with its output and gh's status.
        let mut w = Fake::new(&[(8, "p"), (1, "a\tfail")]);
        assert_eq!(watch(&mut w, 600, 60), (1, Some("a\tfail".into())));
    }

    #[test]
    fn a_watch_ends_at_its_seconds_with_the_timeout_exit_and_waits_no_longer_than_what_is_left() {
        let mut w = Fake::new(&[(8, "p"), (8, "p"), (8, "p")]);
        assert_eq!(watch(&mut w, 130, 60), (TIMED_OUT, None));
        // 130 s: reads at 0, 60 and 120, the last wait only the 10 s left.
        assert_eq!(w.slept, vec![60, 60, 10]);
        // A read `timeout` cut is still the output it had, with its 124.
        let mut w = Fake::new(&[(TIMED_OUT, "partial")]);
        assert_eq!(watch(&mut w, 30, 60), (TIMED_OUT, Some("partial".into())));
        // No seconds left: no read at all.
        let mut w = Fake::new(&[]);
        assert_eq!(watch(&mut w, 0, 60), (TIMED_OUT, None));
    }

    #[test]
    fn a_watch_whose_clock_cannot_be_read_stops_naming_why() {
        struct Broken;
        impl Watch for Broken {
            fn still_pending(&mut self, _: u64) -> bool {
                unreachable!()
            }
            fn checks(&mut self, _: u64) -> (i32, String) {
                unreachable!()
            }
            fn waited(&mut self) -> Result<u64, String> {
                Err("clock".into())
            }
            fn sleep(&mut self, _: u64) {}
        }
        assert_eq!(
            watch(&mut Broken, 60, 60),
            (NO_ANSWER, Some("clock".into()))
        );
    }

    #[test]
    fn a_pr_the_shared_read_shows_pending_is_not_read_itself_and_its_verdict_is_its_own_read() {
        let mut w = Fake::new(&[(0, "a\tpass")]);
        w.shared = [true, true, false].into();
        assert_eq!(watch(&mut w, 600, 60), (0, Some("a\tpass".into())));
        assert_eq!(w.slept, vec![60, 60]);
        // One read of its own, in what the three shared ones of 2 s left.
        assert_eq!(w.lefts, vec![474]);
        // A shared read that spends the last seconds ends the watch with no other read.
        let mut w = Fake::new(&[]);
        w.shared = [false].into();
        assert_eq!(watch(&mut w, 2, 60), (TIMED_OUT, None));
    }

    fn pr(n: &str, repo: &str, pr_ref: &str) -> Pr {
        Pr {
            n: n.into(),
            repo: repo.into(),
            fj: String::new(),
            pr_ref: pr_ref.into(),
        }
    }

    const ROLLS: &str = r#"[
      {"number":7,"statusCheckRollup":[
        {"__typename":"CheckRun","name":"a","workflowName":"w","status":"COMPLETED","conclusion":"SUCCESS"},
        {"__typename":"CheckRun","name":"b","workflowName":"w","status":"IN_PROGRESS","conclusion":""}]},
      {"number":8,"statusCheckRollup":[{"__typename":"StatusContext","context":"c","state":"PENDING"}]},
      {"number":9,"statusCheckRollup":[
        {"__typename":"CheckRun","name":"a","workflowName":"w","status":"COMPLETED","conclusion":"FAILURE"},
        {"__typename":"CheckRun","name":"b","workflowName":"w","status":"IN_PROGRESS","conclusion":""}]},
      {"number":10,"statusCheckRollup":[
        {"__typename":"CheckRun","name":"a","workflowName":"w","status":"COMPLETED","conclusion":"SUCCESS"}]},
      {"number":11,"statusCheckRollup":[]}
    ]"#;

    #[test]
    fn the_shared_read_says_pending_only_for_a_pr_it_holds_with_a_check_running_and_none_red() {
        let said = |n: &str| pending_in(ROLLS.as_bytes(), n);
        assert!(said("7") && said("8"));
        // NEGATIVE CONTROL: a red beside a running check, a finished head, one with no check, and a PR not in the list.
        for n in ["9", "10", "11", "12"] {
            assert!(!said(n), "#{n}");
        }
        assert!(!pending_in(b"", "7"));
    }

    #[test]
    fn a_red_with_no_say_on_the_pr_does_not_end_the_wait_and_alone_is_left_to_the_prs_own_read() {
        let muted = r#"{"name":"drop","workflowName":"Drop closed gates","status":"COMPLETED","conclusion":"FAILURE"}"#;
        let list = |more: &str| format!(r#"[{{"number":7,"statusCheckRollup":[{muted}{more}]}}]"#);
        let running = r#",{"name":"a","workflowName":"w","status":"IN_PROGRESS","conclusion":""}"#;
        assert!(pending_in(list(running).as_bytes(), "7"));
        assert!(!pending_in(list("").as_bytes(), "7"));
    }

    #[test]
    fn watches_on_one_repo_inside_poll_share_s_make_one_request_and_each_reads_pending() {
        let d = agent_core::files::private_temp_dir("land-checks").expect("a temp dir");
        let mut asked = 0;
        // Two watches of #7 and one of #8, which names its repo by its ref alone.
        for p in [
            pr("7", "acme/x", "acme/x#7"),
            pr("7", "acme/x", "acme/x#7"),
            pr("8", "", "acme/x#8"),
        ] {
            let args = rolls_args(&p).expect("a repo");
            let out = crate::gh_wrap::shared_read(&d, &args, POLL_SHARE_S, || {
                asked += 1;
                ROLLS.into()
            })
            .expect("a read that is shared");
            assert!(pending_in(&out, &p.n), "#{}", p.n);
        }
        assert_eq!(asked, 1);
        assert_eq!(rolls_args(&pr("7", "", "#7")), None);
        std::fs::remove_dir_all(&d).expect("the temp dir goes");
    }

    fn rows(list: &str) -> Vec<String> {
        pending_rows(&json::parse(list).unwrap(), "7")
    }

    #[test]
    fn a_pr_is_in_flight_on_an_open_check_run_a_pending_status_or_no_check_yet() {
        let list = r#"[
          {"number":7,"isDraft":false,"headRefOid":"own","statusCheckRollup":[]},
          {"number":8,"isDraft":true,"headRefOid":"draft","statusCheckRollup":[]},
          {"number":9,"isDraft":false,"headRefOid":"new","statusCheckRollup":[]},
          {"number":10,"isDraft":false,"headRefOid":"run","statusCheckRollup":[
            {"__typename":"CheckRun","status":"COMPLETED"},{"__typename":"CheckRun","status":"IN_PROGRESS"}]},
          {"number":11,"isDraft":false,"headRefOid":"status","statusCheckRollup":[
            {"__typename":"StatusContext","state":"PENDING","context":"ci"}]},
          {"number":12,"isDraft":false,"headRefOid":"done","statusCheckRollup":[
            {"__typename":"CheckRun","status":"COMPLETED"},{"__typename":"StatusContext","state":"SUCCESS","context":"ci"}]},
          {"number":13,"isDraft":false,"headRefOid":"expected","statusCheckRollup":[
            {"__typename":"StatusContext","state":"EXPECTED","context":"ci"}]}
        ]"#;
        // NEGATIVE CONTROL: this PR, a draft, a finished head and an EXPECTED status are never in flight.
        assert_eq!(rows(list), vec!["9 new", "10 run", "11 status"]);
        assert!(rows("[]").is_empty());
    }

    /// A reopen that fails after the close leaves the PR closed, so the line names the command that reopens it. This
    /// was an agent_land_outage.bats case.
    #[test]
    fn a_reopen_that_fails_after_the_close_names_the_command_that_reopens_the_pr() {
        let s = fleet_base::test_util::calls::Script::new();
        s.ok("gh pr close 42", "");
        s.on(
            "gh pr reopen 42",
            1,
            "",
            "GraphQL: Could not open the pull request\n",
        );
        let pr = |repo: &str| pr("42", repo, "");
        assert_eq!(
            reopened(&pr("")),
            Err("#42 is closed and its reopen failed (GraphQL: Could not open the pull request): gh pr reopen 42, then re-run".into())
        );
        assert_eq!(
            reopened(&pr("o/r")),
            Err("#42 is closed and its reopen failed (GraphQL: Could not open the pull request): gh pr reopen 42 -R o/r, then re-run".into())
        );
        assert_eq!(s.count("gh pr close 42"), 2);
    }
}
