//! A landing: the steps of `agent-land <pr>`, over the gates (`super::gate`), the merge queue, the checks and the
//! forge. `Land` is one landing's state; each step is a method in the file of its subject, and a step that stops the
//! landing returns a [`Stop`], which [`main`] prints, records and turns into the exit.

mod after;
mod args;
mod base;
mod checks;
mod dry;
mod finish;
mod handoff;
mod head;
mod item;
mod main;
pub(super) mod one;
mod order;
mod outage;
mod place;
mod record;
mod runs;
mod submodules;

pub use main::main;

use std::collections::HashMap;
use std::process::Command;
use std::time::Instant;

use super::gate::ctx::{cut, git, run, Ctx};
use super::gate::{self, fail, Gate, Stop};
use super::plumb::{lastline, push_why};
use super::pr;
use crate::kept::Ran;
use fleet_base::json::Value;

/// The base conflicts with the head, or moved under it in the head's own files.
const EX_CONFLICT: i32 = 3; // mechanism: the exit the landing's callers read
/// The directories a forge reads workflows from.
const WORKFLOWS: [&str; 3] = [
    ".github/workflows",
    ".forgejo/workflows",
    ".gitea/workflows",
];
/// The statuses a repo's own runner posts on a queued PR: a run waiting only on these is not in flight.
const QUEUE_STATUSES: &str = ".agent-land/queue-statuses";
/// Lines of a refused push's output shown.
const PUSH_SHOW: usize = 40; // mechanism: a hook's last screen, whatever it printed before

/// The waits and tries of a landing. Each has its default here, and an `AGENT_LAND_<NAME>` override that a test sets.
struct Knobs {
    /// Between two reads for a check or a mergeable state GitHub has no event for.
    poll: u64,
    /// Between two reads for a run that has not started, paced to the REST budget.
    queued_poll: u64,
    /// Between two reads of a check that runs: it takes minutes.
    pending_poll: u64,
    /// One pr-checks-watch: a check left IN_PROGRESS with conclusion SUCCESS never ends it.
    watch_timeout: u64,
    /// One whole checks wait, either forge (the slowest PR run seen: 42m, playground 2026-11-22), and a queue's.
    wait_timeout: u64,
    /// Between two reads of a merge queue entry or of a red base: neither has an event a CLI can wait on.
    queue_poll: u64,
    /// How long a red base holds an enqueue before it exits EX_TEMPFAIL.
    red_main_wait: u64,
    /// A re-run makes its new attempt within seconds, so one reading queued with no new job past this never started,
    /// and a first run queued this long on a workflow the base fixed since is cancelled: the PR gate budget, 9.5 min
    /// (~/.local/src/docs/ci.md, Budgets).
    start_budget: u64,
    /// A session waiting past the prompt cache's hour pays a full cache rewrite on its next call, so once its landing
    /// has waited this long the item is handed off (wait_handoff). 0 turns it off.
    handoff_after: u64,
    /// Reads of a head with no check yet: GitHub has no event for a first one.
    tries: u32,
    /// GitHub opens a pull_request run only once it has built the merge ref (seconds to minutes). A land that would be
    /// refused for no checks loses nothing by waiting, so it reads this many more times, a queued poll apart. The same
    /// count bounds the wait for a required check the head lists none of yet.
    first_run_tries: u32,
    /// A cap on a land's outage waits: GitHub's long Actions incidents run hours, and none sends a recovery event.
    outage_wait: u64,
    /// Merged PRs read for a required check that never reports.
    dead_prs: u32,
    /// Lost connections to the API in one wait. Such a read has seen no check fail, so it reads again.
    net_tries: u32,
    /// Lines between two hunks that still read as the same place.
    hunk_near: u64,
    /// Calls of agent-queue while its lock is busy.
    queue_tries: u32,
}

/// `AGENT_LAND_<name>` as a number, else `default`: a value that is no number is not one.
fn knob<T: std::str::FromStr>(name: &str, default: T) -> T {
    fleet_base::var(&format!("AGENT_LAND_{name}"))
        .parse()
        .unwrap_or(default)
}

impl Knobs {
    fn new() -> Knobs {
        let wait_timeout = knob("CHECKS_WAIT_TIMEOUT", 3600);
        Knobs {
            poll: knob("CHECKS_POLL", 10),
            queued_poll: knob("CHECKS_QUEUED_POLL", 60),
            pending_poll: 60, // mechanism: the one cadence while a check runs, paced to the App's budget
            watch_timeout: knob("CHECKS_WATCH_TIMEOUT", 600),
            wait_timeout,
            queue_poll: knob("QUEUE_POLL", 30),
            red_main_wait: knob("RED_MAIN_WAIT", wait_timeout),
            start_budget: knob("RERUN_START_BUDGET", 570),
            handoff_after: knob("HANDOFF_AFTER", 2400),
            tries: knob("CHECKS_TRIES", 12),
            first_run_tries: knob("CHECKS_FIRST_RUN_TRIES", 20),
            outage_wait: knob("OUTAGE_WAIT", 21600),
            dead_prs: knob("CHECKS_DEAD_PRS", 10),
            net_tries: knob("CHECKS_NET_TRIES", 5),
            hunk_near: knob("HUNK_NEAR", 5),
            queue_tries: knob("QUEUE_TRIES", 3),
        }
    }
}

/// What a gh read left.
struct Got {
    ok: bool,
    out: String,
    err: String,
}

impl Got {
    /// Both streams, stdout first.
    fn both(&self) -> String {
        format!("{}{}", self.out, self.err)
    }
}

/// One landing.
struct Land {
    c: Ctx,
    k: Knobs,
    /// The command as given, for the note and the fresh run that repeat it.
    argv: Vec<String>,
    t0: Instant,
    admin: bool,
    ran_checks: bool,
    /// A check was seen on this head or on the one the base was merged into.
    had_checks: bool,
    /// Reads spent on a required check the head lists none of.
    unlisted: u32,
    /// The base's last merged PRs, read once (dead_required).
    dead_seen: Option<Value>,
    stale_done: bool,
    /// When each base commit stale_workflow_run read landed, by sha, so a poll reads a commit's PR once.
    landed_at: std::collections::HashMap<String, i64>,
    /// Connections lost in a row.
    net: u32,
    policy: Option<base::Policy>,
    live_said: String,
    before_waits: u32,
    /// When this landing began to wait its turn on a base that keeps moving.
    turn_t0: Option<u64>,
    turn_spent: bool,
    outage: outage::Outage,
    handoff_off: bool,
    /// The PR is proven the item's, so an unmerged end takes its auto-merge off.
    armed: bool,
    /// The checkout agent-land cut a worktree from, and its own clone: the landing sits in one it made.
    cut_from: String,
    clone_dir: String,
    /// The clone the project map named, and the worktree cut from it at the PR's head.
    home_dir: String,
    cut_tree: String,
    /// The worktree this run locked, and git's lock file for it.
    locked: Option<(String, String)>,
    /// The checksum of the code this run came from.
    code: String,
    /// The PR `--supersedes` names, that PR as a ref once it is proven the item's, and what told the repo.
    sup: String,
    sup_ref: String,
    repo_from: String,
    /// What named the item when `--item` did not.
    implied: String,
    /// The PR's state as the forge last read it.
    state: String,
    url: String,
    /// The merge commit, once the forge names it.
    oid: String,
    /// The merge commit of each other PR the item records.
    prior_oid: HashMap<String, String>,
    /// The name the forge gives each repo the item's refs name.
    canon_seen: HashMap<String, String>,
    /// The item's row, and one an item returned unfinished left started.
    row: Option<record::Row>,
    part_row: Option<record::PartRow>,
    /// The factory definition this landing runs on, read once its project is known: its gates, and the land rules
    /// the second review reads.
    def: Option<agent_core::factory::Factory>,
}

/// SECS as a refusal says it: seconds under two minutes, else whole minutes.
fn since(secs: i64) -> String {
    if secs < 120 {
        format!("{secs}s")
    } else {
        format!("{}m", secs / 60)
    }
}

/// The checks' names, comma-separated.
fn names(checks: &[Value]) -> String {
    checks
        .iter()
        .map(|c| c.or("name", c.at("context")).text())
        .collect::<Vec<_>>()
        .join(", ")
}

impl Land {
    /// The seconds this landing has run. AGENT_LAND_CLOCK's file stands in for the clock in a test.
    fn waited(&self) -> Gate<u64> {
        let clock = fleet_base::var("AGENT_LAND_CLOCK");
        if clock.is_empty() {
            return Ok(self.secs());
        }
        let said = std::fs::read_to_string(&clock).unwrap_or_default();
        // gate: none
        said.trim()
            .parse()
            .or_else(|_| gate::die(format!("AGENT_LAND_CLOCK {clock} holds no seconds")))
    }

    fn secs(&self) -> u64 {
        self.t0.elapsed().as_secs()
    }

    /// Wait SECS: every wait of a landing is a paced read of something that sends no event, and its caller says which.
    fn nap(&self, secs: u64) {
        pr::pause(secs);
    }

    /// The checkout's HEAD.
    fn here(&self) -> String {
        git(&["rev-parse", "HEAD"]).unwrap_or_default()
    }

    fn short(&self) -> String {
        cut(&self.here()).to_string()
    }

    fn forge(&self) -> &'static str {
        if self.c.fj.is_empty() {
            "GitHub"
        } else {
            "Forgejo"
        }
    }

    /// The forge as a failed read names it.
    fn api(&self) -> &'static str {
        if self.c.fj.is_empty() {
            "gh"
        } else {
            "Forgejo"
        }
    }

    /// gh's `-R`, with a leading space when it names a repo.
    fn r_words(&self) -> String {
        gate::ctx::opt(" -R ", &self.c.repo)
    }

    fn gh(&self, args: &[&str]) -> Got {
        match pr::gh(&fleet_base::call::strs(args), None, &self.c.as_pr()) {
            Ok(out) => Got {
                ok: true,
                out: String::from_utf8_lossy(&out).trim_end_matches('\n').into(),
                err: String::new(),
            },
            Err(f) => Got {
                ok: false,
                out: String::from_utf8_lossy(&f.out)
                    .trim_end_matches('\n')
                    .into(),
                err: f.err,
            },
        }
    }

    /// `gh HEAD.. [-R REPO] TAIL..`.
    fn gh_r(&self, head: &[&str], tail: &[&str]) -> Got {
        let r = self.c.as_pr().r();
        let args: Vec<&str> = head
            .iter()
            .copied()
            .chain(r.iter().map(String::as_str))
            .chain(tail.iter().copied())
            .collect();
        self.gh(&args)
    }

    /// `gh pr checks`, which exits non-zero with its answer while a check is pending or red.
    fn pr_checks(&self, fields: &str, query: &str) -> Got {
        let mut tail = vec!["--json", fields];
        if !query.is_empty() {
            tail.extend(["-q", query]);
        }
        self.gh_r(&["pr", "checks", &self.c.pr], &tail)
    }

    fn rollup(&self) -> Got {
        self.gh_r(
            &["pr", "view", &self.c.pr],
            &["--json", "statusCheckRollup"],
        )
    }

    /// The store op OP with the PR's base, for the merge queue and the outage, its stderr shown as it goes: a worker
    /// run's progress and the end of a failing test are there.
    fn queue_op(&self, op: &str, args: &[&str]) -> Ran {
        let mut flags = vec!["--base", self.c.base.as_str()];
        flags.extend(args);
        self.c.op_shown(op, &flags, &[])
    }

    /// Whether HEAD holds one of PATHS.
    fn has_workflows(&self, paths: &[&str]) -> bool {
        let args: Vec<&str> = ["ls-tree", "-d", "--name-only", "HEAD"]
            .iter()
            .chain(paths)
            .copied()
            .collect();
        git(&args).is_ok_and(|out| !out.is_empty())
    }

    /// Push HEAD to the PR's head branch; a refusal shows the end of git's output and stops the landing.
    fn push_head(&self) -> Gate {
        let to = format!("HEAD:refs/heads/{}", self.c.head_ref);
        let (rc, out, err) = run(Command::new("git").args(["push", "-q", &self.c.remote, &to]));
        if rc == 0 {
            return Ok(());
        }
        let text = format!("{out}{err}");
        let lines: Vec<&str> = text.trim_end_matches('\n').lines().collect();
        eprintln!("agent-land: git push output (last {PUSH_SHOW} lines):");
        for l in &lines[lines.len().saturating_sub(PUSH_SHOW)..] {
            eprintln!("  {l}");
        }
        // gate: none
        fail("push", push_why(&text))
    }

    /// Count one lost connection and wait a poll, or stop at checks once the tries are spent. TEXT is the read's
    /// output; only its last line is ever classified, since a check's name may hold any word.
    fn net_retry(&mut self, text: &str) -> Gate {
        self.net += 1;
        let (n, max) = (self.net, self.k.net_tries);
        if n > max {
            // gate: none
            return fail(
                "checks",
                format!(
                    "lost the connection to the API {n} times: {}",
                    lastline(text)
                ),
            );
        }
        println!("checks: lost the connection to the API ({n} of {max} retries), reading again");
        self.nap(self.k.poll);
        Ok(())
    }

    /// On a base with a merge queue, wait while the base is red on tests this PR does not fix.
    fn red_main_wait(&mut self) -> Gate {
        if !self.queue_base() {
            return Ok(());
        }
        let files = format!("{}/red-main-files", self.c.scratch);
        let deadline = self.secs() + self.k.red_main_wait;
        let (mut again, mut left) = (false, self.k.red_main_wait);
        loop {
            match gate::redmain::gate(&self.c, again, left, self.k.queue_poll, &files) {
                Err(Stop::Exit(gate::redmain::WAIT)) => {}
                done => return done,
            }
            again = true;
            self.wait_handoff("checks")?;
            // The ledger has no event: hub-cases ingest rewrites it on a timer.
            self.nap(self.k.queue_poll);
            left = deadline.saturating_sub(self.secs());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The read of the PR's body (read_body).
    pub const BODY: &str = "pr-view";

    /// The cause of a refusal; it panics on any other end.
    pub fn refused<T>(end: Result<T, Stop>) -> String {
        match end {
            Err(Stop::Die(why)) => why,
            Err(other) => panic!("not a refusal: {other:?}"),
            Ok(_) => panic!("not refused"),
        }
    }

    /// The step and cause of a failed step; it panics on any other end.
    pub fn failed<T: std::fmt::Debug>(end: Result<T, Stop>) -> (&'static str, String) {
        match end {
            Err(Stop::Fail(step, why)) => (step, why),
            other => panic!("not a failed step: {other:?}"),
        }
    }

    /// The pr-merge store op: the enqueue (or the direct merge) and the queue's wait.
    pub const PR_MERGE: &str = "agent-land-store pr-merge";
    /// The queue's hand-off verb.
    pub const HANDOFF: &str = "agent-queue handoff";
    /// The read of the checkout's top, where a hand-off note looks for the repo's own landing wrapper.
    pub const TOP: &str = "git rev-parse --show-toplevel";
    /// agent-queue's answer to a hand-off of item ship awaiting o/r#42.
    pub const HANDED: &str = "ship: handed off (1 of 2) to wait on o/r#42 in review\n";
    /// agent-queue's refusal of a third hand-off of item ship.
    pub const REFUSED: &str =
        "agent-queue: ship has handed off 2 times (AGENT_HANDOFF_MAX 2): finish it in this session\n";
    /// A Forgejo head's checks read, as agent-core's statuses reading prints them.
    pub const FJ_CHECKS: &str = "pr-head-checks";
    /// The read of the head's workflow directories (has_workflows): only a head with one waits for a first run or an
    /// outage.
    pub const TREE: &str = "git ls-tree";

    /// A landing of PR 42 before its first step.
    pub fn landing() -> Land {
        let a = args::Args {
            pr: "42".into(),
            ..args::Args::default()
        };
        let c = Ctx {
            pr: a.pr.clone(),
            remote: "origin".into(),
            base: "main".into(),
            ..Ctx::default()
        };
        Land::of(c, Knobs::new(), &a, vec![a.pr.clone()])
    }

    /// The head a scripted landing's checkout reads (`git rev-parse HEAD`).
    pub const HEAD: &str = "0123456789abcdef";

    /// A landing of PR 42 for a test whose calls answer from S: the checkout's HEAD is [`HEAD`], no red lost its runner
    /// (`ci-lost-runner` prints nothing), the base's policy is
    /// POLICY (`branch-policy`'s `KEY VALUE` lines), the item's session never hands it off, and a land with no check
    /// reported waits for no first run, as the bats setup had it.
    pub fn scripted(s: &fleet_base::test_util::calls::Script, policy: &str) -> Land {
        s.ok("git rev-parse HEAD", HEAD).ok("ci-lost-runner", "");
        let mut l = landing();
        l.k.handoff_after = 0;
        l.k.first_run_tries = 0;
        l.policy = Some(base::policy_of(policy));
        l
    }

    /// The SHA a scripted landing's checkout reads for HEAD (`Land::here`).
    pub const CHECKOUT: &str = "0123456789abcdef0123456789abcdef01234567";

    /// A held script for a scripted landing whose checkout's HEAD reads CHECKOUT; the test scripts every other call.
    pub fn checkout() -> fleet_base::test_util::calls::Script {
        let s = fleet_base::test_util::calls::Script::new();
        s.ok("git rev-parse HEAD", CHECKOUT);
        s
    }

    /// A watch that ends green on a head with no check listed and no open run.
    pub fn green(s: &fleet_base::test_util::calls::Script) {
        s.ok(checks::flow::WATCH, "")
            .ok(checks::flow::LISTED, "[]")
            .ok(checks::flow::HEAD_RUNS, "[]");
    }
}
