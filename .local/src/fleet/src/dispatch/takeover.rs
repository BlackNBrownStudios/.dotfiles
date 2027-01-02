//! What reap makes of an item whose session ended with no PR and no report recorded (plan P289 slice 1):
//! the PR its pushed branch opened, else the one in its open_pr:, is recorded as its pr: (item_with_branch_pr),
//! and work pushed to a branch its trunk lacks is taken over by a fresh start on that head (takeover_branch).
//! settle_item and settle_sessionless in lib/settle.sh call them.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), the item on stdin:
//! branch-pr   prints `<owner>/<repo>#<N>` of the newest open or merged PR at the item's branch head; exit 1 for none (settle.sh branch_pr)
//! item-with-branch-pr [--no-branch 1] -- SLUG SESSION   prints the item, its PR recorded first when it had none; no stdin reads it from the queue (settle.sh item_with_branch_pr)
//! takeover-branch [--end WHY] -- SLUG SESSION STATE   requeue the item from its pushed branch; exit 0 taken, 1 not (settle.sh takeover_branch)

use super::adopt::row_key;
use super::key_text;
use super::op::{item, text_out, verdict, Ops};
use super::parked::fix_tries;
use super::reapclose::{note_add, reap_move};
use super::sys::{self, forge_pr, logline};
use crate::ask::sys::{run, Opt};
use agent_core::forge::remote::{forge_remote, state_dir, Hosts};
use agent_core::merge_proof::{env_branch, merge_proof_ref};
use fleet_base::json::{self, Value};
use fleet_store::queue::itemevent::chain_event;

pub(crate) const OPS: &Ops = &[
    ("branch-pr", &[], 0, |c| match branch_pr(&item(c)?) {
        Some(pr) => Ok(text_out(&pr)),
        None => Ok(1),
    }),
    ("item-with-branch-pr", &["--no-branch"], 2, |c| {
        let (slug, sess) = (c.word(0, "the item's slug")?, c.word(1, "the session")?);
        let it = item_with_branch_pr(slug, sess, c.flag("--no-branch").is_some(), item(c)?);
        Ok(text_out(&it.map(|v| v.to_json()).unwrap_or_default()))
    }),
    ("takeover-branch", &["--end"], 3, |c| {
        let w = |i, what| c.word(i, what);
        let (slug, sess, st) = (
            w(0, "the item's slug")?,
            w(1, "the session")?,
            w(2, "the item's state")?,
        );
        let (end, it) = (c.flag("--end").unwrap_or(""), item(c)?);
        if pushed(&it).is_none() {
            return Ok(verdict(false));
        }
        // A conf that does not read leaves the item as it was, as a move made meanwhile does: the next pass
        // tries again, where a fail would end work it may still take over.
        let Some(max) = fix_tries("takeover-branch") else {
            return Ok(text_out(""));
        };
        Ok(match takeover_branch(slug, sess, &it, st, end, max) {
            Some(said) => text_out(&said.unwrap_or_default()),
            None => verdict(false),
        })
    }),
];

/// The item's pushed branch (`branch: <name>@<sha>`, push_item) split at its last `@`, None unless both
/// halves are there.
pub(super) fn pushed(it: &Value) -> Option<(String, String)> {
    let br = key_text(it, "branch");
    let (name, sha) = br.rsplit_once('@')?;
    (!name.is_empty() && !sha.is_empty()).then(|| (name.to_string(), sha.to_string()))
}

/// One git call in `dir`, its stderr dropped: the exit, and stdout without its trailing newline.
fn git(dir: &str, args: &[&str]) -> (bool, String) {
    let mut w = vec!["git", "-C", dir];
    w.extend_from_slice(args);
    let r = run(&w, &Opt::quiet());
    (r.code == 0, r.out.trim_end_matches('\n').to_string())
}

/// branch_pr: `<owner>/<repo>#<N>` of the newest open or merged PR whose head is exactly the item's pushed
/// branch and sha, read from the project's checkout through agent-core forge branch-prs (gh on GitHub, the API on a
/// Forgejo-canonical checkout). A PR at an older head (the run pushed more after it) or one closed unmerged
/// is no proof for that work: takeover_branch owns it. None when there is none, the item has no branch, or
/// the forge cannot be read. The sha's committer date, when the checkout has the commit, bounds a Forgejo
/// read to the PRs touched since: a review item with no PR read all of home-config's pages every reap
/// (ar-9665).
pub(super) fn branch_pr(it: &Value) -> Option<String> {
    let (name, sha) = pushed(it)?;
    let dir = sys::checkout(&key_text(it, "project"))?;
    let (ok, since) = git(
        &dir,
        &["show", "-s", "--format=%ct", &format!("{sha}^{{commit}}")],
    );
    let since = if ok { since } else { String::new() };
    let r = forge_pr(&["branch-prs", &dir, &name, &sha, &since], false);
    if !r.ok() {
        return None;
    }
    newest_at(&json::parse(&r.out)?, &sha)
}

/// The newest PR of a branch-prs list at head `sha` that did not close unmerged, as `<repo>#<number>`.
fn newest_at(prs: &Value, sha: &str) -> Option<String> {
    prs.items()
        .iter()
        .filter(|p| p.str_at("state") != "CLOSED" && p.str_at("headRefOid") == sha)
        .filter_map(|p| Some((p.at("number").as_f64()? as i64, p)))
        .max_by_key(|(n, _)| *n)
        .map(|(n, p)| format!("{}#{n}", p.str_at("repo")))
}

/// item_with_branch_pr: the item as agent-queue shows it (`it`, else read from the queue), for settle_item
/// and settle_sessionless. An item with no pr: and no report gets its PR recorded as pr: first: the one its
/// pushed branch opened at that head (branch_pr, the strongest proof: a later run's PR beats an older one
/// agent-land recorded), else the one in its open_pr: (agent-land sets it before the checks, pr: only on
/// merge; ar-4551). It then settles by the MERGED/OPEN/CLOSED arms, not as "no PR" and not by a takeover
/// that starts a second copy of work already in review. `no_branch` skips the forge read
/// (settle_sessionless runs every pass on an item that may stay sessionless for days). 2026-12-01
/// let-do-a-pass-dapper-forest-p2 failed "no PR" with #4377 open and green in its open_pr:, and its chain
/// stopped.
pub(super) fn item_with_branch_pr(
    slug: &str,
    sess: &str,
    no_branch: bool,
    it: Value,
) -> Option<Value> {
    let it = if it.is_null() { sys::show(slug)? } else { it };
    if !(key_text(&it, "pr") + &key_text(&it, "report")).is_empty() {
        return Some(it);
    }
    let (pr, from) = match (!no_branch).then(|| branch_pr(&it)).flatten() {
        Some(pr) => (pr, "branch's"),
        None => (key_text(&it, "open_pr"), "open_pr:"),
    };
    if pr.is_empty() {
        return Some(it);
    }
    let said = format!("reaped {sess}: queue item {slug} had no PR recorded; ");
    let set = format!("pr={pr}");
    if sys::queue_quiet(sys::queue(&["set", slug, &set]).env("AQ_PR_PROVEN", "1")) == 0 {
        logline(&format!("{said}its {from} PR {pr} recorded"));
        sys::show(slug)
    } else {
        logline(&format!("{said}recording its {from} PR {pr} failed"));
        Some(it)
    }
}

/// takeover_branch: an item with no PR and no report whose session ended without closing it, after its
/// Stop hook pushed work its trunk lacks: that work is taken over, not failed with it (ar-3741: the
/// shepherd closes a stalled window once its work is pushed). The item goes back to queued/ with
/// `salvage:` on that head, so its next start begins there (start.rs salvage_line, resume_thread),
/// `max` (DISPATCH_FIX_TRIES) times, counted on `takeover_tries:` across heads, since a run that pushes and
/// stops again is not converging. None, and the item fails as before, for a branch with nothing to land (its
/// head on the trunk), one the checkout cannot fetch, or spent tries; Some(Some(line)) once taken, with the
/// line for reap to print; Some(None) when someone else moved the item meanwhile.
pub(super) fn takeover_branch(
    slug: &str,
    sess: &str,
    it: &Value,
    st: &str,
    end: &str,
    max: i64,
) -> Option<Option<String>> {
    let (name, sha) = pushed(it)?;
    let tries = key_text(it, "takeover_tries");
    let tries: i64 = if !tries.is_empty() && tries.bytes().all(|b| b.is_ascii_digit()) {
        tries.parse().ok()?
    } else {
        0
    };
    if tries >= max {
        return None;
    }
    let trunk = unlanded(&sys::checkout(&key_text(it, "project"))?, &name, &sha)?;
    let n = tries + 1;
    let br = key_text(it, "branch");
    let stamp = |salvage: &str, tries: &str| {
        let (s, t) = (
            format!("salvage={salvage}"),
            format!("takeover_tries={tries}"),
        );
        sys::queue_quiet(sys::queue(&["set", slug, &s, &t])) == 0
    };
    if !stamp(&br, &n.to_string()) {
        return None;
    }
    let mut mv = vec![slug, "queued"];
    if !end.is_empty() {
        mv.extend_from_slice(&["--end", end]);
    }
    mv.extend_from_slice(&["--cause", "takeover", "--if", st]);
    // Moved on by someone else meanwhile (its session closed it, a human requeued it): theirs, not a
    // failure, and the stamps go back as they were, so its next start is not told to resume this branch.
    if sys::queue_quiet(reap_move(&mv)) != 0 {
        let was = if tries == 0 {
            String::new()
        } else {
            tries.to_string()
        };
        stamp(&key_text(it, "salvage"), &was);
        return Some(None);
    }
    Some(Some(announce(
        slug,
        sess,
        it,
        (&name, &sha, &trunk),
        n,
        max,
    )))
}

/// The trunk ref (`remote/branch`) when the checkout has `sha`, fetching the branch for it, and the trunk
/// lacks it; None for a head it cannot see or one already on the trunk.
fn unlanded(dir: &str, name: &str, sha: &str) -> Option<String> {
    // The trunk on the forge's remote, as close_row proves a merge; the branch on origin, where push_item
    // pushes it. A checkout on GitHub, or Forgejo-canonical with no listed host, proves on origin.
    let remote =
        forge_remote(dir, &Hosts::from_env(), &state_dir()).map_or(String::new(), |(r, _)| r);
    let trunk = merge_proof_ref(dir, &remote, &env_branch())?;
    let (rem, b) = trunk.split_once('/').unwrap_or((&trunk, ""));
    // Offline judges against the last fetch; a head this checkout never sees is no work to hand over.
    git(
        dir,
        &[
            "fetch",
            "-q",
            rem,
            &format!("+refs/heads/{b}:refs/remotes/{trunk}"),
        ],
    );
    let commit = format!("{sha}^{{commit}}");
    if !git(dir, &["cat-file", "-e", &commit]).0 {
        git(
            dir,
            &["fetch", "-q", "origin", &format!("refs/heads/{name}")],
        );
        if !git(dir, &["cat-file", "-e", &commit]).0 {
            return None;
        }
    }
    (!git(dir, &["merge-base", "--is-ancestor", sha, &trunk]).0).then_some(trunk)
}

/// A taken item's note, chain event and log line, and the line reap prints for it.
fn announce(
    slug: &str,
    sess: &str,
    it: &Value,
    (name, sha, trunk): (&str, &str, &str),
    n: i64,
    max: i64,
) -> String {
    let short = &sha[..sha.len().min(12)];
    note_add(
        slug,
        it,
        &format!("session {sess} ended with its work on branch {name} at {short}, not on {trunk}; requeued from it (takeover {n} of {max})"),
    );
    let key = sys::show(slug).map(|q| row_key(&q)).unwrap_or_default();
    let mut flags = vec![("--item", slug), ("--sha", sha), ("--by", sys::TOOL)];
    if !key.is_empty() {
        flags.push(("--id", &key));
    }
    chain_event(
        "dispatch",
        "requeued",
        &key_text(it, "project"),
        &format!("branch {name} left with nobody on it: takeover {n}"),
        &flags,
    );
    logline(&format!(
        "reaped {sess}: queue item {slug} requeued from branch {name} at {short} (takeover {n} of {max})"
    ));
    format!("takeover queue item {slug} (branch {name} at {short}, try {n} of {max})")
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::git_fixture::git as sh_git;
    use fleet_base::test_util::calls::Script;
    use fleet_base::test_util::Scratch;

    fn it(text: &str) -> Value {
        json::parse(text).expect("item json")
    }

    #[test]
    fn the_pushed_branch_splits_at_its_last_at() {
        let got = pushed(&it(r#"{"branch":"fix/a@b@0123abc"}"#));
        assert_eq!(got, Some(("fix/a@b".into(), "0123abc".into())));
        for bad in [
            r#"{"branch":"main"}"#,
            r#"{"branch":"@0123"}"#,
            r#"{"branch":"main@"}"#,
            "{}",
        ] {
            assert_eq!(pushed(&it(bad)), None, "{bad}");
        }
    }

    #[test]
    fn the_newest_pr_at_the_head_that_did_not_close_unmerged_wins() {
        let prs = it(r#"[
            {"number":4,"state":"MERGED","headRefOid":"aaa","repo":"o/r"},
            {"number":9,"state":"OPEN","headRefOid":"aaa","repo":"o/r"},
            {"number":12,"state":"CLOSED","headRefOid":"aaa","repo":"o/r"},
            {"number":15,"state":"OPEN","headRefOid":"bbb","repo":"o/r"}]"#);
        assert_eq!(newest_at(&prs, "aaa").as_deref(), Some("o/r#9"));
        assert_eq!(newest_at(&prs, "ccc"), None);
        let one = |state: &str| {
            let pr =
                format!(r#"[{{"number":7,"state":"{state}","headRefOid":"aaa","repo":"o/r"}}]"#);
            newest_at(&it(&pr), "aaa")
        };
        assert_eq!(one("MERGED").as_deref(), Some("o/r#7"));
        assert_eq!(one("CLOSED"), None);
        assert_eq!(newest_at(&it("[]"), "aaa"), None);
    }

    /// A project map naming `game`'s checkout at `repo`, read by this thread's map lookups.
    fn mapped(s: &Script, scratch: &Scratch, repo: &str) {
        let map = scratch.0.join("map.json");
        std::fs::write(&map, format!(r#"{{"paths":{{"{repo}":"game"}}}}"#)).unwrap();
        s.env("DISPATCH_PROJECT_MAP", map.to_str().unwrap());
    }

    /// The calls every path here may make and no test reads the answer of, added after a test's own rules.
    fn quiet(s: &Script) {
        s.ok("logger", "")
            .ok("agent-queue", "")
            .ok("notes ingest", "");
    }

    #[test]
    fn branch_pr_reads_the_forge_bounded_by_the_commit_date() {
        let (s, scratch) = (Script::new(), Scratch::new("takeover-map"));
        mapped(&s, &scratch, "/r/game");
        s.ok("git -C /r/game show", "1767000000\n");
        s.ok(
            "agent-core forge branch-prs",
            r#"[{"number":7,"state":"OPEN","headRefOid":"abc1234","repo":"o/game"}]"#,
        );
        let i = it(r#"{"project":"game","branch":"fix/x@abc1234"}"#);
        assert_eq!(branch_pr(&i).as_deref(), Some("o/game#7"));
        assert_eq!(
            s.count("agent-core forge branch-prs /r/game fix/x abc1234 1767000000"),
            1,
            "{:?}",
            s.log()
        );
        // NEGATIVE CONTROL: a project the map does not name reads nothing
        assert_eq!(
            branch_pr(&it(r#"{"project":"nope","branch":"fix/x@abc1234"}"#)),
            None
        );
        assert_eq!(s.count("agent-core forge"), 1);
        drop(s);
        let s = Script::new();
        mapped(&s, &scratch, "/r/game");
        s.on("git -C /r/game show", 128, "", "bad object");
        s.on("agent-core forge branch-prs", 1, "", "forge down");
        assert_eq!(branch_pr(&i), None, "an unread forge is no PR");
        assert_eq!(
            s.count("agent-core forge branch-prs /r/game fix/x abc1234 "),
            1,
            "a commit it lacks bounds no read: {:?}",
            s.log()
        );
    }

    #[test]
    fn an_item_with_no_pr_gets_its_branch_pr_else_its_open_pr_recorded() {
        let scratch = Scratch::new("takeover-map");
        let i = it(r#"{"project":"game","branch":"fix/x@abc1234","open_pr":"o/game#5"}"#);
        let s = Script::new();
        mapped(&s, &scratch, "/r/game");
        s.ok("git -C /r/game show", "");
        s.ok(
            "agent-core forge branch-prs",
            r#"[{"number":6,"state":"OPEN","headRefOid":"abc1234","repo":"o/game"}]"#,
        );
        s.ok("agent-queue show w-1 --json", r#"{"pr":"o/game#6"}"#);
        quiet(&s);
        let got = item_with_branch_pr("w-1", "s", false, i.clone()).unwrap();
        assert_eq!(got.str_at("pr"), "o/game#6");
        assert_eq!(
            s.count("agent-queue set w-1 pr=o/game#6"),
            1,
            "{:?}",
            s.log()
        );
        assert_eq!(
            s.count("its branch's PR o/game#6 recorded"),
            1,
            "{:?}",
            s.log()
        );
        // --no-branch reads no forge and takes the open_pr:
        item_with_branch_pr("w-1", "s", true, i.clone());
        assert_eq!(
            s.count("agent-core forge branch-prs"),
            1,
            "--no-branch read the forge"
        );
        assert_eq!(
            s.count("agent-queue set w-1 pr=o/game#5"),
            1,
            "{:?}",
            s.log()
        );
    }

    #[test]
    fn a_settled_item_is_never_set_again_and_a_refused_set_says_so() {
        let i = it(r#"{"project":"game","branch":"fix/x@abc1234","open_pr":"o/game#5"}"#);
        let s = Script::new();
        quiet(&s);
        // NEGATIVE CONTROL: a recorded PR or a report is never set again, whatever its open_pr:
        for done in [
            r#"{"pr":"o/game#3","open_pr":"o/game#99"}"#,
            r#"{"report":"r.md","open_pr":"o/game#5"}"#,
        ] {
            assert_eq!(
                item_with_branch_pr("w-1", "s", false, it(done)),
                Some(it(done))
            );
        }
        assert_eq!(
            s.count("agent-queue set"),
            0,
            "a settled item was set again"
        );
        let bare = it(r#"{"project":"game"}"#);
        assert_eq!(
            item_with_branch_pr("w-1", "s", true, bare.clone()),
            Some(bare)
        );
        assert_eq!(
            s.count("agent-queue set"),
            0,
            "an item with no PR anywhere was set"
        );
        drop(s);
        let s = Script::new();
        s.on("agent-queue set w-1", 1, "", "refused");
        quiet(&s);
        assert_eq!(item_with_branch_pr("w-1", "s", true, i.clone()), Some(i));
        assert_eq!(
            s.count("recording its open_pr: PR o/game#5 failed"),
            1,
            "{:?}",
            s.log()
        );
    }

    #[test]
    fn no_item_on_stdin_reads_the_queue() {
        let s = Script::new();
        s.ok("agent-queue show w-2 --json", r#"{"report":"r.md"}"#);
        let got = item_with_branch_pr("w-2", "s", true, Value::Null).unwrap();
        assert_eq!(got.str_at("report"), "r.md");
        drop(s);
        let s = Script::new();
        s.on("agent-queue show w-3 --json", 1, "", "no such item");
        assert_eq!(item_with_branch_pr("w-3", "s", true, Value::Null), None);
        assert_eq!(s.count("agent-queue"), 1);
    }

    /// A checkout of `game` whose origin holds main and a branch `work` one commit past it, `work` checked out:
    /// the checkout and work's head.
    fn pushed_work(scratch: &Scratch) -> (String, String) {
        let (bare, work) = (scratch.0.join("o.git"), scratch.0.join("game"));
        let d = |p: &std::path::Path| p.display().to_string();
        sh_git(
            &scratch.0,
            &["init", "-q", "--bare", "-b", "main", &d(&bare)],
        );
        sh_git(&scratch.0, &["clone", "-q", &d(&bare), &d(&work)]);
        sh_git(&work, &["commit", "-q", "--allow-empty", "-m", "one"]);
        sh_git(&work, &["push", "-q", "origin", "HEAD:main"]);
        sh_git(&work, &["checkout", "-q", "-b", "work"]);
        sh_git(&work, &["commit", "-q", "--allow-empty", "-m", "two"]);
        sh_git(&work, &["push", "-q", "origin", "work"]);
        let head = sh_git(&work, &["rev-parse", "HEAD"]);
        (d(&work), head)
    }

    #[test]
    fn takeover_requeues_from_a_pushed_branch_its_trunk_lacks() {
        let scratch = Scratch::new("takeover");
        let (dir, head) = pushed_work(&scratch);
        let item = |extra: &str| {
            it(&format!(
                r#"{{"project":"game","branch":"work@{head}"{extra}}}"#
            ))
        };
        let s = Script::new();
        mapped(&s, &scratch, &dir);
        quiet(&s);
        s.real("git");
        let once = |needle: &str| assert_eq!(s.count(needle), 1, "{:?}", s.log());
        let said = takeover_branch("t-tk-1", "lab:s1", &item(""), "running", "limit", 3);
        let short = &head[..12];
        assert_eq!(
            said,
            Some(Some(format!(
                "takeover queue item t-tk-1 (branch work at {short}, try 1 of 3)"
            )))
        );
        once(&format!(
            "agent-queue set t-tk-1 salvage=work@{head} takeover_tries=1"
        ));
        once("agent-queue move t-tk-1 queued --end limit --cause takeover --if running");
        once("not on origin/main; requeued from it (takeover 1 of 3)");
        once(&format!("--item t-tk-1 --sha {head} --by fleet-dispatch"));
        // NEGATIVE CONTROL: spent tries, or a head this checkout cannot see, take nothing over
        let n = s.count("agent-queue");
        assert_eq!(
            takeover_branch(
                "t-tk-1",
                "lab:s1",
                &item(r#","takeover_tries":"3""#),
                "running",
                "",
                3
            ),
            None
        );
        let gone =
            it(r#"{"project":"game","branch":"work@0123456789abcdef0123456789abcdef01234567"}"#);
        assert_eq!(
            takeover_branch("t-tk-1", "lab:s1", &gone, "running", "", 3),
            None
        );
        assert_eq!(s.count("agent-queue"), n, "{:?}", s.log());
    }

    #[test]
    fn takeover_puts_its_stamps_back_on_a_beaten_move_and_skips_landed_work() {
        let scratch = Scratch::new("takeover-beaten");
        let (dir, head) = pushed_work(&scratch);
        let item = |extra: &str| {
            it(&format!(
                r#"{{"project":"game","branch":"work@{head}"{extra}}}"#
            ))
        };
        // A move someone else beat puts the stamps back as they were and says nothing.
        let s = Script::new();
        mapped(&s, &scratch, &dir);
        s.on("agent-queue move", 1, "", "not running");
        quiet(&s);
        s.real("git");
        let was = item(r#","takeover_tries":"1","salvage":"old@abc""#);
        assert_eq!(
            takeover_branch("t-tk-1", "lab:s1", &was, "running", "", 3),
            Some(None)
        );
        assert_eq!(
            s.count("agent-queue set t-tk-1 salvage=old@abc takeover_tries=1"),
            1,
            "{:?}",
            s.log()
        );
        drop(s);
        // Once the work is on the trunk there is nothing to hand over.
        sh_git(
            std::path::Path::new(&dir),
            &["push", "-q", "origin", "work:main"],
        );
        let s = Script::new();
        mapped(&s, &scratch, &dir);
        quiet(&s);
        s.real("git");
        assert_eq!(
            takeover_branch("t-tk-1", "lab:s1", &item(""), "running", "", 3),
            None
        );
        assert_eq!(s.count("agent-queue"), 0, "{:?}", s.log());
    }
}
