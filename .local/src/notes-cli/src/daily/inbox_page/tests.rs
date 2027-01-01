use super::*;
use crate::md::date as d;

#[test]
fn sheet_actions_list_what_sessions_did_to_your_sheets_and_count_the_rest() {
    use crate::ingest::Event;
    let row = |action, lane, line: &str| {
        let mut e = Event::row(action, "demo", "", lane, line);
        e.ts = "2026-11-05T10:41:00-08:00".into();
        e.by = "human".into();
        e
    };
    let mut events = vec![
        Event::row("added", "outbox", "", "", "- [ ] a drop"),
        row("added", "", "- [ ] filed later"),
        Event::new("filed", "demo", "demo", "filed later"),
        row("added", "", "- [ ] stays put"),
        Event::new("sweep", "outbox", "outbox", "inbox sweep"),
    ];
    for n in 1..=5 {
        let line = format!("- [ ] a row <!-- id:dm-{n} -->");
        events.push(row("edited", "agent", &line));
    }
    // A session closing a row on the human's sheet is the one kind listed.
    let mut closed = row("done", "human", "- [ ] shipped <!-- id:dm-9 -->");
    closed.by = "5227cc0a".into();
    events.push(closed);
    let lines = sheet_actions(&events);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with("10:41 done ") && lines[0].contains("dm-9"),
        "{}",
        lines[0]
    );
    assert!(lines[0].ends_with(": shipped"), "{}", lines[0]);
    // The human's own add and the five agent-lane edits are one count.
    assert_eq!(lines[1], "6 other writes: `notes log`");

    let many: Vec<_> = (0..SHEET_ACTIONS_SHOWN + 2)
        .map(|n| {
            let mut e = row("done", "human", &format!("- [ ] row {n}"));
            e.by = "5227cc0a".into();
            e
        })
        .collect();
    let lines = sheet_actions(&many);
    assert_eq!(lines.len(), SHEET_ACTIONS_SHOWN + 1);
    assert_eq!(lines[0], "+2 older, not shown: `notes log`");
    assert!(lines[1].ends_with("row 2"), "{}", lines[1]);
}

#[test]
fn the_inbox_page_lists_open_decisions_of_both_owners_highest_first_and_counts_the_rest() {
    let root = std::env::temp_dir().join(format!("inbox-decide-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let p = crate::config::test_profile(&root.to_string_lossy());
    let demo = root.join("demo");
    std::fs::create_dir_all(&demo).unwrap();
    std::fs::write(
        demo.join("README.md"),
        "## Tasks\n\
             - [ ] decide(squad): followers that fight with you #low #size/m <!-- id:dm-1 -->\n\
             - [x] decide(old): a settled one <!-- id:dm-2 -->\n\
             - [ ] feat(ui): not a decision <!-- id:dm-3 -->\n\
             - [ ] decide(server): run a home server or not #urgent <!-- id:dm-4 -->\n\
             - [ ] decide(lanes): which lane a game takes #owner/agent <!-- id:dm-9 -->\n",
    )
    .unwrap();
    let bare = |n: &str| n.to_string();
    let dirs = vec![("demo".to_string(), demo.clone())];
    assert_eq!(
        decisions(&dirs, &bare),
        vec![
            "dm-4 demo: run a home server or not (urgent, 0d)",
            "dm-9 demo (agent): which lane a game takes (normal, 0d)",
            "dm-1 demo: followers that fight with you (low, 0d)",
        ]
    );
    // Past the cap the rest are counted per project, most first.
    let big = root.join("big");
    std::fs::create_dir_all(&big).unwrap();
    let rows: String = (1..=12)
        .map(|i| format!("- [ ] decide(x): question {i} <!-- id:bg-{i} -->\n"))
        .collect();
    std::fs::write(big.join("README.md"), format!("## Tasks\n{rows}")).unwrap();
    let both = vec![dirs[0].clone(), ("big".to_string(), big)];
    let lines = decisions(&both, &bare);
    assert_eq!(lines.len(), DECISIONS_SHOWN + 1);
    assert_eq!(lines[0], "dm-4 demo: run a home server or not (urgent, 0d)");
    assert_eq!(lines[DECISIONS_SHOWN], "... and 5 more: big 3, demo 2");
    // On the page: its own section after Needs you, the answer form first.
    let out = status::render(&p.root, &p.daily, &inbox_page_in(&p, &dirs, None));
    let at = |h: &str| out.find(h).unwrap_or_else(|| panic!("{h} missing:\n{out}"));
    assert!(at("## Needs you") < at("## Decisions for you"));
    assert!(at("## Decisions for you") < at("## Handled today"));
    assert!(out.contains(
        "## Decisions for you\nAnswer in the outbox: `<id>: <your answer>`\n\n- dm-4 [["
    ));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn the_inbox_page_shows_where_each_line_went_and_what_waits() {
    use crate::ingest::{record, Event};
    let root = std::env::temp_dir().join(format!("inbox-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let p = crate::config::test_profile(&root.to_string_lossy());
    record(
        &p,
        &Event::new("moved", "outbox", "demo", "loading screens"),
    );
    let mut filed = Event::new("filed", "demo", "demo", "loading screens");
    filed.lane = "human".into();
    filed.id = Some("dm-4".into());
    filed.row = Some("feat(ui): loading screens".into());
    record(&p, &filed);
    let demo = root.join("demo");
    std::fs::create_dir_all(demo.join("agent")).unwrap();
    std::fs::write(demo.join("agent").join("README.md"), "## Tasks\n").unwrap();
    std::fs::write(
            demo.join("README.md"),
            "## Inbox\n- [ ] still in the inbox\n\n## Tasks\n- [ ] feat(ui): loading screens #size/s <!-- id:dm-4 filed:2026-11-05 -->\n",
        )
        .unwrap();
    let mut dup = Event::new("dup", "nc", "nc", "focus and outbox");
    dup.id = Some("nc-9".into());
    record(&p, &dup);
    let mut left = Event::new("left", "outbox", "", "a thought");
    left.why = Some("not a task".into());
    record(&p, &left);
    // A second sweep leaves the same line again: one row, the latest why.
    left.why = Some("still not a task".into());
    record(&p, &left);
    // A line left that is no longer in the outbox is intake's own: counted, never listed.
    record(&p, &Event::new("left", "outbox", "", "gone since"));
    // An ask is listed once however many sweeps made it, and its outbox line not again.
    let mut ask = Event::new("asked", "outbox", "", "pick a colour");
    ask.why = Some("ask-12".into());
    record(&p, &ask);
    record(&p, &ask);
    let mut refused = Event::new("refused", "demo", "", "do the thing #medium");
    refused.why = Some("retired priority #medium".into());
    record(&p, &refused);
    // A refused outbox line still waits there, with intake's reason.
    let mut refused_outbox = Event::new("refused", "outbox", "", "bad #medium");
    refused_outbox.why = Some("retired priority #medium".into());
    record(&p, &refused_outbox);
    let mut plan = Event::new("planned", "demo", "", "feat(ui): a brand kit #size/l");
    plan.id = Some("dm-5".into());
    plan.why = Some("3 plan lines, split into 2 rows".into());
    record(&p, &plan);
    // A verb's own write is not intake: it is counted under the sheets section, never a red row.
    let mut removed = Event::row("removed", "focus", "", "", "- [ ] a Focus row");
    removed.by = "human".into();
    record(&p, &removed);
    for id in ["dm-1", "dm-2"] {
        let line = format!("- [ ] a row <!-- id:{id} -->");
        record(&p, &Event::row("edited", "demo", "", "agent", &line));
    }
    // A session's new row on the human sheet is intake; the human's own add is not.
    let line = "- [ ] decide(squad): followers and a squad that join and fight with you #size/m <!-- id:dm-6 -->";
    let mut session_add = Event::row("added", "demo", "", "human", line);
    session_add.by = "5227cc0a".into();
    record(&p, &session_add);
    let mut own_add = Event::row("added", "demo", "", "human", "- [ ] mine <!-- id:dm-8 -->");
    own_add.by = "human".into();
    record(&p, &own_add);
    let mut agent_filed = Event::new("filed", "outbox", "demo", "a follow-up");
    agent_filed.lane = "agent".into();
    agent_filed.id = Some("dm-7".into());
    agent_filed.row = Some("test(x): a follow-up".into());
    record(&p, &agent_filed);
    // The queue, dispatch and land steps share the record and stay off the page.
    for (stage, action) in [
        ("queue", "item-moved"),
        ("dispatch", "started"),
        ("land", "merged"),
    ] {
        let mut chain = Event::new(action, "demo", "running", "a queued task");
        chain.stage = Some(stage.into());
        record(&p, &chain);
    }
    record(
        &p,
        &Event::new("moved", "focus", "demo", "still in the inbox"),
    );
    std::fs::write(
            &p.outbox,
            "# Outbox\n\n## Outbox\n- [ ] new one\n- [ ] a thought\n- [ ] a thought\n- [ ] pick a colour\n- [ ] bad #medium\n",
        )
        .unwrap();
    let page = inbox_page_in(
        &p,
        &[("demo".into(), demo)],
        Some("87% untouched (7d, 7 of 8 right, 1 pending, triage-untouched)"),
    );
    let out = status::render(&p.root, &p.daily, &page);
    // An event row leads with its HH:MM, the test's clock: mask it.
    let masked = crate::ingest::on_day(&p, &dup.ts[..10])
        .iter()
        .fold(out.clone(), |o, e| {
            o.replace(&format!("- {} ", &e.ts[11..16]), "- HH:MM ")
        });
    let body = masked
        .split_once("## Needs you\n")
        .and_then(|(_, b)| b.split_once("\n---\n"))
        .map(|(b, _)| b)
        .unwrap();
    assert_eq!(
            body,
            "\
- HH:MM asked you (outbox): pick a colour
  - answer: agent-ask card ask-12
- waiting in the outbox: new one
- in the outbox, not filed: a thought
  - why: still not a task
- in the outbox, refused: bad #medium
  - why: retired priority #medium

## Handled today
- 2 filed, 1 joined, 1 planned, 1 added by sessions, 1 moved to a project inbox, 2 left, 2 refused; each line and where it went: `notes log`
- dropped today: 0; list: `notes outbox dropped`, `notes ptask <project> inbox dropped`, `notes inbox dropped`

## Waiting in project inboxes
- [[demo/README|demo]]: 1 waiting

## Your sheets, changed by sessions
- 4 other writes: `notes log`
"
        );
    assert!(page.stat.unwrap().ends_with(
            ": 2 filed, 1 joined, 1 planned, 1 added by sessions, 2 left, 1 asked you, 2 refused, 5 waiting (4 in the outbox), 0 captured; triage score 87% untouched (7d, 7 of 8 right, 1 pending, triage-untouched)"
        ));
    assert!(out.contains("\nfiled: made a new row - joined:"), "{out}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn dropped_today_reads_synced_stores_and_ignores_old_and_restored_lines() {
    let root = std::env::temp_dir().join(format!("inbox-dropped-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let p = crate::config::test_profile(&root.to_string_lossy());
    fs::create_dir_all(&p.captures).unwrap();
    let today = d("2026-12-20");
    let gone = "## Dropped\n- gone <!-- at:0 dropped: stale 2026-12-20 by another-host -->\n- old <!-- at:0 dropped: stale 2026-12-19 by human -->\n- undated\n";
    fs::create_dir_all(p.outbox.parent().unwrap()).unwrap();
    fs::write(&p.outbox, format!("## Outbox\n- restored\n\n{gone}")).unwrap();
    fs::write(p.captures.join("2026-12-19.md"), gone).unwrap();
    let sheet = root.join("demo.md");
    fs::write(
        &sheet,
        format!("## Tasks\n- [x] board row <!-- dropped: stale 2026-12-20 by human -->\n\n{gone}"),
    )
    .unwrap();
    let sheets = std::collections::HashMap::from([("demo".into(), sheet.clone())]);
    assert_eq!(dropped_today(&p, &sheets, today).unwrap(), 3);
    fs::write(&sheet, "## Inbox\n- restored\n").unwrap();
    assert_eq!(dropped_today(&p, &sheets, today).unwrap(), 2);
    fs::write(&sheet, [0xff]).unwrap();
    assert!(dropped_today(&p, &sheets, today).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_triage_score_is_judge_evals_cell_for_the_pages_profile_or_none() {
    let root = std::env::temp_dir().join(format!("inbox-score-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let p = crate::config::test_profile(&root.to_string_lossy());
    let stub = |name: &str, body: &str| {
        let f = root.join(name);
        agent_core::exec_stub::write_exec(&f, &format!("#!/usr/bin/env bash\n{body}\n"));
        f.to_string_lossy().into_owned()
    };
    let limit = std::time::Duration::from_secs(20);
    let cell = stub(
        "cell",
        r#"[ "$*" = "inbox-triage --json" ] || exit 2
printf '{"agents":[{"agent":"ask-judge","score_7d":{"text":"x","title":"y"}},{"agent":"inbox-triage","score_7d":{"text":"n<30","title":"7d, 3 of 4 right, %s"}}]}' "$NOTES_PROFILE""#,
    );
    assert_eq!(
        triage_score(&p, &cell, limit).as_deref(),
        Some(format!("n<30 (7d, 3 of 4 right, {})", p.name).as_str())
    );
    let other_lane = stub(
        "other",
        r#"echo '{"agents":[{"agent":"ask-judge","score_7d":{"text":"x","title":"y"}}]}'"#,
    );
    assert_eq!(triage_score(&p, &other_lane, limit), None);
    assert_eq!(
        triage_score(&p, &stub("fails", "echo '{}'; exit 1"), limit),
        None
    );
    assert_eq!(
        triage_score(&p, &root.join("none").to_string_lossy(), limit),
        None
    );
    // A judge-eval that never answers is killed at the guard, not waited on.
    let stuck = stub("stuck", "exec tail -f /dev/null");
    let start = std::time::Instant::now();
    assert_eq!(
        triage_score(&p, &stuck, std::time::Duration::from_millis(300)),
        None
    );
    assert!(start.elapsed() < limit, "waited {:?}", start.elapsed());
    let _ = std::fs::remove_dir_all(&root);
}
