//! What a hub reads and opens as a tab comes into view (`app/entered.rs`).

use super::*;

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
fn the_first_queue_rereads_the_releases_a_hub_opened_on_the_overview_read_without_it() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Overview, tx);
    a.releases_read.busy = true;
    a.handle(Msg::Queue(Box::new(long_queue(1))));
    assert!(a.releases_read.again, "Releases would open on '-' ROWS");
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
fn a_project_named_at_launch_stays_shut_once_the_reader_has_moved_on() {
    // The cards are in and the feed and the queue are not: a key, then the late reads.
    let after = |k: KeyEvent| {
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut a = with_tx(Tab::Projects, tx);
        a.open_query(Some("garden".into()));
        a.handle(Msg::Projects(Box::new(loaded())));
        a.handle(Msg::Input(Event::Key(k)));
        let tab = a.tab;
        a.scroll = 7;
        a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
        a.handle(Msg::Queue(Box::new(long_queue(1))));
        assert_eq!((a.tab, a.scroll), (tab, 7), "{k:?}: the page moved");
        a.tv.project
    };
    assert_eq!(after(KeyCode::Tab.into()), None, "another tab");
    assert_eq!(after(KeyCode::Down.into()), None, "a move in the list");
    assert_eq!(after(KeyCode::PageDown.into()), None, "a scroll");
    let half = KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL);
    assert_eq!(after(half), None, "half a page");
}

#[test]
fn a_named_projects_page_is_read_by_the_live_hub_and_not_again_by_once() {
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Projects, tx);
    // `--once` holds every read, the page too, by the time it opens the project.
    a.projects = Some(loaded());
    a.tasks = Some(Ok(crate::tasktab::tests::fixture()));
    a.queue = Some(long_queue(1));
    a.open_named(Some("garden".into()));
    assert!(a.pv.open && !a.proj_page_read.busy, "no second page read");
    // The live hub opens it on the last read to land, and asks for its page then.
    let (tx, _rx) = std::sync::mpsc::channel();
    let mut a = with_tx(Tab::Projects, tx);
    a.open_query(Some("garden".into()));
    a.handle(Msg::Projects(Box::new(loaded())));
    a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
    a.handle(Msg::Queue(Box::new(long_queue(1))));
    assert!(a.pv.open && a.proj_page_read.busy, "its page is asked for");
    // A running hub that holds all three opens it at once and asks for the page with it.
    let mut a = app(Tab::Home);
    a.projects = Some(loaded());
    a.tasks = Some(Ok(crate::tasktab::tests::fixture()));
    a.queue = Some(long_queue(1));
    a.handle(Msg::Tab(Tab::Projects, Some("garden".into())));
    assert!(a.pv.open && a.proj_page_read.busy, "asked for on opening");
}

#[test]
fn hub_tab_projects_with_a_name_opens_that_projects_rows() {
    let mut a = app(Tab::Home);
    a.handle(Msg::Tasks(Box::new(Ok(crate::tasktab::tests::fixture()))));
    a.handle(Msg::Projects(Box::new(loaded())));
    a.handle(Msg::Queue(Box::new(long_queue(1))));
    a.handle(Msg::Tab(Tab::Projects, Some("garden".into())));
    assert_eq!(a.tv.project, Some(("personal".into(), "garden".into())));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::Tab))));
    a.handle(Msg::Input(Event::Key(KeyEvent::from(KeyCode::BackTab))));
    assert_eq!(a.tab, Tab::Projects, "the last tab");
}
