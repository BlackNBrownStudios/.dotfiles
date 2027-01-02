use super::*;

#[test]
fn r_on_an_opened_card_opens_that_projects_releases() {
    let mut a = app(Tab::Projects);
    a.pv.open = true;
    a.tv.project = Some(("personal".into(), "garden".into()));
    a.rv.table.view.state = "green".into();
    a.rv.table.view.sort = "status".into();
    a.rv.open = true;
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char('R')))));
    assert_eq!(a.tab, Tab::Releases);
    assert_eq!(a.rv.table.view.q, "project:garden");
    assert!(a.rv.table.view.state.is_empty() && a.rv.table.view.sort.is_empty());
    assert!(!a.rv.open, "the promise is this project's app, unfiltered");
}

#[test]
fn a_on_an_opened_card_opens_alerts_for_that_project() {
    let mut a = app(Tab::Projects);
    a.pv.open = true;
    a.tv.project = Some(("personal".into(), "garden".into()));
    a.av.table.view.state = "trip".into();
    a.av.open = true;
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char('A')))));
    assert_eq!(a.tab, Tab::Alerts);
    assert_eq!(a.av.table.view.q, "project:garden");
    assert!(
        a.av.table.view.state.is_empty(),
        "the count line is every row of the project"
    );
    assert!(!a.av.open);
}

#[test]
fn a_query_for_the_releases_tab_sets_its_view_and_opens_no_project() {
    let mut a = app(Tab::Releases);
    a.open_query(Some("project:garden".into()));
    assert_eq!(a.rv.table.view.q, "project:garden");
    assert!(a.pv.want.is_none());
}

#[test]
fn big_k_folds_consumers_on_costs() {
    let k = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char('K'))));
    let mut a = costs_app(true);
    assert_eq!(a.cv.consumers, None);
    // Costs opens on Spend: the first K switches to Limits with Consumers open, the second
    // folds it and the third opens it again.
    assert_eq!(a.cv.inner, "spend");
    a.handle(k());
    assert_eq!((a.cv.inner, a.cv.consumers), ("limits", Some(true)));
    a.handle(k());
    assert_eq!(a.cv.consumers, Some(false));
    a.handle(k());
    assert_eq!(a.cv.consumers, Some(true));
}

#[test]
fn a_costs_table_key_seeks_the_table_under_spends_other_sections() {
    let k = |c| Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char(c))));
    let mut a = costs_app(true);
    a.handle(k('w'));
    assert_eq!(
        a.seek,
        Some("table"),
        "w changes the table, so the page shows it"
    );
    a.handle(k('t'));
    assert_eq!((a.cv.inner, a.seek), ("spend", Some("sections")));
    // the control: a fold key seeks its own section, not the table
    a.handle(k('y'));
    assert_ne!(a.seek, Some("table"));
}

#[test]
fn left_and_right_switch_costs_inner_tabs_and_hub_tab_names_one() {
    let k = |c| Msg::Input(Event::Key(KeyEvent::from(c)));
    let mut a = costs_app(true);
    assert_eq!(a.cv.inner, "spend", "Costs opens on Spend");
    assert!(screen(&mut a, 100, 60).contains("window:"));
    a.handle(k(KeyCode::Right));
    assert_eq!(a.cv.inner, "limits");
    assert!(
        !screen(&mut a, 100, 60).contains("FLEET 24H"),
        "the fleet figure is Spend's"
    );
    a.handle(k(KeyCode::Left));
    a.handle(k(KeyCode::Left));
    assert_eq!(a.cv.inner, "budget");
    let (t, q) = crate::tabreq::parse("costs budget").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(a.cv.inner, "budget", "`hub --tab 'costs budget'` opens it");
    // `hub --tab 'costs burn'` and the moved `fleet tokens` land on the holding inner tab
    let (t, q) = crate::tabreq::parse("costs burn").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!((a.cv.inner, a.seek), ("limits", Some("burn")));
    let (t, q) = crate::tabreq::parse("fleet tokens").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!((a.cv.inner, a.seek), ("tokens", Some("tokens")));
    // the inner tab's old name, `costs models`, opens Tokens
    let (t, q) = crate::tabreq::parse("costs models").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(a.cv.inner, "tokens");
}

#[test]
fn u_folds_and_opens_the_tokens_fold_on_costs_and_goes_to_it_and_big_u_switches_its_window() {
    let k = |c| Msg::Input(Event::Key(KeyEvent::from(c)));
    let mut a = costs_app(true);
    a.cv.inner = "tokens";
    let s = screen(&mut a, 100, 60);
    assert!(
        s.contains("- WHERE THE TOKENS GO") && s.contains("u folds it"),
        "it starts open: {s}"
    );
    a.handle(k(KeyCode::Char('u')));
    assert_eq!(a.cv.tokens.open, Some(false));
    let s = screen(&mut a, 100, 60);
    assert!(
        s.contains("+ WHERE THE TOKENS GO") && s.contains("u opens it"),
        "{s}"
    );
    a.handle(k(KeyCode::Char('u')));
    assert_eq!(a.cv.tokens.open, Some(true));
    assert_eq!(a.seek, Some("tokens"));
    let s = screen(&mut a, 100, 12);
    assert!(s.contains("WHERE THE TOKENS GO"), "{s}");
    assert_eq!(a.seek, None, "the section is on the page, so seek lands");
    a.handle(k(KeyCode::Char('U')));
    assert!(a.cv.tokens.day);
    assert!(screen(&mut a, 100, 60).contains("yesterday; snapshot"));
    a.handle(k(KeyCode::Char('u')));
    assert_eq!(a.cv.tokens.open, Some(false));
    // x clears the view, not the folds.
    a.handle(k(KeyCode::Char('x')));
    assert!(a.cv.tokens.day && a.cv.tokens.open == Some(false));
}

#[test]
fn l_opens_the_langfuse_fold_on_costs_and_typing_keeps_u_and_l_as_text() {
    let k = |c| Msg::Input(Event::Key(KeyEvent::from(c)));
    let mut a = costs_app(true);
    a.cv.inner = "tokens";
    a.handle(k(KeyCode::Char('l')));
    assert_eq!(a.cv.langfuse, Some(false), "it starts open, so l folds it");
    a.handle(k(KeyCode::Char('l')));
    assert_eq!((a.cv.langfuse, a.seek), (Some(true), Some("langfuse")));
    a.handle(k(KeyCode::Char('/')));
    for c in "ul".chars() {
        a.handle(k(KeyCode::Char(c)));
    }
    assert_eq!(a.cv.typing.as_deref(), Some("ul"), "a query types u and l");
    assert_eq!((a.cv.langfuse, a.cv.tokens.open), (Some(true), None));
}

#[test]
fn u_and_l_wait_for_a_snapshot_so_the_first_one_lands_folded() {
    let k = |c| Msg::Input(Event::Key(KeyEvent::from(c)));
    let mut a = costs_app(false);
    a.cv.inner = "tokens";
    a.handle(k(KeyCode::Char('u')));
    a.handle(k(KeyCode::Char('U')));
    a.handle(k(KeyCode::Char('l')));
    assert_eq!(
        (a.cv.tokens.open, a.cv.tokens.day, a.cv.langfuse),
        (None, false, None)
    );
    assert!(screen(&mut a, 100, 60).contains("no snapshot in"));
}

#[test]
fn hub_tab_fleet_tokens_opens_the_fold_on_costs() {
    let mut a = app(Tab::Home);
    a.costs_read.busy = true;
    let (t, q) = crate::tabreq::parse("fleet tokens").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(a.tab, Tab::Costs);
    assert!(a.fleet_page.is_none());
    assert_eq!(a.cv.tokens.open, Some(true));
    assert_eq!(a.seek, Some("tokens"));
    assert!(a.cv.q.is_empty(), "a section's name is no query");
}

#[test]
fn a_new_token_snapshot_rereads_costs_only_while_it_is_shown() {
    let mut a = costs_app(true);
    a.handle(Msg::TokenFiles);
    assert!(a.costs_read.again, "Costs asks for its read again");
    // Negative control: on Runners a snapshot is nothing to read.
    let mut a = runners_app();
    a.costs_read.busy = true;
    a.handle(Msg::TokenFiles);
    assert!(!a.costs_read.again && !a.fleet_read.again);
}

#[test]
fn before_the_first_answer_it_says_it_is_reading() {
    let mut a = app(Tab::Infra);
    assert!(screen(&mut a, 80, 10).contains("Reading Prometheus..."));
    a.infra_open = Some(Opened::Jobs);
    assert!(screen(&mut a, 80, 10).contains("Reading jobs..."));
}

#[test]
fn a_tab_request_switches_the_running_board() {
    let mut a = app(Tab::Home);
    // Entering Runners and Sessions read the fleet and fleet-bench; mark them already reading
    // so no test runs them.
    a.fleet_read.busy = true;
    a.handle(Msg::Tab(Tab::Sessions, Some("fleet".into())));
    assert_eq!((a.tab, a.sessions_inner), (Tab::Sessions, "runners"));
    a.handle(key(Tab::Sessions.digit()));
    assert_eq!(a.tab, Tab::Sessions);
    a.handle(key(Tab::Log.digit()));
    assert_eq!(a.tab, Tab::Log);
}

#[test]
fn a_failed_watch_or_socket_is_on_screen_and_the_tick_reads_the_boards() {
    let mut a = runners_app();
    assert!(!screen(&mut a, 160, 6).contains("no file watch"));
    a.watch_failed = Some("inotify full".into());
    a.tab_failed = Some("path must be shorter than SUN_LEN".into());
    let s = screen(&mut a, 264, 6);
    let bar = s.lines().next().unwrap();
    assert!(bar.contains("no file watch (inotify full)"), "{s}");
    assert!(
        bar.contains("hub tab cannot reach this hub (path must"),
        "{s}"
    );
    // Prometheus and the job sources are not what this checks: mark them already reading.
    a.infra_read.busy = true;
    a.jobs_read.busy = true;
    a.fleet_read.busy = true;
    a.handle(Msg::Tick);
    assert!(
        !a.board_reads.full.busy && a.board_reads.stale,
        "on Runners the tick only marks the boards to read"
    );
    a.sessions_go("sessions");
    assert!(a.board_reads.full.busy, "the tick stood in for the watch");
}

#[test]
fn a_board_file_change_reads_the_boards_only_where_they_are_drawn() {
    // Sessions' Runners and Shepherd draw no board read (rule 10): a change waits for a page
    // that does, which reads it once on showing.
    let mut a = runners_app();
    a.handle(Msg::BoardFiles);
    assert!(!a.board_reads.full.busy && a.board_reads.stale, "Runners");
    a.sessions_go("shepherd");
    assert!(!a.board_reads.full.busy, "Shepherd");
    a.sessions_go("sessions");
    assert!(
        a.board_reads.full.busy && !a.board_reads.stale,
        "the Sessions inner tab reads it"
    );
    // Negative control: on Home a change is read at once.
    let mut h = app(Tab::Home);
    h.handle(Msg::BoardFiles);
    assert!(h.board_reads.full.busy && !h.board_reads.stale);
    // Flow's done detail draws today's merges by hour from the day record.
    let mut f = app(Tab::Flow);
    f.handle(Msg::BoardFiles);
    assert!(f.board_reads.full.busy && !f.board_reads.stale, "Flow");
    let mut i = app(Tab::Infra);
    i.handle(Msg::BoardFiles);
    i.go(Tab::Log);
    assert!(i.board_reads.full.busy, "a tab switch catches up");
}

#[test]
fn a_session_or_ask_change_reads_the_watch_alone_at_most_once_per_gap() {
    // A Claude session writes its status file every few seconds, and the whole boards read
    // (18 MB of day records) ran back to back on those writes: half a core while idle.
    let mut a = app(Tab::Home);
    a.boards = Some(boards());
    a.handle(Msg::SessionFiles);
    assert!(
        a.board_reads.watch.busy && !a.board_reads.full.busy,
        "the watch alone"
    );
    a.handle(Msg::Watch(Box::new(boards().watch)));
    assert!(!a.board_reads.watch.busy, "the read landed");
    // Changes inside the gap arm one wake and start nothing.
    a.handle(Msg::FleetFiles);
    a.handle(Msg::SessionFiles);
    assert!(
        !a.board_reads.watch.busy && a.board_reads.watch.armed,
        "held to the gap"
    );
    // The wake, once the gap has passed, reads once.
    a.board_reads.watch.last = a
        .board_reads
        .watch
        .last
        .and_then(|t| t.checked_sub(WATCH_GAP));
    a.handle(Msg::WatchDue);
    assert!(
        a.board_reads.watch.busy && !a.board_reads.watch.armed,
        "read at the gap's end"
    );
    // Negative control: a page that draws no boards reads nothing and catches up on showing.
    let mut r = runners_app();
    r.boards = Some(boards());
    r.handle(Msg::FleetFiles);
    assert!(!r.board_reads.watch.busy && !r.board_reads.full.busy && r.board_reads.stale);
}

#[test]
fn the_fleet_state_and_asks_route_to_the_watch_and_day_records_to_the_boards() {
    let f = BoardFiles {
        state: "/s/state.json".into(),
        asks: "/a/asks".into(),
        shepherd: "/sh".into(),
        daylog: "/d".into(),
        ..BoardFiles::from_env()
    };
    for p in [
        "/s/state.json",
        "/sh/watch.d/live-razer.log",
        "/a/asks/dotfiles/x1.md",
    ] {
        assert!(
            f.is_fleet_file(Path::new(p)) && !f.is_board_file(Path::new(p)),
            "{p}"
        );
    }
    for p in ["/d/2026-12-31.json", "/sh/rundowns/r.md"] {
        assert!(
            f.is_board_file(Path::new(p)) && !f.is_fleet_file(Path::new(p)),
            "{p}"
        );
    }
}

#[test]
fn entering_alerts_reads_the_reds_then_draws_the_join() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    a.infra = Some(board::tests::fixture());
    // The join's file reads are hub_core::alerts', tested there: no real watch dir here.
    a.alerts_read.busy = true;
    a.handle(Msg::Tab(Tab::Alerts, None));
    // The read went through the app's runner (the Fake), never a real fleet-bench.
    let m = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
    assert!(matches!(m, Msg::Reds(Ok(_))));
    assert!(screen(&mut a, 160, 20).contains("Reading Prometheus and fleet-bench reds..."));
    a.handle(Msg::Reds(Err(
        "fleet-bench reds: cannot read the queue".into()
    )));
    // Both held, the join is asked for (here: queued behind the one marked running).
    assert!(a.alerts_read.again);
    a.alerts = Some(hub_core::alerts::join(
        a.infra.as_ref().unwrap(),
        Ok(vec![]),
        a.reds.clone().unwrap(),
        Ok(String::new()),
        Ok(vec![]),
        0,
    ));
    let s = screen(&mut a, 160, 80);
    let at = |w: &str| s.find(w).unwrap_or_else(|| panic!("no {w} in {s}"));
    assert!(
        at("HEALTH") < at("FIRING (3)") && at("FIRING (3)") < at("watch gateway-errors"),
        "{s}"
    );
    assert!(!s.contains("FIXES"), "Fixes is its own inner tab: {s}");
    a.av.inner = "fixes";
    assert!(screen(&mut a, 160, 80).contains("FIXES  read failed"));
    assert!(s.contains("fleet-bench reds: cannot read the queue"), "{s}");
    assert!(!s.contains("reds: reds:"), "the source is said once: {s}");
    assert!(!s.contains("MACHINE "), "the machines are Infra's: {s}");
}

#[test]
fn a_printed_page_is_read_on_this_thread_not_left_reading() {
    let mut a = infra_app();
    a.go(Tab::Infra);
    // No off-thread read: `--once` has no next frame to receive one on.
    a.infra_page_read.busy = true;
    a.open_query(Some("machines/nope".into()));
    assert!(screen(&mut a, 160, 30).contains("Reading nope..."));
    // An unknown name fails before any Prometheus query, so this reads offline.
    a.read_infra_page_now();
    let s = screen(&mut a, 160, 30);
    assert!(
        s.contains("no machine named nope") && !s.contains("Reading"),
        "{s}"
    );
    assert!(
        !a.infra_page.as_ref().unwrap().read_whole(),
        "fails the run"
    );
}

#[test]
fn enter_on_a_machines_row_opens_its_page_and_esc_comes_back() {
    let mut a = infra_app();
    a.go(Tab::Infra);
    a.infra_inner = "machines";
    // No Prometheus in a test: the page's read is held, and its answer handed in below.
    a.infra_page_read.busy = true;
    assert!(a.hints().contains("j/k pick  Enter open"), "{}", a.hints());
    let n = a.infra.as_ref().unwrap().machines.len();
    // G comes with SHIFT, as a terminal sends it: it still picks the last row.
    a.handle(Msg::Input(Event::Key(KeyEvent::new(
        KeyCode::Char('G'),
        KeyModifiers::SHIFT,
    ))));
    assert_eq!(a.itab.views[0].sel, n - 1, "G picks the last machine");
    a.handle(key('g'));
    let want = a.infra.as_ref().unwrap().machines[1].host.clone();
    a.handle(key('j'));
    assert!(a.itab.follow, "a moved selection is kept in view");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(open(&a), Some((Kind::Machine, want.as_str())));
    assert!(screen(&mut a, 160, 30).contains(&format!("Reading {want}...")));
    let page = hub_core::machine_page::MachinePage {
        host: want.clone(),
        head: hub_core::display::Shown::sub(&format!("{want}, local, up")),
        ..Default::default()
    };
    a.handle(Msg::InfraPage(Box::new(InfraPage::Machine(
        want.clone(),
        Some(Ok(page)),
    ))));
    let s = screen(&mut a, 160, 40);
    assert!(
        s.contains(&want.to_uppercase()) && s.contains("SLOTS"),
        "{s}"
    );
    assert!(a.hints().contains("Esc all machines"), "{}", a.hints());
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(a.infra_page.is_none());
    assert!(screen(&mut a, 160, 40).contains("MACHINES"));
}

#[test]
fn a_link_to_a_machine_and_its_tab_request_open_its_page_and_a_wrong_name_says_so() {
    let mut a = infra_app();
    a.infra_page_read.busy = true;
    a.follow(&hub_core::links::Link::to(Kind::Machine, "workstation"));
    assert_eq!(
        (a.tab, a.infra_inner, open(&a)),
        (Tab::Infra, "machines", Some((Kind::Machine, "workstation")))
    );
    a.close_infra_page();
    a.go(Tab::Home);
    a.handle(Msg::Tab(Tab::Infra, Some("machines/nope".into())));
    assert_eq!(open(&a), Some((Kind::Machine, "nope")));
    a.handle(Msg::InfraPage(Box::new(InfraPage::Machine(
        "nope".into(),
        Some(Err("no machine named nope".into())),
    ))));
    assert!(screen(&mut a, 160, 30).contains("no machine named nope"));
    // A late answer for another host does not land on this page.
    a.handle(Msg::InfraPage(Box::new(InfraPage::Machine(
        "other".into(),
        Some(Ok(Default::default())),
    ))));
    assert!(matches!(
        a.infra_page,
        Some(InfraPage::Machine(_, Some(Err(_))))
    ));
    // Nor does one for a pool of the same name.
    a.handle(Msg::InfraPage(Box::new(InfraPage::Pool(
        "nope".into(),
        Some(Ok(Default::default())),
    ))));
    assert!(matches!(
        a.infra_page,
        Some(InfraPage::Machine(_, Some(Err(_))))
    ));
}

#[test]
fn enter_on_a_pools_row_opens_its_page_a_link_and_tab_request_do_too_and_esc_comes_back() {
    let mut a = infra_app();
    a.go(Tab::Infra);
    a.infra_inner = "machines";
    // No Prometheus in a test: the page's read is held, and its answer handed in below.
    a.infra_page_read.busy = true;
    // c hands the table keys to Pools, the next table on Machines.
    a.handle(key('c'));
    let want = a.infra.as_ref().unwrap().pools[0].pool.clone();
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(open(&a), Some((Kind::Pool, want.as_str())));
    assert!(screen(&mut a, 160, 30).contains(&format!("Reading {want}...")));
    let page = hub_core::pool_page::PoolPage {
        pool: want.clone(),
        head: hub_core::display::Shown::sub(&format!("{want}, 1/3 busy, 2 waiting")),
        ..Default::default()
    };
    a.handle(Msg::InfraPage(Box::new(InfraPage::Pool(
        want.clone(),
        Some(Ok(page)),
    ))));
    let s = screen(&mut a, 160, 40);
    assert!(
        s.contains(&want.to_uppercase()) && s.contains("WAITING"),
        "{s}"
    );
    assert!(a.hints().contains("Esc all pools"), "{}", a.hints());
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(a.infra_page.is_none());
    assert!(screen(&mut a, 160, 40).contains("JOB KINDS"));
    // A link opens it, and a machine's page then closes it: one page at a time.
    a.follow(&hub_core::links::Link::to(Kind::Pool, "unity"));
    assert_eq!(
        (a.tab, a.infra_inner, open(&a)),
        (Tab::Infra, "machines", Some((Kind::Pool, "unity")))
    );
    a.follow(&hub_core::links::Link::to(Kind::Machine, "workstation"));
    assert_eq!(open(&a), Some((Kind::Machine, "workstation")));
    a.go(Tab::Home);
    a.handle(Msg::Tab(Tab::Infra, Some("pools/nope".into())));
    assert_eq!(open(&a), Some((Kind::Pool, "nope")));
    a.handle(Msg::InfraPage(Box::new(InfraPage::Pool(
        "nope".into(),
        Some(Err("no pool named nope".into())),
    ))));
    assert!(screen(&mut a, 160, 30).contains("no pool named nope"));
    // A late answer for another pool does not land on this page.
    a.handle(Msg::InfraPage(Box::new(InfraPage::Pool(
        "other".into(),
        Some(Ok(Default::default())),
    ))));
    assert!(matches!(
        a.infra_page,
        Some(InfraPage::Pool(_, Some(Err(_))))
    ));
}

#[test]
fn the_alerts_keys_switch_inner_tabs_move_open_filter_and_follow_a_fix_to_its_queue_item() {
    let mut a = app(Tab::Alerts);
    a.alerts = Some(crate::alertstab::tests::sample());
    let enter = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter)));
    let esc = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc)));
    assert!(a.hints().contains("Enter open"), "{}", a.hints());
    // Enter opens the selected row's watch under it; j moves to the next row.
    a.handle(enter());
    assert!(screen(&mut a, 160, 60).contains("What it checks: the nightly on main"));
    a.handle(key('j'));
    assert_eq!(
        a.av.selected(a.alerts.as_ref().unwrap())
            .map(|r| r.what.text()),
        Some("dream")
    );
    // Esc shuts the row first, then clears a view, then is not the tab's.
    a.handle(esc());
    assert!(!a.av.open);
    a.handle(key('f'));
    assert_eq!(a.av.table.view.state, "trip");
    assert!(!screen(&mut a, 160, 60).contains("dream  sentinel"));
    a.handle(esc());
    assert!(a.av.table.is_default());
    assert!(!a.alerts_key(KeyEvent::from(KeyCode::Esc)));
    // Right shows Watches in place of the firing table, whose keys rest there; Left is back.
    assert!(!screen(&mut a, 160, 80).contains("last run"));
    a.scroll = 5;
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right))));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right))));
    assert_eq!((a.av.on(), a.scroll), ("watches", 0));
    let s = screen(&mut a, 160, 80);
    assert!(s.contains("last run") && !s.contains("source"), "{s}");
    assert!(s.contains("disk"), "every watch, the ok ones too: {s}");
    assert!(
        !a.alerts_key(KeyEvent::from(KeyCode::Char('f'))),
        "no table here"
    );
    assert!(a.hints().contains("<-/-> view") && !a.hints().contains("Enter open"));
    assert!(!a.hints().contains("n/N"), "Left/Right step the inner tabs");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Left))));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Left))));
    assert_eq!(a.av.on(), "firing");
    assert!(!a.hints().contains("n/N"), "{}", a.hints());
    // `w` from another inner tab opens Watches at its top, as Left/Right do.
    a.scroll = 7;
    a.handle(key('w'));
    assert_eq!((a.av.on(), a.scroll), ("watches", 0));
    a.av.inner = "firing";
    // A section word opens the inner tab holding it, as `hub --tab 'alerts history'` does.
    a.open_query(Some("history".into()));
    assert_eq!((a.av.on(), a.seek), ("history", Some("history")));
    a.open_query(Some("health".into()));
    assert_eq!(a.av.on(), "firing", "Health opens with Firing");
    a.av.inner = "firing";
    // i takes the selected row's fix to its queue item; a row with no fix keeps the key.
    a.av.table.sel = 0;
    a.handle(key('i'));
    assert_eq!((a.tab, a.qv.table.view.q.as_str()), (Tab::Flow, "ar-9"));
}

#[test]
fn d_opens_deliverables_read_or_not_and_p_leaves_its_search_alone() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Projects, tx);
    a.deliverables_read.busy = true;
    a.handle(Msg::Projects(Box::new(loaded())));
    // still reading, or failed: d shows it saying so, and d or Esc goes back
    a.handle(key('d'));
    assert!(a.pv.dfocus);
    assert!(screen(&mut a, 140, 30).contains("reading fleet-bench epics"));
    a.handle(key('d'));
    assert!(!a.pv.dfocus);
    a.deliverables = Some(Err("fleet-bench epics: exit 2".into()));
    a.handle(key('d'));
    assert!(screen(&mut a, 140, 30).contains("exit 2"));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(!a.pv.dfocus);
    // read: d moves the keys, / types into the table's search (a capital P is text there)
    a.deliverables = Some(Ok(hub_core::deliverables::Deliverables::default()));
    a.handle(key('d'));
    assert!(a.pv.dfocus);
    a.handle(key('/'));
    assert!(a.hints().contains("type, Enter submits"), "{}", a.hints());
    a.handle(key('P'));
    assert_eq!(a.pv.dv.typing.as_deref(), Some("P"));
    assert!(a.prv.said.is_none() && a.tv.said.is_none());
}

#[test]
fn left_right_walk_the_list_sprints_deliverables_coverage_and_ladder() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Projects, tx);
    a.projects_read.busy = true;
    a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
    a.handle(Msg::Projects(Box::new(loaded())));
    let on = |a: &App| a.pv.top();
    assert_eq!(on(&a), Some("list"));
    a.handle(arrow(KeyCode::Right));
    assert_eq!(on(&a), Some("sprints"));
    let s = screen(&mut a, 140, 30);
    assert!(s.contains(" Projects [Sprints 0] Deliverables "), "{s}");
    a.handle(arrow(KeyCode::Right));
    assert_eq!(on(&a), Some("deliverables"));
    assert!(!a.coverage_read.busy, "Coverage reads only once it shows");
    a.handle(arrow(KeyCode::Right));
    assert_eq!(on(&a), Some("ladder"));
    assert!(a.coverage_read.busy, "the Ladder reads Coverage too");
    assert!(screen(&mut a, 140, 60).contains("Coverage  reading the department stores"));
    a.handle(arrow(KeyCode::Left));
    a.handle(arrow(KeyCode::Right));
    a.handle(Msg::Coverage(Box::default()));
    assert!(!a.coverage_read.busy, "a second show queued a 2nd read");
    a.handle(arrow(KeyCode::Left));
    a.handle(arrow(KeyCode::Right));
    assert!(
        !a.coverage_read.busy,
        "Coverage shown again read a fresh answer"
    );
    a.coverage_at = std::time::Instant::now().checked_sub(COVERAGE_REFRESH);
    a.handle(arrow(KeyCode::Left));
    a.handle(arrow(KeyCode::Right));
    assert!(
        a.coverage_read.busy,
        "a stale Coverage shown again was not read"
    );
    a.handle(arrow(KeyCode::Right));
    assert_eq!(on(&a), Some("list"));
    a.handle(arrow(KeyCode::Left));
    assert_eq!(on(&a), Some("ladder"));
    // typing in the list's search, an arrow is the search's
    a.handle(arrow(KeyCode::Right));
    a.handle(key('/'));
    a.handle(arrow(KeyCode::Left));
    assert_eq!(on(&a), Some("list"));
    a.handle(arrow(KeyCode::Esc));
}

/// `hub --tab board` and a row's or child list's link open Tasks, every project's rows, and
/// entering Projects closes them again.
#[test]
fn board_and_row_links_open_tasks_and_projects_is_the_list_again() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Projects, tx);
    a.projects_read.busy = true;
    a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
    a.handle(Msg::Projects(Box::new(loaded())));
    let on = |a: &App| a.pv.top();
    // `hub --tab board` opens Tasks, every project's rows; `tasks <search>` searches them.
    let rows = |a: &App| (a.tab, a.pv.open, a.tv.project.is_none(), on(a));
    let (t, q) = crate::tabreq::parse("board").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(rows(&a), (Tab::Tasks, true, true, None));
    assert!(a.tv.table.view.q.is_empty(), "board is no search");
    let (t, q) = crate::tabreq::parse("tasks id:=ar-1").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(
        (rows(&a), a.tv.table.view.q.as_str()),
        ((Tab::Tasks, true, true, None), "id:=ar-1")
    );
    // A row's link (links::Kind::Row, `projects rows/<id>`) is Tasks searched to it, on the
    // default chip, which lists an open epic it names (hub-core `Row::PIN`).
    a.tv.table.view.state = "epics".into();
    a.go(Tab::Home);
    a.follow(&Link::to(Kind::Row, "ar-2"));
    assert_eq!(
        (rows(&a), a.tv.table.view.q.as_str()),
        ((Tab::Tasks, true, true, None), "id:=ar-2")
    );
    assert!(
        a.tv.table.view.state.is_empty(),
        "the link opens the default chip"
    );
    // A child list's link searches every open row; a flow target's `tasks open` is a chip.
    a.follow(&Link::to(Kind::Children, "ar-2"));
    assert_eq!(
        (a.tv.table.view.state.as_str(), a.tv.table.view.q.as_str()),
        ("tree", "tag:=of/ar-2")
    );
    // `hub tab 'projects rows/<id>'`, the row's page address, opens the same search.
    a.handle(Msg::Tab(Tab::Projects, Some("rows/ar-3".into())));
    assert_eq!(
        (rows(&a), a.tv.table.view.q.as_str()),
        ((Tab::Tasks, true, true, None), "id:=ar-3")
    );
    a.handle(Msg::Tab(Tab::Tasks, Some("open".into())));
    assert_eq!(
        (a.tv.table.view.state.as_str(), a.tv.table.view.q.as_str()),
        ("open", "")
    );
    // Projects is the list again: every project's rows are Tasks'.
    a.go(Tab::Projects);
    assert_eq!(rows(&a), (Tab::Projects, false, true, Some("list")));
}

#[test]
fn a_project_page_left_for_tasks_is_there_on_the_way_back() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Projects, tx);
    a.projects_read.busy = true;
    a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
    a.handle(Msg::Projects(Box::new(loaded())));
    a.handle(arrow(KeyCode::Enter));
    a.handle(arrow(KeyCode::Right));
    a.tv.table.view.q = "mine".into();
    let page = |a: &App| (a.tab, a.pv.open, a.tv.project.clone(), a.pv.inner);
    let was = page(&a);
    assert!(
        was.2.is_some() && was.3 != "overview",
        "a page on its second tab"
    );
    // Tasks is every project's rows, from a clean view, and a row's link searches them.
    a.go(Tab::Tasks);
    assert_eq!(
        (a.tv.project.is_none(), a.tv.table.view.q.as_str()),
        (true, "")
    );
    a.follow(&Link::to(Kind::Row, "ar-2"));
    assert_eq!(a.tv.table.view.q, "id:=ar-2");
    // Projects is the page it left: the project, its inner tab and its rows' search.
    a.go(Tab::Projects);
    assert_eq!(page(&a), (Tab::Projects, true, was.2, was.3));
    assert_eq!(a.tv.table.view.q, "mine");
    // The list leaves nothing to come back to.
    a.handle(arrow(KeyCode::Backspace));
    a.go(Tab::Tasks);
    a.go(Tab::Projects);
    assert_eq!((a.pv.open, a.pv.top()), (false, Some("list")));
}

#[test]
fn deliverables_read_only_while_they_show_and_the_tick_rereads_them_there() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Projects, tx);
    a.projects_read.busy = true;
    a.handle(Msg::Projects(Box::new(loaded())));
    a.go(Tab::Home);
    a.go(Tab::Projects);
    a.handle(Msg::Tick);
    assert!(!a.deliverables_read.busy, "read behind the list");
    a.handle(key('d'));
    assert!(
        a.deliverables_read.busy,
        "showing Deliverables did not read it"
    );
    a.handle(Msg::Deliverables(Err("x".into())));
    assert!(!a.deliverables_read.busy);
    a.handle(Msg::Tick);
    assert!(!a.deliverables_read.busy, "the tick re-read a fresh answer");
    // A stale answer is left while the list shows, and read again once Deliverables does.
    a.deliverables_at = std::time::Instant::now().checked_sub(DELIVERABLES_REFRESH);
    a.handle(key('d'));
    assert_eq!(a.pv.top(), Some("list"));
    a.handle(Msg::Tick);
    assert!(!a.deliverables_read.busy, "the tick read behind the list");
    a.handle(key('d'));
    assert!(
        a.deliverables_read.busy,
        "a stale answer was not read on showing"
    );
}

#[test]
fn the_tick_rereads_red_fixes_only_after_reds_refresh_and_r_reads_at_once() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Alerts, tx);
    a.handle(Msg::Reds(Err("x".into())));
    assert!(!a.reds_read.busy);
    // A fresh answer: the tick leaves it alone (one read is about 6s of fleet-bench).
    a.handle(Msg::Tick);
    assert!(!a.reds_read.busy, "the tick re-read a fresh answer");
    // r always reads.
    a.handle(key('r'));
    assert!(a.reds_read.busy, "r did not read red fixes");
    a.reds_read.done();
    // An answer older than REDS_REFRESH is re-read on the tick.
    a.reds_at = std::time::Instant::now().checked_sub(REDS_REFRESH);
    a.handle(Msg::Tick);
    assert!(a.reds_read.busy, "the tick did not re-read a stale answer");
}

#[test]
fn hub_tab_ci_lands_on_infras_ci_section() {
    let mut a = infra_app();
    let (t, q) = crate::tabreq::parse("ci").unwrap();
    a.handle(Msg::Tab(t, q));
    let s = screen(&mut a, 160, 12);
    assert_eq!(a.tab, Tab::Infra);
    assert!(top(&s).starts_with("CI RUNNERS  3 running"), "{s}");
    // Machines the same way, its headline tiles first, and n/N step between the section
    // headings from there (a short screen, so the pools are a scroll away).
    let (t, q) = crate::tabreq::parse("machines").unwrap();
    a.handle(Msg::Tab(t, q));
    let s = screen(&mut a, 160, 6);
    assert!(top(&s).starts_with("NODES "), "{s}");
    a.handle(key('n'));
    let s = screen(&mut a, 160, 6);
    assert!(top(&s).starts_with("JOB KINDS ("), "{s}");
    a.handle(key('N'));
    assert!(top(&screen(&mut a, 160, 6)).starts_with("NODES "));
}

#[test]
fn printed_infra_shows_every_inner_tab_under_the_strip() {
    let mut a = infra_app();
    a.handle(Msg::Tab(Tab::Infra, None));
    a.infra_all = true;
    let s = screen(&mut a, 160, 400);
    let at = |t: &str| s.find(t).unwrap_or_else(|| panic!("{t} missing: {s}"));
    for w in [
        "[Machines]",
        "MACHINES (",
        "JOB KINDS (",
        "CI RUNNERS",
        "CI MACHINES (",
        "+ 3 jobs running",
        "WAITING FOR A RUNNER (",
        "Local Unity ",
        "PIPELINES",
        "Enter opens",
    ]
    .windows(2)
    {
        assert!(at(w[0]) < at(w[1]), "{} after {}: {s}", w[1], w[0]);
    }
}

/// Infra's inner-tab strip as it opens, on Machines.
const INFRA_STRIP_TOP: &str =
    "[Machines] CI runners  Runs  Pipelines  Tests  Jobs  Providers   <- -> switch";

#[test]
fn infra_ends_on_providers_and_right_wraps_to_machines() {
    let mut a = infra_app();
    let (t, q) = crate::tabreq::parse("infra providers").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(a.infra_inner, "providers");
    let s = screen(&mut a, 160, 200);
    assert!(
        top(&s).starts_with(" Machines  CI runners  Runs  Pipelines  Tests  Jobs [Providers]"),
        "{s}"
    );
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right))));
    assert_eq!(a.infra_inner, "machines");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Left))));
    assert_eq!(a.infra_inner, "providers");
}

#[test]
fn infra_leads_with_its_strip_and_left_right_switch() {
    let mut a = infra_app();
    a.handle(Msg::Tab(Tab::Infra, None));
    let s = screen(&mut a, 160, 200);
    let bar = s.lines().next().unwrap();
    assert!(
        bar.contains("Alerts  Infra") && !bar.contains("Machines"),
        "{s}"
    );
    assert!(
        top(&s).starts_with(INFRA_STRIP_TOP),
        "the strip is the first line: {s}"
    );
    // What is red is Alerts' now: no health, red now or fixes here.
    assert!(
        !s.contains("HEALTH") && !s.contains("RED NOW") && !s.contains("RED FIXES"),
        "{s}"
    );
    // Machines holds the machines and the pools, in that order; CI is its own.
    assert_eq!(a.infra_inner, "machines");
    let at = |s: &str, t: &str| s.find(t).unwrap_or_else(|| panic!("{t} missing: {s}"));
    assert!(at(&s, "MACHINES (") < at(&s, "JOB KINDS ("), "{s}");
    assert!(!s.contains("GOVERNOR") && !s.contains("POWER"), "{s}");
    assert!(!s.contains("CI RUNNERS"), "{s}");
    let right = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right)));
    a.handle(right());
    let s = screen(&mut a, 160, 200);
    assert!(top(&s).starts_with(" Machines [CI runners]"), "{s}");
    assert!(
        s.contains("CI RUNNERS") && !s.contains("JOB KINDS ("),
        "{s}"
    );
    // Runs, Pipelines and Tests, then Jobs.
    for (inner, title) in [
        ("runs", "RUNS"),
        ("pipelines", "PIPELINES"),
        ("tests", "TESTS"),
    ] {
        a.handle(right());
        assert_eq!(a.infra_inner, inner);
        let s = screen(&mut a, 160, 200);
        assert!(s.contains(title) && !s.contains("CI RUNNERS"), "{s}");
    }
    a.handle(right());
    let s = screen(&mut a, 160, 200);
    assert!(
        top(&s).starts_with(" Machines  CI runners  Runs  Pipelines  Tests [Jobs]"),
        "{s}"
    );
    assert!(
        s.contains("Enter opens the table") && !s.contains("JOB KINDS ("),
        "{s}"
    );
    // Right from Jobs is Providers (the wrap: the test below); Left back again.
    a.handle(right());
    assert_eq!(a.infra_inner, "providers");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Left))));
    assert_eq!(a.infra_inner, "jobs");
    // An inner tab's own name opens it; a name that moved goes to its new tab.
    let (t, q) = crate::tabreq::parse("infra machines").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(a.infra_inner, "machines");
    // The `ci` words land on Runners; each new inner tab's name opens it.
    for (req, inner) in [
        ("infra ci", "runners"),
        ("ci", "runners"),
        ("infra runners", "runners"),
        ("infra pipelines", "pipelines"),
        ("infra runs", "runs"),
        ("infra tests", "tests"),
    ] {
        let (t, q) = crate::tabreq::parse(req).unwrap();
        a.handle(Msg::Tab(t, q));
        assert_eq!((a.tab, a.infra_inner), (Tab::Infra, inner), "{req}");
        a.infra_open = None;
    }
    a.alerts_read.busy = true;
    a.reds_read.busy = true;
    let (t, q) = crate::tabreq::parse("infra red").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!((a.tab, a.seek), (Tab::Alerts, Some("firing")));
}

#[test]
fn infra_table_keys_go_to_the_inner_tabs_table_and_c_passes_them_on() {
    let mut a = infra_app();
    a.handle(Msg::Tab(Tab::Infra, None));
    assert_eq!(a.infra_inner, "machines");
    a.handle(key('f'));
    assert_eq!(a.itab.views[0].view.state, "busy");
    assert!(
        a.infra_open != Some(Opened::Jobs),
        "f is the machines table's, not the jobs table's"
    );
    a.handle(key('c'));
    a.handle(key('f'));
    assert!(
        !a.itab.views[1].view.is_default(),
        "c gave the keys to the pools"
    );
    // A `c` typed into a query is the query's.
    a.handle(key('/'));
    a.handle(key('c'));
    assert_eq!(a.itab.views[1].typing.as_deref(), Some("c"));
    // Esc drops the draft, then clears the view, then is the page's again.
    for _ in 0..2 {
        a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    }
    assert!(a.itab.views[1].is_default());
    // The old Cloud name opens Machines under its chip; the old Governor name opens it.
    for word in ["infra governor", "infra cloud"] {
        let (t, q) = crate::tabreq::parse(word).unwrap();
        a.handle(Msg::Tab(t, q));
        assert_eq!((a.tab, a.infra_inner), (Tab::Infra, "machines"), "{word}");
    }
    assert_eq!(a.itab.focus("machines"), Some(0));
    assert_eq!(a.itab.views[0].view.state, "cloud");
}

#[test]
fn infra_draws_its_strip_first_while_prometheus_is_still_read() {
    let mut a = app(Tab::Infra);
    a.infra = None;
    let body: Vec<String> = a.body(160, None).0.iter().map(crate::fit::plain).collect();
    assert!(
        body[0].starts_with("[Machines] CI runners  Runs  Pipelines  Tests  Jobs"),
        "{body:?}"
    );
    assert_eq!(body[1], "Reading Prometheus...");
}

#[test]
fn infra_strip_counts_red_ci_lines_on_runners_and_red_pipelines() {
    let mut a = infra_app();
    a.tab = Tab::Infra;
    let strip = |a: &App| {
        a.body(160, None)
            .0
            .iter()
            .map(crate::fit::plain)
            .find(|l| l.contains("<- -> switch"))
            .unwrap()
    };
    assert!(
        strip(&a).starts_with("[Machines] CI runners  Runs  Pipelines  Tests  Jobs"),
        "{}",
        strip(&a)
    );
    if let Some(i) = a.infra.as_mut() {
        i.ci.red = hub_core::display::Shown::notes(["queued job needs gpu"]);
    }
    assert!(
        strip(&a).starts_with("[Machines] CI runners 1  Runs"),
        "{}",
        strip(&a)
    );
    // A red pipeline counts on Pipelines.
    a.pipes = Some(hub_core::pipelines::Pipelines {
        red: 2,
        ..Default::default()
    });
    assert!(strip(&a).contains("  Pipelines 1  "), "{}", strip(&a));
}

#[test]
fn infra_body_fits_80_columns() {
    // `hub --once` prints body lines as they are, with no terminal to cut them (rule 11).
    let mut a = infra_app();
    a.tab = Tab::Infra;
    a.infra_inner = "jobs";
    let lines = a.body(80, None).0;
    assert!(lines
        .iter()
        .any(|l| crate::fit::plain(l).contains("Enter opens")));
    for l in lines {
        let t = crate::fit::plain(&l);
        assert!(
            unicode_width::UnicodeWidthStr::width(t.as_str()) <= 80,
            "{t}"
        );
    }
}

#[test]
fn enter_opens_the_jobs_table_and_esc_comes_back() {
    let mut a = infra_app();
    a.handle(Msg::Tab(Tab::Infra, None));
    // On Machines and CI, Enter opens the selected row's record; on Jobs, the jobs table.
    a.infra_inner = "jobs";
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(a.infra_open, Some(Opened::Jobs));
    let s = screen(&mut a, 120, 20);
    // The Jobs section's head and lines lead; its state chips follow them.
    assert!(
        s.lines()
            .any(|l| l.trim_start().starts_with("all 1  running 0")),
        "{s}"
    );
    assert!(s.lines().last().unwrap().contains("Esc back"), "{s}");
    // A filter clears first; the next Esc goes back to the summary.
    a.handle(key('f'));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert_eq!(a.infra_open, Some(Opened::Jobs));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert_ne!(a.infra_open, Some(Opened::Jobs));
    assert_eq!(
        a.infra_inner, "jobs",
        "Esc comes back to the Jobs inner tab"
    );
    // `hub --tab jobs` opens the table straight away.
    let (t, q) = crate::tabreq::parse("jobs").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(a.infra_open, Some(Opened::Jobs));
}

#[test]
fn a_schedules_read_still_going_is_not_due_again() {
    let mut a = app(Tab::Schedules);
    assert!(a.schedules_due(), "never read");
    a.schedules_read.busy = true;
    assert!(
        !a.schedules_due(),
        "a tick must not queue a read behind this one"
    );
    a.handle(Msg::Schedules(Box::default()));
    assert!(!a.schedules_due(), "just read");
}

#[test]
fn enter_on_schedules_opens_the_pane_and_an_agentctl_row_its_runner_page() {
    let mut a = app(Tab::Schedules);
    a.schedules_read.busy = true;
    a.handle(Msg::Schedules(Box::new(Schedules {
        rows: vec![
            schedule("ci", "app / Tests", ""),
            schedule("agentctl", "dream", "dream"),
        ],
        ..Default::default()
    })));
    let key = |c| Msg::Input(Event::Key(KeyEvent::from(c)));
    a.handle(key(KeyCode::Enter));
    assert!(a.sv.open);
    a.handle(key(KeyCode::Esc));
    assert!(!a.sv.open, "Esc closes the pane before it clears the view");
    a.handle(key(KeyCode::Char('j')));
    a.fleet_runner_read.busy = true;
    a.handle(key(KeyCode::Enter));
    assert_eq!(
        (a.tab, a.sessions_inner, a.fleet_page.as_deref()),
        (Tab::Sessions, "runners", Some("dream"))
    );
}

#[test]
fn a_refresh_keeps_the_selected_schedule_and_a_query_takes_every_key() {
    let mut a = app(Tab::Schedules);
    let rows = |r: Vec<Schedule>| {
        Msg::Schedules(Box::new(Schedules {
            rows: r,
            ..Default::default()
        }))
    };
    a.schedules_read.busy = true;
    a.handle(rows(vec![schedule("ci", "a", ""), schedule("ci", "b", "")]));
    let key = |c| Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char(c))));
    a.handle(key('j'));
    a.schedules_read.busy = true;
    a.handle(rows(vec![
        schedule("ci", "new", ""),
        schedule("ci", "a", ""),
        schedule("ci", "b", ""),
    ]));
    assert_eq!(a.selected_schedule().map(|r| r.id.as_str()), Some("b"));
    a.handle(key('/'));
    a.handle(key('q'));
    a.handle(key('2'));
    assert!(!a.quit && a.tab == Tab::Schedules);
    assert_eq!(a.sv.table.typing.as_deref(), Some("q2"));
}

#[test]
fn a_narrow_tab_bar_keeps_every_digit_and_the_open_tab_s_title() {
    let a = app(Tab::Schedules);
    let bar: String = a
        .tab_bar(80)
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(
        bar.starts_with(" HUB  1  2  3  4  5  6  7  8  9  0  Infra  Releases  Schedules "),
        "{bar:?}"
    );
    let wide: String = a
        .tab_bar(150)
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(wide.contains(" 2 Home "), "{wide:?}");
}

#[test]
fn number_keys_switch_pages_and_q_quits() {
    let mut a = app(Tab::Home);
    let key = |c| Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char(c))));
    (a.alerts_read.busy, a.reds_read.busy) = (true, true);
    a.reports_read.busy = true;
    a.handle(key('3'));
    assert_eq!(a.tab, Tab::Reports);
    a.handle(key('7'));
    assert_eq!(a.tab, Tab::Log);
    a.polls.settings.read.busy = true;
    a.handle(key('9'));
    assert_eq!(a.tab, Tab::Settings);
    a.handle(key('0'));
    assert_eq!(a.tab, Tab::Alerts, "0 opens the tenth tab");
    // The ops tabs after Alerts are past the tenth: Tab reaches them and no digit does.
    assert_eq!(
        (Tab::Infra.digit(), Tab::by_digit('1')),
        (' ', Some(Tab::Overview))
    );
    a.handle(Msg::Tab(Tab::Infra, None));
    assert_eq!((a.tab, a.seek), (Tab::Infra, None));
    a.handle(key('q'));
    assert!(a.quit);
}

#[test]
fn esc_quits_a_popup_only_when_nothing_is_left_to_close() {
    let esc = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc)));
    // Negative control: the tmux hub pane is never closed by Esc.
    let mut a = app(Tab::Home);
    a.handle(esc());
    assert!(!a.quit);
    // A popup: Esc first backs out of the jobs table, then quits.
    let mut a = app(Tab::Infra);
    a.popup = true;
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(a.infra_open, Some(Opened::Jobs));
    a.handle(esc());
    assert!(a.infra_open != Some(Opened::Jobs) && !a.quit);
    a.handle(esc());
    assert!(a.quit);
    // An open menu keeps its Esc.
    let mut a = app(Tab::Flow);
    a.popup = true;
    a.qv.menu = Some(crate::actmenu::Menu::new("item x", vec![]));
    a.handle(esc());
    assert!(a.qv.menu.is_none() && !a.quit);
    a.handle(esc());
    assert!(a.quit);
}

#[test]
fn a_start_query_opens_its_infra_section() {
    let (t, q) = crate::tabreq::parse("infra ci").unwrap();
    let mut a = app(t);
    a.open_query(q);
    assert_eq!((a.tab, a.seek), (Tab::Infra, Some("ci")));
}

#[test]
fn only_a_run_starting_or_ending_wakes_the_jobs_page() {
    let a = app(Tab::Infra);
    let st = &a.paths.agentctl;
    assert!(is_job_file(&a.paths, &st.join("runs.jsonl")));
    assert!(is_job_file(&a.paths, &st.join("dream/run")));
    assert!(!is_job_file(&a.paths, &st.join("dream.stdout.log")));
    assert!(is_job_file(&a.paths, &a.paths.unity_runs));
}

/// agentctl's dir and each job dir are watched flat: a job's own tree (an opencode lane's
/// sandbox) takes one inotify watch per dir in it. A job dir made later is watched too.
#[test]
fn the_jobs_watch_stops_at_each_job_dir() {
    use notify::event::{CreateKind, EventKind};
    let mut a = app(Tab::Infra);
    let st = std::env::temp_dir().join(format!("hub-tui-jobdirs-{}", std::process::id()));
    std::fs::create_dir_all(st.join("opencode-nim/run/tmp/bats-run-x")).unwrap();
    std::fs::write(st.join("runs.jsonl"), "").unwrap();
    a.paths.agentctl = st.clone();
    let w = a.watched();
    let _ = std::fs::remove_dir_all(&st);
    assert!(w.contains(&(st.clone(), false)));
    assert!(w.contains(&(st.join("opencode-nim"), false)));
    assert!(w
        .iter()
        .all(|(p, _)| !p.starts_with(st.join("opencode-nim/run"))));
    assert!(
        !w.contains(&(st.join("runs.jsonl"), false)),
        "a file is no job dir"
    );
    let made = |kind, p: PathBuf| notify::Event::new(kind).add_path(p);
    let folder = EventKind::Create(CreateKind::Folder);
    assert_eq!(
        new_job_dir(&a.paths, &made(folder, st.join("dream"))),
        Some(st.join("dream"))
    );
    assert_eq!(
        new_job_dir(&a.paths, &made(folder, st.join("opencode-nim/run/tmp/y"))),
        None
    );
    let job = |e: &notify::Event| job_msg(&a.paths, e);
    assert!(matches!(
        job(&made(folder, st.join("dream"))),
        Some(Msg::JobDir(_))
    ));
    assert!(matches!(
        job(&made(folder, st.join("dream/run"))),
        Some(Msg::Files)
    ));
    let file = EventKind::Create(CreateKind::File);
    assert_eq!(
        new_job_dir(&a.paths, &made(file, st.join("dream.stdout.log"))),
        None
    );
}

#[test]
fn a_read_opening_a_watched_file_is_not_a_change() {
    use notify::event::{AccessKind, AccessMode, CreateKind, DataChange, ModifyKind};
    use notify::event::{RemoveKind, RenameMode};
    use notify::EventKind;
    assert!(!is_write(&EventKind::Access(AccessKind::Open(
        AccessMode::Any
    ))));
    assert!(!is_write(&EventKind::Access(AccessKind::Close(
        AccessMode::Read
    ))));
    assert!(is_write(&EventKind::Modify(ModifyKind::Data(
        DataChange::Any
    ))));
    assert!(is_write(&EventKind::Modify(ModifyKind::Name(
        RenameMode::To
    ))));
    assert!(is_write(&EventKind::Create(CreateKind::File)));
    assert!(is_write(&EventKind::Remove(RemoveKind::File)));
}

#[test]
fn a_read_asked_for_during_one_runs_once_after_it() {
    let mut r = Read::default();
    assert!(r.want());
    assert!(!r.want());
    assert!(!r.want());
    assert!(r.done(), "one more read for the asks that came during it");
    assert!(!r.done(), "and only one");
}

#[test]
fn a_log_with_no_reference_says_so_instead_of_reading() {
    let mut a = jobs_app();
    let mut j = hub_core::jobs::Job::new(
        hub_core::jobs::Source::Unity,
        "gate",
        hub_core::jobs::State::Done,
    );
    j.url = Some("https://example.test/run/1".into());
    a.jobs = Some(Jobs {
        at: 0,
        window_secs: 86400,
        jobs: vec![j],
        errors: vec![],
        ci: None,
    });
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    let s = screen(&mut a, 100, 20);
    assert!(s.contains("--- log: unity gate"), "{s}");
    assert!(s.contains("o opens it in the browser"), "{s}");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(a.jv.log.is_none());
}

#[test]
fn an_open_log_shows_its_tail_and_scrolls_back() {
    let mut a = jobs_app();
    let mut j = hub_core::jobs::Job::new(
        hub_core::jobs::Source::Agentctl,
        "task",
        hub_core::jobs::State::Done,
    );
    j.log = Some(LogRef::Journal {
        invocation: "task".into(),
    });
    a.jobs = Some(Jobs {
        at: 0,
        window_secs: 86400,
        jobs: vec![j],
        errors: vec![],
        ci: None,
    });
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    let generation = a.jv.log.as_ref().unwrap().generation;
    let text: String = (1..=100).map(|n| format!("line {n}\n")).collect();
    a.handle(Msg::Log(generation, Ok(text)));
    let s = screen(&mut a, 60, 20);
    assert!(s.contains("line 100") && !s.contains("line 92 "), "{s}");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char('K')))));
    let s = screen(&mut a, 60, 20);
    assert!(!s.contains("line 100") && s.contains("line 92 "), "{s}");
    // A read for a pane since reopened is dropped.
    a.handle(Msg::Log(generation + 5, Ok("stale".into())));
    assert!(!screen(&mut a, 60, 20).contains("stale"));
}

/// Tab and Shift-Tab step every tab in layout order but Daily: from Projects, Tab opens Tasks,
/// then Flow; Alerts leads Ops, so Tab from Settings opens Alerts, then
/// Infra. The retired `agents` and `ops` names open the Overview, where their cards are now.
#[test]
fn tab_steps_the_layout_and_the_retired_roots_open_the_overview() {
    let mut a = app(Tab::Projects);
    a.handle(arrow(KeyCode::Tab));
    assert_eq!(a.tab, Tab::Tasks);
    a.handle(arrow(KeyCode::Tab));
    assert_eq!(a.tab, Tab::Flow);
    let mut a = app(Tab::Settings);
    a.handle(arrow(KeyCode::Tab));
    assert_eq!(a.tab, Tab::Alerts);
    a.handle(arrow(KeyCode::Tab));
    assert_eq!(a.tab, Tab::Infra);
    a.handle(arrow(KeyCode::BackTab));
    assert_eq!(a.tab, Tab::Alerts);
    assert_eq!(Tab::parse("agents"), Some(Tab::Overview));
    assert_eq!(Tab::parse("Ops"), Some(Tab::Overview));
}

/// The tab bar's clock reads the App's pinned instant, not the wall clock: a test pins it, so
/// two renders of one screen match even when a minute turns between them.
#[test]
fn renders_read_the_pinned_clock() {
    let mut a = app(Tab::Home);
    let at = |h: i64| 1_797_000_000 + h * 3600;
    a.seams.now = Some(at(0));
    let first = screen(&mut a, 200, 10);
    assert!(
        first
            .lines()
            .next()
            .unwrap()
            .contains(&crate::fmt::clock(at(0), at(0))),
        "{first}"
    );
    assert_eq!(
        screen(&mut a, 200, 10),
        first,
        "the same instant draws the same screen"
    );
    // NEGATIVE CONTROL: another pinned instant draws another clock.
    a.seams.now = Some(at(5));
    let later = screen(&mut a, 200, 10);
    let bar = later.lines().next().unwrap();
    assert!(bar.contains(&crate::fmt::clock(at(5), at(5))), "{later}");
    assert!(!bar.contains(&crate::fmt::clock(at(0), at(0))), "{later}");
}

/// Every body line of the page at 80 columns, as `hub --once` prints them uncut (rule 11).
fn fits_80(a: &App) -> String {
    let lines: Vec<String> = a.body(80, None).0.iter().map(crate::fit::plain).collect();
    for t in &lines {
        assert!(
            unicode_width::UnicodeWidthStr::width(t.as_str()) <= 80,
            "{t}"
        );
    }
    lines.join("\n")
}

#[test]
fn home_body_fits_80_columns() {
    let mut a = app(Tab::Home);
    a.night = Some(hub_core::briefing::Night {
        rows: vec![hub_core::briefing::NightRow {
            area: hub_core::briefing::Area {
                name: "Workers overnight",
                level: hub_core::briefing::Level::Bad,
                line: hub_core::display::Shown::note(&"a long line about the workers ".repeat(6)),
                details: vec![],
                link: "#sessions/runners",
            },
            fix: None,
        }],
        ..Default::default()
    });
    let out = fits_80(&a);
    assert!(
        out.contains("NEEDS YOU") && out.contains("Workers overnight"),
        "{out}"
    );
}

#[test]
fn log_day_body_fits_80_columns() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.boards.as_mut().unwrap().rec = Some(serde_json::json!({
        "date": "2026-11-03", "live": true, "gathered_at": "2026-11-03T12:26:03-0800",
        "merged": [{"repo": ".dotfiles", "project": "dotfiles", "merged_at": "2026-11-03T18:07:38Z", "area": "Agent runtime"}],
        "bench": {"headline": "bench 24h: 108 sessions",
                  "sessions": [{"target": "hub/a-very-long-session-name-for-the-dotfiles:1", "phase": "6/6",
                                "working_h": 18.3, "waiting_h": 0.6, "prs_merged": 7, "ci_reds": 0}]},
        "timeline": ["2026-11-03 12:06  lab/agent-10:1  stage NEEDS -> WORKING, and a long tail of words past the edge"]
    }));
    a.log_go("day");
    let out = fits_80(&a);
    assert!(out.contains("2026-11-03"), "{out}");
}
