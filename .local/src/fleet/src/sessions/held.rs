//! `close --self` from the state document instead of a pass: on a fleet worker from the row the lease
//! holder pushed (driver/publish.rs), and on the holder from its own last tick. The row can be a minute
//! old, so what this machine knows better is read again here and put into the row before its verdict.

use super::bucket;
use super::conf::Conf;
use super::driver::{self, Scratch};
use super::tail::RUNS;
use super::views::{self, str_val, Shown};
use super::{close, git, gitfacts, probes, proof, prs, wakes};
use crate::checkout_work;
use crate::hosts;
use fleet_base::clock::now;
use fleet_base::json::{self, Value};
use std::path::Path;

/// Another machine holds the fleet lease and this one is a fleet worker:
/// the lease holder has pushed it the state document (`written_by` set), or the roster lists it. Its own
/// pass reads no PR store and no run ledger, so a row it builds is blind and close --self would never
/// approve. With no holder known it reads its own state: the roster lists every lease peer, and
/// a lapsed lease must not leave the usual holder waiting on a push nobody sends.
pub fn on_worker(state: &Path) -> bool {
    if !hosts::lease_elsewhere() {
        return false;
    }
    let pushed = std::fs::read_to_string(state).ok();
    let pushed = pushed.and_then(|t| json::parse(&t));
    let me = hosts::this_host();
    pushed.is_some_and(|d| d.at("written_by").truthy())
        || hosts::roster()
            .iter()
            .any(|h| h.at("name").as_str() == Some(&me))
}

/// This session's verdict from the lease holder's row, through the one close chain with `me` asking. A
/// document older than FLEET_STATE_STALE_SECS, or none, or no row for this session yet, is a wait: a
/// stale row is not this session's state. What the checkout holds now (dirty files, files off the default
/// branch) is read here, where it is, and added as the blockers the row lacks: work begun after the
/// holder's last read must not read as nothing to land. The holder reads no worker's transcript, so what
/// will wake this session is read here too.
pub fn close_self(conf: &Conf, me: &str, live: &[Value]) -> Shown {
    match self_row(conf, me, live) {
        Ok(row) => views::close_report(&row),
        Err(wait) => wait,
    }
}

/// The row `close_self` reports on, or what it says in its place.
fn self_row(conf: &Conf, me: &str, live: &[Value]) -> Result<Value, Shown> {
    let mut row =
        views::holder_row(&conf.state, me, conf.stale_secs(), now()).map_err(Shown::said)?;
    let cwd = row.at("cwd").text();
    let (mut dirty, mut ahead) = (0, 0);
    if Path::new(&cwd).is_dir() && git::git_ok(&cwd, &["rev-parse", "--git-dir"]) {
        let base_of = |d: &str| git::remote_base(d, "");
        let base = base_of(&cwd);
        (dirty, ahead) = gitfacts::unlanded_here(&cwd, &base, base_of);
        let open;
        (row, open) = pr_now(conf, row, &cwd, &base).map_err(Shown::said)?;
        if let Some(pr) = open.filter(|_| ahead > 0) {
            ahead = beyond_pr(&cwd, ahead, &git::canonical_remote(&cwd, ""), &pr);
        }
    }
    let mut row = items_now(row, me);
    if let Some(head) = failed_review_now(&mut row, ahead) {
        ahead = beyond_reviewed(&mut row, &cwd, ahead, &head);
    }
    left_here(&mut row, dirty, ahead);
    if let Some(wake) = wake_of(live, me) {
        row.put("wake", str_val(&wake));
    }
    let cfg = conf.verdict(me).map_err(|why| Shown {
        err: vec![format!("fleet-sessions: {why}")],
        code: 1,
        ..Shown::default()
    })?;
    close::add(&mut row, &cfg);
    Ok(row)
}

/// close --self on the lease holder, answered from this machine's own tick through `close_self`'s re-reads,
/// but only when that says now. Any other answer is None, and the caller runs the fresh collect, about 10 s
/// and a whole queue listing (ar-7707). The row is up to a tick old and errs toward keeping (a phase ticked
/// or a PR merged since reads open there), so only its now is taken: a now from it is the one a worker gets.
/// A tick that could not read a source (`unreadable`) kept its rows' last cells, so it answers nothing.
pub fn ticked(conf: &Conf, me: &str, live: &[Value]) -> Option<Shown> {
    let doc = json::parse(&std::fs::read_to_string(&conf.state).ok()?)?;
    if !doc.at("unreadable").items().is_empty() {
        return None;
    }
    only_now(close_self(conf, me, live))
}

/// The verdict when it says now, the one word `ticked` takes from a row up to a tick old.
fn only_now(s: Shown) -> Option<Shown> {
    (s.code == 0).then_some(s)
}

/// What will wake session `me` by itself, in words, from the transcript and start its `live` row names.
fn wake_of(live: &[Value], me: &str) -> Option<String> {
    let s = live
        .iter()
        .find(|r| r.at("session_id").as_str() == Some(me))?;
    let tx = probes::transcript(s.at("transcript").as_str()?)?;
    let live = wakes::pending_wakes(&tx, &s.at("started_at").text(), now() as f64);
    wakes::wake_phrase(&live.join("\n")).filter(|w| !w.is_empty())
}

fn blockers(row: &Value) -> Vec<String> {
    row.at("blockers").items().iter().map(Value::text).collect()
}

fn set_blockers(row: &mut Value, b: &[String]) {
    row.put(
        "blockers",
        Value::Arr(b.iter().map(|b| str_val(b)).collect()),
    );
}

/// `row` with the work this checkout holds as blockers, each where the row names none of its kind.
fn left_here(row: &mut Value, dirty: usize, ahead: usize) {
    let mut b = blockers(row);
    for (n, kind, what) in [
        (dirty, "dirty file", "dirty file(s) here"),
        (
            ahead,
            "not on the default branch",
            "file(s) not on the default branch here",
        ),
    ] {
        if n > 0 && !b.iter().any(|b| b.contains(kind)) {
            b.push(format!("{n} {what} since the lease holder last read"));
        }
    }
    set_blockers(row, &b);
}

/// How many of the `ahead` files off the default branch the open PR `found` (its store row) does not hold:
/// the fewest off its head, read from the store's oid and from `remote`'s branch of it, which a push from
/// here moves first. A PR handed to another item leaves the holder's row with no blocker, and its pushed
/// files read as work left here (ar-13453: dotfiles#7964). A head this clone lacks or cannot compare says nothing, so all stay.
fn beyond_pr(dir: &str, ahead: usize, remote: &str, found: &str) -> usize {
    let pushed = format!("refs/remotes/{remote}/{}", fleet_base::field(found, 0));
    [fleet_base::field(found, 4), &pushed]
        .into_iter()
        .filter(|head| gitfacts::has_commit(dir, head))
        .filter_map(|head| checkout_work::ahead_proven(dir, head))
        .fold(ahead, usize::min)
}

const NO_PR: &str = ", no PR";

/// The row with its PR read again from this machine's own PR store, or the line to wait on. The holder's
/// store is its own and polled, so a PR agent-land merged here a minute ago still reads "open, CI PENDING"
/// in its row for up to a poll (ar-5947: eleven reports, ar-2786 fixed only the holder's own pass), or
/// reads no PR at all: a Forgejo PR the holder's store had not listed left "N file(s) not on the default
/// branch, no PR" after the landing (hc-1550: home-config#1996). The store reads the forge first (a close
/// --self pass). An OPEN PR is looked up by number in the row's checkout; a row with a "no PR" blocker by
/// the checkout's branch, newest first (never the default branch). A store that cannot be read is a wait
/// for the first, never the holder's stale OPEN; a PR the store does not list (no origin, an unlisted
/// repo) or still reads open, or a no-PR row it cannot answer for, keeps the holder's row, which keeps the
/// session. The lookup is in the cwd's repo only: a worker row's PR is always its checkout's. With the row
/// comes the store row of its PR while that is open (`beyond_pr`).
fn pr_now(
    conf: &Conf,
    row: Value,
    cwd: &str,
    base: &str,
) -> Result<(Value, Option<String>), String> {
    let pr = Some(row.at("pr").text()).filter(|p| agent_core::digits(p));
    let (by_number, key) = match pr {
        Some(_) if row.at("pr_state").as_str() != Some("OPEN") => return Ok((row, None)),
        Some(pr) => (true, pr),
        // Only a row that says it has no PR, on a branch that is not the default one (an unresolved base reads nothing).
        None => {
            let branch = agent_core::forge::remote::git(cwd, &["branch", "--show-current"])
                .unwrap_or_default();
            let branch = branch.trim().to_string();
            let says_none = blockers(&row).iter().any(|b| b.ends_with(NO_PR));
            let on_base = crate::text::after_slash(base) == branch;
            if base.is_empty() || branch.is_empty() || on_base || !says_none {
                return Ok((row, None));
            }
            (false, branch)
        }
    };
    let scratch = Scratch::new()?;
    let cache = scratch.0.to_string_lossy();
    let pass = conf.pass(&cache, "", true)?;
    let rows = gitfacts::all_rows(&pass, cwd).unwrap_or_default();
    // Only a failed refresh or PR list read is a wait: a merge queue or bases file does not touch the PR's state.
    let failed = std::fs::read_to_string(pass.file("unreadable")).unwrap_or_default();
    let store = |l: &str| l.starts_with("PR store refresh (") || l.starts_with("PR store (");
    if failed.lines().any(store) {
        return match by_number {
            true => Err(driver::unread(
                "worker",
                &failed,
                &format!(" for PR #{key}"),
            )),
            false => Ok((row, None)),
        };
    }
    let Some(found) = store_row(&rows, by_number, &key) else {
        return Ok((row, None));
    };
    // A branch name can be reused: the PR found by it is this work's only when its head is in HEAD.
    if !by_number && !prs::is_ancestor(cwd, fleet_base::field(found, 4), "HEAD") {
        return Ok((row, None));
    }
    let open = (fleet_base::field(found, 2) == "OPEN").then(|| found.clone());
    Ok((settled(row, found, by_number, &conf.rule()?)?, open))
}

/// The store's row of PR number `key`, or of the newest PR of branch `key`.
fn store_row<'a>(rows: &'a [String], by_number: bool, key: &str) -> Option<&'a String> {
    let cell = usize::from(by_number); // a store row's branch, then its number
    rows.iter().find(|r| fleet_base::field(r, cell) == key)
}

/// `row` once its PR reads as the store row `found`: a MERGED or CLOSED one replaces the row's open-PR and
/// no-PR blockers with what `bucket::settled_pr_blockers` says for that state; files after the merge stay held by
/// the "not on the default branch" blocker `left_here` adds. Any other state keeps the row.
fn settled(
    mut row: Value,
    found: &str,
    by_number: bool,
    rule: &bucket::Rule,
) -> Result<Value, String> {
    let cell = |i| Some(fleet_base::field(found, i)).filter(|c| !c.is_empty());
    let (pr, state) = (cell(1).unwrap_or("-"), cell(2).unwrap_or("-"));
    let ci = cell(3).unwrap_or("-");
    if !matches!(state, "MERGED" | "CLOSED") {
        return Ok(row);
    }
    let why = bucket::settled_pr_blockers(pr, state, ci, rule);
    let gone = |b: &str| {
        let left = b.strip_prefix(&format!("PR #{pr} "));
        left.is_some_and(|l| l.starts_with("open") || l.starts_with("failed validation"))
            || (!by_number && b.ends_with(NO_PR))
            // A merge settles the plan-less "nothing merged" reason too (work_blockers' merged); a close without one does not.
            || (state == "MERGED"
                && matches!(
                    b.strip_suffix(" and nothing merged"),
                    Some("no plan file" | "plan has no ## Phases checklist")
                ))
    };
    let mut b = blockers(&row);
    b.retain(|b| !gone(b));
    b.extend(why.split("; ").filter(|w| !w.is_empty()).map(String::from));
    row.put("pr", str_val(pr));
    row.put("pr_state", str_val(state));
    row.put("ci", if ci == "-" { Value::Null } else { str_val(ci) });
    set_blockers(&mut row, &b);
    Ok(row)
}

/// The slug of an item blocker that comes from an item running in this session (item_of's own:).
fn item_of(b: &str) -> Option<&str> {
    let of = |tail: &str| b.strip_prefix("its item ")?.strip_suffix(tail);
    let failed = || {
        let (slug, pr) = of(" closed without merging")?.split_once(" failed: its PR ")?;
        (!pr.is_empty() && !pr.contains(' ')).then_some(slug)
    };
    close::close_item(b)
        .or_else(|| close::probe_item(b).map(|(slug, _)| slug))
        .or_else(|| of(RUNS)?.strip_suffix(' '))
        .or_else(failed)
        .or_else(|| close::ask_item(b).map(|(slug, _)| slug))
        .filter(|s| !s.is_empty() && !s.contains(' '))
}

/// The row without an item blocker whose item this machine's queue no longer reads running here.
/// agent-land moves the item done here, `agent-queue move <slug> queued` requeues it (an item parked on an
/// ask is queued with an ask: tag), while the holder reads the queue store only once it has synced, so its
/// row still held the session on the item it had just closed (hc-1550: hc-1547 after home-config#1996),
/// requeued (ar-8986: ar-8865) or parked on an ask (ar-8936: verify-tr-605-3-t2 moved its item off running
/// and close --self still read it running here). The slug alone decides: slugs are unique queue ids. A read
/// that fails keeps the blocker. An item that waited on an ask is read against the ask store here too (asks_now).
fn items_now(mut row: Value, me: &str) -> Value {
    let host = hosts::this_host();
    let mut b = blockers(&row);
    b.retain(|b| {
        let show = |slug: &str| crate::queue::TOOL.call(&["show", slug, "--json"]).run().out;
        still_held(b, &host, me, show)
    });
    if b.iter().any(|b| close::ask_item(b).is_some()) {
        let open = agent_core::asks::pending_all(&agent_core::asks::root(), now() as u64);
        asks_now(&mut b, &open.into_iter().map(|a| a.id).collect::<Vec<_>>());
    }
    set_blockers(&mut row, &b);
    row
}

/// The blocker `b` still holds this session: it names no item, or one `show` reads running here or cannot read.
fn still_held(b: &str, host: &str, me: &str, show: impl Fn(&str) -> String) -> bool {
    let Some(slug) = item_of(b) else { return true };
    json::parse(&show(slug)).is_none_or(|item| runs_here(&item, host, me))
}

/// The row of a reviewer that failed its PR, read against this machine's queue (`failed_review`). A row with
/// no blocker and no file off the default branch has nothing to settle, so it costs no queue read.
fn failed_review_now(row: &mut Value, ahead: usize) -> Option<String> {
    if ahead == 0 && blockers(row).is_empty() {
        return None;
    }
    let slug = row.at("item").at("slug").as_str()?.to_string();
    let shown = crate::queue::TOOL.call(&["show", &slug, "--json"]).run();
    failed_review(row, &slug, &shown.out)
}

/// The head the row's item `slug` (its queue record `shown`) reviewed, when it is a validate item done with a
/// fail verdict; the row then loses the blockers of the PR it reviewed and of a plan it never had. The PR is
/// its author's to fix, as the holder's own pass reads it (landing::pr_not_here), but the holder's row is up to
/// a tick behind the verdict, and the reviewer's detached HEAD names no branch to find the PR by, so its author's
/// files read as work left here (ar-13506: validate-pmp-614-d6b500a3).
fn failed_review(row: &mut Value, slug: &str, shown: &str) -> Option<String> {
    let item = json::parse(shown)?;
    if item.at("state").as_str() != Some("done") || !proof::validate_failed_here(shown, slug) {
        return None;
    }
    let (_, n) = item.at("review_pr").as_str()?.rsplit_once('#')?;
    let pr = format!("PR #{n} ");
    let mut b = blockers(row);
    b.retain(|b| {
        !(b.starts_with(&pr)
            || b.starts_with("no plan file and ")
            || b == "its plan file is missing")
    });
    set_blockers(row, &b);
    Some(item.at("verdict_head").text())
}

/// How many of the `ahead` files off the default branch are beyond the `head` a failed reviewer read. That count
/// replaces the holder's own, which takes in the author's files once a push after the verdict moves the PR's head
/// off this HEAD. A head this clone lacks or cannot compare proves nothing, so the row and count stay.
fn beyond_reviewed(row: &mut Value, dir: &str, ahead: usize, head: &str) -> usize {
    let proven = gitfacts::has_commit(dir, head).then(|| checkout_work::ahead_proven(dir, head));
    let Some(n) = proven.flatten() else {
        return ahead;
    };
    let mut b = blockers(row);
    // Another repo's blocker starts "unlanded work in <dir>: ", so only this checkout's starts with its count.
    b.retain(|b| {
        b.strip_suffix(" file(s) not on the default branch, no PR")
            .is_none_or(|n| !agent_core::digits(n))
    });
    set_blockers(row, &b);
    ahead.min(n)
}

/// Each item that waited on an ask no longer in `open` runs here again: the answer came after the row's tick, so
/// its work is this session's, and with no pending ask reap would fail it.
fn asks_now(b: &mut [String], open: &[String]) {
    for b in b {
        if let Some((slug, _)) = close::ask_item(b).filter(|(_, a)| !open.iter().any(|o| o == a)) {
            *b = format!("its item {slug} {RUNS}");
        }
    }
}

/// `item` is this run's: running, and its host: unset or this one, or this session the newest in its
/// sessions: (a host: that names a peer while this session still claims it last is a name that differs,
/// never a hand-off). Review, done, queued, or running on a peer host under a newer session is not. An
/// item with no state is a read that failed, so it reads as this run's.
fn runs_here(item: &Value, host: &str, me: &str) -> bool {
    let last = item.at("sessions").as_str().unwrap_or_default();
    let last = last.split(' ').rfind(|s| !s.is_empty());
    match item.at("state").as_str().unwrap_or_default() {
        "" => true,
        "running" => {
            let at = item.at("host").as_str().unwrap_or_default();
            at.is_empty() || at == host || last == Some(me)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::git_fixture::git;

    /// A commit in `dir` that adds `file`: its id.
    fn commit(dir: &str, file: &str) -> String {
        std::fs::write(Path::new(dir).join(file), file).unwrap();
        git(dir, &["add", file]);
        git(dir, &["commit", "-qm", file]);
        git(dir, &["rev-parse", "HEAD"])
    }

    fn row(blockers: &[&str]) -> Value {
        let mut r = json::parse(r#"{"pr":"7","pr_state":"OPEN","ci":"PENDING"}"#).unwrap();
        set_blockers(&mut r, &fleet_base::call::strs(blockers));
        r
    }

    fn rule() -> bucket::Rule {
        bucket::Rule {
            idle_min: 10,
            stale_min: 120,
            hung: "hung".into(),
            ended: "ended".into(),
        }
    }

    #[test]
    fn a_merged_pr_settles_its_blockers_and_an_open_one_keeps_the_row() {
        let had = [
            "PR #7 open, CI PENDING",
            "PR #70 open, CI PENDING",
            "no plan file and nothing merged",
        ];
        let merged = settled(row(&had), "b\t7\tMERGED\tPASS\tabc\t-", true, &rule()).unwrap();
        assert_eq!(blockers(&merged), ["PR #70 open, CI PENDING"]);
        assert_eq!(merged.at("pr_state").as_str(), Some("MERGED"));
        assert_eq!(merged.at("ci").as_str(), Some("PASS"));
        // a close without a merge says so, and settles no "nothing merged"
        let closed = settled(row(&had), "b\t7\tCLOSED\t-\tabc\t-", true, &rule()).unwrap();
        let left = blockers(&closed);
        assert!(left.iter().any(|b| b == had[2]), "{left:?}");
        assert!(left.iter().any(|b| b.contains("#7")), "{left:?}");
        assert!(!left.iter().any(|b| b == had[0]), "{left:?}");
        assert_eq!(closed.at("ci"), &Value::Null);
        // negative control
        let open = settled(row(&had), "b\t7\tOPEN\tPASS\tabc\t-", true, &rule()).unwrap();
        assert_eq!(blockers(&open), had);
    }

    #[test]
    fn a_pr_found_by_its_branch_settles_the_no_pr_blocker() {
        let had = ["2 file(s) not on the default branch, no PR", "1 open ask"];
        let found = "b\t9\tMERGED\tPASS\tabc\t-";
        let by_branch = settled(row(&had), found, false, &rule()).unwrap();
        assert_eq!(blockers(&by_branch), ["1 open ask"]);
        assert_eq!(by_branch.at("pr").as_str(), Some("9"));
        let by_number = settled(row(&had), found, true, &rule()).unwrap();
        assert_eq!(blockers(&by_number), had);
    }

    #[test]
    fn work_here_is_a_blocker_only_where_the_row_names_none_of_its_kind() {
        let mut r = row(&["3 dirty file(s): a, b, c"]);
        left_here(&mut r, 2, 4);
        assert_eq!(
            blockers(&r),
            [
                "3 dirty file(s): a, b, c",
                "4 file(s) not on the default branch here since the lease holder last read"
            ]
        );
        let mut clean = row(&[]);
        left_here(&mut clean, 0, 0);
        assert!(blockers(&clean).is_empty());
    }

    /// ar-13453: the holder's row of a session whose open PR another item took has no blocker.
    #[test]
    fn a_handed_off_prs_own_pushed_files_are_not_work_left_here() {
        let s = fleet_base::test_util::Scratch::new("held-beyond-pr");
        let dir = s.0.to_str().unwrap();
        let commit = |file: &str| commit(dir, file);
        git(dir, &["init", "-q", "-b", "main"]);
        let base = commit("a");
        commit("b");
        let head = commit("c");
        let left = |oid: &str| {
            let ahead = checkout_work::ahead_paths(dir, &base).len();
            let found = format!("feat/x\t7\tOPEN\tPASS\t{oid}\t-");
            let mut r = row(&[]);
            left_here(&mut r, 0, beyond_pr(dir, ahead, "origin", &found));
            blockers(&r)
        };
        let off = |n: usize| {
            vec![format!(
                "{n} file(s) not on the default branch here since the lease holder last read"
            )]
        };
        let unknown = "0123456789012345678901234567890123456789";
        assert!(left(&head).is_empty());
        // negative control: a PR head this clone lacks, and no ref of its branch, hides nothing
        assert_eq!(left(unknown), off(2));
        // nor does a head that shares no history with HEAD, or an unrelated PR's
        let orphan = git(dir, &["commit-tree", "HEAD^{tree}", "-m", "o"]);
        assert_eq!(left(&orphan), off(2));
        let tree = format!("{base}^{{tree}}");
        let other = git(dir, &["commit-tree", &tree, "-p", &base, "-m", "o"]);
        assert_eq!(left(&other), off(2));
        // a push from here moves the remote's ref before the store reads it
        git(dir, &["update-ref", "refs/remotes/origin/feat/x", &head]);
        assert!(left(unknown).is_empty());
        // a commit since the push is the one file left here
        commit("d");
        assert_eq!(left(&head), off(1));
    }

    /// ar-13506: validate-pmp-614-d6b500a3 failed platform#2104 and read keep: land it on its author's PR.
    #[test]
    fn a_reviewer_that_failed_its_pr_is_not_held_by_it() {
        let slug = "validate-pmp-614-d6b500a3";
        let item = |state: &str, verdict: &str, tags: &str| {
            format!(
                r#"{{"slug":"{slug}","state":"{state}","tags":"{tags}","verdict":"{verdict}","verdict_head":"d6b500a3","review_pr":"o/r#2104"}}"#
            )
        };
        let had = [
            "PR #2104 open, CI PENDING",
            "no plan file and nothing merged",
            "1 open ask",
            "1 dirty file(s): a",
            "PR #21 open, CI PASS",
            "unlanded work in /w/other: PR #2104 open",
        ];
        let read = |shown: &str| {
            let mut r = row(&had);
            let head = failed_review(&mut r, slug, shown);
            (head, blockers(&r))
        };
        let (head, left) = read(&item("done", "fail", "validate needs:workflow-scope"));
        assert_eq!(head.as_deref(), Some("d6b500a3"));
        assert_eq!(left, had[2..]);
        // negative controls: still running, passed, the author's own item, a read that failed
        for shown in [
            item("running", "fail", "validate"),
            item("done", "pass", "validate"),
            item("done", "fail", "fix"),
            String::new(),
        ] {
            let (head, left) = read(&shown);
            assert!(head.is_none(), "{shown}");
            assert_eq!(left, had, "{shown}");
        }
    }

    #[test]
    fn a_reviewers_detached_head_leaves_only_files_beyond_the_head_it_reviewed() {
        let s = fleet_base::test_util::Scratch::new("held-reviewed-head");
        let dir = s.0.to_str().unwrap();
        let commit = |file: &str| commit(dir, file);
        git(dir, &["init", "-q", "-b", "main"]);
        let base = commit("a");
        let reviewed = commit("b");
        git(dir, &["checkout", "-q", "--detach"]);
        let elsewhere = "unlanded work in /w/o: 3 file(s) not on the default branch, no PR";
        let held = "1 file(s) not on the default branch, no PR";
        let left = |head: &str| {
            let ahead = checkout_work::ahead_paths(dir, &base).len();
            let mut r = row(&[held, elsewhere]);
            let ahead = beyond_reviewed(&mut r, dir, ahead, head);
            left_here(&mut r, 0, ahead);
            blockers(&r)
        };
        assert_eq!(left(&reviewed), [elsewhere]);
        // negative control: no recorded head proves nothing
        assert_eq!(left(""), [held, elsewhere]);
        // a commit of the reviewer's own is the one file left here
        commit("c");
        let mut r = row(&[held]);
        let ahead = beyond_reviewed(&mut r, dir, 2, &reviewed);
        left_here(&mut r, 0, ahead);
        assert_eq!(
            blockers(&r),
            ["1 file(s) not on the default branch here since the lease holder last read"]
        );
    }

    #[test]
    fn each_blocker_of_an_own_item_names_its_slug_and_no_other_does() {
        for b in [
            "its item ar-1 is running here",
            "its item ar-1 is still open with every phase done or queued",
            "its item ar-1 waits until watch w reads OK, every phase done or queued",
            "its item ar-1 failed: its PR o/r#7 closed without merging",
            "its item ar-1 waits on ask Ab12",
        ] {
            assert_eq!(item_of(b), Some("ar-1"), "{b}");
        }
        for b in [
            "its item ar-1 is running here too",
            "its item is running here",
            "its item ar-1 failed: its PR closed without merging",
            "PR #7 open",
        ] {
            assert_eq!(item_of(b), None, "{b}");
        }
    }

    #[test]
    fn an_item_whose_ask_was_answered_since_the_tick_runs_here_again() {
        let had = [
            "open ask A1",
            "its item s waits on ask A1",
            "its item t waits on ask B2",
        ];
        let mut b = fleet_base::call::strs(&had);
        asks_now(&mut b, &fleet_base::call::strs(&["B2"]));
        assert_eq!(b, [had[0], "its item s is running here", had[2]]);
    }

    #[test]
    fn an_item_is_this_runs_while_it_runs_here_or_this_session_claims_it_last() {
        let here = |j: &str| runs_here(&json::parse(j).unwrap(), "me", "sid-1");
        assert!(here(r#"{"state":"running"}"#));
        assert!(here(
            r#"{"state":"running","host":"me","sessions":"sid-1 sid-2"}"#
        ));
        assert!(here(
            r#"{"state":"running","host":"peer","sessions":"sid-0 sid-1 "}"#
        ));
        assert!(!here(
            r#"{"state":"running","host":"peer","sessions":"sid-1 sid-2"}"#
        ));
        for s in ["review", "done", "queued"] {
            assert!(!here(&format!(r#"{{"state":"{s}"}}"#)), "{s}");
        }
        assert!(here("{}"), "a read with no state is a failed one");
    }

    #[test]
    fn a_tick_old_row_answers_only_a_now() {
        let shown = |code: i32| Shown {
            code,
            ..Shown::default()
        };
        assert_eq!(only_now(shown(0)), Some(shown(0)));
        assert_eq!(only_now(shown(1)), None);
    }

    #[test]
    fn a_pr_is_found_by_its_number_and_a_row_with_none_by_its_branch_newest_first() {
        let rows = fleet_base::call::strs(&[
            "feat/x\t9\tOPEN\tPASS\tabc\t-",
            "7\t8\tOPEN\tPASS\tabc\t-",
            "feat/x\t7\tMERGED\tPASS\tabc\t-",
        ]);
        let found = |by_number: bool, key: &str| store_row(&rows, by_number, key);
        assert_eq!(found(true, "7"), Some(&rows[2]));
        assert_eq!(found(false, "7"), Some(&rows[1]), "a branch named 7");
        assert_eq!(found(false, "feat/x"), Some(&rows[0]));
        assert_eq!(found(true, "70"), None);
    }

    #[test]
    fn an_item_blocker_goes_once_its_item_left_this_session_and_every_other_blocker_stays() {
        let held = |b: &str, shown: &str| {
            still_held(b, "me", "sid-1", |slug| {
                assert_eq!(slug, "ar-1");
                shown.to_string()
            })
        };
        let item = "its item ar-1 is running here";
        assert!(held(item, r#"{"state":"running"}"#));
        assert!(!held(item, r#"{"state":"done"}"#));
        assert!(held(item, ""), "a read that failed keeps the blocker");
        assert!(held("PR #7 open", r#"{"state":"done"}"#));
        // no item to read: the row comes back whole
        let kept = items_now(row(&["1 open plan phase"]), "sid-1");
        assert_eq!(blockers(&kept), ["1 open plan phase"]);
        assert_eq!(kept.at("pr").as_str(), Some("7"));
    }
}
