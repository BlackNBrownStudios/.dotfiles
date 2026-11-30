use super::*;
use ratatui::backend::TestBackend;
use ratatui::Terminal;

/// Records every argv it is asked to run and runs none, so no test reaches tmux,
/// claude-acct or agent-queue.
#[derive(Default)]
struct Fake(std::sync::Mutex<Vec<String>>);

impl Runner for Fake {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.0.lock().unwrap().push(argv.join(" "));
        // Every other reader takes empty output as nothing found; JSON has no empty document.
        let release_state = argv.first().is_some_and(|c| c == "release-state");
        Ok(if release_state { "{}" } else { "" }.to_string())
    }
}

fn no_sessions(_: &dyn Runner) -> Snapshot {
    Snapshot {
        agents: vec![],
        accounts: vec![],
    }
}

fn fixture_sessions(_: &dyn Runner) -> Snapshot {
    crate::controls::tests::fixture()
}

#[test]
fn read_sessions_now_fills_everything_the_tab_draws() {
    // `--once` has no workers: a source left out here is a part missing from the printed page.
    let mut a = app(Tab::Sessions);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.gather = fixture_sessions;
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
    // Queue was the only tab with trends in Grafana and no dashboard named.
    assert_eq!(Tab::Queue.dashboard(), Some("kb-agents-overview"));
    let mut a = app(Tab::Queue);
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
    let mut a = app(Tab::Queue);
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
    let mut a = app(Tab::Queue);
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    a.handle(key('/'));
    a.handle(key('3'));
    a.handle(key('q'));
    a.handle(key('g'));
    assert!(a.qv.table.typing.as_deref() == Some("3qg") && a.tab == Tab::Queue && !a.quit);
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
    let mut a = app(Tab::Queue);
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    let top = |a: &mut App| {
        a.page_lines(100)
            .iter()
            .take(5)
            .map(|l| l.to_string())
            .collect::<Vec<_>>()
    };
    let t = top(&mut a);
    assert!(t[0].starts_with("PIPELINE  reading"), "{t:?}");
    assert!(
        t[1].starts_with("INBOX -> agent backlog -> up next"),
        "{t:?}"
    );
    a.handle(Msg::Pipeline(Ok(None)));
    let t = top(&mut a);
    assert!(t[1].contains("no snapshot"), "{t:?}");
    press(&mut a, KeyCode::Char(']'));
    let t = top(&mut a);
    assert!(t[2].starts_with("inbox -> AGENT BACKLOG"), "{t:?}");
}

/// A queue longer than any screen: `n` queued items, item-0 first.
fn long_queue(n: usize) -> hub_core::queue::Queue {
    let jsonl: Vec<String> = (0..n)
            .map(|i| format!(r#"{{"slug":"item-{i}","project":"dotfiles","mode":"oneshot","priority":"high","queued":"2026-11-03T10:{:02}:00Z","state":"queued","task":"Task {i}"}}"#, i % 60))
            .collect();
    hub_core::queue::Queue {
        items: hub_core::queue::parse(&jsonl.join("\n")),
        stats: None,
        ..Default::default()
    }
}

fn ctrl(c: char) -> Msg {
    Msg::Input(Event::Key(KeyEvent::new(
        KeyCode::Char(c),
        KeyModifiers::CONTROL,
    )))
}

#[test]
fn the_queue_page_follows_the_selection_past_the_bottom() {
    let mut a = app(Tab::Queue);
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
    let mut a = app(Tab::Queue);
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
    let mut a = app(Tab::Queue);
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

/// A waybar chip's popup (`hub --popup --tab <req>`) on a screen shorter than its page:
/// Ctrl-d moves the view half a page down and Ctrl-u brings it back, as nvim's do.
fn assert_popup_scrolls_half_a_page(req: &str, a: App) {
    assert_popup_scrolls_half_a_page_in(req, a, 14);
}

/// The same on a screen of `rows` lines, for a page too short to scroll half a page on 14.
fn assert_popup_scrolls_half_a_page_in(req: &str, mut a: App, rows: u16) {
    let (t, q) = crate::tabreq::parse(req).unwrap();
    a.handle(Msg::Tab(t, q));
    let top = screen(&mut a, 100, rows);
    // A section request (`infra machines`) opens scrolled to that section.
    let (page, start) = (a.page, a.scroll);
    let half = page / 2;
    assert!(half > 0, "{req}: the page is {page} lines");
    a.handle(ctrl('d'));
    let down = screen(&mut a, 100, rows);
    assert_eq!(
        a.scroll,
        start + half,
        "{req}: Ctrl-d is half a page ({page})\n{down}"
    );
    assert_ne!(down, top, "{req}: the view moved");
    a.handle(ctrl('u'));
    let back = screen(&mut a, 100, rows);
    assert_eq!(a.scroll, start, "{req}");
    assert_eq!(back, top, "{req}: Ctrl-u comes back");
    // NEGATIVE CONTROL: a plain d is no scroll.
    a.handle(key('d'));
    assert_eq!(a.scroll, start, "{req}");
}

#[test]
fn the_home_popup_scrolls_half_a_page_on_ctrl_d_and_ctrl_u() {
    let mut a = infra_app();
    a.handle(Msg::Boards(Box::new(boards())));
    assert_popup_scrolls_half_a_page("home", a);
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
    assert_eq!(a.tab, Tab::Queue);
    a.follow(&Link::to(Kind::Row, "ar-1"));
    assert_eq!(a.tab, Tab::Projects, "the Board is the Projects tab's rows");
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
    let mut a = app(Tab::Queue);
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

fn app(tab: Tab) -> App {
    let (tx, _rx) = std::sync::mpsc::channel();
    with_tx(tab, tx)
}

fn with_tx(tab: Tab, tx: Sender<Msg>) -> App {
    let mut a = App::new(tab, tx);
    a.p = Palette { no_color: true };
    a.runner = Arc::new(Fake::default());
    a.gather = no_sessions;
    // No test reaches Prometheus: a read in flight is never started again.
    a.pipeline_read.busy = true;
    a.night_read.busy = true;
    a
}

/// The fleet-sessions fixture with the controls fixture's live session in it, so one row
/// joins both and the parked one is the snapshot's alone.
fn boards() -> Boards {
    let mut watch = fleet::tests::fixture();
    watch.state["sessions"][1]["target"] = "lab/dotfiles-agent-3:2".into();
    Boards {
        watch,
        days: vec![],
        rec: None,
        hist: vec![],
        rundowns: vec![],
        rundowns_total: 0,
    }
}

/// Log with the board files read; the folds that read a command or the ledgers are marked
/// already reading, so no test runs one.
fn log_app(tx: Sender<Msg>) -> App {
    let mut a = with_tx(Tab::Log, tx);
    a.boards = Some(boards());
    a.forecast_read.busy = true;
    a.fleet_read.busy = true;
    a.actions_read.busy = true;
    a
}

#[test]
fn the_sessions_tab_is_one_row_per_session_with_a_confirm() {
    let mut a = app(Tab::Sessions);
    a.controls.set(crate::controls::tests::fixture());
    let s = screen(&mut a, 140, 30);
    let lines: Vec<&str> = s.lines().collect();
    assert!(lines[0].contains("5 Sessions"), "{s}");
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
    assert!(!s.contains("FORECAST"), "the forecast is Log's: {s}");
    assert!(lines[29].contains("j/k pick  Enter detail  / query"), "{s}");
    // HARNESS gives way before YOU and ASK; a wide screen names each row's.
    let wide = screen(&mut a, 220, 30);
    let wl: Vec<&str> = wide.lines().collect();
    assert!(wl[4].contains("ACCOUNT  HARNESS  CLOSE"), "{wide}");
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

    a.handle(key('x'));
    let s = screen(&mut a, 140, 30);
    assert!(
        s.contains("Stop lab/dotfiles-agent-3:2? It will type /exit and close its tmux window."),
        "{s}"
    );
    assert!(
        s.lines().last().unwrap().contains("y/Enter yes  n/Esc no"),
        "{s}"
    );
    // Tab is the confirm's while one is armed, not the next page.
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Tab))));
    assert_eq!(a.tab, Tab::Sessions);
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(a.controls.confirm.is_none());
    assert!(!screen(&mut a, 140, 30).contains("Stop lab/"));

    // A row fleet-sessions has but no live session here offers nothing.
    a.handle(key('j'));
    a.handle(key('x'));
    assert!(a.controls.confirm.is_none());
    assert!(
        screen(&mut a, 160, 30).contains("is not a live or parked session on this machine"),
        "{s}"
    );
}

#[test]
fn enter_opens_the_selected_sessions_detail_and_its_timeline() {
    let mut a = app(Tab::Sessions);
    a.handle(Msg::Boards(Box::new(boards())));
    a.handle(Msg::Forecast(Box::new(forecast::tests::fixture())));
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
    assert!(s.contains("TIMELINE"), "{s}");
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
    assert!(screen(&mut a, 140, 7).contains("It will"));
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
    assert!(s.contains("It will") && s.contains("DETAIL"), "{s}");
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
        text: text.into(),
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
        errors: vec!["notes board: exit 1".into()],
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
fn the_forecasts_etas_are_the_sessions_rows_and_its_bands_a_log_fold() {
    let mut a = app(Tab::Sessions);
    let mut b = boards();
    b.watch.state["sessions"][0]["target"] = "hub/dotfiles:8".into();
    a.handle(Msg::Boards(Box::new(b)));
    a.handle(Msg::Forecast(Box::new(forecast::tests::fixture())));
    let s = screen(&mut a, 200, 60);
    assert!(s.contains("late 5h35m"), "the forecast's ETA wins: {s}");
    assert!(!s.contains("FORECAST"), "the bands are Log's: {s}");
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.runner = Arc::new(Fake::default());
    a.forecast = Some(forecast::tests::fixture());
    assert!(
        !screen(&mut a, 200, 160).contains("FORECAST"),
        "Work does not draw it"
    );
    a.handle(key('f'));
    assert_eq!(a.log_inner, "ranked", "f opens the inner tab holding it");
    let s = screen(&mut a, 200, 160);
    assert!(s.contains("FORECAST"), "{s}");
    assert!(s.contains("not draining (in 10.63/h, out 6.88/h)"), "{s}");
    assert!(s.contains("BURN-UP 24h"), "{s}");
    assert!(
        s.find("RANKED SESSIONS") < s.find("FORECAST"),
        "Ranked leads: {s}"
    );
}

#[test]
fn the_ranked_sessions_are_read_only_when_their_inner_tab_opens() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    let s = screen(&mut a, 200, 80);
    assert!(!s.contains("RANKED SESSIONS"), "{s}");
    assert!(
        fake.0.lock().unwrap().is_empty(),
        "nothing is read while another inner tab shows"
    );
    a.handle(key('w'));
    // The worker sends Ranked when the read ends: wait for that message, not a timer.
    loop {
        match rx.recv().unwrap() {
            Msg::Ranked(r) => {
                a.handle(Msg::Ranked(r));
                break;
            }
            m => a.handle(m),
        }
    }
    assert_eq!(
        fake.0.lock().unwrap().as_slice(),
        ["agentctl-session-outcomes worst --json --days 7 -n 20"]
    );
    assert!(screen(&mut a, 200, 80).contains("No session with friction this week."));
    a.handle(Msg::Ranked(Ok(vec![Ranked {
        session_id: "6f296b73-b7a5".into(),
        project: "dotfiles".into(),
        title: "fix the gate".into(),
        friction: 11,
        why: "9 nudges".into(),
        prs_merged: Some(1),
        ..Ranked::default()
    }])));
    let s = screen(&mut a, 200, 80);
    assert!(s.contains("RANKED SESSIONS (1)"), "{s}");
    assert!(s.contains(" 11  6f296b73  dotfiles"), "{s}");
    assert!(s.contains("agentctl-session-outcomes card <id>"), "{s}");
}

#[test]
fn log_is_a_strip_of_inner_tabs_each_drawing_only_its_own_sections() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.runner = Arc::new(Fake::default());
    // Each inner tab in strip order, the headings it draws, and one it must not.
    let pages: [(&str, &[&str], &str); 7] = [
        ("[Work]", &["WORK ("], "HISTORY ("),
        ("[Day]", &["HISTORY (0)  h lists the days"], "WORK ("),
        ("[Actions]", &["ACTIONS  Enter filters"], "CHANGES ("),
        ("[Changes]", &["CHANGES ("], "ACTIONS"),
        ("[Rundowns]", &["RUNDOWNS (0)"], "CHANGES ("),
        ("[Judges]", &["JUDGES' VERDICTS  V filters"], "RUNDOWNS"),
        ("[Ranked]", &["RANKED SESSIONS", "FORECAST"], "JUDGES"),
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
    assert_eq!(a.log_inner, "work", "Right wraps from Ranked to Work");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Left))));
    assert_eq!(a.log_inner, "ranked", "Left wraps back");
    // h opens the day list on Day, Esc brings the day back.
    a.handle(key('h'));
    assert!(a.log_days && a.log_inner == "day");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(!a.log_days);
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
fn capital_v_steps_the_verdict_filter_only_while_judges_shows() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.tab = Tab::Log;
    let key = |a: &mut App, c| a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char(c)))));
    key(&mut a, 'V');
    assert_eq!(a.ask_filter, 0);
    a.log_go("judges");
    key(&mut a, 'V');
    assert_eq!(ASK_FILTERS[a.ask_filter], "answered");
    for _ in 1..ASK_FILTERS.len() {
        key(&mut a, 'V');
    }
    assert_eq!(a.ask_filter, 0);
}

#[test]
fn logs_actions_table_takes_its_keys_and_gives_them_back() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    let at = |i, verb: &str| hub_core::actions::Action {
        at: i,
        actor: "shepherd".into(),
        verb: verb.into(),
        text: format!("row {verb}"),
        priority: None,
        failed: false,
        reference: None,
        source: "shepherd".into(),
        triage: None,
    };
    a.actions = Some(hub_core::actions::Gathered {
        actions: vec![at(2, "nudge"), at(1, "failed")],
        ..Default::default()
    });
    a.runner = Arc::new(Fake::default());
    a.handle(key('A'));
    assert!(
        a.log_inner == "actions" && a.log_actions,
        "A opens Actions and gives it the keys"
    );
    a.handle(key('f'));
    a.handle(key('f'));
    assert_eq!(a.actions_table.view.state, "failed");
    assert_eq!(a.log_inner, "actions", "f is the chip, not the Ranked tab");
    let s = screen(&mut a, 160, 60);
    assert!(s.contains("row failed") && !s.contains("row nudge"), "{s}");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(
        a.actions_table.is_default(),
        "the first Esc clears the view"
    );
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    a.handle(key('f'));
    assert_eq!(a.log_inner, "ranked", "the keys went back to Log");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Left))));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert!(
        a.log_inner == "judges" && !a.log_actions && !a.log_work,
        "Enter on Judges is no table's"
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
    a.handle(key('4'));
    a.handle(key('3'));
    assert_eq!(
        a.log_inner, "actions",
        "coming back shows the inner tab it left"
    );
    a.handle(key('f'));
    assert_eq!(a.log_inner, "ranked", "leaving the tab left the table");
    a.handle(key('a'));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert!(a.log_actions, "Enter on Actions gives its table the keys");
}

#[test]
fn work_keeps_its_keys_and_d_leaves_a_past_day() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.log_work = true;
    a.log_key(KeyEvent::from(KeyCode::Enter));
    assert!(a.log_work && !a.log_actions, "Enter stays in Work");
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
    let row = |state, what: &str, when: String| hub_core::worklog::Work {
        state,
        when: Some(when),
        project: "notes".into(),
        what: what.into(),
        plan: None,
        kind: None,
        ci: None,
        pr: None,
        url: None,
        cost: None,
        slug: None,
        unproven: false,
    };
    a.handle(Msg::Work(Box::new(hub_core::worklog::Gathered {
        rows: vec![
            row("failed", "row broke", today.clone()),
            row("done", "row shipped", today),
            row("done", "row ancient", "2020-01-02T09:30".into()),
        ],
        ..Default::default()
    })));
    let s = screen(&mut a, 160, 60);
    assert!(s.contains("WORK (7d)  W filters it"), "{s}");
    assert!(s.contains("row broke") && !s.contains("row ancient"), "{s}");
    assert!(
        s.find("[Work]").unwrap() < s.find("WORK (7d)").unwrap() && !s.contains("HISTORY ("),
        "Work leads the tab, under the strip, on a page of its own: {s}"
    );
    a.handle(key('W'));
    a.handle(key('f'));
    assert_eq!(a.log_inner, "work", "f is the chip, not the Ranked tab");
    assert_eq!(a.work_table.view.state, "done");
    a.handle(key('d'));
    a.handle(key('d'));
    a.handle(key('d'));
    let s = screen(&mut a, 160, 60);
    assert!(s.contains("WORK (all)  d window, Esc back"), "{s}");
    assert!(s.contains("row ancient") && !s.contains("row broke"), "{s}");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    assert!(a.work_table.is_default(), "the first Esc clears the view");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Esc))));
    a.handle(key('f'));
    assert_eq!(a.log_inner, "ranked", "the keys went back to Log");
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
    assert!(s.contains("nothing in the last 24h"), "{s}");
    // A retired day-list name opens the list itself, on Day.
    let (t, q) = crate::tabreq::parse("history").unwrap();
    a.handle(Msg::Tab(t, q));
    assert!(a.log_days && a.log_inner == "day");
    // An inner tab's own name, and a section's, open that inner tab.
    for (req, inner) in [
        ("log judges", "judges"),
        ("log verdicts", "judges"),
        ("log forecast", "ranked"),
        ("forecast", "ranked"),
    ] {
        a.runner = Arc::new(Fake::default());
        let (t, q) = crate::tabreq::parse(req).unwrap();
        a.handle(Msg::Tab(t, q));
        assert_eq!(a.log_inner, inner, "{req}");
    }
}

#[test]
fn a_confirmed_move_runs_claude_acct_through_hub_core() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Sessions, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.gather = fixture_sessions;
    a.controls.set(crate::controls::tests::fixture());
    a.handle(key('m'));
    assert!(fake.0.lock().unwrap().is_empty(), "nothing runs before y");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right))));
    a.handle(key('y'));
    assert_eq!(
        a.controls.running.as_deref(),
        Some("move lab/dotfiles-agent-3:2")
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
        Some(Ok("move lab/dotfiles-agent-3:2: done".into()))
    );
    let ran = fake.0.lock().unwrap().clone();
    assert!(
        ran.contains(&"claude-acct move dotfiles-agent-3 --server lab --to alt".to_string()),
        "{ran:?}"
    );
    assert!(ran.iter().all(|c| !c.starts_with("tmux")), "{ran:?}");
}

#[test]
fn hub_cards_is_the_widget_document_over_every_card_in_homes_order() {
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
    let mut want: Vec<_> = ["needs", "red"].map(String::from).to_vec();
    want.extend(
        hub_core::cards::grid(&Default::default())
            .iter()
            .map(|c| c.tab.to_string()),
    );
    assert_eq!(ids, want);
    // The queue read is in the document with the Home card's unit.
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
fn four_opens_the_queue_tab_and_home_counts_the_queue() {
    let mut a = app(Tab::Home);
    assert!(screen(&mut a, 140, 30).contains("Prometheus: reading"));
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    let s = screen(&mut a, 140, 50);
    let lines: Vec<&str> = s.lines().collect();
    assert!(
            lines[0].contains(
                "1 Home  2 Reports  3 Log  4 Queue  5 Sessions  6 Projects  7 Releases  8 Alerts  9 Infra  0 Schedules  Costs  Stack"
            ),
            "{s}"
        );
    // The Queue card counts the queue Home holds; the others read until their tab answers.
    assert!(
        s.contains("QUEUE  1 running")
            && s.contains("Running 1")
            && !s.contains("On a PR")
            && !s.contains("Ready")
            && !s.contains("Held")
            && s.contains("SESSIONS  - reading"),
        "{s}"
    );
    assert!(
        !s.contains("done today") && !s.contains("queue 1 running"),
        "{s}"
    );
    assert!(!s.contains("RUNNING (1)"), "{s}");

    a.handle(key('4'));
    assert_eq!(a.tab, Tab::Queue);
    let s = screen(&mut a, 140, 30);
    assert!(
        s.contains(
            "active 4  needs you 1  running 1  on a PR 0  ready 2  done 1  cancelled 0  all 5"
        ),
        "{s}"
    );
    assert!(
        s.lines().last().unwrap().contains("c cancel  +/- priority"),
        "{s}"
    );
    a.handle(key('1'));
    assert_eq!(a.tab, Tab::Home);
}

#[test]
fn a_confirmed_cancel_runs_agent_queue_through_hub_core() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Queue, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.handle(Msg::Queue(Box::new(queuetab::tests::fixture())));
    a.handle(key('c'));
    assert!(fake.0.lock().unwrap().is_empty(), "nothing runs before y");
    assert!(screen(&mut a, 140, 30).contains("Cancel pick-sides?"));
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
        Some("agent-queue cancel pick-sides")
    );
    assert_eq!(ran.iter().filter(|c| c.contains("cancel")).count(), 1);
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
    a.handle(key('4'));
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
    assert!(screen(&mut a, 160, 40).contains("- CANDIDATES (0, 0 auto)"));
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

/// The cards for tasktab's fixture feed: bnb/demo and personal/garden.
fn loaded() -> projtab::Loaded {
    loaded_n(0)
}

/// `loaded()` plus `extra` more projects, so the Projects table is taller than a screen.
fn loaded_n(extra: usize) -> projtab::Loaded {
    let stat = |profile: &str, name: &str, done: u32, open: u32| hub_core::projects::Stats {
        profile: profile.into(),
        name: name.into(),
        stage: "alpha".into(),
        version: Some("v0.1.0".into()),
        progress: hub_core::projects::Progress {
            open,
            done,
            open_weight: open,
            done_weight: done,
            closed_28d: 1,
            closed_weight_28d: 1,
            ..Default::default()
        },
        window: Some(hub_core::projects::Window {
            committed: done + open,
            delivered: done,
            open,
            ..Default::default()
        }),
        ..Default::default()
    };
    let mut stats = vec![stat("personal", "garden", 1, 1), stat("bnb", "demo", 1, 3)];
    stats.extend((0..extra).map(|i| stat("bnb", &format!("extra-{i:02}"), 1, 2)));
    projtab::Loaded { stats: Ok(stats) }
}

/// Answer the reads entering the tab started (the fake prints nothing): wait for both.
fn settle(a: &mut App, rx: &std::sync::mpsc::Receiver<Msg>) {
    let (mut tasks, mut cards) = (false, false);
    while !(tasks && cards) {
        let m = rx.recv().unwrap();
        tasks |= matches!(m, Msg::Tasks(_));
        cards |= matches!(m, Msg::Projects(_));
        a.handle(m);
    }
}

#[test]
fn p_on_a_row_toggles_its_focus_through_the_cli_and_an_empty_view_writes_nothing() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    a.handle(key('6'));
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
fn the_projects_tab_lists_cards_then_opens_one_projects_rows_under_its_card() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Home, tx);
    let fake = Arc::new(Fake::default());
    a.runner = fake.clone();
    assert_eq!(
        Tab::parse("board"),
        Some(Tab::Projects),
        "`a` opens it there"
    );
    // Projects is the sixth tab on the bar, so 6 opens it.
    a.handle(key('6'));
    assert_eq!(a.tab, Tab::Projects);
    let s = screen(&mut a, 140, 30);
    let bar = s.lines().next().unwrap();
    assert!(
        bar.contains("5 Sessions  6 Projects") && !bar.contains("Fleet"),
        "{s}"
    );
    assert!(s.contains("Reading notes projects..."), "{s}");
    settle(&mut a, &rx);
    assert!(screen(&mut a, 140, 30).contains("notes projects --stats --json"));

    a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
    a.handle(Msg::Projects(Box::new(loaded())));
    let s = screen(&mut a, 140, 30);
    let at = |t: &str| s.find(t).unwrap_or_else(|| panic!("{t} missing:\n{s}"));
    assert!(
        at("[Projects] Board 1  Sprints 0  Deliverables") < at("PROJECT "),
        "{s}"
    );
    assert!(
        at("demo  ") < at("garden  "),
        "by name when none is in flight"
    );
    assert!(s.contains("1/4"), "the window, delivered of committed: {s}");
    assert!(s.lines().last().unwrap().contains("a board"), "{s}");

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
        !s.contains("ROWS  "),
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
    assert_eq!(a.pv.inner, "rows", "Right steps Overview, Sprint, Rows");
    let s = screen(&mut a, 140, 30);
    assert!(
        at_line(&s, "Projects > demo  bnb, alpha") < at_line(&s, "ROWS  4 of 4 rows"),
        "{s}"
    );
    assert!(!s.contains("water the beds"), "only demo's rows:\n{s}");
    assert!(s.lines().last().unwrap().contains("t/T tag"), "{s}");
    // The selected row in full sits under the rows, above the keys.
    assert!(
        at_line(&s, "ROWS  ") < at_line(&s, "no id  bnb/demo  human  v0.1.0  open  urgent"),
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
            &"notes ptask demo --profile bnb --exact drop --why stale -- - [ ] fix the menu"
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

    // All keeps the cross-project board, the last row scrolled into view.
    a.handle(key('a'));
    assert_eq!(a.tv.project, None);
    for _ in 0..4 {
        a.handle(key('j'));
    }
    let s = screen(&mut a, 140, 12);
    assert!(
        s.contains("water the beds"),
        "the last row scrolled into view:\n{s}"
    );
    assert!(!s.contains("PROJECTS  2 projects"), "{s}");
    assert!(
        !s.contains("sheet  /v/"),
        "a short window has no preview:\n{s}"
    );

    // `hub tab projects garden` opens garden's rows.
    a.handle(Msg::Tab(Tab::Projects, Some("garden".into())));
    assert_eq!(a.tv.project, Some(("personal".into(), "garden".into())));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Tab))));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::BackTab))));
    assert_eq!(a.tab, Tab::Projects, "the last tab");
}

fn at_line(s: &str, t: &str) -> usize {
    s.lines()
        .position(|l| l.contains(t))
        .unwrap_or_else(|| panic!("{t} missing:\n{s}"))
}

#[test]
fn only_an_item_file_under_the_queue_dir_is_a_queue_change() {
    let d = Path::new("/q");
    assert!(is_queue_file(d, Path::new("/q/queued/fix-it.md")));
    assert!(is_queue_file(d, Path::new("/q/done/2026-11-03/fix-it.md")));
    assert!(!is_queue_file(d, Path::new("/q/queued/.fix-it.tmp")));
    assert!(!is_queue_file(d, Path::new("/elsewhere/queued/fix-it.md")));
}

fn screen(a: &mut App, w: u16, h: u16) -> String {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| a.draw(f)).unwrap();
    let buf = t.backend().buffer().clone();
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn proposal(id: &str, stream: &str) -> Proposal {
    Proposal {
        id: id.into(),
        stream: stream.into(),
        project: "dotfiles".into(),
        title: format!("Do {id}"),
        why: "it costs".into(),
        verb: "queue".into(),
        does: "agent-queue add --project dotfiles -- x".into(),
        created: "2026-11-05T10:00:00Z".into(),
        ..Proposal::default()
    }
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
    a.handle(key('1'));
    a.controls.set(crate::controls::tests::fixture());
    a.handle(Msg::SessionFeed(Box::default()));
    assert!(!a.controls.open && a.session_want.is_none());
}

#[test]
fn home_says_nothing_about_proposals_before_the_read_answers() {
    let mut a = app(Tab::Home);
    let s = screen(&mut a, 120, 40);
    assert!(
        s.contains("PROPOSALS  reading") && !s.contains("nothing proposed"),
        "{s}"
    );
    a.proposals = Some(Ok(vec![]));
    assert!(screen(&mut a, 120, 40).contains("nothing proposed"));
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
                line: "red".into(),
                details: vec![],
                link: "#infra",
            },
            fix: Some(hub_core::briefing::Fix {
                project: "agent-runtime",
                task: "Fix the nightly".into(),
                queued: None,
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
        first.contains("1 Home") && first.contains(" 9 ") && first.contains(" RED"),
        "{s}"
    );
    let at = |t: &str| s.find(t).unwrap_or_else(|| panic!("{t} missing: {s}"));
    // The Health card counts the machines from the same read.
    // cc:red_now is agent work: Home routes it to Alerts, so Needs you does not list it (ar-4018).
    assert!(!s.contains("watch gateway-errors"), "{s}");
    assert!(!s.contains("NEEDS YOU (1)"), "{s}");
    assert!(at("HEALTH") < at("NEEDS YOU"), "the cards lead: {s}");
    assert!(
        !s.contains("ci NODATA"),
        "the health chips are Alerts': {s}"
    );
    assert!(!s.contains("MACHINES"), "the machinery is Infra's: {s}");
    assert!(s.lines().last().unwrap().contains("r refresh"));
}

#[test]
fn a_retired_tab_name_opens_its_new_home() {
    assert_eq!(Tab::parse("overview"), Some(Tab::Home));
    assert_eq!(Tab::parse("waiting"), Some(Tab::Home));
    assert_eq!(Tab::parse("ci"), Some(Tab::Infra));
    assert_eq!(Tab::parse("machines"), Some(Tab::Infra));
    assert_eq!(Tab::parse("jobs"), Some(Tab::Infra));
    assert_eq!(Tab::parse("forecast"), Some(Tab::Log));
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
        let id = t.title().to_lowercase();
        if i >= 10 {
            assert_eq!((t.digit(), hub_core::layout::bar_digit(&id)), (' ', None));
            continue;
        }
        let d = char::from_digit((i as u32 + 1) % 10, 10).unwrap();
        assert_eq!((t.digit(), Tab::by_digit(d)), (d, Some(*t)));
        assert_eq!(
            hub_core::layout::bar_digit(&id),
            d.to_digit(10).map(|n| n as usize),
            "the badges name this digit"
        );
    }
    assert_eq!((Tab::Alerts.digit(), Tab::Infra.digit()), ('8', '9'));
    assert_eq!(
        (
            Tab::Schedules.digit(),
            Tab::Costs.digit(),
            Tab::by_digit('0')
        ),
        ('0', ' ', Some(Tab::Schedules))
    );
    assert_eq!(Tab::Daily.digit(), ' ');
    assert_eq!(Tab::by_digit('2'), Some(Tab::Reports));
    assert_eq!(Tab::by_digit('3'), Some(Tab::Log));
}

#[test]
fn the_reports_tab_reads_on_entering_and_left_right_switch_today_and_archive() {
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
    assert_eq!(a.reports_inner, "archive");
    assert!(screen(&mut a, 100, 20).contains("Nothing archived yet."));
    a.handle(right());
    assert_eq!(a.reports_inner, "today", "it wraps");
    // A request names the inner tab: a past day is Archive's.
    a.handle(Msg::Tab(Tab::Reports, Some("2020-01-02".into())));
    assert_eq!(a.reports_inner, "archive");
    let (t, q) = crate::tabreq::parse("reports archive").unwrap();
    assert_eq!((t, q.as_deref()), (Tab::Reports, Some("archive")));
    // The tab has no digit of its own to hide: it is the bar's second.
    assert_eq!(Tab::by_digit('2'), Some(Tab::Reports));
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
        prev: Some("2026-11-04".into()),
        markdown: "## Focus\n### Urgent\n- [ ] fix the menu\n".into(),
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
        text: "- call the vet\n".into(),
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
        .map(|i| format!("kind{i} means a long thing"))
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

/// Sessions with its Runners inner tab shown, the fleet read marked as running so no test
/// reads this account's agentctl files.
fn runners_app() -> App {
    let mut a = app(Tab::Sessions);
    a.fleet_read.busy = true;
    a.sessions_inner = "runners";
    a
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
    assert!(bar.contains("5 Sessions") && !bar.contains("Fleet"), "{s}");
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
    a.shepherd_read.busy = true;
    assert_eq!(a.sessions_inner, "sessions");
    assert!(screen(&mut a, 160, 20).contains("[Sessions]"));
    // Negative control: on the Sessions inner tab an agentctl or ledger event reads nothing.
    a.handle(Msg::Files);
    a.handle(Msg::ShepherdFiles);
    assert!(!a.fleet_read.again && !a.shepherd_read.again);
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
    assert!(!a.shepherd_read.again, "Shepherd is not shown");
    press(&mut a, KeyCode::Right);
    assert_eq!(a.sessions_inner, "shepherd");
    assert!(a.shepherd_read.again, "showing Shepherd reads its ledger");
    a.fleet_read.again = false;
    a.shepherd_read.again = false;
    a.handle(Msg::Files);
    assert!(!a.fleet_read.again, "Runners is not shown");
    a.handle(Msg::ShepherdFiles);
    assert!(a.shepherd_read.again);
    a.handle(Msg::Shepherd(Box::default()));
    let s = screen(&mut a, 160, 20);
    assert!(
        s.contains("[Shepherd]") && s.contains("Nothing due."),
        "{s}"
    );
    // Right wraps to Sessions, Left goes back.
    press(&mut a, KeyCode::Right);
    assert_eq!(a.sessions_inner, "sessions");
    press(&mut a, KeyCode::Left);
    assert_eq!(a.sessions_inner, "shepherd");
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
    a.shepherd_read.busy = true;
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

/// The fixture's runs with #3 (red) and #2 tied to binks releases, as the graph joins them.
fn release_fixture() -> Builds {
    let mut b = bv::tests::fixture();
    for (r, tag) in b.rows.iter_mut().zip(["v1.2.0", "v1.1.0"]) {
        r.release = Some(hub_core::release_graph::RunRelease {
            project: "binks".into(),
            tag: tag.into(),
        });
    }
    b.released = hub_core::builds::Counts {
        total: 2,
        red: 1,
        recent_red: 1,
        ..Default::default()
    };
    b
}

fn builds_app() -> App {
    let mut a = app(Tab::Releases);
    a.files.builds.ledger = "/nonexistent/ci/runs.jsonl".into();
    a.releases = Some(Releases::default());
    a.builds = Some(release_fixture());
    a
}

fn press(a: &mut App, c: KeyCode) {
    a.handle(Msg::Input(Event::Key(KeyEvent::from(c))));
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
        title: title.into(),
        header: "end to end 46m | complete".into(),
        coverage: "complete".into(),
        ..Default::default()
    };
    a.handle(Msg::BuildDetail(gen + 9, Box::new(Ok(opened("#9 stale")))));
    a.handle(Msg::BuildDetail(
        gen,
        Box::new(Ok(opened("#3 Tests  red  2m  $0.20"))),
    ));
    let s = screen(&mut a, 80, 40);
    assert!(
        s.contains("#3 Tests  red  2m  $0.20") && !s.contains("#9 stale"),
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
    assert_eq!(a.rv.on(), "flow", "Left wraps before the first");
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

/// Infra on its Runs inner tab, with every run read.
fn ci_app() -> App {
    let mut a = infra_app();
    a.tab = Tab::Infra;
    a.infra_inner = "runs";
    a.files.builds.ledger = "/nonexistent/ci/runs.jsonl".into();
    a.builds = Some(release_fixture());
    a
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
fn a_skill_link_opens_stack_skills_on_that_skill() {
    let (t, q) = crate::tabreq::parse("stack skills skill:=shepherd").unwrap();
    assert_eq!(t, Tab::Stack);
    let mut a = ci_app();
    a.tab = Tab::Stack;
    a.open_query(q);
    assert_eq!(a.stv.on(), "skills");
    assert_eq!(a.stv.skills.view.q, "skill:=shepherd");
    // An inner tab's bare name still just shows it.
    let (_, q) = crate::tabreq::parse("stack hooks").unwrap();
    a.open_query(q);
    assert_eq!(a.stv.on(), "hooks");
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

/// `release-state`: two projects' channels, and for `changelog` the tags v3 v2 v1 with the one
/// asked for (the newest when none), every `changelog` argv recorded. The pane's app status
/// read (`release-state show`, then kubectl, which answers not read) is not what these count.
#[derive(Default)]
struct Rel(std::sync::Mutex<Vec<String>>);

impl Runner for Rel {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        if argv.first().map(String::as_str) != Some("release-state") {
            return Err("no cluster in tests".into());
        }
        if argv.get(1).map(String::as_str) == Some("changelog") {
            self.0.lock().unwrap().push(argv.join(" "));
        }
        let row = |p: &str| {
            serde_json::json!({"project": p, "id": format!("{p}-prod"), "channel": "prod",
                    "pinned": {"value": "v2", "source": "manifest"}, "status": "drift"})
        };
        Ok(match argv.get(1).map(String::as_str) {
            Some("changelog") => {
                let tag = argv.get(4).map_or("v3", String::as_str);
                serde_json::json!({"project": argv[3], "tag": tag, "source": "merged PRs",
                        "range": format!("prev..{tag}"), "text": "- a fix (#1)",
                        "tags": ["v3", "v2", "v1"]})
            }
            _ => serde_json::json!({"generated_epoch": 1, "rows": [row("alpha"), row("beta")]}),
        }
        .to_string())
    }
}

fn with_releases() -> (App, Arc<Rel>, std::sync::mpsc::Receiver<Msg>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Releases, tx);
    let rel = Arc::new(Rel::default());
    a.runner = rel.clone();
    a.releases = Some(hub_core::releases::read(rel.as_ref(), &[]));
    // The page reads take the PR store and job archive from here, never the real ones: the
    // human's 11 MB PR store outran the answer wait under load (ar-6139).
    a.files.builds.prs = "/nonexistent/prs".into();
    a.files.builds.jobs = "/nonexistent/ci/jobs.jsonl".into();
    (a, rel, rx)
}

/// The next changelog answer; app status answers on the way are handled, not counted.
fn changelog(a: &mut App, rx: &std::sync::mpsc::Receiver<Msg>) -> Msg {
    loop {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(m @ Msg::Changelog(..)) => return m,
            Ok(m @ Msg::AppStatus(..)) => a.handle(m),
            _ => panic!("no changelog answer"),
        }
    }
}

fn answer(a: &mut App, rx: &std::sync::mpsc::Receiver<Msg>) {
    let m = changelog(a, rx);
    a.handle(m);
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

/// Costs with a token snapshot read, no read left to start.
fn costs_app(tokens: bool) -> App {
    let mut a = app(Tab::Costs);
    a.costs_read.busy = true;
    let c = hub_core::costs::Costs {
        tokens: tokens.then(Default::default),
        ..Default::default()
    };
    a.handle(Msg::Costs(Box::new(c)));
    a.costs_read.busy = true;
    a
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
    assert_eq!((a.cv.inner, a.seek), ("models", Some("tokens")));
}

#[test]
fn u_folds_and_opens_the_tokens_fold_on_costs_and_goes_to_it_and_big_u_switches_its_window() {
    let k = |c| Msg::Input(Event::Key(KeyEvent::from(c)));
    let mut a = costs_app(true);
    a.cv.inner = "models";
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
    assert!(screen(&mut a, 100, 60).contains("yesterday:"));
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
    a.cv.inner = "models";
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
    a.cv.inner = "models";
    a.handle(k(KeyCode::Char('u')));
    a.handle(k(KeyCode::Char('U')));
    a.handle(k(KeyCode::Char('l')));
    assert_eq!(
        (a.cv.tokens.open, a.cv.tokens.day, a.cv.langfuse),
        (None, false, None)
    );
    assert!(screen(&mut a, 100, 60).contains("no snapshot in ~/.agent/token-usage"));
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
fn a_failed_fleet_bench_draws_the_fallbacks() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = log_app(tx);
    a.forecast = Some(Forecast::read_with("hub-test-no-such-fleet-bench"));
    a.runner = Arc::new(Fake::default());
    a.handle(key('f'));
    let s = screen(&mut a, 160, 200);
    assert!(
        s.contains("No forecast: hub-test-no-such-fleet-bench"),
        "{s}"
    );
    assert!(
        s.contains("no baseline yet: fleet-bench forecast --baseline <label>"),
        "{s}"
    );
}

/// Infra with its Jobs section open as the whole table.
fn jobs_app() -> App {
    let mut a = app(Tab::Infra);
    a.infra_open = Some(Opened::Jobs);
    a
}

fn key(c: char) -> Msg {
    Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char(c))))
}

fn arrow(c: KeyCode) -> Msg {
    Msg::Input(Event::Key(KeyEvent::from(c)))
}

#[test]
fn a_tab_request_switches_the_running_board() {
    let mut a = app(Tab::Home);
    // Entering Runners and Sessions read the fleet and fleet-bench; mark them already reading
    // so no test runs them.
    a.fleet_read.busy = true;
    a.forecast_read.busy = true;
    a.handle(Msg::Tab(Tab::Sessions, Some("fleet".into())));
    assert_eq!((a.tab, a.sessions_inner), (Tab::Sessions, "runners"));
    a.handle(key('5'));
    assert_eq!(a.tab, Tab::Sessions);
    a.handle(key('3'));
    assert_eq!(a.tab, Tab::Log);
}

#[test]
fn a_failed_watch_or_socket_is_on_screen_and_the_tick_reads_the_boards() {
    let mut a = runners_app();
    assert!(!screen(&mut a, 160, 6).contains("no file watch"));
    a.watch_failed = Some("inotify full".into());
    a.tab_failed = Some("path must be shorter than SUN_LEN".into());
    let s = screen(&mut a, 240, 6);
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
        !a.boards_read.busy && a.boards_stale,
        "on Runners the tick only marks the boards to read"
    );
    a.sessions_go("sessions");
    assert!(a.boards_read.busy, "the tick stood in for the watch");
}

#[test]
fn a_board_file_change_reads_the_boards_only_where_they_are_drawn() {
    // Sessions' Runners and Shepherd draw no board read (rule 10): a change waits for a page
    // that does, which reads it once on showing.
    let mut a = runners_app();
    a.handle(Msg::BoardFiles);
    assert!(!a.boards_read.busy && a.boards_stale, "Runners");
    a.sessions_go("shepherd");
    assert!(!a.boards_read.busy, "Shepherd");
    a.sessions_go("sessions");
    assert!(
        a.boards_read.busy && !a.boards_stale,
        "the Sessions inner tab reads it"
    );
    // Negative control: on Home a change is read at once.
    let mut h = app(Tab::Home);
    h.handle(Msg::BoardFiles);
    assert!(h.boards_read.busy && !h.boards_stale);
    let mut i = app(Tab::Infra);
    i.handle(Msg::BoardFiles);
    i.go(Tab::Log);
    assert!(i.boards_read.busy, "a tab switch catches up");
}

fn infra_app() -> App {
    let mut a = app(Tab::Home);
    a.infra = Some(board::tests::built(&board::tests::fixture()));
    a.jobs = Some(Jobs {
        at: 0,
        window_secs: 86400,
        jobs: vec![hub_core::jobs::Job::new(
            hub_core::jobs::Source::Unity,
            "gate",
            hub_core::jobs::State::Done,
        )],
        errors: vec![],
        ci: None,
    });
    a
}

/// The first body line under the tab bar.
fn top(s: &str) -> &str {
    s.lines().nth(1).unwrap_or("")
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
        at("HEALTH") < at("FIRING  3") && at("FIRING  3") < at("watch gateway-errors"),
        "{s}"
    );
    assert!(!s.contains("FIXES"), "Fixes is its own inner tab: {s}");
    a.av.inner = "fixes";
    assert!(screen(&mut a, 160, 80).contains("FIXES  read failed"));
    assert!(s.contains("fleet-bench reds: cannot read the queue"), "{s}");
    assert!(!s.contains("reds: reds:"), "the source is said once: {s}");
    assert!(!s.contains("MACHINE "), "the machines are Infra's: {s}");
}

/// The open Infra page's kind and name.
fn open(a: &App) -> Option<(Kind, &str)> {
    a.infra_page.as_ref().map(|p| (p.kind(), p.name()))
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
        head: format!("{want}, local, up"),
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
        head: format!("{want}, 1/3 busy, 2 waiting"),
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
    assert!(screen(&mut a, 160, 60).contains("What it checks the nightly on main"));
    a.handle(key('j'));
    assert_eq!(
        a.av.selected(a.alerts.as_ref().unwrap())
            .map(|r| r.what.as_str()),
        Some("dream")
    );
    // Esc shuts the row first, then clears a view, then is no longer the tab's.
    a.handle(esc());
    assert!(!a.av.open);
    a.handle(key('f'));
    assert_eq!(a.av.table.view.state, "trip");
    assert!(!screen(&mut a, 160, 60).contains("dream  sentinel"));
    a.handle(esc());
    assert!(a.av.table.is_default());
    assert!(!a.alerts_key(KeyEvent::from(KeyCode::Esc)));
    // Right shows Watches in place of the firing table, whose keys rest there; Left is back.
    assert!(!screen(&mut a, 160, 80).contains("LAST RUN"));
    a.scroll = 5;
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right))));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right))));
    assert_eq!((a.av.on(), a.scroll), ("watches", 0));
    let s = screen(&mut a, 160, 80);
    assert!(s.contains("LAST RUN") && !s.contains("SOURCE"), "{s}");
    assert!(
        s.contains("+1 ok (w shows them)") && !s.contains("disk"),
        "{s}"
    );
    a.handle(key('w'));
    assert!(
        screen(&mut a, 160, 80).contains("disk"),
        "w shows the ok watches"
    );
    a.handle(key('w'));
    assert!(
        !screen(&mut a, 160, 80).contains("disk"),
        "and folds them again"
    );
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
    assert_eq!((a.tab, a.qv.table.view.q.as_str()), (Tab::Queue, "ar-9"));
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
fn left_right_walk_the_list_all_rows_deliverables_coverage_and_ladder_and_board_opens_all_rows() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Projects, tx);
    a.projects_read.busy = true;
    a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
    a.handle(Msg::Projects(Box::new(loaded())));
    let on = |a: &App| a.pv.top(&a.tv);
    assert_eq!(on(&a), Some("list"));
    a.handle(arrow(KeyCode::Right));
    assert_eq!(on(&a), Some("all"));
    let s = screen(&mut a, 140, 30);
    assert!(
        s.contains(" Projects [Board 1] Sprints 0  Deliverables "),
        "{s}"
    );
    a.handle(arrow(KeyCode::Right));
    assert_eq!(on(&a), Some("sprints"));
    a.handle(arrow(KeyCode::Right));
    assert_eq!(on(&a), Some("deliverables"));
    assert!(!a.coverage_read.busy, "Coverage reads only once it shows");
    a.handle(arrow(KeyCode::Right));
    assert_eq!(on(&a), Some("coverage"));
    assert!(a.coverage_read.busy, "showing Coverage did not read it");
    assert!(screen(&mut a, 140, 30).contains("Coverage  reading the department stores"));
    a.handle(arrow(KeyCode::Left));
    a.handle(arrow(KeyCode::Right));
    a.handle(Msg::Coverage(Box::default()));
    assert!(
        !a.coverage_read.busy,
        "showing Coverage again during its read queued a second one"
    );
    a.handle(arrow(KeyCode::Right));
    assert_eq!(on(&a), Some("ladder"));
    a.handle(arrow(KeyCode::Left));
    assert!(
        !a.coverage_read.busy,
        "Coverage shown again read a fresh answer"
    );
    a.coverage_at = std::time::Instant::now().checked_sub(COVERAGE_REFRESH);
    a.handle(arrow(KeyCode::Right));
    a.handle(arrow(KeyCode::Left));
    assert!(
        a.coverage_read.busy,
        "a stale Coverage shown again was not read"
    );
    a.handle(arrow(KeyCode::Right));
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
    // `hub --tab board` and its search open Board
    let (t, q) = crate::tabreq::parse("board").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(on(&a), Some("all"));
    assert!(a.tv.table.view.q.is_empty(), "board is no search");
    let (t, q) = crate::tabreq::parse("board id:=ar-1").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(
        (on(&a), a.tv.table.view.q.as_str()),
        (Some("all"), "id:=ar-1")
    );
    // A row's link (links::Link::tab_args, `projects all id:=<id>`) is Board searched to it,
    // on the default chip, which lists an open epic it names (hub-core `Row::PIN`).
    a.tv.table.view.state = "epics".into();
    a.go(Tab::Home);
    a.follow(&Link::to(Kind::Row, "ar-2"));
    assert_eq!(
        (a.tab, on(&a), a.tv.table.view.q.as_str()),
        (Tab::Projects, Some("all"), "id:=ar-2")
    );
    assert!(
        a.tv.table.view.state.is_empty(),
        "the link opens the default chip"
    );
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
    assert_eq!(a.pv.top(&a.tv), Some("list"));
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
    // Machines the same way, its headline numbers first, and n/N step between the section
    // headings from there (a short screen, so the pools are a scroll away).
    let (t, q) = crate::tabreq::parse("machines").unwrap();
    a.handle(Msg::Tab(t, q));
    let s = screen(&mut a, 160, 6);
    assert!(top(&s).starts_with("nodes "), "{s}");
    a.handle(key('n'));
    let s = screen(&mut a, 160, 6);
    assert!(top(&s).starts_with("JOB KINDS  all"), "{s}");
    a.handle(key('N'));
    assert!(top(&screen(&mut a, 160, 6)).starts_with("nodes "));
}

#[test]
fn printed_infra_shows_every_inner_tab_under_the_strip() {
    let mut a = infra_app();
    a.handle(key('9'));
    a.infra_all = true;
    let s = screen(&mut a, 160, 400);
    let at = |t: &str| s.find(t).unwrap_or_else(|| panic!("{t} missing: {s}"));
    for w in [
        "[Machines]",
        "MACHINES  all",
        "JOB KINDS  all",
        "CI RUNNERS",
        "CI MACHINES  all",
        "RUNNERS  3 jobs running",
        "WAITING  all",
        "Local Unity: ",
        "PIPELINES",
        "Enter opens",
    ]
    .windows(2)
    {
        assert!(at(w[0]) < at(w[1]), "{} after {}: {s}", w[1], w[0]);
    }
}

#[test]
fn infra_leads_with_its_strip_and_left_right_switch() {
    let mut a = infra_app();
    a.handle(key('9'));
    let s = screen(&mut a, 160, 200);
    let bar = s.lines().next().unwrap();
    assert!(
        bar.contains("8 Alerts  9 Infra") && !bar.contains("Machines"),
        "{s}"
    );
    assert!(
        top(&s).starts_with("[Machines] Runners  Runs  Pipelines  Tests  Jobs   <- -> switch"),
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
    assert!(at(&s, "MACHINES  all") < at(&s, "JOB KINDS  all"), "{s}");
    assert!(!s.contains("GOVERNOR") && !s.contains("POWER"), "{s}");
    assert!(!s.contains("CI RUNNERS"), "{s}");
    let right = || Msg::Input(Event::Key(KeyEvent::from(KeyCode::Right)));
    a.handle(right());
    let s = screen(&mut a, 160, 200);
    assert!(top(&s).starts_with(" Machines [Runners]"), "{s}");
    assert!(
        s.contains("CI RUNNERS") && !s.contains("JOB KINDS  all"),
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
        top(&s).starts_with(" Machines  Runners  Runs  Pipelines  Tests [Jobs]"),
        "{s}"
    );
    assert!(
        s.contains("Enter opens the table") && !s.contains("JOB KINDS  all"),
        "{s}"
    );
    // Right from the last wraps to the first, Left back again.
    a.handle(right());
    assert_eq!(a.infra_inner, "machines");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Left))));
    assert_eq!(a.infra_inner, "jobs");
    // An inner tab's own name opens it; a name that moved goes to its new tab.
    let (t, q) = crate::tabreq::parse("infra machines").unwrap();
    a.handle(Msg::Tab(t, q));
    assert_eq!(a.infra_inner, "machines");
    // The old CI inner tab's words land on Runners; each new inner tab's name opens it.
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
    a.handle(key('9'));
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
        body[0].starts_with("[Machines] Runners  Runs  Pipelines  Tests  Jobs"),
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
        strip(&a).starts_with("[Machines] Runners  Runs  Pipelines  Tests  Jobs"),
        "{}",
        strip(&a)
    );
    if let Some(i) = a.infra.as_mut() {
        i.ci.red = vec!["queued job needs gpu".into()];
    }
    assert!(
        strip(&a).starts_with("[Machines] Runners 1  Runs"),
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
    a.handle(key('9'));
    // On Machines and CI, Enter opens the selected row's record; on Jobs, the jobs table.
    a.infra_inner = "jobs";
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Enter))));
    assert_eq!(a.infra_open, Some(Opened::Jobs));
    let s = screen(&mut a, 120, 20);
    assert!(top(&s).starts_with("all 1  running 0"), "{s}");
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

fn schedule(kind: &str, name: &str, page: &str) -> Schedule {
    let mut r = Schedule::default();
    (r.kind, r.name, r.page) = (kind.into(), name.into(), page.into());
    r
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
    assert_eq!(a.selected_schedule().map(|r| r.name.as_str()), Some("b"));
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
        bar.starts_with(" HUB  1  2  3  4  5  6  7  8  9  0 Schedules "),
        "{bar:?}"
    );
    let wide: String = a
        .tab_bar(150)
        .spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect();
    assert!(wide.contains(" 1 Home "), "{wide:?}");
}

#[test]
fn number_keys_switch_pages_and_q_quits() {
    let mut a = app(Tab::Home);
    let key = |c| Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char(c))));
    (a.alerts_read.busy, a.reds_read.busy) = (true, true);
    a.handle(key('8'));
    assert_eq!((a.tab, a.seek), (Tab::Alerts, None));
    a.handle(key('9'));
    assert_eq!((a.tab, a.seek), (Tab::Infra, None));
    a.reports_read.busy = true;
    a.handle(key('2'));
    assert_eq!(a.tab, Tab::Reports);
    a.handle(key('3'));
    assert_eq!(a.tab, Tab::Log);
    a.schedules_read.busy = true;
    a.handle(key('0'));
    assert_eq!(a.tab, Tab::Schedules, "0 opens the tenth tab");
    // Costs is past the tenth: Tab reaches it and no digit does.
    assert_eq!(
        (Tab::Costs.digit(), Tab::by_digit('1')),
        (' ', Some(Tab::Home))
    );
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
    // An armed confirm keeps its Esc.
    let mut a = app(Tab::Queue);
    a.popup = true;
    a.qv.confirm = Some("x".into());
    a.handle(esc());
    assert!(a.qv.confirm.is_none() && !a.quit);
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
    let gen = a.jv.log.as_ref().unwrap().gen;
    let text: String = (1..=100).map(|n| format!("line {n}\n")).collect();
    a.handle(Msg::Log(gen, Ok(text)));
    let s = screen(&mut a, 60, 20);
    assert!(s.contains("line 100") && !s.contains("line 92 "), "{s}");
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Char('K')))));
    let s = screen(&mut a, 60, 20);
    assert!(!s.contains("line 100") && s.contains("line 92 "), "{s}");
    // A read for a pane since reopened is dropped.
    a.handle(Msg::Log(gen + 5, Ok("stale".into())));
    assert!(!screen(&mut a, 60, 20).contains("stale"));
}
