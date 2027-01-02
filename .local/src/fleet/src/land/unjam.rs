//! `agent-land unjam`: what holds a GitHub merge queue, and the human's forced merge past it.
//!
//! With no PR it only reads: the queue, what its front build waits on, whether the bypass is on. With PRs it reads
//! each one too, then, after one yes, it opens the ruleset's bypass, takes each PR out of the queue, squash merges it at
//! the head it showed, and closes the bypass however the run ends. The yes is the y/N at the human's own terminal, or,
//! for an agent naming one PR, the human's approve on that PR's force ask at its head (yes.rs). The procedure around
//! it: docs/operations/merge-queue.md.

use std::io::Write;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

use agent_core::fmt;

use super::cli::NO_ANSWER;
use super::gate::split::first_item;
use super::plumb::lastline;
use super::pr::{gh, gh_required, gh_text, pause, Pr};
use super::queue::{entry, mutate, MERGE_WAIT_S};
use crate::judge;
use crate::pr_ci::{Checks, Settings};
use crate::store::caller::Caller;
use fleet_base::call::strs;
use fleet_base::json::{self, Value};
use fleet_base::signals::{self, SIGHUP, SIGINT, SIGTERM};
use fleet_base::{clock, EX_USAGE};

const USAGE: &str = "agent-land unjam [<pr>...] [--anyway <pr>]... [--repo <owner>/<repo>]\nagent-land unjam --close [--repo <owner>/<repo>]";

/// The bypass on the queue's ruleset, on and off: every repository admin, which is the human's login, and only to merge
/// a pull request, so while it is on nobody pushes straight to the base.
const ON: &str = r#"{"bypass_actors":[{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"pull_request"}]}"#;
const OFF: &str = r#"{"bypass_actors":[]}"#;
const ADMIN_ROLE: f64 = 5.0; // mechanism: GitHub's id of the repository admin role, the actor in ON
/// The most commits GitHub lists for a PR; a longer list is cut, so it does not say what the head merged in.
/// What tests every PR: a red change here is never merged past its check.
const CI_PATHS: [&str; 3] = [".github/workflows/", ".github/actions/", "tests/"]; // mechanism: the repo layout
/// The workflow whose run by hand is the full suite: a PR's own run of it tests a small fixed set.
const SUITE: &str = "tests.yml"; // mechanism: the repo layout
const LISTED_FILES: usize = 3000; // mechanism: GitHub's cap on pulls/<n>/files
const LISTED_COMMITS: usize = 250; // mechanism: GitHub's cap on pulls/<n>/commits
const LISTED_MOVES: usize = 100; // mechanism: GitHub's cap on activity?per_page
const LISTED_COMPARED: usize = 300; // mechanism: GitHub's cap on compare's files

/// GitHub answers 405 while it works a PR's mergeable state out again after another merge, and sends no event when it
/// is done, so a merge is tried again, MERGE_WAIT_S apart.
const MERGE_TRIES: u32 = 6; // mechanism: covers the half minute GitHub takes to work the state out
/// A second Ctrl-C kills the gh that closes the bypass, so the close is tried again.
const CLOSE_TRIES: u32 = 5; // mechanism: outlasts a few key presses, then says the bypass is on
const CLOSE_WAIT_S: u64 = 2; // mechanism: the pace of that retry
/// The exit of a run a signal stopped, as a shell reports it.
const BY_SIGNAL: i32 = 128; // mechanism: the shell's exit contract
/// The job names one line shows.
const NAMES: usize = 4; // mechanism: the width of one line
/// A queue that merged a PR, or took its front one, this recently is not stuck. ci.md "Budgets" calls a gate past about an hour a CI bug.
const MOVING_SECS: i64 = 3600; // mechanism: the words of one line, nothing is refused by it

const PLACE_QUERY: &str = "query($o: String!, $r: String!) { repository(owner: $o, name: $r) {
  defaultBranchRef { name target { ... on Commit { history(first: 20) { nodes { associatedPullRequests(first: 1) { nodes { number mergedAt timelineItems(last: 1, itemTypes: [REMOVED_FROM_MERGE_QUEUE_EVENT]) { nodes { ... on RemovedFromMergeQueueEvent { reason } } } } } } } } } }
  mergeQueue { url entries(first: 1) { totalCount nodes { enqueuedAt headCommit { oid } pullRequest { number title } } } }
  rulesets(first: 50) { nodes { databaseId enforcement rules(first: 1, type: MERGE_QUEUE) { totalCount } bypassActors(first: 20) { totalCount nodes { repositoryRoleDatabaseId repositoryRoleName actor { __typename } } } } } } }";

const PR_FIELDS: &str =
    "number,title,body,state,isDraft,mergeable,headRefOid,baseRefName,statusCheckRollup";

/// One line on stdout. A terminal that is gone is no error: the bypass still has to close.
fn out(line: impl AsRef<str>) {
    #[cfg(test)]
    if fleet_base::test_util::calls::said(line.as_ref()) {
        return;
    }
    let _ = writeln!(std::io::stdout(), "{}", line.as_ref());
}

fn err(line: impl AsRef<str>) {
    #[cfg(test)]
    if fleet_base::test_util::calls::said(&format!("agent-land: {}", line.as_ref())) {
        return;
    }
    let _ = writeln!(std::io::stderr(), "agent-land: {}", line.as_ref());
}

#[derive(Debug, Default, PartialEq)]
struct Args {
    prs: Vec<String>,
    anyway: Vec<String>,
    repo: String,
    close: bool,
}

impl Args {
    fn read(argv: &[String]) -> Result<Args, String> {
        let mut a = Args::default();
        let mut it = argv.iter();
        while let Some(w) = it.next() {
            let mut value = || it.next().ok_or(format!("{w} needs a value"));
            match w.as_str() {
                "--close" => a.close = true,
                "--repo" => a.repo = value()?.clone(),
                "--anyway" => {
                    let n = number(value()?)?;
                    a.anyway.push(n.clone());
                    a.add(n);
                }
                w => a.add(number(w)?),
            }
        }
        if a.close && !a.prs.is_empty() {
            return Err("--close takes no PR".into());
        }
        Ok(a)
    }

    fn add(&mut self, n: String) {
        if !self.prs.contains(&n) {
            self.prs.push(n);
        }
    }
}

/// `123` or `#123`.
fn number(w: &str) -> Result<String, String> {
    let n = w.strip_prefix('#').unwrap_or(w);
    if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{w} is no PR number"));
    }
    Ok(n.into())
}

/// The repo, its queue and the ruleset that holds the queue, as one read gave them.
#[derive(Debug, Default)]
struct Place {
    repo: String,
    base: String,
    ruleset: String,
    /// Who may bypass the ruleset, None when the read did not say.
    bypass: Option<u64>,
    /// Those of them this command did not add.
    others: Vec<String>,
    /// The checks the base requires, read when PRs are named.
    required: Vec<String>,
    url: String,
    queued: u64,
    front: Value,
    last: Value,
    /// The newest of the last merges the queue itself made, Null for none: a forced one says nothing about the queue.
    through: Value,
}

impl Place {
    fn pr(&self, n: &str) -> Pr {
        Pr {
            n: n.into(),
            repo: self.repo.clone(),
            fj: String::new(),
            pr_ref: format!("{}#{n}", self.repo),
        }
    }

    fn load(repo: &str) -> Result<Place, String> {
        let mut at = Place {
            repo: repo.into(),
            ..Place::default()
        };
        if repo.is_empty() {
            let a = strs(&[
                "repo",
                "view",
                "--json",
                "nameWithOwner",
                "-q",
                ".nameWithOwner",
            ]);
            at.repo = gh_text(&a, &at.pr("0")).map_err(|e| {
                format!("this checkout names no GitHub repo ({e}): pass --repo <owner>/<repo>")
            })?;
        }
        let (o, r) = at
            .repo
            .split_once('/')
            .ok_or(format!("{} is no <owner>/<repo>", at.repo))?;
        let a = strs(&[
            "api",
            "graphql",
            "-f",
            &format!("o={o}"),
            "-f",
            &format!("r={r}"),
            "-f",
            &format!("query={PLACE_QUERY}"),
        ]);
        let ans = gh_text(&a, &at.pr("0")).map_err(|e| format!("{}'s queue: {e}", at.repo))?;
        at.read(&ans)?;
        Ok(at)
    }

    fn read(&mut self, ans: &str) -> Result<(), String> {
        let v = json::parse(ans).unwrap_or(Value::Null);
        let v = v.at("data").at("repository");
        let base = v.at("defaultBranchRef");
        self.base = base.at("name").as_str().unwrap_or_default().into();
        let rule = v.at("rulesets").at("nodes").items().iter().find(|r| {
            r.at("enforcement").as_str() == Some("ACTIVE") && total(r.at("rules")) > Some(0)
        });
        let (Some(rule), queue, true) = (rule, v.at("mergeQueue"), v.at("mergeQueue").truthy())
        else {
            return Err(format!("{} has no merge queue to unjam", self.repo));
        };
        self.ruleset = rule.at("databaseId").text();
        self.bypass = total(rule.at("bypassActors"));
        let actors = rule.at("bypassActors").at("nodes").items().iter();
        self.others = actors.filter_map(stranger).collect();
        self.url = queue.at("url").as_str().unwrap_or_default().into();
        let entries = queue.at("entries");
        self.queued = total(entries).ok_or("the queue's length was not in GitHub's answer")?;
        self.front = first(entries).clone();
        let commits = base.at("target").at("history").at("nodes").items();
        let mut merges = commits
            .iter()
            .map(|c| first(c.at("associatedPullRequests")));
        self.last = merges.clone().next().unwrap_or(&Value::Null).clone();
        let through =
            merges.find(|m| first(m.at("timelineItems")).at("reason").as_str() == Some("merged"));
        self.through = through.unwrap_or(&Value::Null).clone();
        Ok(())
    }

    /// Read the checks the base requires. The bypass lifts GitHub's own hold on them, so this run must hold them itself.
    fn read_required(&mut self) -> Result<(), String> {
        let path = format!("repos/{}/rules/branches/{}", self.repo, self.base);
        let why = |e: String| format!("the checks {} requires were not read: {e}", self.base);
        let ans = gh_text(&strs(&["api", &path]), &self.pr("0")).map_err(why)?;
        let names = gh_required(&ans).ok_or_else(|| why("the answer is no list of rules".into()));
        self.required = names?;
        Ok(())
    }

    /// Err unless the bypass is off: a run closes it by emptying the list, which must hold only what the run added.
    fn unopened(&self) -> Result<(), String> {
        if !self.open()? {
            return Ok(());
        }
        Err(format!(
            "the bypass is already on: another forced merge is running, or one was killed. When none is running, turn it off first with: {}",
            self.cmd("--close")
        ))
    }

    /// The bypass now.
    fn open(&self) -> Result<bool, String> {
        match Place::load(&self.repo)?.bypass {
            Some(n) => Ok(n > 0),
            None => Err("GitHub did not say who may bypass the ruleset".into()),
        }
    }

    fn put(&self, body: &str) -> Result<(), String> {
        let path = format!("repos/{}/rulesets/{}", self.repo, self.ruleset);
        let a = strs(&["api", "-X", "PUT", &path, "--input", "-"]);
        gh(&a, Some(body.as_bytes()), &self.pr("0"))
            .map(|_| ())
            .map_err(|f| lastline(f.text().trim_end()).to_string())
    }

    /// Turn the bypass off and read it back; Err says why it may still be on.
    fn close(&self) -> Result<(), String> {
        let mut why = String::new();
        for n in 0..CLOSE_TRIES {
            if n > 0 {
                pause(CLOSE_WAIT_S);
            }
            let put = self.put(OFF);
            match self.open() {
                Ok(false) => return Ok(()),
                Ok(true) => why = put.err().unwrap_or("it still reads on".into()),
                Err(e) => why = e,
            }
        }
        Err(why)
    }

    /// The command that does it by hand for this repo.
    fn cmd(&self, words: &str) -> String {
        format!("kblab land unjam {words} --repo {}", self.repo)
    }
}

/// The name of a bypass actor this command did not add, None for the one it adds.
fn stranger(actor: &Value) -> Option<String> {
    let role = actor.at("repositoryRoleName").as_str();
    let ours = actor.at("repositoryRoleDatabaseId").as_f64() == Some(ADMIN_ROLE);
    let kind = actor.at("actor").at("__typename").as_str();
    (!ours).then(|| role.or(kind).unwrap_or("one GitHub did not name").into())
}

/// A connection's `totalCount`.
fn total(v: &Value) -> Option<u64> {
    v.at("totalCount").as_f64().map(|n| n as u64)
}

/// A connection's first node, Null for none.
fn first(v: &Value) -> &Value {
    v.at("nodes").items().first().unwrap_or(&Value::Null)
}

/// `18:05 (2h ago)` of an ISO time.
fn when(iso: &Value) -> String {
    match iso.as_str().and_then(clock::jq_epoch) {
        Some(t) => format!(
            "{} ({} ago)",
            clock::local_hm(t),
            fmt::age(clock::now_f64() as i64 - t)
        ),
        None => "at a time GitHub did not give".into(),
    }
}

/// The front build's jobs by what they wait on.
#[derive(Debug, Default, PartialEq)]
struct Jobs {
    waiting: Vec<String>,
    running: Vec<String>,
    failed: Vec<String>,
    passed: usize,
    url: String,
}

/// JOBS, the check runs of the front build, one JSON object a line.
fn jobs(lines: &str) -> Jobs {
    let mut j = Jobs::default();
    for v in json::values(lines) {
        let name = v.at("name").text();
        let url = v.at("details_url").as_str().unwrap_or_default();
        let run = url.split("/job/").next().unwrap_or_default();
        let conclusion = v.at("conclusion").as_str().unwrap_or_default();
        match v.at("status").as_str().unwrap_or_default() {
            "completed" if matches!(conclusion, "success" | "skipped" | "neutral") => j.passed += 1,
            "completed" => {
                j.failed.push(name);
                j.url = run.into();
            }
            "in_progress" => j.running.push(name),
            _ => j.waiting.push(name),
        }
        if j.url.is_empty() {
            j.url = run.into();
        }
    }
    j
}

fn named(names: &[String]) -> String {
    let more = names.len().saturating_sub(NAMES);
    let shown = names[..names.len() - more].join(", ");
    match more {
        0 => shown,
        n => format!("{shown} and {n} more"),
    }
}

impl Jobs {
    fn line(&self) -> String {
        let mut said = Vec::new();
        if !self.failed.is_empty() {
            said.push(format!(
                "{} failed ({})",
                self.failed.len(),
                named(&self.failed)
            ));
        }
        if !self.waiting.is_empty() {
            said.push(format!(
                "{} waiting for a machine ({})",
                self.waiting.len(),
                named(&self.waiting)
            ));
        }
        if !self.running.is_empty() {
            said.push(format!(
                "{} running ({})",
                self.running.len(),
                named(&self.running)
            ));
        }
        said.push(format!("{} passed", self.passed));
        format!("{}; {}", said.join(", "), self.url)
    }

    /// The same jobs as bare counts, those that passed first.
    fn counts(&self) -> String {
        let mut said = vec![format!("{} passed", self.passed)];
        for (jobs, what) in [
            (&self.running, "running"),
            (&self.waiting, "waiting"),
            (&self.failed, "failed"),
        ] {
            if !jobs.is_empty() {
                said.push(format!("{} {what}", jobs.len()));
            }
        }
        said.join(", ")
    }
}

/// The read-only report. It gives back the front build's jobs, or why there are none to show.
fn report(at: &Place) -> Result<Jobs, String> {
    let mut front = Err("no PR is in the queue".to_string());
    let last = match at.last.at("number").text() {
        n if n.is_empty() || n == "null" => "the newest commit came from no PR".to_string(),
        n => format!("last merge #{n} {}", when(at.last.at("mergedAt"))),
    };
    out(format!(
        "queue: {} waiting to merge into {} of {}, {last}",
        at.queued, at.base, at.repo
    ));
    if at.queued > 0 {
        let pr = at.front.at("pullRequest");
        out(format!(
            "front: #{} {}, queued {}",
            pr.at("number").text(),
            pr.at("title").text(),
            when(at.front.at("enqueuedAt"))
        ));
        front = build(at);
        out(format!(
            "build: {}",
            front.as_ref().map_or_else(String::clone, Jobs::line)
        ));
        out(format!("page: {}", at.url));
    }
    out(match at.bypass {
        Some(0) => "bypass: off".into(),
        Some(_) => format!(
            "bypass: ON, so any session can merge past the tests; the human turns it off with: {}",
            at.cmd("--close")
        ),
        None => "bypass: not read, GitHub did not say who may bypass the ruleset".to_string(),
    });
    front
}

/// What a forced merge costs: whether the queue is moving without it, the running work it throws away, and the test it
/// skips. A queue whose front PR came in lately is not stuck, however long ago it merged: it had nothing to merge.
fn price(at: &Place, front: &Result<Jobs, String>) -> String {
    let n = at.through.at("number").text();
    let merged = at.through.at("mergedAt");
    let queued = at.front.at("enqueuedAt");
    let epoch = |iso: &Value| iso.as_str().and_then(clock::jq_epoch);
    let lately =
        |iso: &Value| epoch(iso).is_some_and(|t| clock::now_f64() as i64 - t < MOVING_SECS);
    let moving = if at.queued == 0 {
        "The queue is empty.".to_string()
    } else if lately(merged) {
        format!("The queue is moving: it merged #{n} {}.", when(merged))
    } else if lately(queued) {
        format!(
            "The queue is not stuck: its front PR was queued {}.",
            when(queued)
        )
    } else if !at.through.truthy() {
        "None of the newest merges came through the queue.".to_string()
    } else if epoch(merged).is_none() {
        "When the queue last merged a PR was not read.".to_string()
    } else {
        format!("The queue has merged nothing since #{n} {}.", when(merged))
    };
    let lost = match front {
        _ if at.queued == 0 => "No build is in flight.".to_string(),
        Ok(j) => format!(
            "A forced merge restarts every build in flight; the front one has {}.",
            j.counts()
        ),
        Err(why) => format!("A forced merge restarts every build in flight; the front one: {why}."),
    };
    format!(
        "{moving} {lost} A forced merge skips the test against the latest {}: a bad one breaks {} for every PR behind it.",
        at.base, at.base
    )
}

/// What the front build waits on.
fn build(at: &Place) -> Result<Jobs, String> {
    let Some(oid) = at.front.at("headCommit").at("oid").as_str() else {
        return Err("GitHub has not made its test commit yet".into());
    };
    let path = format!("repos/{}/commits/{oid}/check-runs?per_page=100", at.repo);
    let a = strs(&[
        "api",
        "--paginate",
        &path,
        "--jq",
        ".check_runs[] | {name, status, conclusion, details_url}",
    ]);
    match gh_text(&a, &at.pr("0")) {
        Err(e) => Err(format!("not read: {e}")),
        Ok(s) if s.is_empty() => Err("no job has been created yet".into()),
        Ok(s) => Ok(jobs(&s)),
    }
}

/// A PR as one read gave it.
#[derive(Debug, Default, Clone)]
struct Facts {
    n: String,
    title: String,
    state: String,
    head: String,
    /// The queue item its body's first Item: line names, whose force ask holds an agent's yes.
    item: String,
    /// Why it cannot be merged, whatever the human says.
    never: Vec<String>,
    /// What `--anyway` lets past.
    lacks: Vec<String>,
    /// Its head has no review status at all.
    unruled: bool,
    /// Its head's review status is a success.
    reviewed: bool,
    /// What makes it critical work, read at the first look.
    critical: Option<String>,
    /// The checks the base requires that have not passed on its head.
    unpassed: Vec<String>,
    /// The first file its head changes that tests every PR, read at the first look.
    ci: Option<String>,
    /// When its head was committed, read at the first look: its checks built the base as it stood at the push that
    /// started them, which is no earlier. A start time is no such bound, since a re-run builds the merge ref it was
    /// first given.
    began: Option<String>,
    /// The files its head changes, one a line, read at the first look.
    files: String,
}

impl Facts {
    fn load(at: &Place, n: &str) -> Result<Facts, String> {
        let pr = at.pr(n);
        let a = super::pr::pr_args(&pr, "view", &["--json", PR_FIELDS]);
        let ans = gh_text(&a, &pr)?;
        Facts::read(n, at, &ans, &Settings::from_env())
    }

    /// The first look at a PR: its state, and what only the head decides, so a re-read of the same head skips it.
    fn first_look(at: &Place, n: &str) -> Result<Facts, String> {
        let mut f = Facts::load(at, n)?;
        let pr = at.pr(n);
        // A landing queues a PR only once its review step passed, so a queued one needs no status.
        if f.unruled && !entry(&pr)?.queued {
            f.lacks.push("it has no review status and is not in the queue, so no landing has settled whether it needs a review".into());
        }
        let path = format!("repos/{}/pulls/{n}/commits?per_page=100", at.repo);
        let each = ".[] | {sha, parents: [.parents[].sha], date: .commit.committer.date}";
        let ans = gh_text(&strs(&["api", "--paginate", &path, "--jq", each]), &pr)?;
        f.never.extend(unsquashable(&f.head, &ans, &at.base));
        f.began = committed(&f.head, &ans);
        let path = format!("repos/{}/pulls/{n}/files?per_page=100", at.repo);
        let each = ".[] | .filename, (.previous_filename // empty)";
        f.files = gh_text(&strs(&["api", "--paginate", &path, "--jq", each]), &pr)?;
        f.hold_critical(critical(n, &f.files));
        f.read_ci(at, &pr, changes_ci(&f.files))?;
        f.read_base(at, &pr)?;
        Ok(f)
    }

    /// Name critical work whose review has not passed, so the human's yes is given knowing it: #7544 was forced with only
    /// "no review status" shown. The review can change on the same head, so the re-read before the merge asks this again.
    fn hold_critical(&mut self, critical: Option<String>) {
        self.critical = critical;
        if let (Some(why), false) = (&self.critical, self.reviewed) {
            self.lacks.push(format!("it is critical work ({why}) and its second-agent review has not passed: kblab land merge {} queues one", self.n));
        }
    }

    /// Keep what the head changes in CI and what its runs of the suite say. A check can be re-run on the same head, so
    /// the re-read before the merge asks this again.
    fn read_ci(&mut self, at: &Place, pr: &Pr, ci: Option<String>) -> Result<(), String> {
        let suite = suite_runs(at, pr, &self.head)?;
        self.hold_ci(&at.repo, ci, suite);
        Ok(())
    }

    /// Hold a PR when a commit the base took after its head was committed changes a file it changes too: the two merge clean
    /// and were never built together. #7645's checks ran at 11:47, #7589 changed planfile.rs at 12:15, and the forced
    /// merge at 12:43 left main unable to compile for 28 minutes (ar-13043). The base's moves come from the activity
    /// API, by when they landed: a queued commit carries the time the queue built it, not when it reached the base.
    /// Each forced merge moves the base, so the re-read before the merge asks this again.
    fn read_base(&mut self, at: &Place, pr: &Pr) -> Result<(), String> {
        let Some(began) = self.began.as_deref() else {
            return Ok(());
        };
        let path = format!(
            "repos/{}/activity?ref=refs/heads/{}&per_page={LISTED_MOVES}",
            at.repo, at.base
        );
        let each = ".[] | {timestamp, before, after}";
        let ans = gh_text(&strs(&["api", &path, "--jq", each]), pr)?;
        let moves = json::values(&ans);
        let since: Vec<&Value> = moves
            .iter()
            .take_while(|m| m.at("timestamp").as_str().is_some_and(|t| t > began))
            .collect();
        let (Some(newest), Some(oldest)) = (since.first(), since.last()) else {
            return Ok(());
        };
        let rebuild = format!("merge {} into its branch so its checks build both", at.base);
        if since.len() >= LISTED_MOVES {
            self.lacks.push(format!(
                "{} moved more than {LISTED_MOVES} times since its head was committed at {began}: {rebuild}",
                at.base
            ));
            return Ok(());
        }
        let sha = |m: &Value, k: &str| m.at(k).as_str().unwrap_or_default().to_string();
        let (from, to) = (sha(oldest, "before"), sha(newest, "after"));
        let path = format!("repos/{}/compare/{from}...{to}", at.repo);
        let each = ".files[] | .filename, (.previous_filename // empty)";
        let theirs = gh_text(&strs(&["api", &path, "--jq", each]), pr)?;
        let shared = theirs.lines().find(|f| self.files.lines().any(|g| g == *f));
        let what = match shared {
            Some(f) => format!("{f}, which it changes too"),
            None if theirs.lines().count() >= LISTED_COMPARED => {
                "more files than GitHub compares".into()
            }
            None => return Ok(()),
        };
        self.lacks.push(format!(
            "{} changed {what}, after its head was committed at {began} ({}..{}): {rebuild}",
            at.base,
            &from[..from.len().min(8)],
            &to[..to.len().min(8)]
        ));
        Ok(())
    }

    /// Hold every PR whose head has no green full run until --anyway, since the merge skips the queue's full test
    /// (#7656), and stop one that changes CI while its required check has not passed. A run by hand reports under the
    /// same check names, skips the secret scan and can fail where the PR's own passed, so the PR's own run answers for
    /// the checks it reports, and one by hand only for the full suite.
    fn hold_ci(&mut self, repo: &str, ci: Option<String>, suite: Option<Suite>) {
        self.ci = ci;
        let (mut own, mut full) = (true, true);
        if let Some(s) = suite {
            self.unpassed.retain(|r| !s.gates.contains(r));
            own = s.own.unwrap_or(!s.full);
            full = s.full;
        }
        if let Some(what) = &self.ci {
            if !own {
                self.never.push(format!("it changes CI ({what}) and its own run of {SUITE} has not passed, whatever a run by hand says, so land it green or revert what broke CI"));
            } else if !self.unpassed.is_empty() {
                self.never.push(format!("it changes CI ({what}) and its required check has not passed, so land it green or revert what broke CI"));
            }
        }
        if !full {
            self.lacks.push(format!("no full run passed on its head, only the smaller set a PR runs: gh workflow run {SUITE} -R {repo} --ref <its branch>, and again once that is green"));
        }
    }

    fn read(n: &str, at: &Place, ans: &str, set: &Settings) -> Result<Facts, String> {
        let base = &at.base;
        let v = json::parse(ans).ok_or("its answer is no JSON")?;
        let text = |k: &str| v.at(k).as_str().unwrap_or_default().to_string();
        let mut f = Facts {
            n: n.into(),
            title: text("title"),
            state: text("state"),
            head: text("headRefOid"),
            item: first_item(&v),
            ..Facts::default()
        };
        if f.head.is_empty() {
            return Err("its answer names no head commit".into());
        }
        if f.state != "OPEN" {
            f.never.push(format!("it is {}", f.state.to_lowercase()));
        }
        if v.at("isDraft").truthy() {
            f.never.push("it is a draft".into());
        }
        if text("mergeable") == "CONFLICTING" {
            f.never.push(format!("it conflicts with {base}"));
        }
        if text("baseRefName") != *base {
            f.never
                .push(format!("it merges into {}", text("baseRefName")));
        }
        let unpassed = at.required.iter().filter(|r| !passed(&v, r));
        f.unpassed = unpassed.cloned().collect();
        match Checks::read(&v, set)?.ci() {
            "PASS" => {
                if let Some(r) = f.unpassed.first() {
                    f.lacks.push(format!("required check {r} has not passed"));
                }
            }
            "FAIL" => f.lacks.push("its checks are red".into()),
            "PENDING" => f.lacks.push("its checks have not finished".into()),
            _ => f.lacks.push("it has no checks".into()),
        }
        match review(&v, set) {
            Some(s) if s == "SUCCESS" => f.reviewed = true,
            Some(s) => f.lacks.push(format!("its review is {}", s.to_lowercase())),
            None => f.unruled = true,
        }
        Ok(f)
    }

    /// Why the run leaves it alone, None when it may be merged.
    fn stop(&self, anyway: bool) -> Option<String> {
        if !self.never.is_empty() {
            return Some(self.never.join(", "));
        }
        (!anyway && !self.lacks.is_empty()).then(|| self.lacks.join(", "))
    }

    fn line(&self, anyway: bool) -> String {
        self.line_by(anyway, "--anyway")
    }

    /// The line, naming BY as what lets a PR that lacks something past.
    fn line_by(&self, anyway: bool, by: &str) -> String {
        let n = &self.n;
        let verdict = match self.stop(anyway) {
            Some(why) if self.never.is_empty() => {
                format!("skipped, {why} (to merge it all the same: --anyway {n})")
            }
            Some(why) => format!("skipped, {why}"),
            None if self.lacks.is_empty() => "ready".into(),
            None => format!("ready by {by}, though {}", self.lacks.join(", ")),
        };
        format!("#{n} {}: {verdict}", self.title)
    }
}

/// When HEAD was committed, from the PR's own commits (one JSON object a line); None when they do not list it.
fn committed(head: &str, commits: &str) -> Option<String> {
    let rows = json::values(commits);
    let row = rows.iter().find(|c| c.at("sha").as_str() == Some(head))?;
    row.at("date").as_str().map(String::from)
}

/// Whether the head has a passed check NAME. A skipped one is no pass: GitHub takes it, but it tested nothing.
fn passed(pr: &Value, name: &str) -> bool {
    pr.at("statusCheckRollup").items().iter().any(|c| {
        c.or("name", c.at("context")).as_str() == Some(name)
            && c.or("conclusion", c.at("state")).as_str() == Some("SUCCESS")
    })
}

/// HEAD's runs of the suite.
struct Suite {
    /// Whether the newest run the PR itself started passed. With none, the PR's checks speak, unless the only run is one
    /// by hand: then they are that run's, and the head has not passed its own.
    own: Option<bool>,
    /// The required checks that run reports.
    gates: Vec<String>,
    /// Whether a run by hand, which is a full one, passed.
    full: bool,
}

/// None in a repo with no such workflow. The PR's own run is judged by the required checks among its jobs: the run also
/// goes red for a job no required check needs. While it has reported none of them, by its own conclusion.
fn suite_runs(at: &Place, pr: &Pr, head: &str) -> Result<Option<Suite>, String> {
    let runs = format!("repos/{}/actions", at.repo);
    let path = format!("{runs}/workflows/{SUITE}/runs?head_sha={head}&per_page=100");
    let each = "[.workflow_runs[] | {id: (.id | tostring), event, conclusion}]";
    let ans = match gh_text(&strs(&["api", &path, "--jq", each]), pr) {
        Err(e) if e.contains("HTTP 404") => return Ok(None),
        r => r?,
    };
    let v = json::parse(&ans).ok_or("its runs of the suite could not be read")?;
    let ok = |r: &Value| r.at("conclusion").as_str() == Some("success");
    let is = |r: &Value, event: &str| r.at("event").as_str() == Some(event);
    let mut suite = Suite {
        own: None,
        gates: vec![],
        full: v
            .items()
            .iter()
            .any(|r| is(r, "workflow_dispatch") && ok(r)),
    };
    let Some(own) = v.items().iter().find(|r| is(r, "pull_request")) else {
        return Ok(Some(suite));
    };
    let id = own
        .at("id")
        .as_str()
        .ok_or("a run of the suite has no id")?;
    let path = format!("{runs}/runs/{id}/jobs?per_page=100");
    let each = ".jobs[] | {name, conclusion}";
    let ans = gh_text(&strs(&["api", "--paginate", &path, "--jq", each]), pr)?;
    let mut passed = None;
    for job in json::values(&ans) {
        let name = job.at("name").as_str().unwrap_or_default();
        if at.required.iter().any(|r| r == name) {
            suite.gates.push(name.into());
            passed = Some(passed.unwrap_or(true) && ok(&job));
        }
    }
    suite.own = Some(passed.unwrap_or_else(|| ok(own)));
    Ok(Some(suite))
}

/// The first of FILES, one path a line, that tests every other PR. Merging one red stops the queue for all of them
/// (#7129, 2026-12-28), so its PR stays out until its required check passes, whatever the human says.
fn changes_ci(files: &str) -> Option<String> {
    let f = files
        .lines()
        .find(|f| CI_PATHS.iter().any(|p| f.starts_with(p)));
    if f.is_none() && files.lines().count() < LISTED_FILES {
        return None;
    }
    Some(f.unwrap_or("more files than GitHub lists").into())
}

/// What makes PR N critical work by the FILES it changes, one path a line: the rating the landing's validate gate holds
/// it to (gate/validate.rs), less the item's own asks, since no item is read here. None, said, when the policy cannot
/// be read: a stuck queue is not held on that.
fn critical(n: &str, files: &str) -> Option<String> {
    let bin = fleet_base::checkout::local().map(|d| d.join("bin").display().to_string());
    let policy = judge::policy(&bin.unwrap_or_default());
    let Some((level, why)) = judge::work_level(&policy, &agent_core::asks::root(), "", files)
    else {
        err(format!("the ask policy ({policy}) could not be read, so whether #{n} is critical work is unknown"));
        return None;
    };
    (level == "critical").then_some(why)
}

/// Why a squash would lose history, as the landing's merge-method step reads it (gate/tree.rs foreign): on the head's
/// first-parent line a merge whose first parent is on BASE and another is not. COMMITS are the PR's own commits, one
/// JSON object a line, so a parent that is not among them is on the base. A PR stacked on a landed one reads as such too
/// (the landing asks GitHub, `in_landed_pr`), so it stays out here and lands by the queue.
fn unsquashable(head: &str, commits: &str, base: &str) -> Option<String> {
    let rows = json::values(commits);
    let parents = |sha: &str| {
        let row = rows.iter().find(|c| c.at("sha").as_str() == Some(sha))?;
        let shas = row.at("parents").items().iter();
        Some(shas.filter_map(Value::as_str).collect::<Vec<_>>())
    };
    if rows.len() >= LISTED_COMMITS || parents(head).is_none() {
        return Some("GitHub's list of its commits does not show what it merged in".into());
    }
    let mut at = head;
    while let Some(up) = parents(at) {
        let first = up.first()?;
        if parents(first).is_none() && up[1..].iter().any(|p| parents(p).is_some()) {
            return Some(format!("it merges a history from outside {base}, which a squash would drop, so only its landing can merge it"));
        }
        at = rows
            .iter()
            .find_map(|c| c.at("sha").as_str().filter(|s| s == first))?;
    }
    None
}

/// The state of the head's review status.
fn review(pr: &Value, set: &Settings) -> Option<String> {
    let ours = |c: &&Value| {
        c.at("context")
            .as_str()
            .is_some_and(|x| Some(x) == set.review.as_deref())
    };
    let found = pr.at("statusCheckRollup").items().iter().rfind(ours)?;
    Some(found.at("state").text())
}

/// One forced run: what it was asked to merge, and how far each got.
struct Force<'a> {
    at: &'a Place,
    anyway: &'a [String],
    /// Each PR's result, in the order they ended.
    done: Vec<(String, Result<(), String>)>,
    /// The PRs it took out of the queue.
    taken: Vec<String>,
}

impl Force<'_> {
    /// Open the bypass and merge each PR in order.
    fn run(&mut self, prs: &[Facts]) -> Result<(), String> {
        let put = self.at.put(ON);
        signals::stop_if_caught();
        put?;
        let open = self.at.open();
        signals::stop_if_caught();
        if !open? {
            return Err("it still reads off".into());
        }
        for f in prs {
            signals::stop_if_caught();
            let r = self.merge(f);
            signals::stop_if_caught();
            self.done.push((f.n.clone(), r));
        }
        Ok(())
    }

    fn merge(&mut self, shown: &Facts) -> Result<(), String> {
        let mut why = String::new();
        for n in 0..MERGE_TRIES {
            if n > 0 {
                pause(MERGE_WAIT_S);
            }
            let mut now = Facts::load(self.at, &shown.n)?;
            signals::stop_if_caught();
            if now.state == "MERGED" {
                return Ok(());
            }
            if now.head != shown.head {
                return Err("its head changed after it was shown".into());
            }
            let pr = self.at.pr(&shown.n);
            now.hold_critical(shown.critical.clone());
            now.read_ci(self.at, &pr, shown.ci.clone())?;
            now.files.clone_from(&shown.files);
            now.began.clone_from(&shown.began);
            now.read_base(self.at, &pr)?;
            if let Some(stop) = now.stop(self.anyway.contains(&shown.n)) {
                return Err(stop);
            }
            match self.once(shown) {
                Ok(()) => return Ok(()),
                Err((true, e)) => why = e,
                Err((false, e)) => return Err(e),
            }
            signals::stop_if_caught();
        }
        Err(why)
    }

    /// Out of the queue, then merged: GitHub refuses to merge a queued PR (405). Err says whether a later try may pass.
    fn once(&mut self, f: &Facts) -> Result<(), (bool, String)> {
        let pr = self.at.pr(&f.n);
        let last = |e: String| lastline(e.trim_end()).to_string();
        let e = entry(&pr).map_err(|e| (true, last(e)))?;
        if e.queued {
            mutate(&pr, &e.id, "dequeuePullRequest(input: {id: $id})")
                .map_err(|e| (true, last(e)))?;
            self.taken.push(f.n.clone());
        }
        signals::stop_if_caught();
        let path = format!("repos/{}/pulls/{}/merge", self.at.repo, f.n);
        let sha = format!("sha={}", f.head);
        let a = strs(&[
            "api",
            "-X",
            "PUT",
            &path,
            "-f",
            "merge_method=squash",
            "-f",
            &sha,
        ]);
        gh(&a, None, &pr).map(|_| ()).map_err(|f| {
            let text = f.text();
            (text.contains("HTTP 405"), last(text))
        })
    }

    /// One line for PR F; whether it merged. A PR a signal cut off is read again.
    fn result(&self, f: &Facts) -> bool {
        let r = match self.done.iter().find(|(n, _)| *n == f.n) {
            Some((_, r)) => r.clone(),
            None => match Facts::load(self.at, &f.n) {
                Ok(now) if now.state == "MERGED" => Ok(()),
                Ok(_) => Err("the run stopped first".into()),
                Err(e) => Err(format!("the run stopped, and its state was not read: {e}")),
            },
        };
        match &r {
            Ok(()) => out(format!("#{}: merged", f.n)),
            Err(why) if self.taken.contains(&f.n) => out(format!(
                "#{}: NOT merged, {why}; it is out of the queue now, so its session puts it back with: kblab land merge {}",
                f.n, f.n
            )),
            Err(why) => out(format!("#{}: NOT merged, {why}", f.n)),
        }
        r.is_ok()
    }
}

/// One y/N at the terminal; no answer is no, and keys typed while this loaded are no answer.
fn yes(question: &str) -> bool {
    #[cfg(test)]
    if let Some(r) = fleet_base::test_util::calls::answer("tty", &strs(&[question])) {
        return r.rc == 0 && matches!(r.out.trim(), "y" | "Y" | "yes");
    }
    fleet_base::tty::yes(question)
}

/// Turn the bypass off and say so; whether it is off.
fn shut(at: &Place) -> bool {
    match at.close() {
        Ok(()) => {
            out("bypass: off");
            true
        }
        Err(why) => {
            err(format!("THE BYPASS MAY STILL BE ON ({why}): any session can merge past the tests until you run: {}", at.cmd("--close")));
            false
        }
    }
}

/// Whether this run takes the process's signals: not under a test's held script, whose process runs every other test
/// too, so a handler set there would swallow the TERM that ends a hung run and `ending` would outlive the test.
fn owns_signals() -> bool {
    #[cfg(test)]
    if fleet_base::test_util::calls::held() {
        return false;
    }
    true
}

/// Merge PRS past the queue. The bypass closes however this ends, a signal or a panic included.
fn force(at: &Place, anyway: &[String], prs: &[Facts]) -> i32 {
    let mut f = Force {
        at,
        anyway,
        done: Vec::new(),
        taken: Vec::new(),
    };
    let own = owns_signals();
    if own {
        signals::catch(&[SIGHUP, SIGINT, SIGTERM]);
    }
    let ended = catch_unwind(AssertUnwindSafe(|| f.run(prs)));
    let signal = signals::caught();
    if own {
        signals::ending();
    }
    let shut = shut(at);
    let mut all = true;
    match ended {
        Ok(Err(why)) => {
            err(format!(
                "the bypass did not open, so nothing was merged: {why}"
            ));
            return NO_ANSWER;
        }
        Err(p) if !p.is::<i32>() => resume_unwind(p),
        _ => {}
    }
    for pr in prs {
        all &= f.result(pr);
    }
    match signal {
        Some(n) => BY_SIGNAL + n,
        None if all && shut => 0,
        None => NO_ANSWER,
    }
}

/// The reads of the named PRs, a line each, and those the run may merge.
fn named_prs(at: &Place, a: &Args) -> Vec<Facts> {
    let mut go = Vec::new();
    for n in &a.prs {
        let anyway = a.anyway.contains(n);
        match Facts::first_look(at, n) {
            Err(e) => out(format!("#{n}: skipped, not read: {e}")),
            Ok(f) => {
                out(f.line(anyway));
                if f.stop(anyway).is_none() {
                    go.push(f);
                }
            }
        }
    }
    go
}

/// The words that ask for A again.
fn again(a: &Args) -> String {
    if a.close {
        return "--close".into();
    }
    let word = |n: &String| {
        if a.anyway.contains(n) {
            format!("--anyway {n}")
        } else {
            n.clone()
        }
    };
    a.prs.iter().map(word).collect::<Vec<_>>().join(" ")
}

/// The human's own terminal: no agent anywhere above the caller, the human's own Claude session included.
fn at_terminal(c: &Caller) -> bool {
    c.human() && !c.in_session()
}

/// An agent's run: one PR, merged on the human's yes on its force ask at its head, which also lets past what it lacks.
/// The price goes into that ask too, where the human decides. A batch and the bypass list stay the human's own terminal's.
fn agent(a: &Args, mut at: Place, front: &Result<Jobs, String>) -> Result<i32, String> {
    if a.close {
        return Err(format!("an agent never empties the bypass list: a forced run closes its own bypass, and a list left on is the human's to clear from their own terminal: {}", at.cmd("--close")));
    }
    at.read_required()?;
    let cost = price(&at, front);
    let [n] = &a.prs[..] else {
        named_prs(&at, a);
        out(&cost);
        return Err(format!("an agent forces one PR a run, on the human's yes on its force ask; a batch is the human's, from their own terminal: {}", at.cmd(&again(a))));
    };
    let f = Facts::first_look(&at, n).map_err(|e| format!("#{n}: not read: {e}"))?;
    out(f.line_by(true, "the human's yes"));
    if f.stop(true).is_some() {
        return Err("none of these can be merged".into());
    }
    out(&cost);
    let id = yes::human_yes(&f, &at.repo, &cost)?;
    at.unopened()?;
    out(format!(
        "#{n}: merging past the queue on the human's yes (ask {id})"
    ));
    let rc = force(&at, std::slice::from_ref(n), &[f]);
    Ok(rc)
}

fn act(a: &Args) -> Result<i32, String> {
    let mut at = Place::load(&a.repo)?;
    let front = report(&at);
    if a.prs.is_empty() && !a.close {
        return Ok(0);
    }
    if !at_terminal(&Caller::load()) {
        return agent(a, at, &front);
    }
    if !a.prs.is_empty() {
        at.read_required()?;
    }
    let go = named_prs(&at, a);
    if go.is_empty() && !a.close {
        return Err("none of these can be merged".into());
    }
    if !a.close {
        out(price(&at, &front));
    }
    if a.close {
        let ask = format!(
            "The bypass list holds {}, which this command did not add. Empty the list?",
            named(&at.others)
        );
        if !at.others.is_empty() && !yes(&ask) {
            out("nothing was changed");
            return Ok(NO_ANSWER);
        }
        return Ok(if shut(&at) { 0 } else { NO_ANSWER });
    }
    at.unopened()?;
    let list = go.iter().map(|f| format!("#{}", f.n)).collect::<Vec<_>>();
    if !yes(&format!("Merge {} now?", list.join(", "))) {
        out("nothing was changed");
        return Ok(NO_ANSWER);
    }
    at.unopened()?;
    let rc = force(&at, &a.anyway, &go);
    Ok(if rc == 0 && go.len() < a.prs.len() {
        NO_ANSWER
    } else {
        rc
    })
}

/// `agent-land unjam <args>`.
pub(super) fn main(argv: &[String]) -> i32 {
    if argv.iter().any(|w| w == "-h" || w == "--help") {
        out(USAGE);
        return 0;
    }
    let a = match Args::read(argv) {
        Ok(a) => a,
        Err(why) => {
            err(format!("{why}\n{USAGE}"));
            return EX_USAGE;
        }
    };
    act(&a).unwrap_or_else(|why| {
        err(why);
        NO_ANSWER
    })
}

mod yes;

#[cfg(test)]
mod flow_tests;
#[cfg(test)]
mod tests {
    use super::*;

    fn args(w: &[&str]) -> Result<Args, String> {
        Args::read(&strs(w))
    }

    fn main() -> Place {
        Place {
            base: "main".into(),
            required: strs(&["gate"]),
            ..Place::default()
        }
    }

    fn set() -> Settings {
        Settings {
            review: Some("review".into()),
            ..Settings::default()
        }
    }

    fn facts(state: &str, check: &str, more: &str) -> Facts {
        let ans = format!(
            r#"{{"title":"t","state":"{state}","headRefOid":"h1","baseRefName":"main","mergeable":"MERGEABLE","statusCheckRollup":[{{"name":"gate","workflowName":"tests","status":"COMPLETED","conclusion":"{check}","detailsUrl":"https://x/actions/runs/1/job/2"}},{{"context":"review","state":"SUCCESS"}}]{more}}}"#
        );
        Facts::read("7", &main(), &ans, &set()).unwrap()
    }

    #[test]
    fn the_words_read_as_prs_once_each_and_anyway_names_its_own() {
        let a = args(&["#7", "8", "7", "--anyway", "9", "--repo", "o/r"]).unwrap();
        assert_eq!(a.prs, strs(&["7", "8", "9"]));
        assert_eq!((a.anyway.len(), a.repo.as_str()), (1, "o/r"));
        assert_eq!(again(&a), "7 8 --anyway 9");
        for bad in [&["x"][..], &["--anyway"], &["--force"], &["--close", "7"]] {
            assert!(args(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_ready_pr_goes_and_a_red_or_unreviewed_one_only_by_anyway() {
        assert_eq!(facts("OPEN", "SUCCESS", "").stop(false), None);
        let red = facts("OPEN", "FAILURE", "");
        assert_eq!(red.stop(false).as_deref(), Some("its checks are red"));
        assert_eq!(red.stop(true), None);
        let ans = r#"{"state":"OPEN","headRefOid":"h1","baseRefName":"main","mergeable":"UNKNOWN","statusCheckRollup":[]}"#;
        let bare = Facts::read("7", &main(), ans, &set()).unwrap();
        assert_eq!(bare.stop(false).as_deref(), Some("it has no checks"));
        assert!(bare.unruled);
        // green without the required check, and with it skipped
        for gate in [
            "",
            r#"{"name":"gate","workflowName":"tests","status":"COMPLETED","conclusion":"SKIPPED"},"#,
        ] {
            let ans = format!(
                r#"{{"state":"OPEN","headRefOid":"h1","baseRefName":"main","statusCheckRollup":[{gate}{{"name":"lint","workflowName":"tests","status":"COMPLETED","conclusion":"SUCCESS"}}]}}"#
            );
            let f = Facts::read("7", &main(), &ans, &set()).unwrap();
            assert_eq!(
                f.stop(false).as_deref(),
                Some("required check gate has not passed"),
                "{gate}"
            );
        }
    }

    #[test]
    fn a_ci_change_without_its_required_check_is_never_merged() {
        assert_eq!(facts("OPEN", "FAILURE", "").unpassed, ["gate"]);
        assert!(facts("OPEN", "SUCCESS", "").unpassed.is_empty());
        assert_eq!(changes_ci("docs/a.md\n.local/src/tests/a.rs\n"), None);
        for f in [
            ".github/workflows/tests.yml",
            ".github/actions/queue-bin/action.yml",
            "tests/unit/a.bats",
        ] {
            let ci = changes_ci(&format!("docs/a.md\n{f}\n"));
            assert_eq!(ci.as_deref(), Some(f));
        }
        assert!(
            changes_ci(&"a\n".repeat(LISTED_FILES)).is_some(),
            "a cut list"
        );
        let mut red = facts("OPEN", "FAILURE", "");
        red.hold_ci("o/r", None, None);
        assert_eq!(red.stop(true), None);
        red.hold_ci("o/r", Some("tests/a".into()), None);
        assert!(red.stop(true).unwrap().contains("tests/a"));
        let mut green = facts("OPEN", "SUCCESS", "");
        green.hold_ci("o/r", Some("tests/a".into()), None);
        assert_eq!(green.stop(false), None);
    }

    #[test]
    fn a_draft_a_closed_pr_and_another_base_stay_out_whatever_is_said() {
        for f in [
            facts("OPEN", "SUCCESS", r#","isDraft":true"#),
            facts("CLOSED", "SUCCESS", ""),
        ] {
            assert!(f.stop(true).is_some());
        }
        let ans =
            r#"{"state":"OPEN","headRefOid":"h1","baseRefName":"dev","mergeable":"CONFLICTING"}"#;
        let f = Facts::read("7", &main(), ans, &set()).unwrap();
        assert_eq!(
            f.stop(true).as_deref(),
            Some("it conflicts with main, it merges into dev")
        );
        assert!(Facts::read("7", &main(), "{}", &set()).is_err());
    }

    #[test]
    fn a_merge_of_outside_history_is_no_squash_and_a_merge_up_is() {
        let row = |s: &str, p: &str| format!(r#"{{"sha":"{s}","parents":[{p}]}}"#);
        let of = |rows: &[String]| unsquashable("h", &rows.join("\n"), "main").is_some();
        // base commits (b1, b2) are never among the PR's own
        assert!(!of(&[row("h", r#""b1""#)]));
        assert!(
            !of(&[row("a", r#""b1""#), row("h", r#""a","b2""#)]),
            "a merge-up"
        );
        assert!(
            !of(&[
                row("a", r#""b1""#),
                row("c", r#""a""#),
                row("h", r#""a","c""#)
            ]),
            "its own side branch"
        );
        let x = row("x", r#""b1""#);
        assert!(of(&[x.clone(), row("h", r#""b2","x""#)]), "a foreign head");
        assert!(
            of(&[x, row("m", r#""b2","x""#), row("h", r#""m""#)]),
            "under a later commit"
        );
        assert!(of(&[]), "an unread head");
        assert!(of(&vec![row("h", r#""b1""#); LISTED_COMMITS]), "a cut list");
    }

    #[test]
    fn only_the_admin_role_is_this_commands_own_bypass() {
        let who = |s: &str| stranger(&json::parse(s).unwrap());
        assert_eq!(
            who(r#"{"repositoryRoleDatabaseId":5,"repositoryRoleName":"admin"}"#),
            None
        );
        assert_eq!(
            who(r#"{"repositoryRoleDatabaseId":null,"actor":{"__typename":"App"}}"#).as_deref(),
            Some("App")
        );
    }

    /// A place whose newest merges were made AGO seconds back, each by the queue ("merged") or not, two PRs queued.
    fn merged(merges: &[(&str, i64)]) -> Place {
        let now = clock::now_f64() as i64;
        let rows = merges.iter().zip(5..).map(|((how, ago), n)| {
            let at = clock::utc_z(now - ago);
            format!(r#"{{"associatedPullRequests":{{"nodes":[{{"number":{n},"mergedAt":"{at}","timelineItems":{{"nodes":[{{"reason":"{how}"}}]}}}}]}}}}"#)
        });
        let rows = rows.collect::<Vec<_>>().join(",");
        let ans = format!(
            r#"{{"data":{{"repository":{{"defaultBranchRef":{{"name":"main","target":{{"history":{{"nodes":[{rows}]}}}}}},"mergeQueue":{{"url":"https://q","entries":{{"totalCount":2,"nodes":[]}}}},"rulesets":{{"nodes":[{{"databaseId":9,"enforcement":"ACTIVE","rules":{{"totalCount":1}}}}]}}}}}}}}"#
        );
        let mut at = Place::default();
        at.read(&ans).unwrap();
        at
    }

    #[test]
    fn the_price_says_whether_the_queue_moves_by_its_own_merges_and_what_a_forced_one_throws_away()
    {
        let front = Ok(Jobs {
            running: strs(&["unit 22"]),
            passed: 44,
            ..Jobs::default()
        });
        let moving = price(&merged(&[("merged", 120)]), &front);
        assert!(
            moving.starts_with("The queue is moving: it merged #5 ")
                && moving.contains("(2m ago). "),
            "{moving}"
        );
        assert!(
            moving.ends_with("A forced merge restarts every build in flight; the front one has 44 passed, 1 running. A forced merge skips the test against the latest main: a bad one breaks main for every PR behind it."),
            "{moving}"
        );
        // the newest merge was forced, so the queue's own older one speaks
        let forced = merged(&[("manual", 60), ("merged", 7200)]);
        assert_eq!(forced.last.at("number").text(), "5");
        let held = price(&forced, &front);
        assert!(
            held.starts_with("The queue has merged nothing since #6 ")
                && held.contains("(2h ago). "),
            "{held}"
        );
        // a quiet night is no jam: the front PR has only just come in
        let mut idle = merged(&[("merged", 32_400)]);
        let came = clock::utc_z(clock::now_f64() as i64 - 120);
        idle.front = json::parse(&format!(r#"{{"enqueuedAt":"{came}"}}"#)).unwrap();
        let idle = price(&idle, &front);
        assert!(
            idle.starts_with("The queue is not stuck: its front PR was queued ")
                && idle.contains("(2m ago). "),
            "{idle}"
        );
        let none = price(&merged(&[("manual", 60)]), &front);
        assert!(
            none.starts_with("None of the newest merges came through the queue. "),
            "{none}"
        );
    }

    #[test]
    fn the_price_says_what_was_not_read_and_never_calls_that_queue_moving() {
        let mut at = merged(&[]);
        at.through = json::parse(r#"{"number":5,"mergedAt":null}"#).unwrap();
        let said = price(&at, &Err("no job has been created yet".into()));
        assert!(
            said.starts_with("When the queue last merged a PR was not read. A forced merge restarts every build in flight; the front one: no job has been created yet. A forced merge skips"),
            "{said}"
        );
        at.queued = 0;
        let said = price(&at, &Err("no PR is in the queue".into()));
        assert!(
            said.contains("The queue is empty. No build is in flight. A forced merge skips"),
            "{said}"
        );
    }

    #[test]
    fn the_jobs_group_by_what_they_wait_on_and_link_the_failed_run() {
        let row = |n: &str, s: &str, c: &str, run: &str| {
            format!(
                r#"{{"name":"{n}","status":"{s}","conclusion":{c},"details_url":"https://x/runs/{run}/job/3"}}"#
            )
        };
        let lines = [
            row("seed", "completed", "\"success\"", "1"),
            row("unit 1", "queued", "null", "1"),
            row("integ", "in_progress", "null", "1"),
            row("lint", "completed", "\"failure\"", "2"),
        ];
        assert_eq!(
            jobs(&lines.join("\n")).line(),
            "1 failed (lint), 1 waiting for a machine (unit 1), 1 running (integ), 1 passed; https://x/runs/2"
        );
        assert_eq!(
            jobs(&lines.join("\n")).counts(),
            "1 passed, 1 running, 1 waiting, 1 failed"
        );
        let many = strs(&["a", "b", "c", "d", "e", "f"]);
        assert_eq!(named(&many), "a, b, c, d and 2 more");
    }

    #[test]
    fn only_the_humans_terminal_may_force() {
        let c = |s: &str| at_terminal(&Caller::parse(s));
        assert!(c(r#"{"kind":"human"}"#));
        assert!(!c(r#"{"kind":"human","claude":true}"#));
        assert!(!c(r#"{"kind":"session","item":"x"}"#));
        assert!(!c(""));
    }

    #[test]
    fn a_repo_with_no_queue_is_refused_and_an_unsaid_bypass_is_unread() {
        let mut at = Place {
            repo: "o/r".into(),
            ..Place::default()
        };
        assert!(at
            .read(
                r#"{"data":{"repository":{"defaultBranchRef":{"name":"main"},"mergeQueue":null}}}"#
            )
            .is_err());
        let ans = r#"{"data":{"repository":{"defaultBranchRef":{"name":"main"},"mergeQueue":{"url":"u","entries":{"totalCount":2,"nodes":[]}},"rulesets":{"nodes":[{"databaseId":5,"enforcement":"ACTIVE","rules":{"totalCount":1},"bypassActors":null}]}}}}"#;
        at.read(ans).unwrap();
        assert_eq!((at.ruleset.as_str(), at.queued, at.bypass), ("5", 2, None));
    }
}
