use super::*;
use crate::session_table::{SessionRow, Source};

mod bar;
mod board;
mod ci_unread;
mod flow_trader;
mod need_you;
mod providers;

impl Card {
    /// Each part as (label, value), as a person reads them.
    fn counts(&self) -> Vec<(&str, &str)> {
        (self.parts.iter())
            .map(|p| (p.label.full(), p.value.full()))
            .collect()
    }

    /// The value of the part labelled `label`, if the card has one.
    fn value(&self, label: &str) -> Option<&str> {
        (self.parts.iter())
            .find(|p| p.label == label)
            .map(|p| p.value.full())
    }
}

/// The Queue card's Flow rows: its last list.
fn flow(c: &Card) -> &[First] {
    let l = c.lists.last().expect("the Queue card's lists");
    assert_eq!(l.head, "Flow");
    &l.rows
}

/// The Sessions card over `rows`, a Home listing every NEEDS row giving it its waits.
fn by_needs(rows: &[SessionRow]) -> Card {
    let waits = (rows.iter())
        .filter(|r| r.bucket == "NEEDS")
        .map(|r| r.target.as_str())
        .collect();
    sessions(rows, Ok(&waits))
}

fn live(bucket: &str, task: &str) -> SessionRow {
    SessionRow {
        bucket: bucket.into(),
        task: crate::display::Shown::name(task),
        project: "p".into(),
        target: format!("hub/{task}:1"),
        source: Source::Live,
        ..Default::default()
    }
}

#[test]
fn sessions_count_live_buckets_and_look_first_at_need_you_then_stalled() {
    let rows = vec![
        live("WORKING", "a"),
        live("STALLED", "b"),
        live("NEEDS", "c"),
        // An ended row is not live, so it counts only as done.
        SessionRow {
            bucket: "DONE".into(),
            source: Source::Outcome,
            done: true,
            ..Default::default()
        },
    ];
    let c = by_needs(&rows);
    assert_eq!(c.big, "3");
    assert_eq!(c.level, Level::Red);
    assert_eq!(
        c.bar,
        vec![
            Seg {
                level: Level::Ok,
                n: 1
            },
            Seg {
                level: Level::Warn,
                n: 1
            },
            Seg {
                level: Level::Red,
                n: 1
            }
        ]
    );
    assert_eq!(
        c.lists[0]
            .rows
            .iter()
            .map(|f| f.text.full())
            .collect::<Vec<_>>(),
        ["c", "b"]
    );
    assert_eq!(
        c.lists[0].rows[0].link.as_ref().unwrap().href(),
        "#sessions/sessions/hub%2Fc%3A1"
    );
    assert!(c.parts.iter().all(|p| p.label != "Ended today"));
    assert_eq!(c.link.href(), "#sessions");
}

#[test]
fn ready_to_close_counts_live_finished_rows_and_the_fleets_own_sit_outside() {
    let done = SessionRow {
        done: true,
        ..live("LANDED", "d")
    };
    let rows = vec![
        live("WORKING", "a"),
        done.clone(),
        SessionRow {
            machine: true,
            ..done
        },
        // an ended row is the Done today card's, not a session to close
        SessionRow {
            source: Source::Queue,
            done: true,
            ..live("DONE", "q")
        },
    ];
    let c = by_needs(&rows);
    assert_eq!(c.value("Ready to close"), Some("1"));
    assert_eq!(c.big, "2");
    assert_eq!(
        crate::widget_doc::figures(&[c]).get("sessions_ready_to_close"),
        Some(&1)
    );
}

#[test]
fn the_sessions_parts_sum_to_the_big_number_chat_and_unnamed_buckets_included_parked_left_out() {
    let rows = vec![
        live("WORKING", "a"),
        live("WORKING", "b"),
        live("NEEDS", "c"),
        live("STALLED", "d"),
        SessionRow {
            done: true,
            ..live("DONE", "e")
        },
        live("CHAT", "f"),
        live("CHAT", "g"),
        live("PARKED", "h"),
        live("", "i"),
    ];
    let c = by_needs(&rows);
    let figs = crate::widget_doc::figures(std::slice::from_ref(&c));
    let parts: i64 = c
        .parts
        .iter()
        .map(|p| p.value.full().parse::<i64>().unwrap())
        .sum();
    // the parked row is not at work, so it is in no part and not in the total
    assert_eq!(c.big, "8");
    assert_eq!(parts, 8, "every live session is in exactly one part");
    assert_eq!(figs.get("sessions_chat"), Some(&2));
    assert_eq!(figs.get("sessions_other"), Some(&1));
    assert_eq!(figs.get("sessions_working"), Some(&2));
}

#[test]
fn a_live_landed_session_counts_as_done_not_working() {
    let vocab = crate::vocab::Vocab::from_state(&serde_json::json!({"vocab": {
            "buckets": ["NEEDS", "LANDED", "WORKING"], "finished": ["DONE", "LANDED"]}}));
    let state = [
        serde_json::json!({"target": "hub/a:1", "bucket": "WORKING", "session_id": "a"}),
        serde_json::json!({"target": "hub/b:1", "bucket": "LANDED", "session_id": "b"}),
    ];
    let rows = crate::session_table::rows(&state, &vocab, &Default::default(), &[]);
    let c = by_needs(&rows);
    // What ended today is the Done today card's, so the card has no such part.
    assert_eq!(c.big, "2");
    assert!(c.parts.iter().all(|p| p.label != "Ended today"));
    assert_eq!(
        c.bar[0],
        Seg {
            level: Level::Ok,
            n: 1
        }
    );
}

#[test]
fn the_grid_is_a_card_per_tab_reading_until_answered_and_no_data_on_error() {
    let q = crate::queue::Queue::default();
    let g = grid(&Reads {
        queue: Some(Ok(&q)),
        costs: Some(Err("prometheus: timeout")),
        ..Default::default()
    });
    let at = |tab: &str| g.iter().find(|c| c.tab == tab).unwrap();
    // Done answers once the queue is read: the shipped count is its headline, and with no day-log
    // record the PRs merged are a dash, never 0.
    assert_eq!((at("done").tab, at("done").big.full()), ("done", "0"));
    assert_eq!(at("done").level, Level::Warn);
    assert_eq!(
        at("done").parts.first().map(|p| p.value.full()),
        Some(crate::reading::NOT_READ)
    );
    assert_eq!((g[0].big.full(), g[0].unit.as_str()), ("-", "reading"));
    assert_eq!(g[0].level, Level::Nodata);
    assert_eq!(
        (
            at("costs").tab,
            at("costs").big.full(),
            at("costs").error.as_ref().map(Shown::full)
        ),
        ("costs", "NO DATA", Some("prometheus: timeout"))
    );
    // Every card opens its tab: Done the Queue, Health the Infra tab.
    assert!(g
        .iter()
        .all(|c| c.link.href() == format!("#{}", opens(c.tab))));
    assert_eq!(
        (at("done").link.href(), at("health").link.href()),
        ("#flow".to_string(), "#infra".to_string())
    );
}

#[test]
fn queue_names_the_bottleneck_step_and_never_counts_who_waits_on_you() {
    use crate::flow::tests::{pipe, queue as q};
    // The list was not read: the big number is the running count, with no Held or On deck part.
    let mut unread = q();
    unread.errors.push(Shown::note("agent-queue list: exit 1"));
    let c = queue(&unread, Some(&Ok(Some(pipe(2.25)))), 0);
    assert_eq!((c.big.full(), c.unit.as_str()), ("1", "running"));
    assert!(c
        .parts
        .iter()
        .all(|p| p.label != "Held" && p.label != "On deck"));
    // Of the three queued items one has no hold: that is on deck, the rest is Held, and a held
    // item is no segment of the bar.
    let held = q();
    let c = queue(&held, Some(&Ok(Some(pipe(2.25)))), 0);
    assert_eq!((c.big.full(), c.unit.as_str()), ("1", "running"));
    let parts: Vec<_> = c
        .parts
        .iter()
        .map(|p| (p.label.full(), p.value.full()))
        .take(2)
        .collect();
    // Running and On a PR are the Home head's counts, so the card does not say them twice.
    assert_eq!(parts, [("On deck", "1"), ("Held", "2")]);
    let bar: Vec<_> = c.bar.iter().map(|s| (s.level, s.n)).collect();
    // An item an ask holds is Needs you's fact (the ask), so it is no red segment here: one reader.
    assert_eq!(bar, [(Level::Ok, 3)]);
    // With no verdict read the bottleneck is the only row, after where the flow lines go.
    assert_eq!(c.lists.last().unwrap().head, "Flow");
    assert_eq!(
        (flow(&c)[0].text.full(), flow(&c)[0].sub.full()),
        ("Bottleneck: running, age p90 9h00m (225% of 4h00m).", "")
    );
    // A snapshot that could not be read is said on the card, never as no bottleneck.
    let c = queue(&held, Some(&Err("state.json: bad json".into())), 0);
    assert!(flow(&c).is_empty());
    assert_eq!(
        c.error.as_ref().map(Shown::full),
        Some("pipeline: state.json: bad json")
    );
    // No snapshot read: no rows, and the item held on an ask (q() has one) is no segment or
    // row of this card, since Needs you counts its ask.
    let c = queue(&q(), None, 0);
    assert_eq!(c.error, None);
    assert!(flow(&c).is_empty());
    assert_eq!(c.level, Level::Ok);
    assert!(c.bar.iter().all(|s| s.level != Level::Red));
    // Only an item held on an ask: the card is read, never no data.
    let mut only = q();
    only.items
        .retain(|i| i.waits_on() == Some(crate::queue::Wait::Ask));
    assert!(!only.items.is_empty());
    assert_eq!(queue(&only, None, 0).level, Level::Ok);
}

#[test]
fn queue_lists_the_running_the_parked_and_the_next_with_an_empty_state_for_each() {
    use crate::flow::tests::queue as q;
    use crate::queue::State;
    let mut full = q();
    for i in &mut full.items {
        i.project = "dotfiles".into();
        i.title = crate::display::Shown::name(&format!("work {}", i.slug));
        i.priority = "high".into();
    }
    full.items[0].started = Some("1970-01-01T00:00:00Z".into());
    full.items[4].pr = Some("owner/repo#7".into());
    let c = queue(&full, None, 3600);
    let heads: Vec<_> = c.lists.iter().map(|l| l.head.full()).collect();
    assert_eq!(
        heads,
        [
            "Running",
            "On a PR",
            "Up next: 1 ready, 0 urgent, 1 high",
            "Flow"
        ]
    );
    let list = |n: usize| -> Vec<(&str, &str)> {
        c.lists[n]
            .rows
            .iter()
            .map(|r| (r.text.full(), r.sub.full()))
            .collect()
    };
    assert_eq!((c.big.full(), c.unit.as_str()), ("1", "running"));
    assert_eq!(list(0), [("work a", "dotfiles - 1h00m")]);
    assert_eq!(list(1), [("work e", "repo#7")]);
    assert_eq!(
        list(2).iter().map(|r| r.0).collect::<Vec<_>>(),
        ["work b"],
        "a held item is not up next"
    );
    assert!(list(2)[0].1.starts_with("high - dotfiles - "));
    // Nothing running or parked: Running reads 0 and each list says so, never goes missing.
    full.items
        .retain(|i| i.state != State::Running && i.state != State::Review);
    let c = queue(&full, None, 3600);
    assert_eq!(c.big, "0");
    assert_eq!(c.lists[0].rows[0].text, "Nothing running");
    assert_eq!(c.lists[1].rows[0].text, "Nothing on a PR");
    // Long lists show SHOWN_FIRST rows each.
    let mut many = q();
    for n in 0..6 {
        let mut i = many.items[0].clone();
        i.slug = format!("r{n}");
        many.items.push(i);
    }
    assert_eq!(queue(&many, None, 0).lists[0].rows.len(), SHOWN_FIRST);
}

fn mqtt(topic: &str, name: &str, v: f64) -> crate::prom::Series {
    crate::prom::Series {
        labels: [
            ("__name__".to_string(), format!("mqtt_{name}")),
            ("topic".to_string(), format!("agents_h1_main_{topic}")),
        ]
        .into(),
        value: Some(v),
        points: vec![],
    }
}

/// A queue whose dispatch hold starved it: the worst tone is red, with exceptions to draw.
fn held_queue() -> crate::queue::Queue {
    let mut held = crate::flow::tests::queue();
    held.verdict = Some(crate::queue_verdict::Verdict::from_series(
        &[
            mqtt("summary_dispatch", "runnable", 2.0),
            mqtt("summary_dispatch", "last_pass_epoch", 990.0),
            mqtt("summary_dispatch", "held_s", 600.0),
            mqtt("summary_dispatch", "room_held_machine", 1.0),
            mqtt("summary_dispatch", "room_load", 11.0),
            mqtt("summary_dispatch", "room_load_at_hold", 30.0),
            mqtt("summary_dispatch", "room_load_cap", 25.0),
            mqtt("summary_dispatch", "room_units_max", 40.0),
            mqtt("summary_dispatch", "room_live_runs", 20.0),
            mqtt("summary_shepherd", "unhandled", 1.0),
            mqtt("watch_queue_starved", "tripped", 1.0),
        ],
        1000,
    ));
    held
}

#[test]
fn the_card_wears_the_verdict_worst_and_its_flow_rows_are_the_headline_then_the_exception_count() {
    use crate::flow::tests::pipe;
    let held = held_queue();
    let c = queue(&held, Some(&Ok(Some(pipe(2.25)))), 1000);
    assert_eq!(c.level, Level::Red, "a hold that starved the queue is red");
    // The lines are drawn under their nodes on the Flow tab, so the card says the snapshot's
    // headline and how many exceptions there are, never a second copy of each line.
    let rows: Vec<_> = flow(&c).iter().map(|r| (r.level, r.text.full())).collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[0].0, Level::Warn);
    assert!(rows[0].1.starts_with("Bottleneck: running, "), "{rows:?}");
    assert_eq!(rows[1].0, Level::Red);
    assert!(
        rows[1].1.ends_with("exception(s), drawn on the Flow tab"),
        "{rows:?}"
    );
    // With no headline there is only the count.
    let c2 = queue(&held, None, 1000);
    let rows: Vec<_> = flow(&c2).iter().map(|r| (r.level, r.text.full())).collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, Level::Red);
    let part = |l: &str| {
        c.parts
            .iter()
            .find(|p| p.label == l)
            .map(|p| (p.value.full(), p.level))
    };
    assert_eq!(part("Run units"), Some(("20 of 40", Level::Ok)));
    assert_eq!(part("Load"), Some(("30 of 25", Level::Red)));
}

#[test]
fn the_same_queue_flowing_is_one_green_row_and_an_ok_card() {
    let mut held = held_queue();
    held.verdict = Some(crate::queue_verdict::Verdict::from_series(
        &[
            mqtt("summary_dispatch", "runnable", 2.0),
            mqtt("summary_dispatch", "last_pass_epoch", 990.0),
        ],
        1000,
    ));
    let c = queue(&held, None, 1000);
    assert_eq!(c.level, Level::Ok);
    assert_eq!(
        flow(&c).iter().map(|r| r.text.full()).collect::<Vec<_>>(),
        ["Flowing"]
    );
    assert!(c.parts.iter().all(|p| p.label != "Run units"));
}

#[test]
fn the_load_is_judged_on_its_fractions_and_a_pass_with_no_load_has_no_load_part() {
    // 24.6 is over a cap of 24.5; a pass that sent no load has a Run units part and no Load part.
    let mut held = held_queue();
    let mut room = |load: &[(&str, f64)]| {
        let mut series = vec![
            mqtt("summary_dispatch", "last_pass_epoch", 990.0),
            mqtt("summary_dispatch", "room_units_max", 40.0),
            mqtt("summary_dispatch", "room_live_runs", 20.0),
        ];
        series.extend(load.iter().map(|(k, v)| mqtt("summary_dispatch", k, *v)));
        held.verdict = Some(crate::queue_verdict::Verdict::from_series(&series, 1000));
        let c = queue(&held, None, 1000);
        let load = c.parts.iter().find(|p| p.label == "Load");
        (
            c.parts.iter().any(|p| p.label == "Run units"),
            load.map(|p| (p.value.full().to_string(), p.level)),
        )
    };
    assert_eq!(
        room(&[("room_load", 24.6), ("room_load_cap", 24.5)]),
        (true, Some(("24 of 24".to_string(), Level::Red)))
    );
    assert_eq!(room(&[("room_load", 24.6)]), (true, None));
}

#[test]
fn a_card_with_nothing_counted_is_no_data_never_green() {
    // Negative control: an empty read must not paint a green card.
    assert_eq!(by_needs(&[]).level, Level::Nodata);
    assert_eq!(releases(&Default::default()).level, Level::Nodata);
    assert_eq!(schedules(&Default::default()).level, Level::Nodata);
}

#[test]
fn an_unread_machine_is_named_on_the_sessions_card_and_its_count_is_never_green() {
    let silent = crate::session_table::silent(&serde_json::json!({
        "silent": [{"host": "razer-laptop", "why": "did not answer"}]}));
    let c = with_unread(by_needs(&[live("WORKING", "a")]), &silent);
    assert_eq!((c.big.full(), c.level), ("1", Level::Warn));
    assert_eq!(c.lists[0].head, "Missing machines");
    assert!(c.lists[0].rows[0].text.full().contains("razer-laptop"));
    // The machines that did answer still publish their count.
    let figs = crate::widget_doc::figures(std::slice::from_ref(&c));
    assert_eq!(figs.get("sessions_working"), Some(&1));
    // Red stays red, and with every machine read the card names none.
    assert_eq!(
        with_unread(by_needs(&[live("NEEDS", "a")]), &silent).level,
        Level::Red
    );
    let all = with_unread(by_needs(&[live("WORKING", "a")]), &[]);
    assert_eq!(all.level, Level::Ok);
    assert!(all.lists.iter().all(|l| l.head != "Missing machines"));
}

#[test]
fn no_live_row_with_a_machine_unread_is_a_dash_through_the_grid_never_0() {
    let silent = ["not read: razer-laptop did not answer".to_string()];
    let g = grid(&Reads {
        sessions: Some(Ok(&[])),
        silent: &silent,
        ..Default::default()
    });
    let c = g.iter().find(|c| c.tab == "sessions").unwrap();
    assert_eq!((c.big.full(), c.level), ("-", Level::Warn));
    assert!(c.parts.is_empty(), "no part counts a 0 either");
    assert_eq!(c.lists[0].rows[0].text, silent[0]);
    assert!(crate::widget_doc::figures(std::slice::from_ref(c)).is_empty());
    // Negative control: every machine answered, so none live is a counted 0.
    assert_eq!(with_unread(by_needs(&[]), &[]).big, "0");
}

#[test]
fn the_old_infra_id_still_names_its_card_now_health() {
    let picked = pick(grid(&Default::default()), &["infra", "nope", "queue"]);
    assert_eq!(
        picked.iter().map(|c| c.tab).collect::<Vec<_>>(),
        ["health", "queue"]
    );
    assert_eq!((id("infra"), id("queue")), ("health", "queue"));
    // Negative control: an alias may not shadow a live card id.
    assert!(ALIASES.iter().all(|(old, _)| !ORDER.contains(old)));
}

#[test]
fn health_that_did_not_answer_is_no_data_with_why() {
    let i = crate::infra::Infra {
        ok: false,
        error: Some(Shown::note("timeout")),
        ..Default::default()
    };
    let c = health(&i);
    assert_eq!(
        (c.big.full(), c.level, c.error.as_ref().map(Shown::full)),
        ("NO DATA", Level::Nodata, Some("timeout"))
    );
}

/// A paused fleet is said on the card and leaves its level alone: a pause is no fault.
#[test]
fn health_says_the_fleet_is_paused_and_keeps_its_level() {
    let hold = |r: &str| crate::holds::Hold::parse(r, "kind: resource\nby: human\n");
    let f = crate::fleet_switch::FleetSwitch::of(Ok(vec![hold("dispatch"), hold("runners")]), 0);
    let i = crate::infra::Infra {
        ok: true,
        ..Default::default()
    };
    let plain = health(&i);
    let c = super::health::with_fleet(health(&i), Some(&f));
    let part = c.parts.iter().find(|p| p.label == "Fleet").unwrap();
    assert_eq!((part.value.full(), part.level), ("PAUSED", Level::Nodata));
    assert_eq!(c.level, plain.level);
}

/// The fleet chip's hover reads the Health card's "N of M machines up" as two figures, since the
/// big itself is no figure: they are the same N and M the card shows.
#[test]
fn health_publishes_the_machines_up_and_total_its_big_shows() {
    let m = |host: &str, state: &str| crate::machines::Machine {
        host: host.into(),
        state: state.into(),
        ..Default::default()
    };
    let i = crate::infra::Infra {
        ok: true,
        machines: vec![m("a", "up"), m("b", "up"), m("c", NO_DATA)],
        ..Default::default()
    };
    let c = health(&i);
    let f = crate::widget_doc::figures(std::slice::from_ref(&c));
    assert_eq!(
        (
            c.big.full(),
            f["health_machines_up"],
            f["health_machines_total"]
        ),
        ("2 of 3", 2, 3)
    );
    assert_eq!(f.get("health_headline"), None);
    // A machine not up is a warn part, never a green one.
    let up = c.parts.iter().find(|p| p.label == "Machines up").unwrap();
    assert_eq!(up.level, Level::Warn);
}

#[test]
fn alerts_wear_the_tab_level_and_a_read_error_shows() {
    let mut a = crate::alerts::Alerts {
        level: Level::Nodata,
        errors: vec![Shown::note("reds: no answer")],
        ..Default::default()
    };
    let c = alerts(&a);
    assert_eq!(c.level, Level::Nodata);
    assert!(
        c.bar.is_empty(),
        "nothing firing but a source unread is no green bar"
    );
    assert_eq!(c.error.as_ref().map(Shown::full), Some("reds: no answer"));
    // Prometheus or the watches unread: their counts read not read, never 0 (rule 6).
    let says = |a: &crate::alerts::Alerts, label: &str| {
        let c = alerts(a);
        c.parts
            .iter()
            .find(|p| p.label == label)
            .unwrap()
            .value
            .clone()
    };
    assert_eq!(
        says(&a, "Red now"),
        "0",
        "a reds read failure is not Prometheus's"
    );
    a.errors = Shown::notes(["prometheus: timeout", "watches: gone"]);
    assert_eq!(says(&a, "Red now"), crate::reading::NOT_READ);
    assert_eq!(says(&a, "Watches tripped"), crate::reading::NOT_READ);
    a.level = Level::Ok;
    a.errors.clear();
    a.counts.watches = 9;
    assert_eq!(
        alerts(&a).bar,
        vec![Seg {
            level: Level::Ok,
            n: 9
        }]
    );
}

#[test]
fn an_owned_red_on_time_is_being_fixed_and_only_the_rest_turn_the_card_red() {
    let trip = |what: &str, by: &str| crate::alerts::Alert {
        what: crate::display::Shown::note(what),
        sev: "urgent".into(),
        source: "sentinel".into(),
        owner: if by.is_empty() { "-" } else { "ar-1 fixing" }.into(),
        state: if by.is_empty() { "no owner" } else { "fixing" }.into(),
        fixer: by.into(),
        ..Default::default()
    };
    let mut a = crate::alerts::Alerts {
        level: Level::Red,
        firing: vec![
            trip("release-links", "dotfiles-agent-7"),
            trip("pr-blocked", ""),
        ],
        ..Default::default()
    };
    a.counts.firing = 2;
    a.counts.unfixed = 1;
    a.counts.being_fixed = 1;
    let c = alerts(&a);
    assert_eq!((c.level, c.big.full()), (Level::Red, "1"));
    assert_eq!(c.unit, "unfixed");
    let parts = (c.value("Being fixed"), c.value("Firing"));
    assert_eq!(parts, (Some("1"), Some("2")));
    let first: Vec<(&str, &str, Level)> = c.lists[0]
        .rows
        .iter()
        .map(|f| (f.text.full(), f.sub.full(), f.level))
        .collect();
    assert_eq!(
        first,
        [
            ("pr-blocked", "no owner", Level::Red),
            (
                "release-links",
                "being fixed by dotfiles-agent-7",
                Level::Ok
            ),
        ]
    );
    // Every red being fixed: nothing needs the human, so the card is green though the tab is red.
    a.firing.pop();
    a.counts.firing = 1;
    a.counts.unfixed = 0;
    let c = alerts(&a);
    assert_eq!((c.level, c.big.full()), (Level::Ok, "0"));
    assert_eq!(
        c.bar,
        vec![Seg {
            level: Level::Ok,
            n: 1
        }]
    );
}

#[test]
fn schedules_rank_failing_and_cap_the_list_and_a_missing_purpose_is_no_level() {
    let s = |name: &str, streak: i32, purpose: &str| {
        let mut r = crate::schedules::Schedule::default();
        r.id = name.into();
        r.kind = "timer".into();
        r.streak = streak;
        r.state = if streak < 0 {
            crate::reading::JobState::Failing
        } else {
            crate::reading::JobState::Ok
        };
        r.purpose = crate::display::Shown::note(purpose);
        r
    };
    let sch = crate::schedules::Schedules {
        rows: vec![
            s("dream", -2, "x"),
            s("a", -1, "x"),
            s("b", 3, ""),
            s("c", -1, "x"),
            s("ok", 4, "x"),
        ],
        ..Default::default()
    };
    let c = schedules(&sch);
    assert_eq!(c.level, Level::Red);
    assert_eq!(c.lists[0].rows.len(), SHOWN_FIRST);
    assert_eq!(c.lists[0].rows[0].sub, "timer - failed 2 in a row");
    // Negative control: the row with no purpose (b) is on no row, part or level here.
    assert!(c.lists[0].rows.iter().all(|f| f.text != "b"));
    assert!(c.parts.iter().all(|p| p.label != "No purpose"));
    assert_eq!(
        c.bar,
        vec![
            Seg {
                level: Level::Ok,
                n: 2
            },
            Seg {
                level: Level::Red,
                n: 3
            }
        ]
    );
}

#[test]
fn schedules_say_an_unread_fleet_bench_red_as_a_count_that_opens_alerts() {
    let sch = crate::schedules::Schedules {
        errors: vec![
            crate::display::Shown::note("fleet-bench reds: exit status: 1"),
            crate::display::Shown::note("k8s: prometheus down"),
        ],
        ..Default::default()
    };
    let c = schedules(&sch);
    let p = c
        .parts
        .iter()
        .find(|p| p.label == "Reds not read")
        .expect("the reds part");
    assert_eq!(
        (p.value.full(), p.link.clone()),
        ("1", Some(Link::tab("alerts")))
    );
    // Negative control: the card's own source stays its error line; Alerts' red is not copied.
    assert_eq!(
        c.error.as_ref().map(Shown::full),
        Some("k8s: prometheus down")
    );
    let c = schedules(&crate::schedules::Schedules::default());
    assert!(c.parts.iter().all(|p| p.label != "Reds not read"));
    assert_eq!(c.error, None);
}

/// The board's count with `next` rows that can start, 5 planned, 2 scheduled, 4 on the human and
/// `stuck` stuck.
fn board_of(next: usize, stuck: usize) -> agent_core::board_count::BoardCount {
    agent_core::board_count::BoardCount {
        open: next + 5 + 2 + 4 + stuck,
        sorted: Some(agent_core::board_count::Sorted {
            next,
            planned: 5,
            scheduled: 2,
            human: 4,
            stuck,
            ..Default::default()
        }),
        why: None,
    }
}

#[test]
fn projects_headline_and_groups_are_the_bars_board_count() {
    let of = |board| {
        projects(&crate::projects::Projects {
            cards: vec![Default::default(); 2],
            board,
            ..Default::default()
        })
    };
    let parts = |c: &Card| -> Vec<(String, String)> {
        c.parts
            .iter()
            .take_while(|p| p.label != "In flight")
            .map(|p| (p.label.full().into(), p.value.full().into()))
            .collect()
    };
    let own = |v: &[(&str, &str)]| -> Vec<(String, String)> {
        v.iter().map(|(l, n)| ((*l).into(), (*n).into())).collect()
    };
    let c = of(Some(board_of(3, 1)));
    assert_eq!((c.big.full(), c.unit.as_str()), ("15", "not started"));
    assert_eq!(c.level, Level::Ok);
    assert_eq!(
        parts(&c),
        own(&[
            ("Next", "3"),
            ("Planned", "5"),
            ("Scheduled", "2"),
            ("On you", "4"),
            ("Stuck", "1"),
            ("Lab projects", "2"),
        ])
    );
    // Stuck shows only when there are any, as on the chip.
    assert!(parts(&of(Some(board_of(3, 0))))
        .iter()
        .all(|(l, _)| l != "Stuck"));
    // Groups dispatch could not sort: the total still shows, at warn, and no group reads 0.
    let mut unsorted = board_of(3, 0);
    unsorted.sorted = None;
    let c = of(Some(unsorted));
    assert_eq!((c.big.full(), c.level), ("14", Level::Warn));
    assert_eq!(parts(&c), own(&[("Lab projects", "2")]));
    // A board not read is unknown, never 0.
    let c = of(None);
    assert_eq!((c.big.full(), c.level), ("?", Level::Warn));
}

#[test]
fn projects_list_who_has_work_in_flight_and_count_nobody_waiting_or_hot() {
    let p = |name: &str, waiting: usize, hot: usize, running: usize| crate::projects::Card {
        project: name.into(),
        waiting,
        hot,
        running: vec![Default::default(); running],
        ..Default::default()
    };
    let ps = crate::projects::Projects {
        cards: vec![
            p("quiet", 0, 0, 0),
            p("hot", 0, 4, 0),
            p("binks", 2, 1, 0),
            p("busy", 0, 0, 3),
        ],
        board: Some(board_of(3, 0)),
        ..Default::default()
    };
    let c = projects(&ps);
    // Waiting is Needs you's and Hot is the tab's: no pill, level or bar here says either.
    assert!(c
        .parts
        .iter()
        .all(|p| p.label != "Waiting" && p.label != "Hot"));
    assert_eq!((c.level, c.bar.is_empty()), (Level::Ok, true));
    let rows: Vec<_> = c.lists[0]
        .rows
        .iter()
        .map(|f| (f.text.full(), f.sub.full()))
        .collect();
    // In flight is the one definition the phone and the Projects tab share; the sub says what
    // ran, so a project that only waits reads "none running", never a blank.
    assert_eq!(rows, [("busy", "3 running"), ("binks", "none running")]);
    assert_eq!(
        c.lists[0].rows[0].link.as_ref().unwrap().href(),
        "#projects/busy"
    );
    assert_eq!(projects(&Default::default()).level, Level::Nodata);
    // The board's growth is a part only once a day-log record has points: no reading is no
    // part, never a 0.
    assert!(c.parts.iter().all(|p| p.label != "Growing"));
    let grew = |net: i64| crate::projects::Card {
        board_7d: Some(crate::board_flow::BoardFlow {
            net,
            ..Default::default()
        }),
        ..Default::default()
    };
    let read = projects(&crate::projects::Projects {
        cards: vec![grew(120), grew(-5), grew(0), grew(7)],
        ..Default::default()
    });
    let growing = read.parts.iter().find(|p| p.label == "Growing").unwrap();
    assert_eq!((growing.value.full(), growing.level), ("2", Level::Warn));
    // Nothing grew: the part reads 0 and is green (`Card::drawn` then leaves it out).
    let calm = projects(&crate::projects::Projects {
        cards: vec![grew(-5), grew(0)],
        ..Default::default()
    });
    let growing = calm.parts.iter().find(|p| p.label == "Growing").unwrap();
    assert_eq!((growing.value.full(), growing.level), ("0", Level::Ok));
    // A read that failed is said, and a green card never hides it.
    let c = projects(&crate::projects::Projects {
        errors: vec![crate::display::Shown::note("notes projects: exit 1")],
        ..ps
    });
    assert_eq!(
        (c.level, c.error.as_ref().map(Shown::full)),
        (Level::Warn, Some("notes projects: exit 1"))
    );
}

#[test]
fn ci_stuck_is_alerts_stuck_runs_one_per_repo() {
    use crate::prom::Series;
    let run = |branch: &str, wf: &str| Series {
        labels: [
            ("repo", "app"),
            ("branch", branch),
            ("workflow", wf),
            ("stuck", "true"),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect(),
        value: Some(600.0),
        points: vec![],
    };
    let mut i = crate::infra::Infra {
        ok: true,
        ..Default::default()
    };
    // Three runs on two branches of one repo: Alerts has one row, so CI says one, never 2, 3 or 0.
    i.instant.insert(
        "waiting",
        vec![run("main", "CI"), run("main", "Checks"), run("feat", "CI")],
    );
    let c = ci(&i);
    let pill = c.parts.iter().find(|p| p.label == "Stuck").unwrap();
    let rows = crate::alerts::machinery(&i)
        .iter()
        .filter(|l| l.starts_with("stuck run"))
        .count();
    assert_eq!((pill.value.full(), rows), ("1", 1));
    assert_eq!(c.level, Level::Red);
    // The stuck runs are CI's, not Health's: Health stays machines, domains and vitals.
    let h = health(&i);
    assert!(h.parts.iter().all(|p| p.label != "Stuck"));
    assert_ne!(h.level, Level::Red);
    // A job no runner takes is a pill and the first row, so the red level is never unexplained.
    i.ci.red = Shown::notes(["Checks main"]);
    let c = ci(&i);
    let red = c.parts.iter().find(|p| p.label == "No runner").unwrap();
    assert_eq!(red.value, "1");
    assert_eq!(c.lists[0].rows[0].text, "Checks main");
}

#[test]
fn the_ci_card_reads_the_glance_and_is_red_only_for_a_fault_never_queue_depth() {
    let mut i = crate::infra::Infra {
        ok: true,
        ..Default::default()
    };
    i.ci.glance.busy = 4;
    i.ci.glance.queued = 23;
    i.ci.glance.up = 5;
    i.ci.glance.expected = 5;
    i.ci.glance.next = vec![crate::ci::Queued {
        job: "build".into(),
        repo: "app".into(),
        n: 2,
        wait: 600,
        ..Default::default()
    }];
    let c = ci(&i);
    assert_eq!(
        (c.tab, c.big.full(), c.unit.as_str(), c.link.href()),
        ("ci", "4", "CI running", "#ci".into())
    );
    let part = |l: &str| {
        c.parts
            .iter()
            .find(|p| p.label == l)
            .unwrap()
            .value
            .full()
            .to_string()
    };
    assert_eq!(
        (part("Queued"), part("Runners up")),
        ("23".into(), "5/5".into())
    );
    // A deep queue is information: green, with the oldest queued job as the one row.
    assert_eq!(c.level, Level::Ok);
    assert_eq!(c.lists[0].rows[0].text, "app build");
    // A job no runner takes turns CI red and leaves Health green.
    i.ci.red = Shown::notes(["Checks main"]);
    assert_eq!(ci(&i).level, Level::Red);
    assert_ne!(health(&i).level, Level::Red);
    // A reader that did not answer is no data with why, never a green zero.
    i.ok = false;
    i.error = Some(Shown::note("timeout"));
    let c = ci(&i);
    assert_eq!(
        (c.big.full(), c.level, c.error.as_ref().map(Shown::full)),
        ("NO DATA", Level::Nodata, Some("timeout"))
    );
}

#[test]
fn a_release_row_names_the_channel_that_was_not_read() {
    let mut a = crate::releases::App {
        project: "game".into(),
        status_text: crate::display::Shown::chip("ok"),
        level: crate::releases::Level::Warn,
        ..Default::default()
    };
    assert_eq!(app_says(&a), "ok");
    let mut ch = crate::releases::Release {
        status: "unknown".into(),
        label: crate::display::Shown::name("beta game-beta"),
        ..Default::default()
    };
    ch.live.error = Some(crate::display::Shown::note("no store key"));
    a.channels = vec![ch];
    assert_eq!(app_says(&a), "ok; beta game-beta not read: no store key");
}

#[test]
fn costs_amber_when_the_budget_needs_a_look_even_with_burn_ok() {
    let mut k = crate::costs::Costs::default();
    k.burn.level = "ok".into();
    k.fleet_cost.usd = Shown::chip("$573");
    k.budget.needs = vec![crate::display::Shown::next("projected over cap")];
    let c = costs(&k);
    assert_eq!((c.big.full(), c.level), ("$573", Level::Warn));
    // The big is the figure alone, so the 4x2 tile shows it whole; the unit says estimate.
    assert_eq!(c.unit, "estimated, 24h");
    // Negative control: a cost that could not be read must not paint green, and a partial
    // read never reads as all clear.
    k.fleet_cost.why = Some(Shown::note("file missing"));
    let c = costs(&k);
    assert_eq!((c.big.full(), c.level), ("-", Level::Nodata));
    // One segment would only repeat the level, so the card has no bar.
    assert!(c.bar.is_empty());
    k.fleet_cost.why = None;
    k.budget.needs.clear();
    k.card_errors = vec![Shown::note("Prometheus: timed out")];
    let c = costs(&k);
    assert_eq!(c.level, Level::Warn);
    assert_eq!(
        c.error.as_ref().map(Shown::full),
        Some("Prometheus: timed out")
    );
    // Negative control: an error of a source only the tab draws neither ambers nor names the card.
    k.card_errors.clear();
    k.errors = Shown::notes(["fleet-bench models: invalid type: null, expected f64"]);
    let c = costs(&k);
    assert_eq!((c.level, c.error), (Level::Ok, None));
}

fn need(kind: crate::home::Kind, text: &str, since: Option<i64>) -> crate::home::Need {
    crate::home::Need {
        queue_item: None,
        kind,
        need: crate::home::NeedKind::Turn,
        rank: 0,
        ask: None,
        project: ".dotfiles".into(),
        text: Shown::note(text),
        id: text.into(),
        target: None,
        since,
        recommend: None,
        score: None,
    }
}

#[test]
fn needs_counts_home_and_links_to_it_without_a_copy() {
    use crate::home::{Home, Kind};
    let home = Home {
        needs: vec![
            need(Kind::Ask, "new ask", Some(9_000)),
            need(Kind::Session, "old session", Some(1_000)),
            need(Kind::Budget, "budget", Some(5_000)),
        ],
        // Agent work Home routed off the list stays off this card.
        routed: vec![need(Kind::Nightly, "nightly", Some(0))],
        ..Home::default()
    };
    let c = needs(&home);
    assert_eq!((c.big.full(), c.level), ("3", Level::Warn));
    assert_eq!(c.big, home.waiting().count.to_string());
    // A bar of one segment would only repeat the big number.
    assert!(c.bar.is_empty());
    let parts: Vec<_> = c
        .parts
        .iter()
        .map(|p| (p.label.full(), p.value.full()))
        .collect();
    // Sessions counts the sessions the rows stand for: these rows name none.
    assert_eq!(
        parts,
        [
            ("Your turn", "3"),
            ("Only you", "3"),
            ("Sessions", "0"),
            ("Decide", "0"),
            ("Parked", "0")
        ]
    );
    // Home's Needs you is the one list of asks: the card is a count linking to it, no copy.
    assert!(c.lists.is_empty());
    assert_eq!(c.link.href(), "#home");
    // Each count opens Home's list filtered to its kind, as its tile does.
    let to = |l: &Option<Link>| l.as_ref().map(Link::href);
    assert_eq!(
        to(&c.parts[0].link).as_deref(),
        Some("#home?ns=Your%20turn")
    );
    // Negative control: a card with no view of its own keeps the plain part, which opens its tab.
    assert_eq!(
        Card::new("x", "X", "").part("a", 1, Level::Ok).parts[0].link,
        None
    );
    // Negative control: nothing waiting is a green zero, and an unread Home is never green.
    let mut empty = Home::default();
    assert_eq!(needs(&empty).level, Level::Ok);
    empty.errors = vec![Shown::note("asks: timed out")];
    assert_eq!(needs(&empty).level, Level::Warn);
}

#[test]
fn a_need_opens_its_own_record_or_its_kinds_list() {
    use crate::home::Kind;
    // A session opens its own record, anything else its kind's filtered list.
    let to = |k, id| need(k, id, None).link().href();
    assert_eq!(to(Kind::Session, "s1"), "#sessions/sessions/s1");
    assert_eq!(to(Kind::Ask, "a1"), "#home/ask/a1");
    assert_eq!(to(Kind::Budget, "b1"), "#home?ns=Your%20turn");
}

#[test]
fn main_red_names_the_red_repos() {
    use crate::home::{Home, Kind};
    let home = Home {
        needs: vec![need(Kind::Ask, "ask", None)],
        routed: vec![need(Kind::Nightly, "red", None)],
        ..Home::default()
    };
    let c = main_red(&home);
    assert_eq!((c.big.full(), c.level), ("1", Level::Red));
    assert!(c.bar.is_empty());
    assert_eq!(c.lists[0].rows[0].text, "dotfiles");
    assert_eq!(main_red(&Home::default()).level, Level::Ok);
    // Negative control: a Home whose reads failed is no all-clear on main.
    let unread = Home {
        errors: vec![Shown::note("Prometheus: timed out")],
        ..Home::default()
    };
    assert_eq!(main_red(&unread).level, Level::Warn);
}

#[test]
fn costs_names_the_top_session_of_the_live_24h() {
    use crate::spend_history::{Day, Sess};
    let sess = |id: &str, usd: f64| Sess {
        sid: id.into(),
        usd,
        project: Some("p".into()),
        title: Some(crate::display::Shown::name(id)),
        ..Default::default()
    };
    let mut k = crate::costs::Costs::default();
    k.burn.level = "ok".into();
    // A nightly day is not the last 24h: its dearer session is no line.
    k.spend_days = vec![Day {
        sessions: std::sync::Arc::new(vec![sess("big-but-old", 90.0)]),
        ..Default::default()
    }];
    k.live = Some(Day {
        sessions: std::sync::Arc::new(vec![sess("small", 3.0), sess("top", 12.5)]),
        ..Default::default()
    });
    let c = costs(&k);
    assert!(
        c.lists[0].rows.iter().any(|f| f.text == "$12.50 top"),
        "{:?}",
        c.lists
    );
    // A budget need outranks it: with three rows to show, the need stays and the session goes.
    k.burn.head = crate::display::Shown::note("burning 2x");
    k.budget.needs = vec![
        crate::display::Shown::next("over cap"),
        crate::display::Shown::next("projected over"),
    ];
    let rows: Vec<_> = costs(&k)
        .lists
        .remove(0)
        .rows
        .into_iter()
        .map(|f| f.text)
        .collect();
    assert_eq!(rows, ["burning 2x", "over cap", "projected over"]);
    k.budget.needs.clear();
    // Negative control: no live file is no line, never an old one.
    k.live = None;
    assert!(costs(&k).lists[0]
        .rows
        .iter()
        .all(|f| !f.text.full().starts_with('$')));
}

#[test]
fn pick_keeps_the_named_cards_in_the_named_order() {
    let cards = vec![
        Card::reading("sessions", "Sessions"),
        Card::reading("alerts", "Alerts"),
    ];
    let got: Vec<_> = pick(cards, &["alerts", "nope", "sessions", "alerts"])
        .iter()
        .map(|c| c.tab)
        .collect();
    assert_eq!(got, ["alerts", "sessions"]);
}
#[test]
fn a_drawn_card_leaves_out_a_counted_zero_but_never_an_unread_part() {
    let c = Card::new("queue", "Queue", "items")
        .part("Held", 0, Level::Ok)
        .part("Ready", 3, Level::Ok)
        .part("Shipped", crate::reading::NOT_READ, Level::Nodata)
        .part("Checks", 0, Level::Nodata);
    let mut c = c;
    c.big = Shown::note("0");
    let d = c.drawn();
    let labels: Vec<&str> = d.parts.iter().map(|p| p.label.full()).collect();
    assert_eq!(labels, ["Ready", "Shipped", "Checks"]);
    assert_eq!(d.big, "0", "the headline stays at zero");
    assert_eq!(d.parts[1].value, crate::reading::NOT_READ);
}

/// Every coloured piece of a card sends its tone: the card, each bar run, each part, each row.
#[test]
fn a_card_sends_a_tone_on_the_card_its_bar_parts_and_rows() {
    let mut c = Card::new("alerts", "Alerts", "");
    c.bar = vec![Seg {
        level: Level::Red,
        n: 1,
    }];
    c.parts = vec![Part {
        label: Shown::name("Firing"),
        value: Shown::note("1"),
        level: Level::Warn,
        link: None,
    }];
    c.lists = vec![Rows {
        head: Shown::name(FIRST_HEAD),
        rows: vec![row("k3s", "", Level::Ok, None)],
    }];
    let v = serde_json::to_value(&c).unwrap();
    assert_eq!(v["level"], "nodata");
    assert_eq!(v["tone"], "neutral");
    assert_eq!(v["bar"][0]["tone"], "bad");
    assert_eq!(v["parts"][0]["tone"], "warn");
    assert_eq!(v["lists"][0]["rows"][0]["tone"], "ok");
}

#[test]
fn a_pause_with_no_other_exception_is_still_an_exception_never_flowing() {
    let mut q = crate::flow::tests::queue();
    q.verdict = Some(crate::queue_verdict::Verdict {
        paused: Some(crate::display::Shown::note("load 37 is over its cap of 36")),
        ..Default::default()
    });
    let c = queue(&q, None, 1000);
    let rows: Vec<_> = flow(&c).iter().map(|r| (r.level, r.text.full())).collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, Level::Warn);
    assert!(rows[0].1.starts_with("1 exception(s)"), "{rows:?}");
}

#[test]
fn the_done_card_is_the_items_shipped_with_prs_and_deploys_as_detail() {
    let q = crate::queue::Queue::default();
    let m = vec!["o/app".to_string(); 9];
    let d = crate::phone::Done::read(Some(&q), Some(&m), 0);
    let by = vec![("app".to_string(), 2), ("web".to_string(), 1)];
    let c = done(d.as_ref(), Some(Ok(by)));
    // 9 PRs merged are detail: nothing shipped, so the headline is 0.
    assert_eq!(
        (c.big.full(), c.unit.as_str(), c.level),
        ("0", "shipped", Level::Ok)
    );
    let parts: Vec<_> = c
        .parts
        .iter()
        .map(|p| (p.label.full(), p.value.full()))
        .collect();
    assert_eq!(
        parts,
        [("PRs merged", "9"), ("Checks", "0"), ("Deploys", "3")]
    );
    // A 4x4 widget has room for one pill: it is the PRs merged, never the headline again (ar-11128).
    let doc = crate::widget_doc::document(std::slice::from_ref(&c), &[], 0, None);
    let first = doc.sections[0].items.iter().find_map(|i| match i {
        crate::widget_doc::Item::Pill { label, value, .. } => {
            Some((label.as_str(), value.as_str()))
        }
        _ => None,
    });
    assert_eq!(first, Some(("PRs merged", "9")));
    let rows: Vec<_> = c.lists[1]
        .rows
        .iter()
        .map(|r| (r.text.full(), r.sub.full()))
        .collect();
    assert_eq!(rows, [("app", "2 deploys"), ("web", "1 deploy")]);
    // Releases unread: the part is a dash, never a 0, and the card keeps its figures.
    let c = done(d.as_ref(), Some(Err("release-state: boom")));
    assert_eq!(
        c.parts.last().map(|p| p.value.full()),
        Some(crate::reading::NOT_READ)
    );
    assert!(c.error.is_none());
    // Still reading: no Deploys part at all.
    assert!(done(d.as_ref(), None)
        .parts
        .iter()
        .all(|p| p.label != "Deploys"));
}

#[test]
fn every_card_sits_in_exactly_one_overview_section() {
    // One row per ORDER card but the widget-only ones, in ORDER: a new card fails here until it
    // has a site or is marked widget-only.
    let ids: Vec<&str> = SECTION.iter().map(|(c, _)| *c).collect();
    let sited = ORDER.iter().filter(|c| !WIDGET_ONLY.contains(c));
    assert_eq!(ids, sited.copied().collect::<Vec<_>>());
    assert!(WIDGET_ONLY
        .iter()
        .all(|c| ORDER.contains(c) && crate::layout::resolve(opens(c)).is_some()));
    for (card, site) in SECTION {
        let s = crate::layout::site(site).unwrap_or_else(|| panic!("{card}: no site {site}"));
        assert_ne!(s.id, "kblab", "{card}: the Overview does not hold itself");
        // A card named for a tab sits in the tab's site.
        if let Some(t) = crate::layout::resolve(card) {
            assert_eq!(t.site, *site, "{card} follows its tab");
        }
    }
    assert_eq!(section("infra"), Some("ops"), "an old id finds its card");
    assert_eq!(section("nope"), None);
    let all: usize = ["work", "agents", "ops"]
        .iter()
        .map(|s| in_section(s).count())
        .sum();
    assert_eq!(all, ORDER.len() - WIDGET_ONLY.len());
    assert_eq!(in_section("ops").next(), Some("health"));
}

#[test]
fn the_overview_is_work_agents_then_ops_red_first() {
    let mut all = grid(&Default::default());
    let mut red = Card::new("ci", "CI", "");
    red.level = Level::Red;
    all.retain(|c| c.tab != "ci");
    all.push(red);
    all.push(Card::new("needs", "Needs you", ""));
    let s = overview(all);
    let sites: Vec<&str> = s.iter().map(|x| x.site).collect();
    assert_eq!(sites, ["work", "agents", "ops"]);
    assert_eq!((s[0].title, s[1].title), ("Work", "Agents"));
    let ids = |i: usize| s[i].cards.iter().map(|c| c.tab).collect::<Vec<_>>();
    assert_eq!(ids(0)[0], "needs", "Needs you leads Work");
    assert!(
        ids(0).contains(&"board") && ids(0).contains(&"projects"),
        "{:?}",
        ids(0)
    );
    assert_eq!(ids(1), ["queue", "done", "flow", "sessions", "costs"]);
    assert_eq!(ids(2)[0], "ci", "the red card leads its section");
    assert!(
        !ids(2).contains(&"red"),
        "a card the read lacks is left out"
    );
    assert!(s
        .iter()
        .all(|x| x.cards.iter().all(|c| section(c.tab) == Some(x.site))));
}

#[test]
fn an_overview_card_opens_a_tab_on_its_own_site() {
    // The Overview's links leave for the card's host (agent-web app.js leaveFor), so a card that
    // opened another site's tab would take the click to the wrong subdomain.
    for (card, site) in SECTION.iter().filter(|(_, s)| OVERVIEW.contains(s)) {
        let tab = crate::layout::resolve(opens(card)).unwrap_or_else(|| panic!("{card}: no tab"));
        assert_eq!(
            tab.site,
            *site,
            "{card} opens #{} on {}",
            opens(card),
            tab.site
        );
    }
}

#[test]
fn a_section_holds_only_its_own_sites_cards() {
    let mut all = vec![
        Card::new("needs", "Needs you", ""),
        Card::new("red", "Main red", ""),
    ];
    all.extend(grid(&Default::default()));
    let ids: Vec<_> = site(&all, "work").iter().map(|c| c.tab).collect();
    assert_eq!(
        ids,
        ["needs", "projects", "board"],
        "work's cards, in ORDER"
    );
}

// The Tasks card's Requested and Late rank the rows `totals.open` counts: a parked agent row that
// was asked for, or an epic past its due day, is in neither part (ar-7922).
#[test]
fn the_board_card_ranks_only_the_rows_open_counts() {
    use crate::tasks::{Feed, Row};
    let row = |id: &str| Row {
        profile: "personal".into(),
        project: Some("db".into()),
        owner: Some("agent".into()),
        state: "open".into(),
        id: Some(id.into()),
        title: crate::display::Shown::name(&format!("row {id}")),
        section_id: Some("board".into()),
        ..Default::default()
    };
    let mut parked = row("db-2");
    parked.parked = true;
    parked.requested = true;
    let mut epic = row("db-3");
    epic.section_id = Some("epics".into());
    epic.due = Some("2026-11-17".into());
    let mut asked = row("db-4");
    asked.requested = true;
    let f = Feed {
        day: "2026-11-18".into(),
        totals: Some(crate::tasks::Totals {
            open: 2,
            agent: 2,
            ..Default::default()
        }),
        rows: vec![row("db-1"), parked, epic, asked],
        ..Default::default()
    };
    let parts: Vec<_> = board(&f)
        .parts
        .into_iter()
        .map(|p| (p.label.full().to_string(), p.value.full().to_string()))
        .collect();
    assert_eq!(
        parts,
        [
            ("Doing".to_string(), "0".to_string()),
            ("Requested".to_string(), "1".to_string()),
            ("Late".to_string(), "0".to_string()),
        ]
    );
}
