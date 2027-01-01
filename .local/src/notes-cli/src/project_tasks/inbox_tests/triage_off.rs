//! While inbox-triage is off (`agentctl enabled inbox-triage` exits 1), nothing files an outbox line:
//! a writer whose row would wait there files it on its board itself, under the checks triage gives a
//! follow-up, and `notes outbox file` files the lines already waiting (ar-7321).

use super::*;

fn s(v: &str) -> Option<String> {
    Some(v.to_string())
}

/// fleet-dispatch's own shell, the runner `file_row` writes as.
fn runner() -> Writer {
    Writer::of(None, None, s("fleet-dispatch"), None, &[], false)
}

/// A dispatched session on a queue item.
fn queue_session() -> Writer {
    Writer::of(s("q1"), s("c1"), None, None, &[], false)
}

#[test]
fn with_triage_off_a_runner_and_any_session_file_their_own_rows_and_with_it_on_they_wait() {
    // The human's own claude session takes the one path too (ar-7422).
    let own_session = || Writer::of(None, s("c1"), None, None, &[], false);
    for w in [runner, queue_session, own_session] {
        let on = w().triage(Triage::On);
        assert!(on.inboxes() && !on.self_files() && !on.gated() && !on.held_to_grammar());
        let off = w().triage(Triage::Off);
        assert!(!off.inboxes() && off.self_files() && off.gated() && off.held_by_pause());
        assert_eq!(off.added_why().as_deref(), Some(TRIAGE_OFF));
    }
    // A claude session's own row is held to triage's grammar; a runner's is its template's.
    assert!(queue_session().triage(Triage::Off).held_to_grammar());
    assert!(own_session().triage(Triage::Off).held_to_grammar());
    assert!(!runner().triage(Triage::Off).held_to_grammar());
    // NEGATIVE CONTROL: the person files directly either way.
    let person = || Writer::of(None, None, None, None, &[], false);
    for t in [Triage::On, Triage::Off] {
        let w = person().triage(t);
        assert!(!w.inboxes() && !w.self_files() && !w.gated(), "{t:?}");
    }
}

#[test]
fn with_triage_off_an_automated_add_lands_on_the_board_and_with_it_on_it_goes_to_the_outbox() {
    let v = vault("triage-off-add", "", "");
    let add = |w: &Writer, text: &str| {
        intake::file(
            &v.p,
            &v.log,
            &intake::Intake {
                name: "scratch",
                text,
                details: &brief(),
                to: None,
                want: None,
                lane: Lane::Agent,
                writer: w,
            },
            None,
        )
        .unwrap()
    };
    let board =
        || fs::read_to_string(v.root.join("projects/scratch/README.md")).unwrap_or_default();
    assert_eq!(
        add(
            &runner().triage(Triage::On),
            "fix(red): an on-branch row #size/s #high #why/red-main"
        ),
        EXIT_INBOXED
    );
    assert_eq!(crate::outbox::lines(&v.p).unwrap().len(), 1);
    assert!(!board().contains("on-branch"), "{}", board());
    assert_eq!(
        add(
            &runner().triage(Triage::Off),
            "fix(red): an off-branch row #size/s #high #why/red-main"
        ),
        0
    );
    assert!(
        board().contains("- [ ] fix(red): an off-branch row #size/s #why/red-main"),
        "{}",
        board()
    );
    assert_eq!(
        crate::outbox::lines(&v.p).unwrap().len(),
        1,
        "the off branch wrote no outbox line"
    );
    // Its own checks still hold it: the same row again is a twin (exit 3), not a second row.
    assert_eq!(
        add(
            &runner().triage(Triage::Off),
            "fix(red): an off-branch row #size/s #high #why/red-main"
        ),
        3
    );
    assert_eq!(board().matches("off-branch").count(), 1, "{}", board());
}

#[test]
fn outbox_file_files_each_automated_line_and_leaves_the_humans_words() {
    let v = vault("triage-off-pass", "", "## Tasks\n");
    for line in [
        "#agent #p:scratch #from/ar-1 fix(cli): a waiting row #size/s #high #why/red-main",
        "#p:scratch #agent #from/fleet-dispatch #want/outbox fix(cli): a second row #size/s #high #why/red-main",
        "#agent #p:scratch #from/ar-2 fix(cli): a waiting row #size/s #high #why/red-main",
        "#p:scratch fix(cli): the human typed this #high",
        "Dialogue is important #urgent",
        "#agent #p:scratch #from/ar-3 not a typed row",
    ] {
        put_briefed(&v, line);
    }
    assert_eq!(
        crate::outbox::file_lines(&v.p, &v.log, true, None).unwrap(),
        0
    );
    // ar-2 repeats ar-1's line, so it joined it at write: five wait, one naming both.
    let w = crate::outbox::lines(&v.p).unwrap();
    let joined = w[0].text.ends_with("#from/ar-2");
    assert!(joined && w.len() == 5, "a dry run writes nothing");
    assert_eq!(
        crate::outbox::file_lines(&v.p, &v.log, false, None).unwrap(),
        0
    );
    let board = fs::read_to_string(v.root.join("projects/scratch/README.md")).unwrap();
    assert_eq!(
        board
            .matches("- [ ] fix(cli): a waiting row #size/s #why/red-main")
            .count(),
        1,
        "{board}"
    );
    assert!(
        board.contains("- [ ] fix(cli): a second row #size/s #why/red-main #c"),
        "{board}"
    );
    assert!(
        board.contains("#requested"),
        "a #want/ line's row is the human's ask: {board}"
    );
    assert!(
        !board.contains("#from/") && !board.contains("#p:"),
        "{board}"
    );
    let left: Vec<String> = crate::outbox::lines(&v.p)
        .unwrap()
        .into_iter()
        .map(|l| l.text)
        .collect();
    assert_eq!(
        left,
        [
            "#p:scratch fix(cli): the human typed this #high",
            "Dialogue is important #urgent",
            "#agent #p:scratch #from/ar-3 not a typed row",
        ],
        "filed and twin lines dropped, the human's words and an untyped line left"
    );
}

/// An outbox line with a brief under it, as a session files a follow-up (`--detail goal: ...`).
fn put_briefed(v: &Vault, line: &str) {
    let block = [
        vec![format!("- [ ] {line}")],
        md::detail_lines("", &brief()),
    ]
    .concat();
    crate::outbox::append(&v.p, &v.log, &block).unwrap();
}

#[test]
fn outbox_file_sends_a_line_that_is_not_ready_to_its_projects_inbox() {
    let v = vault("triage-off-unready", "", "## Tasks\n");
    crate::outbox::add(
        &v.p,
        &v.log,
        "#agent #p:scratch #from/ar-4 fix(cli): a bare row #size/s",
    )
    .unwrap();
    // NEGATIVE CONTROL: the same row with its brief is filed on the board.
    put_briefed(
        &v,
        "#agent #p:scratch #from/ar-5 fix(cli): a briefed row #size/s #high #why/red-main",
    );
    assert_eq!(
        crate::outbox::file_lines(&v.p, &v.log, false, None).unwrap(),
        0
    );
    let sheet = v.read();
    let (inbox, tasks) = sheet.split_once("## Tasks").unwrap();
    assert!(
        !tasks.contains("a bare row") && tasks.contains("a briefed row"),
        "{sheet}"
    );
    assert!(
        inbox.contains("fix(cli): a bare row #size/s #agent"),
        "{sheet}"
    );
    assert!(
        crate::outbox::lines(&v.p).unwrap().is_empty(),
        "both lines left the outbox"
    );
}

#[test]
fn with_triage_off_an_agent_lane_epic_goes_to_the_human_sheet_as_triage_would_file_it() {
    let v = vault("triage-off-epic", "", "");
    let w = runner().triage(Triage::Off);
    let rc = intake::file(
        &v.p,
        &v.log,
        &intake::Intake {
            name: "scratch",
            text: "epic(cli): the outbox drains itself",
            details: &[],
            to: None,
            want: None,
            lane: Lane::Agent,
            writer: &w,
        },
        None,
    );
    let sheet = v.read();
    assert!(
        !sheet.contains("epic(cli)"),
        "an epic is never an agent row: {sheet}"
    );
    // Past the agent row's epic refusal: the scratch vault has no tracker code, which only the human
    // sheet's epic filing asks for.
    let e = rc
        .expect_err("scratch has no tracker code for an epic id")
        .to_string();
    assert!(e.contains("no `code`"), "{e}");
    // NEGATIVE CONTROL: the person files directly, so their agent-owned epic is still refused.
    let person = Writer::of(None, None, None, None, &[], false).triage(Triage::Off);
    let rc = intake::file(
        &v.p,
        &v.log,
        &intake::Intake {
            name: "scratch",
            text: "epic(cli): the outbox drains itself",
            details: &[],
            to: None,
            want: None,
            lane: Lane::Agent,
            writer: &person,
        },
        None,
    );
    let e = rc.expect_err("the person's board epic").to_string();
    assert!(e.contains("an epic belongs to the human"), "{e}");
}

#[test]
fn an_outbox_line_files_under_its_writers_name_so_the_cap_counts_it() {
    assert_eq!(
        Writer::outbox_line(None, Some("ar-1")).name.as_deref(),
        Some("ar-1")
    );
    assert_eq!(
        Writer::outbox_line(Some(ORIGIN_PLAN), Some("ar-1"))
            .name
            .as_deref(),
        Some(ORIGIN_PLAN)
    );
    assert_eq!(
        Writer::outbox_line(None, None).name.as_deref(),
        Some(OUTBOX_ORIGIN)
    );
    assert!(Writer::outbox_line(None, None).self_files());
}
