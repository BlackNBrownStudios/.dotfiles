//! `hub --once`: the steps `print_once` runs to read each page's sources and print it as plain text.

use std::io::Write;

use crate::app::{self, App, Msg, Tab};
use crate::fit::plain;
use crate::{print_releases, read_projects_once, read_runs, reportstab, settingstab};

/// What `hub --once` was asked for: the tab, its section and the columns to print at.
#[derive(Clone, Copy)]
pub(crate) struct Once<'a> {
    pub tab: Option<Tab>,
    pub section: Option<&'a str>,
    pub w: usize,
}

/// The columns to print at: `$COLUMNS`, else the terminal's, else 80.
pub(crate) fn terminal_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|c| c.parse().ok())
        .or_else(|| {
            ratatui::crossterm::terminal::size()
                .ok()
                .map(|(w, _)| w as usize)
        })
        .unwrap_or(80)
}

/// Prints the app's current page, one plain line a row.
fn write_page(a: &App, w: usize, out: &mut impl Write) {
    for l in a.page_lines(w) {
        let _ = writeln!(out, "{}", plain(&l));
    }
}

/// The tabs read before Home's and Queue's sources: Sessions and Log, Daily and Reports. None for any other.
pub(crate) fn print_front_tab(a: &mut App, o: Once, out: &mut impl Write) -> Option<i32> {
    let Once { tab, section, w } = o;
    match tab {
        Some(t @ (Tab::Sessions | Tab::Log)) => once_sessions(a, t, section),
        // Daily prints the note, or with `--tab outbox` the outbox under it.
        Some(Tab::Daily) => once_daily(a, section),
        // Reports prints the stream, or with a word (`archive`, a date) that inner tab.
        Some(Tab::Reports) => once_reports(a, section),
        _ => return None,
    }
    write_page(a, w, out);
    Some(0)
}

/// Reads Sessions or Log's sources and makes it the page.
fn once_sessions(a: &mut App, t: Tab, section: Option<&str>) {
    a.boards = Some(app::Boards::read(&a.files, None));
    // `--tab 'sessions runners'` (or `fleet`) prints Runners, `--tab 'fleet NAME'` that
    // runner's page, `--tab 'sessions shepherd'` Shepherd; else the sessions.
    if t == Tab::Sessions {
        a.sessions_once(section);
    }
    if t == Tab::Log && a.log_inner == "work" {
        a.read_work_now();
    }
    if t == Tab::Sessions && a.sessions_inner == "sessions" {
        let b = a.boards.as_ref().expect("just read");
        a.controls.read(&b.watch.state);
        a.read_sessions_now();
    }
    a.tab = t;
}

/// Reads the daily note, or the outbox under it, and makes Daily the page.
fn once_daily(a: &mut App, section: Option<&str>) {
    let sys = hub_core::session_actions::System;
    if section == Some("outbox") {
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        a.outbox = Some(hub_core::outbox::read(&sys, &today));
        a.daily_outbox = true;
    } else {
        a.focus = Some(hub_core::focus::read(&sys, "daily"));
    }
    a.tab = Tab::Daily;
}

/// Reads the reports and makes Reports the page, on the inner tab `section` names; Rundowns
/// reads the board files too, where the kept rundowns come from.
fn once_reports(a: &mut App, section: Option<&str>) {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    a.reports = Some(hub_core::reports::read(
        &hub_core::session_actions::System,
        &today,
    ));
    a.on.reports = section.map_or("today", |q| reportstab::inner_of(q, &today));
    if a.on.reports == "rundowns" {
        a.boards = Some(app::Boards::read(&a.files, None));
    }
    a.tab = Tab::Reports;
}

/// Reads what Home and the default pages show that the other tabs do not.
pub(crate) fn read_home_once(a: &mut App, tab: Option<Tab>) {
    if tab.is_none_or(Tab::home_reads) {
        a.proposals = Some(hub_core::proposals::read(
            &hub_core::session_actions::System,
        ));
        // The rail and the Queue card's bottleneck are the snapshot's.
        a.line.pipeline = Some(hub_core::pipeline::read());
        // NEEDS YOU and the Projects card read the sessions in the fleet state, which the live app
        // reads in a worker.
        a.boards = Some(app::Boards::read(&a.files, None));
    } else if tab == Some(Tab::Flow) {
        // Done's detail on the rail draws today's merges by hour from the day record.
        a.boards = Some(app::Boards::read(&a.files, None));
    }
    // Home's CHAIN strip, Flow's rail and the Overview's Flow card join the queue to the stage
    // registry and its holds.
    if tab.is_none_or(|t| t.home_reads() || t == Tab::Flow) {
        a.queue = Some(hub_core::queue::Queue::read(
            &hub_core::session_actions::System,
        ));
        a.line.stages = hub_core::stage_switch::Stages::read();
    }
}

/// The tabs that print alone, after Home's and Queue's sources are read. None for any other.
pub(crate) fn print_own_tab(a: &mut App, o: Once, out: &mut impl Write) -> Option<i32> {
    let Once { tab, section, w } = o;
    let owned = section.map(str::to_owned);
    let code = match (tab, section) {
        (Some(Tab::Flow), _) => {
            once_flow(a, owned);
            write_page(a, w, out);
            0
        }
        (Some(t @ (Tab::Projects | Tab::Tasks)), _) => {
            read_projects_once(a, t, owned);
            write_page(a, w, out);
            0
        }
        (Some(Tab::Costs), _) => {
            once_costs(a, owned);
            write_page(a, w, out);
            0
        }
        // `--tab 'infra runs'` prints the whole CI runs table.
        (Some(Tab::Infra), Some("runs")) => once_runs(a, w, out),
        // `--tab jobs` prints the whole jobs table.
        (Some(Tab::Infra), Some("jobs")) => once_jobs(a, w, out),
        (Some(Tab::Releases), _) => print_releases(a, owned, w, out),
        (Some(Tab::Settings), _) => settingstab::print(section, a.p, w, out),
        (Some(Tab::Schedules), _) => once_schedules(a, w, out),
        (Some(Tab::Scorecard), _) => once_scorecard(a, w, out),
        _ => return None,
    };
    Some(code)
}

/// Reads the Flow tab's sources and makes it the page.
fn once_flow(a: &mut App, section: Option<String>) {
    a.tab = Tab::Flow;
    a.line.pipeline = Some(hub_core::pipeline::read());
    a.line.merges = Some(hub_core::flow::merge_queue::Queues::read());
    // The rail's inbox and Board counts: the board feed's, as the live app reads it.
    a.tasks = Some(hub_core::tasks::feed(&hub_core::session_actions::System));
    // The Candidates fold, with its `as of`: fleet-dispatch's snapshot, the lease holder's file.
    a.candidates = Some(hub_core::queue::candidates(
        &hub_core::session_actions::System,
        &a.files.candidates,
    ));
    // `--tab 'flow candidates'` opens the fold, as the tab request does.
    a.open_query(section);
    // `--tab 'flow inbox'` opens the INBOX fold, so it prints the read, never `reading`.
    if a.qv.inbox_open {
        let r = hub_core::intake_review::read(&hub_core::session_actions::System);
        a.qv.read_inbox(r);
    }
    // `--tab 'flow gates'` and `'flow controls'` open the intake and dispatch panels, so they print
    // the read, never `reading`.
    if let Some(link) = a.qv.gates_open {
        let sys = hub_core::session_actions::System;
        a.qv.gates = Some(crate::flowgates::read(&sys, link, hub_core::jobs::now()));
    }
    // The FACTORY lines always show, so they print the read, never `reading`.
    a.qv.factory = Some(hub_core::factory::definitions());
    // Only the link is needed here: the page's `o graph` hint reads the Grafana base.
    a.infra = Some(hub_core::infra::Infra {
        grafana: hub_core::infra::grafana(),
        ..Default::default()
    });
}

/// Reads the Costs tab and makes it the page, `--tab 'costs by=runner&w=24h'` that view of it.
fn once_costs(a: &mut App, section: Option<String>) {
    let sys = hub_core::session_actions::System;
    let paths = hub_core::costs::Paths::from_env();
    a.costs = Some(hub_core::costs::read(
        &sys,
        &paths,
        chrono::Utc::now().timestamp(),
    ));
    a.tab = Tab::Costs;
    a.open_query(section);
}

/// Prints the scorecard page as the tab draws it; 1 when a source could not be read.
fn once_scorecard(a: &App, w: usize, out: &mut impl Write) -> i32 {
    let c = hub_core::scorecard::read();
    let (lines, _) = crate::pagedraw::Draw::plain(a.p, w).page(&hub_core::scorecard::page(&c));
    for l in &lines {
        let _ = writeln!(out, "{}", plain(l));
    }
    i32::from(!c.errors().is_empty())
}

/// Prints the CI runs status and table; 1 when a source could not be read.
fn once_runs(a: &App, w: usize, out: &mut impl Write) -> i32 {
    let now = hub_core::jobs::now();
    let (items, queue_error) = hub_core::actions::queue_items();
    let snapshot = hub_core::releases::snapshot(&hub_core::session_actions::System);
    let b = read_runs(a, &items, snapshot, now);
    let mut errors = b.errors.clone();
    errors.extend(queue_error.map(|e| hub_core::display::Shown::note(&e)));
    let page = a.ci.drawn("Runs", &b, a.p, w, false, now);
    for l in page.top.iter().chain(&page.list) {
        let _ = writeln!(out, "{}", plain(l));
    }
    i32::from(!errors.is_empty())
}

/// Prints the jobs page: its head, chips and table.
fn once_jobs(a: &App, w: usize, out: &mut impl Write) -> i32 {
    let js = hub_core::jobs::collect(&a.paths, &Default::default());
    let page = a.jv.drawn(&js, a.p, w, false);
    for l in page.top.iter().chain(&page.list) {
        let _ = writeln!(out, "{}", plain(l));
    }
    0
}

/// Prints the schedules status and table; 1 when a source could not be read.
fn once_schedules(a: &App, w: usize, out: &mut impl Write) -> i32 {
    let paths = hub_core::fleet::Paths::from_env();
    let s = hub_core::schedules::read(&paths, &hub_core::session_actions::System);
    let d = a.sv.drawn(&s, a.p, w, false);
    for l in d.top.iter().chain(&d.list) {
        let _ = writeln!(out, "{}", plain(l));
    }
    i32::from(!s.errors.is_empty())
}

/// Prints the Overview, Home, Alerts and Infra (or the one tab named) after reading their sources; 1 when one failed.
pub(crate) fn print_default_tabs(a: &mut App, o: Once, out: &mut impl Write) -> i32 {
    let Once { tab, section, w } = o;
    let mut failed = read_infra_once(a, tab);
    failed |= read_alerts_once(a, tab, section);
    failed |= read_infra_tab_once(a, tab, section);
    // The live app reads Deliverables off-thread (about 10s); a printed page has no next frame,
    // so it waits for them here.
    if matches!(tab, None | Some(Tab::Projects)) {
        a.deliverables = Some(hub_core::deliverables::read(
            &hub_core::session_actions::System,
        ));
    }
    // Home's NEEDS YOU joins the human-sheet rows, and the Overview's Needs you card counts them.
    if tab.is_none_or(Tab::home_reads) {
        a.tasks = Some(hub_core::tasks::feed(&hub_core::session_actions::System));
    }
    // The live app reads each card's tab off-thread; a printed page waits for them here.
    if tab.is_none_or(Tab::cards) {
        a.read_cards_now();
    }
    let tabs = match tab {
        Some(t) => vec![t],
        None => vec![Tab::Overview, Tab::Home, Tab::Alerts, Tab::Infra],
    };
    for (n, t) in tabs.into_iter().enumerate() {
        if n > 0 {
            let _ = writeln!(out);
        }
        a.tab = t;
        write_page(a, w, out);
    }
    i32::from(failed)
}

/// Reads the infra checks, the jobs, and for Infra the CI runs and pipelines; true when the checks failed.
fn read_infra_once(a: &mut App, tab: Option<Tab>) -> bool {
    let infra = hub_core::infra::gather();
    let failed = !infra.ok;
    a.infra = Some(infra);
    a.jobs = Some(hub_core::jobs::collect(&a.paths, &Default::default()));
    if matches!(tab, None | Some(Tab::Infra)) {
        let (items, _) = hub_core::actions::queue_items();
        let snapshot = hub_core::releases::snapshot(&hub_core::session_actions::System);
        a.builds = Some(read_runs(a, &items, snapshot, hub_core::jobs::now()));
        // Pipelines joins its sources to those runs; the live app sends them from read_builds.
        let s = hub_core::pipelines::sources(&hub_core::session_actions::System);
        a.handle(Msg::Pipes(Box::new(s)));
        // Providers is read beside the gather in the live app (read_infra); a provider's own
        // outage is on the page and never fails the run, which says whether our sources read.
        a.handle(Msg::Providers(Box::new(hub_core::kept::read::<
            hub_core::providers::Providers,
        >())));
    }
    failed
}

/// Reads the reds and Alerts join; true when Alerts, printed alone, could not read a source.
fn read_alerts_once(a: &mut App, tab: Option<Tab>, section: Option<&str>) -> bool {
    let mut failed = false;
    // The reds and the Alerts join are read off-thread in the live app; a printed page has no
    // next frame, so read them here or Alerts prints "reading".
    if matches!(tab, None | Some(Tab::Alerts)) {
        a.read_alerts_now();
        // Printed alone, any source Alerts could not read fails the run, as Prometheus does.
        failed |= tab.is_some() && a.alerts.as_ref().is_some_and(|x| !x.errors.is_empty());
        // `--tab 'alerts fixes'` prints that inner tab; with none named, every one prints.
        a.tab = Tab::Alerts;
        a.av.all = section.is_none();
        a.open_query(section.map(str::to_owned));
    }
    failed
}

/// Opens the Infra tab on `section` and reads its page; true when that page was not read whole.
fn read_infra_tab_once(a: &mut App, tab: Option<Tab>, section: Option<&str>) -> bool {
    let mut failed = false;
    if matches!(tab, None | Some(Tab::Infra)) {
        // `--tab 'infra machines'` prints that inner tab; with none named, every one prints.
        a.tab = Tab::Infra;
        a.infra_all = section.is_none();
        a.open_query(section.map(str::to_owned));
        // `--tab 'infra machines/<host>'`: the live app reads a page off-thread, so it is read here.
        if a.infra_page.is_some() {
            a.read_infra_page_now();
            failed |= !a.infra_page.as_ref().is_some_and(|p| p.read_whole());
        }
    }
    failed
}
