//! Which item a landing records and how its row closes: the session's item (find_item), a returned one reopened
//! (reopen_returned), refs under a moved repo's old name (canon_item_refs), one PR per repo on a done item
//! (item_pr_gate), the record's writes (record_item) and the board step's close (board_step, close_row).

use super::super::tests::{checkout, refused, scripted};
use super::super::Land;
use crate::land::gate::Stop;
use fleet_base::json;
use fleet_base::test_util::calls::Script;

/// The merge commit the landing proved, and the proof its row closes with.
const OID: &str = "fedcba9876543210fedcba9876543210fedcba98";
const PROOF: &str = "pr:o/r#42 commit:fedcba987654";
/// What notes says when it refuses to close a parent row over its open children.
const CHILDREN: &str =
    "fix it has 2 open child row(s) (hp-1 hp-2); a parent is not closed over open children";

/// A script with no session id and no session item, whatever the test process has.
fn quiet() -> Script {
    let s = checkout();
    s.env("CLAUDE_CODE_SESSION_ID", "")
        .env("AGENT_QUEUE_ITEM", "");
    s
}

/// A merged landing of o/r#42 on ITEM, named by --item, whose record is IT (JSON), its row read from it.
fn on(s: &Script, item: &str, it: &str) -> Land {
    let mut l = scripted(s, "");
    l.c.item = item.into();
    l.c.pr_ref = "o/r#42".into();
    l.c.it = json::parse(it).unwrap();
    l.oid = OID.into();
    l.set_row();
    l
}

/// The landing L as one of PR N, REF.
fn as_pr(l: &mut Land, n: &str, r: &str) {
    l.c.pr = n.into();
    l.c.pr_ref = r.into();
}

/// A running item whose human-lane row is game:fix it.
fn fix_it(s: &Script, item: &str) -> Land {
    on(
        s,
        item,
        r#"{"state":"running","row":"game:fix it","owner":"human"}"#,
    )
}

/// The logged calls of PROGRAM.
fn calls(s: &Script, program: &str) -> Vec<String> {
    let head = format!("{program} ");
    s.log()
        .into_iter()
        .filter(|l| l.starts_with(&head))
        .collect()
}

#[test]
fn agent_queue_item_is_the_default_item_and_a_board_item_closes_its_own_row_with_lane_and_profile()
{
    let s = quiet();
    s.env("AGENT_QUEUE_ITEM", "fix-crash")
        .ok("agent-queue show fix-crash --json", r#"{"state":"running","row":"game:fix crash: on load","owner":"human","profile":"bnb"}"#)
        .ok("agent-queue owner-check", "")
        .ok("notes ", "");
    let mut l = scripted(&s, "");
    assert_eq!(l.find_item(""), Ok(false));
    assert_eq!(
        (l.c.item.as_str(), l.implied.as_str()),
        ("fix-crash", "$AGENT_QUEUE_ITEM")
    );
    l.c.pr_ref = "o/r#42".into();
    l.oid = OID.into();
    l.set_row();
    assert_eq!(l.board_step(), Ok(()));
    assert_eq!(
        calls(&s, "notes"),
        [format!(
            "notes --profile bnb ptask game done fix crash: on load --proof {PROOF}"
        )]
    );
}

/// ar-7955: a parent row is closed with the last of its children.
#[test]
fn a_row_notes_refuses_for_open_children_is_un_started_and_the_board_step_passes() {
    let s = quiet();
    s.ok("agent-queue owner-check", "")
        .on("notes ", 1, "", CHILDREN)
        .ok(
            "row-parent-unstart",
            "crasher: board row fix it un-started, it closes with its open children (hp-1 hp-2)\n",
        );
    let mut l = fix_it(&s, "crasher");
    assert_eq!(l.board_step(), Ok(()));
    assert_eq!(
        calls(&s, "notes"),
        [format!("notes ptask game done fix it --proof {PROOF}")]
    );
    assert_eq!(
        calls(&s, "agent-queue store"),
        [format!("agent-queue store row-parent-unstart --slug crasher --key fix it --error {CHILDREN} -- ptask game")]
    );
}

#[test]
fn another_notes_refusal_or_an_unstart_that_fails_still_fails_the_board_step() {
    for refusal in ["board locked", CHILDREN] {
        let s = quiet();
        // the store un-starts only a row refused for its children, and this one it could not
        s.ok("agent-queue owner-check", "")
            .on("notes ", 1, "", refusal)
            .on("row-parent-unstart", 1, "", "");
        let mut l = fix_it(&s, "crasher");
        assert_eq!(l.board_step(), Err(Stop::Fail("board", refusal.into())));
    }
}

/// ar-3970: own_item's refusal of the side fix is in gates.rs; here the side fix's own item takes it.
#[test]
fn a_side_fix_named_by_its_own_item_takes_the_pr_and_its_placeholder_item_line_is_rewritten() {
    let s = quiet();
    s.ok(
        "pr-view",
        "The iOS export fix.\n\nItem: <slug>\nRemoved: none, a test body\n",
    )
    .ok("pr-edit-body", "");
    let mut l = on(&s, "ios-export", r#"{"state":"running"}"#);
    assert_eq!(l.own_item(), Ok(()));
    assert_eq!(l.stamp_item(), Ok(()));
    let lines: Vec<&str> = l.c.body.lines().collect();
    assert_eq!(
        lines.iter().filter(|x| **x == "Item: ios-export").count(),
        1,
        "{lines:?}"
    );
    assert!(!l.c.body.contains("<slug>"), "{lines:?}");
    assert_eq!(s.count("pr-edit-body"), 1);
}

/// The body of open PR o/r#42 after ITEM, filed by FROM, stamps one whose first line names `pair-work`, which the queue
/// shows as SHOW (exit, JSON); and the step's answer.
fn stamped(from: &str, show: (i32, &str)) -> (Result<(), Stop>, String) {
    let s = quiet();
    s.on("agent-queue show pair-work --json", show.0, show.1, "")
        .ok("pr-edit-body", "");
    let it = format!(r#"{{"state":"running","from":"{from}","pr":"o/r#42"}}"#);
    let mut l = on(&s, "pr-o-r-42", &it);
    l.state = "OPEN".into();
    l.c.body = "The private half.\n\nItem: pair-work\nTask: ar-1".into();
    let got = l.stamp_item();
    let edits = usize::from(l.c.body.contains("Item: pr-o-r-42"));
    assert_eq!(s.count("pr-edit-body"), edits, "{}", l.c.body);
    (got, l.c.body)
}

/// ar-13624: the sweep's item took private #939's line from ar-13086, so its public pair's overlay gate found no PR.
#[test]
fn a_sweep_items_landing_keeps_the_line_of_another_open_item() {
    let kept = |(got, body): (Result<(), Stop>, String)| {
        assert_eq!(got, Ok(()));
        body.contains("Item: pair-work")
    };
    for state in ["queued", "running", "review"] {
        let it = format!(r#"{{"state":"{state}"}}"#);
        assert!(kept(stamped("auto:adopt", (0, &it))), "{state}");
    }
    // NEGATIVE CONTROLS: a done item, a slug the queue does not know, and a landing that is not the sweep's
    assert!(!kept(stamped("auto:adopt", (0, r#"{"state":"done"}"#))));
    assert!(!kept(stamped("auto:adopt", (1, ""))));
    assert!(!kept(stamped("run", (0, r#"{"state":"running"}"#))));
}

#[test]
fn a_sweep_items_landing_stops_while_the_named_item_cannot_be_read() {
    let (got, body) = stamped("auto:adopt", (fleet_base::EX_TEMPFAIL, ""));
    assert!(matches!(got, Err(Stop::Fail("item-line", _))), "{got:?}");
    assert!(body.contains("Item: pair-work"), "{body}");
}

/// ar-3047: the PR the item records as open is its own, so no Item: line is needed and no body is read.
#[test]
fn a_re_run_on_the_pr_the_item_records_as_open_needs_no_item_line() {
    let s = quiet();
    let mut l = on(&s, "fix-crash", r#"{"state":"running","open_pr":"o/r#42"}"#);
    l.implied = "$AGENT_QUEUE_ITEM".into();
    assert_eq!(l.own_item(), Ok(()));
    assert_eq!(l.item_pr_gate(), Ok(String::new()));
    assert!(s.log().is_empty(), "{:?}", s.log());
}

/// ar-8411: the forge answers a moved repo's old name, so the item's own PR under it is this PR.
#[test]
fn an_item_whose_pr_names_the_repos_pre_move_name_lands_its_own_pr_under_the_forges_name() {
    let it = r#"{"state":"running","pr":"old/r#42","open_pr":"old/r#42"}"#;
    // NEGATIVE CONTROL: with no answer from the forge, old/r#42 is another open PR.
    let s = quiet();
    s.on("gh repo view old/r", 1, "", "")
        .ok("agent-core forge dir", "/x/r\n")
        .ok("agent-core forge view", "OPEN");
    let mut l = on(&s, "ship", it);
    l.canon_item_refs();
    assert_eq!(l.c.of("pr"), "old/r#42");
    assert_eq!(l.item_pr_gate(), Ok(String::new()));
    let why = refused(l.settle_prior());
    assert!(why.contains("which is OPEN: land it first"), "{why}");
    drop(s);
    let s = quiet();
    s.ok("gh repo view old/r", "o/r\n")
        .ok("agent-queue show ship --json", it)
        .ok("agent-core forge gh-files", "a.txt\n")
        .ok("agent-queue", "");
    let mut l = on(&s, "ship", it);
    l.canon_item_refs();
    assert_eq!(
        (l.c.of("pr"), l.c.of("open_pr")),
        ("o/r#42".into(), "o/r#42".into())
    );
    assert_eq!(l.item_pr_gate(), Ok(String::new()));
    assert_eq!(l.settle_prior(), Ok(()));
    assert_eq!(l.record_item(), Ok(String::new()));
    let set =
        format!("agent-queue set ship pr=o/r#42 merged={OID} partial= open_pr= closing_pr=o/r#42");
    assert_eq!(calls(&s, "agent-queue set"), [set]);
    assert_eq!(s.count("agent-queue move ship done --status ok"), 1);
    // the forge is asked once a run: the record's re-read is rewritten from the answer kept
    assert_eq!(s.count("gh repo view"), 1);
}

/// ar-8457: a done item's ref under the repo's old name counts as this repo. The dry run's dry_repo runs this gate.
#[test]
fn a_done_items_pr_under_the_pre_move_name_counts_as_this_repo_so_a_second_pr_is_refused() {
    let it = format!(
        r#"{{"state":"done","status":"ok","outcome":"landed","pr":"old/r#41","merged":"{OID}"}}"#
    );
    let s = quiet();
    s.ok("gh repo view old/r", "o/r\n");
    let mut l = on(&s, "ship", &it);
    as_pr(&mut l, "43", "o/r#43");
    l.canon_item_refs();
    let why = refused(l.item_pr_gate());
    assert!(why.contains("queue item ship is done and already carries o/r#41, and an item carries one PR per repo"), "{why}");
    drop(s);
    // NEGATIVE CONTROL: with no answer from the forge, old/r#41 is another repo's and #43 lands beside it.
    let s = quiet();
    s.on("gh repo view old/r", 1, "", "")
        .ok("agent-queue show ship --json", &it)
        .ok("agent-queue set", "");
    let mut l = on(&s, "ship", &it);
    as_pr(&mut l, "43", "o/r#43");
    l.canon_item_refs();
    l.c.done_as = l.item_pr_gate().unwrap();
    assert_eq!(l.c.done_as, "more");
    assert_eq!(l.record_item(), Ok(", beside old/r#41".into()));
    assert_eq!(
        calls(&s, "agent-queue set"),
        [format!(
            "agent-queue set ship pr=old/r#41 o/r#43 merged={OID} {OID}"
        )]
    );
}

/// The dry run prints these words on its board line; the item stays as it was.
#[test]
fn an_agent_lane_board_item_closes_its_row_with_owner_agent() {
    let s = quiet();
    let mut l = on(
        &s,
        "tidy",
        r#"{"state":"running","row":"dotfiles:tidy it","owner":"agent"}"#,
    );
    // a dry run reads no PR URL and proves no merge
    l.c.pr_ref = String::new();
    l.oid = String::new();
    let words = l.board_cmd().unwrap().join(" ");
    assert_eq!(
        words,
        "ptask dotfiles --owner agent done tidy it --proof pr:42"
    );
    // NEGATIVE CONTROL: a human-lane row names no lane.
    let l = on(
        &s,
        "tidy",
        r#"{"state":"running","row":"dotfiles:tidy it","owner":"human"}"#,
    );
    let words = l.board_cmd().unwrap().join(" ");
    assert!(!words.contains("--owner"), "{words}");
    assert!(s.log().is_empty(), "{:?}", s.log());
}

#[test]
fn an_unknown_or_finished_item_is_refused_before_the_merge() {
    let s = quiet();
    s.on("agent-queue show nope --json", 1, "", "no such item\n")
        .ok(
            "agent-queue show old --json",
            r#"{"state":"done","status":"ok"}"#,
        );
    let mut l = scripted(&s, "");
    assert_eq!(
        refused(l.find_item("nope")),
        "no queue item nope (agent-queue show)"
    );
    let why = refused(l.find_item("old"));
    assert!(why.contains("queue item old is done ok, not open"), "{why}");
    // nothing but the reads
    assert!(
        s.log().iter().all(|c| c.starts_with("agent-queue show")),
        "{:?}",
        s.log()
    );
}

/// An item returned to its row behind an ask: done cancelled, end_reason returned.
const RETURNED: &str = r#"{"state":"done","status":"cancelled","end_reason":"returned","row":"agent-runtime:ar-77","owner":"agent"}"#;

/// ar-8222: OtPvmy's resume ran "agent-land 3361 --item ar-2567" after reap had returned ar-2567 to its row behind the
/// ask, and read "done cancelled, not open".
#[test]
fn a_returned_item_a_dry_run_would_reopen_reopens_nothing_and_a_refused_reopen_merges_nothing() {
    // a dry run says it would reopen it, and reopens nothing
    let s = quiet();
    s.ok("agent-queue show park --json", RETURNED);
    let mut l = scripted(&s, "");
    l.c.dry = true;
    assert_eq!(l.find_item("park"), Ok(true));
    assert_eq!(l.reopen_returned(), Ok(()));
    assert_eq!(
        (l.c.of("state"), l.c.of("end_reason")),
        ("running".into(), String::new())
    );
    assert_eq!(s.count("reopen"), 0);
    drop(s);
    // a row closed meanwhile: the reopen is refused and the item still reads done
    let s = quiet();
    s.ok("agent-queue show park --json", RETURNED).on(
        "agent-queue reopen park",
        1,
        "",
        "ar-77 is closed on its board\n",
    );
    let mut l = scripted(&s, "");
    assert_eq!(l.find_item("park"), Ok(true));
    let why = refused(l.reopen_returned());
    assert!(why.contains("was returned to its board row and could not be reopened, so nothing merged: ar-77 is closed on its board"), "{why}");
}

#[test]
fn an_item_returned_to_its_row_behind_an_answered_ask_is_reopened_claimed_and_closes_its_row() {
    let live = r#"{"state":"running","row":"agent-runtime:ar-77","owner":"agent"}"#;
    let feed =
        r#"{"rows":[{"project":"agent-runtime","owner":"agent","id":"ar-77","state":"open"}]}"#;
    let s = quiet();
    s.env("CLAUDE_CODE_SESSION_ID", "sid-park")
        .ok("agent-queue show park --json", RETURNED)
        .ok("agent-queue show park --json", live)
        .ok("agent-queue", "")
        .ok("notes board --json", feed)
        .ok("notes ", "");
    let mut l = scripted(&s, "");
    assert_eq!(l.find_item("park"), Ok(true));
    assert_eq!(l.reopen_returned(), Ok(()));
    assert_eq!(l.c.of("state"), "running");
    let reopen = "agent-queue reopen park --why agent-land #42 lands it: the session that returned it ended on its ask";
    assert_eq!(s.count(reopen), 1);
    assert_eq!(s.count("agent-queue claim park"), 1);
    l.c.pr_ref = "o/r#42".into();
    l.oid = OID.into();
    l.set_row();
    assert_eq!(l.board_step(), Ok(()));
    let done = format!("notes ptask agent-runtime --owner agent done ar-77 --proof {PROOF}");
    assert_eq!(calls(&s, "notes").last(), Some(&done));
}

/// NEGATIVE CONTROL: a cancel that is no return stays a closed decision.
#[test]
fn a_plain_cancelled_item_is_still_refused() {
    let s = quiet();
    s.ok(
        "agent-queue show gone --json",
        r#"{"state":"done","status":"cancelled","row":"agent-runtime:ar-78"}"#,
    );
    let mut l = scripted(&s, "");
    let why = refused(l.find_item("gone"));
    assert!(
        why.contains("queue item gone is done cancelled, not open"),
        "{why}"
    );
}

#[test]
fn a_re_run_after_a_failed_board_step_finds_the_item_done_with_this_pr_and_closes_the_row() {
    let s = quiet();
    s.ok("agent-queue owner-check", "")
        .on("notes ", 1, "", "board locked")
        .on("row-parent-unstart", 1, "", "");
    let mut l = fix_it(&s, "fix");
    assert_eq!(
        l.board_step(),
        Err(Stop::Fail("board", "board locked".into()))
    );
    drop(s);
    let done = format!(
        r#"{{"state":"done","status":"ok","outcome":"landed","pr":"o/r#42","merged":"{OID}","closing_pr":"o/r#42","row":"game:fix it","owner":"human"}}"#
    );
    let s = quiet();
    s.ok("agent-queue show fix --json", &done)
        .ok("agent-queue owner-check", "")
        .ok("notes ", "");
    let mut l = on(&s, "fix", "{}");
    assert_eq!(l.find_item("fix"), Ok(false));
    l.set_row();
    l.c.done_as = l.item_pr_gate().unwrap();
    assert_eq!(l.c.done_as, "rerun");
    assert_eq!(l.record_item(), Ok(String::new()));
    assert_eq!(l.board_step(), Ok(()));
    assert_eq!(
        calls(&s, "notes"),
        [format!("notes ptask game done fix it --proof {PROOF}")]
    );
    assert_eq!(s.count("agent-queue set"), 0);
    // another PR in the repo the item carries is refused
    as_pr(&mut l, "43", "o/r#43");
    let why = refused(l.item_pr_gate());
    assert!(why.contains("queue item fix is done and already carries o/r#42, and an item carries one PR per repo"), "{why}");
}

/// ar-790: before it the second landing was refused as "done ok, not open". ar-2779: landed_by says which session
/// landed which PR.
#[test]
fn a_task_across_two_repos_lands_its_second_pr_on_its_done_item_one_pr_per_repo_row_closed_once() {
    const SECOND: &str = "abcdef0123456789abcdef0123456789abcdef01";
    let first = format!(
        r#"{{"state":"done","status":"ok","outcome":"landed","pr":"o/r#42","merged":"{OID}","closing_pr":"o/r#42","landed_by":"sid-first=o/r#42","row":"game:split it","owner":"human"}}"#
    );
    let s = quiet();
    s.env("CLAUDE_CODE_SESSION_ID", "sid-second")
        .ok("agent-queue show split --json", &first)
        .ok("gh repo view o/r", "o/r\n")
        .ok("agent-queue", "");
    let mut l = on(&s, "split", &first);
    as_pr(&mut l, "552", "o/p#552");
    l.oid = SECOND.into();
    l.c.done_as = l.item_pr_gate().unwrap();
    assert_eq!(l.c.done_as, "more");
    assert_eq!(l.record_item(), Ok(", beside o/r#42".into()));
    let set = format!("agent-queue set split pr=o/r#42 o/p#552 merged={OID} {SECOND} landed_by=sid-first=o/r#42 sid-second=o/p#552");
    assert_eq!(calls(&s, "agent-queue set"), [set]);
    assert_eq!(s.count("agent-queue claim split"), 1);
    // the row is the closing PR's to close
    assert_eq!(l.board_step(), Ok(()));
    assert!(calls(&s, "notes").is_empty(), "{:?}", s.log());
    drop(s);
    // a re-run of either PR records nothing twice; a second PR in a repo the item carries is refused
    let both = first.replace(r#""pr":"o/r#42""#, r#""pr":"o/r#42 o/p#552""#);
    let s = quiet();
    let mut l = on(&s, "split", &both);
    as_pr(&mut l, "552", "o/p#552");
    l.c.done_as = l.item_pr_gate().unwrap();
    assert_eq!(l.c.done_as, "again");
    assert_eq!(l.record_item(), Ok(String::new()));
    assert_eq!(l.board_step(), Ok(()));
    assert!(s.log().is_empty(), "{:?}", s.log());
    as_pr(&mut l, "553", "o/p#553");
    let why = refused(l.item_pr_gate());
    assert!(why.contains("queue item split is done and already carries o/p#552, and an item carries one PR per repo"), "{why}");
}

#[test]
fn a_done_item_with_a_bare_pr_re_runs_on_its_number_and_takes_no_pr_from_another_repo() {
    let it = format!(
        r#"{{"state":"done","status":"ok","outcome":"landed","pr":"42","merged":"{OID}"}}"#
    );
    let s = quiet();
    let mut l = on(&s, "legacy", &it);
    // a merged PR the item records needs no other tie
    assert_eq!(l.own_merged(), Ok(()));
    assert_eq!(l.item_pr_gate(), Ok("rerun".into()));
    as_pr(&mut l, "552", "o/p#552");
    let why = refused(l.item_pr_gate());
    assert!(
        why.contains("done and already carries a bare pr:42, which names no repo"),
        "{why}"
    );
    assert!(s.log().is_empty(), "{:?}", s.log());
}

/// The project map of the bats `repo_map`: o/r is tools' checkout, and level is a tracker in game's repo. Its path is
/// set for this thread's script; the file goes when the returned guard drops.
struct Map(std::path::PathBuf);

impl Drop for Map {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn repo_map(s: &Script, name: &str) -> Map {
    let path = std::env::temp_dir().join(format!("named-map-{}-{name}.json", std::process::id()));
    let map = r#"{"paths":{"/x/r":"tools","/x/game":"game"},"trackers":{"level":{"repo":"game","path":"Assets/Level"},"tools":{}}}"#;
    std::fs::write(&path, map).unwrap();
    s.env("PROJECT_MAP_FILE", path.to_str().unwrap())
        .env("AGENT_QUEUE_PROJECT_MAP", "");
    Map(path)
}

#[test]
fn an_item_taken_from_the_session_refuses_a_pr_in_another_repo_before_anything_is_touched() {
    let s = quiet();
    let _map = repo_map(&s, "refuses");
    let mut l = on(
        &s,
        "store",
        r#"{"state":"running","project":"level","row":"level:store page","owner":"agent"}"#,
    );
    l.implied = "$AGENT_QUEUE_ITEM".into();
    let why = refused(l.own_item());
    assert!(why.starts_with("#42 is in o/r (tools), and store, taken from $AGENT_QUEUE_ITEM, is a level item in game"), "{why}");
    assert!(
        why.contains("Pass --item store if this PR is that item"),
        "{why}"
    );
    // nothing was read or written
    assert!(s.log().is_empty(), "{:?}", s.log());
}

#[test]
fn the_same_pr_lands_on_that_item_when_item_names_it_and_an_item_in_the_prs_repo_needs_no_item() {
    let s = quiet();
    let _map = repo_map(&s, "lands");
    // NEGATIVE CONTROL: --item names it, so nothing is implied.
    let mut l = on(&s, "store", r#"{"state":"running","project":"level"}"#);
    assert_eq!(l.own_item(), Ok(()));
    assert!(s.log().is_empty(), "{:?}", s.log());
    // an item of the PR's own repo, taken from the session, takes the PR its body names it on
    s.ok(
        "pr-view",
        "The change and why.\n\nItem: tool\nRemoved: none, a test body\n",
    );
    let mut l = on(&s, "tool", r#"{"state":"running","project":"tools"}"#);
    as_pr(&mut l, "43", "o/r#43");
    l.implied = "$AGENT_QUEUE_ITEM".into();
    assert_eq!(l.own_item(), Ok(()));
    assert_eq!(s.count("pr-view"), 1);
}

/// The prior merges settle_prior keeps for the item IT, sorted, or its refusal; VIEW is the forge's answer on each.
fn settled(it: &str, partial: bool, rc: i32, view: &str) -> Result<Vec<(String, String)>, String> {
    let s = quiet();
    s.ok("agent-core forge dir", "/x/r\n")
        .on("agent-core forge view", rc, view, "");
    let mut l = on(&s, "ship", it);
    l.c.partial = partial;
    match l.settle_prior() {
        Ok(()) => {
            let mut kept: Vec<_> = l.prior_oid.into_iter().collect();
            kept.sort();
            Ok(kept)
        }
        end => Err(refused(end)),
    }
}

#[test]
fn a_shorter_merged_list_is_out_of_step_and_one_as_long_gives_each_other_pr_its_merge() {
    let kept = |refs: &[(&str, &str)]| -> Result<Vec<(String, String)>, String> {
        Ok(refs
            .iter()
            .map(|(r, o)| (r.to_string(), o.to_string()))
            .collect())
    };
    let why = settled(r#"{"pr":"o/p#1 o/q#7","merged":"aa"}"#, false, 1, "").unwrap_err();
    assert!(why.contains("out of step"), "{why}");
    assert_eq!(
        settled(r#"{"pr":"o/p#1 o/q#7","merged":"aa bb"}"#, false, 1, ""),
        kept(&[("o/p#1", "aa"), ("o/q#7", "bb")])
    );
    assert_eq!(
        settled(r#"{"pr":"o/p#1 o/r#42","merged":"aa bb"}"#, false, 1, ""),
        kept(&[("o/p#1", "aa")]),
        "this PR is no earlier one"
    );
}

#[test]
fn an_earlier_pr_with_no_merge_recorded_takes_its_forges_or_refuses_with_the_way_out() {
    let it = r#"{"pr":"o/q#7"}"#;
    assert_eq!(
        settled(it, false, 0, OID),
        Ok(vec![("o/q#7".to_string(), OID.to_string())])
    );
    assert_eq!(settled(it, true, 0, "OPEN"), Ok(vec![]));
    for (rc, view, said) in [
        (0, "OPEN", "which is OPEN: land it first"),
        (0, "MERGED", "MERGED with no merge commit"),
        (0, "CLOSED", "closed unmerged or not found"),
        (3, "", "closed unmerged or not found"),
        (1, "", "reading o/q#7 from its forge failed"),
        (0, "fedcba98", "which is fedcba98: land it first"),
    ] {
        let why = settled(it, false, rc, view).unwrap_err();
        assert!(why.contains(said), "{view}: {why}");
    }
    let why = settled(r#"{"pr":"7"}"#, false, 0, OID).unwrap_err();
    assert!(why.contains("names no repo"), "{why}");
}
