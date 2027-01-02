use super::*;
use agent_core::board_feed;
use serde_json::json;

/// `build` with every kind in `needs`, for the tests of the ranking and the rows themselves;
/// `build` alone moves the agent kinds to `routed` (`Kind::owner`).
fn build_all(
    state: Option<&Value>,
    queue: Option<&Queue>,
    board: Option<&Result<Feed, String>>,
    infra: Option<&Infra>,
    now: i64,
) -> Home {
    let mut h = build(state, queue, board, infra, now);
    h.needs = needs(
        state.unwrap_or(&Value::Null),
        queue,
        board.and_then(|b| b.as_ref().ok()),
        infra,
    );
    h
}

fn infra(cc: Vec<Value>, red: &[&str]) -> Infra {
    let res = |rows: Vec<Value>| {
        crate::prom::flatten(&json!({"status": "success", "data": {"result": rows}})).unwrap()
    };
    let mut i = Infra {
        ok: true,
        ..Default::default()
    };
    i.instant.insert("cc", res(cc));
    i.instant.insert(
        "red",
        res(red
            .iter()
            .map(|r| json!({"metric": {"item": r}, "value": [0, "1"]}))
            .collect()),
    );
    i
}

fn domain(d: &str, v: &str) -> Value {
    json!({"metric": {"__name__": "cc:domain_status", "domain": d}, "value": [0, v]})
}

fn item(slug: &str, state: State, session: Option<&str>) -> Item {
    Item {
        slug: slug.into(),
        state,
        project: "p".into(),
        item_text: format!("Do {slug}."),
        session: session.map(String::from),
        ..Default::default()
    }
}

/// `st` with `lab:repo-agent-9` as a live session that shows no question (WORKING).
fn with_nine(mut st: Value) -> Value {
    let row = json!({"target": "lab/repo-agent-9:1", "bucket": "WORKING"});
    st["sessions"].as_array_mut().unwrap().push(row);
    st
}

/// 2026-11-05T09:00:00-0800, an hour after the fixture's ask.
const NOW: i64 = 1_793_898_000;

fn state() -> Value {
    json!({
        "generated_epoch": NOW,
        "counts": {"WORKING": 2, "NEEDS": 2, "STALLED": 0},
        "sessions": [
            {"target": "lab/repo-agent-1:1", "session_id": "sid-1", "bucket": "NEEDS", "asks": 1, "idle_min": 5, "cwd": "/w/repo", "project": "repo",
             "item": {"slug": "asked", "is": "own"}},
            {"target": "hub/dotfiles:2", "bucket": "NEEDS", "asks": 0, "idle_min": 3,
             "cwd": "/home/k/.dotfiles", "project": "dotfiles", "reason": "waiting on a prompt or permission",
             "item": {"slug": "dialog", "is": "own"}},
            {"target": "lab/repo-agent-2:1", "bucket": "WORKING", "phases_done": 2,
             "phases_total": 4, "next_phase": "three", "item": {"slug": "busy", "is": "own"}},
        ],
        "asks": [
            {"id": "a1", "project": "repo", "question": {"role": "note", "text": "Which one?"}, "session": "repo-agent-1",
             "claude_session": "sid-1", "created": 1793894400},
        ],
        "main": [{"repo": "repo", "reason": "repo red: Tests"}],
    })
}

#[test]
fn a_janitor_need_takes_its_id_from_the_key_and_its_text_from_the_newest_line() {
    let mut st = state();
    st["janitor"] = json!([{"when": "10:50", "who": "janitor",
            "what": "node a quarantine (x3 (06:20Z, 06:50Z, 10:50Z))", "key": "node a quarantine"}]);
    let h = build_all(Some(&st), None, None, None, NOW);
    let n = h.needs.iter().find(|n| n.kind == Kind::Janitor).unwrap();
    assert_eq!(n.id, "janitor:node a quarantine");
    assert!(n.text.full().contains("x3 (06:20Z, 06:50Z, 10:50Z)"));
}

#[test]
fn the_briefing_only_inputs_are_conditions_after_every_wait() {
    let mut st = state();
    st["budget"] = json!([{"runner": "dream", "detail": "day $10.20 of $10.", "at": NOW - 600}]);
    st["janitor"] = json!([{"when": "Fri 06:30", "who": "janitor", "what": "pvc stuck"}]);
    st["holds"] = json!([{"resource": "critical", "since": NOW - 2 * 86400,
            "held": "held 2d by human", "reason": "lockdown."}]);
    let mut failed = item("night-1", State::Done, None);
    failed.tags = "tier3".into();
    failed.status = Some("failed".into());
    failed.finished = Some("2026-11-05T03:00:00-0800".into());
    // Negative controls: a night item that ended ok, and a failed item that was no night task.
    let mut ok = failed.clone();
    ok.slug = "night-ok".into();
    ok.status = Some("ok".into());
    let mut day = failed.clone();
    day.slug = "day-failed".into();
    day.tags = String::new();
    // And one that failed more than a day before the state was written.
    let mut old = failed.clone();
    old.slug = "night-old".into();
    old.finished = Some("2026-11-03T03:00:00-0800".into());
    let q = Queue {
        items: vec![failed, ok, day, old],
        ..Default::default()
    };
    let h = build_all(Some(&st), Some(&q), None, None, NOW);
    let rows: Vec<(Kind, &str)> = h.needs.iter().map(|n| (n.kind, n.id.as_str())).collect();
    assert_eq!(
        rows,
        [
            (Kind::Ask, "a1"),
            (Kind::Session, "hub/dotfiles:2"),
            (Kind::Hold, "hold:critical"),
            (Kind::Budget, "budget:dream"),
            (Kind::Night, "night-1"),
            (Kind::Janitor, "janitor:pvc stuck"),
            (Kind::Nightly, "repo"),
        ]
    );
    let text = |k: Kind| h.needs.iter().find(|n| n.kind == k).unwrap().text.clone();
    assert_eq!(
            text(Kind::Budget),
            "dream stopped at its daily budget: day $10.20 of $10. To go on today: Raise today on its card in Home (agent-web)."
        );
    assert_eq!(
            text(Kind::Hold),
            "Hold critical, held 2d by human: lockdown. Release it once its work is done: Release on its card in Home or Settings (agent-web)."
        );
    assert_eq!(
        text(Kind::Night),
        "Tier-3 task night-1 failed: Do night-1. Run agent-queue show night-1."
    );
    assert_eq!(
        text(Kind::Janitor),
        "Home cluster needs you: pvc stuck (janitor, Fri 06:30)."
    );
    assert!(h
        .needs
        .iter()
        .filter(|n| n.kind >= Kind::Hold)
        .all(|n| n.score.is_none()));
    // A budget stop waits on a raise and a hold on its release, so both filter as Blocked; the
    // rest as Failing.
    let need = |k: Kind| h.needs.iter().find(|n| n.kind == k).unwrap().need;
    assert_eq!(need(Kind::Budget), NeedKind::Blocked);
    assert_eq!(need(Kind::Hold), NeedKind::Blocked);
    // The human's hold stays in Needs you, not routed (`build` alone).
    assert!(build(Some(&st), Some(&q), None, None, NOW)
        .needs
        .iter()
        .any(|n| n.kind == Kind::Hold));
    for k in [Kind::Night, Kind::Janitor] {
        assert_eq!(need(k), NeedKind::Red, "{k:?}");
    }
}

#[test]
fn an_unreadable_signal_source_is_said_not_shown_as_nothing() {
    let mut st = state();
    st["unreadable"] = json!(["ntfy", "agentctl", "epic-idle", "something-else"]);
    let h = build(Some(&st), None, None, None, NOW);
    assert_eq!(
        h.errors[..3],
        [
            "ntfy could not be read, so no janitor lines are shown",
            "agentctl could not be read, so no budget stops are shown",
            "epic-idle could not be read, so no ask is marked as holding an idle epic",
        ]
    );
    assert!(!h.errors.iter().any(|e| e.full().contains("something-else")));
}

#[test]
fn a_queued_item_an_ask_holds_shows_once_under_the_ask() {
    // The asker ended: no live owner and no `task`, as an ask filed from a dispatched session.
    // The item went back to queued with an `ask:<id>=<options>` tag.
    let mut st = with_nine(state());
    st["asks"][0]["claude_session"] = json!("sid-gone");
    let mut by_tag = item("held", State::Queued, None);
    by_tag.tags = "tier2 ask:a1=retry".into();
    let q = Queue {
        items: vec![by_tag],
        ..Default::default()
    };
    let h = build(Some(&st), Some(&q), None, None, NOW);
    assert!(!h.needs.iter().any(|n| n.id == "held"));
    let ask = h.needs.iter().find(|n| n.id == "a1").unwrap();
    assert_eq!(ask.holds_line(), "holds held");
    // Its last session being the asker's holds it the same way, with no tag.
    let mut by_session = item("held", State::Queued, Some("lab:repo-agent-9"));
    by_session
        .extra
        .insert("sessions".into(), json!("sid-old sid-gone"));
    let q = Queue {
        items: vec![by_session.clone()],
        ..Default::default()
    };
    let h = build(Some(&st), Some(&q), None, None, NOW);
    let ask = h.needs.iter().find(|n| n.id == "a1").unwrap();
    assert_eq!(ask.holds_line(), "holds held");
    // Negative controls: an item resumed in a later session is not the ask's, and no queue item
    // is ever a Needs you row of its own.
    by_session
        .extra
        .insert("sessions".into(), json!("sid-gone sid-later"));
    let q = Queue {
        items: vec![by_session],
        ..Default::default()
    };
    let h = build(Some(&st), Some(&q), None, None, NOW);
    assert!(!h.needs.iter().any(|n| n.id == "held"));
    assert_eq!(
        h.needs.iter().find(|n| n.id == "a1").unwrap().holds_line(),
        ""
    );
    // NEGATIVE CONTROL: a tag for another ask holds nothing here.
    let mut other = item("held", State::Queued, None);
    other.tags = "ask:a9".into();
    let q = Queue {
        items: vec![other],
        ..Default::default()
    };
    let h = build(Some(&st), Some(&q), None, None, NOW);
    assert_eq!(
        h.needs.iter().find(|n| n.id == "a1").unwrap().holds_line(),
        ""
    );
}

#[test]
fn a_dead_askers_item_a_trainee_run_ran_after_shows_once_on_the_ask() {
    // The Claude asker ended, then a trainee's opencode session ran the item: the ask's
    // session is no longer the last id in `sessions`, but it is the last Claude one.
    let mut st = with_nine(state());
    st["asks"][0]["claude_session"] = json!("sid-gone");
    let mut held = item("held", State::Queued, Some("lab:repo-agent-9"));
    held.extra
        .insert("sessions".into(), json!("sid-gone ses_eval123"));
    let q = Queue {
        items: vec![held.clone()],
        ..Default::default()
    };
    let h = build(Some(&st), Some(&q), None, None, NOW);
    let asks: Vec<_> = h.needs.iter().filter(|n| n.kind == Kind::Ask).collect();
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].holds_line(), "holds held");
    // Negative control: a Claude session after the asker's is not the ask's.
    held.extra
        .insert("sessions".into(), json!("sid-gone ses_eval123 sid-later"));
    let q = Queue {
        items: vec![held],
        ..Default::default()
    };
    let h = build(Some(&st), Some(&q), None, None, NOW);
    assert_eq!(
        h.needs.iter().find(|n| n.id == "a1").unwrap().holds_line(),
        ""
    );
}

#[test]
fn an_audit_ask_lists_nothing() {
    let mut st = with_nine(state());
    st["asks"][0]["audit_of"] = json!("q1");
    st["asks"][0]["claude_session"] = json!("sid-gone");
    let mut held = item("held", State::Queued, None);
    held.tags = "ask:a1".into();
    let q = Queue {
        items: vec![held],
        ..Default::default()
    };
    let h = build(Some(&st), Some(&q), None, None, NOW);
    assert!(!h.needs.iter().any(|n| n.id == "a1" || n.id == "held"));
    // Negative control: the same ask without audit_of lists.
    st["asks"][0]["audit_of"] = json!("");
    let h = build(Some(&st), None, None, None, NOW);
    assert!(h.needs.iter().any(|n| n.id == "a1"));
}

#[test]
fn an_ask_finds_its_session_by_claude_session_never_by_name() {
    // Negative control: the same fixture with the ask's owner dead. The name still matches a
    // live row (a later session reused it), and the ask holds nothing.
    let mut st = state();
    st["asks"][0]["claude_session"] = json!("sid-dead");
    let h = build(Some(&st), None, None, None, NOW);
    let ask = h.needs.iter().find(|n| n.kind == Kind::Ask).unwrap();
    assert_eq!(ask.target, None);
    assert!(!ask.score.as_ref().unwrap().session);
    // The reused name's own session still needs the human, as its own row.
    assert!(h
        .needs
        .iter()
        .any(|n| n.kind == Kind::Session && n.id == "lab/repo-agent-1:1"));
    // An ask with no owner (headless) blocks no session either.
    st["asks"][0]["claude_session"] = Value::Null;
    let h = build(Some(&st), None, None, None, NOW);
    assert_eq!(
        h.needs.iter().find(|n| n.kind == Kind::Ask).unwrap().target,
        None
    );
    // And the live owner's id finds it whatever name the ask recorded.
    st["asks"][0]["claude_session"] = json!("sid-1");
    st["asks"][0]["session"] = json!("alGRvp");
    let h = build(Some(&st), None, None, None, NOW);
    let ask = h.needs.iter().find(|n| n.kind == Kind::Ask).unwrap();
    assert_eq!(ask.target.as_deref(), Some("lab/repo-agent-1:1"));
    assert!(!h
        .needs
        .iter()
        .any(|n| n.kind == Kind::Session && n.id == "lab/repo-agent-1:1"));
}

#[test]
fn a_session_whose_every_ask_is_parked_is_not_a_needs_you_row() {
    // The human parked its ask, so agent-ask lists it nowhere and the row waits on the human's later step.
    let mut st = state();
    st["asks"] = json!([]);
    st["sessions"][0]["parked_asks"] = json!(1);
    let h = build(Some(&st), None, None, None, NOW);
    assert!(!h.needs.iter().any(|n| n.id == "lab/repo-agent-1:1"));
    // negative control: one of two asks parked, the other is owed now
    st["sessions"][0]["asks"] = json!(2);
    let h = build(Some(&st), None, None, None, NOW);
    assert!(h
        .needs
        .iter()
        .any(|n| n.kind == Kind::Session && n.id == "lab/repo-agent-1:1"));
}

#[test]
fn a_session_held_by_another_sessions_ask_is_one_row_the_asks_own() {
    // The PR's session reads NEEDS on an ask another session filed: the ask's row is the decision (ar-13235).
    let mut st = state();
    st["asks"] = json!([]);
    st["sessions"][0]["asks"] = json!(1);
    st["sessions"][0]["outside_asks"] = json!(1);
    let shown = |st: &Value| {
        let h = build(Some(st), None, None, None, NOW);
        h.needs
            .iter()
            .any(|n| n.kind == Kind::Session && n.id == "lab/repo-agent-1:1")
    };
    assert!(!shown(&st));
    // negative controls: an ask of its own beside it, or a dialog in its own terminal, is its own wait
    st["sessions"][0]["asks"] = json!(2);
    assert!(shown(&st));
    st["sessions"][0]["asks"] = json!(1);
    st["sessions"][0]["dialog"] = json!("plan");
    assert!(shown(&st));
}

#[test]
fn a_row_carries_its_label_holds_and_kind_words_and_an_ask_row_its_whole_record() {
    let h = build_all(Some(&state()), None, None, None, NOW);
    let rows = serde_json::to_value(&h).unwrap()["needs"].clone();
    let by = |id: &str| {
        rows.as_array()
            .unwrap()
            .iter()
            .find(|n| n["id"] == id)
            .unwrap()
            .clone()
    };
    let ask = by("a1");
    assert_eq!(
        (ask["label"].as_str(), ask["what"].as_str()),
        (Some("Question"), Some(""))
    );
    assert_eq!(
        ask["ask"]["id"], "a1",
        "the row holds the record its card draws"
    );
    assert_eq!(ask["ask"]["claude_session"], "sid-1");
    let nightly = by("repo");
    assert_eq!(
        (nightly["label"].as_str(), nightly["what"].as_str()),
        (Some("Failing"), Some("nightly failed"))
    );
    assert!(nightly.get("ask").is_none());
    assert_eq!(by("hub/dotfiles:2")["label"], "Your turn");
}

#[test]
fn the_waiting_count_is_what_needs_you_lists_and_links_home() {
    let h = build(Some(&state()), None, None, None, NOW);
    let w = h.waiting();
    assert_eq!(w.count, h.needs.len());
    // The session behind the ask (lab/repo-agent-1:1) and the one at a dialog (hub/dotfiles:2).
    assert_eq!(w.sessions, 2);
    assert_eq!(w.href, crate::links::Link::tab("home").href());
    assert_eq!(build(None, None, None, None, NOW).waiting().count, 0);
}

#[test]
fn a_rows_holds_line_says_what_it_holds_and_a_priority_alone_is_just_the_tag() {
    let mut h = build_all(Some(&state()), None, None, None, NOW);
    h.needs[0].score = Some(Score {
        holds: Shown::note("session, 2 queued"),
        ..Default::default()
    });
    h.needs[1].score = Some(Score {
        priority: Some("high".into()),
        ..Default::default()
    });
    h.needs[2].score = None;
    let v = serde_json::to_value(&h).unwrap();
    let row = |i: usize| {
        (
            v["needs"][i]["holds"].as_str(),
            v["needs"][i]["holds_line"].as_str(),
        )
    };
    assert_eq!(
        row(0),
        (Some("session, 2 queued"), Some("holds session, 2 queued"))
    );
    assert_eq!(row(1), (Some("#high"), Some("#high")));
    assert_eq!(row(2), (Some(""), Some("")));
}
#[test]
fn a_dialog_is_tagged_with_the_kind_and_label_a_row_of_it_has() {
    assert_eq!(NeedKind::of_dialog("choice").tag().label, "Question");
    assert_eq!(NeedKind::of_dialog("tool").tag().label, "Permission");
    assert_eq!(NeedKind::of_dialog("plan").tag().label, "Plan to approve");
    assert_eq!(NeedKind::of_dialog("text").tag().kind, NeedKind::Turn);
}

/// An item an ask holds, one with a dialog open, and a busy one.
fn asked_queue() -> Queue {
    Queue {
        items: vec![
            item("asked", State::Running, Some("lab:repo-agent-1")),
            item("dialog", State::Running, Some("hub:dotfiles")),
            item("busy", State::Running, Some("lab:repo-agent-2")),
        ],
        ..Default::default()
    }
}

#[test]
fn an_ask_stands_for_its_session_and_its_queue_item_once() {
    let q = asked_queue();
    let h = build_all(Some(&state()), Some(&q), None, None, NOW);
    let rows: Vec<(Kind, &str)> = h.needs.iter().map(|n| (n.kind, n.id.as_str())).collect();
    assert_eq!(
        rows,
        [
            (Kind::Ask, "a1"),
            (Kind::Session, "hub/dotfiles:2"),
            (Kind::Nightly, "repo"),
        ]
    );
    let ask = &h.needs[0];
    assert_eq!(ask.text, "Which one?");
    assert_eq!(ask.target.as_deref(), Some("lab/repo-agent-1:1"));
    // The session row takes its queue item's words, and its age from the idle minutes.
    assert_eq!(h.needs[1].text, "Do dialog");
    assert_eq!(h.needs[1].since, Some(NOW - 180));
    let run = running(&state(), &q, None);
    assert_eq!(run.len(), 3);
    let busy = run.iter().find(|r| r.slug == "busy").unwrap();
    let p = busy.phases.as_ref().unwrap();
    assert_eq!((p.done, p.total), (2, 4));
    assert_eq!(h.errors, ["Prometheus: reading"]);
}

#[test]
fn each_item_finds_the_needs_rows_that_stand_for_it() {
    let h = build_all(Some(&state()), Some(&asked_queue()), None, None, NOW);
    // Each item finds the rows that stand for it, as the pages receive a row.
    let rows_for = |slug| {
        (h.needs_for(slug).iter())
            .map(|v| (v["kind"].clone(), v["id"].clone(), v["label"].is_string()))
            .collect::<Vec<_>>()
    };
    assert_eq!(rows_for("asked"), [(json!("ask"), json!("a1"), true)]);
    assert_eq!(
        rows_for("dialog"),
        [(json!("session"), json!("hub/dotfiles:2"), true)]
    );
    // An item with two pending asks finds both, in the list's order.
    let mut two = h.clone();
    two.needs.push(Need {
        id: "a2".into(),
        ..two.needs[0].clone()
    });
    assert_eq!(
        two.needs_for("asked")
            .iter()
            .map(|v| v["id"].clone())
            .collect::<Vec<_>>(),
        [json!("a1"), json!("a2")]
    );
    // NEGATIVE CONTROL: a running item no row stands for, and a slug no item has, find none.
    assert!(rows_for("busy").is_empty());
    assert!(rows_for("nope").is_empty());
}

#[test]
fn a_running_row_carries_its_board_row_epic_pr_and_ci_and_sorts_and_filters() {
    let mut st = state();
    let s = &mut st["sessions"][2];
    s["eta_epoch"] = json!(NOW - 60);
    s["overdue"] = json!({"phase": "phase 3/4", "age_min": 90, "expected_min": 40});
    s["pr"] = json!("12");
    s["pr_state"] = json!("OPEN");
    s["ci"] = json!("FAIL");
    s["prs"] = json!([{"repo": "o/r", "number": 12, "state": "OPEN"}]);
    // Promoted from a row (`from: board:`), with the row's epic on the board.
    let mut busy = item("busy", State::Running, Some("lab:repo-agent-2"));
    busy.from = Some("board:Trader:tr-9".into());
    // No session: its PR is its own, a Forgejo one with no checks page, and no CI is said.
    let mut lone = item("lone", State::Running, None);
    lone.row_id = Some("trader:tr-50".into());
    lone.pr = Some("https://forge.example.internal/k/r/pulls/3".into());
    let q = Queue {
        items: vec![busy, lone],
        ..Default::default()
    };
    let mut feed = board().unwrap();
    let mut rows = feed.rows.iter_mut();
    let tr9 = rows.find(|r| r.wire.id.as_deref() == Some("tr-9"));
    tr9.unwrap().wire.parent = Some("tr-1".into());
    // The epic's own row names its system, the area the chip groups running work by.
    let mut epic = sheet("tr-1", "agent", "epic", "high", "2026-11-01");
    epic.wire.area = Some("data".into());
    feed.rows.push(epic);
    let run = running(&st, &q, Some(&feed));
    let r = &run[0];
    assert_eq!(r.area.as_deref(), Some("data"));
    assert_eq!(
        (
            r.row_id.as_deref(),
            r.epic.as_deref(),
            r.pr.as_deref(),
            r.pr_url.as_deref()
        ),
        (
            Some("tr-9"),
            Some("tr-1"),
            Some("#12"),
            Some("https://github.com/o/r/pull/12")
        )
    );
    assert_eq!(
        (
            r.pr_state.as_deref(),
            r.ci.as_deref(),
            r.ci_url.as_deref(),
            r.overdue
        ),
        (
            Some("open"),
            Some("fail"),
            Some("https://github.com/o/r/pull/12/checks"),
            true
        )
    );
    let l = &run[1];
    assert_eq!(
        (l.row_id.as_deref(), l.epic.as_deref(), l.area.as_deref()),
        (Some("tr-50"), None, None),
        "a row under no epic has no area, never its own scope"
    );
    assert_eq!(
        (l.pr.as_deref(), l.ci.as_deref(), l.ci_url.as_deref()),
        (Some("#3"), None, None)
    );
    assert!(!l.overdue && l.target.is_none());
    // Without the board the epic is blank, never guessed; the rest still joins.
    let bare = running(&st, &q, None);
    assert_eq!(
        (
            bare[0].epic.as_deref(),
            bare[0].area.as_deref(),
            bare[0].row_id.as_deref()
        ),
        (None, None, Some("tr-9"))
    );
    // Overdue is fleet-sessions' verdict, never a past ETA against a clock of Home's own.
    let mut calm = st.clone();
    calm["sessions"][2]["overdue"] = Value::Null;
    assert!(
        !running(&calm, &q, None)[0].overdue,
        "a past ETA with no verdict is on time"
    );
    // A verdict on a session with no checklist (the one running another plan's phase) still counts.
    let mut runner = calm.clone();
    for k in ["phases_total", "phases_done", "eta_epoch"] {
        runner["sessions"][2][k] = Value::Null;
    }
    runner["sessions"][2]["overdue"] = json!({"phase": "phase 2/3", "age_min": 70});
    let r = &running(&runner, &q, None)[0];
    assert!(
        r.overdue && r.phases.is_none(),
        "the verdict is read from the row"
    );
}

fn score(n: &Need) -> (bool, bool, u64, u64, i64, i64) {
    let s = n.score.as_ref().unwrap();
    (
        s.human,
        s.session,
        s.phases,
        s.dependents,
        s.age_min,
        s.value,
    )
}

#[test]
fn needs_rank_by_what_they_hold_times_how_long_they_waited() {
    let mut st = state();
    st["sessions"] = json!([
        {"target": "lab/big-agent-1:1", "bucket": "NEEDS", "idle_min": 30,
         "phases_done": 1, "phases_total": 4, "cwd": "/w/freqtrade_trading_attempt-agent-1",
         "project": "trader"},
    ]);
    st["asks"] = json!([
        // Ten days old, but the judge said a machine can answer it: below every human row.
        {"id": "auto", "question": "q", "kind": "question", "judge": "take-recommend",
         "recommend": "yes", "created": 1793034000},
        // An approval is the human's whatever the judge said.
        {"id": "appr", "question": "q", "kind": "approval", "judge": "take-recommend",
         "created": 1793897400},
        // A gate is judged like a question: below every human row too.
        {"id": "gate", "question": "q", "kind": "gate", "judge": "take-recommend",
         "recommend": "approve", "created": 1793120400},
        {"id": "old", "question": "q", "created": 1793894400},
        {"id": "undated", "question": "q"},
    ]);
    st["main"] = json!([]);
    let mut parent = item("parent", State::Queued, None);
    parent.tags = "ask:old".into();
    parent.started = Some("2026-11-05T08:40:00-0800".into());
    let kid = |slug: &str, after: &str| {
        let mut i = item(slug, State::Queued, None);
        i.deps = Some(after.into());
        i
    };
    // `after:` is a list: k2 waits on parent among others; k3 names only a look-alike slug.
    let q = Queue {
        items: vec![
            parent,
            kid("k1", "parent"),
            kid("k2", "other parent"),
            kid("k3", "parent-old"),
        ],
        ..Default::default()
    };
    let h = build(Some(&st), Some(&q), None, None, NOW);
    let ids: Vec<&str> = h.needs.iter().map(|n| n.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "old",
            "lab/big-agent-1:1",
            "appr",
            "undated",
            "auto",
            "gate"
        ],
        "the held item is no row of its own: its ask carries what it holds"
    );
    // Only you is the part the shepherd's settle page reads: the 6 rows less the 2 the judge
    // left to a machine, so no reader filters the rows itself.
    assert_eq!((h.waiting().count, h.waiting().human), (6, 4));
    assert!(h.parts().contains(&(ONLY_YOU, 4)));
    // (1 + 2 queued after the item it holds) * 60 min.
    assert_eq!(score(&h.needs[0]), (true, false, 0, 2, 60, 180));
    assert_eq!(h.needs[0].score.as_ref().unwrap().holds, "parent, 2 queued");
    // The project is the one the row carries: a freqtrade_trading_attempt worktree is trader.
    assert_eq!(h.needs[1].project, "trader");
    // (1 + session + 3 phases left) * 30 min.
    assert_eq!(score(&h.needs[1]), (true, true, 3, 0, 30, 150));
    assert_eq!(
        h.needs[1].score.as_ref().unwrap().holds,
        "session, 3 phases"
    );
    assert_eq!(score(&h.needs[2]), (true, false, 0, 0, 10, 10));
    assert_eq!(score(&h.needs[3]).5, 0);
    let auto = &h.needs[4];
    assert_eq!(score(auto), (false, false, 0, 0, 14_400, 14_400));
    assert_eq!(auto.recommend.as_ref().map(Shown::full), Some("yes"));
}

#[test]
fn conditions_follow_every_scored_row_and_carry_no_score() {
    let i = infra(vec![], &["watch:a"]);
    let h = build_all(Some(&state()), None, None, Some(&i), NOW);
    let kinds: Vec<Kind> = h.needs.iter().map(|n| n.kind).collect();
    assert_eq!(kinds, [Kind::Ask, Kind::Session, Kind::Nightly, Kind::Red]);
    assert!(h.needs[2..].iter().all(|n| n.score.is_none()));
    // An ask from the future (a skewed clock) waits zero minutes, never negative.
    let mut st = state();
    st["asks"][0]["created"] = json!(1793984400);
    assert_eq!(
        score(&build_all(Some(&st), None, None, None, NOW).needs[1]).4,
        0
    );
}

#[test]
fn a_stopped_dispatch_leads_needs_you_as_one_unscored_line() {
    let mut st = state();
    st["stopped"] = json!([{"runner": "fleet-dispatch", "since": NOW - 13 * 3600,
            "why": "no account has room",
            "line": "Dispatch stopped 13h: no account has room. Clears when an account is back under its pace."}]);
    let h = build_all(Some(&st), None, None, None, NOW);
    let top = &h.needs[0];
    assert_eq!(top.kind, Kind::Stopped);
    assert_eq!(top.id, "stopped:fleet-dispatch");
    assert!(top.text.full().starts_with("Dispatch stopped 13h: "));
    assert_eq!(top.since, Some(NOW - 13 * 3600));
    assert!(top.score.is_none());
    assert_eq!(serde_json::to_value(top).unwrap()["kind"], "stopped");
    // The rest keep their order; with no hold there is no Stopped row.
    assert_eq!(h.needs[1].kind, Kind::Ask);
    assert!(build_all(Some(&state()), None, None, None, NOW)
        .needs
        .iter()
        .all(|n| n.kind != Kind::Stopped));
}

/// A state with a stopped dispatch, a failed Tier-3 task, a red-now watch and the red nightly
/// `state()` carries: one row of every kind that is agent work.
fn agent_work() -> (Value, Queue, Infra) {
    let mut st = state();
    st["stopped"] = json!([{"runner": "fleet-dispatch", "since": NOW - 3600,
            "why": "no account has room", "line": "Dispatch stopped 1h: no account has room."}]);
    let mut failed = item("night-1", State::Done, None);
    failed.tags = "tier3".into();
    failed.status = Some("failed".into());
    failed.finished = Some("2026-11-05T03:00:00-0800".into());
    let q = Queue {
        items: vec![failed],
        ..Default::default()
    };
    (st, q, infra(vec![], &["watch:a"]))
}

#[test]
fn every_kind_has_one_owner_and_the_agent_kinds_are_exactly_these() {
    let agent = [Kind::Night, Kind::Red, Kind::Nightly, Kind::Stopped];
    let human = [
        Kind::Ask,
        Kind::Session,
        Kind::Sheet,
        Kind::Budget,
        Kind::Janitor,
    ];
    assert!(agent.iter().all(|k| k.owner() == Owner::Agent));
    assert!(human.iter().all(|k| k.owner() == Owner::Human));
}

#[test]
fn a_failed_tier3_task_is_routed_not_needed() {
    let (st, q, _) = agent_work();
    let h = build(Some(&st), Some(&q), None, None, NOW);
    assert!(h.needs.iter().all(|n| n.kind != Kind::Night));
    assert!(h
        .routed
        .iter()
        .any(|n| n.kind == Kind::Night && n.id == "night-1"));
}

#[test]
fn a_red_now_item_is_routed_not_needed() {
    let (st, _, i) = agent_work();
    let h = build(Some(&st), None, None, Some(&i), NOW);
    assert!(h.needs.iter().all(|n| n.kind != Kind::Red));
    let red: Vec<&str> = h
        .routed
        .iter()
        .filter(|n| n.kind == Kind::Red)
        .map(|n| n.text.full())
        .collect();
    assert_eq!(red, ["watch:a"]);
}

#[test]
fn a_red_nightly_is_routed_and_still_names_main_red() {
    let h = build(Some(&state()), None, None, None, NOW);
    assert!(h.needs.iter().all(|n| n.kind != Kind::Nightly));
    assert_eq!(crate::phone::red_repos(&h).len(), 1);
}

#[test]
fn a_stopped_dispatch_is_routed_not_needed() {
    let (st, _, _) = agent_work();
    let h = build(Some(&st), None, None, None, NOW);
    assert!(h.needs.iter().all(|n| n.kind != Kind::Stopped));
    assert_eq!(h.routed[0].kind, Kind::Stopped);
}

#[test]
fn needs_you_lists_only_what_the_human_owns_and_ranks_from_one() {
    let (st, q, i) = agent_work();
    let h = build(Some(&st), Some(&q), None, Some(&i), NOW);
    assert!(h.needs.iter().all(|n| n.kind.owner() == Owner::Human));
    assert!(h.routed.iter().all(|n| n.kind.owner() == Owner::Agent));
    let ranks: Vec<usize> = h.needs.iter().map(|n| n.rank).collect();
    assert_eq!(ranks, (1..=h.needs.len()).collect::<Vec<_>>());
    // The count is the list, and the split sums to it.
    assert_eq!(h.waiting().count, h.needs.len());
    assert_eq!(
        h.split().iter().map(|(_, n)| n).sum::<usize>(),
        h.needs.len()
    );
    // Negative control: the unfiltered list is longer, so a surface counting it would differ.
    assert!(
        build_all(Some(&st), Some(&q), None, Some(&i), NOW)
            .needs
            .len()
            > h.needs.len()
    );
}

fn sheet(id: &str, owner: &str, ty: &str, priority: &str, since: &str) -> Row {
    Row::from(board_feed::Row {
        project: Some("trader".into()),
        owner: Some(owner.into()),
        r#type: Some(ty.into()),
        state: "open".into(),
        priority: priority.into(),
        id: Some(id.into()),
        text: format!("{ty}(markets): do {id} #{priority}"),
        since: Some(since.into()),
        ..Default::default()
    })
}

fn board() -> Result<Feed, String> {
    let mut doing = sheet("tr-9", "human", "run", "urgent", "2026-11-01");
    doing.wire.state = "doing".into();
    Ok(Feed {
        rows: vec![
            sheet("tr-117", "human", "run", "high", "2026-11-01"),
            // A #normal row and an untagged one wait on the sheet, like a #low one.
            sheet("tr-120", "human", "run", "normal", "2026-10-20"),
            sheet("tr-121", "human", "run", "", "2026-10-20"),
            sheet("tr-50", "human", "run", "urgent", "2026-11-04"),
            // Worked by the queue item behind ask a1, so the ask stands for it.
            sheet("tr-51", "human", "decide", "urgent", "2026-11-04"),
            // None of these needs the human: a #low row, work an agent can take, a row on
            // the agent board and a row the human already started.
            sheet("tr-119", "human", "decide", "low", "2026-11-01"),
            sheet("tr-38", "human", "feat", "high", "2026-11-01"),
            sheet("ar-1", "agent", "run", "urgent", "2026-11-01"),
            doing,
        ],
        ..Feed::default()
    })
}

#[test]
fn live_waits_lead_then_sheet_to_dos_by_priority_then_their_wait() {
    let mut asked = item("asked", State::Running, Some("lab:repo-agent-1"));
    asked.row_id = Some("trader:tr-51".into());
    let q = Queue {
        items: vec![asked],
        ..Default::default()
    };
    let h = build_all(Some(&state()), Some(&q), Some(&board()), None, NOW);
    let rows: Vec<(Kind, &str)> = h.needs.iter().map(|n| (n.kind, n.id.as_str())).collect();
    // The #urgent row has waited longer than the ask, but every live wait leads: it stops
    // running work and a to-do does not. The #high row follows the #urgent one; the older
    // normal one waits on the sheet; conditions stay last.
    assert_eq!(
        rows,
        [
            (Kind::Ask, "a1"),
            (Kind::Session, "hub/dotfiles:2"),
            (Kind::Sheet, "tr-50"),
            (Kind::Sheet, "tr-117"),
            (Kind::Nightly, "repo"),
        ]
    );
    let top = &h.needs[2];
    let age = (NOW - day_start("2026-11-04").unwrap()) / 60;
    assert!(age > 60 * 24, "a day-old row waits more than a day: {age}");
    assert_eq!(score(top), (true, false, 0, 0, age, age));
    assert_eq!(top.project, "trader");
    // A note drops the type head and tags: the priority has its own field.
    assert_eq!(top.text, "do tr-50");
    let json = serde_json::to_value(top).unwrap();
    assert_eq!(json["kind"], "sheet");
    assert_eq!(json["score"]["priority"], "urgent");
    assert!(serde_json::to_value(&h.needs[0]).unwrap()["score"]
        .get("priority")
        .is_none());
    // With no board read there are no sheet rows, and nothing else moves.
    let without: Vec<Kind> = build_all(Some(&state()), Some(&q), None, None, NOW)
        .needs
        .iter()
        .map(|n| n.kind)
        .collect();
    assert_eq!(without, [Kind::Ask, Kind::Session, Kind::Nightly]);
}

#[test]
fn a_live_item_hides_each_sheet_row_it_works_or_takes_whatever_the_row_says() {
    let sheet_ids = |q: &Queue| -> Vec<String> {
        build_all(Some(&state()), Some(q), Some(&board()), None, NOW)
            .needs
            .iter()
            .filter(|n| n.kind == Kind::Sheet && n.id != "tr-51") // tr-51 is the ask test's
            .map(|n| n.id.clone())
            .collect()
    };
    // Running with no session, so it is no need itself, and its row was never started: its `row:`
    // and `takes:` still name open human rows.
    let mut running = item("works", State::Running, None);
    running.row_id = Some("trader:tr-117".into());
    running.takes = Some("trader:tr-50".into());
    let mut q = Queue {
        items: vec![running],
        ..Default::default()
    };
    assert!(sheet_ids(&q).is_empty());
    // Negative control: with `takes` and `row` gone, every open row is listed again.
    q.items[0].takes = None;
    q.items[0].row_id = None;
    assert_eq!(sheet_ids(&q), ["tr-50", "tr-117"]);
    // A queued item already claims what it takes (agent-queue's `live_owner`); a done one works
    // nothing.
    q.items[0].takes = Some("trader:tr-50".into());
    q.items[0].state = State::Queued;
    assert_eq!(sheet_ids(&q), ["tr-117"]);
    q.items[0].state = State::Done;
    assert_eq!(sheet_ids(&q), ["tr-50", "tr-117"]);
}

#[test]
fn a_critical_mail_is_its_sheet_row_and_closing_the_row_clears_it_at_once() {
    let mut mail = sheet("ar-9", "human", "check", "high", "2026-11-30");
    mail.wire.project = Some("agent-runtime".into());
    mail.wire.text = "check(mail): answer \"Security alert\" from google #high".into();
    let feed = |m: &Row| {
        Ok(Feed {
            rows: vec![m.clone()],
            ..Feed::default()
        })
    };
    // A surfaced mail in the state document is no source: the row is the only need.
    let mut st = state();
    st["mail"] =
        json!([{"from": "google", "subject": "Security alert", "acct": "personal", "copies": 1}]);
    let open = build(Some(&st), None, Some(&feed(&mail)), None, NOW);
    let ids: Vec<&str> = open
        .needs
        .iter()
        .filter(|n| n.text.full().contains("Security alert"))
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(ids, ["ar-9"]);
    // Negative control: the same row closed leaves nothing about the mail on Needs you.
    mail.wire.state = "done".into();
    let closed = build(Some(&st), None, Some(&feed(&mail)), None, NOW);
    assert!(
        !closed
            .needs
            .iter()
            .any(|n| n.text.full().contains("Security alert")),
        "{:?}",
        closed.needs
    );
}

#[test]
fn an_ask_whose_task_is_the_row_stands_for_it_and_a_failed_board_read_is_said() {
    let mut st = state();
    st["asks"][0]["project"] = json!("trader");
    st["asks"][0]["task"] = json!("tr-50");
    let ids: Vec<String> = build(Some(&st), None, Some(&board()), None, NOW)
        .needs
        .into_iter()
        .filter(|n| n.kind == Kind::Sheet)
        .map(|n| n.id)
        .collect();
    assert_eq!(ids, ["tr-51", "tr-117"]);
    let h = build(
        Some(&state()),
        None,
        Some(&Err("notes board --json: boom".into())),
        None,
        NOW,
    );
    assert!(h
        .errors
        .iter()
        .any(|e| e.full().starts_with("notes board --json: boom")));
    assert!(h.needs.iter().all(|n| n.kind != Kind::Sheet));
}

#[test]
fn health_keeps_the_known_domains_and_red_now_items_are_needs() {
    let i = infra(
        vec![domain("ci", "1"), domain("prod", "0")],
        &["watch:b", "watch:a"],
    );
    let h = build_all(Some(&Value::Null), None, None, Some(&i), NOW);
    let chips: Vec<(&str, Level)> = h
        .health
        .iter()
        .map(|c| (c.domain.as_str(), c.level))
        .collect();
    assert_eq!(
        chips,
        [
            ("k3s", Level::Nodata),
            ("ci", Level::Warn),
            ("projects", Level::Nodata),
            ("prod", Level::Ok)
        ]
    );
    assert_eq!(h.exceptions().count(), 3);
    let red: Vec<&str> = h.needs.iter().map(|n| n.text.full()).collect();
    assert_eq!(red, ["watch:a", "watch:b"]);
    assert!(h.errors[0].full().starts_with("no fleet state"));
}

#[test]
fn a_failed_prometheus_read_is_an_error_not_a_green_strip() {
    let i = Infra {
        ok: false,
        error: Some(Shown::note("timeout")),
        ..Default::default()
    };
    let h = build(Some(&state()), None, None, Some(&i), NOW);
    assert!(h.health.is_empty());
    assert_eq!(h.errors, ["Prometheus: timeout"]);
}

#[test]
fn a_rows_rank_and_kind_are_counted_here_and_the_chips_are_the_kinds() {
    use crate::table::Row;
    let labels = NeedKind::ALL.map(NeedKind::label);
    assert_eq!(Need::STATES[1..], labels);
    let q = Queue {
        items: vec![],
        ..Default::default()
    };
    let mut s = state();
    s["sessions"][1]["dialog"] = "tool".into();
    s["stopped"] = json!([{"runner": "d", "line": "held", "since": NOW - 60}]);
    let rows = needs(&s, Some(&q), None, None);
    let got: Vec<(usize, NeedKind)> = rows.iter().map(|n| (n.rank, n.need)).collect();
    assert_eq!(
        got,
        [
            (1, NeedKind::Stopped),
            (2, NeedKind::Ask),
            (3, NeedKind::Perm),
            (4, NeedKind::Red),
        ]
    );
    for (dialog, need) in [
        ("choice", NeedKind::Ask),
        ("plan", NeedKind::Plan),
        ("text", NeedKind::Turn),
        ("", NeedKind::Turn),
    ] {
        assert_eq!(NeedKind::of_dialog(dialog), need);
    }
}

#[test]
fn a_view_of_needs_filters_by_kind_and_project_and_sorts_by_the_wait() {
    use crate::table::View;
    let rows = needs(&state(), None, None, None);
    let ids = |v: View| -> Vec<String> { v.apply(&rows).iter().map(|n| n.id.clone()).collect() };
    let q = |q: &str| View::new::<Need>(q, "", "", "");
    assert_eq!(ids(q("kind:ask")), ["a1"]);
    assert_eq!(ids(q("kind:turn project:dotfiles")), ["hub/dotfiles:2"]);
    assert_eq!(ids(q("-kind:red -kind:turn")), ["a1"]);
    assert_eq!(ids(q("failing")), ["repo"], "a bare word reads the label");
    assert_eq!(ids(q("a1")), ["a1"], "and the id the row acts on");
    let chip = View::new::<Need>("", "your turn", "", "");
    assert_eq!(ids(chip), ["hub/dotfiles:2"]);
    // The first click: longest wait on top, a condition with no start time last.
    let longest = View::new::<Need>("", "", "waited", "");
    assert_eq!(ids(longest), ["a1", "hub/dotfiles:2", "repo"]);
}

#[test]
fn only_the_chips_with_rows_or_in_force_are_offered() {
    use crate::table::View;
    let rows = needs(&state(), None, None, None);
    let names = |v: &View| -> Vec<String> {
        v.states(&rows)
            .iter()
            .map(|c| c.state.to_string())
            .collect()
    };
    let v = View::default();
    assert_eq!(names(&v), ["all", "Question", "Your turn", "Failing"]);
    let v = View::new::<Need>("kind:ask", "Blocked", "", "");
    assert_eq!(names(&v), ["all", "Question", "Blocked"]);
    // The TUI's `f` steps over the same chips, never onto a hidden one.
    let mut v = View::default();
    let mut seen = vec![];
    for _ in 0..4 {
        v.cycle_shown(&rows);
        seen.push(v.state.clone());
    }
    assert_eq!(seen, ["Question", "Your turn", "Failing", ""]);
}

#[test]
fn holds_is_what_the_row_holds_or_a_sheet_rows_priority() {
    let mut n = needs(&state(), None, None, None).remove(0);
    n.score = Some(Score::new(true, true, 2, 0, 5));
    assert_eq!(n.holds(), "session, 2 phases");
    let mut s = Score::new(true, false, 0, 0, 5);
    s.priority = Some("high".into());
    n.score = Some(s);
    assert_eq!(n.holds(), "#high");
    n.score = None;
    assert_eq!(n.holds(), "");
}

#[test]
fn a_session_name_is_read_from_every_shape() {
    assert_eq!(tmux_name("lab/repo-agent-1:1"), "repo-agent-1");
    assert_eq!(tmux_name("lab:repo-agent-1"), "repo-agent-1");
    assert_eq!(tmux_name("repo-agent-1"), "repo-agent-1");
}

#[test]
fn proposals_join_home_and_a_failed_read_says_so() {
    let p = Proposal {
        stream: "dream".into(),
        ..Proposal::default()
    };
    let mut h = build(Some(&state()), None, None, None, NOW);
    h.set_proposals(&Ok(vec![p.clone()]));
    assert_eq!(h.proposals, [p]);
    assert_eq!(h.proposals_head, "1 from 1 stream");
    let mut h = build(Some(&state()), None, None, None, NOW);
    h.set_proposals(&Err("no jq".into()));
    assert!(h.proposals_failed);
    assert!(h
        .errors
        .iter()
        .any(|e| e == "no jq, so no proposals are shown"));
}

#[test]
fn the_stale_age_is_the_confs_number() {
    let conf =
        "# FLEET_STATE_STALE_SECS=1\nOTHER_FLEET_STATE_STALE_SECS=2\nFLEET_STATE_STALE_SECS=42\n";
    assert_eq!(conf_number(conf, "FLEET_STATE_STALE_SECS"), 42);
    let shipped = include_str!("../../../../../.config/fleet-sessions/state.conf");
    let line = shipped
        .lines()
        .find_map(|l| l.strip_prefix("FLEET_STATE_STALE_SECS="))
        .unwrap();
    assert_eq!(FLEET_STATE_STALE_SECS, line.parse::<i64>().unwrap());
}

#[test]
#[should_panic(expected = "alone on its line")]
fn a_conf_number_with_text_after_it_stops_the_build() {
    conf_number(
        "FLEET_STATE_STALE_SECS=300 # note\n",
        "FLEET_STATE_STALE_SECS",
    );
}

#[test]
fn an_old_or_missing_fleet_state_says_so_and_a_fresh_one_says_nothing() {
    let said = |st: &Value| {
        build(Some(st), None, None, None, NOW)
            .errors
            .into_iter()
            .filter(|e| e.full().contains("fleet state"))
            .collect::<Vec<_>>()
    };
    assert!(said(&state()).is_empty());
    assert_eq!(
        said(&Value::Null),
        ["no fleet state yet (fleet-state.timer writes it every minute)"]
    );
    let mut old = state();
    old["generated_epoch"] = json!(NOW - FLEET_STATE_STALE_SECS - 1);
    let e = said(&old);
    assert!(
        e.len() == 1 && e[0].full().starts_with("fleet state stopped reporting at "),
        "{e:?}"
    );
    // a read still on its way is reading, never "no fleet state yet"
    let errs = build(None, None, None, None, NOW).errors;
    assert!(errs.iter().any(|e| e == "fleet state: reading"), "{errs:?}");
    assert!(
        !errs.iter().any(|e| e.full().contains("no fleet state")),
        "{errs:?}"
    );
    // a state with no time at all cannot be judged fresh
    let mut undated = state();
    undated.as_object_mut().unwrap().remove("generated_epoch");
    assert_eq!(said(&undated).len(), 1);
}

/// An ask the judge levelled below critical can wait a day: Needs you lists and counts it like any
/// other, last, and it never pages.
#[test]
fn a_levelled_ask_is_a_need_ranked_last_that_never_pages() {
    let mut st = state();
    st["asks"] = json!([
        {"id": "a2", "project": "repo", "question": "Fleet level?", "kind": "question",
         "judge_level": "fleet", "created": 1},
        {"id": "a1", "project": "repo", "question": "Unlevelled?", "kind": "question",
         "claude_session": "sid-1", "created": 1793894400},
        {"id": "a3", "project": "repo", "question": "Critical?", "kind": "question",
         "judge_level": "critical", "created": 1793894400},
    ]);
    let h = build(Some(&st), None, None, None, NOW);
    let ids: Vec<_> = h.needs.iter().map(|n| n.id.as_str()).collect();
    // It waited longest, so only `can_wait` puts it behind the rows that cannot.
    assert_eq!(ids.last(), Some(&"a2"), "{ids:?}");
    for id in ["a1", "a3", "hub/dotfiles:2"] {
        assert!(ids.contains(&id), "{id}: {ids:?}");
    }
    let last = h.needs.last().unwrap();
    assert!(last.can_wait() && !last.pages());
    assert_eq!(last.rank, h.needs.len());
    // The count is the whole human list: nothing that waits is left out of it.
    let (human, _) = by_owner(super::needs(&st, None, None, None));
    assert_eq!(h.waiting().count, human.len());
    let v = serde_json::to_value(&h).unwrap();
    assert!(v.get("decisions").is_none(), "one list: {v}");
}

/// The ids of the rows that can wait, in Home's order.
fn can_wait(h: &Home) -> Vec<&str> {
    (h.needs.iter().filter(|n| n.can_wait()))
        .map(|n| n.id.as_str())
        .collect()
}

/// A levelled ask that blocks an epic idle past the bar holds work: it cannot
/// wait, pages once with the epic and its idle hours, and a levelled ask holding nothing can wait.
#[test]
fn a_levelled_ask_blocking_an_idle_epic_pages_with_the_epic_and_its_hours() {
    let mut st = state();
    st["asks"] = json!([
        {"id": "a2", "project": "repo", "question": "Fleet level?", "kind": "question",
         "judge_level": "fleet", "created": 1793894400},
        {"id": "a4", "project": "repo", "question": "Other?", "kind": "question",
         "judge_level": "fleet", "created": 1793894400},
    ]);
    st["epic_holds"] = json!([{"ask": "a2", "epic": "pmp-178", "idle_h": 182}]);
    let h = build(Some(&st), None, None, None, NOW);
    assert_eq!(can_wait(&h), ["a4"]);
    let held = h.needs.iter().find(|n| n.id == "a2").expect("a2 needs you");
    assert_eq!(held.holds(), "epic pmp-178 idle 182h");
    assert!(held.pages());
    assert!(!h.needs.iter().any(|n| n.id == "a4" && n.pages()));
}

/// The commands the pager's read ran, each answered with nothing in it; the board read fails when
/// `board_down`.
struct PagerReads {
    ran: std::cell::RefCell<Vec<String>>,
    board_down: bool,
}
impl crate::session_actions::Runner for PagerReads {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        let cmd = argv.join(" ");
        let out = match argv[0].as_str() {
            "notes" if self.board_down => Err("notes: no such vault".into()),
            "notes" => Ok(r#"{"rows":[]}"#.into()),
            _ => Ok(String::new()),
        };
        self.ran.borrow_mut().push(cmd);
        out
    }
}

/// Every tick of fleet-state may run the pager, so it reads the state document, the queue's items and
/// the board, and nothing else; and with each of them read it has no error, so the pass is complete:
/// it stamps (`pager::stamp`), and the next tick with the same asks is skipped.
#[test]
fn the_pagers_read_is_two_commands_and_complete_when_both_answer() {
    let pass = |board_down| {
        let r = PagerReads {
            ran: Default::default(),
            board_down,
        };
        let h = for_pager(&state(), &r, NOW);
        (h, r.ran.into_inner())
    };
    let (h, ran) = pass(false);
    assert_eq!(ran.len(), 2, "{ran:?}");
    assert!(ran[0].contains(" list "), "{ran:?}");
    assert_eq!(ran[1], "notes board --json --waiting");
    assert!(h.errors.is_empty(), "{:?}", h.errors);
    // The asks of the state document are its needs, as Home ranks them.
    let whole = build(Some(&state()), None, None, None, NOW);
    let ids = |h: &Home| h.needs.iter().map(|n| n.id.clone()).collect::<Vec<_>>();
    assert!(!ids(&h).is_empty());
    assert_eq!(ids(&h), ids(&whole));
    // Negative control: a read that failed leaves the pass incomplete.
    assert_eq!(pass(true).0.errors.len(), 1);
}

/// A levelled ask that an agent board row not started waits on holds work: it ranks with the
/// rows that cannot wait and says how many rows, but pages no more than before. A levelled ask with
/// no row, or whose row is started (no group), can wait.
#[test]
fn a_levelled_ask_holding_a_board_row_cannot_wait_and_does_not_page() {
    use agent_core::board_count::{RowGroup, ASK, PLANNED};
    let mut st = state();
    st["asks"] = json!([
        {"id": "Ab2", "project": "repo", "question": "Fleet level?", "kind": "question",
         "judge_level": "fleet", "created": 1793894400},
        {"id": "a4", "project": "repo", "question": "Other?", "kind": "question",
         "judge_level": "fleet", "created": 1793894400},
        {"id": "a5", "project": "repo", "question": "Started?", "kind": "question",
         "judge_level": "fleet", "created": 1793894400},
    ]);
    let waiting = |id: &str, on: &str| {
        Row::from(board_feed::Row {
            id: Some(id.into()),
            state: "open".into(),
            group: Some(RowGroup {
                group: PLANNED.into(),
                reason: ASK.into(),
                on: on.into(),
            }),
            ..Default::default()
        })
    };
    let started = Row::from(board_feed::Row {
        id: Some("ar-3".into()),
        state: "doing".into(),
        ..Default::default()
    });
    let feed = Ok(Feed {
        // One row on Ab2 alone, one on Ab2 and another ask, one on an ask that is not pending;
        // the feed lowercases tags, so `on` names Ab2 as ab2.
        rows: vec![
            waiting("ar-1", "ab2"),
            waiting("ar-2", "a9, ab2"),
            waiting("ar-4", "ab22"),
            started,
        ],
        ..Feed::default()
    });
    let h = build(Some(&st), None, Some(&feed), None, NOW);
    assert_eq!(can_wait(&h), ["a4", "a5"]);
    let held = h
        .needs
        .iter()
        .find(|n| n.id == "Ab2")
        .expect("Ab2 needs you");
    assert_eq!(held.score.as_ref().unwrap().rows, 2);
    assert_eq!(held.holds(), "2 rows");
    assert_eq!(held.holds_line(), "holds 2 rows");
    assert!(!held.pages(), "a held row adds no page");
    // Negative control: with no board read, Ab2 can wait again.
    let h = build(Some(&st), None, None, None, NOW);
    assert_eq!(can_wait(&h), ["Ab2", "a4", "a5"]);
}

/// Dispatch's merge approval names no task or owner: the item names it, by `merge_ask:`. When
/// that item works an access-hole or live-exposure row the ask cannot wait and pages no more than
/// before; an ordinary levelled merge ask can wait.
#[test]
fn a_merge_ask_on_a_security_row_cannot_wait_and_an_ordinary_one_can() {
    let mut st = state();
    st["asks"] = json!([
        {"id": "70JCeI", "project": "repo", "question": "Merge PR o/r#1 at 1ef8992?",
         "kind": "approval", "judge_level": "fleet", "created": 1793894400},
        {"id": "Plain1", "project": "repo", "question": "Merge PR o/r#2 at 2ab0000?",
         "kind": "approval", "judge_level": "fleet", "created": 1793894400},
    ]);
    let review = |slug: &str, why: &str, ask: &str| {
        let mut i = item(slug, State::Review, None);
        i.item_text = format!("fix(net): close {slug} #why/{why} #high");
        i.extra
            .insert("merge_ask".into(), json!(format!("{ask} 1ef8992")));
        i
    };
    let q = Queue {
        items: vec![
            review("ssh", "access-hole", "70JCeI"),
            review("plain", "runtime-fault", "Plain1"),
        ],
        ..Default::default()
    };
    let h = build(Some(&st), Some(&q), None, None, NOW);
    assert_eq!(can_wait(&h), ["Plain1"]);
    let held = h
        .needs
        .iter()
        .find(|n| n.id == "70JCeI")
        .expect("70JCeI needs you");
    assert_eq!(held.queue_item.as_deref(), Some("ssh"));
    assert!(held.score.as_ref().unwrap().security);
    assert!(!held.pages(), "a security row adds no page");
    let plain = h.needs.iter().find(|n| n.id == "Plain1").unwrap();
    assert_eq!(plain.queue_item.as_deref(), Some("plain"));
    assert!(held.rank < plain.rank, "the security row ranks first");
    // The item adds nothing to what an ask holds, so an unlevelled merge ask whose item has a
    // queued dependent pages no more than before.
    let mut st2 = st.clone();
    st2["asks"][0]
        .as_object_mut()
        .unwrap()
        .remove("judge_level");
    let mut after = item("next", State::Queued, None);
    after.deps = Some("ssh".into());
    let mut q2 = q.clone();
    q2.items.push(after);
    let h = build(Some(&st2), Some(&q2), None, None, NOW);
    let unlevelled = h.needs.iter().find(|n| n.id == "70JCeI").unwrap();
    assert_eq!(unlevelled.holds(), "");
    assert!(!unlevelled.pages());
    // live-exposure is the other security reason.
    let mut q = q;
    q.items[1].item_text = "fix(net): close plain #why/live-exposure #urgent".into();
    let h = build(Some(&st), Some(&q), None, None, NOW);
    assert!(can_wait(&h).is_empty(), "{:?}", can_wait(&h));
}

#[test]
fn the_human_only_kinds_come_from_kinds_json() {
    for kind in ["run", "decide", "check"] {
        assert!(human_only(kind), "{kind}");
    }
    for kind in ["fix", "feat", "epic", "nope"] {
        assert!(!human_only(kind), "{kind}");
    }
}

/// Each level word sends its tone beside it, the word agent-web colours a chip by.
#[test]
fn a_chip_sends_its_level_and_the_tone_of_that_level() {
    for (level, word, tone) in [
        (Level::Ok, "ok", "ok"),
        (Level::Warn, "warn", "warn"),
        (Level::Red, "red", "bad"),
        (Level::Nodata, "nodata", "neutral"),
    ] {
        let c = Chip {
            domain: "ci".into(),
            level,
        };
        assert_eq!(
            serde_json::to_value(&c).unwrap(),
            json!({"name": "ci", "level": word, "tone": tone})
        );
    }
}
