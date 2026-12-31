//! A GitHub base's merge queue: the merge that enqueues
//! a PR and waits for the queue to merge or remove it, the dequeue before a push to a queued head,
//! and the stamp a timed-out wait leaves on the item. Each op exits 0, 1
//! or 3 (a conflict); pr-merge adds 6, a wait at its --handoff. Progress lines go to stdout, which the caller sends to its stderr; a verdict, a refusal and a failed write go to stderr, where the caller reads
//! its last line.
//! - `pr-merge [--queue] [--cross] [--admin] --method M -- HEAD`: merge pinned to HEAD, the full sha
//!   (Forgejo answers 409 to a short one). With `--queue` (a GitHub base with a merge queue, which the
//!   landing's branch policy says) it enqueues the PR (`gh pr merge --auto`, pinned the same way) and
//!   returns once the queue merged it (pr-queue-wait); a human's `--admin` landing bypasses the queue,
//!   as GitHub lets it, so a landing never passes `--queue` with it. A fork head is never enqueued, nor
//!   a `--merge` (gate_op merge-method's): the queue squashes by its rule and would flatten the
//!   parent that `--merge` keeps, nor a head the queue already removed on failed checks since its push (`headred`;
//!   one removal whose runs failed or timed out no job gets one more enqueue). A failed enqueue is 1 whatever gh exits; only the wait's conflict is 3.
//!   `--handoff S`, from a dispatched session's landing: the wait exits 6 at S seconds with the PR
//!   still queued, and agent-land hands the item off. `--since T` (epoch seconds, now when not given) is the landing's
//!   first enqueue: a second run after a refused handoff passes the same one, so it still reads that entry's run and removal.
//! - `pr-queue-wait -- HEAD SINCE`: the enqueued PR's wait (`wait`, whose doc keeps the verdicts).
//! - `pr-dequeue [--failed-by ITEM]`: a PR in its base's merge queue taken out of it, for a push to its
//!   head (`dequeue`) or for the failed review ITEM posted (`drop_failed`).
//! - `pr-disarm`: an open PR's auto-merge taken off, its queue entry left (`disarm`).
//! - `pr-queued-id`: the PR's node id when it is OPEN and queued, nothing when not (`entry`).
//! - `queue-stall-stamp -- HEAD`: the item's `queue_stall` after a wait that timed out (`stall_stamp`).
//!
//! Each takes the landing's PR as `--pr --repo --fj --pr-ref` and its base as `--base`; the wait
//! takes `--wait` (CHECKS_WAIT_TIMEOUT) and `--poll` (QUEUE_POLL), and the stamp `--item`, `--busy`
//! (QUEUE_BUSY) and `--tries` (QUEUE_TRIES), the agent-queue retry on a busy lock.

use std::time::Instant;

use super::cli::{words, NO_ANSWER};
use super::plumb::{lastline, net_error};
use super::pr::{fj_send, gh, pause, Pr, PR_FLAGS};
use fleet_base::call::strs;
use fleet_base::call::{emit, need, whole, Call};
use fleet_base::json::{self, Value};

/// A conflict with the base: agent-land exits 3 on it as queue_conflict's exit (gate_op merge-conflicted).
const CONFLICT: i32 = 3; // mechanism: agent-land's exit for a conflict with the base

/// A wait that reached its `--handoff` with the PR still queued: agent-land's exit for a handed-off landing.
const HANDOFF: i32 = 6; // mechanism: agent-land's exit for a landing handed off to review
/// A PR a person took out of the merge queue: not a timeout or a red, so a retry loop must not enqueue it again.
pub(super) const HAND_REMOVED: i32 = 7; // mechanism: agent-land's exit for a removal by hand

/// The ops this module answers, each with the words it takes.
pub(super) const OPS: [(&str, usize); 6] = [
    ("pr-merge", 1),
    ("pr-queue-wait", 2),
    ("pr-dequeue", 0),
    ("pr-disarm", 0),
    ("pr-queued-id", 0),
    ("queue-stall-stamp", 1),
];

/// The flags of the queue stall stamp, which the wait passes on.
const STAMP_FLAGS: [&str; 4] = ["--item", "--base", "--busy", "--tries"];

/// The flags OP takes.
pub(super) fn takes(op: &str, k: &str) -> bool {
    let wait = PR_FLAGS.contains(&k) || STAMP_FLAGS.contains(&k) || k == "--wait" || k == "--poll";
    match op {
        "pr-merge" => {
            wait || [
                "--method",
                "--queue",
                "--cross",
                "--admin",
                "--handoff",
                "--since",
            ]
            .contains(&k)
        }
        "pr-queue-wait" => wait,
        "pr-dequeue" => PR_FLAGS.contains(&k) || ["--base", "--failed-by", "--poll"].contains(&k),
        "pr-disarm" | "pr-queued-id" => PR_FLAGS.contains(&k) || k == "--base",
        "queue-stall-stamp" => STAMP_FLAGS.contains(&k),
        _ => false,
    }
}

/// `OWNER/REPO` the GraphQL reads name: the PR's URL's, else `--repo` (`--pr-ref`'s, `--repo`
/// when pr_ref has no `#`), split as `${nwo%/*}` and `${nwo#*/}`.
fn nwo(pr: &Pr) -> (String, String) {
    let nwo = match pr.pr_ref.rsplit_once('#') {
        Some((r, _)) => r,
        None => &pr.repo,
    };
    let owner = nwo.rsplit_once('/').map_or(nwo, |(o, _)| o);
    let name = nwo.split_once('/').map_or(nwo, |(_, n)| n);
    (owner.to_string(), name.to_string())
}

/// gh's answer as `out=$(gh ... 2>&1)` read it: stdout on success, stdout and stderr on a failure.
fn gh_text(args: &[String], pr: &Pr) -> Result<String, String> {
    match gh(args, None, pr) {
        Ok(out) => Ok(String::from_utf8_lossy(&out).into_owned()),
        Err(f) => Err(f.text()),
    }
}

/// A GraphQL read of the PR: `gh api graphql` with owner, name and number as variables.
fn graphql(pr: &Pr, query: &str) -> Result<String, String> {
    graphql_vars(pr, query, &[])
}

/// `graphql` with VARS, string variables, beside owner, name and number.
fn graphql_vars(pr: &Pr, query: &str, vars: &[(&str, &str)]) -> Result<String, String> {
    let (o, r) = nwo(pr);
    let mut args = strs(&[
        "api",
        "graphql",
        "-f",
        &format!("o={o}"),
        "-f",
        &format!("r={r}"),
        "-F",
        &format!("n={}", pr.n),
    ]);
    for (k, v) in vars {
        args.extend(strs(&["-f", &format!("{k}={v}")]));
    }
    args.extend(strs(&["-f", &format!("query={query}")]));
    gh_text(&args, pr)
}

/// The PR in a GraphQL answer: `.data.repository.pullRequest`.
fn pull(ans: &Value) -> &Value {
    ans.at("data").at("repository").at("pullRequest")
}

const ENTRY_QUERY: &str = "query($o: String!, $r: String!, $n: Int!) { repository(owner: $o, name: $r) { pullRequest(number: $n) { id state isInMergeQueue autoMergeRequest { enabledAt } } } }";

/// What GitHub may merge of the PR with no agent-land run: a queue entry, or an armed auto-merge,
/// which queues it once its checks pass. Neither for a PR not OPEN.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Entry {
    pub(super) id: String,
    pub(super) queued: bool,
    armed: bool,
}

/// The entry verdict on a read, None for an answer that does not say, or names no node id for a PR
/// that is queued or armed.
fn entry_verdict(out: &str) -> Option<Entry> {
    let ans = json::parse(out)?;
    let p = pull(&ans);
    match p.at("state") {
        // A state that is not "OPEN" (merged, closed) reads as not queued, as jq's `.state != "OPEN"`.
        Value::Null => {}
        Value::Str(s) if s == "OPEN" => {}
        _ => return Some(Entry::default()),
    }
    let Value::Bool(queued) = *p.at("isInMergeQueue") else {
        return None;
    };
    let armed = p.at("autoMergeRequest").truthy();
    let id = p.at("id").as_str().unwrap_or_default().to_string();
    (!id.is_empty() || !(queued || armed)).then_some(Entry { id, queued, armed })
}

/// The PR's entry now; a failed read is Err with gh's error or the answer.
pub(super) fn entry(pr: &Pr) -> Result<Entry, String> {
    let out = graphql(pr, ENTRY_QUERY)?;
    entry_verdict(&out).ok_or(out)
}

/// The writes that take a PR out of its queue and clear its auto-merge.
const DEQUEUE: &str = "dequeuePullRequest(input: {id: $id})";
const DISARM: &str = "disablePullRequestAutoMerge(input: {pullRequestId: $id})";

/// The hand dequeue of PR N, its node id still to fill in.
fn hand_dequeue(n: &str) -> String {
    format!("gh api graphql -f query='mutation {{ dequeuePullRequest(input: {{id: \"<node-id>\"}}) {{ clientMutationId }} }}' (<node-id>: gh pr view {n} --json id -q .id)")
}

/// A GraphQL mutation on the PR's node ID.
pub(super) fn mutate(pr: &Pr, id: &str, mutation: &str) -> Result<String, String> {
    let args = strs(&[
        "api",
        "graphql",
        "-f",
        &format!("id={id}"),
        "-f",
        &format!("query=mutation($id: ID!) {{ {mutation} {{ clientMutationId }} }}"),
    ]);
    gh_text(&args, pr)
}

/// pr-disarm: an open PR's auto-merge (`gh pr merge --auto`, armed by this run or an earlier one)
/// is taken off. agent-land's exit trap calls it when a run ends with the PR unmerged, a dequeue's run
/// included: GitHub keeps auto-merge across a push, so the lander's next push was queued once its checks
/// passed with no agent-land gate run on it (#6708, armed by a run that exited 3, ar-11115). A PR in the
/// queue keeps its entry: a run gated that head, and GitHub refuses a push to it. Exit 1, with the hand
/// step, when the read failed or the auto-merge is still set.
fn disarm(pr: &Pr, base: &str) -> i32 {
    let n = &pr.n;
    let (state, out) = match entry(pr) {
        Err(out) => ("may be armed and could not be read", out),
        Ok(e) if e.queued || !e.armed => return 0,
        Ok(e) => match mutate(pr, &e.id, DISARM) {
            Ok(_) => {
                emit(format!("merge: disarmed #{n}'s auto-merge into {base}, so nothing merges it before the next agent-land run"));
                return 0;
            }
            // GitHub may have merged or queued it, or cleared the auto-merge, since the read.
            Err(_) if entry(pr).is_ok_and(|e| e.queued || !e.armed) => return 0,
            Err(out) => ("is armed and the disarm failed", out),
        },
    };
    let (o, r) = nwo(pr);
    eprintln!("agent-land: #{n}'s auto-merge {state} ({}), so GitHub can merge it with no agent-land run: gh pr merge {n} -R {o}/{r} --disable-auto", lastline(&out));
    NO_ANSWER
}

/// Whether the GitHub PR `<owner>/<repo>#<n>` waits in its base's merge queue, for dispatch's reap
/// (`fleet-dispatch store pr-queued`); a failed read is Err with its last line.
pub(crate) fn in_queue(pr_ref: &str) -> Result<bool, String> {
    let (repo, n) = pr_ref.rsplit_once('#').ok_or("no <owner>/<repo>#<n>")?;
    let pr = Pr {
        n: n.into(),
        repo: repo.into(),
        fj: String::new(),
        pr_ref: pr_ref.into(),
    };
    entry(&pr)
        .map(|e| e.queued)
        .map_err(|out| lastline(&out).to_string())
}

/// pr-dequeue: a PR in its GitHub base's merge queue (an earlier run's enqueue) is taken out of it
/// (dequeuePullRequest) before catch_up merges the base into its head, and on queue_conflict's exit 3:
/// GitHub refuses any push to a queued PR's branch (GH006), both catch_up's own push and the lander's
/// push of a resolved conflict (#5689, ar-9376). A conflicting head is dequeued too: it needs that
/// push, and cannot merge from the queue. Exit 1 only when the PR is still queued after a failed
/// dequeue, naming the hand step; a failed read says the hand step and exits 0, as the PR may not be
/// queued at all. Called only on a GitHub base with a merge queue.
fn dequeue(pr: &Pr, base: &str) -> i32 {
    let n = &pr.n;
    let hand = hand_dequeue(n);
    let id = match entry(pr) {
        Err(out) => {
            eprintln!("agent-land: could not read whether #{n} is in {base}'s merge queue ({}): if it is, GitHub refuses a push to its head until it is dequeued: {hand}", lastline(&out));
            return 0;
        }
        Ok(e) if !e.queued => return 0,
        Ok(e) => e.id,
    };
    let hand = hand.replace("<node-id>", &id);
    match mutate(pr, &id, DEQUEUE) {
        Ok(_) => {
            emit(format!("fetch: took #{n} out of {base}'s merge queue, since GitHub refuses a push to a queued PR's head; the landing enqueues it again once its checks pass"));
            0
        }
        // The queue may have merged or removed it since the read: only a PR still queued fails.
        Err(_) if entry(pr).is_ok_and(|e| !e.queued) => {
            emit(format!(
                "fetch: #{n} left {base}'s merge queue on its own before the dequeue"
            ));
            0
        }
        Err(out) => {
            eprintln!("agent-land: #{n} is in {base}'s merge queue, which refuses a push to its head, and the dequeue failed ({}): dequeue it ({hand}), then re-run", lastline(&out));
            NO_ANSWER
        }
    }
}

/// The most reads `drop_failed` makes, one per QUEUE_POLL.
const DROP_READS: u32 = 5; // mechanism: bounds the re-reads GitHub's missing event forces

/// pr-dequeue --failed-by ITEM: the PR whose review ITEM just failed leaves its base's merge queue, and an
/// auto-merge that would enqueue it later is cleared. The queue reads required checks, never the `review`
/// status, so a PR enqueued past validate_gate would merge on a failed review (#6935 sat at the head of
/// main's queue with review=failure until a hand dequeue, ar-11467). It is out once a read shows neither
/// after a read that did or cleared them: isInMergeQueue can lag the enqueue, and GitHub sends no event for
/// it (`wait`). A failed read or write (a rate limit, a lost network) is tried again, up to DROP_READS. Returns where
/// the PR stands for the author item's note, which dispatch prints: None when it is out, else that it merged or still
/// can.
fn drop_failed(pr: &Pr, base: &str, by: &str, poll: u64) -> Option<String> {
    let n = &pr.n;
    let (mut err, mut seen) = (String::new(), false);
    for i in 0..DROP_READS {
        if i > 0 {
            pause(poll);
        }
        let read = graphql(pr, ENTRY_QUERY);
        if read.as_ref().is_ok_and(|out| state(out) == "MERGED") {
            return Some(format!("#{n} MERGED into {base} before it could leave the merge queue, its review failed: revert it or land the fix"));
        }
        let Some(Entry { id, queued, armed }) =
            read.as_ref().ok().and_then(|out| entry_verdict(out))
        else {
            let out = read.unwrap_or_else(|e| e);
            (err, seen) = (lastline(&out).to_string(), false);
            continue;
        };
        if seen && !queued && !armed {
            return None;
        }
        err.clear();
        let writes = [
            (queued, DEQUEUE, "left the merge queue"),
            (armed, DISARM, "lost its auto-merge"),
        ];
        for (_, field, did) in writes.into_iter().filter(|w| w.0) {
            match mutate(pr, &id, field) {
                Ok(_) => eprintln!("validate: #{n} {did}, since {by} failed it"),
                Err(out) => err = format!("{field}: {}", lastline(&out)),
            }
        }
        seen = err.is_empty();
    }
    Some(format!("#{n} can still merge, since it may be in {base}'s merge queue or set to auto-merge ({err}): take it out by hand: gh pr merge {n} --disable-auto; {}", hand_dequeue(n)))
}

const WAIT_QUERY: &str = "query($o: String!, $r: String!, $n: Int!) { repository(owner: $o, name: $r) { pullRequest(number: $n) {
        state mergeable isInMergeQueue autoMergeRequest { enabledAt }
        timelineItems(last: 1, itemTypes: [REMOVED_FROM_MERGE_QUEUE_EVENT]) { nodes { ... on RemovedFromMergeQueueEvent { reason createdAt actor { login } } } } } } }";

/// A queue read's state: MERGED, CLOSED, QUEUED or REMOVED, any other state as GitHub names it
/// ("null" for none), "" for an answer that is not JSON. GitHub clears auto-merge as it enqueues and
/// isInMergeQueue can lag it, so a set auto-merge reads as QUEUED, unless mergeable reads CONFLICTING:
/// GitHub never enqueues a dirty PR, though its auto-merge stays set (#6146 waited out the whole wait
/// on it, ar-10351).
fn state(out: &str) -> String {
    let Some(ans) = json::parse(out) else {
        return String::new();
    };
    let p = pull(&ans);
    match p.at("state") {
        Value::Str(s) if s == "OPEN" => {}
        other => return other.text(),
    }
    let conflicting = matches!(p.at("mergeable"), Value::Str(m) if m == "CONFLICTING");
    if p.at("isInMergeQueue").truthy() || (p.at("autoMergeRequest").truthy() && !conflicting) {
        "QUEUED".into()
    } else {
        "REMOVED".into()
    }
}

/// `(.createdAt // SINCE) >= SINCE`: a stamp at or after the enqueue, or none.
fn since_enqueue(v: &Value, since: &str) -> bool {
    match v {
        Value::Null | Value::Bool(false) => true,
        Value::Str(t) => t.as_str() >= since,
        _ => true,
    }
}

/// The removal event of this entry: the last one at or after SINCE (an older one is an earlier
/// entry's), as its reason ("no reason given" for none) and who removed it; ("", "") for no event.
fn removal(ans: &Value, since: &str) -> (String, String) {
    let ev = pull(ans)
        .at("timelineItems")
        .at("nodes")
        .items()
        .iter()
        .rfind(|n| since_enqueue(n.at("createdAt"), since));
    let Some(ev) = ev else {
        return (String::new(), String::new());
    };
    let or = |v: &Value, d: &str| {
        if v.truthy() {
            v.text()
        } else {
            d.to_string()
        }
    };
    (
        or(ev.at("reason"), "no reason given"),
        or(ev.at("actor").at("login"), ""),
    )
}

/// The merge_group runs of the PR's newest queue entry since the enqueue (`gh-readonly-queue/BASE/pr-N-`,
/// the head branch of the newest such run), one per workflow, newest first: each one's id, status and
/// conclusion; empty for none, Err for an answer that is not a list of runs. Every workflow, not the
/// newest run alone: #7658's newest was a green deploy binaries run and its red was shell tests (ar-12631).
fn queue_runs(runs: &str, base: &str, n: &str, since: &str) -> Result<Vec<[String; 3]>, String> {
    let ans = json::parse(runs).ok_or("the run list is not JSON")?;
    let Value::Arr(list) = &ans else {
        return Err("the run list is not a list".into());
    };
    let prefix = format!("gh-readonly-queue/{base}/pr-{n}-");
    let mut entry: Option<&str> = None;
    let mut out = Vec::new();
    for r in list {
        let Value::Str(branch) = r.at("headBranch") else {
            return Err("a run's headBranch is not a string".into());
        };
        if !branch.starts_with(&prefix) || !since_enqueue(r.at("createdAt"), since) {
            continue;
        }
        if *entry.get_or_insert(branch.as_str()) != branch.as_str() {
            continue;
        }
        let or_empty = |v: &Value| if v.truthy() { v.text() } else { String::new() };
        out.push([
            r.at("databaseId").text(),
            or_empty(r.at("status")),
            or_empty(r.at("conclusion")),
        ]);
    }
    Ok(out)
}

/// What the lander does about a PR the queue removed unmerged, one line. WHY is the removal event's
/// reason ("" with none since the enqueue), RUN the newest merge_group run of the entry ("" for none), HAND
/// by_hand's no-red state, READERR a failed run read, JOBS the run's failed jobs.
fn removed(
    q: &Q,
    why: &str,
    who: &str,
    run: &str,
    hand: &str,
    readerr: &str,
    jobs: &str,
) -> String {
    let (n, base) = (q.n, q.base);
    let why_or = if why.is_empty() {
        "no removal event since the enqueue"
    } else {
        why
    };
    // merge_conflict (GitHub's lowercase reason, seen on #5743): the head no longer merges onto the
    // base or an entry ahead of it, so there is no red, and no run is read.
    if why == "merge_conflict" {
        return format!("#{n} left {base}'s merge queue unmerged (merge_conflict): its head conflicts with {base} or an entry ahead of it in the queue, no red to fix; merge origin/{base} in (once that entry lands), resolve, push, then re-run agent-land");
    }
    // A failed read says nothing about whether a merge_group run exists, so it never reads as "never entered".
    if !readerr.is_empty() {
        return format!("#{n} is out of {base}'s merge queue unmerged ({why_or}), and its merge_group runs could not be read ({readerr}): read them (gh run list --event merge_group); a red run is fixed on the PR, no run since the enqueue means merge {base} in; push, then re-run");
    }
    if !hand.is_empty() {
        let by = if who.is_empty() {
            String::new()
        } else {
            format!(", by {who}")
        };
        return format!("#{n} was removed from {base}'s merge queue by hand (manual{by}; {hand}): no red to fix; re-run agent-land once {base}'s queue should take it again");
    }
    // No removal event and no merge_group run since the enqueue: GitHub cleared the auto-merge before
    // the PR ever entered the queue (a conflict with the base, an unmet requirement).
    if why.is_empty() && run.is_empty() {
        return format!("#{n} never entered {base}'s merge queue: GitHub cleared its auto-merge with no removal event and no merge_group run (a conflict with {base} or an unmet requirement); merge {base} in, push, then re-run");
    }
    format!("#{n} left {base}'s merge queue unmerged ({why_or}; {jobs}): fix the red on the PR (fix-ci), push, then re-run")
}

/// A removal by hand (reason manual) read against its run.
#[derive(Debug, PartialEq)]
enum Hand {
    /// No red: a person emptied the queue while the run was still going, or it ended cancelled,
    /// success, neutral or skipped, and no job of it failed or timed out (#5415, run 48902357635).
    NoRed(String),
    /// A red run: that red.
    Red,
    /// The jobs read was lost to the network: read again.
    Again,
    /// The jobs read failed otherwise: never a red.
    Unread(String),
}

/// The failed-or-timed-out jobs of a run, as `gh run view -q` joins them.
const RED_JOBS: &str = r#"[.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out") | .name] | join(", ")"#;

/// The failed jobs of a removed run, cancelled ones too.
const FAILED_JOBS: &str = r#"[.jobs[] | select(.conclusion == "failure" or .conclusion == "timed_out" or .conclusion == "cancelled") | .name] | join(", ")"#;

/// Whether a removal by hand of RUN (its STATUS and CONCLUSION) left no red.
fn by_hand(w: &mut impl World, run: &str, status: &str, concl: &str) -> Hand {
    let clean = ["cancelled", "success", "neutral", "skipped"].contains(&concl);
    if status == "completed" && !clean {
        return Hand::Red;
    }
    match w.jobs(run, RED_JOBS) {
        Err(e) if net_error(&e) => Hand::Again,
        Err(e) => Hand::Unread(format!("run {run}'s jobs: {}", lastline(&e))),
        Ok(red) if !red.is_empty() => Hand::Red,
        Ok(_) if status == "completed" => Hand::NoRed(format!("run {run} ended {concl}")),
        Ok(_) => Hand::NoRed(format!("run {run} still {}", status.replace('_', " "))),
    }
}

/// The landing a wait is for.
struct Q<'a> {
    n: &'a str,
    base: &'a str,
    /// CHECKS_WAIT_TIMEOUT, seconds.
    wait: u64,
    /// QUEUE_POLL, seconds.
    poll: u64,
    /// The seconds into the wait at which a PR still queued is handed off; None never hands off.
    handoff: Option<u64>,
}

/// What the wait reads and does, so the tests script it.
trait World {
    /// The PR's queue read: Ok with gh's answer, Err with what a failed gh printed.
    fn read(&mut self) -> Result<String, String>;
    /// The merge_group run list.
    fn runs(&mut self) -> Result<String, String>;
    /// A run's job names that QUERY (a `gh run view -q`) picks, its final newline dropped.
    fn jobs(&mut self, run: &str, query: &str) -> Result<String, String>;
    fn sleep(&mut self, s: u64);
    /// Whole seconds since the wait began.
    fn elapsed(&self) -> u64;
    /// The item's queue_stall stamp for HEAD.
    fn stamp(&mut self, head: &str);
    /// A progress line.
    fn say(&mut self, line: &str);
}

/// pr-queue-wait HEAD SINCE: the enqueued PR's wait, one read per QUEUE_POLL, until it reads MERGED
/// (exit 0), or its entry is gone with no auto-merge left to re-enter it on two reads in a row (GitHub
/// clears auto-merge as it enqueues, and isInMergeQueue can lag it): the queue removed it, and exit 1
/// with the removal's reason (only from an event at or after SINCE, the enqueue: an older one is an
/// earlier entry's) and the failed jobs of every merge_group run of the PR's entry, so the lander fixes that red
/// (`removed` words it). With no such event and no merge_group run since SINCE it says the PR never
/// entered the queue, and a removal for a conflict (reason merge_conflict) reads no run and says to
/// merge the base in. A PR whose mergeable reads CONFLICTING is never enqueued (`state`): with no
/// removal event it reads no run and says to merge the base in. Both conflicts exit 3 (ar-10224).
/// That verdict needs a good read of the run list: a failed read (not the network's) exits 1 naming
/// gh's error and the removal reason if any, never "never entered". A PR closed while queued says so.
/// A removal by hand (reason manual) is no red when `by_hand` reads it as one.
///
/// A read lost to the network is read again, and one GitHub answers with a rate limit (a spent bucket,
/// a secondary limit, a 429) after a QUEUE_POLL more, as GitHub asks after a secondary limit: the gh
/// wrapper's rate-limit wait never covered a `gh api graphql` read (ar-10568: #6320 and #6339 failed
/// their landings queued, 2026-12-18). The wait is capped by `--wait`; one that ends on a rate limit
/// says so and stamps no queue stall, since the PR's state is unread. One that ends with the PR still
/// queued stamps the item's queue stall (`stall_stamp`).
///
/// A read of the PR still queued at or past the handoff ends the wait with exit 6 and the same stamp, so
/// dispatch leaves the item parked while the queue is stalled (ar-11411: #6891 waited 2h, its session
/// re-running each exit 1).
///
/// Returns the exit and its verdict line ("" on a merge or a handoff).
fn wait(w: &mut impl World, q: &Q, head: &str, since: &str) -> (i32, String) {
    let (n, base) = (q.n, q.base);
    let short: String = head.chars().take(8).collect();
    w.say(&format!(
        "merge: #{n} is in {base}'s merge queue at {short}; waiting for its merge_group run"
    ));
    let (mut gone, mut reads, mut rated) = (0u64, 0u64, String::new());
    // GitHub sends no event a landing can wait on when a merge queue entry merges or leaves, so the
    // entry is read again every QUEUE_POLL: one bounded loop, capped by the wait.
    while w.elapsed() < q.wait {
        let (st, out) = match w.read() {
            Ok(out) => (state(&out), out),
            Err(out) => (String::new(), out),
        };
        match st.as_str() {
            "MERGED" => return (0, String::new()),
            "CLOSED" => return (NO_ANSWER, format!("#{n} was closed while in {base}'s merge queue: reopen it and re-run agent-land, or drop the item")),
            "QUEUED" => {
                gone = 0;
                rated.clear();
                reads += 1;
                if q.handoff.is_some_and(|at| w.elapsed() >= at) {
                    w.stamp(head);
                    return (HANDOFF, String::new());
                }
                if reads % 10 == 0 {
                    let s = reads * q.poll;
                    w.say(&format!("merge: #{n} still in {base}'s merge queue after {s}s"));
                }
            }
            "REMOVED" => {
                gone += 1;
                rated.clear();
                // One REMOVED read can be the lag of isInMergeQueue behind the enqueue: it takes two.
                if gone >= 2 {
                    if let Some(v) = removal_verdict(w, q, &out, since) {
                        return v;
                    }
                }
            }
            _ => match unread(w, q, &out) {
                Ok(Some(limited)) => rated = limited,
                Ok(None) => {}
                Err(line) => return (NO_ANSWER, line),
            },
        }
        w.sleep(q.poll);
    }
    if rated.is_empty() {
        w.stamp(head);
        rated = format!("#{n} is still in {base}'s merge queue after {}s", q.wait);
    }
    (
        NO_ANSWER,
        format!("{rated}: re-run agent-land to wait again, or read its merge_group run"),
    )
}

/// A read that named no state: Ok to read again after a QUEUE_POLL, with what a wait that ends on it says
/// when GitHub rate limited it (this waits the extra poll) and None when the network lost it; Err for any
/// other error, the wait's verdict.
fn unread(w: &mut impl World, q: &Q, out: &str) -> Result<Option<String>, String> {
    let (n, last) = (q.n, lastline(out));
    if last.contains("rate limit") || last.contains("HTTP 429") {
        w.say(&format!("merge: GitHub rate limited the read of #{n}'s queue entry ({last}); reading again in {}s", 2 * q.poll));
        w.sleep(q.poll);
        return Ok(Some(format!("GitHub rate limited #{n}'s last merge queue read, {}s into the wait, so its state is unread", q.wait)));
    }
    if net_error(out) {
        return Ok(None);
    }
    Err(format!("reading #{n}'s merge queue entry: {last}"))
}

/// The verdict on a PR the queue reads as removed twice running (`wait` says why each way), or None
/// to read again after a QUEUE_POLL: the run list lost to the network, or a run removed by hand not
/// yet settled.
fn removal_verdict(w: &mut impl World, q: &Q, out: &str, since: &str) -> Option<(i32, String)> {
    let (n, base) = (q.n, q.base);
    let ans = json::parse(out).unwrap_or(Value::Null);
    let (why, who) = removal(&ans, since);
    let conflicting = matches!(pull(&ans).at("mergeable"), Value::Str(m) if m == "CONFLICTING");
    if why.is_empty() && conflicting {
        return Some((CONFLICT, format!("#{n} never entered {base}'s merge queue: its head conflicts with {base} (mergeable CONFLICTING), and GitHub never enqueues a conflicting PR; merge origin/{base} in, resolve, push, then re-run agent-land")));
    }
    let mut jobs = "its merge_group run is not found".to_string();
    let mut entry: Vec<[String; 3]> = Vec::new();
    let (mut hand, mut readerr) = (String::new(), String::new());
    if why != "merge_conflict" {
        match w.runs() {
            Err(e) if net_error(&e) => return None,
            Err(e) => readerr = lastline(&e).to_string(),
            Ok(runs) => match queue_runs(&runs, base, n, since) {
                Err(e) => readerr = format!("unreadable answer: {e}"),
                Ok(rs) if rs.is_empty() && why == "manual" => {
                    hand = "no merge_group run since the enqueue".into()
                }
                Ok(rs) => entry = rs,
            },
        }
    }
    if !entry.is_empty() {
        // A removal by hand is no red only when no run of the entry is red.
        if why == "manual" {
            // A run that could not be read hides no red one after it: a red anywhere wins.
            let (mut clean, mut unread, mut red) = (Vec::new(), String::new(), false);
            for [run, status, concl] in &entry {
                match by_hand(w, run, status, concl) {
                    Hand::NoRed(line) => clean.push(line),
                    Hand::Red => {
                        red = true;
                        break;
                    }
                    Hand::Again => return None,
                    Hand::Unread(line) if unread.is_empty() => unread = line,
                    Hand::Unread(_) => {}
                }
            }
            if !red && unread.is_empty() {
                hand = clean.join("; ");
            } else if !red {
                readerr = unread;
            }
        }
        if hand.is_empty() && readerr.is_empty() {
            jobs = red_runs(w, &entry);
        }
    }
    let run = entry.first().map_or("", |r| r[0].as_str());
    let line = removed(q, &why, &who, run, &hand, &readerr, &jobs);
    let rc = removal_rc(&why, &readerr, &hand);
    Some((rc, line))
}

/// The exit of a removal's verdict: a conflict is 3, a clean removal by hand 7, anything else the 1 of no answer.
fn removal_rc(why: &str, readerr: &str, hand: &str) -> i32 {
    if why == "merge_conflict" {
        CONFLICT
    } else if why == "manual" && readerr.is_empty() && !hand.is_empty() {
        HAND_REMOVED
    } else {
        NO_ANSWER
    }
}

/// Each run of the removed entry with failed jobs, as "run ID, failed: JOBS" joined by "; "; with none,
/// the entry's runs and "failed: none listed". Only the runs that ended failure or timed_out are read
/// when there are any: the queue cancels an entry's other runs as it drops it, and their cancelled jobs
/// are no red. With none, every run that did not pass is read (a cancelled run can hold a failed job).
fn red_runs(w: &mut impl World, entry: &[[String; 3]]) -> String {
    let red_end = |c: &str| c == "failure" || c == "timed_out";
    let any_red = entry.iter().any(|r| red_end(r[2].as_str()));
    let red: Vec<String> = entry
        .iter()
        .filter(|[_, _, concl]| {
            if any_red {
                red_end(concl.as_str())
            } else {
                concl != "success"
            }
        })
        .filter_map(|[run, _, _]| {
            let failed = w.jobs(run, FAILED_JOBS).unwrap_or_default();
            (!failed.is_empty()).then(|| format!("run {run}, failed: {failed}"))
        })
        .collect();
    if !red.is_empty() {
        return red.join("; ");
    }
    let ids: Vec<&str> = entry.iter().map(|r| r[0].as_str()).collect();
    let runs = if ids.len() == 1 { "run" } else { "runs" };
    format!("{runs} {}, failed: none listed", ids.join(", "))
}

/// The item's stamp settings.
struct Stamp<'a> {
    item: &'a str,
    base: &'a str,
    busy: i32,
    tries: u32,
}

/// queue-stall-stamp HEAD: a wait that timed out with the PR still queued is the queue's stall, not
/// the PR's fault (ar-9179: 12 green PRs each spent 2 land tries at position 59 and got their own
/// board row). The item gets `queue_stall: <head>`, on which fleet-dispatch own_parked_pr gives the
/// land try back once per head. No item stamps nothing. A busy queue store is tried again, as
/// aq_retry did. A stamp that could not be written is a progress line, never the exit or the
/// verdict, which are the wait's: with no stamp the try counts.
fn stall_stamp(s: &Stamp, head: &str) {
    if s.item.is_empty() {
        return;
    }
    if let Err(why) = write_stamp(s, head) {
        emit(format!("merge: {}'s queue_stall stamp was not written ({why}), so this wait can count as a land try", s.item));
    }
}

/// stall_stamp's set, or why the item has no stamp.
fn write_stamp(s: &Stamp, head: &str) -> Result<(), String> {
    let field = format!("queue_stall={head}");
    let mut why = String::new();
    for _ in 0..s.tries.max(1) {
        let set = fleet_store::queue::TOOL
            .call(&["set", s.item, &field])
            .run();
        if set.rc == 0 {
            return Ok(());
        }
        why = format!("agent-queue set exited {}: {}", set.rc, lastline(&set.err));
        if set.rc != s.busy {
            break;
        }
    }
    Err(why)
}

/// The repo's merge_group run list, newest first.
fn merge_group_runs(pr: &Pr) -> Result<String, String> {
    let mut a = strs(&["run", "list"]);
    a.extend(pr.r());
    a.extend(strs(&[
        "--event",
        "merge_group",
        "--limit",
        "200",
        "--json",
        "databaseId,headBranch,status,conclusion,createdAt",
    ]));
    gh_text(&a, pr)
}

/// RUN's job names that QUERY (a `gh run view -q`) picks, its final newline dropped.
fn run_jobs(pr: &Pr, run: &str, query: &str) -> Result<String, String> {
    let mut a = strs(&["run", "view", run]);
    a.extend(pr.r());
    a.extend(strs(&["--json", "jobs", "-q", query]));
    gh_text(&a, pr).map(|s| s.trim_end_matches('\n').to_string())
}

/// The wait on the live forge: gh reads, real sleeps, wall time.
struct Live<'a> {
    pr: &'a Pr,
    stamp: Stamp<'a>,
    t0: Instant,
}

impl World for Live<'_> {
    fn read(&mut self) -> Result<String, String> {
        graphql(self.pr, WAIT_QUERY)
    }

    fn runs(&mut self) -> Result<String, String> {
        merge_group_runs(self.pr)
    }

    fn jobs(&mut self, run: &str, query: &str) -> Result<String, String> {
        run_jobs(self.pr, run, query)
    }

    fn sleep(&mut self, s: u64) {
        pause(s);
    }

    fn elapsed(&self) -> u64 {
        self.t0.elapsed().as_secs()
    }

    fn stamp(&mut self, head: &str) {
        stall_stamp(&self.stamp, head);
    }

    fn say(&mut self, line: &str) {
        emit(line);
    }
}

fn stamp_of(c: &Call) -> Result<Stamp<'_>, String> {
    Ok(Stamp {
        item: c.flag("--item").unwrap_or(""),
        base: need(c, "--base")?,
        busy: whole(c, "--busy")?,
        tries: whole(c, "--tries")?,
    })
}

/// `--handoff`'s seconds, 0 for a landing already past it (a negative), None when it is not given.
fn handoff_at(c: &Call) -> Result<Option<u64>, String> {
    if c.flag("--handoff").is_none() {
        return Ok(None);
    }
    let left: i64 = whole(c, "--handoff")?;
    Ok(Some(left.max(0) as u64))
}

/// pr-queue-wait's run on the live forge: its exit and verdict line, which dispatch prints on stderr.
fn wait_live(c: &Call, pr: &Pr, head: &str, since: &str) -> Result<(i32, String), String> {
    let stamp = stamp_of(c)?;
    let q = Q {
        n: &pr.n,
        base: stamp.base,
        wait: whole(c, "--wait")?,
        poll: whole(c, "--poll")?,
        handoff: handoff_at(c)?,
    };
    let mut live = Live {
        pr,
        stamp,
        t0: Instant::now(),
    };
    Ok(wait(&mut live, &q, head, since))
}

/// A failed gh write: what it printed, stdout first, on stderr for the caller's last line; exit 1.
fn failed(out: String) -> i32 {
    eprint!("{out}");
    NO_ANSWER
}

/// The body of Forgejo's merge call: METHOD (--squash, --merge, --rebase) as its "Do", pinned to HEAD so a pushed head
/// refuses.
fn fj_merge_body(method: &str, head: &str) -> String {
    let method = method.strip_prefix("--").unwrap_or(method);
    Value::obj(vec![
        ("Do", Value::Str(method.into())),
        ("head_commit_id", Value::Str(head.into())),
    ])
    .to_json()
}

/// pr-merge HEAD: its exit and verdict line, as `wait_live`'s.
fn merge(c: &Call, pr: &Pr, head: &str) -> Result<(i32, String), String> {
    let method = need(c, "--method")?;
    let (n, base) = (&pr.n, c.flag("--base").unwrap_or(""));
    let mut a = strs(&["pr", "merge", n]);
    a.extend(pr.r());
    a.push(method.to_string());
    if c.flag("--queue").is_some() {
        // A queue run carries no head repo for tests.yml's routing, so a fork's code would run on the
        // home pool; tests.yml's queue-guard refuses it there too.
        if c.flag("--cross").is_some() {
            return Ok((NO_ANSWER, format!("#{n}'s head is on a fork, and the merge queue would run its code on the home pool: a fork PR merges only by the human's --admin landing")));
        }
        if method == "--merge" {
            return Ok((NO_ANSWER, format!("#{n} must land as a merge commit, and {base}'s merge queue squashes every PR: a merge-commit landing goes by the human's --admin")));
        }
        // The first enqueue's time, less 2 min of clock skew: a removal event older than it is an earlier
        // entry's. A re-run on a PR already queued goes straight to the wait: gh pr merge says it is
        // queued, exit 0.
        let first = match c.flag("--since") {
            Some(_) => whole::<i64>(c, "--since")?,
            None => fleet_base::clock::now_f64() as i64,
        };
        let since = fleet_base::clock::utc_z(first - 120);
        if let Some(line) = headred::refusal(pr, base, head) {
            return Ok((NO_ANSWER, line));
        }
        a.extend(strs(&["--auto", "--match-head-commit", head]));
        if let Err(out) = gh_text(&a, pr) {
            return Ok((failed(out), String::new()));
        }
        return wait_live(c, pr, head, &since);
    }
    if !pr.fj.is_empty() {
        let rc = fj_send(
            &pr.fj,
            "POST",
            &format!("pulls/{n}/merge"),
            &fj_merge_body(method, head),
        );
        return Ok((rc, String::new()));
    }
    if c.flag("--admin").is_some() {
        a.push("--admin".into());
    }
    a.extend(strs(&["--match-head-commit", head]));
    Ok(match gh_text(&a, pr) {
        Ok(_) => (0, String::new()),
        Err(out) => (failed(out), String::new()),
    })
}

/// What one op says: its exit, the answer it prints on stdout (None: nothing, Some("") a bare newline) and the verdict
/// line it prints on stderr (empty: none).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Said {
    pub(crate) rc: i32,
    pub(crate) out: Option<String>,
    pub(crate) err: String,
}

impl Said {
    fn rc(rc: i32) -> Self {
        Said {
            rc,
            ..Said::default()
        }
    }

    fn line((rc, err): (i32, String)) -> Self {
        Said { rc, out: None, err }
    }

    fn out(rc: i32, out: impl Into<String>) -> Self {
        Said {
            rc,
            out: Some(out.into()),
            err: String::new(),
        }
    }
}

/// One op of this module, printed.
pub(super) fn dispatch(c: &Call) -> Result<i32, String> {
    let said = answer_of(c)?;
    if let Some(out) = &said.out {
        emit(out);
    }
    if !said.err.is_empty() {
        eprintln!("{}", said.err);
    }
    Ok(said.rc)
}

/// What one op of this module says, unprinted.
pub(crate) fn answer_of(c: &Call) -> Result<Said, String> {
    let n = super::cli::arity(&OPS, &c.op).unwrap_or(0);
    words(c, n)?;
    let w = |i: usize| c.words[i].as_str();
    let pr = Pr::of(c);
    Ok(match c.op.as_str() {
        "pr-merge" => Said::line(merge(c, &pr, w(0))?),
        "pr-queue-wait" => Said::line(wait_live(c, &pr, w(0), w(1))?),
        "pr-dequeue" => match c.flag("--failed-by") {
            Some(by) => match drop_failed(&pr, need(c, "--base")?, by, whole(c, "--poll")?) {
                Some(note) => Said::out(0, note),
                None => Said::rc(0),
            },
            None => Said::rc(dequeue(&pr, need(c, "--base")?)),
        },
        "pr-disarm" => Said::rc(disarm(&pr, need(c, "--base")?)),
        "pr-queued-id" => match entry(&pr) {
            Ok(e) => Said::out(0, if e.queued { e.id } else { String::new() }),
            Err(out) => Said::out(NO_ANSWER, out.trim_end_matches('\n')),
        },
        "queue-stall-stamp" => {
            stall_stamp(&stamp_of(c)?, w(0));
            Said::rc(0)
        }
        op => return Err(format!("no op {op}")),
    })
}

mod headred;
#[cfg(test)]
pub(crate) mod waits;
#[cfg(test)]
mod writes;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    /// A Forgejo merge (bnb-game-servers) posts the method as "Do" and pins the head.
    #[test]
    fn a_forgejo_merge_posts_the_method_and_pins_the_head() {
        let field =
            |method: &str, key: &str| match json::parse(&fj_merge_body(method, "0123456789abcdef"))
                .unwrap()
                .at(key)
            {
                Value::Str(v) => v.clone(),
                other => panic!("{key}: {other:?}"),
            };
        assert_eq!(field("--squash", "Do"), "squash");
        assert_eq!(field("--squash", "head_commit_id"), "0123456789abcdef");
        assert_eq!(field("--merge", "Do"), "merge");
    }

    const SINCE: &str = "2026-12-15T00:00:00Z";
    const Q42: Q = Q {
        n: "42",
        base: "main",
        wait: 60,
        poll: 5,
        handoff: None,
    };

    fn answer(pr: &str) -> String {
        format!(r#"{{"data":{{"repository":{{"pullRequest":{pr}}}}}}}"#)
    }

    const IN_QUEUE: &str = r#"{"state":"OPEN","isInMergeQueue":true,"autoMergeRequest":{"enabledAt":"2026-12-08T00:00:00Z"},"timelineItems":{"nodes":[]}}"#;

    fn removed_by(reason: &str, extra: &str) -> String {
        format!(
            r#"{{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null{extra},"timelineItems":{{"nodes":[{{"reason":{reason},"createdAt":"2026-12-15T00:01:00Z","actor":{{"login":"Kblack0610"}}}}]}}}}"#
        )
    }

    /// A scripted world: reads, run lists and job reads popped in order; sleeps, stamps and progress
    /// lines kept; each read or sleep moves the clock a second.
    #[derive(Default)]
    struct Fake {
        reads: VecDeque<Result<String, String>>,
        runs: VecDeque<Result<String, String>>,
        jobs: VecDeque<Result<String, String>>,
        /// The runs whose jobs were read, in order.
        viewed: Vec<String>,
        sleeps: usize,
        stamps: Vec<String>,
        said: Vec<String>,
        t: u64,
    }

    fn ok(s: &str) -> Result<String, String> {
        Ok(s.to_string())
    }

    fn err(s: &str) -> Result<String, String> {
        Err(s.to_string())
    }

    impl World for Fake {
        fn read(&mut self) -> Result<String, String> {
            self.t += 1;
            self.reads
                .pop_front()
                .unwrap_or_else(|| ok(&answer(IN_QUEUE)))
        }
        fn runs(&mut self) -> Result<String, String> {
            self.runs.pop_front().unwrap_or_else(|| ok("[]"))
        }
        fn jobs(&mut self, run: &str, _q: &str) -> Result<String, String> {
            self.viewed.push(run.into());
            self.jobs.pop_front().unwrap_or_else(|| ok(""))
        }
        fn sleep(&mut self, _s: u64) {
            self.sleeps += 1;
        }
        fn elapsed(&self) -> u64 {
            self.t
        }
        fn stamp(&mut self, head: &str) {
            self.stamps.push(head.into());
        }
        fn say(&mut self, line: &str) {
            self.said.push(line.into());
        }
    }

    fn fake(reads: Vec<Result<String, String>>) -> Fake {
        Fake {
            reads: reads.into(),
            ..Fake::default()
        }
    }

    fn run_wait(f: &mut Fake) -> (i32, String) {
        wait(f, &Q42, "0123456789abcdef", SINCE)
    }

    #[test]
    fn merged_returns_0_and_closed_returns_1() {
        let mut f = fake(vec![
            ok(&answer(IN_QUEUE)),
            ok(&answer(r#"{"state":"MERGED"}"#)),
        ]);
        assert_eq!(run_wait(&mut f), (0, String::new()));
        assert_eq!(
            f.said,
            ["merge: #42 is in main's merge queue at 01234567; waiting for its merge_group run"]
        );
        let mut f = fake(vec![ok(&answer(r#"{"state":"CLOSED"}"#))]);
        assert_eq!(run_wait(&mut f), (1, "#42 was closed while in main's merge queue: reopen it and re-run agent-land, or drop the item".into()));
    }

    #[test]
    fn a_merge_conflict_removal_returns_3_and_reads_no_run() {
        let r = answer(&removed_by(r#""merge_conflict""#, ""));
        let mut f = fake(vec![ok(&r), ok(&r)]);
        f.runs.push_back(err("a run list read it must not make"));
        let (rc, line) = run_wait(&mut f);
        assert_eq!(rc, 3);
        assert_eq!(line, "#42 left main's merge queue unmerged (merge_conflict): its head conflicts with main or an entry ahead of it in the queue, no red to fix; merge origin/main in (once that entry lands), resolve, push, then re-run agent-land");
        assert_eq!(f.runs.len(), 1);
    }

    #[test]
    fn a_conflicting_pr_with_auto_merge_set_reads_removed_and_returns_3() {
        let c = answer(
            r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"2026-12-08T00:00:00Z"},"mergeable":"CONFLICTING","timelineItems":{"nodes":[]}}"#,
        );
        assert_eq!(state(&c), "REMOVED");
        let mut f = fake(vec![ok(&c), ok(&c)]);
        let (rc, line) = run_wait(&mut f);
        assert_eq!(rc, 3);
        assert_eq!(line, "#42 never entered main's merge queue: its head conflicts with main (mergeable CONFLICTING), and GitHub never enqueues a conflicting PR; merge origin/main in, resolve, push, then re-run agent-land");
        // NEGATIVE CONTROL: the same auto-merge, mergeable, is still queued
        let m = answer(
            r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"x"},"mergeable":"MERGEABLE"}"#,
        );
        assert_eq!(state(&m), "QUEUED");
    }

    #[test]
    fn a_red_removal_returns_1_naming_the_runs_failed_jobs() {
        let r = answer(&removed_by(r#""failed status checks""#, ""));
        let mut f = fake(vec![ok(&r), ok(&r)]);
        f.runs.push_back(ok(r#"[{"databaseId":8,"headBranch":"gh-readonly-queue/main/pr-41-aaa","status":"completed","conclusion":"failure","createdAt":"2026-12-15T00:01:00Z"},{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbb","status":"completed","conclusion":"failure","createdAt":"2026-12-15T00:01:00Z"}]"#));
        f.jobs.push_back(ok("unit (3), lint"));
        let (rc, line) = run_wait(&mut f);
        assert_eq!(rc, 1);
        assert_eq!(line, "#42 left main's merge queue unmerged (failed status checks; run 9, failed: unit (3), lint): fix the red on the PR (fix-ci), push, then re-run");
        // a run with no failed job listed says so
        let mut f = fake(vec![ok(&r), ok(&r)]);
        f.runs.push_back(ok(r#"[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbb","status":"completed","conclusion":"failure"}]"#));
        assert!(run_wait(&mut f)
            .1
            .contains("(failed status checks; run 9, failed: none listed)"));
    }

    /// #7658: its entry ran one merge_group run per workflow, the newest a green deploy binaries run
    /// (52863758835) and the red one shell tests (52863758831); the line named the green run (ar-12631).
    const ENTRY: &str = r#"[{"databaseId":52863758835,"headBranch":"gh-readonly-queue/main/pr-42-bbb","status":"completed","conclusion":"success","createdAt":"2026-12-15T00:01:05Z"},{"databaseId":52863758831,"headBranch":"gh-readonly-queue/main/pr-42-bbb","status":"completed","conclusion":"failure","createdAt":"2026-12-15T00:01:04Z"},{"databaseId":52863758800,"headBranch":"gh-readonly-queue/main/pr-42-aaa","status":"completed","conclusion":"failure","createdAt":"2026-12-15T00:01:00Z"}]"#;

    #[test]
    fn a_red_removal_names_the_red_run_of_every_workflow_of_the_entry_not_the_newest_green_one() {
        let r = answer(&removed_by(r#""failed_checks""#, ""));
        let mut f = fake(vec![ok(&r), ok(&r)]);
        f.runs.push_back(ok(ENTRY));
        f.jobs.push_back(ok("shell tests (fast, 2)"));
        let (rc, line) = run_wait(&mut f);
        assert_eq!(rc, 1);
        assert_eq!(line, "#42 left main's merge queue unmerged (failed_checks; run 52863758831, failed: shell tests (fast, 2)): fix the red on the PR (fix-ci), push, then re-run");
        // the green run has no failed job to read, and an older entry's run is not this entry's
        assert_eq!(f.viewed, ["52863758831"]);
        // two red workflows are both named
        let mut f = fake(vec![ok(&r), ok(&r)]);
        f.runs.push_back(ok(
            &ENTRY.replace(r#""conclusion":"success""#, r#""conclusion":"failure""#)
        ));
        f.jobs.push_back(ok("deploy"));
        f.jobs.push_back(ok("unit"));
        assert!(run_wait(&mut f).1.contains(
            "(failed_checks; run 52863758835, failed: deploy; run 52863758831, failed: unit)"
        ));
        // NEGATIVE CONTROL: no run with a failed job lists every run of the entry
        let mut f = fake(vec![ok(&r), ok(&r)]);
        f.runs.push_back(ok(ENTRY));
        assert!(run_wait(&mut f)
            .1
            .contains("(failed_checks; runs 52863758835, 52863758831, failed: none listed)"));
    }

    #[test]
    fn a_removal_by_hand_is_red_when_any_workflow_run_of_the_entry_is() {
        let man = answer(&removed_by(r#""manual""#, ""));
        let mut f = fake(vec![ok(&man), ok(&man)]);
        f.runs.push_back(ok(ENTRY));
        // by_hand reads the green run's red jobs (none), then the red run is red by its conclusion
        f.jobs.push_back(ok(""));
        f.jobs.push_back(ok("shell tests"));
        let (rc, line) = run_wait(&mut f);
        assert_eq!(rc, 1);
        assert!(
            line.contains("(manual; run 52863758831, failed: shell tests): fix the red"),
            "{line}"
        );
        // a green run whose jobs read failed hides no red run after it
        let mut f = fake(vec![ok(&man), ok(&man)]);
        f.runs.push_back(ok(ENTRY));
        f.jobs
            .push_back(err("HTTP 403: Resource not accessible by integration"));
        f.jobs.push_back(ok("shell tests"));
        let line = run_wait(&mut f).1;
        assert!(
            line.contains("(manual; run 52863758831, failed: shell tests): fix the red"),
            "{line}"
        );
    }

    #[test]
    fn the_runs_the_queue_cancelled_as_it_dropped_the_entry_are_not_named_beside_its_red() {
        let r = answer(&removed_by(r#""failed_checks""#, ""));
        let mut f = fake(vec![ok(&r), ok(&r)]);
        f.runs.push_back(ok(
            &ENTRY.replace(r#""conclusion":"success""#, r#""conclusion":"cancelled""#)
        ));
        f.jobs.push_back(ok("shell tests"));
        let line = run_wait(&mut f).1;
        assert!(
            line.contains("(failed_checks; run 52863758831, failed: shell tests)"),
            "{line}"
        );
        assert_eq!(f.viewed, ["52863758831"]);
    }

    #[test]
    fn one_removed_read_is_read_again_before_a_verdict() {
        let r = answer(&removed_by(r#""failed status checks""#, ""));
        let mut f = fake(vec![
            ok(&r),
            ok(&answer(IN_QUEUE)),
            ok(&r),
            ok(&answer(r#"{"state":"MERGED"}"#)),
        ]);
        assert_eq!(run_wait(&mut f).0, 0);
    }

    #[test]
    fn a_removal_event_before_the_enqueue_is_an_earlier_entrys() {
        let old = answer(
            r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[{"reason":"failed status checks","createdAt":"2020-01-01T00:00:00Z"}]}}"#,
        );
        let ans = json::parse(&old).unwrap();
        assert_eq!(removal(&ans, SINCE), (String::new(), String::new()));
        let mut f = fake(vec![ok(&old), ok(&old)]);
        assert_eq!(run_wait(&mut f), (1, "#42 never entered main's merge queue: GitHub cleared its auto-merge with no removal event and no merge_group run (a conflict with main or an unmet requirement); merge main in, push, then re-run".into()));
        // a null reason with no stamp is this entry's, with no reason given
        let none =
            json::parse(&answer(r#"{"timelineItems":{"nodes":[{"reason":null}]}}"#)).unwrap();
        assert_eq!(
            removal(&none, SINCE),
            ("no reason given".into(), String::new())
        );
    }

    #[test]
    fn a_failed_run_list_read_names_gh_and_never_says_never_entered() {
        let cleared = answer(
            r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[]}}"#,
        );
        let mut f = fake(vec![ok(&cleared), ok(&cleared)]);
        f.runs
            .push_back(err("HTTP 403: Resource not accessible by integration\n"));
        assert_eq!(run_wait(&mut f), (1, "#42 is out of main's merge queue unmerged (no removal event since the enqueue), and its merge_group runs could not be read (HTTP 403: Resource not accessible by integration): read them (gh run list --event merge_group); a red run is fixed on the PR, no run since the enqueue means merge main in; push, then re-run".into()));
        // NEGATIVE CONTROL: one lost to the network is read again
        let mut f = fake(vec![
            ok(&cleared),
            ok(&cleared),
            ok(&answer(r#"{"state":"MERGED"}"#)),
        ]);
        f.runs.push_back(err("read: connection reset by peer"));
        assert_eq!(run_wait(&mut f).0, 0);
        // an answer that is not a list of runs is unreadable
        assert!(queue_runs(r#"{"x":1}"#, "main", "42", SINCE).is_err());
    }

    #[test]
    fn a_removal_by_hand_is_no_red_unless_its_run_is_red() {
        let man = answer(&removed_by(r#""manual""#, ""));
        let run = |status: &str, concl: &str| {
            format!(
                r#"[{{"databaseId":48902357635,"headBranch":"gh-readonly-queue/main/pr-42-x","status":"{status}","conclusion":"{concl}","createdAt":"2026-12-15T00:01:00Z"}}]"#
            )
        };
        let mut f = fake(vec![ok(&man), ok(&man)]);
        f.runs.push_back(ok(&run("in_progress", "")));
        assert_eq!(run_wait(&mut f), (7, "#42 was removed from main's merge queue by hand (manual, by Kblack0610; run 48902357635 still in progress): no red to fix; re-run agent-land once main's queue should take it again".into()));
        let mut f = fake(vec![ok(&man), ok(&man)]);
        f.runs.push_back(ok(&run("completed", "cancelled")));
        assert!(run_wait(&mut f)
            .1
            .contains("(manual, by Kblack0610; run 48902357635 ended cancelled)"));
        // a red run is the red, whoever removed it
        let mut f = fake(vec![ok(&man), ok(&man)]);
        f.runs.push_back(ok(&run("completed", "failure")));
        f.jobs.push_back(ok("unit"));
        assert!(run_wait(&mut f)
            .1
            .contains("(manual; run 48902357635, failed: unit): fix the red"));
        // a cancelled run with a failed job is red too
        let mut f = fake(vec![ok(&man), ok(&man)]);
        f.runs.push_back(ok(&run("completed", "cancelled")));
        f.jobs.push_back(ok("unit"));
        f.jobs.push_back(ok("unit"));
        assert!(run_wait(&mut f).1.contains("failed: unit): fix the red"));
        // no run since the enqueue is no red
        let mut f = fake(vec![ok(&man), ok(&man)]);
        assert!(run_wait(&mut f)
            .1
            .contains("(manual, by Kblack0610; no merge_group run since the enqueue)"));
        // a jobs read lost to the network is read again; any other failure is a read error, never a red
        let mut f = fake(vec![ok(&man), ok(&man), ok(&man)]);
        f.runs.push_back(ok(&run("in_progress", "")));
        f.runs.push_back(ok(&run("in_progress", "")));
        f.jobs.push_back(err("HTTP 502"));
        f.jobs
            .push_back(err("HTTP 403: Resource not accessible by integration"));
        let (rc, line) = run_wait(&mut f);
        assert_eq!(rc, 1);
        assert!(line.contains("could not be read (run 48902357635's jobs: HTTP 403: Resource not accessible by integration)"), "{line}");
    }

    #[test]
    fn a_rate_limit_waits_two_polls_and_one_at_the_deadline_stamps_nothing() {
        let limited =
            err("{\"data\":null}\nGraphQL: API rate limit already exceeded for user ID 4242.\n");
        let mut f = fake(vec![limited.clone(), ok(&answer(r#"{"state":"MERGED"}"#))]);
        assert_eq!(run_wait(&mut f).0, 0);
        assert_eq!(f.sleeps, 2);
        assert_eq!(f.said[1], "merge: GitHub rate limited the read of #42's queue entry (GraphQL: API rate limit already exceeded for user ID 4242.); reading again in 10s");
        let mut f = fake((0..100).map(|_| limited.clone()).collect());
        let q = Q { wait: 1, ..Q42 };
        assert_eq!(wait(&mut f, &q, "0123456789abcdef", SINCE), (1, "GitHub rate limited #42's last merge queue read, 1s into the wait, so its state is unread: re-run agent-land to wait again, or read its merge_group run".into()));
        assert!(f.stamps.is_empty());
    }

    #[test]
    fn a_wait_that_times_out_queued_stamps_the_stall() {
        let mut f = fake(vec![]);
        let (rc, line) = run_wait(&mut f);
        assert_eq!(rc, 1);
        assert_eq!(line, "#42 is still in main's merge queue after 60s: re-run agent-land to wait again, or read its merge_group run");
        assert_eq!(f.stamps, ["0123456789abcdef"]);
        assert!(f
            .said
            .contains(&"merge: #42 still in main's merge queue after 50s".to_string()));
    }

    #[test]
    fn a_wait_past_its_handoff_exits_6_queued_and_stamps_the_stall() {
        let q = Q {
            handoff: Some(3),
            ..Q42
        };
        let mut f = fake(vec![]);
        assert_eq!(
            wait(&mut f, &q, "0123456789abcdef", SINCE),
            (6, String::new())
        );
        assert_eq!((f.sleeps, f.stamps.len()), (2, 1));
        // only a read of the PR still queued hands off: a merge, a rate limit and a lost read do not
        let mut f = fake(vec![
            err("GraphQL: API rate limit already exceeded"),
            err("read: connection reset by peer"),
            err("HTTP 502"),
            ok(&answer(r#"{"state":"MERGED"}"#)),
        ]);
        assert_eq!(wait(&mut f, &q, "0123456789abcdef", SINCE).0, 0);
        assert!(f.stamps.is_empty());
    }

    #[test]
    fn a_landing_already_past_its_handoff_hands_off_at_the_first_read() {
        let at = |a: &[&str]| handoff_at(&Call::parse(&strs(a), &[]).unwrap());
        assert_eq!(at(&["pr-merge"]), Ok(None));
        assert_eq!(at(&["pr-merge", "--handoff", "2100"]), Ok(Some(2100)));
        assert_eq!(at(&["pr-merge", "--handoff", "-100"]), Ok(Some(0)));
        assert!(at(&["pr-merge", "--handoff", "soon"]).is_err());
    }

    #[test]
    fn a_network_error_is_read_again_and_any_other_error_fails_naming_gh() {
        let mut f = fake(vec![
            err("read: connection reset by peer"),
            ok(&answer(r#"{"state":"MERGED"}"#)),
        ]);
        assert_eq!(run_wait(&mut f).0, 0);
        let mut f = fake(vec![err(
            "shell-init: x\nHTTP 401: Bad credentials (https://api.github.com/graphql)\n",
        )]);
        assert_eq!(run_wait(&mut f), (1, "reading #42's merge queue entry: HTTP 401: Bad credentials (https://api.github.com/graphql)".into()));
    }

    #[test]
    fn the_entry_is_queued_or_armed_only_while_the_pr_is_open() {
        let v = |pr: &str| entry_verdict(&answer(pr));
        let e = |id: &str, queued: bool, armed: bool| {
            Some(Entry {
                id: id.into(),
                queued,
                armed,
            })
        };
        assert_eq!(
            v(r#"{"id":"PR_kw42","state":"OPEN","isInMergeQueue":true,"autoMergeRequest":null}"#),
            e("PR_kw42", true, false)
        );
        // #6752's read, 2026-12-22: armed by a run that ended, in no queue
        assert_eq!(
            v(
                r#"{"id":"PR_kw42","state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"2026-12-22T06:29:43Z"}}"#
            ),
            e("PR_kw42", false, true)
        );
        assert_eq!(
            v(r#"{"id":"PR_kw42","state":"OPEN","isInMergeQueue":false}"#),
            e("PR_kw42", false, false)
        );
        assert_eq!(
            v(
                r#"{"id":"PR_kw42","state":"MERGED","isInMergeQueue":true,"autoMergeRequest":{"enabledAt":"x"}}"#
            ),
            e("", false, false)
        );
        // An answer that does not say, or names no id to act on, is no answer.
        assert_eq!(v(r#"{"id":"PR_kw42","state":"OPEN"}"#), None);
        assert_eq!(
            v(r#"{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"x"}}"#),
            None
        );
        assert_eq!(v("null"), None);
        assert_eq!(entry_verdict("not json"), None);
    }

    #[test]
    fn the_graphql_repo_is_the_pr_urls_else_repo() {
        let pr = |pr_ref: &str, repo: &str| Pr {
            n: "42".into(),
            repo: repo.into(),
            fj: String::new(),
            pr_ref: pr_ref.into(),
        };
        assert_eq!(nwo(&pr("o/r#42", "x/y")), ("o".into(), "r".into()));
        assert_eq!(nwo(&pr("", "x/y")), ("x".into(), "y".into()));
    }

    #[test]
    fn each_op_takes_its_own_flags_and_words() {
        assert!(takes("pr-merge", "--queue") && takes("pr-merge", "--pr-ref"));
        assert!(!takes("pr-queue-wait", "--queue"));
        assert!(takes("pr-merge", "--handoff") && !takes("pr-queue-wait", "--handoff"));
        assert!(takes("pr-merge", "--since") && !takes("pr-queue-wait", "--since"));
        assert!(!takes("pr-dequeue", "--wait"));
        assert!(takes("pr-disarm", "--base") && !takes("pr-disarm", "--wait"));
        assert!(!takes("queue-stall-stamp", "--pr"));
        let c = Call::parse(&strs(&["pr-dequeue", "--", "x"]), &[]).unwrap();
        assert!(dispatch(&c).is_err());
        let c = Call::parse(
            &strs(&[
                "queue-stall-stamp",
                "--base",
                "main",
                "--busy",
                "75",
                "--tries",
                "1",
                "--",
                "abc",
            ]),
            &[],
        )
        .unwrap();
        // no item stamps nothing and reads no remote
        assert_eq!(dispatch(&c), Ok(0));
    }
}
