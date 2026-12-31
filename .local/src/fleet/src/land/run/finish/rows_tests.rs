//! The item side of a landing: which item it records, the row a PR body's `Task:` line links, where the item's row
//! closes once a triage moved it, and the move to done after the rows it takes. These were agent_land_plan_rows.bats
//! cases; the joins on the real notes and agent-queue stay there (end to end).

use super::super::Land;
use super::plan_tests::{close_of, landed, CLOSE, OWNER, PROOF};
use crate::land::gate::Stop;
use fleet_base::test_util::calls::Script;

const SHOW: &str = "agent-queue show";
const BOARD: &str = "notes board --json";

/// The landing of PR 42, answered from C, for ITEM, whose record is IT and whose PR body is BODY, its row read from the record.
fn item(c: &Script, item: &str, it: &str, body: &str) -> Land {
    let mut l = landed(c, item, it, "", "");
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
    c.ok(SHOW, it)
        .ok("agent-core forge gh-files", "")
        .ok("agent-queue ", "");
    let mut l = landed(&c, "phase", it, "", "");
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
    c.ok(SHOW, it)
        .ok("agent-core forge gh-files", "")
        .ok("agent-queue ", "");
    let mut l = landed(&c, "phase", it, "", "");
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
    c.ok(SHOW, it)
        .ok("agent-core forge gh-files", "")
        .ok("agent-queue ", "");
    let mut l = item(&c, "tidy-loader", it, "");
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
    let mut l = item(&c, "tidy-loader", r#"{"landed_by":"old=o/r#1"}"#, "");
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
        let mut l = item(&c, "tidy-loader", "{}", &body);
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
    let mut l = item(&c, "tidy-loader", "{}", "Task: ar-77\n");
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
    let mut l = item(&c, "pr-o-r-42", "{}", "The change.\nTask: ucp-1925\n");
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
    let c = Script::new();
    let mut done = item(&c, "tidy-loader", "{}", "Task: ar-1\n");
    done.c.done_as = "more".into();
    assert_eq!(done.link_task_row(), Ok(()));
    let mut own = item(&c, "ship", r#"{"row":"dotfiles:ship it"}"#, "Task: ar-1\n");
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
    .ok("agent-core forge gh-files", "")
    .ok("agent-queue ", "");
    let mut l = item(&c, "shape-grow", "{}", "");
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
        let mut l = item(&c, slug, it, "");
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
            &c,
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
    let mut l = landed(&c, "", "{}", "", "");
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
