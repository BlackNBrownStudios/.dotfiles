use super::*;
use crate::display::Shown;
use crate::flow::tests::{fed, pipe, queue, shipped, stages};
use crate::pipeline::Pipeline;
use crate::queue::LIST_FAILED;
use crate::settings_live::{HoldRow, Holds};

const NOW: i64 = 1_794_000_000; // mechanism: a fixed clock for the tests

fn rail(q: &Queue, read: &Result<Option<Pipeline>, String>, st: &Stages) -> Rail {
    Rail::build(Some(q), Some(read), fed(), st, NOW)
}

fn chain_of(q: &Queue, read: &Result<Option<Pipeline>, String>, st: &Stages) -> Chain {
    chain_with(q, read, fed(), st)
}

/// The chain over an explicit board feed read; `Board::default()` is a feed not read.
fn chain_with(
    q: &Queue,
    read: &Result<Option<Pipeline>, String>,
    board: Board,
    st: &Stages,
) -> Chain {
    let ready = Ready::default();
    Chain::build(
        &Rail::build(Some(q), Some(read), board, st, NOW),
        st,
        &Feeds {
            queue: q,
            sessions: &[],
            hosts: &[],
            unheld: Unheld::Unasked,
            ready: &ready,
            candidates: &[],
            merged: None,
            now: NOW,
        },
    )
}

fn node<'a>(c: &'a Chain, key: &str) -> &'a ChainNode {
    c.nodes.iter().find(|n| n.key == key).expect(key)
}

#[test]
fn one_node_per_chip_state_in_registry_order_and_waiting_is_not_on_it() {
    let c = chain_of(&queue(), &Ok(Some(pipe(0.5))), &stages());
    let keys: Vec<_> = c.nodes.iter().map(|n| n.key.as_str()).collect();
    assert_eq!(
        keys,
        ["inbox", "backlog", "queued", "running", "review", "done"]
    );
    let chips: Vec<_> = c.nodes.iter().map(|n| n.chip.full()).collect();
    assert_eq!(
        chips,
        [
            "\u{f01ee}",
            "Board",
            "\u{f027b}",
            "\u{f06a9}",
            "\u{f048b}",
            "\u{f05e0}"
        ]
    );
}

#[test]
fn each_count_is_the_rails_and_done_is_the_items_shipped_today() {
    let q = shipped(queue(), NOW);
    let read = Ok(Some(pipe(0.5)));
    let c = chain_of(&q, &read, &stages());
    let r = rail(&q, &read, &stages());
    for n in &c.nodes {
        let on_rail = r.nodes.iter().find(|x| x.key == n.key).unwrap();
        assert_eq!(n.count, on_rail.count, "{}", n.key);
        assert_eq!(n.to, on_rail.to, "{}", n.key);
    }
    assert_eq!(node(&c, "done").count.as_deref(), Some("1"));
    assert_eq!(
        node(&c, "done").sub.as_ref().map(Shown::full),
        Some("1 check")
    );
    assert_eq!(node(&c, "inbox").count.as_deref(), Some("4"));
}

#[test]
fn an_unread_source_reads_dash_and_red_never_zero() {
    // No board feed: the inbox and the backlog have no count. A failed queue list: none of
    // the queue's states do.
    let mut q = queue();
    q.errors.push(crate::display::Shown::note(&format!(
        "{LIST_FAILED}: exit 1"
    )));
    let c = chain_with(&q, &Ok(None), Board::default(), &stages());
    assert_eq!(c.nodes.len(), 6);
    for n in &c.nodes {
        assert_eq!(n.count, None, "{} must not read 0", n.key);
        assert_eq!(n.tone, Level::Bad, "{}", n.key);
        assert_eq!(
            n.why.as_ref().map(Shown::full),
            Some(crate::reading::NOT_READ),
            "{}",
            n.key
        );
    }
}

/// Stages under one hold on `dispatch` of this kind, set by this actor.
fn dispatch_held(kind: &str, by: &str) -> Stages {
    let row = HoldRow {
        resource: "dispatch".into(),
        kind: kind.into(),
        by: by.into(),
        since: "Dec 01 10:00".into(),
        until: "-".into(),
        reason: Shown::note("verify"),
        can_release: true,
        level: "ok",
        ..HoldRow::default()
    };
    let holds = Holds {
        rows: vec![row],
        ..Holds::default()
    };
    Stages::of(Ok(agent_core::stages::fixture()), &holds)
}

#[test]
fn a_node_is_neutral_when_the_arrow_leaving_it_is_held_on_purpose() {
    let held = dispatch_held("resource", "human");
    let read = Ok(Some(pipe(0.5)));
    let c = chain_of(&queue(), &read, &held);
    // Dispatch leaves up next: it is off, not broken, its why is the hold, and no row says it
    // again (Home's line and the waybar hover print the why and then the first row).
    let q = node(&c, "queued");
    assert_eq!(q.tone, Level::Neutral);
    let why = q.why.as_ref().map(Shown::full).unwrap();
    assert!(why.starts_with("held by human"), "{why}");
    assert!(q.rows.iter().all(|r| r != why), "said twice: {:?}", q.rows);
    // NEGATIVE CONTROL: an unread up next says so as its why, so the hold leads its rows.
    let mut unread = queue();
    unread.errors.push(crate::display::Shown::note(&format!(
        "{LIST_FAILED}: exit 1"
    )));
    let u = chain_of(&unread, &read, &held);
    let u = node(&u, "queued");
    assert_eq!(u.tone, Level::Bad, "unread stays red under a hold");
    assert_eq!(
        u.why.as_ref().map(Shown::full),
        Some(crate::reading::NOT_READ)
    );
    assert!(
        u.rows[0].full().starts_with("held by human"),
        "{:?}",
        u.rows
    );
    // Promote is not held: the board node is not neutral for it.
    assert_ne!(node(&c, "backlog").tone, Level::Neutral);
    // pipe(2.0) puts running past its bound, an age and no hold, so no chain node turns red for it.
    let c = chain_of(&queue(), &Ok(Some(pipe(2.0))), &stages());
    assert!(
        c.nodes.iter().all(|n| n.tone != Level::Bad),
        "{:?}",
        c.nodes
    );
}

/// NEGATIVE CONTROL of the test above: the fleet's own load hold, and holds that cannot be read.
#[test]
fn a_node_is_red_under_a_hold_nobody_set_on_purpose_or_one_that_cannot_be_read() {
    let unreadable = Holds {
        error: Some(Shown::note("denied")),
        ..Holds::default()
    };
    let unreadable = Stages::of(Ok(agent_core::stages::fixture()), &unreadable);
    for held in [dispatch_held("load", "shepherd"), unreadable] {
        let c = chain_of(&queue(), &Ok(Some(pipe(0.5))), &held);
        assert_eq!(node(&c, "queued").tone, Level::Bad);
    }
}

#[test]
fn rows_are_capped_at_eight_and_the_rest_counted() {
    let items: Vec<crate::bar::BarItem> = (0..11)
        .map(|i| crate::bar::BarItem {
            slug: format!("s{i}"),
            project: "dotfiles".into(),
            priority: "high".into(),
            title: Shown::name(&format!("task {i}")),
            ..Default::default()
        })
        .collect();
    let ready = Ready {
        total: 20,
        items,
        ..Ready::default()
    };
    let q = queue();
    let st = stages();
    let read = Ok(Some(pipe(0.5)));
    let c = Chain::build(
        &rail(&q, &read, &st),
        &st,
        &Feeds {
            queue: &q,
            sessions: &[],
            hosts: &[],
            unheld: Unheld::Unasked,
            ready: &ready,
            candidates: &[],
            merged: None,
            now: NOW,
        },
    );
    let n = node(&c, "queued");
    assert_eq!(n.rows.len(), ROWS_MAX);
    // 11 sent rows and the rail's lines beyond the cap of 8, and 9 more the bar never sent.
    assert!(n.more >= 3 + 9, "{}", n.more);
    assert_eq!(
        (n.rows[0].full(), n.rows[1].full()),
        ("2 held", "high dotfiles: task 0"),
        "the held count, then what starts next"
    );
}

/// A dotfiles session on opus in `bucket`, with its PR and check state.
fn sess(bucket: &str, pr: Option<&str>, ci: &str, task: &str) -> BarSession {
    BarSession {
        bucket: bucket.into(),
        project: "dotfiles".into(),
        task: Shown::name(task),
        pr: pr.map(Into::into),
        ci: ci.into(),
        runs_on: "opus".into(),
        running: true,
        ..BarSession::default()
    }
}

/// The chain over the test queue with these sessions: one working, one stuck on a green PR, one
/// working on a red PR, one parked, and one working hand session on no running item.
fn chain_with_sessions() -> Chain {
    let hand = BarSession {
        running: false,
        ..sess("WORKING", None, "none", "hand")
    };
    let sessions = [
        sess("WORKING", None, "none", "a"),
        sess("STALLED", Some("12"), "pass", "b"),
        sess("WORKING", Some("13"), "FAIL", "c"),
        sess("PARKED", None, "none", "parked"),
        hand,
    ];
    let (q, st, ready) = (queue(), stages(), Ready::default());
    let read = Ok(Some(pipe(0.5)));
    Chain::build(
        &rail(&q, &read, &st),
        &st,
        &Feeds {
            queue: &q,
            sessions: &sessions,
            hosts: &[],
            unheld: Unheld::Unasked,
            ready: &ready,
            candidates: &[],
            merged: None,
            now: NOW,
        },
    )
}

#[test]
fn the_session_and_ci_rows_hold_only_their_own_sessions_worst_first() {
    let c = chain_with_sessions();
    let run = node(&c, "running");
    assert_eq!(
        run.rows
            .iter()
            .filter(|r| r.full().contains("parked"))
            .count(),
        0
    );
    // Negative control: a working session on no running item is not this stage's work.
    assert_eq!(
        run.rows
            .iter()
            .filter(|r| r.full().contains("hand"))
            .count(),
        0
    );
    assert!(run
        .rows
        .iter()
        .any(|r| r.full().starts_with("dotfiles a, ")));
    let ci = node(&c, "review");
    assert!(
        ci.rows[0].full().starts_with("PR #13 fail"),
        "{:?}",
        ci.rows
    );
    assert!(
        ci.rows[1].full().starts_with("PR #12 pass"),
        "{:?}",
        ci.rows
    );
    // The dropdown's table: one cell row per list row, lined up under the head.
    assert_eq!(run.table.len(), 3);
    for (i, cells) in run.table.iter().enumerate() {
        let row = &run.rows[run.table_at + i];
        assert!(
            row.full().contains(cells.last().unwrap().as_str()),
            "{row} vs {cells:?}"
        );
    }
    assert_eq!(ci.head, ["PR", "CI", "PROJECT", "TASK"]);
    assert_eq!(ci.table[0], ["#13", "fail", "dotfiles", "c"]);
}

#[test]
fn a_running_row_names_its_sessions_pr_and_checks_stuck_first_then_red() {
    let c = chain_with_sessions();
    let run = node(&c, "running");
    assert_eq!(run.head, ["PROJECT", "STATE", "PR", "IDLE", "ON", "TASK"]);
    assert_eq!(
        run.table[0],
        ["dotfiles", "stuck", "#12 pass", "", "opus", "b"]
    );
    assert_eq!(
        run.table[1],
        ["dotfiles", "working", "#13 fail", "", "opus", "c"]
    );
    // Negative control: a session with no PR has an empty PR cell, not a dash.
    assert_eq!(run.table[2], ["dotfiles", "working", "", "", "opus", "a"]);
    assert!(
        run.rows
            .iter()
            .any(|r| r.full().ends_with("c, opus, PR #13 fail")),
        "{:?}",
        run.rows
    );
}

#[test]
fn only_the_running_node_sums_up_the_machines_and_the_strip_has_none() {
    let c = chain_with_sessions();
    // chain_with_sessions sends no machines: no line is made up from the sessions.
    assert!(c.nodes.iter().all(|n| n.summary.is_empty()));
    let host = BarHost {
        host: "razer-laptop".into(),
        running: 1,
        models: vec![Count {
            part: "opus".into(),
            n: 1,
        }],
        free: Some(14),
        ..BarHost::default()
    };
    let (q, st, ready) = (queue(), stages(), Ready::default());
    let read = Ok(Some(pipe(0.5)));
    let hosts = [host];
    let with = |unheld: Unheld| {
        Chain::build(
            &rail(&q, &read, &st),
            &st,
            &Feeds {
                queue: &q,
                sessions: &[],
                hosts: &hosts,
                unheld,
                ready: &ready,
                candidates: &[],
                merged: None,
                now: NOW,
            },
        )
    };
    // An ended item is in the count's sub, not a summary line of its own.
    for u in [
        Unheld::Ended(1),
        Unheld::Ended(0),
        Unheld::Unasked,
        Unheld::Unread,
    ] {
        assert_eq!(
            node(&with(u), "running").summary,
            ["razer-laptop 1 running, 14 free (opus 1)"],
            "{u:?}"
        );
    }
    assert!(with(Unheld::Ended(0))
        .nodes
        .iter()
        .filter(|n| n.key != "running")
        .all(|n| n.summary.is_empty()));
}

#[test]
fn running_summary_keeps_each_host_note_below_its_machine_and_omits_absent_notes() {
    let full = format!("{}booted 3d ago", "WorkerAlert firing, ".repeat(20));
    let note = Shown::note(&full);
    assert_ne!(note.text(), note.full());
    let hosts = [
        BarHost {
            host: "worker-a".into(),
            note: Some(note),
            ..BarHost::default()
        },
        BarHost {
            host: "worker-b".into(),
            ..BarHost::default()
        },
        BarHost {
            host: "worker-c".into(),
            note: Some(Shown::note("booted 1d ago")),
            ..BarHost::default()
        },
    ];
    let (q, st, ready) = (queue(), stages(), Ready::default());
    let chain = Chain::build(
        &rail(&q, &Ok(Some(pipe(0.5))), &st),
        &st,
        &Feeds {
            queue: &q,
            sessions: &[],
            hosts: &hosts,
            unheld: Unheld::Unasked,
            ready: &ready,
            candidates: &[],
            merged: None,
            now: NOW,
        },
    );
    let running = node(&chain, "running");
    let serialized = serde_json::to_value(running).unwrap();
    assert_eq!(
        serialized["summary"],
        serde_json::json!([
            "worker-a 0 running",
            format!("  {full}"),
            "worker-b 0 running",
            "worker-c 0 running",
            "  booted 1d ago",
        ])
    );
    assert!(chain
        .nodes
        .iter()
        .filter(|n| n.key != "running")
        .all(|n| n.summary.is_empty()));
}

/// The chain over three running items, the sessions fed as `unheld` says.
fn three_running(unheld: Unheld) -> Chain {
    let mut q = queue();
    for slug in ["r2", "r3"] {
        q.items.push(crate::queue::Item {
            slug: slug.into(),
            state: crate::queue::State::Running,
            ..crate::queue::Item::default()
        });
    }
    let (st, ready) = (stages(), Ready::default());
    let read = Ok(Some(pipe(0.5)));
    Chain::build(
        &rail(&q, &read, &st),
        &st,
        &Feeds {
            queue: &q,
            sessions: &[],
            hosts: &[],
            unheld,
            ready: &ready,
            candidates: &[],
            merged: None,
            now: NOW,
        },
    )
}

#[test]
fn running_counts_live_sessions_and_says_the_ended_ones_return_to_the_queue() {
    // 3 running items, 1 with a live session: Running reads 1, the other 2 beside it (ar-11644).
    let c = three_running(Unheld::Ended(2));
    let n = node(&c, "running");
    assert_eq!(n.count.as_deref(), Some("1"));
    assert_eq!(
        n.sub.as_ref().map(Shown::full),
        Some("2 ended, returning to queue")
    );
    assert!(c.line.full().contains(&format!("{} 1", n.chip.full())));
    // Negative controls: every item held reads all 3 and no ended sub; a surface that reads no
    // sessions keeps the queue's count.
    let held = three_running(Unheld::Ended(0));
    assert_eq!(node(&held, "running").count.as_deref(), Some("3"));
    assert!(node(&held, "running")
        .sub
        .as_ref()
        .is_none_or(|s| !s.full().contains("ended")));
    assert_eq!(
        node(&three_running(Unheld::Unasked), "running")
            .count
            .as_deref(),
        Some("3")
    );
}

#[test]
fn running_reads_unknown_never_zero_when_the_sessions_were_not_read() {
    let c = three_running(Unheld::Unread);
    let n = node(&c, "running");
    assert_eq!(n.count, None);
    assert_eq!(n.said(), "-");
    assert_eq!(n.tone, Level::Bad);
    assert!(n
        .why
        .as_ref()
        .is_some_and(|w| w.full().contains("not read")));
    // Negative control: the other nodes keep their counts.
    assert!(node(&c, "queued").count.is_some());
}

#[test]
fn a_registry_that_cannot_be_read_gives_no_node_and_says_why() {
    let st = Stages::of(Err("pipeline: not found".into()), &Holds::default());
    let c = chain_of(&queue(), &Ok(None), &st);
    assert!(c.nodes.is_empty());
    assert_eq!(
        c.error.as_ref().map(Shown::full),
        Some("pipeline: not found")
    );
}

#[test]
fn a_long_list_never_cuts_the_hold_that_explains_the_node() {
    let hold = HoldRow {
        resource: "dispatch".into(),
        kind: "resource".into(),
        by: "human".into(),
        since: "Dec 01 10:00".into(),
        until: "-".into(),
        reason: Shown::note("verify"),
        can_release: true,
        level: "ok",
        ..HoldRow::default()
    };
    let st = Stages::of(
        Ok(agent_core::stages::fixture()),
        &Holds {
            rows: vec![hold],
            ..Holds::default()
        },
    );
    let items = (0..12).map(|i| crate::bar::BarItem {
        title: Shown::name(&format!("t{i}")),
        ..Default::default()
    });
    let ready = Ready {
        total: 12,
        items: items.collect(),
        ..Ready::default()
    };
    let q = queue();
    let read = Ok(Some(pipe(0.5)));
    let c = Chain::build(
        &rail(&q, &read, &st),
        &st,
        &Feeds {
            queue: &q,
            sessions: &[],
            hosts: &[],
            unheld: Unheld::Unasked,
            ready: &ready,
            candidates: &[],
            merged: None,
            now: NOW,
        },
    );
    // The hold is the why, outside the row cap, and the rows are the list's.
    let n = node(&c, "queued");
    let why = n.why.as_ref().map_or("", Shown::full);
    assert!(why.starts_with("held by human"), "{:?}", n.why);
    let held = |r: &Shown| r.full().starts_with("held by human");
    assert!(!n.rows.iter().any(held), "{:?}", n.rows);
    assert_eq!(n.rows.len(), ROWS_MAX);
}

#[test]
fn a_registry_with_no_chip_says_so_instead_of_drawing_nothing() {
    let mut reg = agent_core::stages::fixture();
    reg.states.iter_mut().for_each(|s| s.chip.clear());
    let st = Stages::of(Ok(reg), &Holds::default());
    let c = chain_of(&queue(), &Ok(None), &st);
    assert!(c.nodes.is_empty());
    assert_eq!(
        c.error.as_ref().map(Shown::full),
        Some("no state in the pipeline has a chip")
    );
}

#[test]
fn the_strip_is_the_rails_six_counts_and_the_chain_the_bar_publishes_says_the_same() {
    let q = shipped(queue(), NOW);
    let read = Ok(Some(pipe(0.5)));
    let st = stages();
    let r = rail(&q, &read, &st);
    let strip = Chain::strip(&r, &st, &q, NOW);
    let full = chain_of(&q, &read, &st);
    let counts = |c: &Chain| c.nodes.iter().map(|n| n.count.clone()).collect::<Vec<_>>();
    assert_eq!(counts(&strip), counts(&full));
    assert_eq!(strip.nodes.len(), 6);
    for n in &strip.nodes {
        let on_rail = r.nodes.iter().find(|x| x.key == n.key).unwrap();
        assert_eq!(n.count, on_rail.count, "{}", n.key);
    }
}

#[test]
fn the_line_names_each_node_and_reads_dash_for_an_unread_count() {
    let c = chain_of(&shipped(queue(), NOW), &Ok(Some(pipe(0.5))), &stages());
    assert_eq!(c.line, c.joined(false));
    assert!(
        c.line.full().starts_with("\u{f01ee} 4 Board "),
        "{}",
        c.line
    );
    assert!(c.line.full().contains("\u{f06a9} "), "{}", c.line);
    assert!(c.line.full().ends_with("\u{f05e0} 1"), "{}", c.line);
    // No icon font: the running node is its label.
    let plain = c.joined(true);
    assert!(plain.is_ascii(), "{plain}");
    assert!(plain.starts_with("Inbox 4 Board "), "{plain}");
    assert!(plain.contains("Running "), "{plain}");

    let mut q = queue();
    q.errors.push(crate::display::Shown::note(&format!(
        "{LIST_FAILED}: exit 1"
    )));
    let unread = chain_with(&q, &Ok(None), Board::default(), &stages());
    assert!(
        unread.line.full().contains("\u{f01ee} -"),
        "{}",
        unread.line
    );
    assert!(!unread.line.full().contains(" 0"), "{}", unread.line);
}

#[test]
fn counts_past_999_are_said_in_thousands() {
    assert_eq!(compact("1448"), "1.4k");
    assert_eq!(compact("12000"), "12k");
    assert_eq!(compact("999"), "999");
    assert_eq!(compact("-"), "-");
}

#[test]
fn the_notice_names_the_worst_node_and_why_and_a_calm_chain_has_none() {
    assert_eq!(Chain::default().notice(), None);
    let mut q = queue();
    q.errors.push(crate::display::Shown::note(&format!(
        "{LIST_FAILED}: exit 1"
    )));
    let c = chain_with(&q, &Ok(None), Board::default(), &stages());
    let said = c.notice().expect("an unread chain says why");
    assert!(said.contains("not read"), "{said}");
    assert!(said.starts_with(c.nodes[0].label.full()), "{said}");
}

#[test]
fn a_neutral_node_needs_no_notice() {
    let mut c = chain_of(&queue(), &Ok(None), &stages());
    for n in &mut c.nodes {
        n.tone = Level::Ok;
    }
    c.nodes[1].tone = Level::Neutral;
    assert_eq!(c.notice(), None);
    c.nodes[2].tone = Level::Warn;
    assert!(c
        .notice()
        .is_some_and(|s| s.starts_with(c.nodes[2].label.full())));
}
