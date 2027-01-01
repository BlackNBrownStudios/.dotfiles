use super::*;
use crate::pipeline::tests::snapshot;
use crate::pipeline::Reason;
use crate::queue::{Item, Stats, LIST_FAILED};
use crate::queue_verdict::{Line, Verdict};
use crate::settings_live::Holds;
use agent_core::board_feed;

mod feed_counts;
mod figures;
mod held;
mod pile;
mod promote;
pub(crate) mod rail;

/// The fixture registry with nothing held.
pub(crate) fn stages() -> Stages {
    Stages::of(Ok(agent_core::stages::fixture()), &Holds::default())
}

/// An agent board of `open` rows, 5 next and the rest under a hold, with 70 more started.
pub(crate) fn agents(open: usize) -> BoardCount {
    let planned = open - 5;
    serde_json::from_value(serde_json::json!({
        "open": open,
        "sorted": {"as_of": 1, "started": 70, "next": 5, "planned": planned, "scheduled": 0,
            "human": 0, "stuck": 0, "off": 0,
            "reasons": [{"group": "planned", "reason": "hold", "says": "under a hold", "n": planned}]},
    }))
    .unwrap()
}

/// The board feed's two counts the fixture rails draw: 4 lines waiting, 312 agent rows on Board.
/// The fixture snapshot's inbox and backlog steps carry the same figures, so a test that reads
/// them still lines up; `the_inbox_and_backlog_read_the_feed_never_the_snapshot` tells them apart.
pub(crate) fn fed() -> Board {
    Board {
        inbox: Some(4),
        agents: Some(agents(312)),
    }
}

pub(crate) fn pipe(ratio: f64) -> Pipeline {
    snapshot(&[
        ("inbox", 4, 1.0, 0.1),
        ("backlog", 312, 1.0, 0.1),
        ("promote", 0, 1.0, 0.1),
        ("queued", 3, 1.0, 0.1),
        ("dispatch", 21, 1.0, 0.1),
        ("running", 1, 540.0, ratio),
    ])
}

pub(crate) fn queue() -> Queue {
    let item = |slug: &str, state| Item {
        slug: slug.into(),
        state,
        ..Item::default()
    };
    // Held on another item, in the words agent-queue lists it with.
    let mut after = item("c", State::Queued);
    after.extra.insert("hold".into(), "after b".into());
    // Held on an ask: queued, the human's answer due.
    let mut asked = item("d", State::Queued);
    asked.tags = "ask:a1".into();
    asked.extra.insert("hold".into(), "ask:a1 (pending)".into());
    Queue {
        items: vec![
            item("a", State::Running),
            item("b", State::Queued),
            after,
            asked,
            item("e", State::Review),
        ],
        stats: Some(Stats {
            recent: Some(Recent {
                added_6h: 41,
                done_6h: 52,
                done_24h: 280,
                ..Recent::default()
            }),
            ..Stats::default()
        }),
        ..Queue::default()
    }
}

/// `q` plus three runs of one item (cancelled, failed, shipped) and a check that closed with no
/// merge, all finished at `at`: shipped 1 and checks 1, against the 280 runs `recent.done_24h`
/// counts, so a read of the rolling count fails every assert on the done node.
pub(crate) fn shipped(mut q: Queue, at: i64) -> Queue {
    let stamp = chrono::DateTime::from_timestamp(at, 0)
        .unwrap()
        .to_rfc3339();
    let run = |slug: &str, status: &str, outcome: Option<&str>| Item {
        slug: slug.into(),
        state: State::Done,
        status: Some(status.into()),
        result: outcome.map(Into::into),
        finished: Some(stamp.clone()),
        ..Item::default()
    };
    q.items.extend([
        run("s", "cancelled", None),
        run("s", "failed", None),
        run("s", "ok", Some("landed")),
        run("chk", "ok", Some("no-pr")),
    ]);
    q
}

/// The mockup's snapshot: dispatch stopped by the slots gate, up next far past its bound, and
/// three problems at the inbox.
fn stuck() -> Pipeline {
    let mut p = pipe(2.25);
    let q = p.steps.iter_mut().find(|s| s.stage == "queued").unwrap();
    (q.oldest_min, q.in_24h, q.out_24h) = (Some(5472.0), Some(110), Some(220));
    (q.age_p90_min, q.bound, q.ratio, q.score) =
        (Some(4080.0), Some(720.0), Some(5.67), Some(5.67));
    let d = p.stages.iter_mut().find(|s| s.stage == "dispatch").unwrap();
    // Dispatch has no age, only a hold measured against its starved bound.
    (d.age_p90_min, d.bound, d.ratio) = (None, None, None);
    d.verdict = Some("stopped".into());
    d.moves_24h = Some(1068);
    (d.score, d.measure, d.measure_bound) = (Some(1.06), Some(64.0), Some(60.0));
    d.held = Some(Shown::note("slots, 41 live sessions over the target of 40"));
    d.held_kind = Some("units".into());
    d.clears = Some(Shown::next("Clears when a session ends"));
    d.why = vec![
        Reason {
            reason: Shown::note("held by slots"),
            n: 14,
        },
        Reason {
            reason: Shown::note("started on a floor"),
            n: 4,
        },
    ];
    let i = p.steps.iter_mut().find(|s| s.stage == "inbox").unwrap();
    i.problems_n = Some(3);
    for (n, why, kind) in [(1, "", "failed"), (4, "no project", "refused")] {
        i.problems.push(Problem {
            ts: "2026-11-09T01:16:00-08:00".into(),
            target: "ucp-412".into(),
            kind: kind.into(),
            why: Shown::note(why),
            n,
        });
    }
    p
}

pub(crate) fn build(q: Option<&Queue>, p: Option<Pipeline>, st: &Stages) -> Rail {
    Rail::build(q, p.map(|p| Ok(Some(p))).as_ref(), fed(), st, 0)
}

fn node_at<'a>(r: &'a Rail, key: &str) -> &'a Node {
    r.node(key).unwrap()
}

fn link_at<'a>(r: &'a Rail, key: &str) -> &'a Link {
    r.link(key).unwrap()
}

/// Each fact as one `label: value` line, what an assert compares.
fn lines(facts: &[Fact]) -> Vec<String> {
    facts.iter().map(ToString::to_string).collect()
}

fn subs(n: &Node) -> Vec<&str> {
    n.subs.iter().map(|s| s.text.full()).collect()
}

/// A snapshot's loop and exit counts, by registry id.
fn counted(p: &mut Pipeline) {
    let reg = agent_core::stages::fixture();
    p.loops = Some(reg.loops.iter().map(|m| (m.id.clone(), 3)).collect());
    p.exits = Some(reg.exits.iter().map(|m| (m.id.clone(), 5)).collect());
    p.loops.as_mut().unwrap().insert("back-to-queue".into(), 41);
}

#[test]
fn six_states_and_four_links_in_flow_order_each_with_its_count() {
    let r = fresh();
    let walk: Vec<_> = r.walk().iter().map(|e| e.key().to_string()).collect();
    assert_eq!(
        walk,
        [
            "inbox", "intake", "backlog", "promote", "queued", "dispatch", "running", "review",
            "land", "done"
        ]
    );
    assert_eq!(r.order, walk, "the JSON carries the drawing order");
    assert_eq!(r.nodes.len(), 6);
    let counts: Vec<_> = r.nodes.iter().map(|n| n.count.as_deref()).collect();
    assert_eq!(
        counts,
        [
            Some("4"),
            Some("312"),
            Some("1"),
            Some("1"),
            Some("1"),
            Some("1")
        ]
    );
    let labels: Vec<_> = r.nodes.iter().map(|n| n.label.full()).collect();
    assert_eq!(
        labels,
        [
            "inbox",
            "agent board",
            "up next",
            "running",
            "on a PR",
            "done today"
        ]
    );
}

#[test]
fn each_state_opens_its_table_and_each_link_joins_two_states() {
    let r = fresh();
    let tables: Vec<_> = r
        .nodes
        .iter()
        .map(|n| n.table.map(|t| (t.tab, t.section)))
        .collect();
    assert_eq!(
        tables,
        [
            Some(("flow", "inbox")),
            Some(("flow", "candidates")),
            Some(("flow", "state")),
            Some(("flow", "state")),
            Some(("flow", "state")),
            Some(("flow", "state"))
        ]
    );
    // An item an ask holds is up next, so running says no part of its own.
    assert!(node_at(&r, "running").subs.is_empty());
    let paths: Vec<_> = r
        .links
        .iter()
        .map(|l| (l.from.as_str(), l.to.as_str()))
        .collect();
    assert_eq!(
        paths,
        [
            ("want", "backlog"),
            ("backlog", "queued"),
            ("queued", "running"),
            ("review", "done")
        ]
    );
    assert!(r
        .links
        .iter()
        .all(|l| l.state == LinkState::On && l.stop.is_none()));
    assert_eq!((r.head.clone(), r.open_key.as_str()), (None, "inbox"));
    assert!(!r.stale);
    // Done is the items shipped since midnight (3 runs of one item and a check make 1), not the
    // 280 runs the rolling `recent.done_24h` counts.
    assert_eq!(
        node_at(&r, "done").facts,
        [fact("Closed with no merge", "1 check")]
    );
}

/// The rail on the fixture: a fresh snapshot (312 agent rows in its backlog) and one item shipped today.
pub(super) fn fresh() -> Rail {
    let now = 1_794_010_893;
    let mut p = pipe(0.5);
    p.as_of = Some(now - 60);
    Rail::build(
        Some(&shipped(queue(), now)),
        Some(&Ok(Some(p))),
        fed(),
        &stages(),
        now,
    )
}

/// A fact that restates the node: the count again, the 24h in and out, or the drain.
fn old_style(f: &str) -> bool {
    f.contains(" items") || f.contains("/-") || f.contains("drain") || f.contains("switch:")
}

#[test]
fn no_fact_repeats_the_count_or_the_in_and_out() {
    let mut p = stuck();
    counted(&mut p);
    let r = build(Some(&shipped(queue(), 0)), Some(p), &stages());
    let facts: Vec<&Fact> = r
        .nodes
        .iter()
        .flat_map(|n| &n.facts)
        .chain(r.links.iter().flat_map(|l| &l.facts))
        .collect();
    assert!(!facts.is_empty());
    for f in &facts {
        assert!(!old_style(&f.to_string()), "{f}");
    }
    assert_eq!(
        lines(&node_at(&r, "queued").facts),
        ["Age: p90 2.8d, oldest 3.8d, limit 12h00m"]
    );
    // NEGATIVE CONTROL: a restated fact trips the check.
    assert!(old_style(
        "2 items, p90 2.8d, oldest 3.8d, bound 12h00m (5.7x), 24h +110/-220"
    ));
}

/// Every panel line is a label and a value, so a surface draws a grid and never parses a sentence.
#[test]
fn every_fact_on_the_rail_has_a_label_and_a_value() {
    let mut p = stuck();
    counted(&mut p);
    let mut q = shipped(queue(), 0);
    let st = q.stats.as_mut().unwrap();
    (st.wait_minutes_median, st.to_pr_minutes_median) = (Some(17), Some(79));
    let r = build(Some(&q), Some(p), &stages());
    let facts: Vec<&Fact> = (r.nodes.iter().flat_map(|n| &n.facts))
        .chain(r.links.iter().flat_map(|l| &l.facts))
        .collect();
    assert!(facts.len() >= 6, "{facts:?}");
    for f in &facts {
        let (l, v) = (f.label.full().trim(), f.value.full().trim());
        assert!(!l.is_empty() && !v.is_empty(), "{f:?}");
        assert!(!l.ends_with(':') && !v.starts_with(':'), "{f:?}");
    }
    // NEGATIVE CONTROL: a fact with no value fails the check.
    let empty = fact("Age", "");
    assert!(empty.value.full().trim().is_empty());
}

/// The registry's `question` reaches the state and the arrow that carry one, and no other.
#[test]
fn a_state_and_an_arrow_say_their_question_from_the_registry() {
    let r = build(Some(&queue()), Some(pipe(0.5)), &stages());
    assert_eq!(
        node_at(&r, "inbox").question.as_ref().map(|s| s.full()),
        Some("Where does a new line wait until intake routes it?")
    );
    assert_eq!(
        link_at(&r, "dispatch").question.as_ref().map(|s| s.full()),
        Some("What starts an up-next item in a session, and what holds it back?")
    );
    // NEGATIVE CONTROL: a state and an arrow whose registry entry has none say none.
    let mut reg = agent_core::stages::fixture();
    reg.states
        .iter_mut()
        .find(|s| s.id == "queued")
        .unwrap()
        .question = None;
    reg.arrows
        .iter_mut()
        .find(|a| a.id == "promote")
        .unwrap()
        .question = None;
    let r = build(
        Some(&queue()),
        Some(pipe(0.5)),
        &Stages::of(Ok(reg), &Holds::default()),
    );
    assert_eq!(node_at(&r, "queued").question, None);
    assert_eq!(link_at(&r, "promote").question, None);
    assert!(node_at(&r, "inbox").question.is_some());
}

#[test]
fn the_wait_median_sits_on_up_next_and_the_to_pr_median_on_running() {
    let mut q = queue();
    let st = q.stats.as_mut().unwrap();
    (st.wait_minutes_median, st.to_pr_minutes_median) = (Some(17), Some(79));
    let r = build(Some(&q), Some(pipe(0.5)), &stages());
    let has = |key: &str, f: &str| lines(&node_at(&r, key).facts).iter().any(|x| x == f);
    assert!(has("queued", "Wait median: 17m"));
    assert!(has("running", "To PR median: 1h19m"));
    // NEGATIVE CONTROL: each median is on its own state only, and no window total rides along.
    assert!(!has("running", "Wait median: 17m") && !has("queued", "To PR median: 1h19m"));
    assert!(r
        .nodes
        .iter()
        .flat_map(|n| &n.facts)
        .all(|f| !f.to_string().contains("done since")));
}

#[test]
fn a_loop_sits_on_the_state_it_leaves_only() {
    let mut p = pipe(0.5);
    counted(&mut p);
    p.loops.as_mut().unwrap().insert("requeue".into(), 64);
    let r = build(Some(&queue()), Some(p), &stages());
    let on = |id: &str| -> Vec<&str> {
        r.nodes
            .iter()
            .filter(|n| n.moves.iter().any(|m| m.id == id))
            .map(|n| n.key.as_str())
            .collect()
    };
    assert_eq!(on("requeue"), ["running"]);
    let requeue = node_at(&r, "running")
        .moves
        .iter()
        .find(|m| m.id == "requeue")
        .unwrap();
    assert_eq!(
        (
            requeue.kind,
            requeue.count,
            requeue.path.as_str(),
            requeue.to.as_deref()
        ),
        ("loop", Some(64), "running -> up next", Some("queued"))
    );
    // An ask leaves the first state it names; an exit from `want` sits on the inbox.
    assert_eq!(on("ask"), ["running"]);
    assert_eq!(on("refused"), ["inbox"]);
    let cancelled = r
        .nodes
        .iter()
        .flat_map(|n| &n.moves)
        .find(|m| m.id == "cancelled");
    assert_eq!(
        cancelled.map(|m| (m.kind, m.path.as_str(), m.to.clone())),
        Some(("exit", "leaves from up next or running or on a PR", None))
    );
    let all: usize = r.nodes.iter().map(|n| n.moves.len()).sum();
    let reg = agent_core::stages::fixture();
    assert_eq!(all, reg.loops.len() + reg.exits.len(), "each once");
    assert_eq!(r.moves_note, None);
}

#[test]
fn the_inbox_says_its_arrivals_by_source_and_its_growth_while_past_bound() {
    let mut p = pipe(0.5);
    counted(&mut p);
    let i = p.steps.iter_mut().find(|s| s.stage == "inbox").unwrap();
    (i.in_24h, i.out_24h, i.score) = (Some(800), Some(48), Some(1.2));
    let r = build(Some(&queue()), Some(p), &stages());
    let inbox = node_at(&r, "inbox");
    assert_eq!(subs(inbox), ["past bound, +752 in 24h"]);
    assert!(lines(&inbox.facts).contains(&"Arrived, 24h: follow up 3, captures 797".to_string()));
    // NEGATIVE CONTROL: within its bound the inbox says no growth.
    let calm = build(Some(&queue()), Some(pipe(0.5)), &stages());
    assert!(node_at(&calm, "inbox").subs.is_empty());
}

#[test]
fn a_gate_with_no_hold_pauses_dispatch_amber_and_says_it_once() {
    let mut q = queue();
    q.verdict = Some(Verdict {
        paused: Some(Shown::note("no account has room")),
        ..Verdict::default()
    });
    let r = build(Some(&q), Some(pipe(0.5)), &stages());
    let d = link_at(&r, "dispatch");
    assert_eq!(
        (d.state, d.stop.as_ref().map(|s| s.full()), d.held.is_none()),
        (LinkState::Paused, Some("no account has room"), true)
    );
    assert!(
        d.said.iter().all(|s| !s.line.full().starts_with("Paused")),
        "{:?}",
        d.said
    );
    let h = r.head.as_ref().unwrap();
    assert_eq!(
        (h.text.full(), h.tone, h.key.as_str()),
        ("Bottleneck: dispatch paused.", Level::Warn, "dispatch")
    );
    assert_eq!(r.open_key, "dispatch");
    // A snapshot that calls dispatch stopped pauses it too, with the gate's words.
    let r = build(Some(&queue()), Some(stuck()), &stages());
    let d = link_at(&r, "dispatch");
    assert_eq!(
        (d.state, d.stop.as_ref().map(|s| s.full())),
        (
            LinkState::Paused,
            Some("slots, 41 live sessions over the target of 40")
        )
    );
    assert_eq!(
        lines(&d.facts),
        [
            "Main lane: held 1h04m, starved after 1h00m",
            "Passes, last hour: 14 held by slots, 4 started on a floor",
            "Clears: when a session ends",
        ]
    );
    assert_eq!(d.count, Some(1068));
    // NEGATIVE CONTROL: no gate and no stop, dispatch is on.
    let on = build(Some(&queue()), Some(pipe(0.5)), &stages());
    assert_eq!(link_at(&on, "dispatch").state, LinkState::On);
}

/// Intake never reads `on` with no reason while inbox-triage is stopped at its budget.
#[test]
fn intake_stopped_by_its_runner_pauses_amber_with_its_passes_and_heads_the_rail() {
    let mut p = pipe(0.5);
    let mut i = p.stages[0].clone();
    i.stage = "intake".into();
    (i.age_p90_min, i.bound, i.ratio, i.problems_n) = (None, None, None, None);
    (i.measure, i.measure_bound, i.score) = (Some(156.0), Some(360.0), Some(0.43));
    i.verdict = Some("stopped".into());
    i.held = Some(Shown::note("inbox-triage is held (stopped at its budget)"));
    i.why = vec![
        Reason {
            reason: Shown::note("blocked (stopped at its budget)"),
            n: 3,
        },
        Reason {
            reason: Shown::note("worked"),
            n: 1,
        },
    ];
    let mut on = i.clone();
    p.stages.push(i);
    let r = build(Some(&queue()), Some(p), &stages());
    let l = link_at(&r, "intake");
    assert_eq!(
        (l.state, l.stop.as_ref().map(|s| s.full())),
        (
            LinkState::Paused,
            Some("inbox-triage is held (stopped at its budget)")
        )
    );
    assert_eq!(
        lines(&l.facts),
        [
            "Stopped: 2h36m, limit 6h00m",
            "Inbox runner runs, 24h: 3 blocked (stopped at its budget), 1 worked",
        ]
    );
    assert_eq!(
        r.head.as_ref().map(|h| (h.text.full(), h.key.as_str())),
        Some(("Bottleneck: intake paused.", "intake"))
    );
    // NEGATIVE CONTROL: a pass that worked after the stop leaves intake on, with no stop line.
    (on.verdict, on.held, on.measure, on.score) = (Some("ok".into()), None, Some(0.0), Some(0.0));
    let mut p = pipe(0.5);
    p.stages.push(on);
    let r = build(Some(&queue()), Some(p), &stages());
    let l = link_at(&r, "intake");
    assert_eq!(
        (l.state, l.stop.as_ref().map(|s| s.full())),
        (LinkState::On, None)
    );
    assert_eq!(
        lines(&l.facts),
        ["Inbox runner runs, 24h: 3 blocked (stopped at its budget), 1 worked"]
    );
}

#[test]
fn a_stage_the_human_holds_is_held_and_neutral_and_no_other_is() {
    let hold = crate::settings_live::HoldRow {
        resource: "promote".into(),
        by: "human".into(),
        reason: Shown::note("verify"),
        ..Default::default()
    };
    let holds = Holds {
        rows: vec![hold],
        ..Holds::default()
    };
    let held = Stages::of(Ok(agent_core::stages::fixture()), &holds);
    let r = build(Some(&queue()), None, &held);
    let promote = link_at(&r, "promote");
    assert_eq!(promote.state, LinkState::Held);
    assert!(promote.held.is_some());
    assert_eq!(
        promote.passes.as_ref().map(|s| s.full()),
        Some("the human's own Start on a row")
    );
    assert!(link_at(&r, "dispatch").passes.is_none());
    // Each loop and exit names the arrow whose switch governs it, held while that hold stands.
    let mv = |n: &str, id: &str| {
        let m = node_at(&r, n).moves.iter().find(|m| m.id == id).unwrap();
        (m.switch.clone(), m.held)
    };
    assert_eq!(mv("queued", "return"), (Some("promote".into()), true));
    assert_eq!(mv("running", "requeue"), (Some("dispatch".into()), false));
    assert_eq!(mv("running", "ask"), (None, false));
    let stop = promote.stop.as_ref().map(|s| s.full()).unwrap();
    assert!(stop.contains("kblab hold release promote"), "{stop}");
    assert_eq!(
        r.links.iter().filter(|l| l.state != LinkState::On).count(),
        1
    );
    let h = r.head.as_ref().unwrap();
    assert_eq!((h.tone, h.key.as_str()), (Level::Neutral, "promote"));
    // The head names the held link; its stop is said once, in the panel the head opens.
    assert_eq!(h.text, "Bottleneck: promote held.");
    assert_eq!(r.open_key, "promote");
    assert!(!h.text.full().contains("verify"), "{}", h.text);
    // A gate on dispatch is amber, so the hold still heads the rail.
    let mut q = queue();
    q.verdict = Some(Verdict {
        paused: Some(Shown::note("no account has room")),
        ..Verdict::default()
    });
    let r = build(Some(&q), None, &held);
    assert_eq!(r.head.unwrap().key, "promote");
}

/// A deliberate hold is off, not broken: its link and head are neutral, and a stop nobody chose
/// still leads it.
#[test]
fn a_deliberate_hold_is_neutral_and_a_real_stop_heads_the_rail_first() {
    let row = |resource: &str, kind: &str| crate::settings_live::HoldRow {
        resource: resource.into(),
        kind: kind.into(),
        by: "shepherd".into(),
        ..Default::default()
    };
    let rail = |rows| {
        let holds = Holds {
            rows,
            ..Holds::default()
        };
        let st = Stages::of(Ok(agent_core::stages::fixture()), &holds);
        build(Some(&queue()), None, &st)
    };
    let r = rail(vec![row("promote", "resource")]);
    let l = link_at(&r, "promote");
    assert_eq!((l.state, l.calm), (LinkState::Held, true));
    let h = r.head.unwrap();
    assert_eq!((h.tone, h.key.as_str()), (Level::Neutral, "promote"));
    let r = rail(vec![row("promote", "resource"), row("land", "load")]);
    assert!(!link_at(&r, "land").calm);
    let h = r.head.unwrap();
    assert_eq!((h.tone, h.key.as_str()), (Level::Bad, "land"));
}

/// A state the snapshot calls stopped is held, not stopped, when a deliberate hold is why.
#[test]
fn a_stopped_state_under_a_deliberate_hold_is_calm() {
    let mut p = pipe(0.5);
    let q = p.steps.iter_mut().find(|s| s.stage == "queued").unwrap();
    q.verdict = Some("stopped".into());
    for (by, calm) in [("human", true), ("shepherd", false)] {
        let holds = Holds {
            rows: vec![crate::settings_live::HoldRow {
                resource: "dispatch".into(),
                kind: "load".into(),
                by: by.into(),
                ..Default::default()
            }],
            ..Holds::default()
        };
        let st = Stages::of(Ok(agent_core::stages::fixture()), &holds);
        let r = build(Some(&queue()), Some(p.clone()), &st);
        let n = node_at(&r, "queued");
        assert_eq!((n.calm, n.stopped), (calm, !calm), "{by}");
        assert!(n.stop.is_some(), "why is said either way");
        // The rail is sent with each entry's tone and word, so the web never works them out.
        let json = serde_json::to_value(&r).unwrap();
        let sent = (json["nodes"].as_array().unwrap().iter())
            .find(|n| n["key"] == "queued")
            .unwrap();
        let want = if calm {
            ("plain", "held")
        } else {
            ("bad", "stopped")
        };
        let got = (sent["tone"].as_str(), sent["word"].as_str());
        assert_eq!(got, (Some(want.0), Some(want.1)), "{by}");
    }
}

/// A rail with promote held by the human, land by a session's claim, and dispatch paused by a gate.
fn switched() -> Rail {
    let row = |resource: &str, can_release| crate::settings_live::HoldRow {
        resource: resource.into(),
        by: "human".into(),
        until: "Dec 01 14:00".into(),
        reason: Shown::note("held from Flow"),
        can_release,
        ..Default::default()
    };
    let holds = Holds {
        rows: vec![row("promote", true), row("land", false)],
        ..Holds::default()
    };
    let mut q = queue();
    q.verdict = Some(Verdict {
        paused: Some(Shown::note("no account has room")),
        ..Verdict::default()
    });
    let reg = agent_core::stages::fixture();
    build(Some(&q), None, &Stages::of(Ok(reg), &holds))
}

#[test]
fn each_link_switch_says_what_a_click_does() {
    let r = switched();
    let at = |k: &str| {
        let l = link_at(&r, k);
        (l.state, l.switch, l.resource.as_str())
    };
    // Intake names no hold, so it has no switch to click.
    assert_eq!(at("intake"), (LinkState::On, Toggle::None, ""));
    assert_eq!(at("promote"), (LinkState::Held, Toggle::Release, "promote"));
    // A session's claim: only its holder lifts it.
    assert_eq!(at("land"), (LinkState::Held, Toggle::Locked, "land"));
    // A gate pause keeps the hold switch: the human stops the stage whatever its gate reads.
    assert_eq!(
        at("dispatch"),
        (LinkState::Paused, Toggle::Hold, "dispatch")
    );
    let json = serde_json::to_value(link_at(&r, "promote")).unwrap();
    assert_eq!(
        (json["switch"].as_str(), json["hold"].as_str()),
        (Some("release"), Some("promote"))
    );
    // A paused link is sent amber with its own word.
    let json = serde_json::to_value(&r).unwrap();
    let sent = (json["links"].as_array().unwrap().iter())
        .find(|l| l["key"] == "dispatch")
        .unwrap();
    let got = (sent["tone"].as_str(), sent["word"].as_str());
    assert_eq!(got, (Some("warn"), Some("paused")));
}

#[test]
fn a_held_link_names_who_since_until_and_why_and_unread_holds_leave_no_switch() {
    let stop = link_at(&switched(), "promote").stop.clone().unwrap();
    assert!(
        stop.full().starts_with("held by human since ")
            && stop.full().contains(" until Dec 01 14:00: held from Flow"),
        "{stop}"
    );
    // NEGATIVE CONTROL: holds that cannot be read leave no link a switch.
    let unread = Stages::of(
        Ok(agent_core::stages::fixture()),
        &Holds {
            error: Some(crate::display::Shown::note("denied")),
            ..Holds::default()
        },
    );
    let r = build(None, None, &unread);
    assert!(
        r.links.iter().all(|l| l.switch == Toggle::None),
        "{:?}",
        r.links
    );
}

#[test]
fn a_move_that_leaves_no_state_is_named_not_drawn_under_the_inbox() {
    let mut reg = agent_core::stages::fixture();
    reg.exits[0].from.clear();
    let id = reg.exits[0].id.clone();
    let r = build(None, None, &Stages::of(Ok(reg), &Holds::default()));
    assert!(r.nodes.iter().all(|n| n.moves.iter().all(|m| m.id != id)));
    assert_eq!(
        r.stages_error,
        Some(Shown::note(&format!("no from in the pipeline: {id}")))
    );
    // NEGATIVE CONTROL: the registry as it is seats every move and says nothing.
    assert_eq!(build(None, None, &stages()).stages_error, None);
}

#[test]
fn unread_holds_hold_every_link_and_an_unread_registry_says_why() {
    let holds = Holds {
        error: Some(crate::display::Shown::note("denied")),
        ..Holds::default()
    };
    let unread = Stages::of(Ok(agent_core::stages::fixture()), &holds);
    let r = build(None, None, &unread);
    assert!(r
        .links
        .iter()
        .filter(|l| !l.resource.is_empty())
        .all(|l| l.state == LinkState::Held && l.stop.is_some()));
    // A stage with no hold has no switch to read, so unread holds do not stop it.
    assert_eq!(link_at(&r, "intake").state, LinkState::On);
    let none = Stages::of(Err("gone".into()), &Holds::default());
    let r = build(None, None, &none);
    assert!(r.nodes.is_empty() && r.links.is_empty());
    assert_eq!(r.stages_error.as_ref().map(|s| s.full()), Some("gone"));
    // A registry that marks no state with a chip draws every state and says why.
    let mut reg = agent_core::stages::fixture();
    reg.states.iter_mut().for_each(|s| s.chip.clear());
    let bare = Stages::of(Ok(reg), &Holds::default());
    let r = build(Some(&queue()), None, &bare);
    assert_eq!(r.nodes.len(), 6);
    assert_eq!(
        r.stages_error.as_ref().map(|s| s.full()),
        Some("no state in the pipeline has a chip")
    );
}

/// A red verdict line ("sat ready too long") must not head the rail while the work piles up
/// elsewhere. A verdict line is said under its entry and a bound on its node; neither heads it.
#[test]
fn a_verdict_line_or_a_bound_is_said_on_its_entry_never_as_the_head() {
    let line = |level, text: &str, node: &'static str| Line {
        level,
        text: Shown::note(text),
        act: Shown::default(),
        to: String::new(),
        run: "",
        node,
    };
    let mut p = pipe(0.5);
    let i = p.steps.iter_mut().find(|s| s.stage == "inbox").unwrap();
    (i.age_p90_min, i.bound, i.score) = (Some(3024.0), Some(2880.0), Some(1.05));
    let mut q = queue();
    q.verdict = Some(Verdict {
        exceptions: vec![line(crate::home::Level::Red, "No pass in 40m", "dispatch")],
        ..Verdict::default()
    });
    let r = build(Some(&q), Some(p.clone()), &stages());
    assert_eq!(r.head, None);
    assert!(node_at(&r, "inbox").hot);
    assert_eq!(link_at(&r, "dispatch").said[0].line, "No pass in 40m.");
    // NEGATIVE CONTROL: work that piles up still heads the rail over both.
    p.steps.push(Step {
        stage: "review".into(),
        in_24h: Some(20),
        out_24h: Some(2),
        score: Some(2.0),
        ..Step::default()
    });
    let r = build(Some(&q), Some(p), &stages());
    assert_eq!(r.head.map(|h| h.key), Some("review".into()));
}

#[test]
fn the_promote_link_counts_its_moves_and_land_its_failures() {
    let mut p = pipe(0.5);
    let a = p.stages.iter_mut().find(|s| s.stage == "promote").unwrap();
    (a.age_p90_min, a.bound, a.ratio) = (None, None, None);
    a.moves_24h = Some(12);
    let review = p.steps.iter_mut().find(|s| s.stage == "review");
    if let Some(rv) = review {
        rv.why = vec![
            Reason {
                reason: Shown::note("land failed, checks: gate"),
                n: 31,
            },
            Reason {
                reason: Shown::note("land failed, queue doc"),
                n: 25,
            },
        ];
    } else {
        let mut rv = p.steps[0].clone();
        rv.stage = "review".into();
        rv.why = vec![
            Reason {
                reason: Shown::note("land failed, checks: gate"),
                n: 31,
            },
            Reason {
                reason: Shown::note("land failed, queue doc"),
                n: 25,
            },
        ];
        rv.problems.clear();
        p.steps.push(rv);
    }
    let r = build(Some(&queue()), Some(p), &stages());
    let n = link_at(&r, "promote");
    assert_eq!(n.count, Some(12));
    // A stage with no promote block says its counts were not read, never a blank box.
    assert_eq!(
        lines(&n.facts),
        ["Promote counts: not read (fleet-bench promote_24h)"]
    );
    assert!(!n.hot && n.state == LinkState::On);
    assert_eq!(
        link_at(&r, "land").facts,
        [fact("Failed, 24h", "56 (checks: gate 31, queue doc 25)")]
    );
}

/// NEGATIVE CONTROL: a promote measure from a snapshot cut before the queue cap went says
/// nothing about a cap: promote has no measure line now.
#[test]
fn a_promote_measure_from_an_old_snapshot_says_nothing_about_a_cap() {
    let mut p = pipe(0.5);
    let a = p.stages.iter_mut().find(|s| s.stage == "promote").unwrap();
    (a.measure, a.measure_bound, a.score) = (Some(7.0), Some(50.0), Some(0.14));
    let r = build(Some(&queue()), Some(p), &stages());
    let facts = lines(&link_at(&r, "promote").facts);
    assert!(
        !facts.iter().any(|f| f.to_lowercase().contains("cap")),
        "{facts:?}"
    );
    assert_eq!(
        link_at(&r, "intake").count,
        None,
        "an uncounted link reads -"
    );
}

#[test]
fn up_next_says_its_holds_in_words_and_leaves_the_ready_ones_to_its_subline() {
    let mut p = pipe(0.5);
    let q = p.steps.iter_mut().find(|s| s.stage == "queued").unwrap();
    q.why = ["runnable", "after", "ask", "held"]
        .iter()
        .zip([3, 20, 12, 0])
        .map(|(r, n)| Reason {
            reason: Shown::note(r),
            n,
        })
        .collect();
    let r = build(Some(&queue()), Some(p), &stages());
    let facts = lines(&node_at(&r, "queued").facts);
    assert!(
        facts.contains(&"Held: 20 after another item, 12 on an ask".to_string()),
        "{facts:?}"
    );
}

#[test]
fn a_problem_says_when_what_and_why_and_only_an_item_opens() {
    let r = build(Some(&queue()), Some(stuck()), &stages());
    let i = node_at(&r, "inbox");
    assert_eq!(i.problems_n, 3);
    assert_eq!(i.problems[0].text, "01:16 ucp-412 failed no cause recorded");
    assert_eq!(i.problems[0].queue_item.as_deref(), Some("ucp-412"));
    let t = &i.problems[0];
    assert_eq!(
        (
            t.at.as_str(),
            t.subject.full(),
            t.kind.as_str(),
            t.n,
            t.why.full()
        ),
        ("01:16", "ucp-412", "failed", 1, "no cause recorded")
    );
    assert_eq!(i.problems[1].text, "01:16 ucp-412 refused 4x no project");
    assert_eq!(
        (i.problems[1].n, i.problems[1].why.full()),
        (4, "no project")
    );
    assert_eq!(i.problems[1].queue_item, None);
    assert_eq!(r.open_key, "dispatch", "the paused gate starts open");
    // Nothing wrong opens the state with the most problems.
    let mut p = pipe(0.5);
    p.steps
        .iter_mut()
        .find(|s| s.stage == "inbox")
        .unwrap()
        .problems_n = Some(2);
    let r = build(Some(&queue()), Some(p), &stages());
    assert_eq!((r.head.is_none(), r.open_key.as_str()), (true, "inbox"));
}

#[test]
fn a_parts_problems_are_its_parents() {
    // A registry that gives `review` no chip makes it a part of the main state before it.
    let mut reg = agent_core::stages::fixture();
    reg.states
        .iter_mut()
        .filter(|s| s.id == "review")
        .for_each(|s| s.chip.clear());
    let parted = Stages::of(Ok(reg), &Holds::default());
    let mut p = pipe(0.5);
    p.steps.push(Step {
        stage: "review".into(),
        ..Step::default()
    });
    let w = p.steps.iter_mut().find(|s| s.stage == "review").unwrap();
    w.problems_n = Some(2);
    w.problems.push(Problem {
        ts: "2026-11-09T01:16:00-08:00".into(),
        target: "ucp-9".into(),
        kind: "failed".into(),
        why: Shown::note("asked twice"),
        n: 1,
    });
    let r = build(Some(&queue()), Some(p), &parted);
    let running = node_at(&r, "running");
    assert_eq!(running.problems_n, 2);
    assert_eq!(subs(running), ["1 on a PR"]);
    assert_eq!(running.problems[0].queue_item.as_deref(), Some("ucp-9"));
}

#[test]
fn negative_control_nothing_read_is_dash_never_zero() {
    let now = 1_794_010_893;
    let none = Rail::build(None, None, Board::default(), &stages(), now);
    assert!(none.reading);
    assert!(none.nodes.iter().all(|n| n.count.is_none()));
    assert!(none.links.iter().all(|l| l.count.is_none()));
    let mut p = pipe(0.5);
    p.as_of = Some(now - STALE_SECS - 1);
    assert!(Rail::build(None, Some(&Ok(Some(p.clone()))), fed(), &stages(), now).stale);
    p.as_of = None;
    assert!(Rail::build(None, Some(&Ok(Some(p))), fed(), &stages(), now).stale);
    // A failed snapshot and an unread feed: the queue still counts, the inbox reads dash.
    let bad = Rail::build(
        Some(&queue()),
        Some(&Err("broken".into())),
        Board::default(),
        &stages(),
        now,
    );
    assert_eq!(bad.error.as_ref().map(|s| s.full()), Some("broken"));
    assert_eq!(node_at(&bad, "inbox").count, None);
    assert_eq!(node_at(&bad, "queued").count.as_deref(), Some("1"));
    assert!(Rail::build(None, Some(&Ok(None)), fed(), &stages(), now).absent);
}

#[test]
fn a_queue_that_could_not_be_listed_reads_dash_never_zero() {
    let q = Queue {
        errors: vec![Shown::note(&format!("{LIST_FAILED}: boom"))],
        ..Queue::default()
    };
    let r = build(Some(&q), None, &stages());
    for key in ["queued", "running", "review"] {
        assert_eq!(node_at(&r, key).count, None, "{key}");
    }
    assert!(node_at(&r, "running").subs.is_empty());
    // The control: the same empty queue, read, is a real zero, and no `0 stuck` is said.
    let read = build(Some(&Queue::default()), None, &stages());
    assert_eq!(node_at(&read, "running").count.as_deref(), Some("0"));
    assert!(node_at(&read, "running").subs.is_empty());
}

#[test]
fn on_a_pr_says_why_its_items_wait() {
    let item = |slug: &str, set: fn(&mut Item)| {
        let mut i = Item {
            slug: slug.into(),
            state: State::Review,
            ..Item::default()
        };
        set(&mut i);
        i
    };
    let q = Queue {
        items: vec![
            item("a", |i| i.pr = Some("o/r#1".into())),
            item("b", |i| i.pr = Some("o/r#2".into())),
            item("c", |i| {
                i.pr = Some("o/r#3".into());
                i.partial_flag = Some("yes".into());
            }),
        ],
        ..Queue::default()
    };
    let r = build(Some(&q), None, &stages());
    let review = node_at(&r, "review");
    assert_eq!(review.count.as_deref(), Some("3"));
    assert_eq!(
        review.facts.last().map(ToString::to_string).as_deref(),
        Some("Why on a PR: 2 on its merge, 1 on a final landing")
    );
}

#[test]
fn up_next_says_its_held_part_and_running_its_stuck_part() {
    let mut q = queue();
    q.items[0].started = Some("2026-11-06T10:00:00Z".into());
    let now = chrono::DateTime::parse_from_rfc3339("2026-11-06T12:00:00Z")
        .unwrap()
        .timestamp();
    let at_rest = Rail::build(Some(&q), None, fed(), &stages(), now);
    assert!(node_at(&at_rest, "running").subs.is_empty());
    q.sessions = Some(std::collections::HashMap::from([(
        "a".to_string(),
        crate::queue::Health {
            bucket: "STALLED".into(),
            ..Default::default()
        },
    )]));
    let r = Rail::build(Some(&q), None, fed(), &stages(), now);
    assert_eq!(subs(node_at(&r, "queued")), ["2 held"]);
    let running = node_at(&r, "running");
    assert_eq!(subs(running), ["1 stuck"]);
    assert!(running.subs[0].hot);
    // NEGATIVE CONTROL: a queue with nothing held says no held part.
    let mut free = queue();
    free.items.retain(|i| i.held_by().is_none());
    let r = build(Some(&free), None, &stages());
    assert!(node_at(&r, "queued").subs.is_empty());
}

fn line(level: crate::home::Level, text: &str, node: &'static str) -> Line {
    Line {
        level,
        text: Shown::note(text),
        act: Shown::default(),
        to: crate::queue_verdict::UP_NEXT.into(),
        run: "",
        node,
    }
}

#[test]
fn each_verdict_line_rides_its_node_or_link() {
    let mut q = queue();
    q.verdict = Some(Verdict {
        exceptions: vec![
            line(crate::home::Level::Warn, "Dispatch slow 10m", "dispatch"),
            line(
                crate::home::Level::Warn,
                "1 shepherd due line(s) unhandled",
                "running",
            ),
            line(crate::home::Level::Warn, "2 asks unanswered", "queued"),
        ],
        ..Verdict::default()
    });
    let r = build(Some(&q), Some(pipe(0.5)), &stages());
    let said =
        |s: &[Said]| -> Vec<String> { s.iter().map(|s| s.line.full().to_string()).collect() };
    assert_eq!(said(&link_at(&r, "dispatch").said), ["Dispatch slow 10m."]);
    assert_eq!(
        said(&node_at(&r, "running").said),
        ["1 shepherd due line(s) unhandled."]
    );
    assert_eq!(said(&node_at(&r, "queued").said), ["2 asks unanswered."]);
    assert_eq!(
        link_at(&r, "dispatch").said[0].to,
        crate::queue_verdict::UP_NEXT
    );
    assert!(r.unplaced.is_empty());
}

#[test]
fn a_verdict_about_itself_or_an_unknown_node_rides_the_rail() {
    let mut q = queue();
    // NEGATIVE CONTROL: a flowing verdict says nothing anywhere, and one that could not be read
    // rides the rail as a line of its own, under no node.
    q.verdict = Some(Verdict::default());
    let r = build(Some(&q), Some(pipe(0.5)), &stages());
    assert!(r.nodes.iter().all(|n| n.said.is_empty()) && r.unplaced.is_empty());
    q.verdict = Some(Verdict {
        error: Some(Shown::note("prometheus is down")),
        ..Verdict::default()
    });
    let r = build(Some(&q), Some(pipe(0.5)), &stages());
    assert!(r.nodes.iter().all(|n| n.said.is_empty()));
    assert_eq!(r.unplaced.len(), 1);
    assert!(r.unplaced[0]
        .line
        .full()
        .starts_with("No flow verdict: prometheus is down"));
    // A line for a node the registry lacks is still said, never dropped.
    q.verdict = Some(Verdict {
        exceptions: vec![line(
            crate::home::Level::Warn,
            "Dispatch slow 10m",
            "nowhere",
        )],
        ..Verdict::default()
    });
    let r = build(Some(&q), Some(pipe(0.5)), &stages());
    assert_eq!(r.unplaced.len(), 1);
}

#[test]
fn negative_control_a_snapshot_that_could_not_count_says_so_and_never_zero() {
    // fleet-bench writes null loops and exits when the ledger cannot be read.
    let r = build(Some(&queue()), Some(pipe(0.5)), &stages());
    assert!(r
        .nodes
        .iter()
        .flat_map(|n| &n.moves)
        .all(|m| m.count.is_none()));
    assert!(r
        .moves_note
        .as_ref()
        .map(|s| s.full())
        .unwrap()
        .contains("no counts for them"));
    let none = Rail::build(Some(&queue()), Some(&Ok(None)), fed(), &stages(), 0);
    assert!(none.moves_note.is_none());
    // A planted loop the snapshot did not count lands on its state and reads `-`.
    let mut reg = agent_core::stages::fixture();
    reg.loops.push(agent_core::stages::MoveDef {
        id: "planted-loop".into(),
        from: vec!["review".into()],
        to: Some(vec!["queued".into()]),
        ..Default::default()
    });
    let planted = Stages::of(Ok(reg), &Holds::default());
    let mut p = pipe(0.5);
    counted(&mut p);
    let r = build(Some(&queue()), Some(p), &planted);
    let l = node_at(&r, "review").moves.last().unwrap();
    assert_eq!((l.label.full(), l.count), ("planted loop", None));
}

#[test]
fn a_land_failure_opens_its_item_unless_it_only_knows_the_pr() {
    let p = |subject: &str| Problem {
        ts: "2026-11-09T10:00:00Z".into(),
        target: subject.into(),
        kind: "land failed".into(),
        why: Shown::note("checks: Checks"),
        n: 1,
    };
    assert_eq!(
        Trouble::from(&p("ship")).queue_item.as_deref(),
        Some("ship")
    );
    assert_eq!(Trouble::from(&p("o/r#42")).queue_item, None);
    let mut no_ts = p("ship");
    no_ts.ts.clear();
    assert_eq!(Trouble::from(&no_ts).at, "-");
}

#[test]
fn drain_is_added_against_finished_over_six_hours() {
    let r = |a, d| Recent {
        added_6h: a,
        done_6h: d,
        ..Recent::default()
    };
    assert_eq!(drain(&r(41, 52)), "6h +41/-52 shrinking");
    assert_eq!(drain(&r(60, 10)), "6h +60/-10 growing");
    assert_eq!(drain(&r(5, 5)), "6h +5/-5 steady");
}

/// Each problem with the homes the pipeline names for its states and arrows: a `table` that is no
/// section of its layout tab, an action no action row is.
fn home_problems(reg: &serde_json::Value) -> Vec<String> {
    let mut bad = Vec::new();
    let mut steps = Vec::new();
    for k in ["states", "arrows"] {
        match reg[k].as_array() {
            Some(list) if !list.is_empty() => steps.extend(list),
            _ => bad.push(format!("{k} is no list of steps")),
        }
    }
    for step in steps {
        let id = step["id"].as_str().unwrap_or("?");
        let table = step["table"].as_str().unwrap_or_default();
        let found = table.split_once('/').is_some_and(|(tab, section)| {
            crate::layout::TABS
                .iter()
                .any(|t| t.id == tab && t.sections.contains(&section))
        });
        if !found {
            bad.push(format!("{id}: table {table:?} is no layout section"));
        }
        // The backlog is open agent board rows, so its actions are the Board's row verbs.
        let board = if id == "backlog" {
            crate::tasks::Row {
                wire: board_feed::Row {
                    state: "open".into(),
                    owner: Some("agent".into()),
                    id: Some("ar-1".into()),
                    ..Default::default()
                },
                ..Default::default()
            }
            .actions()
        } else {
            Vec::new()
        };
        for a in step["actions"].as_array().into_iter().flatten() {
            let a = a.as_str().unwrap_or_default();
            if crate::action_table::find(a).is_none() && !board.contains(&a) {
                bad.push(format!("{id}: action {a:?} is no action row"));
            }
        }
    }
    bad
}

fn registry_json() -> serde_json::Value {
    agent_core::stages::fixture_value()
}

#[test]
fn every_step_table_is_a_layout_section_and_every_action_an_action_row() {
    assert_eq!(home_problems(&registry_json()), Vec::<String>::new());
}

#[test]
fn a_planted_table_and_action_that_exist_nowhere_are_reported() {
    let mut reg = registry_json();
    reg["states"][0]["table"] = "flow/nowhere".into();
    reg["arrows"][2]["actions"] = serde_json::json!(["dispatch-reap", "vanished"]);
    // A Board row verb is no action on a queue item: it holds only on the backlog.
    reg["states"][2]["actions"] = serde_json::json!(["prio"]);
    assert_eq!(
        home_problems(&reg),
        vec![
            r#"inbox: table "flow/nowhere" is no layout section"#.to_string(),
            r#"queued: action "prio" is no action row"#.to_string(),
            r#"dispatch: action "vanished" is no action row"#.to_string(),
        ]
    );
    // A renamed list is reported, never read as no steps to check.
    let mut reg = registry_json();
    reg["moves"] = reg["arrows"].take();
    assert_eq!(home_problems(&reg), vec!["arrows is no list of steps"]);
}

/// A rail whose dispatch stage carries `gates`, and
/// the facts it draws on `key`'s link.
fn gate_facts(gates: Option<Vec<crate::pipeline::GateWait>>, key: &str) -> Vec<String> {
    let mut p = pipe(0.5);
    let d = p.stages.iter_mut().find(|s| s.stage == "dispatch").unwrap();
    d.gates = gates;
    let mut i = p.stages[0].clone();
    i.stage = "intake".into();
    p.stages.push(i);
    lines(&link_at(&build(Some(&queue()), Some(p), &stages()), key).facts)
}

/// The dispatch link says how long each gate's ended waits took; what is held now is the
/// pass's own count, so the snapshot's held column says nothing here.
#[test]
fn dispatch_says_how_long_each_gates_waits_took() {
    use crate::pipeline::GateWait;
    let gate = |gate: &str, held, oldest, ended, p50, p90| GateWait {
        gate: gate.into(),
        held,
        oldest_min: oldest,
        ended_24h: ended,
        wait_p50_min: p50,
        wait_p90_min: p90,
    };
    let facts = gate_facts(
        Some(vec![
            gate("judge", 2, Some(180.0), 0, None, None),
            gate("load", 1, Some(20.0), 3, Some(12.0), Some(65.0)),
            gate("hold", 0, None, 5, Some(30.0), Some(40.0)),
        ]),
        "dispatch",
    );
    assert_eq!(
        facts
            .iter()
            .filter(|f| f.starts_with("Held at gates") || f.starts_with("Gate waits"))
            .collect::<Vec<_>>(),
        ["Gate waits, 24h: hold 5 (p50 30m, p90 40m), load 3 (p50 12m, p90 1h05m)"]
    );
    // An unread log says so; NEGATIVE CONTROL: an empty gate list says nothing.
    let facts = gate_facts(None, "dispatch");
    assert!(
        facts
            .iter()
            .any(|f| f == "Gate waits: not read (the chain event log)"),
        "{facts:?}"
    );
    {
        let facts = gate_facts(Some(vec![]), "dispatch");
        assert!(
            !facts
                .iter()
                .any(|f| f.starts_with("Held at gates") || f.starts_with("Gate waits")),
            "{facts:?}"
        );
    }
}

/// With no daily cap, the intake link says nothing about a cap, read or not.
#[test]
fn intake_says_nothing_about_a_daily_cap() {
    let facts = gate_facts(None, "intake");
    assert!(
        !facts.iter().any(|f| f.to_lowercase().contains("cap")),
        "{facts:?}"
    );
}

/// The rail's count of each state but done is the row count of the list that state opens: the
/// task list under the stage's preset (`tasks::preset`).
/// Two agent board rows, a human one, one closed today and an item in each live queue state.
fn listed_tasks(today: &str) -> (Vec<crate::tasks::Row>, Vec<Item>) {
    use crate::tasks::{self, Feed, Row, Sources};
    let row = |id: &str, owner: &str, state: &str| Row {
        wire: board_feed::Row {
            project: Some("dotfiles".into()),
            owner: Some(owner.into()),
            state: state.into(),
            id: Some(id.into()),
            closed: (state == "done").then(|| today.to_string()),
            ..Default::default()
        },
        ..Row::default()
    };
    let feed = Feed {
        day: today.into(),
        rows: vec![
            row("ar-1", "agent", "open"),
            row("ar-2", "agent", "open"),
            row("ar-3", "human", "open"),
        ],
        done: vec![row("ar-4", "agent", "done")],
        ..Feed::default()
    };
    let item = |slug: &str, state| Item {
        slug: slug.into(),
        state,
        project: "dotfiles".into(),
        ..Item::default()
    };
    let items = [
        item("q", State::Queued),
        item("r", State::Running),
        item("v", State::Review),
    ];
    let rows = tasks::all(&Sources {
        feed: &feed,
        items: &items,
        inbox: &[],
        candidates: &[],
        done_since: 0,
    });
    (rows, items.to_vec())
}

#[test]
fn a_queue_rail_count_is_its_stage_lists_total_and_the_snapshot_states_one_figure() {
    use crate::table::View;
    use crate::tasks::{self, Row};
    let today = "2026-12-07";
    let (rows, items) = listed_tasks(today);
    let q = shipped(
        Queue {
            items,
            ..Queue::default()
        },
        0,
    );
    // The rail counts the queue's items alone; the list it opens also reads the feed.
    let rail = Rail::build(Some(&q), None, fed(), &stages(), 0);
    let listed = |s: &str| {
        let p = tasks::preset(s, today).unwrap();
        View::new::<Row>(&p, "", "", "").apply(&rows).len()
    };
    assert_eq!(listed("backlog"), 2, "the human's row is no agent board");
    assert!(!rail.nodes.is_empty());
    // Each queue node reads its list; done, inbox and backlog read their one figure.
    for n in (rail.nodes.iter()).filter(|n| !SOURCED.contains(&n.key.as_str())) {
        assert_eq!(n.count, Some(listed(&n.key).to_string()), "{}", n.key);
    }
    let shipped_today = q.done_today(0).unwrap().shipped.to_string();
    assert_eq!(shipped_today, "1", "the fixture ships one item");
    assert_eq!(node_at(&rail, "done").count, Some(shipped_today));
    // The control: with the queue unread, done and the queue states say they do not know, never 0.
    let unread = Rail::build(None, None, fed(), &stages(), 0);
    assert_eq!(node_at(&unread, "done").count, None);
    let failed = Queue {
        errors: vec![Shown::note(&format!("{LIST_FAILED}: down"))],
        ..Queue::default()
    };
    let failed = Rail::build(Some(&failed), None, fed(), &stages(), 0);
    for k in ["queued", "running", "review"] {
        assert_eq!(node_at(&failed, k).count, None, "{k}");
    }
}

/// Two live items on one board row are one task: the rail says 1 running, as agent-web's Flow
/// table for running lists, where the queue's own per-item count says 2. The bar's chain,
/// the hub and agent-web all count the same way.
#[test]
fn two_items_on_one_board_row_count_once_on_every_rail() {
    let item = |slug: &str| Item {
        slug: slug.into(),
        state: State::Running,
        project: "dotfiles".into(),
        row_id: Some("dotfiles:ar-1".into()),
        ..Item::default()
    };
    let q = Queue {
        items: vec![item("a"), item("b")],
        ..Queue::default()
    };
    assert_eq!(q.count(State::Running), 2, "the queue counts each item");
    let rail = Rail::build(Some(&q), None, fed(), &stages(), 0);
    assert_eq!(node_at(&rail, "running").count.as_deref(), Some("1"));
}
