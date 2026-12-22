use super::*;

#[test]
fn the_projects_tab_lists_cards_then_opens_one_projects_rows_under_its_card() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    assert_eq!(
        Tab::parse("board"),
        Some(Tab::Tasks),
        "every project's rows are Tasks'"
    );
    // Projects is the fourth tab on the bar, so 4 opens it.
    a.handle(key('4'));
    assert_eq!(a.tab, Tab::Projects);
    let s = screen(&mut a, 140, 30);
    let bar = s.lines().next().unwrap();
    assert!(bar.contains("4 Projects") && !bar.contains("Fleet"), "{s}");
    assert!(s.contains("Reading notes projects..."), "{s}");
    settle(&mut a, &rx);
    assert!(screen(&mut a, 140, 30).contains("notes projects --stats --json"));

    a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
    a.handle(Msg::Projects(Box::new(loaded())));
    let s = screen(&mut a, 140, 30);
    let at = |t: &str| s.find(t).unwrap_or_else(|| panic!("{t} missing:\n{s}"));
    assert!(
        at("[Projects] Sprints 0  Deliverables") < at("PROJECT "),
        "{s}"
    );
    assert!(
        at("demo  ") < at("garden  "),
        "by name when none is in flight"
    );
    assert!(s.contains("1/4"), "the window, delivered of committed: {s}");
    assert!(!s.lines().last().unwrap().contains("a board"), "{s}");

    // The card's numbers stay on top of its rows.
    let ran = |f: &Fake| f.0.lock().unwrap().join("\n");
    // The Deliverables section reads every project's epics; only the opened card reads its own.
    assert!(
        !ran(&fake).contains("--project"),
        "the list reads no page: {}",
        ran(&fake)
    );
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(a.tv.project, Some(("bnb".into(), "demo".into())));
    // Opening it reads its page once, in a worker; it draws as heads with counts, f opens them.
    assert!(screen(&mut a, 140, 30).contains("reading the page..."));
    loop {
        match rx.recv().unwrap() {
            Msg::ProjPage(pg) => {
                assert_eq!(pg.project, "demo");
                a.handle(Msg::ProjPage(pg));
                break;
            }
            m => a.handle(m),
        }
    }
    assert!(ran(&fake).contains("fleet-bench epics --json --project demo"));
    let s = screen(&mut a, 140, 40);
    assert!(s.contains("NEEDS YOU") && s.contains("[Overview"), "{s}");
    assert!(
        !s.contains("BOARD  "),
        "the rows wait for their inner tab:\n{s}"
    );
    // Only Rows reads the board: Overview draws while it is read.
    let board = a.tasks.take();
    let s = screen(&mut a, 140, 40);
    assert!(
        s.contains("NEEDS YOU") && !s.contains("Reading notes board"),
        "{s}"
    );
    a.tasks = board;
    assert!(
        s.lines().last().unwrap().contains("<- -> inner tabs"),
        "{s}"
    );
    a.handle(key('x'));
    assert!(a.tv.prompt.is_none(), "row keys do nothing off Rows");
    a.handle(arrow(KeyCode::Right));
    a.handle(arrow(KeyCode::Right));
    assert_eq!(a.pv.inner, "rows", "Right steps Overview, Sprint, Board");
    let s = screen(&mut a, 140, 30);
    assert!(
        at_line(&s, "Projects > demo  bnb, alpha") < at_line(&s, "BOARD  1 row on mine"),
        "a project's rows open on mine, demo's one human task: {s}"
    );
    assert!(!s.contains("water the beds"), "only demo's rows:\n{s}");
    assert!(s.lines().last().unwrap().contains("t/T tag"), "{s}");
    // The selected row in full sits under the rows, above the keys.
    assert!(
        at_line(&s, "BOARD  ") < at_line(&s, "no id  bnb/demo  human  v0.1.0  open  urgent"),
        "{s}"
    );
    assert!(
        at_line(&s, "sheet  /v/bnb/demo/human.md:0") < s.lines().count() - 1,
        "{s}"
    );

    a.handle(key('q'));
    assert!(a.quit, "q quits with no prompt open");
    a.quit = false;
    a.handle(key('x'));
    for c in "stale".chars() {
        a.handle(key(c));
    }
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(a.tv.running.as_deref(), Some("drop in bnb/demo"));
    loop {
        match rx.recv().unwrap() {
            Msg::TasksActed(r) => {
                a.handle(Msg::TasksActed(r));
                break;
            }
            m => a.handle(m),
        }
    }
    assert_eq!(a.tv.said, Some(Ok("drop in bnb/demo: done".into())));
    let ran = fake.0.lock().unwrap().clone();
    assert!(
        ran.contains(
            &"notes ptask demo --profile bnb --exact drop --why=stale -- - [ ] fix the menu"
                .to_string()
        ),
        "{ran:?}"
    );

    // Esc clears what is said first, then goes back to the cards on the card it opened.
    let esc = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc)));
    a.handle(esc());
    assert!(a.pv.open && a.tv.said.is_none());
    a.handle(esc());
    assert!(!a.pv.open);
    assert_eq!(a.pv.table.sel, 0);

    // `hub tab projects garden` opens garden's rows, on a hub that has read its queue.
    a.handle(Msg::Queue(Box::new(long_queue(1))));
    a.handle(Msg::Tab(Tab::Projects, Some("garden".into())));
    assert_eq!(a.tv.project, Some(("personal".into(), "garden".into())));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Tab))));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::BackTab))));
    assert_eq!(a.tab, Tab::Projects, "the last tab");
}

#[test]
fn only_an_item_file_under_the_queue_dir_is_a_queue_change() {
    let d = Path::new("/q");
    assert!(is_queue_file(d, Path::new("/q/queued/fix-it.md")));
    assert!(is_queue_file(d, Path::new("/q/done/2026-11-03/fix-it.md")));
    assert!(!is_queue_file(d, Path::new("/q/queued/.fix-it.tmp")));
    assert!(!is_queue_file(d, Path::new("/elsewhere/queued/fix-it.md")));
}

/// A session asked for before the feed has it stays wanted through a feed without it, and is
/// dropped once the page moves on.
#[test]
fn a_session_asked_for_before_the_feed_has_it_stays_wanted_until_the_page_moves_on() {
    let mut a = app(Tab::Home);
    a.boards = Some(boards());
    a.follow(&hub_core::links::Link::to(
        hub_core::links::Kind::Session,
        "lab/dotfiles-agent-3:2",
    ));
    a.handle(Msg::SessionFeed(Box::default()));
    assert!(!a.controls.open && a.session_want.is_some());
    a.handle(key(Tab::Home.digit()));
    a.controls.set(crate::controls::tests::fixture());
    a.handle(Msg::SessionFeed(Box::default()));
    assert!(!a.controls.open && a.session_want.is_none());
}

#[test]
fn home_says_nothing_about_proposals_before_the_read_answers() {
    let mut a = app(Tab::Home);
    let s = screen(&mut a, 120, 44);
    assert!(
        s.contains("PROPOSALS  reading") && !s.contains("nothing proposed"),
        "{s}"
    );
    a.proposals = Some(Ok(vec![]));
    assert!(screen(&mut a, 120, 44).contains("nothing proposed"));
}

#[test]
fn home_shows_proposals_and_enter_opens_the_table_and_the_record() {
    let mut a = app(Tab::Home);
    a.proposals = Some(Ok(vec![proposal("aa", "dream"), proposal("bb", "ci")]));
    let s = screen(&mut a, 120, 46);
    assert!(
        s.contains("PROPOSALS (2 from 2 streams)") && s.contains("STREAM") && !s.contains("Do aa"),
        "one row per stream, the records open on Enter: {s}"
    );
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char('j')))));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    let s = screen(&mut a, 120, 40);
    assert!(s.contains("STREAM") && s.contains("a accept"), "{s}");
    assert!(s.contains("accept runs") && s.contains("Do bb"), "{s}");
    // Esc steps out one level at a time.
    for _ in 0..2 {
        a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    }
    assert!(!a.prv.open && !a.prv.detail);
}

#[test]
fn table_keys_on_home_drive_needs_you_and_only_enter_opens_proposals() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    a.proposals = Some(Ok(vec![proposal("aa", "dream")]));
    let key = |a: &mut App, c| a.handle(Msg::Input(Event::Key(KeyEvent::from(c))));
    for c in ['s', 'f', '/', 'u'] {
        key(&mut a, KeyCode::Char(c));
    }
    // A letter is typed into the query, not taken as a key.
    assert_eq!(a.hv.needs.typing.as_deref(), Some("u"));
    key(&mut a, KeyCode::Enter);
    assert!(!a.prv.open && a.prv.table.is_default() && !a.hv.needs.is_default());
    // Esc clears the Needs you view first; Enter then opens the proposals table.
    key(&mut a, KeyCode::Esc);
    assert!(a.hv.needs.is_default() && !a.prv.open);
    key(&mut a, KeyCode::Enter);
    assert!(a.prv.open);
}

#[test]
fn the_home_hint_offers_enter_only_with_something_proposed() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    assert!(!a.hints().contains("Enter proposals"));
    a.proposals = Some(Ok(vec![proposal("aa", "dream")]));
    assert!(a.hints().contains("Enter proposals"));
}

#[test]
fn a_and_d_decide_the_selected_proposal_only() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.proposals = Some(Ok(vec![proposal("aa", "dream"), proposal("bb", "ci")]));
    // Closed, a and d are nobody's: nothing is decided from the page.
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char('a')))));
    a.prv.open = true;
    for c in ['j', 'a', 'd'] {
        a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char(c)))));
    }
    let mut answers = 0;
    while answers < 2 {
        if let Msg::ProposalActed(r) = rx.recv().unwrap() {
            assert!(r.is_ok());
            answers += 1;
        }
    }
    let calls = fake.0.lock().unwrap();
    let decided: Vec<_> = calls.iter().filter(|c| !c.contains("list")).collect();
    assert_eq!(decided.len(), 2, "{calls:?}");
    assert!(
        decided.iter().any(|c| *c == "agent-propose accept bb"),
        "{calls:?}"
    );
    assert!(
        decided.iter().any(|c| *c == "agent-propose reject bb"),
        "{calls:?}"
    );
}

#[test]
fn f_on_home_queues_the_next_bad_area_once_through_agent_queue() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.night = Some(hub_core::briefing::Night {
        rows: vec![hub_core::briefing::NightRow {
            area: hub_core::briefing::Area {
                name: "Nightly",
                level: hub_core::briefing::Level::Bad,
                line: hub_core::display::Shown::note("red"),
                details: vec![],
                link: "#infra",
            },
            fix: Some(hub_core::briefing::Fix {
                project: "agent-runtime",
                item_text: "Fix the nightly".into(),
                queue_item: None,
            }),
        }],
        ..Default::default()
    });
    for _ in 0..2 {
        a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char('F')))));
    }
    loop {
        if let Msg::FixQueued(name, r) = rx.recv().unwrap() {
            assert_eq!(name, "Nightly");
            assert!(r.is_ok(), "{r:?}");
            a.handle(Msg::FixQueued(name, r));
            break;
        }
    }
    let calls = fake.0.lock().unwrap();
    let added: Vec<_> = calls.iter().filter(|c| c.contains(" add ")).collect();
    assert_eq!(
            added,
            ["agent-queue add --from human --project agent-runtime --mode oneshot --priority high -- Fix the nightly"],
            "the second F finds it in flight: {calls:?}"
        );
    drop(calls);
    assert!(matches!(a.fixes.get("Nightly"), Some(Some(Ok(_)))));
}

#[test]
fn home_draws_what_needs_you_and_green_collapses() {
    let mut a = app(Tab::Home);
    a.infra = Some(board::tests::fixture());
    let s = screen(&mut a, 120, 40);
    let first = s.lines().next().unwrap();
    assert!(
        first.contains("2 Home") && first.contains(" 9 ") && first.contains(" RED"),
        "{s}"
    );
    let at = |t: &str| s.find(t).unwrap_or_else(|| panic!("{t} missing: {s}"));
    // Home draws no status card: they are the Overview's.
    for card in ["HEALTH", "BOARD  ", "PROJECTS  "] {
        assert!(!s.contains(card), "{card}: {s}");
    }
    // cc:red_now is agent work: Home routes it to Alerts, so Needs you does not list it (ar-4018).
    assert!(!s.contains("watch gateway-errors"), "{s}");
    assert!(!s.contains("NEEDS YOU (1)"), "{s}");
    assert!(at("NEEDS YOU") < at("SINCE LAST NIGHT"), "{s}");
    let chip = format!("ci {}", hub_core::home::Level::Nodata.word());
    assert!(!s.contains(&chip), "the health chips are Alerts': {s}");
    assert!(!s.contains("MACHINES"), "the machinery is Infra's: {s}");
    assert!(s.lines().last().unwrap().contains("r refresh"));
}

#[test]
fn a_retired_tab_name_opens_its_new_home() {
    assert_eq!(Tab::parse("overview"), Some(Tab::Overview));
    assert_eq!(Tab::parse("waiting"), Some(Tab::Home));
    assert_eq!(Tab::parse("ci"), Some(Tab::Infra));
    assert_eq!(Tab::parse("machines"), Some(Tab::Infra));
    assert_eq!(Tab::parse("jobs"), Some(Tab::Infra));
    assert_eq!(Tab::parse("forecast"), Some(Tab::Sessions));
    assert_eq!(Tab::parse("today"), Some(Tab::Log));
    assert_eq!(Tab::parse("history"), Some(Tab::Log));
    assert_eq!(Tab::parse("actions"), Some(Tab::Log));
    assert_eq!(Tab::parse("watch"), Some(Tab::Sessions));
    assert_eq!(Tab::parse("shepherd"), Some(Tab::Sessions));
}

#[test]
fn the_tabs_are_the_layout_and_each_digit_its_place() {
    // docs/dashboards.md rule 8: both surfaces list hub_core::layout's tabs in its order,
    // and the digits follow that order along the number row, 1 for the first, 0 the tenth;
    // a tab past the tenth has none, and Tab reaches it.
    let titles: Vec<&str> = Tab::ALL.iter().map(|t| t.title()).collect();
    let layout: Vec<&str> = hub_core::layout::TABS.iter().map(|t| t.title).collect();
    assert_eq!(titles, layout);
    // The bar is the layout less OFF_BAR (Daily, which only agent-web shows); the digits
    // follow it.
    let shown: Vec<&str> = Tab::SHOWN.iter().map(|t| t.title()).collect();
    let bar: Vec<&str> = hub_core::layout::TABS
        .iter()
        .filter(|t| !hub_core::layout::OFF_BAR.contains(&t.id))
        .map(|t| t.title)
        .collect();
    assert_eq!(shown, bar);
    for (i, t) in Tab::SHOWN.iter().enumerate() {
        let id = hub_core::layout::TABS
            .iter()
            .find(|l| l.title == t.title())
            .unwrap()
            .id;
        if i >= 10 {
            assert_eq!((t.digit(), hub_core::layout::bar_digit(id)), (' ', None));
            continue;
        }
        let d = char::from_digit((i as u32 + 1) % 10, 10).unwrap();
        assert_eq!((t.digit(), Tab::by_digit(d)), (d, Some(*t)));
        assert_eq!(
            hub_core::layout::bar_digit(id),
            d.to_digit(10).map(|n| n as usize),
            "the badges name this digit"
        );
    }
    // Alerts leads the ops site's tabs and takes the tenth digit; the rest are past it: Tab reaches them.
    assert_eq!((Tab::Overview.digit(), Tab::Settings.digit()), ('1', '9'));
    assert_eq!(
        (
            Tab::Alerts.digit(),
            Tab::Infra.digit(),
            Tab::Schedules.digit(),
            Tab::by_digit('0')
        ),
        ('0', ' ', ' ', Some(Tab::Alerts))
    );
    assert_eq!(Tab::Daily.digit(), ' ');
    assert_eq!(Tab::by_digit('3'), Some(Tab::Reports));
    assert_eq!(Tab::by_digit('7'), Some(Tab::Log));
}

#[test]
fn the_reports_tab_reads_on_entering_and_left_right_step_today_archive_and_rundowns() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    a.runner = Arc::new(Fake::default());
    let right = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right)));
    a.handle(Msg::Tab(Tab::Reports, None));
    let loading = a
        .page_lines(80)
        .iter()
        .map(crate::fit::plain)
        .collect::<Vec<_>>();
    assert!(
        loading[0].contains("Today") && loading[0].contains("Archive"),
        "{loading:?}"
    );
    assert!(loading[1].contains("Reading the reports..."), "{loading:?}");
    // The fake lists nothing: the read answers an empty tab, not an error.
    let first = rx.recv().unwrap();
    assert!(matches!(first, Msg::Reports(_)), "entering reads the list");
    a.handle(first);
    let s = screen(&mut a, 100, 20);
    assert!(s.contains("[Today] Archive"), "Today opens first: {s}");
    assert!(s.contains("REPORTS  0 unread  0 needs you"), "{s}");
    a.handle(right());
    assert_eq!(a.on.reports, "archive");
    assert!(screen(&mut a, 100, 20).contains("Nothing archived yet."));
    a.handle(right());
    assert_eq!(a.on.reports, "rundowns");
    a.handle(right());
    assert_eq!(a.on.reports, "today", "it wraps");
    // A request names the inner tab: a past day is Archive's.
    a.handle(Msg::Tab(Tab::Reports, Some("2020-01-02".into())));
    assert_eq!(a.on.reports, "archive");
    let (t, q) = crate::tabreq::parse("reports archive").unwrap();
    assert_eq!((t, q.as_deref()), (Tab::Reports, Some("archive")));
    // The tab has no digit of its own to hide: it is the bar's third.
    assert_eq!(Tab::by_digit('3'), Some(Tab::Reports));
}

#[test]
fn left_and_right_step_the_settings_inner_tabs_and_hub_tab_names_one() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    a.runner = Arc::new(Fake::default());
    let key = |c| Msg::Input(Event::Key(KeyEvent::from(c)));
    let strip = |a: &mut App| crate::fit::plain(&a.page_lines(120)[0]);
    a.handle(Msg::Tab(Tab::Settings, None));
    assert!(strip(&mut a).contains("[Fleet]"), "Fleet opens first");
    a.handle(key(KeyCode::Right));
    assert_eq!(a.on.settings, "bars", "the KPI bars follow Fleet");
    assert!(strip(&mut a).contains("[Bars]"));
    a.handle(key(KeyCode::Right));
    assert_eq!(
        a.on.settings, "switches",
        "Intake and Projects moved to Flow"
    );
    assert!(strip(&mut a).contains("[Switches]") && !strip(&mut a).contains("Projects"));
    for _ in 0..2 {
        a.handle(key(KeyCode::Left));
    }
    assert_eq!(a.on.settings, "fleet");
    a.handle(key(KeyCode::Left));
    assert_eq!(
        a.on.settings, "switches",
        "Left wraps from Fleet; Watches is Alerts' now"
    );
    a.handle(Msg::Tab(Tab::Settings, Some("bars".into())));
    assert_eq!(a.on.settings, "bars");
    // A request names the inner tab; a word naming none leaves it as it is.
    a.handle(Msg::Tab(Tab::Settings, Some("switches".into())));
    assert_eq!(a.on.settings, "switches");
    a.handle(Msg::Tab(Tab::Settings, Some("nope".into())));
    assert_eq!(a.on.settings, "switches");
    // negative control: the keys are Settings' only on Settings
    a.handle(Msg::Tab(Tab::Reports, None));
    a.handle(key(KeyCode::Right));
    assert_eq!(a.on.settings, "switches");
}

#[test]
fn settings_table_keys_go_to_the_table_before_the_inner_tabs_and_a_new_view_scrolls_to_top() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    a.runner = Arc::new(Fake::default());
    let key = |c| Msg::Input(Event::Key(KeyEvent::from(c)));
    a.handle(Msg::Tab(Tab::Settings, None));
    a.handle(key(KeyCode::Char('/')));
    a.handle(key(KeyCode::Right));
    assert_eq!(
        a.on.settings, "fleet",
        "Right is the query's while one is typed"
    );
    a.handle(key(KeyCode::Char('x')));
    a.scroll = 7;
    a.handle(key(KeyCode::Enter));
    assert_eq!(a.on.tables.fleet.view.q, "x");
    assert_eq!(a.scroll, 0, "a new view starts at the top");
    a.handle(key(KeyCode::Right));
    assert_eq!(
        a.on.settings, "bars",
        "with no query typed, Right steps the inner tab"
    );
    assert!(
        a.on.tables.bars.view.q.is_empty(),
        "each table keeps its own view"
    );
}

#[test]
fn the_daily_tab_reads_today_then_steps_a_day_with_its_keys() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    // Focus was Daily's name; the Outbox tab is Daily's outbox view (hub_core::layout).
    for n in ["daily", "Daily", "focus", "outbox"] {
        assert_eq!(Tab::parse(n), Some(Tab::Daily), "{n}");
    }
    a.handle(Msg::Tab(Tab::Daily, None));
    // The fake answers nothing, so the read fails, and says why.
    let first = rx.recv().unwrap();
    a.handle(first);
    assert!(
        screen(&mut a, 100, 20).contains("notes show --json"),
        "the error is drawn"
    );
    let note = hub_core::focus::Note {
        exists: true,
        date: Some("2026-11-05".into()),
        prev_target: Some("2026-11-04".into()),
        body_md: "## Focus\n### Urgent\n- [ ] fix the menu\n".into(),
        ..Default::default()
    };
    a.handle(Msg::Focus(Box::new(Ok(hub_core::focus::build(note)))));
    let s = screen(&mut a, 100, 20);
    assert!(
        s.contains("DAILY 2026-11-05  1 open, 0 done  o outbox") && s.contains("[ ] fix the menu"),
        "{s}"
    );
    a.handle(key('['));
    assert_eq!(a.focus_day.as_deref(), Some("2026-11-04"));
    // Each answer is handled, as the loop would, so the read is free for the next key.
    let m = rx.recv().unwrap();
    a.handle(m);
    a.handle(key('t'));
    assert_eq!(a.focus_day, None);
    let m = rx.recv().unwrap();
    a.handle(m);
    let ran = fake.0.lock().unwrap().clone();
    assert_eq!(
        ran,
        [
            "notes show --json -- daily",
            "notes show --json -- daily:2026-11-04",
            "notes show --json -- daily"
        ]
    );
}

#[test]
fn o_on_daily_toggles_the_outbox_and_hub_tab_outbox_opens_it() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    a.runner = Arc::new(Fake::default());
    let esc = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc)));
    // Each read is answered, as the loop would, so the next one is free.
    let answer = |a: &mut App| {
        let m = rx.recv().unwrap();
        a.handle(m);
    };
    a.handle(Msg::Tab(Tab::Daily, None));
    answer(&mut a);
    assert!(!a.daily_outbox, "Daily opens on the note");
    assert!(screen(&mut a, 120, 20).contains("o outbox"));
    a.handle(key('o'));
    answer(&mut a);
    assert!(a.daily_outbox);
    let doc = hub_core::outbox::Doc {
        path: "/vault/outbox.md".into(),
        body_md: "- call the vet\n".into(),
        waiting: 1,
        ..Default::default()
    };
    a.handle(Msg::Outbox(Box::new(Ok(hub_core::outbox::View {
        doc,
        ..Default::default()
    }))));
    let s = screen(&mut a, 120, 20);
    assert_eq!(a.tab, Tab::Daily, "{s}");
    assert!(
        top(&s).starts_with("OUTBOX  1 waiting") && s.contains("- call the vet"),
        "{s}"
    );
    assert!(s.lines().last().unwrap().contains("o/Esc the note"), "{s}");
    // Esc goes back to the note, even in a popup, and `o` toggles both ways.
    a.popup = true;
    a.handle(esc());
    answer(&mut a);
    assert!(!a.daily_outbox && !a.quit);
    a.handle(key('o'));
    answer(&mut a);
    a.handle(key('o'));
    answer(&mut a);
    assert!(!a.daily_outbox);
    // `hub --tab outbox` lands on Daily's outbox; `focus` on the note.
    let (t, q) = crate::tabreq::parse("outbox").unwrap();
    assert_eq!((t, q.as_deref()), (Tab::Daily, Some("outbox")));
    a.handle(Msg::Tab(Tab::Home, None));
    a.handle(Msg::Tab(t, q));
    answer(&mut a);
    answer(&mut a);
    assert!(a.tab == Tab::Daily && a.daily_outbox);
    let (t, q) = crate::tabreq::parse("focus").unwrap();
    a.handle(Msg::Tab(t, q));
    answer(&mut a);
    assert!(a.tab == Tab::Daily && !a.daily_outbox);
}

#[test]
fn a_runner_picked_under_a_wrapped_legend_stays_on_screen() {
    // The legend and the chips wrap onto several lines in a narrow pane; the row j and k
    // pick is the one the page names, so it never scrolls out of view.
    let mut f = fleettab::tests::fixture();
    f.legend = (0..8)
        .map(|i| hub_core::display::Shown::note(&format!("kind{i} means a long thing")))
        .collect();
    let one = f.who[0].clone();
    f.who = (0..30)
        .map(|i| hub_core::fleet::who::Who {
            who: format!("runner-{i:02}"),
            ..one.clone()
        })
        .collect();
    let mut a = runners_app();
    a.handle(Msg::Fleet(Box::new(f)));
    let _ = screen(&mut a, 60, 16);
    for _ in 0..29 {
        press(&mut a, KeyCode::Char('j'));
    }
    let s = screen(&mut a, 60, 16);
    assert_eq!(a.fleet_table.sel, 29);
    assert!(s.contains("runner-29"), "{s}");
    for _ in 0..29 {
        press(&mut a, KeyCode::Char('k'));
    }
    let s = screen(&mut a, 60, 16);
    assert!(s.contains("runner-00"), "{s}");
}

#[test]
fn the_fleet_keys_query_the_table_and_esc_clears_them() {
    let key = |c| Msg::Input(Event::Key(KeyEvent::from(c)));
    let ch = |c| key(KeyCode::Char(c));
    let mut a = runners_app();
    a.handle(Msg::Fleet(Box::new(fleettab::tests::fixture())));
    let s = screen(&mut a, 160, 40);
    assert!(
        s.contains("all 3") && s.contains("j/k pick  Enter open"),
        "{s}"
    );

    // Typing keeps its letters, even the page's own keys, and applies on Enter.
    a.handle(ch('/'));
    assert!(screen(&mut a, 160, 40).contains("type a query"));
    for c in "idle".chars() {
        a.handle(ch(c));
    }
    a.handle(key(KeyCode::Enter));
    let s = screen(&mut a, 160, 40);
    assert!(
        s.contains("/idle") && s.contains("idle-one") && !s.contains("dream"),
        "{s}"
    );
    assert!(a.fleet_table.typing.is_none() && a.sessions_inner == "runners");

    // A search that hits nothing says so, and Esc brings every row back.
    a.handle(ch('x'));
    a.handle(ch('/'));
    a.handle(ch('z'));
    a.handle(key(KeyCode::Enter));
    assert!(screen(&mut a, 160, 40).contains("No runner matches"));
    a.handle(key(KeyCode::Esc));
    assert!(a.fleet_table.is_default());
    assert!(screen(&mut a, 160, 40).contains("dream"));

    // f steps the chips: the kinds (lead first), then the states (held leads them); s the sort.
    a.handle(ch('f'));
    assert_eq!(a.fleet_table.view.state, "lead");
    let s = screen(&mut a, 160, 40);
    assert!(s.contains("dream") && !s.contains("idle-one"), "{s}");
    for _ in 0..5 {
        a.handle(ch('f'));
    }
    assert_eq!(a.fleet_table.view.state, "held");
    a.handle(ch('f'));
    assert_eq!(a.fleet_table.view.state, "failed");
    let s = screen(&mut a, 160, 40);
    assert!(s.contains("dream") && !s.contains("idle-one"), "{s}");
    a.handle(ch('x'));
    a.handle(ch('s'));
    assert_eq!(a.fleet_table.view.sort, "kind");
}

#[test]
fn fleet_lands_on_sessions_runners_and_a_moved_section_opens_on_costs() {
    let mut a = app(Tab::Home);
    a.fleet_read.busy = true;
    a.forecast_read.busy = true;
    let (t, q) = crate::tabreq::parse("fleet").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!((a.tab, a.sessions_inner), (Tab::Sessions, "runners"));
    let s = screen(&mut a, 160, 40);
    assert!(
        s.contains("[Runners]") && s.contains("Reading the runners..."),
        "{s}"
    );
    a.handle(Msg::Fleet(Box::new(fleettab::tests::fixture())));
    let s = screen(&mut a, 160, 40);
    let bar = s.lines().next().unwrap();
    assert!(bar.contains("6 Sessions") && !bar.contains("Fleet"), "{s}");
    assert!(s.contains("RUNNERS  3 of 3 rows"), "{s}");
    assert!(
        !s.contains("WHERE THE TOKENS GO"),
        "tokens are Costs' now\n{s}"
    );
    a.fleet_runner_read.busy = true;
    let (t, q) = crate::tabreq::parse("fleet inbox-triage").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(
        (a.tab, a.sessions_inner, a.fleet_page.as_deref()),
        (Tab::Sessions, "runners", Some("inbox-triage"))
    );
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(a.fleet_page.is_none());
    a.costs_read.busy = true;
    let (t, q) = crate::tabreq::parse("fleet accounts").unwrap();
    a.handle(Msg::Tab(t, q));
    assert!(a.fleet_page.is_none());
    assert_eq!((a.tab, a.seek), (Tab::Costs, Some("burn")));
}

#[test]
fn sessions_inner_tabs_step_and_each_reads_only_while_shown() {
    let press = |a: &mut App, c| a.handle(Msg::Input(Event::Key(KeyEvent::from(c))));
    let mut a = app(Tab::Sessions);
    a.forecast_read.busy = true;
    a.fleet_read.busy = true;
    a.shepherd_pass.read.busy = true;
    a.polls.lanes.read.busy = true;
    assert_eq!(a.sessions_inner, "sessions");
    assert!(screen(&mut a, 160, 20).contains("[Sessions]"));
    // Negative control: on the Sessions inner tab an agentctl or ledger event reads nothing.
    a.handle(Msg::Files);
    a.handle(Msg::ShepherdFiles);
    assert!(!a.fleet_read.again && !a.shepherd_pass.read.again);
    press(&mut a, KeyCode::Right);
    assert_eq!(a.sessions_inner, "runners");
    assert!(a.fleet_read.again, "showing Runners reads the fleet");
    a.fleet_read.again = false;
    a.handle(Msg::Files);
    assert!(
        a.fleet_read.again,
        "an agentctl event re-reads it while shown"
    );
    a.handle(Msg::ShepherdFiles);
    assert!(!a.shepherd_pass.read.again, "Shepherd is not shown");
    press(&mut a, KeyCode::Right);
    assert_eq!(a.sessions_inner, "shepherd");
    assert!(
        a.shepherd_pass.read.again,
        "showing Shepherd reads its ledger"
    );
    a.fleet_read.again = false;
    a.shepherd_pass.read.again = false;
    a.handle(Msg::Files);
    assert!(!a.fleet_read.again, "Runners is not shown");
    a.handle(Msg::ShepherdFiles);
    assert!(a.shepherd_pass.read.again);
    a.handle(Msg::Shepherd(Box::default()));
    let s = screen(&mut a, 160, 20);
    assert!(
        s.contains("[Shepherd]") && s.contains("Nothing due."),
        "{s}"
    );
    assert!(!a.polls.lanes.read.again, "Lanes is not shown");
    press(&mut a, KeyCode::Right);
    assert_eq!(a.sessions_inner, "lanes");
    assert!(a.polls.lanes.read.again, "showing Lanes reads fleet-bench");
    // Right wraps to Sessions, Left goes back.
    press(&mut a, KeyCode::Right);
    assert_eq!(a.sessions_inner, "sessions");
    press(&mut a, KeyCode::Left);
    assert_eq!(a.sessions_inner, "lanes");
    // `hub tab 'sessions runners'` and `'sessions shepherd'` select the inner tab.
    a.handle(Msg::Tab(Tab::Sessions, Some("runners".into())));
    assert_eq!(a.sessions_inner, "runners");
    let (t, q) = crate::tabreq::parse("sessions shepherd").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(a.sessions_inner, "shepherd");
}

#[test]
fn left_and_right_switch_inner_tabs_only_from_a_list() {
    let press = |a: &mut App, c| a.handle(Msg::Input(Event::Key(KeyEvent::from(c))));
    let mut a = app(Tab::Sessions);
    a.forecast_read.busy = true;
    a.fleet_read.busy = true;
    a.shepherd_pass.read.busy = true;
    // A session's detail open: the arrows stay on it.
    a.controls.open = true;
    press(&mut a, KeyCode::Right);
    assert_eq!((a.sessions_inner, a.controls.open), ("sessions", true));
    // A typed query: the arrows are the input's.
    a.controls.open = false;
    press(&mut a, KeyCode::Char('/'));
    assert!(a.controls.table.typing.is_some());
    press(&mut a, KeyCode::Left);
    assert_eq!(a.sessions_inner, "sessions");
    press(&mut a, KeyCode::Esc);
    // A runner's page open: the arrows stay on it.
    a.sessions_go("runners");
    a.fleet_page = Some("shepherd".into());
    press(&mut a, KeyCode::Right);
    assert_eq!(
        (a.sessions_inner, a.fleet_page.as_deref()),
        ("runners", Some("shepherd"))
    );
    // Negative control: from the Runners list they step.
    a.fleet_page = None;
    press(&mut a, KeyCode::Right);
    assert_eq!(a.sessions_inner, "shepherd");
}

#[test]
fn the_session_table_says_who_started_each_session() {
    let mut a = app(Tab::Sessions);
    a.handle(Msg::Boards(Box::new(boards())));
    let s = screen(&mut a, 240, 40);
    let head = s.lines().find(|l| l.contains("STAGE")).unwrap_or_default();
    assert!(head.contains(" BY "), "{s}");
}

#[test]
fn only_a_finished_snapshot_is_a_token_file() {
    let f = BoardFiles {
        tokens: "/a/token-usage".into(),
        ..BoardFiles::from_env()
    };
    assert!(f.is_token_file(Path::new("/a/token-usage/2027-01-15.json")));
    assert!(!f.is_token_file(Path::new("/a/token-usage/2027-01-15.json.tmp")));
    assert!(!f.is_token_file(Path::new("/a/other/2027-01-15.json")));
}

#[test]
fn only_the_replaced_snapshot_is_a_release_file() {
    let f = BoardFiles {
        releases: "/a/releases".into(),
        ..BoardFiles::from_env()
    };
    assert!(f.is_release_file(Path::new("/a/releases/state.json")));
    assert!(!f.is_release_file(Path::new("/a/releases/.state.123")));
    assert!(!f.is_release_file(Path::new("/a/other/state.json")));
}

#[test]
fn an_apps_build_runs_are_the_builds_rows_whichever_read_lands_last() {
    let mut a = app(Tab::Releases);
    let game = hub_core::releases::App {
        project: "game".into(),
        ..Default::default()
    };
    let releases = || Releases {
        apps: vec![game.clone()],
        ..Default::default()
    };
    let mut b = bv::tests::fixture();
    b.rows[0].release = Some(hub_core::release_graph::RunRelease {
        project: "game".into(),
        tag: "v0.5.0-game7".into(),
    });
    a.handle(Msg::Releases(Box::new(releases())));
    a.handle(Msg::Builds(Box::new(b.clone())));
    let tags = |a: &App| -> Vec<String> {
        a.releases.as_ref().unwrap().apps[0]
            .builds
            .iter()
            .map(|x| x.tag.clone())
            .collect()
    };
    assert_eq!(tags(&a), ["v0.5.0-game7"]);
    // A newer apps read keeps them, and a second put does not double them.
    a.handle(Msg::Releases(Box::new(releases())));
    a.handle(Msg::Builds(Box::new(b)));
    assert_eq!(tags(&a), ["v0.5.0-game7"]);
}

#[test]
fn only_an_append_to_the_run_ledger_is_a_build_file() {
    let f = BoardFiles {
        builds: builds::Paths {
            ledger: "/a/ci/runs.jsonl".into(),
            ..builds::Paths::from_env()
        },
        ..BoardFiles::from_env()
    };
    assert!(f.is_build_file(Path::new("/a/ci/runs.jsonl")));
    assert!(!f.is_build_file(Path::new("/a/ci/sync.json")));
    assert!(!f.is_build_file(Path::new("/a/other/runs.jsonl")));
}

#[test]
fn the_apps_page_ends_in_a_release_runs_count_and_the_strip_has_no_release_runs_tab() {
    let mut a = builds_app();
    let s = screen(&mut a, 120, 30);
    assert!(s.contains("Release runs: 2 in 30d, 1 failed"), "{s}");
    assert!(
        s.contains("(hub --tab infra --q 'runs release:*')"),
        "the count links to Infra's Runs under release:*: {s}"
    );
    assert!(
        !s.contains("[Apps] Release runs") && s.contains("[Apps]"),
        "no Release runs inner tab: {s}"
    );
    // Before the first runs read lands it says reading, never zero.
    a.builds = None;
    let s = screen(&mut a, 120, 30);
    assert!(s.contains("Release runs: reading..."), "{s}");
    assert!(!s.contains("Release runs: 0"), "{s}");
}

#[test]
fn a_log_and_a_detail_read_land_on_infras_runs_pane_by_their_gen() {
    let mut a = ci_app();
    // Enter opens the runs table, a second Enter its selected run's log.
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Enter);
    let gen = a.ci.log.as_ref().unwrap().gen;
    a.handle(Msg::Log(gen, Ok("step 3 failed\nexit 1\n".into())));
    let sc = screen(&mut a, 110, 40);
    assert!(sc.contains("step 3 failed"), "{sc}");
    a.handle(Msg::Log(gen + 9, Ok("stale".into())));
    assert!(!screen(&mut a, 110, 40).contains("stale"));
    let opened = |title: &str| hub_core::run_detail::RunDetail {
        title: hub_core::display::Shown::name(title),
        header: hub_core::display::Shown::sub("end to end 46m | complete"),
        coverage_state: "complete".into(),
        ..Default::default()
    };
    a.handle(Msg::BuildDetail(gen + 9, Box::new(Ok(opened("#9 stale")))));
    a.handle(Msg::BuildDetail(
        gen,
        Box::new(Ok(opened("#3 Tests  red  2m  $0.20"))),
    ));
    let s = screen(&mut a, 80, 40);
    assert!(
        s.contains("#3 Tests red 2m $0.20") && !s.contains("#9 stale"),
        "{s}"
    );
    assert!(
        s.contains("step 3 failed"),
        "the log stays under the detail: {s}"
    );
}

#[test]
fn left_and_right_walk_releases_inner_tabs_and_hub_tab_names_one() {
    let mut a = builds_app();
    assert_eq!(a.rv.on(), "apps");
    press(&mut a, KeyCode::Left);
    assert_eq!(a.rv.on(), "flags", "Left wraps before the first");
    press(&mut a, KeyCode::Left);
    assert_eq!(a.rv.on(), "flow");
    press(&mut a, KeyCode::Right);
    press(&mut a, KeyCode::Right);
    assert_eq!(a.rv.on(), "apps", "Right wraps past the last");
    // An open app pane belongs to Apps: another inner tab closes it.
    a.rv.open = true;
    press(&mut a, KeyCode::Right);
    assert!(!a.rv.open);
    // The section words land on the inner tab holding them; any other word is the apps'
    // query, on Apps (`releases runs` is Infra's Runs: `tabreq::parse`).
    for (word, on, q) in [
        ("detail", "apps", ""),
        ("swimlanes", "flow", ""),
        ("project:binks", "apps", "project:binks"),
    ] {
        let mut a = builds_app();
        a.rv.show("flow");
        a.open_query(Some(word.to_string()));
        assert_eq!((a.rv.on(), a.rv.table.view.q.as_str()), (on, q), "{word}");
    }
    // `flow <project> <window>` lands on Flow with both set, in either order.
    let mut a = builds_app();
    a.open_query(Some("flow 24h trader".into()));
    assert_eq!(
        (
            a.rv.on(),
            a.rv.flow_project.as_str(),
            a.rv.flow_window.as_str()
        ),
        ("flow", "trader", "24h")
    );
    let s = screen(&mut a, 100, 30);
    assert!(
        s.contains("trader") && s.contains("no CI runs in 24h"),
        "nothing of trader's in the window says so: {s}"
    );
}

#[test]
fn infra_runs_shows_every_run_and_counts_a_red_and_tests_its_note() {
    let mut a = ci_app();
    let s = screen(&mut a, 160, 80);
    assert!(s.contains("[Runs 1]") || s.contains("[Runs 2]"), "{s}");
    assert!(
        s.contains("RUNS  3 runs in 30 days: 0 running, 1 queued, 1 red"),
        "{s}"
    );
    assert!(s.contains("dotfiles"), "a run of no release is listed: {s}");
    assert!(
        !s.contains("Releases, Builds") && !s.contains("run times"),
        "{s}"
    );
    a.infra_inner = "tests";
    let s = screen(&mut a, 160, 80);
    assert!(s.contains("TESTS") && s.contains("Infra, Tests"), "{s}");
    a.infra_inner = "runs";
    a.builds = None;
    assert!(screen(&mut a, 160, 80).contains("Reading runs..."));
}

#[test]
fn enter_on_infra_runs_opens_the_runs_table_and_t_is_no_key() {
    let mut a = ci_app();
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.infra_open, Some(Opened::Runs));
    let s = screen(&mut a, 120, 30);
    assert!(
        s.contains("Runs  3 runs in 30 days") && s.contains("RELEASE"),
        "{s}"
    );
    press(&mut a, KeyCode::Char('j'));
    assert_eq!(a.ci.table.sel, 1);
    press(&mut a, KeyCode::Esc);
    assert_eq!(a.infra_open, None, "Esc with nothing open goes back");
    // Run times retired to Pipelines: `t` on Runs opens nothing.
    press(&mut a, KeyCode::Char('t'));
    assert_eq!(a.infra_open, None);
    // Runners has no runs table under Enter: its tables have the keys.
    a.infra_inner = "runners";
    press(&mut a, KeyCode::Enter);
    assert_ne!(a.infra_open, Some(Opened::Runs));
    // A key from the Jobs inner tab still opens the jobs table.
    let mut b = ci_app();
    b.infra_inner = "jobs";
    press(&mut b, KeyCode::Enter);
    assert_eq!(b.infra_open, Some(Opened::Jobs));
}

#[test]
fn pipelines_keys_pick_a_row_and_enter_opens_its_detail() {
    let mut a = ci_app();
    a.infra_inner = "pipelines";
    let ci = hub_core::schedules::ci_state(
        &serde_json::json!({"repos": [{
            "repo": "Org/game", "base": "main",
            "workflows": [
                {"path": ".github/workflows/scan.yml", "name": "Vuln scan",
                 "crons": ["0 9 * * 1"], "purpose": "Scan the lockfiles"},
                {"path": ".github/workflows/gates.yml", "name": "Drop gates",
                 "crons": ["0 6 * * *"]}
            ]
        }]})
        .to_string(),
    )
    .unwrap();
    a.handle(Msg::Pipes(Box::new(hub_core::pipelines::Sources {
        ci,
        at: jobs::now(),
        ..Default::default()
    })));
    // The two from state.json, and a row for each workflow the runs read names.
    assert!(a.pipes.as_ref().is_some_and(|p| p.rows.len() >= 2));
    let s = screen(&mut a, 160, 60);
    assert!(s.contains("PIPELINES") && s.contains("Vuln scan"), "{s}");
    // j picks the next row; Enter opens it, Enter again closes it.
    let first = a.pipes.as_ref().and_then(|p| a.plv.selected(p)).cloned();
    press(&mut a, KeyCode::Char('j'));
    assert_eq!(a.plv.table.sel, 1);
    press(&mut a, KeyCode::Char('k'));
    press(&mut a, KeyCode::Enter);
    let open = a.plv.open.as_ref().map(|d| d.row.pipeline.clone());
    assert_eq!(open, first.map(|r| r.pipeline));
    let s = screen(&mut a, 160, 60);
    assert!(s.contains("> ") && s.contains("File"), "{s}");
    press(&mut a, KeyCode::Enter);
    assert!(a.plv.open.is_none());
    // Esc closes the detail first, then clears the view, then is the page's.
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('f'));
    assert!(!a.plv.table.is_default());
    press(&mut a, KeyCode::Esc);
    assert!(a.plv.open.is_none() && !a.plv.table.is_default());
    press(&mut a, KeyCode::Esc);
    assert!(a.plv.table.is_default());
    assert_eq!(a.infra_open, None, "Enter on Pipelines opens no runs table");
}

#[test]
fn the_moved_releases_sections_open_infra_runs_and_tests() {
    for (req, inner, runs) in [
        ("releases builds", "runs", true),
        ("releases tests", "tests", false),
    ] {
        let (t, q) = crate::tabreq::parse(req).unwrap();
        assert_eq!(t, Tab::Infra, "{req}");
        let mut a = ci_app();
        a.infra_inner = "machines";
        a.open_query(q);
        let opened = a.infra_open == Some(Opened::Runs);
        assert_eq!((a.infra_inner, opened), (inner, runs), "{req}");
    }
}

#[test]
fn a_ledger_append_rereads_builds_only_while_the_tab_is_shown() {
    // `busy` is set on the calling thread when the read is started, so it says a read began
    // without waiting on the worker thread's message.
    for (tab, why) in [
        (Tab::Releases, "Releases shows the runs"),
        (Tab::Infra, "Infra's Runs shows the runs too"),
    ] {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut a = builds_app();
        a.tab = tab;
        a.tx = tx;
        a.handle(Msg::BuildFile);
        assert!(a.builds_read.busy, "{why}");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let mut b = builds_app();
    b.tab = Tab::Home;
    b.tx = tx;
    b.handle(Msg::BuildFile);
    assert!(!b.builds_read.busy, "nothing to read off the tab");
    assert!(rx.try_recv().is_err());
}

#[test]
fn only_the_overview_reads_what_the_cards_draw() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Costs, tx);
    // In flight already, so neither is started: these three read this machine, not the fake runner.
    a.costs_read.busy = true;
    a.schedules_read.busy = true;
    a.polls.trader.read.busy = true;
    let busy = |a: &App| {
        [
            a.releases_read.busy,
            a.reds_read.busy,
            a.sessions_read.busy,
            a.projects_read.busy,
        ]
    };
    a.go(Tab::Home);
    a.handle(Msg::Tick);
    a.handle(Msg::ReleaseFile);
    assert_eq!(busy(&a), [false; 4], "Home draws no card");
    assert!(a.tasks_read.busy, "Home reads its own rows");
    a.go(Tab::Overview);
    assert_eq!(busy(&a), [true; 4], "the Overview draws every card");
}

#[test]
fn a_hub_opened_on_the_overview_reads_every_card_at_once() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Overview, tx);
    // In flight already, so neither is started: these three read this machine, not the fake runner.
    a.costs_read.busy = true;
    a.schedules_read.busy = true;
    a.polls.trader.read.busy = true;
    a.read_first_tab();
    assert!(a.tasks_read.busy, "the Needs you card is Home's count");
    let cards = [
        a.releases_read.busy,
        a.reds_read.busy,
        a.sessions_read.busy,
        a.projects_read.busy,
    ];
    assert_eq!(cards, [true; 4], "no card waits for the first tick");
}

#[test]
fn a_hub_opened_on_a_tab_reads_it_before_the_first_tick() {
    // Each read is in flight already, so asking for it marks it to run again and starts no thread.
    let asked = |tab: Tab, read: fn(&mut App) -> &mut Read| {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut a = with_tx(tab, tx);
        read(&mut a).busy = true;
        a.read_first_tab();
        read(&mut a).again
    };
    assert!(asked(Tab::Reports, |a| &mut a.reports_read), "Reports");
    assert!(asked(Tab::Costs, |a| &mut a.costs_read), "Costs");
    assert!(asked(Tab::Releases, |a| &mut a.builds_read), "Releases");
    assert!(asked(Tab::Infra, |a| &mut a.builds_read), "Infra");
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Log, tx);
    (a.work_read.busy, a.actions_read.busy) = (true, true);
    a.read_first_tab();
    assert!(a.work_read.again || a.actions_read.again, "Log");
}

#[test]
fn the_first_queue_rereads_the_releases_and_runs_that_join_it() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Releases, tx);
    (a.releases_read.busy, a.builds_read.busy) = (true, true);
    a.handle(Msg::Queue(Box::new(long_queue(1))));
    let again = |a: &mut App| {
        [
            std::mem::take(&mut a.releases_read.again),
            std::mem::take(&mut a.builds_read.again),
        ]
    };
    assert_eq!(again(&mut a), [true; 2], "launched before the queue landed");
    a.handle(Msg::Queue(Box::new(long_queue(2))));
    assert_eq!(
        again(&mut a),
        [false; 2],
        "a later queue write reads neither"
    );
}

#[test]
fn a_sprint_named_at_launch_opens_once_the_cards_the_feed_and_the_queue_are_read() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Projects, tx);
    a.open_query(Some("personal/garden/sprint/v0.2.0".into()));
    a.handle(Msg::Projects(Box::new(loaded())));
    assert!(!a.pv.open, "the sprint windows are not read yet");
    a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
    assert!(!a.pv.open, "the queue has not ordered the cards yet");
    a.handle(Msg::Queue(Box::new(long_queue(1))));
    assert!(a.pv.open && a.pv.want.is_none());
    let so = a.pv.sprint.as_ref().expect("the sprint page is open");
    assert!(so.version == "v0.2.0" && so.busy, "its page is being read");
}

#[test]
fn a_new_snapshot_rereads_the_releases_tab_only_while_it_is_shown() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Releases, tx);
    a.handle(Msg::ReleaseFile);
    assert!(a.releases_read.busy, "Releases shows the snapshot");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut b = with_tx(Tab::Costs, tx);
    b.handle(Msg::ReleaseFile);
    assert!(!b.releases_read.busy, "nothing to read off the tab");
    assert!(rx.try_recv().is_err());
}

#[test]
fn enter_reads_the_changelog_of_the_selected_app_and_brackets_walk_its_tags() {
    let (mut a, rel, rx) = with_releases();
    press(&mut a, KeyCode::Char(']'));
    assert!(rx.try_recv().is_err(), "a closed pane reads nothing");
    press(&mut a, KeyCode::Enter);
    assert!(
        a.rv.open && a.rv.cl.read.is_none(),
        "reading until it answers"
    );
    answer(&mut a, &rx);
    assert_eq!(a.rv.cl.read.as_ref().unwrap().as_ref().unwrap().tag, "v3");
    press(&mut a, KeyCode::Char('['));
    answer(&mut a, &rx);
    assert_eq!(a.rv.cl.read.as_ref().unwrap().as_ref().unwrap().tag, "v2");
    press(&mut a, KeyCode::Char(']'));
    answer(&mut a, &rx);
    assert_eq!(a.rv.cl.read.as_ref().unwrap().as_ref().unwrap().tag, "v3");
    press(&mut a, KeyCode::Char(']'));
    while let Ok(m) = rx.try_recv() {
        assert!(
            matches!(m, Msg::AppStatus(..)),
            "nothing newer than the newest tag"
        );
    }
    let log = rel.0.lock().unwrap().clone();
    let cl = [
        "release-state changelog --json alpha",
        "release-state changelog --json alpha v2",
        "release-state changelog --json alpha v3",
    ];
    assert_eq!(log, cl, "one read each, for the app the row is on");
}

/// A release link (`releases apps/<app>/<version>`) selects the app and reads the release
/// page atop its pane once the runs are read; a plain app link drops it.
#[test]
fn a_release_link_reads_its_page_atop_the_app_pane() {
    let (mut a, _rel, rx) = with_releases();
    a.open_page(hub_core::links::Kind::App, "alpha/0.1");
    assert_eq!(a.rv.rel.project, "alpha/0.1");
    assert!(
        a.rv.rel.read.is_none() && !a.rv.rel.busy,
        "no read before the runs are"
    );
    a.handle(Msg::Builds(Box::default()));
    let got = loop {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(m @ Msg::Page(..)) => break m,
            Ok(m) => a.handle(m),
            Err(_) => panic!("no release answer"),
        }
    };
    a.handle(got);
    let read = a.rv.rel.read.as_ref().expect("answered");
    assert_eq!(
        read.as_ref().unwrap_err(),
        "alpha has no tag of version 0.1"
    );
    let lines = releases::release(&a.rv.rel.project, a.rv.rel.read.as_ref(), a.p, 80);
    assert_eq!(
        lines[0].to_string(),
        "> release alpha/0.1: alpha has no tag of version 0.1"
    );
    a.open_page(hub_core::links::Kind::App, "beta");
    assert!(a.rv.rel.project.is_empty() && a.rv.rel.read.is_none());
}

/// A version link (`releases versions/<project>/<version>`) selects the project's app and
/// reads the version page atop its pane once the runs are; an app of another project drops it.
#[test]
fn a_version_link_reads_its_page_atop_the_project_app_pane() {
    let (mut a, _rel, rx) = with_releases();
    a.open_page(hub_core::links::Kind::Version, "beta/0.1");
    assert_eq!(a.rv.ver.project, "beta/0.1");
    assert_eq!(
        a.selected_release().map(|r| r.project.as_str()),
        Some("beta")
    );
    assert!(
        a.rv.rel.project.is_empty(),
        "a version page is not a release page"
    );
    a.handle(Msg::Builds(Box::default()));
    let got = loop {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(m @ Msg::Page(..)) => break m,
            Ok(m) => a.handle(m),
            Err(_) => panic!("no version answer"),
        }
    };
    a.handle(got);
    let lines = releases::version(&a.rv.ver.project, a.rv.ver.read.as_ref(), a.p, 80);
    assert_eq!(
        lines[0].to_string(),
        "> version beta/0.1: beta has no cut of version 0.1 and no row names it"
    );
    a.open_page(hub_core::links::Kind::App, "alpha");
    assert!(a.rv.ver.project.is_empty() && a.rv.ver.read.is_none());
}

#[test]
fn the_other_envs_start_open_f_folds_them_and_another_app_starts_open() {
    let (mut a, _rel, rx) = with_releases();
    press(&mut a, KeyCode::Char('F'));
    assert!(!a.rv.others, "a closed pane has no fold to fold");
    press(&mut a, KeyCode::Enter);
    answer(&mut a, &rx);
    assert!(a.rv.others, "the other envs start open");
    press(&mut a, KeyCode::Char('F'));
    assert!(!a.rv.others);
    press(&mut a, KeyCode::Char('j'));
    assert!(a.rv.others, "beta's pane starts open");
    answer(&mut a, &rx);
    press(&mut a, KeyCode::Char('F'));
    press(&mut a, KeyCode::Enter);
    assert!(!a.rv.open && a.rv.others, "closing resets the fold to open");
}

#[test]
fn moving_to_another_project_waits_for_the_read_going_then_reads_the_one_it_rests_on() {
    let (mut a, rel, rx) = with_releases();
    press(&mut a, KeyCode::Enter);
    press(&mut a, KeyCode::Char('j'));
    press(&mut a, KeyCode::Char('k'));
    press(&mut a, KeyCode::Char('j'));
    assert!(a.rv.cl.busy, "one worker, however many moves");
    let alpha = changelog(&mut a, &rx);
    a.handle(alpha);
    assert_eq!(
        a.rv.cl.project, "beta",
        "the answer is for alpha, the row rests on beta"
    );
    assert!(a.rv.cl.read.is_none(), "so beta is being read");
    answer(&mut a, &rx);
    assert_eq!(
        a.rv.cl.read.as_ref().unwrap().as_ref().unwrap().project,
        "beta"
    );
    assert_eq!(rel.0.lock().unwrap().len(), 2);
}

#[test]
fn a_query_that_moves_the_selection_to_another_project_rereads_too() {
    let (mut a, _rel, rx) = with_releases();
    press(&mut a, KeyCode::Enter);
    answer(&mut a, &rx);
    assert_eq!(a.rv.cl.project, "alpha");
    for c in ['/', 'b', 'e', 't', 'a'] {
        press(&mut a, KeyCode::Char(c));
    }
    press(&mut a, KeyCode::Enter);
    assert_eq!(
        a.selected_release().unwrap().project,
        "beta",
        "the query left beta only"
    );
    assert!(a.rv.cl.read.is_none(), "so beta's changelog is being read");
    answer(&mut a, &rx);
    assert_eq!(
        a.rv.cl.read.as_ref().unwrap().as_ref().unwrap().project,
        "beta"
    );
}

#[test]
fn a_day_log_record_carrying_points_puts_growing_on_the_home_projects_card() {
    let growing = |a: &App| {
        let cards = a.widget_cards();
        let card = cards.iter().find(|c| c.tab == "projects").unwrap();
        card.parts
            .iter()
            .find(|p| p.label == "Growing")
            .map(|p| p.value.full().to_string())
    };
    // A day-log record of today where demo filed more points than it closed, read through the
    // same `projects::board_flow` `projtab::load` calls on the App's `files.daylog`.
    let dir = std::env::temp_dir().join(format!("hub-tui-growing-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    let today = chrono::Local::now().date_naive();
    std::fs::write(
        dir.join(format!("{today}.json")),
        serde_json::json!({"work": {"board": {
            "opened_pts": 9, "done_pts": 2, "dropped_pts": 0,
            "by_project": [{"project": "demo", "opened_pts": 9, "done_pts": 2, "dropped_pts": 0}],
        }}})
        .to_string(),
    )
    .unwrap();
    let flows = hub_core::projects::board_flow(&dir);
    std::fs::remove_dir_all(&dir).ok();
    let mut a = app(Tab::Home);
    a.handle(Msg::Projects(Box::new(projtab::Loaded {
        flows,
        ..loaded()
    })));
    assert_eq!(growing(&a).as_deref(), Some("1"));
    // NEGATIVE CONTROL: with no day-log reading the part is left out, never a 0.
    a.handle(Msg::Projects(Box::new(loaded())));
    assert_eq!(growing(&a), None);
}

#[test]
fn flows_merges_by_hour_are_todays_whatever_day_log_shows() {
    let dir = std::env::temp_dir().join(format!("hub-tui-today-grid-{}", std::process::id()));
    let daylog = dir.join("daylog");
    std::fs::create_dir_all(&daylog).unwrap();
    let now = chrono::Local::now();
    let today = now.date_naive().to_string();
    let rec = |date: &str, n: usize| {
        let merged: Vec<_> = (0..n)
            .map(|_| serde_json::json!({"repo": ".dotfiles", "project": "dotfiles", "merged_at": now.to_rfc3339()}))
            .collect();
        serde_json::json!({"date": date, "merged": merged}).to_string()
    };
    std::fs::write(daylog.join(format!("{today}.json")), rec(&today, 2)).unwrap();
    std::fs::write(daylog.join("2020-01-01.json"), rec("2020-01-01", 5)).unwrap();
    let f = BoardFiles {
        daylog,
        state: dir.join("state"),
        shepherd: dir.join("shepherd"),
        ..BoardFiles::from_env()
    };
    let total = |b: &Boards| b.today.as_ref().map(|g| g.total.iter().sum::<usize>());
    assert_eq!(total(&Boards::read(&f, None)), Some(2), "Log on today");
    let past = Boards::read(&f, Some("2020-01-01"));
    assert_eq!(
        total(&past),
        Some(2),
        "Log on a past day keeps Flow on today"
    );
    // NEGATIVE CONTROL: no record for today (just after midnight) draws no grid.
    std::fs::remove_file(f.daylog.join(format!("{today}.json"))).unwrap();
    assert_eq!(total(&Boards::read(&f, None)), None);
    std::fs::remove_dir_all(&dir).unwrap();
}
