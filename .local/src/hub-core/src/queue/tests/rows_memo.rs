use super::*;

#[test]
fn timing_reads_each_stage_from_the_stamps_at_an_injected_now() {
    let none = Timing::default();
    assert_eq!(
        timed(
            r#"{"slug":"r","state":"running","queued":"2026-11-06T09:00:00Z","ready":"2026-11-06T10:00:00Z","started":"2026-11-06T10:30:00Z","task":"t"}"#
        ),
        Timing {
            in_state: Some(90),
            wait: Some(30),
            run: Some(90),
            lead: Some(180)
        },
        "running: wait from ready, not queued; run and lead to now"
    );
    assert_eq!(
        timed(r#"{"slug":"q","state":"queued","queued":"2026-11-06T11:15:00Z","task":"t"}"#),
        Timing {
            in_state: Some(45),
            lead: Some(45),
            ..none
        },
        "queued: no wait or run until it starts"
    );
    assert_eq!(
        timed(
            r#"{"slug":"d","state":"done","queued":"2026-11-06T08:00","started":"2026-11-06T08:20","finished":"2026-11-06T09:00","task":"t"}"#
        ),
        Timing {
            in_state: None,
            wait: Some(20),
            run: Some(40),
            lead: Some(60)
        },
        "done: spans end at finished, the older minute stamps read too"
    );
    assert_eq!(
        timed(
            r#"{"slug":"p","state":"review","queued":"2026-11-06T09:00:00Z","started":"2026-11-06T09:10:00Z","review":"2026-11-06T11:00:00Z","task":"t"}"#
        ),
        Timing {
            in_state: Some(60),
            wait: Some(10),
            run: Some(110),
            lead: Some(180)
        },
        "review: its run stops when it parked on its PR"
    );
    assert_eq!(
        timed(
            r#"{"slug":"c","state":"done","status":"cancelled","queued":"2026-11-06T09:00:00Z","finished":"2026-11-06T09:05:00Z","task":"t"}"#
        ),
        Timing {
            lead: Some(5),
            ..none
        },
        "a requeued then cancelled item with no started has no wait or run"
    );
    assert_eq!(
        timed(
            r#"{"slug":"s","state":"running","queued":"2026-11-06T12:30:00Z","started":"junk","task":"t"}"#
        ),
        Timing {
            lead: Some(0),
            ..none
        },
        "a stamp after now counts 0, never negative, and a bad one counts nothing"
    );
}

#[test]
fn typed_headers_parse_from_the_ledgers_keys() {
    let i = &parse(
        r#"{"slug":"a","state":"running","type":"feat","area":"hub","account":"k2","model":"sol","size":"m","weight":"heavy","merged":"abc","ready":"2026-11-06T10:00:00Z","work_min":"42","cost_usd":"junk","other":"kept","task":"t"}"#,
    )[0];
    assert_eq!(
        (
            i.kind.as_deref(),
            i.area.as_deref(),
            i.account.as_deref(),
            i.size.as_deref()
        ),
        (Some("feat"), Some("hub"), Some("k2"), Some("m"))
    );
    assert_eq!(
        (i.work_min, i.cost_usd),
        (Some(42.0), None),
        "junk drops the field, not the item"
    );
    assert!(i.merged() && !i.extra.contains_key("type"));
    assert_eq!(i.extra.get("other"), Some(&Value::from("kept")));
    let back = serde_json::to_value(i).unwrap();
    assert_eq!(
        back["type"], "feat",
        "it serializes under the ledger's own key"
    );
}

#[test]
fn points_come_from_the_joined_board_row_and_a_missing_one_is_a_dash_column() {
    let items = parse(
        r#"{"slug":"a","state":"queued","size":"m","points":5,"task":"t"}
{"slug":"b","state":"queued","size":"s","points":null,"task":"t"}
{"slug":"c","state":"queued","task":"t"}"#,
    );
    let q = Queue {
        items,
        ..Queue::default()
    };
    let rows = q.rows(at("2026-11-06T12:00:00Z"));
    let pts = |slug: &str| {
        use crate::table::Row;
        rows.iter()
            .find(|r| r.item.slug == slug)
            .map(|r| r.val("pts").shown())
            .unwrap()
    };
    assert_eq!(pts("a").as_deref(), Some("5"));
    assert_eq!(pts("b"), None);
    assert_eq!(pts("c"), None);
    assert_eq!(serde_json::to_value(&q.items[0]).unwrap()["points"], 5);
}

#[test]
fn stats_reads_recent_and_an_older_agent_queue_without_it() {
    let s: Stats = serde_json::from_str(
            r#"{"since":"2026-10-30","recent":{"added_6h":80,"done_6h":84,"failed_24h":5,"shipped_today":126,"checks_today":125}}"#,
        )
        .unwrap();
    let r = s.recent.unwrap();
    assert_eq!(
        (
            r.added_6h,
            r.done_6h,
            r.failed_24h,
            r.shipped_today,
            r.checks_today
        ),
        (80, 84, 5, 126, 125)
    );
    let old: Stats = serde_json::from_str(r#"{"since":"2026-10-30"}"#).unwrap();
    assert_eq!(old.recent, None);
}

#[test]
fn a_row_with_its_own_session_shows_the_window_and_its_ci_and_links_the_session() {
    use crate::table::{Row, Val};
    let q = stuck_queue();
    let rows = q.rows(at("2026-11-06T12:00:00Z"));
    let row = |slug: &str| rows.iter().find(|r| r.item.slug == slug).unwrap();
    assert_eq!(row("ok").val("session"), Val::Text("x-agent-3".into()));
    assert_eq!(row("ok").val("ci"), Val::Text("fail".into()));
    assert_eq!(
        row("ok").link("session"),
        Some(Link::to(Kind::Session, "ok".to_string()))
    );
    // NEGATIVE CONTROL: a row the fleet state has no session for shows and links none.
    assert_eq!(row("gone").val("session"), Val::None);
    assert_eq!(row("gone").val("ci"), Val::None);
    assert_eq!(row("gone").link("session"), None);
    // NEGATIVE CONTROL: an own session with no window name shows a dash and links nothing.
    let mut blank = stuck_queue();
    blank
        .sessions
        .as_mut()
        .unwrap()
        .get_mut("ok")
        .unwrap()
        .target = String::new();
    let rows = blank.rows(at("2026-11-06T12:00:00Z"));
    let ok = rows.iter().find(|r| r.item.slug == "ok").unwrap();
    assert_eq!((ok.val("session"), ok.link("session")), (Val::None, None));
}

#[test]
fn the_stuck_chip_keeps_the_stuck_runs_and_prs_and_nothing_else() {
    let q = stuck_queue();
    let rows = q.rows(at("2026-11-06T12:00:00Z"));
    let slugs = |s: &str| -> Vec<String> {
        let mut v: Vec<String> = crate::table::View::new::<QueueRow>("", s, "", "")
            .apply(&rows)
            .iter()
            .map(|r| r.item.slug.clone())
            .collect();
        v.sort();
        v
    };
    assert_eq!(slugs("stuck"), ["gone", "green", "handed", "red", "stuck"]);
    // NEGATIVE CONTROLS: a working run, a plain PR and a run inside the grace are not stuck,
    // and the running chip still holds the stuck run beside them.
    for slug in ["ok", "fresh", "plain"] {
        assert!(!slugs("stuck").contains(&slug.to_string()), "{slug}");
    }
    assert!(slugs("running").contains(&"stuck".to_string()));
}

#[test]
fn stuck_is_a_sub_count_of_running_and_never_of_a_pr() {
    let q = stuck_queue();
    // `stuck` and `gone` are running and marked; `red` is a stuck PR, which is review's, not running's.
    assert_eq!(q.stuck_running(at("2026-11-06T12:00:00Z")), 2);
    // NEGATIVE CONTROL: the stuck rows are still counted in the running state itself.
    assert_eq!(q.count(State::Running), 4);
    assert_eq!(
        Queue::default().stuck_running(at("2026-11-06T12:00:00Z")),
        0
    );
}

/// Queued items as agent-queue lists them: a dated one, a red held from outside dispatch with its ask answered, one on an
/// ask nobody answered, one whose ask is answered (the tag stays, the hold is gone) and a plain one.
fn mixed_queue() -> Queue {
    Queue {
        items: parse(
            r#"{"slug":"plain","state":"queued","hold":null}
               {"slug":"dated","state":"queued","hold":"at:2027-01-05T09:00","tags":"at:2027-01-05T09:00"}
               {"slug":"red","state":"queued","hold":null,"outside_hold":"red main (since 10:20)","tags":"ask:A3=go"}
               {"slug":"asked","state":"queued","hold":"ask:A1 (pending)","tags":"ask:A1"}
               {"slug":"answered","state":"queued","hold":null,"tags":"ask:A2=go+stop"}"#,
        ),
        ..Queue::default()
    }
}

#[test]
fn only_an_item_that_can_start_reads_as_ready_and_the_count_is_its_list() {
    let q = mixed_queue();
    let rows = q.rows(at("2026-12-29T12:00:00Z"));
    let of = |chip: &str| -> Vec<&str> {
        (rows
            .iter()
            .filter(|r| crate::table::Row::in_state(*r, chip)))
        .map(|r| r.item.slug.as_str())
        .collect()
    };
    assert_eq!(of("ready"), ["plain", "answered"]);
    assert_eq!(of("held"), ["asked", "dated", "red"]);
    assert_eq!(of("needs you"), ["asked"], "an answered ask needs nobody");
    assert_eq!(q.queued_counts(), Some(Queued { ready: 2, held: 3 }));
    let unread = Queue {
        errors: vec![Shown::note(LIST_FAILED)],
        ..Queue::default()
    };
    assert_eq!(
        unread.queued_counts(),
        None,
        "an unread list is no count, never 0"
    );
    // The start order numbers what can start and nothing else.
    let started: Vec<_> = (rows.iter())
        .filter_map(|r| Some((r.start?, r.item.slug.as_str())))
        .collect();
    assert_eq!(started, [(1, "plain"), (2, "answered")]);
    let cell = |slug: &str| {
        let r = rows.iter().find(|r| r.item.slug == slug).unwrap();
        (r.state_word(), r.item.waits_for())
    };
    let held = |why: &str| ("held", Some(why.to_string()));
    assert_eq!(cell("dated"), held("at:2027-01-05T09:00"));
    assert_eq!(cell("red"), held("red main (since 10:20)"));
    assert_eq!(cell("asked"), ("needs", Some("ask A1".to_string())));
    assert_eq!(cell("plain"), ("ready", None));
}

#[test]
fn a_hold_left_on_an_item_that_started_holds_nothing() {
    let q = parse(r#"{"slug":"r","state":"running","hold":"at:2027-01-05T09:00"}"#);
    assert_eq!(q[0].held_by(), None);
}

#[test]
fn the_state_cell_says_a_run_is_stalled_or_sessionless_and_a_pr_is_handed_back() {
    let q = stuck_queue();
    let rows = q.rows(at("2026-11-06T12:00:00Z"));
    let word = |slug: &str| {
        rows.iter()
            .find(|r| r.item.slug == slug)
            .unwrap()
            .state_word()
    };
    assert_eq!(word("stuck"), "stalled");
    assert_eq!(word("gone"), "no session");
    assert_eq!(word("red"), "PR red, escalated");
    assert_eq!(word("green"), "PR green, escalated");
    assert_eq!(word("handed"), "PR green, escalated");
    // a green head after fix-ci was escalated: its lander is dispatch's own try
    assert_eq!(word("landing"), "on a PR");
    // NEGATIVE CONTROLS: a WORKING session, a run younger than the grace, a plain PR.
    assert_eq!(word("ok"), "running");
    assert_eq!(word("fresh"), "running", "started 5m ago, inside the grace");
    assert_eq!(word("plain"), "on a PR");
    let order: Vec<&str> = rows.iter().map(|r| r.item.slug.as_str()).collect();
    assert_eq!(
        order,
        ["stuck", "gone", "ok", "fresh", "red", "green", "handed", "landing", "plain"],
        "stuck rows first within running and within review"
    );
    let stuck = rows.iter().find(|r| r.item.slug == "stuck").unwrap();
    assert_eq!(
        stuck.state_why().as_deref(),
        Some("STALLED 42m idle: PR #7 CI red")
    );
    let gone = rows.iter().find(|r| r.item.slug == "gone").unwrap();
    assert!(gone.state_why().unwrap().contains("lab:x-agent-1"));
    let red = rows.iter().find(|r| r.item.slug == "red").unwrap();
    assert_eq!(
        red.state_why().as_deref(),
        Some("PR #7 red after 2 fix-ci tries")
    );
    // The running chip still finds every running row, whatever its cell says.
    use crate::table::Row;
    assert_eq!(rows.iter().filter(|r| r.in_state("running")).count(), 4);
}

/// Every row of the case table fleet-dispatch's fix_human_escalated reads too
/// (tests/unit/fleet_dispatch/fleet_dispatch_reap_pr_part2.bats), so dispatch and the hub cannot diverge.
#[test]
fn a_fix_human_stamp_quiets_the_owners_it_names_at_its_head_as_dispatch_reads_it() {
    let table = include_str!("../../../../../../tests/fixtures/fix-human-stamp.tsv");
    let mut n = 0;
    for line in table
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let cols: Vec<&str> = line.split('\t').collect();
        let [stamp, owner, head, want, case] = cols[..] else {
            panic!("five columns: {line}");
        };
        let stamp = if stamp == "-" { "" } else { stamp };
        assert_eq!(
            fix_human_escalated(stamp, owner, Some(head)),
            want == "yes",
            "{stamp:?} {owner} at {head}: {case}"
        );
        // the hub reads the stamp's own head: a row at that head reads the same through stuck_on
        if stamp.split_whitespace().next() == Some(head) || stamp.is_empty() {
            let mut it = Item {
                state: State::Review,
                ..Item::default()
            };
            it.extra.insert("fix_human".into(), stamp.into());
            it.extra.insert("pr_owner".into(), owner.into());
            let t = it.timing(at("2026-11-06T12:00:00Z"));
            assert_eq!(
                stuck_on(&it, Seen::NotRead, &t).is_some(),
                want == "yes",
                "stuck_on {stamp:?} {owner}: {case}"
            );
        }
        n += 1;
    }
    assert!(n >= 14, "the fixture lost its rows: {n}");
}

#[test]
fn an_unread_fleet_state_never_says_no_session() {
    let mut q = stuck_queue();
    q.sessions = None;
    let rows = q.rows(at("2026-11-06T12:00:00Z"));
    assert!(rows
        .iter()
        .filter(|r| r.item.state == State::Running)
        .all(|r| r.state_word() == "running" && r.state_why().is_none()));
}

#[test]
fn the_hold_cell_says_what_every_held_or_review_row_waits_on() {
    let item = |state: State, f: &dyn Fn(&mut Item)| {
        let mut i = Item {
            state,
            ..Item::default()
        };
        f(&mut i);
        i
    };
    let cell = |i: &Item| i.waits_for();
    let asked = |i: &mut Item| i.tags = "night ask:OBAJTo=a".into();
    assert_eq!(
        cell(&item(State::Queued, &|i| {
            asked(i);
            i.extra
                .insert("hold".into(), "ask:OBAJTo=a (pending)".into());
        }))
        .as_deref(),
        Some("ask OBAJTo")
    );
    // NEGATIVE CONTROL: an answered ask leaves its tag and no hold, so the item waits on nothing.
    assert_eq!(cell(&item(State::Queued, &asked)), None);
    assert_eq!(
        cell(&item(State::Review, &|_| {})).as_deref(),
        Some("merge")
    );
    assert_eq!(
        cell(&item(State::Review, &|i| i.partial_flag = Some("yes".into()))).as_deref(),
        Some("landing")
    );
    // A queued item says its hold in agent-queue's words; the same line left on an item in review
    // does not hide that item's own wait.
    let after = |i: &mut Item| {
        i.extra.insert("hold".into(), "after a b".into());
    };
    assert_eq!(cell(&item(State::Review, &after)).as_deref(), Some("merge"));
    assert_eq!(
        cell(&item(State::Queued, &after)).as_deref(),
        Some("after a b")
    );
    // NEGATIVE CONTROLS: a ready, a running and a done item wait on nothing.
    for st in [State::Queued, State::Running, State::Done] {
        assert_eq!(cell(&item(st, &|_| {})), None, "{st:?}");
    }
}

#[test]
fn the_queue_filters_sorts_and_counts_on_the_shared_table() {
    use crate::table::View;
    let q = table();
    let rows = q.rows(at("2026-11-06T12:00:00Z"));
    let slugs = |v: View| {
        v.apply(&rows)
            .iter()
            .map(|r| r.item.slug.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        slugs(View::new::<QueueRow>(
            "project:dotfiles kind:fix",
            "",
            "",
            ""
        )),
        ["d", "a"],
        "what needs the human comes first"
    );
    assert_eq!(
        slugs(View::new::<QueueRow>("-acct:k1 hub", "all", "", "")),
        ["c"],
        "a bare word finds the task"
    );
    assert_eq!(
        slugs(View::new::<QueueRow>("", "", "run", "")),
        ["d", "a", "b"],
        "run sorts biggest first (a tie keeps the table order), none last; done is a chip away"
    );
    assert_eq!(
        slugs(View::new::<QueueRow>("", "all", "run", "")),
        ["d", "c", "a", "b"]
    );
    assert_eq!(slugs(View::new::<QueueRow>("", "ready", "", "")), ["b"]);
    let states = View::new::<QueueRow>("project:dotfiles", "", "", "").states(&rows);
    let chips: Vec<(&str, usize)> = states.iter().map(|c| (&*c.state, c.n)).collect();
    assert_eq!(
        chips,
        [
            ("active", 2),
            ("needs you", 1),
            ("running", 1),
            ("on a PR", 0),
            ("ready", 0),
            ("held", 1),
            ("stuck", 0),
            ("done", 1),
            ("cancelled", 0),
            ("all", 3)
        ]
    );
    // Kind is a search key, not a dropdown: it still narrows, and the done feat is a chip away.
    let fixes = View::new::<QueueRow>("project:dotfiles kind:fix", "", "", "").apply(&rows);
    assert_eq!(fixes.len(), 2);
}
#[test]
fn the_table_opens_in_exceptions_first_order() {
    use crate::table::View;
    let q = Queue {
        items: parse(concat!(
            r#"{"slug":"old","state":"done","finished":"2026-11-05T10:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"q1","state":"queued","queued":"2026-11-06T08:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"short","state":"running","started":"2026-11-06T11:30:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"q2","state":"queued","queued":"2026-11-06T09:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"long","state":"running","started":"2026-11-06T09:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"new","state":"done","finished":"2026-11-06T11:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"need","state":"queued","tags":"ask:a1","hold":"ask:a1 (pending)","started":"2026-11-06T09:30:00Z","task":"t"}"#,
        )),
        ..Queue::default()
    };
    let rows = q.rows(at("2026-11-06T12:00:00Z"));
    let order: Vec<&str> = View::new::<QueueRow>("", "all", "", "")
        .apply(&rows)
        .iter()
        .map(|r| r.item.slug.as_str())
        .collect();
    assert_eq!(
        order,
        ["need", "long", "short", "q1", "q2", "new", "old"],
        "needs you, longest run, queued as agent-queue ordered them, newest done"
    );
}

#[test]
fn hash_is_the_start_order_of_the_queued_items_and_every_field_filters() {
    use crate::table::{Row, Val, View};
    let q = Queue {
        items: parse(concat!(
            // Held on another item: urgent and listed first, and still no place in the start order.
            r#"{"slug":"after","state":"queued","priority":"urgent","hold":"after first","from":"human","task":"t"}"#,
            "\n",
            r#"{"slug":"first","state":"queued","priority":"urgent","from":"board:apociseum:apo-120","row":"apociseum:apo-120","task":"apo-120: base UI screens"}"#,
            "\n",
            r#"{"slug":"second","state":"queued","priority":"low","from":"human","task":"Diversity p5"}"#,
            "\n",
            r#"{"slug":"ask","state":"queued","priority":"high","tags":"ask:pHqQtl=a","hold":"ask:pHqQtl (pending)","from":"item:x","task":"t"}"#,
            "\n",
            r#"{"slug":"run","state":"running","priority":"urgent","from":"human","task":"t"}"#,
        )),
        ..Queue::default()
    };
    let rows = q.rows(at("2026-11-06T12:00:00Z"));
    let get = |slug: &str, col: &str| {
        let r = rows.iter().find(|r| r.item.slug == slug).unwrap();
        match r.val(col) {
            Val::Text(t) => t,
            Val::Num(n) => n.to_string(),
            Val::None => "-".into(),
        }
    };
    let starts: Vec<(&str, Option<usize>)> = rows
        .iter()
        .map(|r| (r.item.slug.as_str(), r.start))
        .filter(|(_, n)| n.is_some())
        .collect();
    assert_eq!(starts, [("first", Some(1)), ("second", Some(2))]);
    assert_eq!(get("after", "state"), "held");
    assert_eq!(get("run", "#"), "-");
    let by_hash: Vec<&str> = View::new::<QueueRow>("", "", "#", "")
        .apply(&rows)
        .iter()
        .take(2)
        .map(|r| r.item.slug.as_str())
        .collect();
    assert_eq!(
        by_hash,
        ["first", "second"],
        "the first click on # reads what starts next"
    );
    let holds: Vec<String> = ["ask", "after", "first"]
        .iter()
        .map(|s| get(s, "hold"))
        .collect();
    assert_eq!(
        holds,
        ["ask pHqQtl", "after first", "-"],
        "a held item says what holds it, a ready one waits on nothing"
    );
    assert_eq!(get("first", "from"), "board");
    assert_eq!(get("ask", "from"), "item");
    assert_eq!(get("first", "row"), "apo-120");
    assert_eq!(get("first", "title"), "base UI screens");
    let first = rows.iter().find(|r| r.item.slug == "first").unwrap();
    assert_eq!(first.link("row"), Some(Link::to(Kind::Row, "apo-120")));
    let by_prio: Vec<&str> = View::new::<QueueRow>("", "", "priority", "")
        .apply(&rows)
        .iter()
        .map(|r| r.item.priority.as_str())
        .collect();
    assert_eq!(by_prio.first(), Some(&"urgent"));
    assert_eq!(by_prio.last(), Some(&"low"));
    let slugs = |q: &str, s: &str| -> Vec<String> {
        View::new::<QueueRow>(q, s, "", "")
            .apply(&rows)
            .iter()
            .map(|r| r.item.slug.clone())
            .collect()
    };
    assert_eq!(slugs("hold:ask", ""), ["ask"]);
    assert_eq!(slugs("from:board priority:urgent", ""), ["first"]);
    assert_eq!(slugs("", "ready"), ["first", "second"]);
    assert_eq!(slugs("", "held"), ["ask", "after"]);
    assert_eq!(
        slugs("pHqQtl", ""),
        ["ask"],
        "a bare word finds the ask by its id"
    );
    let facets = View::default().facets(&rows);
    let keys: Vec<&str> = facets.iter().map(|f| &*f.key).collect();
    assert_eq!(keys, ["project", "priority"], "the rest are search keys");
}

#[test]
fn an_old_section_id_opens_its_state_chip() {
    assert_eq!(section_chip("Waiting"), Some("needs you"));
    assert_eq!(section_chip("queued"), Some("ready"));
    // The Flow tab's sections before its one table.
    assert_eq!(section_chip("next"), Some("ready"));
    assert_eq!(section_chip("pr"), Some("on a PR"));
    assert_eq!(section_chip("stuck"), Some("stuck"));
    assert_eq!(section_chip("Running"), Some("running"));
    assert_eq!(section_chip("review"), Some("on a PR"));
    assert_eq!(section_chip("done"), Some("done"));
    assert_eq!(section_chip("table"), None, "a live section is no alias");
    for (_, chip) in SECTION_ALIASES {
        assert!(<QueueRow as crate::table::Row>::STATES.contains(&chip));
    }
}
#[test]
fn the_timeline_lists_each_stamp_with_minutes_since_the_one_before() {
    let items = parse(concat!(
        r#"{"slug":"a","state":"done","queued":"2026-11-06T09:00:00Z","ready":"2026-11-06T09:00:00Z","started":"2026-11-06T09:14:00Z","finished":"2026-11-06T10:00:00Z","merged":"abc123","task":"t"}"#,
        "\n",
        r#"{"slug":"b","state":"queued","task":"t"}"#,
    ));
    let t = items[0].timeline();
    let got: Vec<(&str, Option<i64>)> = t.iter().map(|s| (s.step, s.gap_min)).collect();
    assert_eq!(
        got,
        [
            ("queued", None),
            ("ready", Some(0)),
            ("started", Some(14)),
            ("finished", Some(46)),
            ("merged", None)
        ]
    );
    assert_eq!(t[4].sha.as_deref(), Some("abc123"));
    assert!(items[1].timeline().is_empty(), "no stamp, no step");
}

#[test]
fn a_cancelled_chip_lists_cancels_and_the_state_hover_says_who_and_why() {
    use crate::table::{Row, View};
    let q = Queue {
        items: parse(concat!(
            r#"{"slug":"a","state":"done","status":"cancelled","cancelled_by":"9fd0d2fd","cancel_why":"dead chain","finished":"2026-11-12T10:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"b","state":"done","status":"cancelled","finished":"2026-11-12T11:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"c","state":"done","status":"ok","finished":"2026-11-12T12:00:00Z","task":"t"}"#,
            "\n",
            r#"{"slug":"d","state":"queued","task":"t"}"#,
        )),
        ..Default::default()
    };
    let rows = q.rows(chrono::Utc::now());
    let slugs = |v: View| -> Vec<String> {
        v.summary(&rows)
            .0
            .iter()
            .map(|r| r.item.slug.clone())
            .collect()
    };
    assert_eq!(
        slugs(View::new::<QueueRow>("", "cancelled", "", "")),
        ["b", "a"],
        "newest first, and only the cancelled"
    );
    assert_eq!(
        slugs(View::new::<QueueRow>("", "done", "", "")).len(),
        0,
        "the done chip is done today, and these finished on 11-12"
    );
    let why = |slug: &str| {
        rows.iter()
            .find(|r| r.item.slug == slug)
            .and_then(|r| r.state_why())
    };
    assert_eq!(
        why("a").as_deref(),
        Some("cancelled by 9fd0d2fd: dead chain")
    );
    assert_eq!(
        why("b").as_deref(),
        Some("cancelled by an unrecorded canceller: no reason recorded"),
        "an old cancel says it is unrecorded, never a blank"
    );
    assert_eq!(why("c"), None, "a finish that ran says nothing");
    assert!(!rows
        .iter()
        .find(|r| r.item.slug == "c")
        .unwrap()
        .item
        .cancelled());
    assert!(<QueueRow as Row>::STATES.contains(&"cancelled"));
}

#[test]
fn an_unchanged_store_runs_list_and_stats_once_for_every_view() {
    let r = Rig::new("hit", true);
    r.touch("queue/queued/q.md", "x", 0);
    for _ in 0..3 {
        assert_eq!(list(&r, "all").unwrap().len(), 1);
        assert_eq!(list(&r, "active").unwrap().len(), 1);
        assert_eq!(list_since(&r, "all", &days_ago(2)).unwrap().len(), 1);
        assert_eq!(stats(&r).unwrap().since, "2026-11-21");
    }
    assert_eq!(r.runs(), 2, "one list and one stats run, not one per read");
}

#[test]
fn a_queue_change_reads_today_again_and_keeps_the_earlier_finished_days() {
    for shared in [false, true] {
        today_and_past_days(shared);
    }
}

/// The split read, on one thread or on two (`Runner::shared`, what `System` offers).
fn today_and_past_days(shared: bool) {
    let mut r = Rig::new(if shared { "past-shared" } else { "past" }, true);
    r.shared = shared;
    let old = days_ago(2);
    std::fs::create_dir_all(r.root.join("queue/done").join(&old)).unwrap();
    r.touch(&format!("queue/done/{old}/old.md"), "o", 0);
    let window = || list_since(&r, "all", &days_ago(DONE_DAYS - 1)).unwrap();
    let slugs = |items: Vec<Item>| items.into_iter().map(|i| i.slug).collect::<Vec<_>>();
    assert_eq!(
        slugs(window()),
        ["q", "old"],
        "today's read, then the earlier days' less today's"
    );
    assert_eq!(
        slugs(list(&r, "all").unwrap()),
        ["q"],
        "today's list holds no earlier day"
    );
    assert_eq!(r.runs(), 2);
    r.touch("queue/running/q.md", "y", 10);
    r.touch("boards/game/README.md", "- [ ] row", 20);
    window();
    assert_eq!(
        r.runs(),
        3,
        "a queue or board change reads today alone again"
    );
    r.touch(&format!("queue/done/{old}/old.md"), "o2", 30);
    window();
    assert_eq!(
        r.runs(),
        4,
        "a rewrite in an earlier day reads those days alone again"
    );
    window();
    assert_eq!(r.runs(), 4);
    r.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    r.touch("queue/queued/q.md", "z", 40);
    assert_eq!(
        list_since(&r, "all", &days_ago(DONE_DAYS - 1)).unwrap_err(),
        "agent-queue: store unreadable",
        "a failed read of today is the list's error, never the kept days alone"
    );
}

#[test]
fn a_lapse_alone_answers_the_kept_past_days_and_reads_them_again_off_the_caller() {
    let mut r = Rig::new("lapse", true);
    let again = Arc::new(Again {
        root: r.root.clone(),
        runs: Default::default(),
    });
    r.memo.background = Some(again.clone());
    r.memo.past_ttl = Duration::ZERO;
    let old = days_ago(2);
    std::fs::create_dir_all(r.root.join("queue/done").join(&old)).unwrap();
    r.touch(&format!("queue/done/{old}/old.md"), "o", 0);
    let task = || {
        let items = list_since(&r, "all", &days_ago(DONE_DAYS - 1)).unwrap();
        assert_eq!(
            items.iter().map(|i| i.slug.as_str()).collect::<Vec<_>>(),
            ["q", "old"]
        );
        items[1].item_text.clone()
    };
    let bg = || again.runs.load(std::sync::atomic::Ordering::SeqCst);
    assert_eq!(task(), "t", "a cold read is the caller's");
    assert_eq!((r.runs(), bg()), (2, 0));
    assert_eq!(task(), "t", "a lapse answers the kept days");
    r.memo.settle();
    assert_eq!(
        (r.runs(), bg()),
        (2, 1),
        "and reads them again on the background runner, not the caller's"
    );
    assert_eq!(task(), "again", "the background read replaced them");
    r.memo.settle();
    r.touch(&format!("queue/done/{old}/old.md"), "o2", 30);
    assert_eq!(
        task(),
        "t",
        "a changed day is read by the caller, as before"
    );
    assert_eq!(r.runs(), 3);
}

#[test]
fn the_same_reads_with_no_memo_run_every_time() {
    let r = Rig::new("control", false);
    r.touch("queue/queued/q.md", "x", 0);
    for _ in 0..3 {
        list(&r, "all").unwrap();
        stats(&r).unwrap();
    }
    assert_eq!(r.runs(), 6, "the negative control: no memo, a run per read");
}

#[test]
fn a_store_change_reads_the_list_again_and_keeps_the_stats() {
    let r = Rig::new("store", true);
    r.touch("queue/queued/q.md", "x", 0);
    list(&r, "all").unwrap();
    stats(&r).unwrap();
    assert_eq!(r.runs(), 2);
    r.touch("queue/running/q.md", "y", 10);
    list(&r, "all").unwrap();
    stats(&r).unwrap();
    assert_eq!(
        r.runs(),
        3,
        "an item that moved state is a new list; the week's stats stand for the TTL"
    );
}

#[test]
fn an_item_finished_today_reads_again() {
    let r = Rig::new("done", true);
    list(&r, "all").unwrap();
    assert_eq!(r.runs(), 1);
    let day = r.root.join("queue/done").join(days_ago(0));
    std::fs::create_dir_all(&day).unwrap();
    r.touch(&format!("queue/done/{}/d.md", days_ago(0)), "z", 5);
    list(&r, "all").unwrap();
    assert_eq!(r.runs(), 2);
}

#[test]
fn a_board_change_reads_again_because_the_sizes_come_from_it() {
    let r = Rig::new("board", true);
    list(&r, "all").unwrap();
    assert_eq!(r.runs(), 1);
    r.touch("boards/game/README.md", "- [ ] row", 10);
    list(&r, "all").unwrap();
    assert_eq!(r.runs(), 2, "a new sheet is a miss");
    r.touch("boards/game/README.md", "- [x] row", 20);
    list(&r, "all").unwrap();
    assert_eq!(r.runs(), 3, "an edited sheet is a miss");
    list(&r, "all").unwrap();
    assert_eq!(r.runs(), 3);
}

#[test]
fn a_held_memo_lists_once_per_ttl_however_many_writes_come_in() {
    let mut r = Rig::new("held", true);
    r.memo.hold();
    r.touch("queue/queued/q.md", "x", 0);
    assert_eq!(list(&r, "active").unwrap().len(), 1);
    assert_eq!(r.runs(), 1);
    for n in 1..=5u64 {
        r.touch("queue/running/q.md", &format!("w{n}"), 10 * n);
        r.touch("boards/game/README.md", &format!("- [ ] {n}"), 10 * n + 5);
        assert_eq!(list(&r, "active").unwrap().len(), 1);
    }
    assert_eq!(
        r.runs(),
        1,
        "store and board writes inside the TTL list nothing"
    );
    let left = r
        .memo
        .lapse_in()
        .expect("the kept list stands until its TTL");
    assert!(left > Duration::ZERO && left <= Duration::from_secs(3600));
    r.memo.ttl = Duration::ZERO;
    assert_eq!(r.memo.lapse_in(), None, "a lapsed list stands no longer");
    list(&r, "active").unwrap();
    assert_eq!(
        r.runs(),
        2,
        "once the TTL lapses the next read lists the writes"
    );
}

#[test]
fn forget_lets_the_next_held_read_list_the_writes_at_once() {
    let r = Rig::new("forget", true);
    r.memo.hold();
    list(&r, "active").unwrap();
    r.touch("queue/queued/q.md", "x", 10);
    list(&r, "active").unwrap();
    assert_eq!(r.runs(), 1);
    r.memo.forget();
    assert_eq!(r.memo.lapse_in(), None, "the next read lists");
    list(&r, "active").unwrap();
    assert_eq!(r.runs(), 2, "the hub's own write shows at once");
    list(&r, "active").unwrap();
    assert_eq!(r.runs(), 2, "the new list is current and kept");
    r.touch("queue/queued/q.md", "y", 20);
    list(&r, "active").unwrap();
    assert_eq!(
        r.runs(),
        2,
        "forget moves the key once: the memo holds again"
    );
    assert!(r.memo.lapse_in().is_some());
}

#[test]
fn an_unheld_memo_reports_nothing_held_and_reads_each_write() {
    let r = Rig::new("unheld", true);
    list(&r, "active").unwrap();
    r.touch("queue/queued/q.md", "x", 10);
    assert_eq!(
        r.memo.lapse_in(),
        None,
        "a caller that never held reads now"
    );
    list(&r, "active").unwrap();
    assert_eq!(r.runs(), 2);
}

#[test]
fn a_failed_read_is_shown_every_time_and_not_kept() {
    let r = Rig::new("err", true);
    r.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    for n in 1..=2 {
        assert_eq!(
            list(&r, "all").unwrap_err(),
            "agent-queue: store unreadable"
        );
        assert!(stats(&r).is_err());
        assert_eq!(r.runs(), 2 * n, "the error is not cached");
    }
    r.fail.store(false, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        list(&r, "all").unwrap().len(),
        1,
        "the next good read is served"
    );
}

#[test]
fn a_store_that_cannot_be_read_shows_agent_queues_error_not_the_kept_list() {
    let r = Rig::new("broken", true);
    list(&r, "all").unwrap();
    assert_eq!(r.runs(), 1);
    // A file where the store was: its listing fails, whoever runs it.
    std::fs::remove_dir_all(r.root.join("queue")).unwrap();
    std::fs::write(r.root.join("queue"), "").unwrap();
    r.fail.store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(
        list(&r, "all").unwrap_err(),
        "agent-queue: store unreadable"
    );
    assert_eq!(
        list(&r, "all").unwrap_err(),
        "agent-queue: store unreadable"
    );
    assert_eq!(
        r.runs(),
        3,
        "every read runs while the store cannot be read"
    );
}

#[test]
fn a_list_from_before_the_window_runs_agent_queue() {
    let r = Rig::new("old", true);
    list_since(&r, "all", &days_ago(DONE_DAYS + 3)).unwrap();
    list_since(&r, "all", &days_ago(DONE_DAYS + 3)).unwrap();
    assert_eq!(r.runs(), 2, "the memo holds only the window");
}

#[test]
fn a_done_list_from_the_memo_holds_only_finished_items() {
    let r = Rig::new("done-only", true);
    assert!(list_since(&r, "done", &days_ago(0)).unwrap().is_empty());
}

#[test]
fn list_and_stats_run_one_pair_for_the_hub_and_the_bar() {
    let r = Rig::new("pair", true);
    for _ in 0..4 {
        let (items, st) = list_and_stats(&r);
        assert_eq!((items.unwrap().len(), st.is_ok()), (1, true));
    }
    assert_eq!(r.runs(), 2);
}

#[test]
fn a_list_reads_today_alone_and_not_the_earlier_days() {
    let r = Rig::new("active-today", true);
    let old = days_ago(2);
    std::fs::create_dir_all(r.root.join("queue/done").join(&old)).unwrap();
    r.touch(&format!("queue/done/{old}/old.md"), "o", 0);
    for state in ["all", "active", "queued", "running", "review"] {
        list(&r, state).unwrap();
    }
    assert_eq!(
        r.runs(),
        1,
        "today holds every active item and today's finished ones, so a cold hub reader runs one \
         list and waits on no earlier day (ar-8853, ar-9438)"
    );
    list_since(&r, "all", &days_ago(DONE_DAYS - 1)).unwrap();
    assert_eq!(
        r.runs(),
        2,
        "the window reads the earlier days, and today once"
    );
}

#[test]
fn a_one_state_list_comes_from_the_memo_with_only_that_states_items() {
    let r = Rig::new("one-state", true);
    for _ in 0..3 {
        assert_eq!(list(&r, "queued").unwrap().len(), 1);
        for other in ["running", "review"] {
            assert!(list(&r, other).unwrap().is_empty(), "{other}");
        }
    }
    assert_eq!(
        r.runs(),
        1,
        "every state is picked from one memo list (ar-6913)"
    );
}
