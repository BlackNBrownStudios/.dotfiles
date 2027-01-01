//! Who files directly (the person, the intake runners) and who waits in the
//! outbox (every other automated writer, the human's own claude session included), and the keyed
//! outbox dedupe.

use super::*;
use agent_core::caller::{Caller, Kind};

/// A derived caller of `kind`, with a claude ancestor when `session` is set.
fn caller(kind: Kind, item: &str, session: &str, unit: &str) -> Caller {
    Caller {
        kind,
        item: item.into(),
        session: session.into(),
        claude: !session.is_empty(),
        headless: false,
        tool: String::new(),
        unit: unit.into(),
        origin: String::new(),
    }
}

/// The writer `Writer::from_env` builds for `c` with `AGENTCTL_NAME` set to `name`, and no
/// `--origin`.
fn derived(c: &Caller, name: Option<&str>) -> Writer {
    let (item, session, runner) = Writer::parts(c, name.map(str::to_string));
    Writer {
        ingest: Writer::ingest_unit(c),
        ..Writer::of(item, session, runner, None, &[], false)
    }
}

#[test]
fn every_runner_but_the_ingest_units_sends_its_row_to_the_outbox() {
    // The old direct filers, and any other runner: each named by its own unit or AGENTCTL_NAME.
    for name in [
        "fleet-bench",
        "ask-sweep",
        "hub-cases",
        "comms",
        "agent-ask",
        "docs-cleanup",
        "project-stage-check",
        "some-runner",
    ] {
        let unit = format!("agentctl@{name}.service");
        let w = derived(&caller(Kind::Machine, "", "", &unit), Some(name));
        assert!(w.inboxes() && !w.ingest, "{name}");
        assert_eq!(w.name.as_deref(), Some(name));
    }
    for name in ["inbox-triage", "inbox-plan"] {
        let unit = format!("agentctl@{name}.service");
        let w = derived(&caller(Kind::Machine, "", "", &unit), Some(name));
        assert!(w.ingest && !w.inboxes() && w.held_by_pause(), "{name}");
    }
}

#[test]
fn an_ingest_runner_is_its_unit_and_its_name_alone_is_no_ingest() {
    let triage = caller(Kind::Machine, "", "", "agentctl@inbox-triage.service");
    assert!(Writer::ingest_unit(&triage));
    assert!(!derived(&triage, None).checks_epic_system());
    assert!(derived(&triage, Some(TRIAGE)).checks_epic_system());
    // NEGATIVE CONTROL: the same name from another unit, a claude under the unit, a queue item, or
    // a session kind is no intake runner, so its row waits.
    let other = caller(Kind::Machine, "", "", "agentctl@fleet-bench.service");
    let named = derived(&other, Some(TRIAGE));
    assert!(!named.ingest && named.inboxes());
    assert_eq!(named.name.as_deref(), Some(TRIAGE));
    let mut headless = triage.clone();
    headless.claude = true;
    let mut item = triage.clone();
    item.item = "q1".into();
    let mut kind = triage.clone();
    kind.kind = Kind::Session;
    for c in [headless, item, kind] {
        assert!(!Writer::ingest_unit(&c), "{c:?}");
        assert!(derived(&c, Some(TRIAGE)).inboxes(), "{c:?}");
    }
}

#[test]
fn a_dispatched_or_headless_claude_with_no_item_is_a_runner_and_inboxes() {
    for kind in [
        Kind::Dispatch,
        Kind::Land,
        Kind::Machine,
        Kind::Unknown,
        Kind::Session,
    ] {
        let c = caller(kind, "", "s1", "");
        let (item, session, runner) = Writer::parts(&c, None);
        assert_eq!(
            (item, session.as_deref(), runner.as_deref()),
            (None, Some("s1"), Some(kind.as_str())),
            "{kind:?}"
        );
        let w = derived(&c, None);
        assert!(w.inboxes() && !w.held_to_grammar(), "{kind:?}");
    }
    // A queue item names the writer, not a runner; it inboxes too.
    let item = caller(Kind::Dispatch, "q1", "s1", "");
    assert_eq!(
        Writer::parts(&item, None),
        (Some("q1".into()), Some("s1".into()), None)
    );
    assert!(derived(&item, None).inboxes());
    // The human's claude, even on an item they started, takes the same path (ar-7422); only their
    // shell is a person, who files now.
    let own = derived(&caller(Kind::Human, "ar-1", "s1", ""), Some("fleet-bench"));
    assert!(own.inboxes() && !own.person);
    assert!(own.triage(Triage::Off).held_to_grammar());
    let person = derived(&caller(Kind::Human, "", "", ""), Some("fleet-bench"));
    assert!(person.person && !person.inboxes() && !person.held_by_pause());
}

#[test]
fn a_plan_phase_takes_one_path_from_any_session_and_passes_the_gate_by_its_origin() {
    let s = |v: &str| Some(v.to_string());
    let parent = ["bash".to_string(), "/x/agent-queue".to_string()];
    let plan =
        |item: Option<String>| Writer::of(item, s("c1"), None, Some(ORIGIN_PLAN), &parent, true);
    // The human's session and a queue item's file a phase the same way: the outbox while triage
    // reads it, and at once while it is off, past the gate and the pause by the `plan` origin
    // (`notes-gate-hand-tool`, `notes-continue`), so `agent-queue add --plan` never gets exit 6.
    for item in [None, s("q1")] {
        let w = plan(item.clone());
        assert!(w.inboxes() && !w.held_by_pause(), "{item:?}");
        let off = plan(item.clone()).triage(Triage::Off);
        assert!(
            off.self_files() && !off.gated() && !off.held_by_pause(),
            "{item:?}"
        );
        assert!(!off.held_to_grammar(), "{item:?}");
    }
    // A story row passes the same way; another script a session runs is that script's row, gated.
    let script = |name: &str| {
        let parent = ["bash".to_string(), format!("/x/{name}")];
        Writer::of(None, s("c1"), None, Some(name), &parent, false).triage(Triage::Off)
    };
    let story = script(crate::ingest::ORIGIN_STORY);
    assert!(story.self_files() && !story.gated() && !story.held_by_pause());
    // NEGATIVE CONTROL: the same session's other script is gated and paused.
    let other = script("research-pick");
    assert!(
        other.name.as_deref() == Some("research-pick") && other.gated() && other.held_by_pause()
    );
}

#[test]
fn the_agent_web_walks_story_row_files_at_once_and_any_other_story_row_waits_in_the_outbox() {
    // notes-admit-walk (ask HyR3Vo, ar-9999): the walk tags its item's row and drops it before it
    // ends, so that one story row skips the outbox while triage reads it.
    let v = vault("walk-story", "", "");
    let parent = ["bash".to_string(), "/x/agent-queue".to_string()];
    let add = |name: Option<&str>, item: &str, text: &str| {
        let w = Writer::of(None, Some("c1".into()), None, name, &parent, false);
        let mut details = brief();
        details.push(format!("item: {item}"));
        intake::file(
            &v.p,
            &v.log,
            "scratch",
            text,
            &details,
            None,
            None,
            Lane::Agent,
            &w,
            None,
        )
        .unwrap()
    };
    let board =
        || fs::read_to_string(v.root.join("projects/scratch/README.md")).unwrap_or_default();
    let story = Some(crate::ingest::ORIGIN_STORY);
    assert_eq!(
        add(
            story,
            "aw-walk-261216-1200",
            "test(views): the walk item #size/s"
        ),
        0
    );
    assert!(board().contains("the walk item"), "{}", board());
    assert!(crate::outbox::lines(&v.p).unwrap().is_empty());
    // NEGATIVE CONTROL: another item's story row, and a walk slug on a row with no story origin,
    // wait in the outbox as before.
    assert_eq!(
        add(story, "fix-thing", "test(views): another item #size/s"),
        EXIT_INBOXED
    );
    assert_eq!(
        add(
            None,
            "aw-walk-261216-1201",
            "test(views): not a story #size/s"
        ),
        EXIT_INBOXED
    );
    assert!(!board().contains("another item"), "{}", board());
    assert!(!board().contains("not a story"), "{}", board());
    assert_eq!(crate::outbox::lines(&v.p).unwrap().len(), 2);
}

#[test]
fn a_plan_phase_row_files_at_once_so_the_next_phase_can_wait_on_its_id() {
    // notes-admit-plan-phase (ar-10518, ask c2zLZo): add --plan gates each later phase's row on
    // the row before it, so a phase row skips the outbox while triage reads it.
    let v = vault("plan-phase", "", "");
    let parent = ["bash".to_string(), "/x/agent-queue".to_string()];
    let add = |name: Option<&str>, plan: bool, text: &str| {
        let w = Writer::of(None, Some("c1".into()), None, name, &parent, plan);
        intake::file(
            &v.p,
            &v.log,
            "scratch",
            text,
            &brief(),
            None,
            None,
            Lane::Agent,
            &w,
            None,
        )
        .unwrap()
    };
    let board =
        || fs::read_to_string(v.root.join("projects/scratch/README.md")).unwrap_or_default();
    assert_eq!(
        add(Some(ORIGIN_PLAN), true, "feat(ui): phase one #size/s"),
        0
    );
    assert!(board().contains("phase one"), "{}", board());
    assert!(crate::outbox::lines(&v.p).unwrap().is_empty());
    // NEGATIVE CONTROL: a plan origin no add --plan vouched for, and a story row, wait in the
    // outbox as before.
    assert_eq!(
        add(Some(ORIGIN_PLAN), false, "feat(ui): not vouched #size/s"),
        EXIT_INBOXED
    );
    assert_eq!(
        add(
            Some(crate::ingest::ORIGIN_STORY),
            false,
            "feat(ui): a story row #size/s"
        ),
        EXIT_INBOXED
    );
    assert!(!board().contains("not vouched"), "{}", board());
    assert_eq!(crate::outbox::lines(&v.p).unwrap().len(), 2);
}

#[test]
fn the_walk_makes_its_item_slug_from_walk_item() {
    // The walk's slug and WALK_ITEM change together: a walk item named another way would wait in
    // the outbox and the walk would refuse setup.
    let walk = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib/agent_web_walk.py");
    let src = std::fs::read_to_string(&walk).unwrap();
    let line = format!("slug = slug or \"{WALK_ITEM}\" + time.strftime(");
    assert!(
        src.contains(&line),
        "{} makes its slug without {WALK_ITEM}",
        walk.display()
    );
}

#[test]
fn a_watch_red_from_fleet_benchs_own_shell_waits_in_the_outbox_and_is_paused_like_any_row() {
    // The ingest bypass went in ar-8168: the red that says intake is stuck has no door of its own.
    let s = |v: &str| Some(v.to_string());
    for key in [
        "check(watch): intake-stuck tripped since",
        "check(watch): chain-chain_drift",
        "check(watch): fleet-liveness tripped since",
    ] {
        let red = Writer::of(None, None, s("fleet-bench"), None, &[], false).keyed(s(key));
        assert!(red.inboxes() && red.held_by_pause(), "{key}");
        assert!(red.added_why().is_none(), "{key}");
    }
}

#[test]
fn a_claude_with_no_session_id_under_a_runner_never_takes_the_runners_name() {
    let red = Some("check(watch): intake-stuck tripped since".to_string());
    let shell = caller(Kind::Machine, "", "", "agentctl@fleet-triage.service");
    let headless = Caller {
        claude: true,
        ..shell.clone()
    };
    let w = derived(&headless, Some("fleet-bench")).keyed(red.clone());
    assert_eq!(w.name.as_deref(), Some("agentctl@fleet-triage.service"));
    assert!(w.inboxes());
    // NEGATIVE CONTROL: the runner's own shell takes the runner's name.
    let w = derived(&shell, Some("fleet-bench")).keyed(red);
    assert_eq!(w.name.as_deref(), Some("fleet-bench"));
}

#[test]
fn a_keyed_proposal_is_written_once_and_not_again_while_triage_dropped_it() {
    let v = vault("keyed-outbox", "", "");
    let key = "check(watch): bench-stale tripped since";
    let add = |text: &str, key: Option<&str>| {
        let w = Writer::of(None, None, Some("fleet-bench".into()), None, &[], false)
            .keyed(key.map(str::to_string));
        intake::file(
            &v.p,
            &v.log,
            "scratch",
            text,
            &[],
            None,
            None,
            Lane::Agent,
            &w,
            None,
        )
        .unwrap()
    };
    let open = || crate::outbox::lines(&v.p).unwrap();
    assert_eq!(
        add(&format!("{key} 2026-11-29 #size/s"), Some(key)),
        EXIT_INBOXED
    );
    assert_eq!(open().len(), 1);
    // The next pass proposes the same key with a new day: no second line.
    assert_eq!(
        add(&format!("{key} 2026-11-30 #size/s"), Some(key)),
        EXIT_INBOXED
    );
    assert_eq!(open().len(), 1, "{:?}", open());
    // Triage drops the line; within DROPPED_DAYS that trip is not proposed again, tags aside.
    let raw = open()[0].raw.clone();
    crate::outbox::drop_line(&v.p, &v.log, &Pick::line(&raw, true).unwrap(), "noise").unwrap();
    assert_eq!(
        add(&format!("{key} 2026-11-29 #size/m"), Some(key)),
        EXIT_INBOXED
    );
    assert!(open().is_empty(), "{:?}", open());
    // NEGATIVE CONTROLS: another key, and an unkeyed line with other words, are new proposals.
    let other = "check(watch): ci-red tripped since";
    assert_eq!(
        add(&format!("{other} 2026-11-30 #size/s"), Some(other)),
        EXIT_INBOXED
    );
    assert_eq!(
        add("fix(bench): an unkeyed row #size/s", None),
        EXIT_INBOXED
    );
    assert_eq!(
        add("fix(bench): another unkeyed row #size/s", None),
        EXIT_INBOXED
    );
    assert_eq!(open().len(), 3, "{:?}", open());
}

/// ar-9640: triage turned away one playground-nightly trip's line, and the hold on its key kept
/// every later trip off the outbox for a week, so the red had no row and no red item. The next
/// trip names its own day after the key, so it is a new proposal.
#[test]
fn a_keys_next_trip_after_triage_dropped_its_last_is_proposed() {
    let v = vault("keyed-next-trip", "", "");
    let key = "check(watch): bench-stale tripped since";
    let add = |text: &str| {
        let w = Writer::of(None, None, Some("fleet-bench".into()), None, &[], false)
            .keyed(Some(key.into()));
        intake::file(
            &v.p,
            &v.log,
            "scratch",
            text,
            &[],
            None,
            None,
            Lane::Agent,
            &w,
            None,
        )
        .unwrap()
    };
    let open = || crate::outbox::lines(&v.p).unwrap();
    assert_eq!(add(&format!("{key} 2026-12-07 #size/s")), EXIT_INBOXED);
    let raw = open()[0].raw.clone();
    crate::outbox::drop_line(&v.p, &v.log, &Pick::line(&raw, true).unwrap(), "noise").unwrap();
    // NEGATIVE CONTROL: the dropped trip itself is still held, its detail reworded too.
    assert_eq!(add(&format!("{key} 2026-12-07 #high")), EXIT_INBOXED);
    assert_eq!(
        add(&format!("{key} 2026-12-07, expected: green #high")),
        EXIT_INBOXED
    );
    assert!(open().is_empty(), "{:?}", open());
    assert_eq!(add(&format!("{key} 2026-12-13 #size/s")), EXIT_INBOXED);
    assert_eq!(open().len(), 1, "{:?}", open());
    assert!(open()[0].text.contains("2026-12-13"), "{:?}", open());
}

/// ar-12242: fleet-triage sent every red to the outbox and the gate turned away the ones below high
/// there, about 996 lines a day and none filed. A `--board-only` add the intake gate refuses
/// is refused (exit 6) and writes nothing; one it takes still goes to the outbox.
#[test]
fn a_board_only_red_the_gate_refuses_writes_nothing() {
    let v = vault("board-only", "", "");
    let add = |text: &str, board_only: bool| {
        let w = Writer::of(None, None, Some("fleet-bench".into()), None, &[], false)
            .keyed(Some("check(watch): q tripped since".into()))
            .board_only(board_only);
        intake::file(
            &v.p,
            &v.log,
            "scratch",
            text,
            &[],
            None,
            None,
            Lane::Agent,
            &w,
            None,
        )
        .unwrap()
    };
    let open = || crate::outbox::lines(&v.p).unwrap();
    let low = "check(watch): q tripped since 2026-12-29 #size/s #normal #why/fault";
    assert_eq!(add(low, true), crate::gate::EXIT_GATED);
    assert!(open().is_empty(), "{:?}", open());
    // NEGATIVE CONTROL: the red the gate takes still goes to the outbox for inbox-triage
    let high = "check(watch): q tripped since 2026-12-29 #size/s #high #why/runtime-fault";
    assert_eq!(add(high, true), EXIT_INBOXED);
    assert_eq!(open().len(), 1, "{:?}", open());
    // NEGATIVE CONTROL: without the flag the refused red is still sent, as every other writer's is
    let v2 = vault("board-only-off", "", "");
    let w = Writer::of(None, None, Some("fleet-bench".into()), None, &[], false);
    let rc = intake::file(
        &v2.p,
        &v2.log,
        "scratch",
        low,
        &[],
        None,
        None,
        Lane::Agent,
        &w,
        None,
    )
    .unwrap();
    assert_eq!(rc, EXIT_INBOXED);
    assert_eq!(crate::outbox::lines(&v2.p).unwrap().len(), 1);
}

/// ar-9641: fleet-triage's check(red) and check(alert) titles had nothing after the key, so one
/// dropped line held every later red of that item or alert for DROPPED_DAYS. They now carry the
/// day the red began, as check(watch) does, in the shape triage.rs writes them.
#[test]
fn a_red_or_alert_back_after_triage_dropped_it_is_proposed() {
    let v = vault("keyed-red-again", "", "");
    let open = || crate::outbox::lines(&v.p).unwrap();
    let cases = [
        ("check(red): watch voice-puck is red", " #low"),
        (
            "check(alert): NodeDown hp-victus firing",
            ", alertmanager-fleet tripped since 2026-12-07, expected: - #high",
        ),
    ];
    for (key, rest) in cases {
        let add = |text: String| {
            let w = Writer::of(None, None, Some("fleet-bench".into()), None, &[], false)
                .keyed(Some(key.into()));
            intake::file(
                &v.p,
                &v.log,
                "scratch",
                &text,
                &[],
                None,
                None,
                Lane::Agent,
                &w,
                None,
            )
            .unwrap()
        };
        assert_eq!(add(format!("{key} since 2026-12-07{rest}")), EXIT_INBOXED);
        let raw = open()[0].raw.clone();
        crate::outbox::drop_line(&v.p, &v.log, &Pick::line(&raw, true).unwrap(), "noise").unwrap();
        // NEGATIVE CONTROL: the dropped red itself is still held.
        assert_eq!(add(format!("{key} since 2026-12-07{rest}")), EXIT_INBOXED);
        assert!(open().is_empty(), "{key}: {:?}", open());
        // the same key red again two days later, inside DROPPED_DAYS, is a row to file
        assert_eq!(add(format!("{key} since 2026-12-09{rest}")), EXIT_INBOXED);
        assert_eq!(open().len(), 1, "{key}: {:?}", open());
        assert!(open()[0].text.contains("2026-12-09"), "{:?}", open());
        let raw = open()[0].raw.clone();
        crate::outbox::drop_line(&v.p, &v.log, &Pick::line(&raw, true).unwrap(), "clear").unwrap();
    }
}

#[test]
fn a_key_dropped_more_than_a_week_ago_is_proposed_again() {
    let v = vault("keyed-old-drop", "", "");
    let key = "check(watch): bench-stale tripped since";
    let line = format!("#from/x {key} 2026-11-01");
    let mut old = crate::ingest::Event::new("dropped", "outbox", "", &line);
    old.ts = (chrono::Local::now() - chrono::Duration::days(DROPPED_DAYS + 1)).to_rfc3339();
    crate::ingest::record(&v.p, &old);
    assert!(!proposed_earlier(&v.p, "scratch", key, &line).unwrap());
    // NEGATIVE CONTROL: the same drop today holds the line.
    let mut new = old.clone();
    new.ts = chrono::Local::now().to_rfc3339();
    crate::ingest::record(&v.p, &new);
    assert!(proposed_earlier(&v.p, "scratch", key, &line).unwrap());
    // NEGATIVE CONTROL: a key the dropped one only starts with is another watch's.
    assert!(!proposed_earlier(&v.p, "scratch", "check(watch): bench", &line).unwrap());
    // ar-9640: the key's next trip is another line, which the drop does not hold.
    let next = format!("{key} 2026-11-03");
    assert!(!proposed_earlier(&v.p, "scratch", key, &next).unwrap());
}

/// A watch shelved at normal that escalates in the same trip still gets its row: the drop of a
/// line that was not critical holds no critical one (ar-10988).
#[test]
fn a_shelved_normal_row_does_not_hold_the_same_trip_at_high() {
    let v = vault("keyed-escalates", "", "");
    let key = "check(watch): bench-stale tripped since";
    let normal = format!("#from/x {key} 2026-12-08 #normal #why/fault");
    let high = format!("#from/x {key} 2026-12-08 #high #why/runtime-fault");
    let drop = |text: &str| {
        let e = crate::ingest::Event::new("dropped", "outbox", "", text);
        crate::ingest::record(&v.p, &e);
    };
    drop(&normal);
    assert!(proposed_earlier(&v.p, "scratch", key, &normal).unwrap());
    assert!(!proposed_earlier(&v.p, "scratch", key, &high).unwrap());
    // NEGATIVE CONTROL: a critical line triage turned away holds the next one.
    drop(&high);
    assert!(proposed_earlier(&v.p, "scratch", key, &high).unwrap());
}

/// A key with no incident marker after it (`fix(unit): u failed: <result>`, a `fix(logs)` key
/// that ends in `:`) holds whole after a drop: its payload varies pass to pass, and each new
/// wording must not be judged again for the window (ar-9640 review).
#[test]
fn a_dropped_key_with_a_varying_payload_holds_its_next_wording() {
    let v = vault("keyed-payload", "", "");
    let today = chrono::Local::now().to_rfc3339();
    for (key, dropped, next) in [
        (
            "fix(unit): u.service failed",
            "fix(unit): u.service failed: exit-code",
            "fix(unit): u.service failed: signal, oom",
        ),
        (
            "fix(logs): alpha error ab12:",
            "fix(logs): alpha error ab12: conn 10.0.0.5 refused",
            "fix(logs): alpha error ab12: conn 10.0.0.6 refused",
        ),
    ] {
        let mut e =
            crate::ingest::Event::new("dropped", "outbox", "", &format!("#from/x {dropped}"));
        e.ts = today.clone();
        crate::ingest::record(&v.p, &e);
        assert!(
            proposed_earlier(&v.p, "scratch", key, next).unwrap(),
            "{key}"
        );
    }
}

/// `id` on `scratch` closed as `how`: done with a PR, a dup of `sc-4`, or dropped with a reason.
fn close_row(v: &Vault, id: &str, how: &str) {
    let (name, pick) = ("scratch", Pick::Id(id.into()));
    let (proof, why, dup) = match how {
        "done" => (Some("pr:7"), None, None),
        "dup" => (None, None, Some("sc-4")),
        _ => (None, Some("fixed by hand"), None),
    };
    if how == "done" {
        done(
            &v.p,
            &v.log,
            name,
            &pick,
            proof,
            None,
            None,
            Lane::Human,
            None,
        )
        .unwrap();
    } else {
        drop(&v.p, &v.log, name, &pick, why, dup, Lane::Human, None).unwrap();
    }
}

/// ar-8910: a watch key's row reached the board and was closed dup or dropped (a done close, the
/// control, never held it); the key tripping again is a new proposal, not one triage turned
/// away, so it gets an outbox line.
#[test]
fn a_key_whose_board_row_closed_done_or_dup_is_proposed_again() {
    let keys = ["bench-done", "bench-dup", "bench-gone"]
        .map(|k| format!("check(watch): {k} tripped since"));
    let mut tasks = String::new();
    for (n, key) in keys.iter().enumerate() {
        tasks += &format!(
            "- [ ] fix(bench): {key} 2026-12-01 #size/s <!-- id:sc-{} -->\n",
            n + 1
        );
    }
    tasks += "- [ ] fix(bench): the row the dup folds into #size/s <!-- id:sc-4 -->\n";
    let v = vault("keyed-board-close", "", &tasks);
    for (n, how) in ["done", "dup", "drop"].iter().enumerate() {
        close_row(&v, &format!("sc-{}", n + 1), how);
    }
    for (n, key) in keys.iter().enumerate() {
        let filed = format!("{key} 2026-12-01");
        assert!(
            !proposed_earlier(&v.p, "scratch", key, &filed).unwrap(),
            "{key}"
        );
        let line = format!("{key} 2026-12-09 #size/s");
        let w = Writer::of(None, None, Some("fleet-bench".into()), None, &[], false)
            .keyed(Some(key.clone()));
        let code = intake::file(
            &v.p,
            &v.log,
            "scratch",
            &line,
            &[],
            None,
            None,
            Lane::Agent,
            &w,
            None,
        );
        assert_eq!(code.unwrap(), EXIT_INBOXED, "{key}");
        assert_eq!(crate::outbox::lines(&v.p).unwrap().len(), n + 1);
    }
    // NEGATIVE CONTROL: a line triage skipped from the project's Inbox, before it had a row, holds.
    let key = "check(watch): bench-skipped tripped since";
    let line = format!("{key} 2026-12-01");
    let mut skipped = crate::ingest::Event::new("dropped", "scratch", "", &line);
    skipped.why = Some("improvement: kept in scratch improvements.md".into());
    crate::ingest::record(&v.p, &skipped);
    assert!(proposed_earlier(&v.p, "scratch", key, &line).unwrap());
}

/// ar-8529: triage on another host drops the line, and only that host's record held the drop, so
/// this host proposed the key again. The drop reaches the synced intake ledger.
#[test]
fn a_key_another_hosts_triage_dropped_is_proposed_earlier_here() {
    let v = vault("keyed-other-host", "", "");
    let key = "check(watch): bench-stale tripped since";
    let line = format!("#from/x {key} 2026-12-08");
    let ledger = |host: &str, ev: &crate::ingest::Event| {
        let dir = v.p.intake_ledger.join(host);
        std::fs::create_dir_all(&dir).unwrap();
        let day = chrono::Local::now().date_naive();
        let mut text = serde_json::to_string(ev).unwrap();
        text.push('\n');
        std::fs::write(dir.join(format!("{day}.jsonl")), text).unwrap();
    };
    let dropped = |text: &str| crate::ingest::Event::new("dropped", "outbox", "", text);
    // NEGATIVE CONTROL: this host's record alone holds nothing (the bug).
    assert!(!proposed_earlier(&v.p, "scratch", key, &line).unwrap());
    // A drop older than the window, a page edit's, another key's and a line this host's own
    // record never held are no hold.
    let mut old = dropped(&line);
    old.ts = (chrono::Local::now() - chrono::Duration::days(DROPPED_DAYS + 1)).to_rfc3339();
    ledger("old-host", &old);
    let mut edited = dropped(&line);
    edited.why = Some(crate::outbox::PUT_WHY.into());
    ledger("edit-host", &edited);
    ledger(
        "key-host",
        &dropped("#from/x check(watch): bench-stale-extra tripped since"),
    );
    assert!(!proposed_earlier(&v.p, "scratch", key, &line).unwrap());
    ledger("triage-host", &dropped(&line));
    assert!(proposed_earlier(&v.p, "scratch", key, &line).unwrap());
    // ar-9640: the drop holds that trip's line only, not the key's next trip.
    let next = format!("{key} 2026-12-13");
    assert!(!proposed_earlier(&v.p, "scratch", key, &next).unwrap());
    // NEGATIVE CONTROL: a key the dropped one only starts with is another watch's.
    assert!(!proposed_earlier(&v.p, "scratch", "check(watch): bench", &line).unwrap());
    // A line another host's sweep left in a project's Inbox holds the key too.
    let v = vault("keyed-other-host-inboxed", "", "");
    let mut moved = crate::ingest::Event::new("moved", "outbox", "scratch", &line);
    moved.why = Some(crate::outbox::INBOXED_WHY.into());
    let dir = v.p.intake_ledger.join("sweep-host");
    std::fs::create_dir_all(&dir).unwrap();
    let day = chrono::Local::now().date_naive();
    let text = serde_json::to_string(&moved).unwrap() + "\n";
    std::fs::write(dir.join(format!("{day}.jsonl")), text).unwrap();
    assert!(proposed_earlier(&v.p, "scratch", key, &line).unwrap());
}

/// A page edit's `dropped` is no triage verdict, so it does not hold a key; a line a sweep left
/// waiting in the project's Inbox (`moved`) does, as its old `dropped` did.
#[test]
fn a_page_edit_holds_no_key_and_an_inboxed_line_does() {
    let v = vault("keyed-put-inboxed", "", "");
    let key = "check(watch): bench-stale tripped since";
    let line = format!("#from/x {key} 2026-12-01");
    let mut edited = crate::ingest::Event::new("dropped", "outbox", "", &line);
    edited.why = Some(crate::outbox::PUT_WHY.into());
    crate::ingest::record(&v.p, &edited);
    assert!(!proposed_earlier(&v.p, "scratch", key, &line).unwrap());
    let mut moved = crate::ingest::Event::new("moved", "outbox", "scratch", &line);
    moved.why = Some(crate::outbox::INBOXED_WHY.into());
    crate::ingest::record(&v.p, &moved);
    assert!(proposed_earlier(&v.p, "scratch", key, &line).unwrap());
    // NEGATIVE CONTROL: a triage move of the line (`#p: tag`) is not a turn-away.
    let v = vault("keyed-put-moved", "", "");
    let mut plain = moved.clone();
    plain.why = Some("#p: tag".into());
    crate::ingest::record(&v.p, &plain);
    assert!(!proposed_earlier(&v.p, "scratch", key, &line).unwrap());
}

#[test]
fn a_key_ends_at_punctuation_as_at_a_space_but_not_inside_a_longer_name() {
    let key = "check(watch): x";
    for text in [
        "check(watch): x",
        "check(watch): x: cause",
        "a check(watch): x, b",
    ] {
        assert!(names_key(text, key), "{text}");
    }
    // NEGATIVE CONTROLS: a longer watch name, and the key inside a word.
    for text in [
        "check(watch): x-extra",
        "check(watch): x_y",
        "check(watch): xy",
        "acheck(watch): x",
    ] {
        assert!(!names_key(text, key), "{text}");
    }
}

#[test]
fn no_writer_can_forge_the_origin_plan_or_want_tag() {
    // A vouched plan phase files at once while notes-admit-plan-phase is on
    // (a_plan_phase_row_files_at_once_so_the_next_phase_can_wait_on_its_id); with it off its
    // outbox line carries the origin, which triage files below.
    let v = vault("origin-carry", "", "");
    let s = |x: &str| Some(x.to_string());
    let add = |w: &Writer, text: &str, lane| {
        intake::file(
            &v.p,
            &v.log,
            "scratch",
            text,
            &[],
            None,
            None,
            lane,
            w,
            None,
        )
    };
    // NEGATIVE CONTROL: no caller claims the origin by writing the tag itself: not a runner, nor
    // a queue session's untyped words on the human lane (they go to the sheet's own inbox).
    let runner = Writer::of(None, None, Some("fleet-bench".into()), None, &[], false);
    let session = Writer::of(s("q1"), s("c1"), None, None, &[], false);
    for (w, text, lane) in [
        (
            &runner,
            "fix(bench): forged #origin/plan #size/s",
            Lane::Agent,
        ),
        (
            &session,
            "a forged line #agent #from/q1 #origin/plan",
            Lane::Human,
        ),
        (&session, "story #origin/agent-queue", Lane::Human),
    ] {
        assert!(add(w, text, lane).is_err(), "{text}");
    }
    assert!(crate::outbox::lines(&v.p).unwrap().is_empty());
    assert!(!v.read().contains("#origin/"), "{}", v.read());
    assert!(crate::outbox::add(&v.p, &v.log, "#p:scratch a forged #origin/plan line").is_err());
    // Nor the person's want: triage files a line carrying #want/<channel> as their ask (ar-12979),
    // so only `--want` writes the tag.
    assert!(add(
        &session,
        "fix(bench): forged #want/human #size/s",
        Lane::Agent
    )
    .is_err());
    assert!(crate::outbox::add(&v.p, &v.log, "#p:scratch a forged #want/human line").is_err());
    assert!(crate::outbox::lines(&v.p).unwrap().is_empty());
}

#[test]
fn triage_files_a_carried_origin_plan_line_with_the_origin_on_its_event_never_on_the_row() {
    let v = vault(
        "origin-filed",
        "- feat(x): P2 the switch #origin/plan\n- fix(bench): plain\n",
        "",
    );
    for (pick, row) in [
        ("P2 the switch", "feat(x): P2 the switch #origin/plan"),
        ("plain", "fix(bench): plain"),
    ] {
        let pick = Pick::new(pick, false).unwrap();
        assert_eq!(
            file(&v.p, &v.log, "scratch", &pick, &rows(&[row])).unwrap(),
            0
        );
    }
    assert!(!v.read().contains("#origin/"), "{}", v.read());
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let origins: Vec<Option<String>> = crate::ingest::on_day(&v.p, &today)
        .into_iter()
        .filter(|e| e.action == "filed")
        .map(|e| e.origin)
        .collect();
    assert_eq!(origins, [Some(ORIGIN_PLAN.to_string()), None]);
}

/// ar-11141: the reason's priority was asked for, not filled in, so the filing exited 1 and the
/// line stayed in the Inbox.
#[test]
fn a_line_with_a_reason_and_no_priority_is_filed_and_leaves_the_inbox() {
    let line = "fix(telemetry): the approved items are logged #why/fault";
    // As written, and as the rows a model wrote with `--as`.
    let as_row = "fix(telemetry): log the approved items #why/fault";
    for (tag, texts) in [("why-as-is", &[][..]), ("why-as-row", &[as_row][..])] {
        let v = vault(tag, &format!("- {line}\n"), "");
        let pick = Pick::new("approved items", false).unwrap();
        assert_eq!(
            file(&v.p, &v.log, "scratch", &pick, &rows(texts)).unwrap(),
            0,
            "{tag}"
        );
        let sheet = v.read();
        let (inbox, tasks) = sheet.split_once("## Tasks").unwrap();
        assert!(!inbox.contains("approved items"), "{sheet}");
        let row = tasks.lines().find(|l| l.starts_with("- [ ]")).unwrap();
        assert!(
            row.contains("#why/fault") && row.contains("#normal"),
            "{sheet}"
        );
    }
}

/// A session's row waits in the outbox as words, so the reason's priority goes on that line too.
#[test]
fn an_outbox_line_with_a_reason_and_no_priority_takes_the_reasons() {
    let v = vault("why-outbox", "", "");
    let parent = ["bash".to_string(), "/x/agent-queue".to_string()];
    let w = Writer::of(None, Some("c1".into()), None, None, &parent, false);
    let rc = intake::file(
        &v.p,
        &v.log,
        "scratch",
        "fix(telemetry): the approved items are logged #why/fault",
        &brief(),
        None,
        None,
        Lane::Agent,
        &w,
        None,
    );
    assert_eq!(rc.unwrap(), EXIT_INBOXED);
    let lines = crate::outbox::lines(&v.p).unwrap();
    assert!(lines[0].raw.contains("#why/fault #normal"), "{lines:?}");
}

/// A plans store holding `plan` (named `<slug>.md`, with `epic: new <title>`) and an approved-plan
/// ledger line for it in `session`. Returns the ledger path.
fn approved_plan(tag: &str, slug: &str, title: &str, session: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("notes-approved-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let plan = root.join(format!("{slug}.md"));
    fs::write(
        &plan,
        format!("# a plan\n\nepic: new {title}\n\n## Phases\n- [ ] one\n"),
    )
    .unwrap();
    let ledger = root.join(APPROVED_LEDGER);
    let line =
        serde_json::json!({"epoch": 1, "plan": plan, "project": "scratch", "session": session});
    fs::write(&ledger, format!("{line}\n")).unwrap();
    (root, ledger)
}

#[test]
fn an_epic_of_a_plan_the_human_approved_in_this_session_is_approved_and_nothing_else_is() {
    let title = "epic(ui): a pause menu the player can open";
    let (root, ledger) = approved_plan("in", "pause-stuck", title, "s1");
    let epic = format!("{title} #plan/pause-stuck");
    assert!(approved_in(&ledger, "s1", &epic));
    // The tag may sit anywhere, and spacing is not the plan's words.
    assert!(approved_in(
        &ledger,
        "s1",
        &format!("#plan/pause-stuck  {title}")
    ));
    // NEGATIVE CONTROLS: another session's approval, other words than the plan's epic: new line,
    // another plan's tag, no tag, a row that is no epic, and no ledger.
    assert!(!approved_in(&ledger, "s2", &epic));
    assert!(!approved_in(
        &ledger,
        "s1",
        "epic(ui): a lobby #plan/pause-stuck"
    ));
    assert!(!approved_in(&ledger, "s1", &format!("{title} #plan/other")));
    assert!(!approved_in(&ledger, "s1", title));
    assert!(!approved_in(
        &ledger,
        "s1",
        "fix(ui): a pause menu the player can open #plan/pause-stuck"
    ));
    assert!(!approved_in(&root.join("none.jsonl"), "s1", &epic));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn only_a_session_the_human_opened_is_attended() {
    // A session with no queue item and no runner is the human's own; a queue item's session, a
    // runner's claude and a headless claude are not, so their epics wait in the outbox.
    let own = derived(&caller(Kind::Human, "", "s1", ""), None);
    assert_eq!(own.attended.as_deref(), Some("s1"));
    assert!(own.inboxes() && !own.approved_plan_epic("fix(ui): no epic #plan/x"));
    let item = derived(&caller(Kind::Session, "fix-x", "s1", ""), None);
    assert_eq!(item.attended, None);
    assert!(!item.approved_plan_epic("epic(ui): anything #plan/x"));
    let runner = derived(&caller(Kind::Machine, "", "s1", "agentctl@x.service"), None);
    assert_eq!(runner.attended, None);
    let person = derived(&caller(Kind::Human, "", "", ""), None);
    assert_eq!(person.attended, None);
}

#[test]
fn an_approved_plans_epic_skips_the_outbox_under_the_checks_a_sessions_own_epic_meets() {
    // notes-plan-approved-epic: the human's approval is their go-ahead, so the epic skips the
    // outbox, and still meets, before anything is written, the system and standing-epic checks a
    // session's own epic meets with triage off. (No test project has a project-map code, so
    // filing any epic ends at new_rows' id refusal; the checks before it are what is proved.)
    let title = "epic(ui): a pause menu the player can open";
    let (root, ledger) = approved_plan("intake", "pause-x", title, "s1");
    let (root2, ledger2) = approved_plan("standing", "std-x", "epic(ui): ui to standard", "s1");
    let v = vault("approved-epic", "", "");
    let session = || Writer::of(None, Some("s1".into()), None, None, &[], false);
    let with = |l: &PathBuf| Writer {
        approvals: Some(l.clone()),
        ..session()
    };
    let add = |w: &Writer, text: &str, systems: Option<&str>| {
        intake::file(
            &v.p,
            &v.log,
            "scratch",
            text,
            &[],
            None,
            None,
            Lane::Human,
            w,
            systems,
        )
        .map_err(|e| e.to_string())
    };
    let epic = format!("{title} #plan/pause-x");
    let e = add(&with(&ledger), &epic, Some("/nonexistent/systems")).expect_err("refused");
    assert!(e.contains("names one of scratch's systems"), "{e}");
    let e = add(
        &with(&ledger2),
        "epic(ui): ui to standard #plan/std-x",
        None,
    )
    .expect_err("refused");
    assert!(e.contains("standing epic"), "{e}");
    assert!(!with(&ledger).inboxes_row(&epic, &[]));
    assert!(crate::outbox::lines(&v.p).unwrap().is_empty());
    // NEGATIVE CONTROL: the same session with no ledger sends the epic to the outbox and never
    // reaches the system check (its add stops at the id refusal instead).
    assert!(session().inboxes_row(&epic, &[]));
    let e = add(&session(), &epic, Some("/nonexistent/systems")).expect_err("no code");
    assert!(e.contains("no `code`"), "{e}");
    for r in [root, root2, v.root.0.clone()] {
        let _ = fs::remove_dir_all(r);
    }
}

/// ar-13071: a session's `ptask add` (and an outbox line, the same writer kind) of a human-lane row
/// that is a choice or no keyed act is refused at the add, so nothing waits in the outbox or lands
/// on the sheet; the intake runner relaying the person's words keeps its non-choice rows.
#[test]
fn a_sessions_human_row_that_is_no_act_reaches_neither_the_outbox_nor_the_sheet() {
    let v = vault("human-door", "", "");
    let add = |w: &Writer, text: &str| {
        intake::file(
            &v.p,
            &v.log,
            "scratch",
            text,
            &[],
            None,
            None,
            Lane::Human,
            w,
            None,
        )
    };
    let before = v.read();
    for w in [
        Writer::outbox_line(None, Some("ar-1")),
        Writer::of(None, Some("c1".into()), None, None, &[], false),
    ] {
        for text in [
            "decide(ui): rename the chip #size/s",
            "fix(ui): the chip #high",
        ] {
            assert!(add(&w, text).is_err(), "{text}");
        }
    }
    assert!(crate::outbox::lines(&v.p).unwrap().is_empty());
    assert_eq!(v.read(), before);
    // NEGATIVE CONTROL: the person's own row files.
    assert_eq!(add(&Writer::human(), "fix(ui): the chip #high").unwrap(), 0);
}

/// ar-12979: `agent-queue add --want human` rode the want onto its outbox line as `#want/human`,
/// triage filed the line with no `--want`, and the gate sent the person's ask to improvements.md.
/// A session line carrying a human want files on a gated board as that want, `#requested`, and no
/// row or `was:` line keeps the tag.
#[test]
fn a_session_line_carrying_a_human_want_files_past_the_gate_as_that_want() {
    let v = vault(
        "carried-want",
        "- #agent #from/ab12cd34 #want/human fix(ui): the lobby timer skips a second\n\
         - #agent #from/ab12cd34 #want/outbox fix(ui): the pause menu ignores a gamepad\n\
         - #agent #from/ab12cd34 fix(ui): the shop list scrolls past its end\n",
        "",
    );
    let file_as = |pick: &str, row: &str| {
        let pick = Pick::new(pick, false).unwrap();
        file(&v.p, &v.log, "scratch", &pick, &briefed_rows(&[row])).unwrap()
    };
    let lobby = "fix(ui): the lobby timer skips a second #normal #why/fault #size/s";
    assert_eq!(file_as("lobby timer", lobby), 0);
    let sheet = v.read();
    let row = sheet
        .lines()
        .find(|l| l.contains("lobby timer skips"))
        .unwrap();
    assert!(row.contains("#requested"), "{sheet}");
    let filed: Vec<&str> = sheet
        .lines()
        .filter(|l| l.contains("lobby timer skips"))
        .collect();
    assert!(
        filed.iter().any(|l| l.trim_start().starts_with("was:")),
        "{sheet}"
    );
    assert!(filed.iter().all(|l| !l.contains("#want/")), "{sheet}");
    // NEGATIVE CONTROLS: a machine channel is no ask, and no want is no ask: both are gated.
    for (pick, row) in [
        (
            "pause menu",
            "fix(ui): the pause menu ignores a gamepad #normal #why/fault #size/s",
        ),
        (
            "shop list",
            "fix(ui): the shop list scrolls past its end #normal #why/fault #size/s",
        ),
    ] {
        assert_eq!(file_as(pick, row), crate::gate::EXIT_GATED, "{pick}");
    }
}
