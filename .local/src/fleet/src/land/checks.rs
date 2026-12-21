//! agent-land's gh calls and check reads, as `agent-land store` ops: what lib/forge.sh's gh wrappers and
//! check reads were in bash, which its callers (the entry, checks.sh, gates.sh, outage.sh) now call
//! through `land_store` and `gh_read`. GitHub only: Forgejo has no run list or check watch a script reads
//! here (its checks are `pr-head-checks`, op of `pr`).
//!
//! - `gh [--pr-ref REF] -- ARGS...`: gh with its stderr held back unless it fails. Its stdout on success;
//!   on a failure the stdout and the stderr each on its own stream, exit 1 (gh's own status, 8 for a pending
//!   check, is not kept: only `pr-checks-watch` reads it).
//! - `gh-read --err FILE [--pr-ref REF] -- ARGS...`: gh's stdout always, and a failed gh's stderr in FILE (the
//!   bash `gh_read` keeps it in `gh_err`); exit 0 or 1. A warning gh prints beside an answer is never part
//!   of it.
//! - `pr-checks-watch SECONDS POLL`: wait up to SECONDS on the PR's checks, as `gh pr checks --watch
//!   --fail-fast` did: the last read's output on stdout; exit 0 all green, 1 a failed check or a failed read,
//!   124 at SECONDS (which `land_store` passes through).
//! - `pr-reopen`: close and reopen the PR; a failure's line on stdout, for `fail checks`, exit 1.
//! - `pr-open-pending BASE REMOTE QUEUE-FILE`: the open, non-draft PRs on BASE other than this one whose run
//!   is in flight, one `NUMBER HEAD-OID` a line; exit 1 when gh could not list them.
//!
//! Each op takes the landing as `--pr N --repo OWNER/REPO --fj HOST/OWNER/REPO --pr-ref OWNER/REPO#N`
//! (`pr`'s flags), except the two gh calls, which take `--pr-ref` alone. `pr-checks-watch` and
//! `pr-open-pending` are read from a GitHub landing: with `--fj` set the second has no answer to give.
//!
//! Why each piece is here:
//! - gh's stderr is held back on a success: gh 2.105 writes an "event listen" hint to stderr on a successful
//!   `pr view` and `api` call, which read into the PR fields and the attributed file list (2026-11-19).
//! - gh from a checkout reaped under a running landing runs from / (`pr::reaped`, ar-9819).
//! - The watch is the one sampling loop: GitHub sends no event the CLI can await, so a plain `gh pr checks`
//!   (exit 8 while one is pending) runs every POLL seconds, which the gh wrapper routes to the App. The
//!   wrapper never routes a `--watch`, so each watcher spent 4 GraphQL calls per 30 s of the human's own
//!   budget. The clock is AGENT_LAND_CLOCK's file when set, so a test moves it without sleeping, else wall time.
//! - A PR queued for a turn in the repo's own landing queue (a pending status the base's QUEUE-FILE names, one
//!   context a line) lands nothing until it gets it, maybe behind this one, so it is not in flight
//!   (unity-core-playground's "Landing lane" held a train's merge-up 3600 s, ar-9892). A required status
//!   nobody has posted (EXPECTED) may wait on a person, so it is not in flight either.

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Instant;

use super::cli::NO_ANSWER;
use super::plumb::lastline;
use super::pr::{gh, gh_out, reaped, strs, Pr, PR_FLAGS};
use crate::call::{emit, need, Call};
use crate::json::{self, Value};

/// The ops this module answers, each with the words it takes (gh and gh-read take any number).
pub(super) const OPS: [(&str, usize); 5] = [
    ("gh", 0),
    ("gh-read", 0),
    ("pr-checks-watch", 2),
    ("pr-reopen", 0),
    ("pr-open-pending", 3),
];

/// The flags OP takes.
pub(super) fn takes(op: &str, k: &str) -> bool {
    match op {
        "gh" => k == "--pr-ref",
        "gh-read" => k == "--pr-ref" || k == "--err",
        _ => super::cli::arity(&OPS, op).is_some() && PR_FLAGS.contains(&k),
    }
}

/// The exit `gh pr checks` gives while a check is pending.
const PENDING: i32 = 8; // mechanism: gh's own exit for a pending check
/// The exit `timeout` gives at its limit, which the caller reads as "still pending".
const TIMED_OUT: i32 = 124; // mechanism: coreutils timeout's exit

/// What the watch reads and does, so the tests script it.
trait Watch {
    /// One `gh pr checks`, bounded by LEFT seconds: its exit and its output (stdout, then stderr).
    fn checks(&mut self, left: u64) -> (i32, String);
    /// Seconds on the landing's clock.
    fn waited(&mut self) -> Result<u64, String>;
    fn sleep(&mut self, s: u64);
}

/// The watch: one plain read of the PR's checks per POLL while one is pending, until SECS are spent. Its
/// exit and the output to print (none at the limit when no read is left to time).
fn watch(w: &mut impl Watch, secs: u64, poll: u64) -> (i32, Option<String>) {
    let t0 = match w.waited() {
        Ok(t) => t,
        Err(why) => return (NO_ANSWER, Some(why)),
    };
    loop {
        let now = match w.waited() {
            Ok(t) => t,
            Err(why) => return (NO_ANSWER, Some(why)),
        };
        let left = (secs + t0).saturating_sub(now);
        if left == 0 {
            return (TIMED_OUT, None);
        }
        let (rc, out) = w.checks(left);
        if rc != PENDING {
            return (rc, Some(out));
        }
        w.sleep(left.min(poll));
    }
}

/// The watch on the live forge: gh through the `timeout` and `sleep` programs, the landing's clock.
struct Live<'a> {
    pr: &'a Pr,
    clock: String,
    t0: Instant,
}

impl Watch for Live<'_> {
    fn checks(&mut self, left: u64) -> (i32, String) {
        // timeout runs the gh on PATH, so it leaves a reaped cwd itself.
        let mut cmd = Command::new("timeout");
        cmd.arg(left.to_string())
            .args(["gh", "pr", "checks", &self.pr.n]);
        cmd.args(self.pr.r()).stdin(Stdio::null());
        reaped(&mut cmd, self.pr);
        match crate::output(&mut cmd) {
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
        // The sleep binary, so the suite's fake sleep sees it.
        let _ = crate::status(Command::new("sleep").arg(s.to_string()));
    }
}

/// pr-checks-watch's exit: gh's own 0 and 1, `timeout`'s 124, and 1 for any other.
fn watch_live(c: &Call, pr: &Pr) -> Result<i32, String> {
    let secs = c.words[0]
        .parse()
        .map_err(|_| format!("{}: SECONDS is a whole number", c.op))?;
    let poll = c.words[1]
        .parse()
        .map_err(|_| format!("{}: POLL is a whole number", c.op))?;
    let mut live = Live {
        pr,
        clock: crate::var("AGENT_LAND_CLOCK"),
        t0: Instant::now(),
    };
    let (rc, out) = watch(&mut live, secs, poll);
    if let Some(out) = out {
        emit(out.trim_end_matches('\n'));
    }
    Ok(match rc {
        0 | TIMED_OUT => rc,
        _ => NO_ANSWER,
    })
}

/// gh-read: gh's stdout, and a failed gh's stderr in the `--err` file.
fn read(c: &Call, pr: &Pr) -> Result<i32, String> {
    let err = need(c, "--err")?;
    let mut cmd = Command::new("gh");
    cmd.args(&c.words)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    reaped(&mut cmd, pr);
    let (rc, stderr) = match crate::output(&mut cmd) {
        Ok(o) => {
            let _ = std::io::stdout().write_all(&o.stdout);
            let ok = o.status.success();
            (
                if ok { 0 } else { NO_ANSWER },
                if ok { vec![] } else { o.stderr },
            )
        }
        Err(e) => (NO_ANSWER, format!("gh: {e}\n").into_bytes()),
    };
    std::fs::write(err, stderr).map_err(|e| format!("{}: {err}: {e}", c.op))?;
    Ok(rc)
}

/// pr-reopen: close and reopen, so GitHub sends a reopened event and starts the PR's pull_request runs
/// (outage_retrigger). A reopen that fails leaves the PR closed, so its line names the command that reopens it.
fn reopen(pr: &Pr) -> i32 {
    let n = &pr.n;
    let call = |verb: &str| {
        let mut a = strs(&["pr", verb, n]);
        a.extend(pr.r());
        gh(&a, None, pr)
    };
    if let Err(f) = call("close") {
        emit(format!(
            "closing #{n} to re-trigger its CI: {}",
            lastline(&f.text())
        ));
        return NO_ANSWER;
    }
    if let Err(f) = call("reopen") {
        let r = pr.r();
        let r = if r.is_empty() {
            String::new()
        } else {
            format!(" {}", r.join(" "))
        };
        emit(format!(
            "#{n} is closed and its reopen failed ({}): gh pr reopen {n}{r}, then re-run",
            lastline(&f.text())
        ));
        return NO_ANSWER;
    }
    0
}

/// The contexts a base's queue-statuses file names: one a line, blank lines and comments dropped.
fn queue_waits(file: &str) -> Vec<String> {
    file.lines()
        .filter(|l| {
            let t = l.trim_start();
            !t.is_empty() && !t.starts_with('#')
        })
        .map(str::to_string)
        .collect()
}

/// The `NUMBER HEAD-OID` rows of the PRs in LIST (gh's `pr list --json number,isDraft,headRefOid,
/// statusCheckRollup`) other than N and not drafts whose run is in flight: a check run not completed, a
/// status posted pending that WAITS does not name, or no check on the head yet (a push seconds old
/// registers its runs after it).
fn pending_rows(list: &Value, n: &str, waits: &[String]) -> Vec<String> {
    let in_flight = |c: &Value| match c.at("__typename").text().as_str() {
        "CheckRun" => c.at("status").text() != "COMPLETED",
        "StatusContext" => {
            c.at("state").text() == "PENDING" && !waits.contains(&c.at("context").text())
        }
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

fn open_pending(pr: &Pr, base: &str, remote: &str, queue_file: &str) -> i32 {
    if !pr.fj.is_empty() {
        return 0;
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
    let Ok(out) = gh(&a, None, pr) else {
        return NO_ANSWER;
    };
    let Some(list) = json::parse(&String::from_utf8_lossy(&out)) else {
        return NO_ANSWER;
    };
    let waits =
        crate::output(Command::new("git").args(["show", &format!("{remote}/{base}:{queue_file}")]))
            .ok()
            .filter(|o| o.status.success())
            .map(|o| queue_waits(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default();
    for row in pending_rows(&list, &pr.n, &waits) {
        emit(row);
    }
    0
}

pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    let pr = Pr::of(c);
    let any = matches!(c.op.as_str(), "gh" | "gh-read");
    if !any {
        let n = super::cli::arity(&OPS, &c.op).unwrap_or(0);
        super::cli::words(c, n)?;
    } else if c.words.is_empty() {
        return Err(format!("{} takes gh's arguments", c.op));
    }
    let w = |i: usize| c.words[i].as_str();
    Ok(match c.op.as_str() {
        "gh" => gh_out(&c.words, None, &pr, true),
        "gh-read" => read(c, &pr)?,
        "pr-checks-watch" => watch_live(c, &pr)?,
        "pr-reopen" => reopen(&pr),
        "pr-open-pending" => open_pending(&pr, w(0), w(1), w(2)),
        op => return Err(format!("no op {op}")),
    })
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
    }

    impl Fake {
        fn new(reads: &[(i32, &'static str)]) -> Fake {
            Fake {
                reads: reads.iter().copied().collect(),
                clock: 0,
                slept: vec![],
                lefts: vec![],
            }
        }
    }

    impl Watch for Fake {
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

    fn rows(list: &str, waits: &[&str]) -> Vec<String> {
        let waits: Vec<String> = waits.iter().map(|s| s.to_string()).collect();
        pending_rows(&json::parse(list).unwrap(), "7", &waits)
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
        assert_eq!(rows(list, &[]), vec!["9 new", "10 run", "11 status"]);
        // NEGATIVE CONTROL: this PR, a draft, a finished head and an EXPECTED status are never in flight, and
        // a pending status the queue file names waits for its turn, so it holds nothing.
        assert_eq!(rows(list, &["ci"]), vec!["9 new", "10 run"]);
        assert!(rows("[]", &[]).is_empty());
    }

    #[test]
    fn the_queue_file_names_one_context_a_line_past_blanks_and_comments() {
        assert_eq!(
            queue_waits("# the lane\n\n  # indented\nLanding lane\n  spaced ctx\n"),
            vec!["Landing lane", "  spaced ctx"]
        );
    }

    #[test]
    fn a_call_the_op_does_not_know_is_refused() {
        let call = |a: &[&str]| {
            Call::parse(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &[]).unwrap()
        };
        assert!(dispatch(&call(&["gh"])).is_err());
        assert!(dispatch(&call(&["gh-read", "--", "pr", "view"])).is_err());
        assert!(dispatch(&call(&["pr-checks-watch", "--", "60"])).is_err());
        assert!(dispatch(&call(&["pr-open-pending", "--", "main"])).is_err());
        assert!(takes("gh", "--pr-ref") && !takes("gh", "--pr"));
        assert!(takes("gh-read", "--err") && !takes("gh", "--err"));
        assert!(takes("pr-reopen", "--fj") && !takes("pr-reopen", "--err"));
    }
}
