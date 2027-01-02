//! The plan side of a landing: --plan and --phase read before the merge, the tick after it, the rows a plan's last phase
//! or the item's takes: close, and the item's own row at the board step. These were agent_land_plan_rows.bats cases.
//! What close-merged does with each row (closed, held by another item, not one open row, refused, un-started) is
//! queue/closerows.rs's tests, and which box plan-tick ticks is queue/plantick.rs's.

use super::super::record::{close_failed, row_closed, Row};
use super::super::tests::scripted;
use super::super::Land;
use crate::land::gate::item::last_phase_rows;
use crate::land::gate::Stop;
use fleet_base::test_util::calls::Script;
use fleet_base::test_util::Scratch;

const TICK: &str = "agent-queue plan-tick";
pub(super) const CLOSE: &str = "agent-queue close-merged";
pub(super) const OWNER: &str = "agent-queue owner-check";
/// The merge commit, and the proof the board step closes a row with.
pub(super) const OID: &str = "fedcba9876543210";
pub(super) const PROOF: &str = "--proof pr:o/r#42 commit:fedcba987654";

/// A plan file named NAME in S holding TEXT; its path.
fn plan(s: &Scratch, name: &str, text: &str) -> String {
    let p = s.0.join(name);
    std::fs::write(&p, text).unwrap();
    p.display().to_string()
}

/// The merged landing of PR 42 (o/r#42), answered from C, for ITEM, whose record is IT, ticking PHASE of PLAN.
pub(super) fn landed(c: &Script, item: &str, it: &str, plan: &str, phase: &str) -> Land {
    let mut l = scripted(c, "");
    l.c.item = item.into();
    l.c.it = fleet_base::json::parse(it).unwrap();
    (l.c.plan, l.c.phase) = (plan.into(), phase.into());
    l.c.pr_ref = "o/r#42".into();
    l.oid = OID.into();
    l
}

/// The close-merged call for IDS, as the landing of item SLUG makes it.
pub(super) fn close_of(slug: &str, ids: &str) -> String {
    format!("{CLOSE} --slug {slug} --pr o/r#42 --commit {OID} {ids}")
}

#[test]
fn the_tick_names_its_phase_to_plan_tick_and_a_plan_with_a_phase_left_closes_no_row() {
    let s = Scratch::new("land-tick-open");
    let p = plan(
        &s,
        "p.md",
        "# plan\nrows: ucp-134, AR-9 zz-77\n\n## Phases\n\n- [ ] 1. first\n- [ ] 2. last\n",
    );
    let c = Script::new();
    c.ok(TICK, "");
    let l = landed(&c, "one", "{}", &p, "1. first");
    l.tick();
    assert_eq!(c.log(), [format!("{TICK} {p} o/r#42 --phase 1. first")]);
}

#[test]
fn the_plans_rows_close_with_the_prs_proof_once_its_last_phase_is_ticked() {
    let s = Scratch::new("land-tick-last");
    // as plan-tick leaves it once the last phase is ticked
    let p = plan(
        &s,
        "p.md",
        "# plan\nepic: ar-1\nrows: ucp-134, AR-9 zz-77\n\n## Phases\n\n- [x] 1. first (o/r#41)\n- [x] 2. last (o/r#42)\n",
    );
    let c = Script::new();
    c.ok(TICK, "").ok(CLOSE, "");
    let l = landed(&c, "two", "{}", &p, "2. last");
    l.tick();
    // each id once, lower case: close-merged finds each row's board and lane, and says one that is no open row
    assert_eq!(
        c.log(),
        [
            format!("{TICK} {p} o/r#42 --phase 2. last"),
            close_of("two", "ar-9 ucp-134 zz-77")
        ]
    );
    // NEGATIVE CONTROL: a --partial landing finishes no phase, so it closes no row
    let c = Script::new();
    c.ok(TICK, "");
    let mut l = landed(&c, "two", "{}", &p, "2. last");
    l.c.partial = true;
    l.tick();
    assert_eq!(c.count(CLOSE), 0);
}

#[test]
fn a_deferred_phase_or_a_superseded_plan_leaves_the_plans_rows_open_3466() {
    let s = Scratch::new("land-tick-left");
    let deferred =
        "rows: ucp-134\n## Phases\n- [-] 1. first: deferred, ar-2\n- [x] 2. last (o/r#42)\n";
    let superseded =
        "# Plan\n\nSuperseded by #7\nrows: ucp-134\n## Phases\n- [x] 1. first (#1)\n- [x] 2. last (o/r#42)\n";
    for (name, text) in [("deferred.md", deferred), ("superseded.md", superseded)] {
        let p = plan(&s, name, text);
        let c = Script::new();
        c.ok(TICK, "");
        let l = landed(&c, "ship", "{}", &p, "2. last");
        l.tick();
        assert_eq!((c.count(TICK), c.count(CLOSE)), (1, 0), "{name}");
    }
}

#[test]
fn a_close_merged_that_fails_after_the_merge_is_a_line_and_the_plan_still_ticks_1793() {
    let s = Scratch::new("land-tick-unread");
    let p = plan(
        &s,
        "p.md",
        "# plan\nrows: ar-9\n\n## Phases\n\n- [x] 1. only (o/r#42)\n",
    );
    // exit 75: the queue could not be read. The close is asked after the tick went through (only a tick that exits 0
    // reaches close_plan_rows), and the landing goes on.
    let c = Script::new();
    c.ok(TICK, "").on(CLOSE, 75, "", "");
    let l = landed(&c, "ship", "{}", &p, "1. only");
    l.tick();
    assert_eq!(c.log()[1], close_of("ship", "ar-9"));
    let ids = ["ar-9".to_string()];
    assert_eq!(
        close_failed(75, &ids).as_deref(),
        Some("rows: agent-queue close-merged failed (exit 75); close by hand: ar-9")
    );
    // NEGATIVE CONTROL: a row's own exit (refused, held by another item, no open row) is said in close-merged's line
    for rc in [0, 1, 3, 5] {
        assert_eq!(close_failed(rc, &ids), None, "exit {rc}");
    }
}

#[test]
fn the_rows_an_item_takes_close_with_its_own_pr_not_the_plans_last_phase_6921() {
    let s = Scratch::new("land-takes");
    let p = plan(
        &s,
        "p.md",
        "# plan\n\n## Phases\n\n- [ ] 1. first (independent), takes board row ucp-134\n- [ ] 2. last\n",
    );
    let c = Script::new();
    c.ok(CLOSE, "");
    let it = r#"{"row":"dotfiles:first","takes":"game:ucp-134 dotfiles:first"}"#;
    let l = landed(&c, "one", it, &p, "1. first");
    assert_eq!(l.taken_rows(), ["ucp-134"]);
    l.close_rows(&l.taken_rows());
    assert_eq!(c.log(), [close_of("one", "ucp-134")]);
    // NEGATIVE CONTROL: an item with no takes: closes nothing, whatever its plan line says
    let l = landed(&c, "two", r#"{"row":"dotfiles:last"}"#, &p, "2. last");
    assert!(l.taken_rows().is_empty());
    l.close_rows(&l.taken_rows());
    assert_eq!(c.count(CLOSE), 1);
}

#[test]
fn a_rerun_on_an_item_already_done_closes_the_rows_it_takes_11160() {
    let c = Script::new();
    c.ok(CLOSE, "");
    let it = r#"{"row":"agent-runtime:ar-7","takes":"agent-runtime:ar-8"}"#;
    let mut l = landed(&c, "phase", it, "", "");
    l.c.done_as = "rerun".into();
    assert_eq!(l.record_item(), Ok(String::new()));
    assert_eq!(c.log(), [close_of("phase", "ar-8")]);
    // NEGATIVE CONTROL: a --partial re-run closes none
    let c = Script::new();
    let mut l = landed(&c, "phase", it, "", "");
    (l.c.done_as, l.c.partial) = ("rerun".into(), true);
    assert_eq!(l.record_item(), Ok(String::new()));
    assert!(c.log().is_empty());
}

#[test]
fn a_phase_that_matches_no_unchecked_line_is_refused_before_anything_runs() {
    let s = Scratch::new("land-check-plan");
    let p = plan(&s, "p.md", "## Phases\n\n- [ ] 6. agent-land\n");
    let c = Script::new();
    let said = "agent-queue: 0 unchecked lines start with \"- [ ] 9. missing\" under ## Phases, need exactly 1\n";
    c.on(TICK, 2, "", said);
    let mut l = landed(&c, "ship", "{}", &p, "9. missing");
    match l.check_plan() {
        Err(Stop::Die(why)) => assert!(
            why.starts_with("plan: ") && why.contains("0 unchecked lines"),
            "{why}"
        ),
        other => panic!("not refused: {other:?}"),
    }
    assert_eq!(
        c.log(),
        [format!("{TICK} {p} #42 --phase 9. missing --dry-run")]
    );
}

#[test]
fn a_pointer_stub_ticks_its_canonical_plan_and_the_stubs_own_line_beside_it_2513() {
    let s = Scratch::new("land-stub");
    let canon = plan(
        &s,
        "canon.md",
        "## Phases\n\n- [x] 1. first (#1)\n- [ ] 2. gate-then-land\n- [ ] 3. last\n",
    );
    let stub = plan(
        &s,
        "stub.md",
        &format!("Phase 2 of {canon}\n\n## Phases\n\n- [ ] 2. gate-then-land\n"),
    );
    let c = Script::new();
    c.ok(TICK, "");
    let mut l = landed(&c, "ship", "{}", &stub, "2. gate-then-land");
    assert_eq!(l.check_plan(), Ok(()));
    assert_eq!(
        (l.c.plan.as_str(), l.c.stub.as_str()),
        (canon.as_str(), stub.as_str())
    );
    l.tick();
    assert_eq!(
        c.log(),
        [
            format!("{TICK} {canon} #42 --phase 2. gate-then-land --dry-run"),
            format!("{TICK} {canon} o/r#42 --phase 2. gate-then-land"),
            format!("{TICK} {stub} o/r#42 --phase 2. gate-then-land"),
        ]
    );
}

/// The item's own row, `game:gm-1` on the human lane.
fn row() -> Row {
    Row {
        board: "game".into(),
        lane: "human".into(),
        key: "gm-1".into(),
        ..Row::default()
    }
}

/// The item fix's landing, answered from C, its row set.
fn with_row(c: &Script) -> Land {
    let mut l = landed(c, "fix", r#"{"row":"game:gm-1"}"#, "", "");
    l.row = Some(row());
    l
}

#[test]
fn the_items_row_another_open_item_still_works_stays_open_for_that_ones_landing_1793() {
    let c = Script::new();
    c.on(OWNER, 3, "twin\tgame:gm-1\n", "");
    assert_eq!(with_row(&c).board_step(), Ok(()));
    // no notes call: a script with no notes rule would have panicked on one
    assert_eq!(c.log(), [format!("{OWNER} --self fix --row game:gm-1")]);
    // an owner-check that fails is not known free, so the row is left too
    let c = Script::new();
    c.on(OWNER, 1, "", "");
    assert_eq!(with_row(&c).board_step(), Ok(()));
    assert_eq!(c.count("notes "), 0);
    // NEGATIVE CONTROL: the last item on the row to land closes it
    let c = Script::new();
    c.ok(OWNER, "").ok("notes board --json", r#"{"rows":[]}"#);
    c.ok(" done ", "");
    assert_eq!(with_row(&c).board_step(), Ok(()));
    assert_eq!(c.count(&format!("notes ptask game done gm-1 {PROOF}")), 1);
}

#[test]
fn a_row_already_closed_or_neither_open_nor_done_on_its_board_lands_as_a_line_4189() {
    let refused = "no open task matches 'gm-1' in game";
    let done =
        r#"{"rows":[],"done":[{"project":"game","owner":"human","id":"gm-1","state":"done"}]}"#;
    // done on another project, and dropped on its own: neither is this row closed
    let gone = r#"{"rows":[],"done":[{"project":"other","id":"gm-1","marker":"id:gm-1 done:2026-11-01"},{"project":"game","id":"gm-1","marker":"id:gm-1 dropped:2026-11-02"}]}"#;
    for feed in [done, gone] {
        let c = Script::new();
        c.ok(OWNER, "")
            .ok("--done-days", feed)
            .ok("notes board --json", r#"{"rows":[]}"#);
        c.on(" done ", 1, "", refused);
        let mut l = with_row(&c);
        assert_eq!(l.board_step(), Ok(()));
        assert_eq!(c.count("--done-days"), 1);
        // no un-start: that is for a parent refused over its open children
        assert_eq!(c.count("row-parent-unstart"), 0);
    }
    // which line it says: "was already closed" only for a done row of its own board, never one dropped
    for (feed, closed) in [(done, true), (gone, false)] {
        let c = Script::new();
        c.ok("--done-days", feed);
        assert_eq!(row_closed(&row()), closed, "{feed}");
    }
    // NEGATIVE CONTROL: a refusal for another reason is the board step's failure
    let c = Script::new();
    c.ok(OWNER, "").ok("notes board --json", r#"{"rows":[]}"#);
    c.on(" done ", 1, "", "board locked")
        .on("row-parent-unstart", 1, "", "");
    assert!(matches!(
        with_row(&c).board_step(),
        Err(Stop::Fail("board", _))
    ));
}

#[test]
fn the_dry_run_names_the_plans_rows_on_its_last_phase_only_3466() {
    let s = Scratch::new("land-dry-rows");
    let c = Script::new();
    let at = |name: &str, text: &str| {
        let l = landed(&c, "ship", "{}", &plan(&s, name, text), "2. last");
        last_phase_rows(&l.c)
    };
    assert!(at(
        "first.md",
        "rows: ucp-134\n## Phases\n- [ ] 1. first\n- [ ] 2. last\n"
    )
    .is_empty());
    assert_eq!(
        at(
            "last.md",
            "rows: ucp-134\n## Phases\n- [x] 1. first (#41)\n- [ ] 2. last\n"
        ),
        ["ucp-134"]
    );
    // the superseded plan of the old bats case, landing its last line while the first is still open
    let superseded =
        "# Plan\n\nSuperseded by #7\nrows: ucp-134\n## Phases\n- [ ] 1. first\n- [ ] 2. last\n";
    assert!(at("superseded.md", superseded).is_empty());
}

#[test]
fn only_a_full_landing_that_joins_no_done_item_closes_it() {
    let c = Script::new();
    let mut l = landed(&c, "fix", "{}", "", "");
    for (partial, done_as, closes) in [
        (false, "", true),
        (true, "", false),
        (false, "more", false),
        (false, "again", false),
        (true, "more", false),
    ] {
        l.c.partial = partial;
        l.c.done_as = done_as.into();
        assert_eq!(l.closes(), closes, "partial {partial}, {done_as:?}");
    }
}
