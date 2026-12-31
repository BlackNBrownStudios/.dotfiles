use super::*;
use fleet_base::test_util::{write, Scratch};

fn item(head: &str, task: &str) -> Item {
    crate::queue::fixture::parsed("queued", &format!("{head}\n"), &format!("{task}\n"))
}

fn slugs(items: &[Item], kind: &str, value: &str, me: &str, own_plan: &str) -> Vec<String> {
    let q = Ask {
        kind,
        value,
        me,
        own_plan,
        ..Ask::default()
    };
    owners(items, &q)
        .unwrap()
        .into_iter()
        .map(|it| it.slug.clone())
        .collect()
}

#[test]
fn a_queued_item_waits_behind_the_one_ahead_on_its_row() {
    let head = |slug: &str, at: &str, more: &str| {
        item(
            &format!("slug: {slug}\nrow: a:ar-1\nqueued: {at}\n{more}"),
            "t",
        )
    };
    let ahead = |mine: &Item, other: Item| {
        row_ahead(&[mine.clone(), other], mine).map(|(o, _)| o.slug.clone())
    };
    let (old, new) = (head("old", "1", ""), head("new", "2", ""));
    assert_eq!(ahead(&old, new.clone()).as_deref(), Some("new"));
    let mut elsewhere = item("slug: else\nrow: a:ar-8\nqueued: 3", "t");
    elsewhere.state = "running".into();
    assert_eq!(ahead(&old, elsewhere), None, "another row holds nothing");
    assert_eq!(
        ahead(&new, old.clone()),
        None,
        "the older one does not hold"
    );
    let mut review = old.clone();
    review.state = "review".into();
    assert_eq!(ahead(&new, review).as_deref(), Some("old"), "at work holds");
    let takes = head("t", "1", "row: a:ar-2\ntakes: a:ar-1");
    assert_eq!(ahead(&takes, new.clone()).as_deref(), Some("new"));
    let chain = [
        old.clone(),
        head("new", "2", "after: mid"),
        head("mid", "0", "after: x old"),
    ];
    assert!(row_ahead(&chain, &old).is_none(), "it would never start");
    let by_row = [
        old.clone(),
        head("new", "2", "after: ar-9"),
        head("z", "0", "row: a:ar-9\nafter: old"),
    ];
    assert!(row_ahead(&by_row, &old).is_none(), "through a row's item");
    let phase = |slug: &str, at: &str, n: &str| head(slug, at, &format!("plan: p.md\nphases: {n}"));
    let (p1, p2) = (phase("p1", "1", "1"), phase("p2", "2", "2"));
    assert_eq!(ahead(&p1, p2), None, "phases of a plan share its row");
    let again = phase("p1-2", "2", "1");
    assert_eq!(
        ahead(&p1, again).as_deref(),
        Some("p1-2"),
        "one phase twice"
    );
    let resume = head("res", "1", "from: ask:x1");
    assert_eq!(ahead(&resume, new), None, "it shares the asker's row");
}

#[test]
fn a_newer_item_waiting_on_a_row_of_the_older_one_does_not_hold_it() {
    let ahead = |after: &str, state: &str, third: &str| {
        let old = item("slug: old\nrow: a:ar-1\ntakes: a:ar-2\nqueued: 1", "t");
        let mut new = item(
            &format!("slug: new\nrow: a:ar-1\nqueued: 2\nafter: {after}"),
            "t",
        );
        new.state = state.into();
        let items = [old.clone(), new, item(third, "t")];
        row_ahead(&items, &old).map(|(o, _)| o.slug.clone())
    };
    let mid = "slug: mid\nrow: a:ar-3\nafter: ar-2";
    assert_eq!(ahead("ar-2", "queued", mid), None, "a row old takes");
    assert_eq!(ahead("ar-3", "queued", mid), None, "down the chain");
    for (after, state, third, why) in [
        ("ar-9", "queued", mid, "a row old does not work"),
        ("ar-2", "running", mid, "a started item waits on nothing"),
        (
            "ar-2",
            "queued",
            "slug: ar-2\nrow: a:ar-4",
            "a live slug is that item",
        ),
    ] {
        assert_eq!(ahead(after, state, third).as_deref(), Some("new"), "{why}");
    }
}

#[test]
fn the_header_keeps_the_last_value_and_the_body_is_the_task() {
    let it = Item::parse(
        "running",
        "slug: a\ntags: x\ntags:   red cause:c1\n:no key\nnot a header\n---\nline one\n---\nline two\n\n\n",
    )
    .unwrap();
    assert_eq!(it.slug, "a");
    assert_eq!(it.state, "running");
    assert_eq!(
        it.tags, "red cause:c1",
        "the last tags: wins, leading spaces cut"
    );
    assert_eq!(it.task, "line one\n---\nline two", "a later --- is body");
    assert!(Item::parse("queued", "slug:\nproject: p\n---\nx\n").is_none());
    assert!(Item::parse("queued", "project: p\n---\nslug: a\n").is_none());
}

#[test]
fn row_is_the_row_line_else_the_board_it_came_from() {
    assert_eq!(
        item("slug: a\nrow: ar:ar-1\nfrom: board:x:y", "t").row,
        "ar:ar-1"
    );
    assert_eq!(
        item("slug: a\nrow:\nfrom: board:ar:ar-2", "t").row,
        "ar:ar-2"
    );
    assert_eq!(item("slug: a\nfrom: human", "t").row, "");
}

#[test]
fn cause_owners_skip_me_and_a_later_phase_of_the_plan_being_queued() {
    let items = [
        item("slug: a\ntags: red cause:c1", "t"),
        item("slug: b\ntags: cause:c1x", "t"),
        item("slug: p-p1\ntags: cause:c2\nplan: /x/plans/p.md", "t"),
    ];
    assert_eq!(slugs(&items, "cause", "cause:c1", "", ""), ["a"]);
    assert!(slugs(&items, "cause", "cause:c1", "a", "").is_empty());
    assert_eq!(slugs(&items, "cause", "cause:c2", "", ""), ["p-p1"]);
    assert!(
        slugs(&items, "cause", "cause:c2", "", "/y/p.md").is_empty(),
        "a phase of the plan being queued is the same work"
    );
    assert_eq!(slugs(&items, "cause", "cause:c2", "", "/y/q.md"), ["p-p1"]);
}

#[test]
fn a_row_is_owned_by_the_item_on_it_or_taking_it() {
    let items = [
        item("slug: a\nrow: ar:ar-1", "t"),
        item("slug: b\ntakes: ar:ar-2, AR:AR-3", "t"),
        item("slug: c\nfrom: board:ar:ar-4", "t"),
    ];
    assert_eq!(slugs(&items, "row", "ar:ar-1", "", ""), ["a"]);
    assert_eq!(slugs(&items, "row", "ar:ar-3", "", ""), ["b"]);
    assert_eq!(
        slugs(&items, "row", "AR:AR-2", "", ""),
        ["b"],
        "takes reads any case"
    );
    assert_eq!(slugs(&items, "row", "ar:ar-4", "", ""), ["c"]);
    assert_eq!(
        slugs(&items, "row", "AR:AR-1", "", ""),
        ["a"],
        "row: reads any case, as takes: does"
    );
    assert!(slugs(&items, "row", "ar:ar-11", "", "").is_empty());
}

#[test]
fn a_pr_is_owned_by_pr_or_open_pr_and_never_by_a_validate_item() {
    let items = [
        item("slug: a\npr: o/game#7", "t"),
        item("slug: b\nopen_pr: o/game#8 o/app#1", "t"),
        item("slug: v\ntags: validate\npr: o/game#9", "t"),
    ];
    assert_eq!(slugs(&items, "pr", "o/game#7", "", ""), ["a"]);
    assert_eq!(slugs(&items, "pr", "O/App#1", "", ""), ["b"]);
    assert!(slugs(&items, "pr", "o/game#70", "", "").is_empty());
    assert!(slugs(&items, "pr", "o/app#7", "", "").is_empty());
    assert!(slugs(&items, "pr", "o/game#9", "", "").is_empty());
}

#[test]
fn a_land_step_owns_its_pr_only_when_asked_and_a_review_twin_queued_later_owns_none() {
    let items = [
        item("slug: me\nqueued: 2026-12-13T10:00:00Z\npr: o/game#12", "t"),
        item(
            "slug: a-step\nqueued: 2026-12-13T10:00:00Z\ntitle: land o/game#12 once it is green",
            "t",
        ),
        item("slug: bare\ntitle: land o/game#12 after #3", "t"),
        item("slug: v\ntags: validate\ntitle: land o/game#12", "t"),
    ];
    let ask = |me: &'static str, steps: bool| Ask {
        kind: "pr",
        value: "o/game#12",
        me,
        steps,
        twin: steps,
        ..Ask::default()
    };
    let of = |items: &[Item], q: &Ask| -> Vec<String> {
        owners(items, q)
            .unwrap()
            .into_iter()
            .map(|it| it.slug.clone())
            .collect()
    };
    assert_eq!(of(&items, &ask("me", false)), Vec::<String>::new());
    assert_eq!(
        of(&items, &ask("me", true)),
        ["a-step"],
        "a headline with a bare #3 names no repo, and a validate item owns nothing"
    );
    // Both in review on one stamp: the earlier slug owns, the later one owns nothing for it.
    let mut parked = items.clone();
    for it in &mut parked {
        it.state = "review".into();
    }
    assert_eq!(of(&parked, &ask("me", true)), ["a-step"]);
    assert_eq!(of(&parked, &ask("a-step", true)), Vec::<String>::new());
    let leaving = Ask {
        twin: false,
        ..ask("a-step", true)
    };
    assert_eq!(
        of(&parked, &leaving),
        ["me"],
        "an item leaving the PR (a cancel) is no twin: the later one takes it over"
    );
    assert!(parked[1].step_only() && !parked[0].step_only());
    // An asker not in the queue (an add) meets every owner, queued ones first.
    assert_eq!(of(&parked[..2], &ask("new", true)), ["a-step", "me"]);
    let mut mixed = parked[..2].to_vec();
    mixed[1].state = "running".into();
    assert_eq!(of(&mixed, &ask("new", true)), ["a-step", "me"]);
    mixed[0].state = "queued".into();
    mixed[1].state = "review".into();
    assert_eq!(of(&mixed, &ask("new", true)), ["me", "a-step"]);
}

#[test]
fn a_row_held_only_through_takes_is_owned_and_a_repeat_is_told_by_its_file() {
    let mut items = [
        item("slug: fix\nrow: game:gm-1", "t"),
        item("slug: other\ntakes: game:GM-2", "t"),
    ];
    items[0].file = "/q/queued/20261220-100000-fix.md".into();
    let ask = |me: &'static str, me_file: &'static str, value: &'static str| Ask {
        kind: "row",
        value,
        me,
        me_file,
        ..Ask::default()
    };
    assert_eq!(
        owners(&items, &ask("", "", "game:gm-2")).unwrap()[0].slug,
        "other"
    );
    assert!(owners(&items, &ask("other", "", "game:gm-2"))
        .unwrap()
        .is_empty());
    // The item done and its --repeat rerun queued under the same slug: only the file tells them apart.
    let found = owners(
        &items,
        &ask("", "/q/done/2026-12/20261220-100000-fix.md", "game:gm-1"),
    )
    .unwrap();
    assert_eq!(found[0].slug, "fix");
    assert!(owners(
        &items,
        &ask("", "/q/queued/20261220-100000-fix.md", "game:gm-1")
    )
    .unwrap()
    .is_empty());
}

#[test]
fn the_asker_owns_nothing_for_itself_unless_its_session_differs() {
    let it = item("slug: a\nsession: w:agent-1\nsessions: s1 s2", "t");
    assert!(it.of_session("w:agent-1", ""));
    assert!(
        it.of_session("box@w:agent-1", "s2"),
        "a worker's row is its bare session"
    );
    assert!(!it.of_session("box@w:agent-1", ""));
    assert!(!it.of_session("w:agent-2", "s2"));
    let bare = item("slug: b\nsessions: s1", "t");
    assert!(bare.of_session("w:agent-9", "s1") && !bare.of_session("", ""));
}

#[test]
fn an_area_is_project_and_area_in_any_case() {
    let items = [
        item("slug: a\nproject: Game\narea: UI", "t"),
        item("slug: b\nproject: game\narea: net", "t"),
    ];
    assert_eq!(slugs(&items, "area", "game:ui", "", ""), ["a"]);
    assert!(slugs(&items, "area", "app:ui", "", "").is_empty());
    assert!(slugs(&items, "area", "game:u", "", "").is_empty());
    // No colon: the project is empty and the area loses one char, a multi-byte one whole (jq's slice).
    let bare = [item("slug: c\nproject: \narea: ui", "t")];
    assert_eq!(slugs(&bare, "area", "\u{e9}ui", "", ""), ["c"]);
    assert!(slugs(&bare, "area", "\u{e9}u", "", "").is_empty());
}

#[test]
fn a_plan_phase_is_held_by_phases_or_the_tasks_first_line() {
    let items = [
        item(
            "slug: own-p1\nplan: /p/own.md\nphases: 1, 3",
            "P1 of /p/own.md",
        ),
        item("slug: hand", "P4 of the plan /p/own.md: by hand"),
        item("slug: named", "fix it\nPlan: ~/p/own.md phase P5"),
        item("slug: inline", "Work on it. Plan: ~/p/own.md phase p6 now"),
        item("slug: canary\nfrom: canary", "P7 of /p/own.md"),
        item("slug: other", "P8 of /p/own.mdx"),
        item(
            "slug: ar-9\nfrom: board:lv:ar-9",
            "feat(x): the row title (P9)\nwas: #agent P9\nPhase 9 of the plan /p/own.md: brief",
        ),
        item(
            "slug: two",
            "row title\nPhases 10 and 11 of the plan /p/own.md: brief\nsee Phase 12 of the plan /p/own.md",
        ),
    ];
    assert_eq!(slugs(&items, "plan", "/q/own.md#1", "", ""), ["own-p1"]);
    assert_eq!(slugs(&items, "plan", "/q/own.md#3", "", ""), ["own-p1"]);
    assert!(slugs(&items, "plan", "/q/own.md#2", "", "").is_empty());
    assert_eq!(slugs(&items, "plan", "/p/own.md#4", "", ""), ["hand"]);
    assert!(
        slugs(&items, "plan", "/p/own.md#5", "", "").is_empty(),
        "only the first line of the task names a phase"
    );
    assert_eq!(slugs(&items, "plan", "/p/own.md#6", "", ""), ["inline"]);
    assert!(
        slugs(&items, "plan", "/p/own.md#7", "", "").is_empty(),
        "a canary holds none"
    );
    assert!(slugs(&items, "plan", "/p/own.md#8", "", "").is_empty());
    assert!(slugs(&items, "plan", "/p/own.md#40", "", "").is_empty());
    assert_eq!(
        slugs(&items, "plan", "/p/own.md#9", "", ""),
        ["ar-9"],
        "a promoted row holds the phase its brief line names, below the row's title"
    );
    assert_eq!(slugs(&items, "plan", "/p/own.md#10", "", ""), ["two"]);
    assert_eq!(slugs(&items, "plan", "/p/own.md#11", "", ""), ["two"]);
    assert!(
        slugs(&items, "plan", "/p/own.md#12", "", "").is_empty(),
        "a brief holds a phase only on a line it opens"
    );
    assert_eq!(
        slugs(&items, "plan", "/p/own.md", "", ""),
        ["own-p1", "hand", "named", "inline", "other", "ar-9", "two"],
        "with no phase, every item naming the file"
    );
    assert_eq!(
        slugs(&items, "plan", "/p/own.md#4", "hand", ""),
        Vec::<String>::new()
    );
}

#[test]
fn the_phase_patterns_need_their_terminators() {
    let b = "own.md";
    assert!(phase_of_plan("p4 of own.md", "4", b));
    assert!(phase_of_plan(
        "phase 4 of the plan ~/x/own.md, then",
        "4",
        b
    ));
    assert!(phase_of_plan("p4 of ~/x/y/own.md)", "4", b));
    assert!(!phase_of_plan("p4 of own.mdx", "4", b));
    assert!(!phase_of_plan("p4 of x-own.md", "4", b));
    assert!(!phase_of_plan("p44 of own.md", "4", b));
    assert!(!phase_of_plan("see p4 of own.md", "4", b));
    assert!(plan_phase("plan: own.md phase 4", "4", b));
    assert!(plan_phase("x plan: a/own.md phase p4.", "4", b));
    assert!(!plan_phase("plan: own.md phase 45", "4", b));
    assert!(!plan_phase("plan: own.md phase 4x", "4", b));
    assert!(!plan_phase("plan: a b/own.md phase 4", "4", b));
    assert!(brief_phase("phase 4 of the plan /x/own.md: do it", "4", b));
    assert!(brief_phase(
        "phases 3 and 4 of the plan /x/own.md: do",
        "4",
        b
    ));
    assert!(!brief_phase(
        "phases 3 and 44 of the plan /x/own.md:",
        "4",
        b
    ));
    assert!(!brief_phase("phase 4 of /x/own.md:", "4", b));
    assert!(!brief_phase("phase 4 of the plan /x/own.mdx:", "4", b));
    assert!(!brief_phase("see phase 4 of the plan /x/own.md:", "4", b));
}

#[test]
fn an_unknown_kind_is_an_error() {
    let q = Ask {
        kind: "nope",
        value: "x",
        ..Ask::default()
    };
    assert!(owners(&[item("slug: a", "t")], &q).is_err());
}

#[test]
fn overlaps_skip_me_my_plan_and_the_plan_being_filed() {
    let items = [
        item("slug: me\nplan: /p/mine.md", "t"),
        item("slug: sib\nplan: /p/mine.md\nrow: ar:ar-1", "t"),
        item("slug: hand\nrow: ar:ar-1\nsessions: s1 s2", "t"),
        item("slug: taker\ntakes: ar:ar-2", "t"),
        item("slug: filed\nrow: ar:ar-2\nplan: /p/new.md", "t"),
    ];
    assert_eq!(
        overlaps(&items, &["me"], "", &["ar-1", "ar-2", "ar-9"]),
        [
            "ar-1\thand\tqueued\ts1 s2",
            "ar-2\ttaker\tqueued\t",
            "ar-2\tfiled\tqueued\t"
        ]
    );
    assert_eq!(
        overlaps(&items, &[], "/x/new.md", &["ar:ar-2"]),
        ["ar:ar-2\ttaker\tqueued\t"]
    );
    assert_eq!(
        overlaps(&items, &[], "", &["ar-1"]),
        ["ar-1\tsib\tqueued\t", "ar-1\thand\tqueued\ts1 s2"],
        "negative control: with no self, the plan's own item overlaps"
    );
}

#[test]
fn task_plan_phase_reads_both_forms() {
    let tp = |l: &str| task_plan_phase(l);
    let some = |p: &str, n: &str| Some((p.to_string(), n.to_string()));
    assert_eq!(tp("P6 of /p/x.md: do it"), some("/p/x.md", "6"));
    assert_eq!(tp("Phase 12 of the plan ~/p/x.md"), some("~/p/x.md", "12"));
    assert_eq!(
        tp("P6 of /p/a.md.md now"),
        some("/p/a.md", "6"),
        "the shortest path, as bash _md_path reads it"
    );
    assert_eq!(
        tp("Do it. Plan: /p/x.md phase P3 next"),
        some("/p/x.md", "3")
    );
    assert_eq!(tp("Plan: /p/x.md phase 3"), some("/p/x.md", "3"));
    assert_eq!(
        tp("p6 of /p/x.md"),
        None,
        "the bash pattern is case-sensitive"
    );
    assert_eq!(
        tp("P1 of /sb space/lp.md. Read it first."),
        some("/sb space/lp.md", "1"),
        "a directory with a space still reads"
    );
    assert_eq!(
        tp("Plan: /sb space/x.md phase P2"),
        some("/sb space/x.md", "2")
    );
    assert_eq!(tp("P6 of /p/x.mdx"), None);
    assert_eq!(tp("P of /p/x.md"), None);
    assert_eq!(
        tp("P6 of .md"),
        None,
        "a path is one character or more before .md"
    );
    assert_eq!(tp("Plan: /p/x.md phase"), None);
    assert_eq!(tp("fix the add"), None);
}

#[test]
fn row_last_done_reads_whole_lines_in_any_case_across_days() {
    let s = Scratch::new("owners-rowdone");
    let d = &s.0;
    crate::queue::fixture::item_file(
        &d.join("done/2026-12-01/a.md"),
        "a",
        "finished: 2026-12-01T10:00:00Z\nrow: ar:ar-1\n",
        "t\n",
    );
    crate::queue::fixture::item_file(
        &d.join("done/2026-12-02/b.md"),
        "b",
        "finished: 2026-12-02T10:00:00Z\nFROM: BOARD:AR:AR-1\n",
        "t\n",
    );
    crate::queue::fixture::item_file(
        &d.join("done/2026-12-03/c.md"),
        "c",
        "finished: 2026-12-03T10:00:00Z\nrow: ar:ar-10\n",
        "see row: ar:ar-1 here\n",
    );
    crate::queue::fixture::item_file(&d.join("queued/q.md"), "q", "row: ar:ar-1\n", "t\n");
    assert_eq!(
        row_last_done(d, "ar:ar-1"),
        Some(d.join("done/2026-12-02/b.md"))
    );
    assert_eq!(
        row_last_done(d, "ar:ar-10"),
        Some(d.join("done/2026-12-03/c.md"))
    );
    assert_eq!(row_last_done(d, "ar:ar-2"), None);
}

#[test]
fn a_row_has_returned_work_by_its_newest_run_alone() {
    let s = Scratch::new("owners-returned");
    let done = |name: &str, head: &str| {
        crate::queue::fixture::item_file(
            &s.0.join(format!("done/2026-12-0{name}.md")),
            "x",
            &format!("{head}\n"),
            "branch: said in the brief\n",
        )
    };
    let back = "end_reason: returned\nfinished: 2026-12-02T10:00:00Z";
    done("2/a", &format!("{back}\nrow: ar:AR-1\nbranch: b"));
    done("2/b", &format!("{back}\nfrom: board:ar:ar-2\npr: o/r#1"));
    done("2/f", &format!("{back}\nrow: ar:ar-5\nfrom: item:other"));
    done("2/g", &format!("{back}\nrow: ar:ar-6\nrun: deploy-step x"));
    // none of these: no work on it, and a later run that ended
    done("2/c", &format!("{back}\nrow: ar:ar-3"));
    done("2/d", &format!("{back}\nrow: ar:ar-4\nbranch: b"));
    done(
        "3/e",
        "finished: 2026-12-03T10:00:00Z\nrow: ar:ar-4\npr: o/r#2",
    );
    let want = ["ar:ar-1", "ar:ar-2", "ar:ar-5", "ar:ar-6"].map(String::from);
    assert_eq!(rows_with_returned_work(&s.0), HashSet::from(want));
}

#[test]
fn active_items_list_by_state_then_name_and_skip_a_file_with_no_slug() {
    let s = Scratch::new("owners-active");
    let d = &s.0;
    crate::queue::fixture::item_file(&d.join("running/1-r.md"), "r", "", "t\n");
    crate::queue::fixture::item_file(&d.join("queued/2-q.md"), "q2", "", "t\n");
    crate::queue::fixture::item_file(&d.join("queued/1-q.md"), "q1", "", "t\n");
    write(&d.join("queued/3-x.md"), "project: p\n---\nt\n");
    crate::queue::fixture::item_file(&d.join("review/1-v.md"), "v", "", "t\n");
    crate::queue::fixture::item_file(&d.join("done/2026-12-01/1-d.md"), "d", "", "t\n");
    let got: Vec<_> = active_items(d)
        .into_iter()
        .map(|i| format!("{}:{}", i.state, i.slug))
        .collect();
    assert_eq!(got, ["queued:q1", "queued:q2", "running:r", "review:v"]);
}

#[test]
fn a_queued_land_step_after_a_review_of_the_pr_leaves_it_to_its_author() {
    let s = Scratch::new("owners-awaits");
    let d = &s.0;
    crate::queue::fixture::item_file(
        &d.join("done/2026-12-01/1-v.md"),
        "v",
        "tags: validate\nreview_pr: O/r#7\nstatus: ok\n",
        "t\n",
    );
    let step = "after: v\ntitle: land o/s#1 once o/r#7 merges\n";
    crate::queue::fixture::item_file(&d.join("queued/1-s.md"), "s", step, "t\n");
    let owns = |pr: &str| active_items(d)[0].owns_pr(pr, true, true);
    assert!(!owns("o/r#7"), "it waits for that merge");
    assert!(owns("o/s#1"), "the PR it lands is its own");
    // The step that lands the reviewed PR itself is its worker, not a waiter.
    crate::queue::fixture::item_file(
        &d.join("queued/1-s.md"),
        "s",
        "after: v\ntitle: land o/r#7 (its author) once reviewed\n",
        "t\n",
    );
    assert!(owns("o/r#7"));
    // Named in its pr:, or once it runs, the PR is its work.
    write(
        &d.join("queued/1-s.md"),
        &crate::queue::fixture::text(&format!("slug: s\n{step}pr: o/r#7\n"), "t\n"),
    );
    assert!(owns("o/r#7"));
    fs::remove_file(d.join("queued/1-s.md")).unwrap();
    write(
        &d.join("running/1-s.md"),
        &crate::queue::fixture::text(&format!("slug: s\n{step}"), "t\n"),
    );
    assert!(owns("o/r#7"));
}

fn items_of(list: &str) -> Vec<Item> {
    fleet_base::json::parse(list)
        .unwrap()
        .items()
        .iter()
        .map(Item::from_json)
        .collect()
}

#[test]
fn holds_plan_takes_a_phase_of_the_plan_and_holds_any_plan_any_phase_reference() {
    let items = items_of(concat!(
        r#"[{"plan":"/a/p.md"},{"task":"Phase 2 of /a/p.md"},"#,
        r#"{"task":"Phases 2 and 3 of the plan ~/x/p.md: go"},{"from":"canary","task":"Phase 1 of /a/p.md"},"#,
        r#"{"task":"Execute /a/p.md"},{"task":"phase 2: see /a/p.md"},{"plan":""},{"task":"Phase 2 of /a/q.md"}]"#
    ));
    let holds: Vec<_> = items.iter().map(|i| i.holds_plan("/b/p.md")).collect();
    assert_eq!(holds, [true, true, true, false, false, false, false, false]);
    let any: Vec<_> = items.iter().map(Item::holds_any_plan).collect();
    assert_eq!(any, [true, true, true, false, false, false, false, true]);
    // a canary's plan: field holds its plan; only its task is a replay
    let canary = items_of(concat!(
        r#"[{"from":"canary","task":"Phase 1 of /a/my-plan.md"},{"from":"session","task":"Phase 1 of /a/my-plan.md"},"#,
        r#"{"from":"canary","plan":"/a/my-plan.md"}]"#
    ));
    let holds: Vec<_> = canary
        .iter()
        .map(|i| i.holds_plan("/b/my-plan.md"))
        .collect();
    assert_eq!(holds, [false, true, true]);
}

#[test]
fn a_phase_reference_starts_a_word_and_a_cited_path_after_it_is_not_held() {
    let held = |task: &str| {
        let it = Item {
            task: task.into(),
            ..crate::queue::fixture::owned("", "")
        };
        it.holds_plan("/b/p.md")
    };
    assert!(held("(PHASE 2 of the plan /a/p.md)"));
    assert!(held("row title\nbody\nPhase 2 of the plan /a/p.md: go"));
    assert!(held("see phase 1 of /a/q.md\nPhase 4 of /a/p.md"));
    assert!(!held("subphase 2 of /a/p.md"));
    assert!(!held("Phase 2 of /a/q.md and /a/p.md"));
    assert!(!held("Phase 2 of /a/q.md: see /a/p.md"));
    assert!(!held("Phase 2 and  3 of /a/p.md"));
    assert!(!held("Phase 2 of the plan p.md"));
}

#[test]
fn an_adopted_stand_in_yields_its_pr_to_the_item_that_names_it_unless_its_session_runs() {
    // ar-11516: the adopted item was queued first, so by queue order alone it outranked ar-11167.
    let mut items = [
        item(
            "slug: pr-o-r-6832\nfrom: auto:adopt\nqueued: 2026-12-22T13:41:07Z\npr: o/r#6832",
            "t",
        ),
        item(
            "slug: ar-11167\nfrom: board:agent-runtime:ar-11167\nqueued: 2026-12-22T14:36:26Z\nopen_pr: o/r#6832",
            "t",
        ),
    ];
    let of = |items: &[Item], me: &'static str| -> Vec<String> {
        let q = Ask {
            kind: "pr",
            value: "o/r#6832",
            me,
            twin: true,
            ..Ask::default()
        };
        owners(items, &q)
            .unwrap()
            .into_iter()
            .map(|it| it.slug.clone())
            .collect()
    };
    for st in ["review", "queued"] {
        items.iter_mut().for_each(|it| it.state = st.into());
        assert_eq!(of(&items, "pr-o-r-6832"), ["ar-11167"], "{st}");
        assert_eq!(of(&items, "ar-11167"), Vec::<String>::new(), "{st}");
        assert_eq!(of(&items, "new"), ["ar-11167", "pr-o-r-6832"], "{st}");
    }
    // NEGATIVE CONTROL: a running adopted item is a live session on the PR, so it owns it.
    items[0].state = "running".into();
    items[1].state = "review".into();
    assert_eq!(of(&items, "ar-11167"), ["pr-o-r-6832"]);
    assert!(!stand_in(&items[0]) && !stand_in(&items[1]));
}
