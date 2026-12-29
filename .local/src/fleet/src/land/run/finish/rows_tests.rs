//! The item side of a landing: which item it records, the row a PR body's `Task:` line links, where the item's row
//! closes once a triage moved it, the move to done after the rows it takes, and the approved plan a hand session's row
//! has. These were agent_land_plan_rows.bats cases; the joins on the real notes and agent-queue stay there (end to end).

use super::super::Land;
use super::plan_tests::{close_of, landed, plan, CLOSE, OWNER, PROOF};
use crate::land::gate::Stop;
use crate::test_util::calls::Script;
use crate::test_util::Scratch;

const SHOW: &str = "agent-queue show";
const BOARD: &str = "notes board --json";

/// The landing of PR 42 for ITEM, whose record is IT and whose PR body is BODY, its row read from the record.
fn item(item: &str, it: &str, body: &str) -> Land {
    let mut l = landed(item, it, "", "");
    l.c.body = body.into();
    l.set_row();
    l
}

/// A board feed of ROWS, each `profile project owner id state`, "-" for a null owner.
fn feed(rows: &[&str]) -> String {
    let rows: Vec<String> = rows
        .iter()
        .map(|r| {
            let w: Vec<&str> = r.split(' ').collect();
            let owner = if w[2] == "-" {
                "null".to_string()
            } else {
                format!("\"{}\"", w[2])
            };
            format!(
                r#"{{"profile":"{}","project":"{}","owner":{owner},"id":"{}","state":"{}"}}"#,
                w[0], w[1], w[3], w[4]
            )
        })
        .collect();
    format!(r#"{{"rows":[{}]}}"#, rows.join(","))
}

/// The logged lines holding any of NEEDLES, in order.
fn only(c: &Script, needles: &[&str]) -> Vec<String> {
    c.log()
        .into_iter()
        .filter(|l| needles.iter().any(|n| l.contains(n)))
        .collect()
}

#[test]
fn an_items_takes_close_before_its_move_to_done_so_the_move_pulls_no_row_after_it_11160() {
    // add --plan gates a phase's other rows #after/ the row it runs on, so a move first would start them as sessions
    let it = r#"{"row":"agent-runtime:ar-7","takes":"agent-runtime:ar-8 agent-runtime:ar-9","state":"running"}"#;
    let c = Script::new();
    c.ok(SHOW, it).ok("gh ", "[]").ok("agent-queue ", "");
    let mut l = landed("phase", it, "", "");
    assert!(l.record_merge().is_ok());
    assert_eq!(
        only(&c, &[CLOSE, "agent-queue move"]),
        [
            close_of("phase", "ar-8 ar-9"),
            "agent-queue move phase done --status ok".to_string()
        ]
    );
    // NEGATIVE CONTROL: a --partial landing moves nothing and closes no row it takes
    let c = Script::new();
    c.ok(SHOW, it).ok("gh ", "[]").ok("agent-queue ", "");
    let mut l = landed("phase", it, "", "");
    l.c.partial = true;
    assert!(l.record_merge().is_ok());
    assert!(only(&c, &[CLOSE, "agent-queue move"]).is_empty());
}

#[test]
fn an_item_gets_the_pr_and_this_session_and_moves_to_done_and_one_with_no_row_closes_none() {
    let it = r#"{"state":"running"}"#;
    let c = Script::new();
    c.env("CLAUDE_CODE_SESSION_ID", "sid-l")
        .env("AGENT_QUEUE_ITEM", "");
    c.ok(SHOW, it).ok("gh ", "[]").ok("agent-queue ", "");
    let mut l = item("tidy-loader", it, "");
    assert!(l.record_item().is_ok());
    assert_eq!(l.board_step(), Ok(()));
    let set = only(&c, &["agent-queue set"]);
    assert_eq!(set.len(), 1, "{set:?}");
    assert!(
        set[0].starts_with("agent-queue set tidy-loader pr=o/r#42 merged=fedcba9876543210 ")
            && set[0].ends_with(" closing_pr=o/r#42 landed_by=sid-l=o/r#42"),
        "{}",
        set[0]
    );
    assert_eq!(c.count("agent-queue claim tidy-loader"), 1);
    assert_eq!(c.count("agent-queue move tidy-loader done --status ok"), 1);
    assert_eq!(c.count("notes "), 0);
}

#[test]
fn a_pr_that_names_no_repo_gets_no_landed_by_since_agent_queue_refuses_a_bare_number_2779() {
    let c = Script::new();
    c.env("CLAUDE_CODE_SESSION_ID", "sid-l");
    let mut l = item("tidy-loader", r#"{"landed_by":"old=o/r#1"}"#, "");
    assert_eq!(
        l.landed_by().as_deref(),
        Some("landed_by=old=o/r#1 sid-l=o/r#42")
    );
    l.c.pr_ref = "42".into();
    assert_eq!(l.landed_by(), None);
    // NEGATIVE CONTROL: no session id, no pair either
    c.env("CLAUDE_CODE_SESSION_ID", "");
    l.c.pr_ref = "o/r#42".into();
    assert_eq!(l.landed_by(), None);
}

#[test]
fn an_item_with_no_row_links_the_open_row_its_task_line_names_on_any_board_and_closes_it() {
    for (id, at) in [
        ("ar-1", "dotfiles:ar-1"),
        ("ar-4306", "agent-runtime:ar-4306"),
    ] {
        let (board, _) = at.split_once(':').unwrap();
        let linked = format!(r#"{{"row":"{at}","owner":"agent","profile":"personal"}}"#);
        let c = Script::new();
        c.ok(
            BOARD,
            &feed(&[&format!("personal {board} agent {id} open")]),
        )
        .ok(SHOW, &linked)
        .ok(OWNER, "")
        .ok("agent-queue link", "")
        .ok(" done ", "");
        let body = format!("The change.\nTask: {id}\nRemoved: none, a test body\n");
        let mut l = item("tidy-loader", "{}", &body);
        assert_eq!(l.link_task_row(), Ok(()));
        // link, not set: it marks the row run now, so a landing that stops short leaves no open row to promote (ar-6521)
        assert_eq!(
            c.count(&format!(
                "agent-queue link tidy-loader {at} owner=agent profile=personal"
            )),
            1
        );
        assert_eq!(l.board_step(), Ok(()));
        let close =
            format!("notes --profile personal ptask {board} --owner agent done {id} {PROOF}");
        assert_eq!(c.count(&close), 1, "{:?}", c.log());
    }
}

#[test]
fn a_task_line_naming_no_row_links_none_and_one_naming_a_closed_row_records_it_closed_4231_5591() {
    let c = Script::new();
    c.ok("--id ar-77", r#"{"rows":[]}"#)
        .ok(BOARD, &feed(&["personal dotfiles agent ar-1 open"]));
    let mut l = item("tidy-loader", "{}", "Task: ar-77\n");
    assert_eq!(l.link_task_row(), Ok(()));
    assert!(l.row.is_none());
    assert_eq!(only(&c, &["agent-queue"]), Vec::<String>::new());
    // a closed row is recorded with set, never link, so it is not marked run nor reopened
    let closed = feed(&["bnb unity-core-playground agent ucp-1925 done"]);
    let c = Script::new();
    c.ok("--id ucp-1925", &closed)
        .ok(BOARD, r#"{"rows":[]}"#)
        .ok(
            SHOW,
            r#"{"row":"unity-core-playground:ucp-1925","owner":"agent","profile":"bnb"}"#,
        )
        .ok("agent-queue set", "");
    let mut l = item("pr-o-r-42", "{}", "The change.\nTask: ucp-1925\n");
    assert_eq!(l.link_task_row(), Ok(()));
    assert_eq!(
        only(&c, &["agent-queue set", "agent-queue link"]),
        ["agent-queue set pr-o-r-42 row=unity-core-playground:ucp-1925 owner=agent profile=bnb"]
    );
    assert_eq!(
        l.row.as_ref().map(|r| r.id()).as_deref(),
        Some("unity-core-playground:ucp-1925")
    );
}

#[test]
fn a_done_item_or_one_with_a_row_of_its_own_links_no_task_row_4231() {
    // no rule: any call would panic
    let _c = Script::new();
    let mut done = item("tidy-loader", "{}", "Task: ar-1\n");
    done.c.done_as = "more".into();
    assert_eq!(done.link_task_row(), Ok(()));
    let mut own = item("ship", r#"{"row":"dotfiles:ship it"}"#, "Task: ar-1\n");
    assert_eq!(own.link_task_row(), Ok(()));
    assert_eq!(
        own.row.as_ref().map(|r| r.id()).as_deref(),
        Some("dotfiles:ship it")
    );
}

#[test]
fn a_row_linked_to_the_item_while_it_lands_closes_at_the_board_step_9890() {
    // inbox-triage links an `add --running` item's outbox row whenever its line lands: here during the merge
    let c = Script::new();
    c.ok(
        SHOW,
        r#"{"row":"agent-runtime:ar-9867","owner":"agent","state":"running"}"#,
    )
    .ok(BOARD, r#"{"rows":[]}"#)
    .ok(" done ", "")
    .ok("gh ", "[]")
    .ok("agent-queue ", "");
    let mut l = item("shape-grow", "{}", "");
    assert!(l.row.is_none());
    assert!(l.record_merge().is_ok());
    assert_eq!(l.board_step(), Ok(()));
    assert_eq!(
        c.count(&format!(
            "notes ptask agent-runtime --owner agent done ar-9867 {PROOF}"
        )),
        1
    );
}

#[test]
fn a_row_moved_to_another_board_or_lane_closes_where_it_sits_by_id_and_the_item_follows_it_2751() {
    // a closed copy of the id on the old board and a longer id beside it do not count
    let moved = feed(&[
        "personal shape-city agent ucp-1594 doing",
        "personal unity-core-playground agent ucp-1594 done",
        "personal unity-core-playground agent ucp-15940 open",
    ]);
    let human = feed(&["bnb db human db-14 open"]);
    for (slug, it, board, close, follow) in [
        (
            "cyl",
            r#"{"row":"unity-core-playground:ucp-1594"}"#,
            moved.as_str(),
            "notes --profile personal ptask shape-city --owner agent done ucp-1594",
            "agent-queue set cyl row=shape-city:ucp-1594 owner=agent profile=personal",
        ),
        (
            "stew",
            r#"{"row":"db:db-14","profile":"bnb"}"#,
            human.as_str(),
            "notes --profile bnb ptask db done db-14",
            "agent-queue set stew row=db:db-14 owner=human profile=bnb",
        ),
    ] {
        let c = Script::new();
        c.ok(OWNER, "")
            .ok(BOARD, board)
            .ok(" done ", "")
            .ok("agent-queue set", "");
        let mut l = item(slug, it, "");
        assert_eq!(l.board_step(), Ok(()));
        assert_eq!(
            only(&c, &[" done ", "agent-queue set"]),
            [format!("{close} {PROOF}"), follow.to_string()]
        );
    }
}

#[test]
fn a_row_on_its_recorded_board_on_two_boards_on_the_focus_lane_or_on_none_closes_as_recorded_2751()
{
    for (key, board) in [
        ("db-12", feed(&["bnb db agent db-12 open"])),
        (
            "db-13",
            feed(&["bnb a agent db-13 open", "bnb b agent db-13 open"]),
        ),
        ("db-15", feed(&["bnb db - db-15 open"])),
        // a human item's story row agent-queue add filed: closed like a board item's
        ("db-16", r#"{"rows":[]}"#.to_string()),
    ] {
        let c = Script::new();
        c.ok(OWNER, "").ok(BOARD, &board).ok(" done ", "");
        let mut l = item(
            "menus",
            &format!(r#"{{"row":"db:{key}","profile":"bnb"}}"#),
            "",
        );
        assert_eq!(l.board_step(), Ok(()));
        // no agent-queue set: the item's row stays as recorded
        assert_eq!(
            only(&c, &[" done ", "agent-queue set"]),
            [format!(
                "notes --profile bnb ptask db --owner agent done {key} {PROOF}"
            )],
            "{key}"
        );
    }
}

#[test]
fn a_hand_started_sessions_own_item_is_the_record_and_two_are_refused_before_the_merge() {
    let c = Script::new();
    c.env("AGENT_QUEUE_ITEM", "")
        .ok("agent-queue mine", "by-hand\n")
        .ok(SHOW, r#"{"state":"running"}"#);
    let mut l = landed("", "{}", "", "");
    assert_eq!(l.find_item(""), Ok(false));
    assert_eq!((l.c.item.as_str(), l.c.implied), ("by-hand", true));
    assert_eq!(
        c.log(),
        ["agent-queue mine", "agent-queue show by-hand --json"]
    );
    let c = Script::new();
    c.env("AGENT_QUEUE_ITEM", "")
        .on("agent-queue mine", 2, "", "");
    match l.find_item("") {
        Err(Stop::Die(why)) => assert!(why.contains("pass --item <slug>"), "{why}"),
        other => panic!("not refused: {other:?}"),
    }
    assert_eq!(c.log(), ["agent-queue mine"]);
}

/// A plan store in S holding the `_live` plans NAMED, and the approval ledger LEDGER.
fn store(s: &Scratch, named: &[(&str, &str)], ledger: &str) -> String {
    let live = s.0.join("store/_live");
    let _ = std::fs::remove_dir_all(&live);
    std::fs::create_dir_all(&live).unwrap();
    for (name, text) in named {
        std::fs::write(live.join(name), text).unwrap();
    }
    std::fs::write(s.0.join("store/approved.jsonl"), ledger).unwrap();
    s.0.join("store").display().to_string()
}

/// The plan and phase hand_plan gives the landing of item hand, row dotfiles:ar-7074, from STORE; empty when none.
fn hand(store: &str, it: &str, partial: bool) -> (String, String) {
    let _c = Script::new();
    _c.env("PLAN_LEDGER", "").env("HOME", "/h");
    let mut l = landed("hand", it, "", "");
    (l.c.plan_store, l.c.partial) = (store.into(), partial);
    l.hand_plan();
    let name = l.c.plan.rsplit('/').next().unwrap_or("").to_string();
    (name, l.c.phase)
}

const ROW: &str = r#"{"row":"dotfiles:ar-7074"}"#;

#[test]
fn a_hand_items_row_ticks_the_one_approved_plan_it_has_with_one_open_phase_8335() {
    let s = Scratch::new("land-hand-plan");
    let one = "# the work\n\n## Phases\n\n- [ ] 1. only phase\n";
    let st = store(&s, &[("ar-7074.md", one)], "");
    assert_eq!(
        hand(&st, ROW, false),
        ("ar-7074.md".into(), "1. only phase".into())
    );
    // a ledger plan whose title opens with the row; one whose title opens with a longer id is not it
    let st = store(
        &s,
        &[
            ("some-slug.md", "# ar-7074: the notes job\n\n## Phases\n\n- [ ] 1. build it\n"),
            ("other-slug.md", "# ar-70741: another\n\n## Phases\n\n- [ ] 1. other\n"),
        ],
        "{\"epoch\":1,\"plan\":\"/x/.claude/plans/some-slug.md\"}\n{\"epoch\":2,\"plan\":\"/y/.claude/plans/other-slug.md\"}\n",
    );
    assert_eq!(
        hand(&st, ROW, false),
        ("some-slug.md".into(), "1. build it".into())
    );
}

#[test]
fn a_hand_item_ticks_no_plan_unless_it_is_plain_8335() {
    let s = Scratch::new("land-hand-none");
    let none = (String::new(), String::new());
    let draft = "# ar-7074 draft\n\n## Phases\n\n- [ ] 1. only\n";
    let approved = "{\"epoch\":1,\"plan\":\"/x/draft.md\"}\n";
    // not in the ledger
    assert_eq!(
        hand(&store(&s, &[("draft.md", draft)], ""), ROW, false),
        none
    );
    // NEGATIVE CONTROL: the same plan, approved, is found
    assert_eq!(
        hand(&store(&s, &[("draft.md", draft)], approved), ROW, false).0,
        "draft.md"
    );
    for (name, text, ledger) in [
        // a title that only mentions the row, and a finished plan that opens with it
        (
            "draft.md",
            "# Follow-up to ar-7074\n\n## Phases\n\n- [ ] 1. other\n",
            approved,
        ),
        (
            "draft.md",
            "# ar-7074 part 1\n\n## Phases\n\n- [x] 1. done (#9)\n",
            approved,
        ),
        // two open phases: the PR may be either
        (
            "ar-7074.md",
            "# ar-7074\n\n## Phases\n\n- [ ] 1. a\n- [ ] 2. b\n",
            "",
        ),
        (
            "ar-7074.md",
            "# ar-7074\n\nSuperseded by other.md\n\n## Phases\n\n- [ ] 1. a\n",
            "",
        ),
    ] {
        assert_eq!(
            hand(&store(&s, &[(name, text)], ledger), ROW, false),
            none,
            "{text}"
        );
    }
}

#[test]
fn a_hand_item_ticks_no_plan_beside_a_second_plan_on_a_partial_or_for_an_item_that_names_its_own_8335(
) {
    let s = Scratch::new("land-hand-two");
    let none = (String::new(), String::new());
    // two different plans: the file named for the row and a ledger plan naming it
    let a = "# ar-7074\n\n## Phases\n\n- [ ] 1. a\n";
    let two = store(
        &s,
        &[
            ("ar-7074.md", a),
            ("two.md", "# ar-7074 too\n\n## Phases\n\n- [ ] 1. b\n"),
        ],
        "{\"epoch\":1,\"plan\":\"/x/two.md\"}\n",
    );
    assert_eq!(hand(&two, ROW, false), none);
    let st = store(&s, &[("ar-7074.md", a)], "");
    // --partial finishes no phase, and an item that names a plan of its own keeps it
    assert_eq!(hand(&st, ROW, true), none);
    let own = plan(&s, "own.md", a);
    assert_eq!(
        hand(
            &st,
            &format!(r#"{{"row":"dotfiles:ar-7074","plan":"{own}"}}"#),
            false
        ),
        none
    );
    // NEGATIVE CONTROL: with none of those, its one open phase is the tick
    assert_eq!(hand(&st, ROW, false), ("ar-7074.md".into(), "1. a".into()));
}
