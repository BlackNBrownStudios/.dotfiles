use super::*;
use crate::queue::{fixture::item, State};
use serde_json::json;

const QUEUED: &str = "2026-11-21T10:00:00Z";
const NOW: i64 = 1_794_000_000; // mechanism: the fixed test clock, no operator choice

/// The chain's reads with no snapshot, no board feed and the fixture registry, nothing held.
fn reads() -> ChainReads {
    ChainReads {
        pipeline: Ok(None),
        board: crate::flow::Board::default(),
        stages: crate::flow::tests::stages(),
        merged: None,
        fleet: crate::fleet_switch::FleetSwitch::of(Ok(vec![]), NOW),
    }
}

fn state(sessions: Value) -> Value {
    json!({"generated_epoch": NOW - 30, "vocab": {"buckets": [
        "NEEDS", "STALLED", "DONE", "LANDED", "CHAT", "WORKING", "PARKED"],
        "finished": ["DONE", "LANDED"]}, "sessions": sessions})
}

fn sess(target: &str, bucket: &str, idle: i64, reason: &str) -> Value {
    json!({"target": target, "bucket": bucket, "session_id": target, "project": "dotfiles",
        "topic": format!("topic of {target}"), "idle_min": idle, "reason": reason, "pr": "-",
        "item": null})
}

fn cand(key: &str, blocked: &[&str]) -> String {
    json!({"project": "playground", "key": key, "text": format!("- [ ] chore(tests): {key} #high"),
        "priority": "high", "blocked": blocked})
    .to_string()
}

fn built(sessions: Value, items: Vec<queue::Item>) -> Bar {
    build(
        &state(sessions),
        Ok(items),
        Ok(Stats::default()),
        Ok(queue::parse_candidates("")),
        Ok(Workers::default()),
        &reads(),
        NOW,
    )
}

#[test]
fn sessions_come_worst_bucket_first_then_the_longest_idle() {
    let bar = built(
        json!([
            sess("lab/a:1", "WORKING", 1, "idle 1m"),
            sess("lab/b:1", "NEEDS", 5, "1 pending ask(s)"),
            sess("lab/c:1", "STALLED", 90, "PR #1 CI red"),
            sess("lab/d:1", "NEEDS", 30, "1 pending ask(s)"),
        ]),
        vec![],
    );
    let order: Vec<&str> = bar.sessions.iter().map(|s| s.target.as_str()).collect();
    assert_eq!(order, ["lab/d:1", "lab/b:1", "lab/c:1", "lab/a:1"]);
    assert_eq!(bar.sessions[0].reason, "1 pending ask(s)");
    assert_eq!(bar.sessions[0].task, "topic of lab/d:1");
}

#[test]
fn the_fleets_own_panes_and_parked_sessions_are_not_rows() {
    let mut shepherd = sess("lab/s:1", "WORKING", 0, "");
    shepherd["labels"] = json!(["shepherd"]);
    let bar = built(
        json!([
            shepherd,
            sess("lab/n:1", "NIGHTLY", 0, ""),
            sess("lab/p:1", "PARKED", 0, ""),
            sess("lab/a:1", "LANDED", 4, "PR merged"),
        ]),
        vec![],
    );
    assert_eq!(bar.sessions.len(), 1);
    assert!(bar.sessions[0].done);
}

#[test]
fn a_session_is_titled_by_its_queue_item() {
    let mut s = sess("lab/a:1", "WORKING", 2, "idle 2m");
    s["item"] = json!({"slug": "w1", "is": "own"});
    let bar = built(
        json!([s]),
        vec![item("w1", State::Running)
            .priority("high")
            .project("dotfiles")
            .text("feat(hub): the item words")
            .queued(QUEUED)
            .parsed()],
    );
    assert_eq!(bar.sessions[0].task, "the item words");
    assert_eq!(bar.sessions[0].queue_item, "w1");
}

fn workers_at(rows: Value, age: i64) -> Workers {
    let mut w = Workers::parse(&rows.to_string()).unwrap();
    w.written = Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs((NOW - age) as u64));
    w
}

#[test]
fn a_session_carries_its_host_harness_model_and_trainee() {
    let mut here = sess("lab/a:1", "WORKING", 1, "");
    here["model"] = json!("claude-opus-5-5");
    let mut codex = sess("razer-laptop@lab/b:1", "WORKING", 2, "");
    codex["host"] = json!("razer-laptop");
    codex["item"] = json!({"slug": "cx", "is": "own"});
    let mut trn = sess("hub/c:1", "WORKING", 3, "");
    trn["item"] = json!({"slug": "tr", "is": "own"});
    let mut ran = sess("lab/d:1", "WORKING", 4, "");
    ran["model"] = json!("claude-sonnet-5-5[1m]");
    ran["item"] = json!({"slug": "op", "is": "own"});
    let fresh = sess("lab/e:1", "WORKING", 5, "");
    let mut st = state(json!([here, codex, trn, ran, fresh]));
    st["host"] = json!("workstation");
    let items = vec![
        item("cx", State::Running)
            .priority("high")
            .project("dotfiles")
            .text("fix(x): a thing")
            .queued(QUEUED)
            .header("agent", "codex")
            .header("model", "sol")
            .parsed(),
        item("tr", State::Running)
            .priority("high")
            .project("dotfiles")
            .text("fix(x): a thing")
            .queued(QUEUED)
            .header("agent", "opencode-go")
            .header("model", "qwen")
            .header("trainee", "opencode-go:qwen")
            .parsed(),
        item("op", State::Running)
            .priority("high")
            .project("dotfiles")
            .text("fix(x): a thing")
            .queued(QUEUED)
            .header("model", "opus")
            .parsed(),
    ];
    let bar = build(
        &st,
        Ok(items),
        Ok(Stats::default()),
        Ok(Candidates::default()),
        Ok(Workers::default()),
        &reads(),
        NOW,
    );
    let by = |t: &str| bar.sessions.iter().find(|s| s.target == t).unwrap();
    let a = by("lab/a:1");
    assert_eq!(
        (a.host.as_str(), a.harness.as_str(), a.model.as_str()),
        ("workstation", "claude", "opus")
    );
    assert_eq!(a.runs_on, "opus");
    let b = by("razer-laptop@lab/b:1");
    assert_eq!(
        (b.host.as_str(), b.harness.as_str(), b.model.as_str()),
        ("razer-laptop", "codex", "sol")
    );
    assert_eq!(
        b.runs_on, "codex",
        "a harness that is not claude is named by the harness"
    );
    let c = by("hub/c:1");
    assert!(c.trainee);
    assert_eq!(c.runs_on, "trainee:qwen");
    // The model the transcript names wins over the one the item asked for.
    assert_eq!(by("lab/d:1").model, "sonnet");
    // Negative control: no turn yet and no item model is no model, never a guess.
    let e = by("lab/e:1");
    assert_eq!(
        (e.model.as_str(), e.runs_on.as_str(), e.trainee),
        ("", "-", false)
    );
}

/// The bar over three workstation sessions on running items, two on razer-laptop (one stuck),
/// and on the workstation a hand session, one whose item is done and a second session on item
/// `a`, which are not counted again; one more running item has no session. A slots snapshot written `slots_age` seconds
/// ago names razer-laptop and hp-victus.
fn machines_bar(slots_age: i64) -> Bar {
    let on = |t: &str, bucket: &str, host: Option<&str>, model: &str, slug: Option<&str>| {
        let mut s = sess(t, bucket, 1, "");
        s["model"] = json!(model);
        if let Some(h) = host {
            s["host"] = json!(h);
        }
        if let Some(slug) = slug {
            s["item"] = json!({"slug": slug, "is": "own"});
        }
        s
    };
    let razer = Some("razer-laptop");
    let mut st = state(json!([
        on("lab/a:1", "WORKING", None, "opus", Some("a")),
        on("lab/b:1", "NEEDS", None, "opus", Some("b")),
        on("hub/c:1", "WORKING", None, "sonnet", Some("c")),
        on("razer-laptop@lab/d:1", "STALLED", razer, "opus", Some("d")),
        on(
            "razer-laptop@lab/e:1",
            "WORKING",
            razer,
            "sonnet",
            Some("e")
        ),
        on("lab/hand:1", "WORKING", None, "opus", None),
        on("lab/f:1", "NEEDS", None, "opus", Some("f")),
        on("lab/a2:1", "CHAT", None, "opus", Some("a")),
    ]));
    st["host"] = json!("workstation");
    let slots = json!([{"name": "razer-laptop", "max_live": 7, "free": 1},
        {"name": "hp-victus", "max_live": 2, "free": 2}]);
    let mut items: Vec<queue::Item> = ["a", "b", "c", "d", "e", "orphan"]
        .iter()
        .map(|slug| {
            item(slug, State::Running)
                .priority("high")
                .project("dotfiles")
                .text("fix(x): a")
                .queued(QUEUED)
                .parsed()
        })
        .collect();
    items.push(
        item("f", State::Done)
            .priority("high")
            .project("dotfiles")
            .text("fix(x): f")
            .queued(QUEUED)
            .parsed(),
    );
    build(
        &st,
        Ok(items),
        Ok(Stats::default()),
        Ok(Candidates::default()),
        Ok(workers_at(slots, slots_age)),
        &reads(),
        NOW,
    )
}

#[test]
fn each_machine_counts_its_sessions_by_space_and_model_with_a_workers_slots() {
    let bar = machines_bar(60);
    let names: Vec<&str> = bar.hosts.iter().map(|h| h.host.as_str()).collect();
    assert_eq!(
        names,
        ["workstation", "razer-laptop", "hp-victus"],
        "most sessions first"
    );
    let ws = &bar.hosts[0];
    // Negative control: the hand session, the done item's session and a second session on item a
    // are live, not counted as running.
    assert_eq!(
        (ws.running, ws.stuck, ws.max_live, ws.free),
        (3, 0, None, None)
    );
    let c = |v: &[Count]| {
        v.iter()
            .map(|c| format!("{} {}", c.part, c.n))
            .collect::<Vec<_>>()
    };
    assert_eq!(c(&ws.spaces), ["lab 2", "hub 1"]);
    assert_eq!(c(&ws.models), ["opus 2", "sonnet 1"]);
    let rz = &bar.hosts[1];
    assert_eq!(
        (rz.running, rz.stuck, rz.max_live, rz.free),
        (2, 1, Some(7), Some(1))
    );
    assert_eq!(c(&rz.spaces), ["lab 2"], "the host@ prefix is not a space");
    // A worker with no session still shows its slots.
    assert_eq!((bar.hosts[2].running, bar.hosts[2].free), (0, Some(2)));
    // The per-host counts plus the unheld item add up to the running items: one count.
    assert_eq!(bar.unheld, Some(1));
    assert_eq!(
        bar.hosts.iter().map(|h| h.running).sum::<usize>() + 1,
        6,
        "five running items held, one not"
    );
    assert_eq!(bar.sessions.len(), 8, "every live session is still sent");
    assert!(bar.errors.is_empty(), "{:?}", bar.errors);
    // Negative control: a stale snapshot drops every slot and says so; the live counts stay.
    let old = machines_bar(2 * SNAPSHOT_STALE_SECS);
    assert!(old
        .hosts
        .iter()
        .all(|h| h.max_live.is_none() && h.free.is_none()));
    assert_eq!(
        old.hosts.len(),
        2,
        "a worker known only from a stale snapshot has no line"
    );
    assert!(
        old.errors
            .iter()
            .any(|e| e.full().contains("workers' slots are not shown")),
        "{:?}",
        old.errors
    );
}

#[test]
fn no_unheld_count_while_a_host_is_not_read() {
    // A host the pass could not read: its sessions' items would look unheld, so no count is made.
    let mut st = state(json!([]));
    st["silent"] = json!([{"host": "razer-laptop", "why": "ssh timed out"}]);
    let items = vec![item("x", State::Running)
        .priority("high")
        .project("dotfiles")
        .text("fix(x): x")
        .queued(QUEUED)
        .parsed()];
    let quiet = build(
        &st,
        Ok(items.clone()),
        Ok(Stats::default()),
        Ok(Candidates::default()),
        Ok(Workers::default()),
        &reads(),
        NOW,
    );
    assert_eq!(quiet.unheld, None);
    st["silent"] = json!([]);
    let heard = build(
        &st,
        Ok(items),
        Ok(Stats::default()),
        Ok(Candidates::default()),
        Ok(Workers::default()),
        &reads(),
        NOW,
    );
    assert_eq!(heard.unheld, Some(1), "negative control: every host read");
}

#[test]
fn the_running_chips_machine_lines_are_the_hosts_figures_one_per_machine() {
    let lines = |b: &Bar| {
        b.chain
            .nodes
            .iter()
            .find(|n| n.key == "running")
            .expect("a running node")
            .summary
            .clone()
    };
    assert_eq!(
        lines(&machines_bar(60)),
        [
            "workstation 3 running on lab 2, hub 1 (opus 2, sonnet 1)",
            "razer-laptop 2 running, 1 stuck, 1 free (opus 1, sonnet 1)",
            "hp-victus 0 running, 2 free",
        ]
    );
    // Negative control: with no slots read, a worker's line names its spaces, never a free count.
    assert_eq!(
        lines(&machines_bar(2 * SNAPSHOT_STALE_SECS))[1],
        "razer-laptop 2 running, 1 stuck on lab 2 (opus 1, sonnet 1)"
    );
}

#[test]
fn a_hosts_snapshot_that_is_not_an_array_is_an_error_not_an_empty_roster() {
    assert!(Workers::parse("{}").is_err());
    assert_eq!(Workers::parse("[]").unwrap().rows, vec![]);
    let w = Workers::parse(r#"[{"name":"r","max_live":3,"free":null},{"max_live":1}]"#).unwrap();
    assert_eq!(
        w.rows,
        vec![Slot {
            host: "r".into(),
            max_live: Some(3),
            ..Slot::default()
        }]
    );
}

#[test]
fn a_worker_row_reads_its_why_boot_alerts_and_failure_rate() {
    let w = Workers::parse(
        r#"[{"name":"r","why":"r did not answer","boot":1000,"alerts":["HostDownUnexplained"],
             "fails":{"failed":34,"total":447}},
            {"name":"q","why":"","boot":null,"alerts":[],"fails":null}]"#,
    )
    .unwrap();
    assert_eq!(
        w.rows[0].note(1000 + 3 * 3600).unwrap(),
        "HostDownUnexplained firing, 34 of 447 sessions failed in 7d (7.6%), booted 3h ago, r did not answer"
    );
    // Negative controls: a row with nothing to say has no note, and a zero total is no rate.
    assert_eq!(w.rows[1].note(5000), None);
    let none = Slot {
        fails: Some((0, 0)),
        ..Slot::default()
    };
    assert_eq!(none.note(5000), None);
    // A snapshot from before these fields reads as nothing to say, not as an error.
    let old = Workers::parse(r#"[{"name":"r","max_live":3,"free":1}]"#).unwrap();
    assert_eq!(old.rows[0].note(5000), None);
}

// ar-7915: a reason read 40 minutes ago, in a snapshot under SNAPSHOT_STALE_SECS, says how old it is.
#[test]
fn a_reason_from_a_probe_older_than_a_pass_names_its_age() {
    const { assert!(40 * 60 > PROBE_STALE_SECS && 40 * 60 < SNAPSHOT_STALE_SECS) };
    let now = 10_000;
    let w = Workers::parse(&format!(
        r#"[{{"name":"r","why":"r: store conflict","probed":{}}},{{"name":"q","why":"q: load","probed":{}}},
            {{"name":"o","why":"o: load"}}]"#,
        now - 40 * 60,
        now - 5 * 60
    ))
    .unwrap();
    assert_eq!(
        w.rows[0].note(now).unwrap(),
        "r: store conflict (read 40m ago)"
    );
    // Negative controls: a probe inside one pass interval, and a row from before `probed`, name no age.
    assert_eq!(w.rows[1].note(now).unwrap(), "q: load");
    assert_eq!(w.rows[2].note(now).unwrap(), "o: load");
}

// ar-7611: the lease holder's row counts its rate from its tenure, so the line names that age, not 7d.
#[test]
fn a_holder_rate_since_its_tenure_names_that_age() {
    let w = Workers::parse(
        r#"[{"name":"h","holder":true,"max_live":35,"free":11,"why":"load: 13 over 12",
             "boot":null,"alerts":[],"fails":{"failed":2,"total":40,"since":1000}}]"#,
    )
    .unwrap();
    let now = 1000 + 3 * 86400;
    assert_eq!(
        w.rows[0].note(now).unwrap(),
        "2 of 40 sessions failed in 3d (5.0%), load: 13 over 12"
    );
    let bar = build(
        &state(json!([sess("lab/a:1", "NEEDS", 5, "")])),
        Ok(vec![]),
        Ok(Stats::default()),
        Ok(Candidates::default()),
        Ok(w),
        &reads(),
        now,
    );
    let h = bar.hosts.iter().find(|h| h.host == "h").unwrap();
    assert_eq!((h.max_live, h.free), (Some(35), Some(11)));
}

#[test]
fn a_stale_state_document_sends_no_sessions_and_says_so() {
    let mut st = state(json!([sess("lab/a:1", "NEEDS", 5, "")]));
    st["generated_epoch"] = json!(NOW - 3 * FLEET_STATE_STALE_SECS);
    let bar = build(
        &st,
        Ok(vec![]),
        Ok(Stats::default()),
        Ok(Candidates::default()),
        Ok(Workers::default()),
        &reads(),
        NOW,
    );
    assert!(bar.sessions.is_empty());
    assert!(
        bar.errors
            .iter()
            .any(|e| e.full().contains("fleet state stopped reporting")),
        "{:?}",
        bar.errors
    );
}

#[test]
fn a_silent_worker_is_named_beside_the_rows_that_remain() {
    let mut st = state(json!([sess("lab/a:1", "NEEDS", 5, "")]));
    st["silent"] = json!([{"host": "razer-laptop", "why": "ssh timed out"}]);
    let bar = build(
        &st,
        Ok(vec![]),
        Ok(Stats::default()),
        Ok(Candidates::default()),
        Ok(Workers::default()),
        &reads(),
        NOW,
    );
    assert_eq!(bar.sessions.len(), 1);
    assert!(bar.errors.iter().any(|e| e.full().contains("razer-laptop")));
}

#[test]
fn ready_items_keep_agent_queues_order_and_count_by_priority() {
    let items = vec![
        item("u", State::Queued)
            .priority("urgent")
            .project("dotfiles")
            .text("check(alert): HomelabCronJobFailed freqtrade")
            .queued(QUEUED)
            .parsed(),
        item("h", State::Queued)
            .priority("high")
            .project("dotfiles")
            .text("chore(tests): finish fix-skip")
            .queued(QUEUED)
            .parsed(),
        item("r", State::Running)
            .priority("urgent")
            .project("dotfiles")
            .text("not ready")
            .queued(QUEUED)
            .parsed(),
        item("l", State::Queued)
            .priority("low")
            .project("dotfiles")
            .text("docs: low one")
            .queued(QUEUED)
            .parsed(),
    ];
    let bar = built(json!([]), items);
    assert_eq!(bar.ready.total, 3);
    assert_eq!((bar.ready.urgent, bar.ready.high), (1, 1));
    let slugs: Vec<&str> = bar.ready.items.iter().map(|i| i.slug.as_str()).collect();
    assert_eq!(slugs, ["u", "h", "l"]);
    assert_eq!(bar.ready.items[0].title, "HomelabCronJobFailed freqtrade");
    assert_eq!(bar.ready.items[0].kind, "check");
    assert_eq!(bar.ready.items[0].area, "alert");
    assert!(bar.ready.items[0].ready_min.is_some());
}

#[test]
fn only_the_first_ready_items_are_sent_but_all_are_counted() {
    let items: Vec<_> = (0..READY_SENT + 5)
        .map(|n| {
            item(&format!("i{n}"), State::Queued)
                .priority("high")
                .project("dotfiles")
                .text("fix(x): a thing")
                .queued(QUEUED)
                .parsed()
        })
        .collect();
    let bar = built(json!([]), items);
    assert_eq!(bar.ready.total, READY_SENT + 5);
    assert_eq!(bar.ready.items.len(), READY_SENT);
}

#[test]
fn candidates_are_the_first_cleared_rows_only() {
    let body = [
        cand("blocked-1", &["no worker covers trader"]),
        cand("clear-1", &[]),
        cand("clear-2", &[]),
        cand("clear-3", &[]),
        cand("clear-4", &[]),
    ]
    .join("\n");
    let bar = build(
        &state(json!([])),
        Ok(vec![]),
        Ok(Stats::default()),
        Ok(queue::parse_candidates(&body)),
        Ok(Workers::default()),
        &reads(),
        NOW,
    );
    let keys: Vec<&str> = bar.candidates.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["clear-1", "clear-2", "clear-3"]);
    assert_eq!(bar.candidates[0].title, "clear-1");
}

#[test]
fn a_stale_candidates_snapshot_is_named_and_its_rows_are_not_shown() {
    let at = |age: i64| {
        let mut c = queue::parse_candidates(&cand("clear-1", &[]));
        c.written =
            Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs((NOW - age) as u64));
        c
    };
    let st = state(json!([]));
    let run = |c| {
        build(
            &st,
            Ok(vec![]),
            Ok(Stats::default()),
            Ok(c),
            Ok(Workers::default()),
            &reads(),
            NOW,
        )
    };
    let old = run(at(2 * SNAPSHOT_STALE_SECS));
    assert!(old.candidates.is_empty());
    assert!(
        old.errors
            .iter()
            .any(|e| e.full().contains("snapshot was written")),
        "{:?}",
        old.errors
    );
    // Negative control: a fresh snapshot shows its rows and says nothing.
    let fresh = run(at(60));
    assert_eq!(fresh.candidates.len(), 1);
    assert!(fresh.errors.is_empty(), "{:?}", fresh.errors);
}

#[test]
fn a_source_that_failed_is_named_and_leaves_its_part_empty() {
    let bar = build(
        &state(json!([sess("lab/a:1", "NEEDS", 5, "")])),
        Err("boom".into()),
        Err("agent-queue stats: boom".into()),
        Err("no snapshot yet".into()),
        Err("no snapshot yet".into()),
        &reads(),
        NOW,
    );
    assert_eq!(bar.sessions.len(), 1);
    assert_eq!(bar.ready.total, 0);
    assert!(bar.candidates.is_empty());
    assert!(bar.drain.is_none());
    assert_eq!(bar.errors.len(), 4, "{:?}", bar.errors);
    assert!(
        bar.errors
            .iter()
            .any(|e| e.full().starts_with("dispatch hosts:")),
        "{:?}",
        bar.errors
    );
    // With no queue read no session is known to be running, so no machine line is made up.
    assert!(bar.hosts.is_empty(), "{:?}", bar.hosts);
    assert_eq!(bar.unheld, Some(0));
}

#[test]
fn the_document_carries_the_chain_from_the_one_rail() {
    let bar = built(
        json!([]),
        vec![item("a", State::Running)
            .priority("high")
            .project("dotfiles")
            .text("fix(x): a")
            .queued(QUEUED)
            .parsed()],
    );
    let keys: Vec<&str> = bar.chain.nodes.iter().map(|n| n.key.as_str()).collect();
    assert_eq!(
        keys,
        ["inbox", "backlog", "queued", "running", "review", "done"]
    );
    let json = serde_json::to_value(&bar).unwrap();
    // Running counts live sessions: "a" is running with none, so it reads 0 and says it is returning (ar-11644).
    assert_eq!(json["chain"]["nodes"][3]["count"], "0");
    assert_eq!(
        bar.chain.nodes[3].sub.as_ref().map(Shown::full),
        Some("1 ended, returning to queue")
    );
    // No board feed was read, so the inbox is unread: null and red, never 0.
    assert!(json["chain"]["nodes"][0]["count"].is_null());
    assert_eq!(json["chain"]["nodes"][0]["tone"], "bad");
}

#[test]
fn the_drain_is_the_flow_rule_over_the_recent_counts() {
    let stats = Stats {
        recent: Some(queue::Recent {
            added_6h: 9,
            done_6h: 4,
            ..queue::Recent::default()
        }),
        ..Stats::default()
    };
    let bar = build(
        &state(json!([])),
        Ok(vec![]),
        Ok(stats),
        Ok(Candidates::default()),
        Ok(Workers::default()),
        &reads(),
        NOW,
    );
    assert_eq!(
        bar.drain.as_ref().map(Shown::full),
        Some("6h +9/-4 growing")
    );
}

#[test]
fn the_document_is_one_line_of_json_with_every_part() {
    let bar = built(json!([sess("lab/a:1", "NEEDS", 5, "x")]), vec![]);
    let line = serde_json::to_string(&bar).unwrap();
    assert!(!line.contains('\n'));
    let v: Value = serde_json::from_str(&line).unwrap();
    for k in [
        "as_of",
        "sessions",
        "ready",
        "candidates",
        "drain",
        "hosts",
        "errors",
    ] {
        assert!(v.get(k).is_some(), "missing {k}");
    }
}

/// A runner that answers `fleet-lease held` with an exit code and mosquitto_sub with its exit
/// code and retained lines, and records each command.
struct Lease {
    held: i32,
    sub: (i32, String),
    ran: std::cell::RefCell<Vec<String>>,
}
impl crate::session_actions::Runner for Lease {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.output(argv).map(|(_, o)| o)
    }
    fn output(&self, argv: &[String]) -> Result<(i32, String), String> {
        let cmd = argv.join(" ");
        self.ran.borrow_mut().push(cmd.clone());
        match cmd.as_str() {
            "fleet-lease held" => Ok((self.held, String::new())),
            c if c.starts_with(
                "timeout 4 mosquitto_sub -h broker.test -p 1883 -v -t agents/+/summary/bar",
            ) =>
            {
                Ok(self.sub.clone())
            }
            other => panic!("unexpected command: {other}"),
        }
    }
}

fn lease(held: i32, sub: (i32, &str)) -> Lease {
    Lease {
        held,
        sub: (sub.0, sub.1.to_string()),
        ran: Default::default(),
    }
}

/// The local build, marked so a test can tell it from a holder's document.
fn here() -> Bar {
    Bar {
        as_of: NOW,
        errors: vec![Shown::note("built here")],
        ..Bar::default()
    }
}

fn sent(host: &str, as_of: i64, hosts: &[&str]) -> String {
    let hosts: Vec<Value> = hosts
        .iter()
        .map(|h| json!({"name": h, "live": 1}))
        .collect();
    format!(
        "agents/{host}/summary/bar {}",
        json!({"as_of": as_of, "hosts": hosts, "sessions": [], "errors": []})
    )
}

#[test]
fn a_machine_another_holds_the_lease_for_prints_the_holders_newest_bar() {
    // ar-7610: the workstation printed hosts [] from its own 3-day-old state files.
    let lines = [
        sent(
            "razer_laptop",
            NOW - 60,
            &["razer-laptop", "cachyos-x8664-main", "hp-victus"],
        ),
        // A former holder's retained copy, days old: never the one printed.
        sent("hp_victus", NOW - 86_400 * 3, &["cachyos-x8664-main"]),
        "agents/x/summary/cards {\"as_of\": 1}".to_string(),
        "agents/y/summary/bar not json".to_string(),
    ]
    .join("\n");
    let run = lease(1, (27, lines.as_str()));
    let doc = document_with(&run, Ok("broker.test:1883".into()), here, NOW);
    let names: Vec<&str> = doc["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["razer-laptop", "cachyos-x8664-main", "hp-victus"]);
    assert_eq!(doc["errors"], json!([]));
}

#[test]
fn the_holder_and_a_machine_that_knows_no_holder_build_the_bar_here() {
    for held in [0, 2] {
        let run = lease(held, (27, "never read"));
        let doc = document_with(&run, Ok("broker.test:1883".into()), here, NOW);
        assert_eq!(doc["errors"], json!(["built here"]), "held exit {held}");
        assert_eq!(run.ran.borrow().as_slice(), ["fleet-lease held"]);
    }
}

#[test]
fn an_old_holder_bar_says_how_old_and_an_unread_one_falls_to_the_local_build_named() {
    let run = lease(
        1,
        (
            0,
            sent("razer_laptop", NOW - 3600, &["razer-laptop"]).as_str(),
        ),
    );
    let doc = document_with(&run, Ok("broker.test:1883".into()), here, NOW);
    assert_eq!(doc["hosts"][0]["name"], "razer-laptop");
    assert_eq!(
        doc["errors"][0],
        "lease holder's bar: the newest summary/bar was sent 1h ago"
    );

    // Negative controls: no retained bar, no mosquitto_sub, no broker answering, none set.
    let set = Ok("broker.test:1883");
    for (sub, broker, why) in [
        ((27, ""), set, "no summary/bar on broker.test:1883"),
        ((127, ""), set, "mosquitto_sub is not installed"),
        ((124, ""), set, "cannot reach the broker broker.test:1883"),
        ((1, ""), set, "cannot reach the broker broker.test:1883"),
        (
            (27, ""),
            Err("no broker: set AGENT_MQTT_HOST in /x"),
            "no broker: set AGENT_MQTT_HOST in /x",
        ),
    ] {
        let run = lease(1, sub);
        let doc = document_with(
            &run,
            broker.map(str::to_string).map_err(str::to_string),
            here,
            NOW,
        );
        assert_eq!(
            doc["errors"],
            json!([format!("lease holder's bar: {why}"), "built here"])
        );
    }
}
