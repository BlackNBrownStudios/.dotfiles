use super::*;
use agent_core::board_feed;

#[test]
fn read_sessions_now_fills_everything_the_tab_draws() {
    // `--once` has no workers: a source left out here is a part missing from the printed page.
    let mut a = app(Tab::Sessions);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.seams.gather = fixture_sessions;
    a.read_sessions_now();
    assert!(a.controls.capacity.is_some(), "the header has its parts");
    assert!(
        !a.controls.rows().is_empty(),
        "the snapshot reached the table"
    );
    let ran = fake.0.lock().unwrap().join("\n");
    assert!(ran.contains("agentctl-session-outcomes ended"), "{ran}");
    assert!(
        !ran.contains("fleet-dispatch headroom"),
        "the header reads headroom.json: {ran}"
    );
}

#[test]
fn o_on_the_queue_tab_opens_the_agents_overview_through_the_shared_grafana_path() {
    // `o` is not a Queue key (queuetab::key passes it), so the app-wide `o` handles it;
    // Queue has trends in Grafana and no dashboard named.
    assert_eq!(Tab::Flow.dashboard(), Some("kb-agents-overview"));
    let mut a = app(Tab::Flow);
    assert_eq!(
        queuetab::QueueView::default().key(
            KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
            Some(&queuetab::tests::fixture()),
            &[],
            10,
            jobs::now()
        ),
        queuetab::Ask::Pass
    );
    // With no Grafana known nothing opens and nothing is spawned.
    a.handle(key('o'));
    assert!(!a.quit);
}

#[test]
fn a_queue_request_opens_the_table_on_the_chip_an_old_section_id_names() {
    let mut a = app(Tab::Flow);
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    a.open_query(Some("waiting".into()));
    assert_eq!(a.qv.table.view.state, "needs you");
    let s = screen(&mut a, 140, 30);
    assert!(
        s.contains("Pick a side") && !s.contains("Fix the menu"),
        "{s}"
    );
    // Any other word is the query, over every state.
    a.open_query(Some("project:dotfiles".into()));
    assert_eq!(
        (a.qv.table.view.state.as_str(), a.qv.table.view.q.as_str()),
        ("all", "project:dotfiles")
    );
    let s = screen(&mut a, 140, 30);
    assert!(s.contains("Next") && !s.contains("Pick a side"), "{s}");
    // No query leaves the view as it is.
    a.open_query(None);
    assert_eq!(a.qv.table.view.q, "project:dotfiles");
}

#[test]
fn typing_a_queue_query_keeps_every_key_for_the_query_and_the_footer_says_so() {
    let esc = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc)));
    let mut a = app(Tab::Flow);
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    a.handle(key('/'));
    a.handle(key('3'));
    a.handle(key('q'));
    a.handle(key('g'));
    assert!(a.qv.table.typing.as_deref() == Some("3qg") && a.tab == Tab::Flow && !a.quit);
    let s = screen(&mut a, 140, 30);
    assert!(
        s.lines()
            .last()
            .unwrap()
            .contains("Enter applies, Esc cancels"),
        "{s}"
    );
    a.handle(esc());
    assert!(a.qv.table.typing.is_none() && !a.quit);
    // Enter opens the selected row's detail, Esc closes it.
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    let s = screen(&mut a, 140, 40);
    assert!(
        s.contains("HISTORY  reading...") && s.contains("timeline"),
        "{s}"
    );
    a.handle(esc());
    assert!(!a.qv.detail && !a.quit);
}

#[test]
fn the_queue_tab_leads_with_the_line_and_its_keys_walk_it() {
    let mut a = app(Tab::Flow);
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    a.handle(Msg::Stages(Box::new(hub_core::stage_switch::Stages::of(
        Ok(agent_core::stages::fixture()),
        &Default::default(),
    ))));
    // The six states on one row, the links on theirs. An amber verdict line heads nothing
    // it is said under the links, and the first state opens.
    let top = |a: &mut App| {
        a.page_lines(180)
            .iter()
            .take(8)
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
    };
    let has = |t: &[String], s: &str| t.iter().any(|l| l.contains(s));
    let t = top(&mut a);
    assert!(t[0].starts_with("FLOW  reading"), "{t:?}");
    assert!(
        t[1].starts_with("INBOX -> agent board -> up next -> running"),
        "{t:?}"
    );
    assert!(!has(&t, "Bottleneck"), "{t:?}");
    // `]` walks entry by entry: intake, agent board (with dispatch's line), promote, up next.
    for _ in 0..2 {
        press(&mut a, KeyCode::Char(']'));
    }
    let t = top(&mut a);
    assert!(has(&t, "-> AGENT BOARD ->"), "{t:?}");
    assert!(has(&t, "dispatch: Dispatch paused 2h00m"), "{t:?}");
    for _ in 0..3 {
        press(&mut a, KeyCode::Char(']'));
    }
    assert!(
        has(&top(&mut a), "links 24h  intake -  promote -  DISPATCH -"),
        "{:?}",
        top(&mut a)
    );
    a.handle(Msg::Pipeline(Ok(None)));
    assert!(
        has(&top(&mut a), "snapshot: none written"),
        "{:?}",
        top(&mut a)
    );
    // `]` walks on from dispatch to the state it feeds.
    press(&mut a, KeyCode::Char(']'));
    let t = top(&mut a);
    assert!(has(&t, "-> RUNNING") && !has(&t, "DISPATCH"), "{t:?}");
}

#[test]
fn the_queue_page_follows_the_selection_past_the_bottom() {
    let mut a = app(Tab::Flow);
    a.handle(Msg::Queue(Box::new(long_queue(40))));
    assert!(!screen(&mut a, 80, 20).contains("Task 30"));
    for _ in 0..30 {
        a.handle(key('j'));
    }
    let s = screen(&mut a, 80, 20);
    assert_eq!(a.qv.table.sel, 30);
    assert!(a.scroll > 0, "the page scrolled with the selection");
    assert!(s.contains("Task 30"), "the selected row is on screen:\n{s}");
    a.handle(key('k'));
    assert!(screen(&mut a, 80, 20).contains("Task 29"));
}

#[test]
fn g_and_shift_g_jump_the_queue_selection_and_the_page_with_it() {
    let mut a = app(Tab::Flow);
    a.handle(Msg::Queue(Box::new(long_queue(40))));
    screen(&mut a, 80, 20);
    a.handle(key('G'));
    let s = screen(&mut a, 80, 20);
    assert_eq!(a.qv.table.sel, 39);
    assert!(s.contains("Task 39"), "{s}");
    assert!(s.contains("CANDIDATES"), "G reaches the page's end:\n{s}");
    a.handle(key('g'));
    let s = screen(&mut a, 80, 20);
    assert_eq!((a.qv.table.sel, a.scroll), (0, 0));
    assert!(s.contains("Task 0"), "{s}");
    // PgDn and space move the selection a page; the page follows rather than snapping back.
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::PageDown))));
    assert_eq!(a.qv.table.sel, a.page);
    let want = format!("Task {}", a.page);
    assert!(screen(&mut a, 80, 20).contains(&want));
}

#[test]
fn ctrl_d_and_ctrl_u_move_the_queue_selection_half_a_page() {
    let mut a = app(Tab::Flow);
    a.handle(Msg::Queue(Box::new(long_queue(40))));
    screen(&mut a, 80, 20);
    let half = a.page / 2;
    assert!(half > 0);
    a.handle(ctrl('d'));
    assert_eq!(a.qv.table.sel, half);
    a.handle(ctrl('d'));
    assert_eq!(a.qv.table.sel, 2 * half);
    a.handle(ctrl('u'));
    assert_eq!(a.qv.table.sel, half);
    // NEGATIVE CONTROL: a plain d or u is no move.
    a.handle(key('d'));
    a.handle(key('u'));
    assert_eq!(a.qv.table.sel, half);
}

#[test]
fn ctrl_d_scrolls_any_other_page_half_a_page() {
    let mut a = runners_app();
    a.page = 20;
    a.handle(ctrl('d'));
    assert_eq!(a.scroll, 10);
    a.handle(ctrl('u'));
    assert_eq!(a.scroll, 0);
}

#[test]
fn the_home_popup_scrolls_half_a_page_on_ctrl_d_and_ctrl_u() {
    let mut a = infra_app();
    a.handle(Msg::Boards(Box::new(boards())));
    assert_popup_scrolls_half_a_page_in("home", a, 8);
}

#[test]
fn the_projects_popup_scrolls_half_a_page_on_ctrl_d_and_ctrl_u() {
    let mut a = app(Tab::Home);
    a.handle(Msg::Projects(Box::new(loaded_n(40))));
    assert_popup_scrolls_half_a_page("projects", a);
}

#[test]
fn the_queue_popup_moves_half_a_page_on_ctrl_d_and_ctrl_u() {
    let mut a = app(Tab::Home);
    let (t, q) = crate::tabreq::parse("queue").unwrap();
    a.handle(Msg::Tab(t, q));
    a.handle(Msg::Queue(Box::new(long_queue(60))));
    screen(&mut a, 100, 14);
    let half = a.page / 2;
    assert!(half > 0);
    a.handle(ctrl('d'));
    assert_eq!(a.qv.table.sel, half);
    let s = screen(&mut a, 100, 14);
    assert!(s.contains(&format!("Task {half}")), "{s}");
    a.handle(ctrl('u'));
    assert_eq!(a.qv.table.sel, 0);
}

#[test]
fn the_infra_machines_popup_scrolls_half_a_page_on_ctrl_d_and_ctrl_u() {
    assert_popup_scrolls_half_a_page("infra machines", infra_app());
}

#[test]
fn the_infra_ci_popup_scrolls_half_a_page_on_ctrl_d_and_ctrl_u() {
    assert_popup_scrolls_half_a_page_in("infra ci", ci_app(), 8);
}

#[test]
fn a_record_named_like_a_sessions_inner_tab_still_opens() {
    // `hub tab 'fleet shepherd'` is the runner named shepherd (as `#fleet/shepherd` is on
    // the web), and a session's page sits under its word, so one named shepherd opens too.
    let mut a = app(Tab::Home);
    a.fleet_runner_read.busy = true;
    let (t, q) = crate::tabreq::parse("fleet shepherd").unwrap();
    a.go(t);
    a.open_query(q);
    assert_eq!(
        (a.tab, a.sessions_inner, a.fleet_page.as_deref()),
        (Tab::Sessions, "runners", Some("shepherd"))
    );
    let (t, q) = crate::tabreq::parse("sessions sessions/shepherd").unwrap();
    a.go(t);
    a.open_query(q);
    assert_eq!(
        (a.sessions_inner, a.session_want.as_deref()),
        ("sessions", Some("shepherd")),
        "the session, wanted until the feed has it"
    );
    // Negative control: the bare word on the live tab is its inner tab.
    let (t, q) = crate::tabreq::parse("sessions shepherd").unwrap();
    a.go(t);
    a.open_query(q);
    assert_eq!(a.sessions_inner, "shepherd");
}

#[test]
fn a_lanes_link_opens_the_sessions_table_under_its_query() {
    use hub_core::links::{Kind, Link};
    let mut a = app(Tab::Home);
    a.follow(&Link::to(Kind::SessionsView, "harness:=codex model:=sol"));
    assert_eq!(
        (
            a.tab,
            a.controls.table.view.q.as_str(),
            a.controls.table.view.state.as_str()
        ),
        (Tab::Sessions, "harness:=codex model:=sol", "all"),
        "a lane's link is the sessions table under its query, ended ones too"
    );
    // The control: a bare inner tab name still opens that inner tab.
    a.open_query(Some("runners".into()));
    assert_eq!(a.sessions_inner, "runners");
}

#[test]
fn a_link_opens_the_tab_and_the_word_its_tab_args_name() {
    use hub_core::links::{Kind, Link};
    let mut a = app(Tab::Home);
    a.fleet_runner_read.busy = true;
    a.follow(&Link::to(Kind::Runner, "inbox-triage"));
    assert_eq!(
        (a.tab, a.sessions_inner, a.fleet_page.as_deref()),
        (Tab::Sessions, "runners", Some("inbox-triage"))
    );
    a.follow(&Link::to(Kind::Runner, "workers"));
    assert_eq!(
        (a.tab, a.fleet_page.as_deref()),
        (Tab::Sessions, Some("workers")),
        "a runner named like a moved Fleet section still opens its page"
    );
    a.follow(&Link::to(Kind::Session, "lab/x:1"));
    assert_eq!(a.tab, Tab::Sessions);
    a.follow(&Link::to(Kind::Queue, "the-item"));
    assert_eq!(a.tab, Tab::Flow);
    a.follow(&Link::to(Kind::Row, "ar-1"));
    assert_eq!(
        a.tab,
        Tab::Tasks,
        "a row opens on Tasks, every project's rows"
    );
    a.follow(&Link::to(Kind::CiRun, "4412"));
    assert_eq!(
        (a.tab, a.ci.table.view.q.as_str()),
        (Tab::Infra, "id:=4412")
    );
    assert!(
        a.infra_open == Some(Opened::Runs),
        "a run's record is the runs table at that run"
    );
    a.follow(&Link::to(Kind::PrRuns, "o/r#7"));
    assert_eq!(a.ci.table.view.q, "pr:=o/r#7", "a PR's CI runs");
    assert!(a.infra_open == Some(Opened::Runs) && a.run_want.is_none());
    a.follow(&Link::to(Kind::JobsView, hub_core::jobs::UNITY_FAILED));
    assert_eq!(a.jv.table.view.q, hub_core::jobs::UNITY_FAILED);
    assert!(
        a.infra_open == Some(Opened::Jobs) && a.jv.history.is_none(),
        "a Jobs view link opens the jobs table under its query"
    );
    a.follow(&Link::to(Kind::Job, "agentctl-dream"));
    assert_eq!(a.jv.history.as_deref(), Some("agentctl-dream"));
    assert!(
        a.infra_open == Some(Opened::Jobs) && a.infra_inner == "jobs",
        "a job's page is every run of it"
    );
    a.follow(&Link::tab("nope"));
    assert_eq!(
        a.tab,
        Tab::Infra,
        "a link to no tab leaves the page where it is"
    );
}

#[test]
fn a_run_link_opens_its_record_now_or_once_the_ledger_is_read() {
    use hub_core::links::{Kind, Link};
    let mut a = app(Tab::Home);
    a.files.builds.ledger = "/nonexistent/ci/runs.jsonl".into();
    a.follow(&Link::to(Kind::CiRun, "2"));
    assert!(a.ci.log.is_none(), "no ledger read yet: nothing to open");
    a.handle(Msg::Builds(Box::new(bv::tests::fixture())));
    assert_eq!(a.selected_build().map(|r| r.id), Some(2));
    assert!(
        a.ci.log.is_some() && a.ci.detail.is_some(),
        "the read opens it"
    );
    let page = |id: u64| {
        let b = bv::tests::fixture();
        let r = b.rows.iter().find(|r| r.id == id).unwrap();
        Link::to(Kind::CiRun, format!("{}/{}", r.project(), r.id))
    };
    a.follow(&page(3));
    assert_eq!(a.selected_build().map(|r| r.id), Some(3));
    assert!(
        a.ci.log.is_some(),
        "with the ledger on hand it opens at once"
    );

    // A run the ledger does not have yet waits for the read that brings it.
    let mut a = app(Tab::Home);
    a.files.builds.ledger = "/nonexistent/ci/runs.jsonl".into();
    a.follow(&page(1));
    let mut b = bv::tests::fixture();
    b.rows.retain(|r| r.id != 1);
    a.handle(Msg::Builds(Box::new(b)));
    assert!(a.ci.log.is_none() && a.run_want.is_some());
    a.handle(Msg::Builds(Box::new(bv::tests::fixture())));
    assert_eq!(a.selected_build().map(|r| r.id), Some(1));
    assert!(a.ci.log.is_some() && a.run_want.is_none());

    // NEGATIVE CONTROL: a page left before the read does not open the run there.
    let mut a = app(Tab::Home);
    a.files.builds.ledger = "/nonexistent/ci/runs.jsonl".into();
    a.follow(&Link::to(Kind::CiRun, "2"));
    a.follow(&Link::to(Kind::Queue, "x"));
    a.handle(Msg::Builds(Box::new(bv::tests::fixture())));
    assert!(a.ci.log.is_none() && a.run_want.is_none());
}

#[test]
fn a_session_link_opens_by_its_target_or_its_queue_item() {
    use hub_core::links::{Kind, Link};
    let mut a = app(Tab::Flow);
    a.controls.set(crate::controls::tests::fixture());
    a.follow(&Link::to(Kind::Session, "fix-the-thing"));
    assert_eq!(a.tab, Tab::Sessions);
    assert!(a.controls.open, "the item's session opens");
    let sel = a.controls.rows()[a.controls.table.sel].row.target.clone();
    assert_eq!(sel, "lab/dotfiles-agent-3:2");
    a.controls.open = false;
    a.follow(&Link::to(Kind::Session, "no-such-item"));
    assert!(!a.controls.open, "no row names it: nothing opens");
}

#[test]
fn a_session_key_opens_its_menu_at_the_confirm_the_action_table_asks() {
    let mut a = app(Tab::Sessions);
    a.controls.set(crate::controls::tests::fixture());
    a.handle(key('x'));
    let s = screen(&mut a, 140, 30);
    assert!(
        s.contains("session lab/dotfiles-agent-3:2")
            && s.contains("Stop session? This will type /exit and close its tmux window."),
        "{s}"
    );
    assert!(
        s.lines().last().unwrap().contains(crate::actmenu::HINT),
        "{s}"
    );
    // One y runs nothing: the action table says a stop asks twice.
    a.handle(key('y'));
    assert!(a.controls.running.is_none());
    assert!(screen(&mut a, 140, 30).contains("Sure? Stop session?"));
    // Tab is the menu's while it is open, not the next page.
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Tab))));
    assert_eq!(a.tab, Tab::Sessions);
    for _ in 0..2 {
        a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    }
    assert!(a.controls.menu.is_none());
    assert!(a.controls.running.is_none());
    assert!(!screen(&mut a, 140, 30).contains("Stop session?"));
}

#[test]
fn the_sessions_tab_is_one_row_per_session_with_a_confirm() {
    let mut a = app(Tab::Sessions);
    a.controls.set(crate::controls::tests::fixture());
    let s = screen(&mut a, 140, 30);
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines[0].contains("6 Sessions"), "{s}");
    assert!(lines[1].starts_with("[Sessions] Runners  Shepherd"), "{s}");
    assert!(lines[2].contains("Reading the board files..."), "{s}");
    assert!(lines[3].starts_with("live 2  running"), "{s}");
    assert!(
        lines[4].starts_with("STAGE") && lines[4].contains("ACCOUNT"),
        "{s}"
    );
    for want in ["dotfiles-agent-3:2", "here", "idle", "bnb", "a1"] {
        assert!(
            lines[5].contains(want),
            "{want} missing from {:?}",
            lines[5]
        );
    }
    assert!(
        lines[6].contains("dotfiles-agent-9") && lines[6].contains("parked"),
        "{s}"
    );
    assert!(lines[29].contains("j/k pick  Enter detail  / query"), "{s}");
    // HARNESS gives way before YOU and ASK; a wide screen names each row's.
    let wide = screen(&mut a, 220, 30);
    let wl: Vec<&str> = wide.lines().collect();
    assert!(wl[4].contains("ACCOUNT  HARNESS  MODEL  CLOSE"), "{wide}");
    assert!(wl[4].contains("IDLE  CTX"), "CTX sits beside IDLE: {wide}");
    assert!(
        wl[4].contains("MACHINE  ETA"),
        "MACHINE sits after SESSION: {wide}"
    );
    assert!(
        wl[5].contains("local"),
        "a session here runs on local: {wide}"
    );
    assert!(wl[5].contains("bnb      claude"), "{wide}");

    // The stages join by target: the NEEDS row is the live session, and it sorts first.
    a.handle(Msg::Boards(Box::new(boards())));
    let s = screen(&mut a, 160, 30);
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines[2].starts_with("SESSIONS   state"), "{s}");
    let row = lines[5];
    for want in ["dotfiles-agent-3:2", "NEEDS", "here", "bnb", "a1"] {
        assert!(row.contains(want), "{want} missing from {row:?}");
    }
    assert!(lines[6].contains("unity-core-playground-agent-10") && lines[6].contains("WORKING"));
    assert!(
        lines[7].contains("dotfiles-agent-9") && lines[7].contains("parked"),
        "{s}"
    );
    assert!(!s.contains("CHANGES"), "the changes are Log's: {s}");
    assert!(!s.contains("ASKS ("), "the asks are Home's: {s}");

    // A row fleet-sessions has but no live session here offers nothing.
    a.handle(key('j'));
    a.handle(key('x'));
    assert!(a.controls.menu.is_none());
    assert!(
        screen(&mut a, 160, 30).contains("is not a live or parked session on this machine"),
        "{s}"
    );
}

#[test]
fn enter_opens_the_selected_sessions_detail() {
    let mut a = app(Tab::Sessions);
    a.handle(Msg::Boards(Box::new(boards())));
    a.handle(key('j'));
    assert!(!screen(&mut a, 200, 60).contains("DETAIL"));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    let s = screen(&mut a, 200, 80);
    assert!(
        s.contains("DETAIL  lab/unity-core-playground-agent-10:1"),
        "{s}"
    );
    for want in ["test 10m", "cargo test"] {
        assert!(s.contains(want), "{want} missing from\n{s}");
    }
    assert!(!s.contains("3 behind"), "the page's Worktree says it: {s}");
    assert!(!s.contains("TIMELINE"), "no forecast draws a timeline: {s}");
    assert!(s.contains("PAGE       reading"), "{s}");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(!screen(&mut a, 200, 60).contains("DETAIL"));
}

#[test]
fn opening_a_row_of_a_table_taller_than_the_window_goes_to_its_detail() {
    let target = "lab/unity-core-playground-agent-10:1";
    let enter = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter)));
    let mut a = app(Tab::Sessions);
    a.handle(Msg::Boards(Box::new(boards())));
    a.handle(key('j'));
    assert!(!screen(&mut a, 200, 8).contains("DETAIL"));
    a.handle(enter());
    assert!(screen(&mut a, 200, 8).contains(&format!("DETAIL  {target}")));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    let s = screen(&mut a, 200, 8);
    assert!(!s.contains("DETAIL") && s.contains("unity-core"), "{s}");

    // From Runners, a session's link shows the Sessions inner tab again.
    let mut a = runners_app();
    a.handle(Msg::Boards(Box::new(boards())));
    a.open_session(target);
    assert_eq!(a.sessions_inner, "sessions");
    assert!(screen(&mut a, 200, 8).contains(&format!("DETAIL  {target}")));
}

#[test]
fn a_scrolled_detail_stays_put_until_a_confirm_is_armed_and_a_close_drops_the_seek() {
    let k = |c| Msg::Input(Event::Key(KeyEvent::from(c)));
    let mut a = app(Tab::Sessions);
    a.controls.set(crate::controls::tests::fixture());
    screen(&mut a, 140, 7);
    a.handle(k(KeyCode::Enter));
    screen(&mut a, 140, 7);
    a.handle(k(KeyCode::PageDown));
    screen(&mut a, 140, 7);
    let read_to = a.scroll;
    a.handle(key('s'));
    screen(&mut a, 140, 7);
    assert_eq!(a.scroll, read_to, "a sort is not a move");
    a.handle(key('x'));
    assert!(screen(&mut a, 140, 7).contains("This will"));
    // Esc leaves the confirm for the menu's list, a second Esc closes the menu.
    a.handle(k(KeyCode::Esc));
    a.handle(k(KeyCode::Esc));
    a.handle(k(KeyCode::Enter));
    assert!(!a.controls.open);
    a.handle(k(KeyCode::Enter));
    assert_eq!(a.seek, Some(DETAIL), "opened, not drawn yet");
    a.handle(k(KeyCode::Esc));
    assert_eq!(a.seek, None);
}

#[test]
fn the_status_line_stays_above_the_detail_so_a_confirm_is_on_screen() {
    let mut a = app(Tab::Sessions);
    a.controls.set(crate::controls::tests::fixture());
    screen(&mut a, 140, 7);
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    a.handle(key('x'));
    let s = screen(&mut a, 140, 7);
    assert!(s.contains("This will") && s.contains("DETAIL"), "{s}");
}

#[test]
fn the_detail_draws_the_page_for_its_row_and_drops_one_for_a_row_left_since() {
    use hub_core::session_page::{Part, SessionPage};
    let mut a = app(Tab::Sessions);
    a.handle(Msg::Boards(Box::new(boards())));
    a.handle(key('j'));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    let id = "lab/unity-core-playground-agent-10:1".to_string();
    use hub_core::links::{Kind, Link};
    let part = |label, text: &str, link: Option<Link>, warn| Part {
        label,
        text: hub_core::display::Shown::note_lines(text),
        link,
        warn,
    };
    let page = SessionPage {
        parts: vec![
            part(
                "Queue item",
                "the-item (running)",
                Some(Link::to(Kind::Queue, "the-item")),
                false,
            ),
            part("Worktree", "~/w  branch feat/x", None, false),
            part(
                "PR",
                "#12 open",
                Some(Link::Url("https://github.com/o/r/pull/12".into())),
                true,
            ),
        ],
        errors: vec![hub_core::display::Shown::note("notes board: exit 1")],
        ..SessionPage::default()
    };
    a.handle(Msg::SessionPage(Box::new((
        "other:1".into(),
        Some(page.clone()),
    ))));
    assert!(screen(&mut a, 200, 80).contains("PAGE       reading"));
    a.handle(Msg::SessionPage(Box::new((id.clone(), Some(page)))));
    let s = screen(&mut a, 200, 80);
    for want in [
        "QUEUE ITEM the-item (running)",
        "WORKTREE   ~/w  branch feat/x",
        "PR         #12 open  https://github.com/o/r/pull/12",
        "ERROR      notes board: exit 1",
    ] {
        assert!(s.contains(want), "{want} missing from\n{s}");
    }
    assert!(!s.contains("#queue"), "a tab link means nothing here: {s}");
    a.handle(Msg::SessionPage(Box::new((id, None))));
    assert!(screen(&mut a, 200, 80).contains("nothing names this session"));
}

#[test]
fn a_sessions_eta_is_fleet_sessions_own() {
    let mut a = app(Tab::Sessions);
    let mut b = boards();
    b.watch.state["sessions"][0]["eta"] = "in 3h17m".into();
    a.handle(Msg::Boards(Box::new(b)));
    let s = screen(&mut a, 240, 60);
    assert!(s.contains("in 3h17m"), "fleet-sessions' ETA: {s}");
}

#[test]
fn log_is_a_strip_of_inner_tabs_each_drawing_only_its_own_sections() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.runner = Arc::new(Fake::default());
    // Each inner tab in strip order, the headings it draws, and one it must not.
    let pages: [(&str, &[&str], &str); 4] = [
        ("[Work]", &["WORK ("], "No day record yet"),
        (
            "[Day]",
            &["No day record yet", "HISTORY (0)  h lists the days"],
            "WORK (",
        ),
        ("[Actions]", &["ACTIONS  Enter filters"], "CHANGES"),
        (
            "[Changes]",
            &["CHANGES (", "show: [stage changes]"],
            "ACTIONS",
        ),
    ];
    for (open, heads, not) in pages {
        let s = screen(&mut a, 160, 200);
        let first = s.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
        assert!(
            s.contains(open) && s.find(open) < s.find(heads[0]),
            "{open} leads: {s}"
        );
        assert!(
            !first.contains("WORK ("),
            "the strip is the first line: {s}"
        );
        for h in heads {
            assert!(s.contains(h), "{open} lacks {h}: {s}");
        }
        assert!(!s.contains(not), "{open} draws {not}: {s}");
        a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right))));
    }
    assert_eq!(a.log_inner, "work", "Right wraps from Changes to Work");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Left))));
    assert_eq!(a.log_inner, "changes", "Left wraps back");
    // c opens Changes at the section.
    a.handle(key('c'));
    assert_eq!(a.log_inner, "changes");
}

#[test]
fn log_folds_are_the_layout() {
    let log = hub_core::layout::resolve("log").unwrap();
    let mut want = vec!["work", "day", "history"];
    want.extend(FOLDS.iter().map(|f| f.0));
    assert_eq!(log.sections, want.as_slice());
}

#[test]
fn the_days_keys_act_only_on_day() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.runner = Arc::new(Fake::default());
    a.boards.as_mut().unwrap().days = vec!["2026-11-04".into(), "2026-11-05".into()];
    a.scroll = 5;
    for c in ['[', ']', 't'] {
        a.handle(key(c));
    }
    assert_eq!(
        (a.day.as_deref(), a.scroll),
        (None, 5),
        "on Work they move neither the day nor the page"
    );
    assert!(
        !screen(&mut a, 400, 40).contains("[ ] day"),
        "nor are they in the hint"
    );
    a.log_go("day");
    a.handle(key('['));
    assert!(a.day.is_some(), "on Day [ steps back a day");
    assert!(screen(&mut a, 400, 40).contains("[ ] day  t today"));
}

#[test]
fn logs_actions_table_takes_its_keys_and_gives_them_back() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    let at = |i, verb: &str| {
        hub_core::actions::Action::new(i, "shepherd", verb, &format!("row {verb}"), "shepherd")
    };
    a.actions = Some(hub_core::actions::Gathered {
        actions: vec![at(2, "nudge"), at(1, "failed")],
        ..Default::default()
    });
    a.runner = Arc::new(Fake::default());
    a.handle(key('A'));
    assert!(
        a.log_inner == "actions" && a.log.actions,
        "A opens Actions and gives it the keys"
    );
    a.handle(key('f'));
    a.handle(key('f'));
    assert_eq!(a.actions_table.view.state, "failed");
    assert_eq!(a.log_inner, "actions", "f is the table's chip");
    let s = screen(&mut a, 160, 60);
    assert!(s.contains("row failed") && !s.contains("row nudge"), "{s}");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(
        a.actions_table.is_default(),
        "the first Esc clears the view"
    );
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    a.handle(key('c'));
    assert_eq!(a.log_inner, "changes", "the keys went back to Log");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert!(
        a.log_inner == "changes" && !a.log.actions && !a.log.work,
        "Enter on Changes is no table's"
    );
    a.handle(key('A'));
    a.handle(key('/'));
    a.handle(key('n'));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(
        a.actions_table.view.q, "n",
        "after A, / is the Actions query"
    );
    a.handle(key('/'));
    a.handle(key('q'));
    assert!(!a.quit, "q is typed into the query");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    a.handle(key(Tab::Flow.digit()));
    a.handle(key(Tab::Log.digit()));
    assert_eq!(
        a.log_inner, "actions",
        "coming back shows the inner tab it left"
    );
    a.handle(key('c'));
    assert_eq!(a.log_inner, "changes", "leaving the tab left the table");
    a.handle(key('a'));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert!(a.log.actions, "Enter on Actions gives its table the keys");
}

#[test]
fn work_keeps_its_keys_and_d_leaves_a_past_day() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.log.work = true;
    a.log_key(KeyEvent::from(KeyCode::Enter));
    assert!(a.log.work && !a.log.actions, "Enter stays in Work");
    a.day = Some("2026-11-01".into());
    a.log_key(KeyEvent::from(KeyCode::Char('d')));
    assert_eq!((a.day.as_deref(), a.work_window), (None, 0));
    a.log_key(KeyEvent::from(KeyCode::Char('d')));
    assert_eq!(a.work_window, 1);
}

#[test]
fn logs_work_table_leads_takes_its_keys_and_steps_its_window() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.runner = Arc::new(Fake::default());
    assert!(screen(&mut a, 160, 60).contains("Reading the work..."));
    let today = chrono::Local::now().format("%Y-%m-%dT09:30").to_string();
    let row = |status: &str, what: &str, when: String| hub_core::tasks::Row {
        wire: board_feed::Row {
            state: "done".into(),
            project: Some("notes".into()),
            ..Default::default()
        },
        stage: "done".into(),
        status: Some(status.into()),
        finished: Some(when),
        title: hub_core::display::Shown::name(what),
        ..Default::default()
    };
    a.handle(Msg::Work(Box::new(hub_core::worklog::Gathered {
        rows: vec![
            row("failed", "row broke", today.clone()),
            row("ok", "row shipped", today),
            row("ok", "row ancient", "2020-01-02T09:30".into()),
        ],
        ..Default::default()
    })));
    let s = screen(&mut a, 160, 60);
    assert!(s.contains("WORK (7d)  W filters it"), "{s}");
    assert!(s.contains("row broke") && !s.contains("row ancient"), "{s}");
    assert!(
        s.find("[Work]").unwrap() < s.find("WORK (7d)").unwrap() && !s.contains("HISTORY"),
        "Work leads the tab, under the strip, on a page of its own: {s}"
    );
    a.handle(key('W'));
    for c in "/status:ok".chars() {
        a.handle(key(c));
    }
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(a.log_inner, "work", "/ is the table's query");
    assert_eq!(a.work_table.view.q, "status:ok");
    a.handle(key('f'));
    assert_eq!(a.work_table.view.state, "", "Work has no state chips");
    a.handle(key('d'));
    a.handle(key('d'));
    a.handle(key('d'));
    let s = screen(&mut a, 160, 60);
    assert!(s.contains("WORK (all)  d window, Esc back"), "{s}");
    assert!(s.contains("row ancient") && !s.contains("row broke"), "{s}");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(a.work_table.is_default(), "the first Esc clears the view");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    a.handle(key('c'));
    assert_eq!(a.log_inner, "changes", "the keys went back to Log");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right))));
    a.handle(key('/'));
    a.handle(key('q'));
    assert!(!a.quit, "/ is Work's query on Work");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(a.work_table.view.q, "q");
}

#[test]
fn hub_tab_actions_opens_logs_actions_inner_tab() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.tab = Tab::Home;
    let (t, q) = crate::tabreq::parse("actions").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!((a.tab, a.log_inner), (Tab::Log, "actions"));
    assert!(screen(&mut a, 160, 60).contains("Reading the actions..."));
    a.handle(Msg::Actions(Box::default()));
    let s = screen(&mut a, 160, 60);
    assert!(s.contains("ACTIONS (0)  Enter filters"), "{s}");
    assert!(s.contains("Nothing recorded in the last 24h."), "{s}");
    // The history's name opens the day list itself, on Day.
    let (t, q) = crate::tabreq::parse("history").unwrap();
    a.handle(Msg::Tab(t, q));
    assert!(a.log.days && a.log_inner == "day");
    // What left Log opens its new home: Rundowns on Reports, Intake on Flow, the judges'
    // verdicts on their runner pages, Ranked on the Day.
    for (req, tab) in [
        ("log rundowns", Tab::Reports),
        ("log intake", Tab::Flow),
        ("log judges", Tab::Sessions),
        ("log verdicts", Tab::Sessions),
        ("forecast", Tab::Sessions),
        ("log ranked", Tab::Log),
    ] {
        a.runner = Arc::new(Fake::default());
        let (t, q) = crate::tabreq::parse(req).unwrap();
        assert_eq!(t, tab, "{req}");
        a.handle(Msg::Tab(t, q));
        assert_eq!(a.tab, tab, "{req}");
    }
    assert_eq!(a.log_inner, "day", "Ranked opens the Day");
}

#[test]
fn a_confirmed_move_runs_claude_acct_through_hub_core() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Sessions, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.seams.gather = fixture_sessions;
    a.controls.set(crate::controls::tests::fixture());
    a.handle(key('m'));
    assert!(fake.0.lock().unwrap().is_empty(), "nothing runs before y");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right))));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert!(fake.0.lock().unwrap().is_empty(), "nothing runs before y");
    a.handle(key('y'));
    assert_eq!(
        a.controls.running.as_deref(),
        Some("move to account lab/dotfiles-agent-3:2")
    );
    // The worker sends Acted when the action ends: wait for that message, not a timer.
    loop {
        match rx.recv().unwrap() {
            Msg::Acted(r) => {
                a.handle(Msg::Acted(r));
                break;
            }
            m => a.handle(m),
        }
    }
    assert_eq!(
        a.controls.said,
        Some(Ok("move to account lab/dotfiles-agent-3:2: done".into()))
    );
    let ran = fake.0.lock().unwrap().clone();
    assert!(
        ran.contains(&"claude-acct move dotfiles-agent-3 --server lab --to alt".to_string()),
        "{ran:?}"
    );
    assert!(ran.iter().all(|c| !c.starts_with("tmux")), "{ran:?}");
}

#[test]
fn hub_cards_is_the_widget_document_over_every_card_in_order() {
    let mut a = app(Tab::Home);
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    let doc = hub_core::widget_doc::document(&a.widget_cards(), &[], 0, None);
    let v = serde_json::to_value(&doc).unwrap();
    let ids: Vec<_> = v["sections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap().to_string())
        .collect();
    // Every card but the Bar composite, which agent-web alone serves.
    let mut want = hub_core::cards::ORDER.to_vec();
    want.retain(|c| *c != "bar");
    assert_eq!(ids, want);
    // The queue read is in the document with the Queue card's unit.
    let queue = v["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "queue")
        .unwrap();
    assert!(
        queue["items"][0]["unit"]
            .as_str()
            .unwrap()
            .starts_with("running"),
        "{queue}"
    );
    // A card whose read has not come back says reading, never a number.
    let sessions = v["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == "sessions")
        .unwrap();
    assert_eq!(sessions["items"][0]["unit"], "reading", "{sessions}");
}

#[test]
fn four_opens_the_queue_tab_and_the_overview_counts_the_queue() {
    let mut a = app(Tab::Home);
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    let s = screen(&mut a, 140, 50);
    let lines: Vec<&str> = s.lines().collect();
    assert!(
        lines[0].contains(
            "1 Overview  2 Home  3 Reports  4 Projects  5 Flow  6 Sessions  7 Log  8 Costs  9 Settings  0 Alerts  Infra  Releases  Schedules"
        ),
        "{s}"
    );
    // Home draws no status card; the Queue card is the Overview's.
    assert!(!s.contains("QUEUE  ") && !s.contains("SESSIONS  "), "{s}");
    a.handle(key(Tab::Overview.digit()));
    let s = screen(&mut a, 140, 50);
    // The Queue card counts the queue the App holds; the others read until their tab answers.
    assert!(
        s.contains("QUEUE  1 running")
            && !s.contains("On a PR")
            && s.contains("On deck")
            && s.contains("Held")
            && s.contains("SESSIONS  - reading"),
        "{s}"
    );
    assert!(
        !s.contains("done today") && !s.contains("queue 1 running"),
        "{s}"
    );
    assert!(!s.contains("RUNNING (1)"), "{s}");

    a.handle(key(Tab::Flow.digit()));
    assert_eq!(a.tab, Tab::Flow);
    let s = screen(&mut a, 140, 30);
    // The done chip is done today, and the fixture's item finished weeks before the clock here.
    assert!(
        s.contains(
            "active 4  needs you 1  running 1  on a PR 0  ready 1  held 2  stuck 0  done 0  cancelled 0  all 5"
        ),
        "{s}"
    );
    assert!(
        s.lines().last().unwrap().contains("c cancel  +/- priority"),
        "{s}"
    );
    a.handle(key(Tab::Home.digit()));
    assert_eq!(a.tab, Tab::Home);
}

#[test]
fn a_twice_confirmed_cancel_runs_agent_queue_through_the_action_table() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Flow, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    a.handle(key('c'));
    assert!(screen(&mut a, 140, 30).contains("Cancel? This will close this item cancelled"));
    // item-cancel is Confirm::Twice in the action table, as the web asks it.
    a.handle(key('y'));
    assert!(
        fake.0.lock().unwrap().is_empty(),
        "nothing runs before the second y"
    );
    assert!(screen(&mut a, 140, 30).contains("Sure? Cancel?"));
    a.handle(key('y'));
    assert_eq!(a.qv.running.as_deref(), Some("cancel pick-sides"));
    // The worker sends QueueActed when agent-queue ends: wait for it, not a timer.
    loop {
        match rx.recv().unwrap() {
            Msg::QueueActed(r) => {
                a.handle(Msg::QueueActed(r));
                break;
            }
            m => a.handle(m),
        }
    }
    assert_eq!(a.qv.said, Some(Ok("cancel pick-sides: done".into())));
    let ran = fake.0.lock().unwrap().clone();
    // The re-read after it may already be running agent-queue list.
    assert_eq!(
        ran.first().map(String::as_str),
        Some("agent-queue drop pick-sides")
    );
    assert_eq!(
        ran.iter()
            .filter(|c| c.starts_with("agent-queue drop "))
            .count(),
        1
    );
}

/// A runner over a held memo, as `tui` sets up `System`, its lists empty.
struct Held(hub_core::queue::Memo);

impl Runner for Held {
    fn run(&self, _: &[String]) -> Result<String, String> {
        Ok(String::new())
    }

    fn memo(&self) -> Option<&hub_core::queue::Memo> {
        Some(&self.0)
    }
}

#[test]
fn store_writes_wait_for_the_held_memo_lapse_not_a_list_per_write() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    let dir = std::env::temp_dir().join(format!("hub-tui-held-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("queued")).unwrap();
    let memo =
        hub_core::queue::Memo::new(dir.clone(), vec![], std::time::Duration::from_secs(3600));
    memo.hold();
    let held = Arc::new(Held(memo));
    a.runner = held.clone();
    a.handle(Msg::QueueFiles);
    assert!(
        a.queue_read.busy,
        "with no list kept the first request reads now"
    );
    // The read replies when it ends: wait for it, not a timer, so no read holds the memo below.
    loop {
        let m = rx.recv().unwrap();
        let done = matches!(m, Msg::Queue(_));
        a.handle(m);
        if done {
            break;
        }
    }
    assert!(!a.queue_read.busy);
    for n in 0..3 {
        std::fs::write(dir.join(format!("queued/q{n}.md")), "x").unwrap();
        a.handle(Msg::QueueFiles);
        assert!(
            !a.queue_read.busy,
            "a write waits for the kept list's lapse"
        );
        assert!(a.queue_read.armed);
    }
    held.0.forget();
    a.handle(Msg::QueueDue);
    assert!(!a.queue_read.armed);
    assert!(a.queue_read.busy, "after forget a write reads at once");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_queue_tab_reads_candidates_and_p_promotes_through_fleet_dispatch() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    let dir = std::env::temp_dir().join(format!("hub-tui-cands-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    a.files.candidates = dir.join("candidates.jsonl");
    std::fs::write(&a.files.candidates, "").unwrap();
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    a.handle(Msg::QueueFiles);
    a.handle(key(Tab::Flow.digit()));
    // Both workers reply when their read ends: wait for the two messages, not a timer.
    let (mut queue, mut cands) = (false, false);
    while !(queue && cands) {
        let m = rx.recv().unwrap();
        queue |= matches!(m, Msg::Queue(_));
        cands |= matches!(m, Msg::Candidates(_));
        a.handle(m);
    }
    // The fake's queue read came back empty; put the fixture back.
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    let ran = fake.0.lock().unwrap().clone();
    assert!(
        !ran.iter().any(|c| c.contains("suggest")),
        "the snapshot is read, never a live suggest: {ran:?}"
    );
    assert!(screen(&mut a, 160, 40).contains("- CANDIDATES (0 auto)"));
    a.handle(Msg::Candidates(Ok(queuetab::tests::cands())));
    for _ in 0..4 {
        a.handle(key('j'));
    }
    let s = screen(&mut a, 160, 40);
    assert!(s.contains("bar-17") && s.contains("auto dispatch"), "{s}");
    assert!(s.contains("C candidates  p promote"), "{s}");
    a.handle(key('p'));
    assert_eq!(a.qv.running.as_deref(), Some("promote shape-city bar-17"));
    loop {
        match rx.recv().unwrap() {
            Msg::QueueActed(r) => {
                a.handle(Msg::QueueActed(r));
                break;
            }
            m => a.handle(m),
        }
    }
    let ran = fake.0.lock().unwrap().clone();
    assert!(
            ran.contains(&"fleet-dispatch promote --project shape-city --profile bnb --agent --raw - [ ] fix the jump arc #high <!-- id:bar-17 -->".to_string()),
            "{ran:?}"
        );
}

#[test]
fn p_on_a_row_toggles_its_focus_through_the_cli_and_an_empty_view_writes_nothing() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.handle(key(Tab::Projects.digit()));
    settle(&mut a, &rx);
    a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
    let mut l = loaded();
    if let Ok(st) = l.stats.as_mut() {
        st[1].prio = "focus".into();
    }
    a.handle(Msg::Projects(Box::new(l)));
    let s = screen(&mut a, 160, 30);
    assert!(s.contains("v0.1.0   focus"), "{s}");
    assert!(s.lines().last().unwrap().contains("P focus"), "{s}");
    fake.0.lock().unwrap().clear();
    // Typed, P is a letter of the search; with no row kept it has nothing to step.
    for c in "/P".chars() {
        a.handle(key(c));
    }
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(a.pv.table.view.q, "P");
    a.handle(key('P'));
    assert!(fake.0.lock().unwrap().is_empty(), "no row, no write");
    a.handle(key('x'));
    a.handle(key('P'));
    assert_eq!(a.tv.running.as_deref(), Some("demo prio normal"));
    loop {
        if let Msg::TasksActed(r) = rx.recv().unwrap() {
            a.handle(Msg::TasksActed(r));
            break;
        }
    }
    let ran = fake.0.lock().unwrap().clone();
    assert!(
        ran.iter()
            .any(|c| c == "notes projects --prio demo --profile bnb --set normal"),
        "{ran:?}"
    );
}

#[test]
fn project_intake_uses_the_rows_confirm_before_writing() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Projects, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.tasks = Some(Ok(crate::tasktab::tests::fixture()));
    a.projects = Some(loaded());
    a.handle(key('I'));
    assert!(a.pv.menu.is_some());
    assert!(screen(&mut a, 160, 30).contains("This will set one of this project's switches"));
    assert!(fake.0.lock().unwrap().is_empty(), "I only asks");
    a.handle(key('n'));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(a.pv.menu.is_none());
    assert!(fake.0.lock().unwrap().is_empty(), "no declines the write");
    a.handle(key('I'));
    a.handle(key('y'));
    assert!(a.pv.menu.is_none());
    loop {
        if let Msg::TasksActed(r) = rx.recv().unwrap() {
            assert!(r.is_ok(), "{r:?}");
            break;
        }
    }
    assert_eq!(
        *fake.0.lock().unwrap(),
        ["notes projects --intake demo --profile bnb --set paused"]
    );
}

#[test]
fn the_shepherd_stats_run_at_most_once_per_refresh_while_its_ledger_reads_each_time() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static READS: AtomicUsize = AtomicUsize::new(0);
    fn counted(_: &Path) -> Result<serde_json::Value, String> {
        READS.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!({}))
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Sessions, tx);
    a.seams.stats = counted;
    a.sessions_inner = "shepherd";
    let stats = || READS.load(Ordering::SeqCst);
    // The worker sends Shepherd when the read ends: wait for that message, not a timer.
    let refresh = |a: &mut App| {
        a.handle(Msg::ShepherdFiles);
        let Ok(Msg::Shepherd(d)) = rx.recv() else {
            panic!("the refresh reads the shepherd");
        };
        a.handle(Msg::Shepherd(d));
    };
    refresh(&mut a);
    refresh(&mut a);
    assert_eq!(
        stats(),
        1,
        "two refreshes inside the window run the stats once"
    );
    assert!(
        matches!(a.shepherd_pass.data, Some(Ok(_))),
        "the second refresh keeps the first card"
    );
    // Positive control: once the window has passed, the next refresh runs them again.
    a.shepherd_pass.at = a
        .shepherd_pass
        .at
        .and_then(|t| t.checked_sub(SHEPHERD_STATS_REFRESH));
    refresh(&mut a);
    assert_eq!(stats(), 2);
    // `r` runs them now, inside the window.
    a.reread_sessions_shown();
    let Ok(Msg::Shepherd(d)) = rx.recv() else {
        panic!("r reads the shepherd");
    };
    a.handle(Msg::Shepherd(d));
    assert_eq!(stats(), 3);
}

/// `hub --once --tab log` prints the Work it read in line, never "Reading the work...".
#[test]
fn work_read_in_line_draws_its_rows() {
    struct Done;
    impl Runner for Done {
        fn run(&self, _: &[String]) -> Result<String, String> {
            let at = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
            Ok(format!(
                r#"{{"slug":"d","project":"notes","state":"done","status":"ok","finished":"{at}","task":"row shipped"}}"#
            ))
        }
    }
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.runner = Arc::new(Done);
    a.files.daylog = "/nonexistent".into();
    a.read_work_now();
    let s = screen(&mut a, 160, 60);
    assert!(
        s.contains("row shipped") && !s.contains("Reading the work"),
        "{s}"
    );
}
