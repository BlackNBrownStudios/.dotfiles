//! A GitHub base's merge queue: the merge that enqueues a PR and ends once the queue holds it, and the writes that take a
//! PR out of it or off its auto-merge. These are functions the landing calls (`gate::writes`), each on its PR (`pr::Pr`).
//! Each exits 0, 1 or 3 (a conflict); `merge` adds QUEUED. Progress lines go to stdout, which the caller sends to its
//! stderr; a verdict, a refusal and a failed write go to stderr, where the caller reads its last line.
//! - `merge HEAD`: merge pinned to HEAD, the full sha (Forgejo answers 409 to a short one), as `Merge` asks. With
//!   `queue` (a GitHub base with a merge queue, which the landing's branch policy says) it enqueues the PR (`gh pr
//!   merge --auto`, pinned the same way; with `first`, an urgent item's, `jump`) and returns once a read finds it in the queue (`entered`): no session waits for
//!   the queue, and dispatch records the merge or owns a PR the queue drops (`headred::standing`, dispatch/parked.rs). A
//!   human's `admin` landing bypasses the queue, as GitHub lets it, so a landing never asks `queue` with it. A fork head
//!   is never enqueued, nor a `--merge` (gate_op merge-method's): the queue squashes by its rule and would flatten the
//!   parent that `--merge` keeps, nor a head the queue already removed on failed checks since its push (`headred`).
//! - `dequeue`: a PR in its base's merge queue taken out of it, for a push to its head; `drop_failed`, for the failed
//!   review an item posted.
//! - `disarm`: an open PR's auto-merge taken off, its queue entry left.
//! - `entry`: the PR's node id and whether it is queued and armed.

use super::cli::NO_ANSWER;
use super::plumb::lastline;
use super::pr::{fj_send, gh, pause, Pr};
use fleet_base::call::{emit, strs};
use fleet_base::json::{self, Value};

/// A conflict with the base: agent-land exits 3 on it as queue_conflict's exit (gate_op merge-conflicted).
const CONFLICT: i32 = 3; // mechanism: agent-land's exit for a conflict with the base
/// GitHub's refusal of a merge whose base moved while it ran. gh merges over GraphQL, so its error has these words and
/// no HTTP status.
const BASE_MOVED: &str = "Base branch was modified"; // mechanism: GitHub's wording
/// GitHub sends no event when it has worked a PR's mergeable state out again after another merge, so a merge it refused
/// meanwhile is tried again after this wait.
pub(super) const MERGE_WAIT_S: u64 = 5; // mechanism: the pace of that retry

/// The PR is in its base's merge queue, which merges it with no session.
pub(super) const QUEUED: i32 = 6; // mechanism: agent-land's exit for a landing that ends with its PR still to merge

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

const ENTRY_QUERY: &str = "query($o: String!, $r: String!, $n: Int!) { repository(owner: $o, name: $r) { pullRequest(number: $n) { id state mergeable isInMergeQueue mergeQueueEntry { jump position } autoMergeRequest { enabledAt } } } }";

/// What GitHub may merge of the PR with no agent-land run: a queue entry, or an armed auto-merge,
/// which queues it once its checks pass. Neither for a PR not OPEN.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Entry {
    pub(super) id: String,
    pub(super) queued: bool,
    armed: bool,
    /// Queued by a jump, or with nothing ahead of it: a move to the front gains it nothing.
    front: bool,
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
    let place = p.at("mergeQueueEntry");
    let front = queued && (place.at("jump").truthy() || place.at("position").as_f64() == Some(1.0));
    (!id.is_empty() || !(queued || armed)).then_some(Entry {
        id,
        queued,
        armed,
        front,
    })
}

/// The PR's entry now; a failed read is Err with gh's error or the answer.
pub(super) fn entry(pr: &Pr) -> Result<Entry, String> {
    let out = graphql(pr, ENTRY_QUERY)?;
    entry_verdict(&out).ok_or(out)
}

/// How dequeue's line starts once it took the PR out, which the landing reads to mark the item (run/base.rs).
pub(super) const TOOK: &str = "fetch: took #";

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

/// An open PR's auto-merge (`gh pr merge --auto`, armed by this run or an earlier one)
/// is taken off. agent-land's exit trap calls it when a run ends with the PR unmerged, a dequeue's run
/// included: GitHub keeps auto-merge across a push, so the lander's next push was queued once its checks
/// passed with no agent-land gate run on it (#6708, armed by a run that exited 3, ar-11115). A PR in the
/// queue keeps its entry: a run gated that head, and GitHub refuses a push to it. Exit 1, with the hand
/// step, when the read failed or the auto-merge is still set.
pub(super) fn disarm(pr: &Pr, base: &str) -> i32 {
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

/// The GitHub PR `<owner>/<repo>#<n>`.
fn github_pr(pr_ref: &str) -> Result<Pr, String> {
    let (repo, n) = pr_ref.rsplit_once('#').ok_or("no <owner>/<repo>#<n>")?;
    Ok(Pr {
        n: n.into(),
        repo: repo.into(),
        fj: String::new(),
        pr_ref: pr_ref.into(),
    })
}

/// Whether the GitHub PR `<owner>/<repo>#<n>` waits in its base's merge queue; a failed read is Err with its last line.
pub(crate) fn in_queue(pr_ref: &str) -> Result<bool, String> {
    entry(&github_pr(pr_ref)?)
        .map(|e| e.queued)
        .map_err(|out| lastline(&out).to_string())
}

/// A PR in its GitHub base's merge queue (an earlier run's enqueue) is taken out of it
/// (dequeuePullRequest) before catch_up merges the base into its head, and on queue_conflict's exit 3:
/// GitHub refuses any push to a queued PR's branch (GH006), both catch_up's own push and the lander's
/// push of a resolved conflict (#5689, ar-9376). A conflicting head is dequeued too: it needs that
/// push, and cannot merge from the queue. Exit 1 only when the PR is still queued after a failed
/// dequeue, naming the hand step; a failed read says the hand step and exits 0, as the PR may not be
/// queued at all. Called only on a GitHub base with a merge queue.
pub(super) fn dequeue(pr: &Pr, base: &str) -> i32 {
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
            emit(format!("{TOOK}{n} out of {base}'s merge queue, since GitHub refuses a push to a queued PR's head; the landing enqueues it again once its checks pass"));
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

/// The most reads `drop_failed` and `entered` make, one per QUEUE_POLL.
const ENTRY_READS: u32 = 5; // mechanism: bounds the re-reads GitHub's missing event forces

/// The PR whose review BY just failed leaves its base's merge queue, and an
/// auto-merge that would enqueue it later is cleared. The queue reads required checks, never the `review`
/// status, so a PR enqueued past validate_gate would merge on a failed review (#6935 sat at the head of
/// main's queue with review=failure until a hand dequeue, ar-11467). It is out once a read shows neither
/// after a read that did or cleared them: isInMergeQueue can lag the enqueue, and GitHub sends no event for
/// it. A failed read or write (a rate limit, a lost network) is tried again, up to ENTRY_READS. Returns where
/// the PR stands for the author item's note, which dispatch prints: None when it is out, else that it merged or still
/// can.
pub(super) fn drop_failed(pr: &Pr, base: &str, by: &str, poll: u64) -> Option<String> {
    let n = &pr.n;
    let (mut err, mut seen) = (String::new(), false);
    for i in 0..ENTRY_READS {
        if i > 0 {
            pause(poll);
        }
        let read = graphql(pr, ENTRY_QUERY);
        if read.as_ref().is_ok_and(|out| merged(out)) {
            return Some(format!("#{n} MERGED into {base} before it could leave the merge queue, its review failed: revert it or land the fix"));
        }
        let Some(Entry {
            id, queued, armed, ..
        }) = read.as_ref().ok().and_then(|out| entry_verdict(out))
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

/// Whether an entry read's answer names the PR merged.
fn merged(out: &str) -> bool {
    json::parse(out).is_some_and(|ans| pull(&ans).at("state").as_str() == Some("MERGED"))
}

/// Whether the enqueue of PR took: QUEUED once a read finds it in BASE's queue, 0 when the queue merged it already,
/// CONFLICT for a head that conflicts with BASE (GitHub never enqueues one, though its auto-merge stays set: #6146,
/// ar-10351). isInMergeQueue can lag the enqueue and GitHub sends no event for it, so this reads up to ENTRY_READS
/// times, a POLL apart; a PR still out of the queue then is no landing, since a run that ends on an armed PR leaves
/// GitHub to merge a later push no run gated. One whose last read failed was enqueued all the same, so it is QUEUED and
/// dispatch reads where it stands: a rate limit is no failed landing.
fn entered(pr: &Pr, base: &str, poll: u64) -> (i32, String) {
    let n = &pr.n;
    let mut unread = None;
    for i in 0..ENTRY_READS {
        if i > 0 {
            pause(poll);
        }
        let out = match graphql(pr, ENTRY_QUERY) {
            Ok(out) => out,
            Err(e) => {
                unread = Some(lastline(&e).to_string());
                continue;
            }
        };
        let ans = json::parse(&out).unwrap_or(Value::Null);
        let p = pull(&ans);
        match p.at("state").as_str() {
            Some("MERGED") => return (0, String::new()),
            Some("CLOSED") => return (NO_ANSWER, format!("#{n} was closed while in {base}'s merge queue: reopen it and re-run agent-land, or drop the item")),
            _ => {}
        }
        if p.at("isInMergeQueue").truthy() {
            return (QUEUED, String::new());
        }
        if p.at("mergeable").as_str() == Some("CONFLICTING") {
            return (CONFLICT, format!("#{n} never entered {base}'s merge queue: its head conflicts with {base} (mergeable CONFLICTING), and GitHub never enqueues a conflicting PR; merge origin/{base} in, resolve, push, then re-run agent-land"));
        }
        unread = None;
    }
    if let Some(why) = unread {
        emit(format!("merge: #{n} was enqueued, and whether {base}'s merge queue holds it could not be read ({why}): dispatch reads it on its next pass"));
        return (QUEUED, String::new());
    }
    (NO_ANSWER, format!("#{n} did not enter {base}'s merge queue in {ENTRY_READS} reads: GitHub reads it out of the queue, so a requirement is unmet; see gh pr checks {n}, then re-run agent-land"))
}

/// How `jump`'s line starts once it put the PR first, which the landing reads to mark the item (run/main.rs).
pub(super) const FIRST: &str = "merge: queued first (urgent): #";

/// A step of `jump` the landing marks the item by: LINE on stdout, which shows live and is not kept, and on stderr, which
/// the landing reads.
fn mark(line: String) {
    eprintln!("{line}");
    emit(line);
}

/// The PR put at the front of BASE's queue, pinned to HEAD: an urgent item's enqueue. Its queue run tests it like any
/// other. One queued behind others is taken out first, since GitHub moves no entry; one at the front already stays, so
/// a re-run restarts no build. One GitHub will not let go keeps its place, and `entered` reads where it stands. False
/// when GitHub refuses the jump, as it does while a required check is pending: the caller then queues the PR as any
/// other, so a failed move never leaves it out of the queue.
fn jump(pr: &Pr, base: &str, head: &str) -> bool {
    let n = &pr.n;
    let refused = |out: String| {
        emit(format!("merge: #{n} could not be put first in {base}'s merge queue ({}), so it is queued as any other PR", lastline(&out)));
        false
    };
    let e = match entry(pr) {
        Ok(e) => e,
        Err(out) => return refused(out),
    };
    if e.front {
        emit(format!(
            "merge: #{n} is at the front of {base}'s merge queue already"
        ));
        return true;
    }
    if e.id.is_empty() {
        return true; // merged or closed since the checks
    }
    if e.queued {
        if let Err(out) = mutate(pr, &e.id, DEQUEUE) {
            emit(format!("merge: #{n} could not be moved to the front of {base}'s merge queue ({}), so it keeps its place", lastline(&out)));
            return true;
        }
        mark(format!(
            "{TOOK}{n} out of {base}'s merge queue, to put it back first"
        ));
    }
    // An auto-merge left armed would queue it again behind the others.
    if e.armed {
        if let Err(out) = mutate(pr, &e.id, DISARM) {
            emit(format!(
                "merge: #{n}'s auto-merge was not taken off ({})",
                lastline(&out)
            ));
        }
    }
    let first = format!(
        "enqueuePullRequest(input: {{pullRequestId: $id, jump: true, expectedHeadOid: \"{head}\"}})"
    );
    match mutate(pr, &e.id, &first) {
        Ok(_) => mark(format!("{FIRST}{n} into {base}")),
        Err(out) => return refused(out),
    }
    true
}

/// A merge as the landing asks it.
pub(super) struct Merge<'a> {
    /// gh's `--squash`, `--merge` or `--rebase`.
    pub(super) method: &'a str,
    pub(super) base: &'a str,
    /// Through the base's merge queue.
    pub(super) queue: bool,
    /// At the front of that queue.
    pub(super) first: bool,
    /// The head is on a fork.
    pub(super) cross: bool,
    /// The human's landing, past the queue.
    pub(super) admin: bool,
    /// The cadence of the reads that find the PR in the queue, seconds.
    pub(super) poll: u64,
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

/// The merge of PR at HEAD as M asks: its exit and verdict line, empty when gh's own output says it.
pub(super) fn merge(pr: &Pr, head: &str, m: &Merge) -> (i32, String) {
    let (n, base, method) = (&pr.n, m.base, m.method);
    let mut a = strs(&["pr", "merge", n]);
    a.extend(pr.r());
    a.push(method.to_string());
    if m.queue {
        // A queue run carries no head repo for tests.yml's routing, so a fork's code would run on the
        // home pool; tests.yml's queue-guard refuses it there too.
        if m.cross {
            return (NO_ANSWER, format!("#{n}'s head is on a fork, and the merge queue would run its code on the home pool: a fork PR merges only by the human's --admin landing"));
        }
        if method == "--merge" {
            return (NO_ANSWER, format!("#{n} must land as a merge commit, and {base}'s merge queue squashes every PR: a merge-commit landing goes by the human's --admin"));
        }
        if let Some(line) = headred::refusal(pr, base, head) {
            return (NO_ANSWER, line);
        }
        a.extend(strs(&["--auto", "--match-head-commit", head]));
        let jumped = m.first && jump(pr, base, head);
        if !jumped {
            if let Err(out) = gh_text(&a, pr) {
                return (failed(out), String::new());
            }
        }
        return entered(pr, base, m.poll);
    }
    if !pr.fj.is_empty() {
        let rc = fj_send(
            &pr.fj,
            "POST",
            &format!("pulls/{n}/merge"),
            &fj_merge_body(method, head),
        );
        return (rc, String::new());
    }
    if m.admin {
        a.push("--admin".into());
    }
    a.extend(strs(&["--match-head-commit", head]));
    let mut done = gh_text(&a, pr);
    if matches!(&done, Err(out) if out.contains(BASE_MOVED)) {
        emit(format!("merge: {base} moved while #{n} merged, so GitHub refused it: trying once more in {MERGE_WAIT_S}s"));
        pause(MERGE_WAIT_S);
        done = gh_text(&a, pr);
    }
    match done {
        Ok(_) => (0, String::new()),
        Err(out) => (failed(out), String::new()),
    }
}

#[cfg(test)]
pub(crate) mod enqueue;
pub(crate) mod headred;
#[cfg(test)]
mod writes;

#[cfg(test)]
mod tests {
    use super::*;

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

    fn answer(pr: &str) -> String {
        format!(r#"{{"data":{{"repository":{{"pullRequest":{pr}}}}}}}"#)
    }

    #[test]
    fn the_entry_is_queued_or_armed_only_while_the_pr_is_open() {
        let v = |pr: &str| entry_verdict(&answer(pr));
        let e = |id: &str, queued: bool, armed: bool| {
            Some(Entry {
                id: id.into(),
                queued,
                armed,
                front: false,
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
}
