mod entered;
mod projects;
mod sessions;
mod tabs;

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
        let object = argv.first().is_some_and(|c| c == "release-state");
        Ok(if object { "{}" } else { "" }.to_string())
    }
}

fn no_sessions(_: &dyn Runner) -> Snapshot {
    Snapshot {
        agents: vec![],
        accounts: vec![],
    }
}

/// Stats with nothing in them, so no test reads the real shepherd ledger.
fn no_stats(_: &Path) -> Result<serde_json::Value, String> {
    Ok(serde_json::json!({}))
}

fn fixture_sessions(_: &dyn Runner) -> Snapshot {
    crate::controls::tests::fixture()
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

fn app(tab: Tab) -> App {
    let (tx, _rx) = std::sync::mpsc::channel();
    with_tx(tab, tx)
}

fn with_tx(tab: Tab, tx: Sender<Msg>) -> App {
    let mut a = App::new(tab, tx);
    a.p = Palette { no_color: true };
    a.runner = Arc::new(Fake::default());
    a.seams.gather = no_sessions;
    a.seams.stats = no_stats;
    // One instant for the whole test, so two renders match when a minute turns between them.
    a.seams.now = Some(jobs::now());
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
        today: None,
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

/// The cards for tasktab's fixture feed: bnb/demo and personal/garden.
fn loaded() -> projtab::Loaded {
    loaded_n(0)
}

/// `loaded()` plus `extra` more projects, so the Projects table is taller than a screen.
fn loaded_n(extra: usize) -> projtab::Loaded {
    let stat = |profile: &str, name: &str, done: u32, open: u32| hub_core::projects::Stats {
        profile: profile.into(),
        project: name.into(),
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
    projtab::Loaded {
        stats: Ok(stats),
        flows: Default::default(),
    }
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

fn at_line(s: &str, t: &str) -> usize {
    s.lines()
        .position(|l| l.contains(t))
        .unwrap_or_else(|| panic!("{t} missing:\n{s}"))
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
        title: hub_core::display::Shown::name(&format!("Do {id}")),
        why: hub_core::display::Shown::note("it costs"),
        verb: "queue".into(),
        command: "agent-queue add --project dotfiles -- x".into(),
        created: "2026-11-05T10:00:00Z".into(),
        ..Proposal::default()
    }
}

/// Sessions with its Runners inner tab shown, the fleet read marked as running so no test
/// reads this account's agentctl files.
fn runners_app() -> App {
    let mut a = app(Tab::Sessions);
    a.fleet_read.busy = true;
    a.sessions_inner = "runners";
    a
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

/// Infra on its Runs inner tab, with every run read.
fn ci_app() -> App {
    let mut a = infra_app();
    a.tab = Tab::Infra;
    a.infra_inner = "runs";
    a.files.builds.ledger = "/nonexistent/ci/runs.jsonl".into();
    a.builds = Some(release_fixture());
    a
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

/// The open Infra page's kind and name.
fn open(a: &App) -> Option<(Kind, &str)> {
    a.infra_page.as_ref().map(|p| (p.kind(), p.name()))
}

fn schedule(kind: &str, name: &str, page: &str) -> Schedule {
    let mut r = Schedule::default();
    (r.kind, r.id, r.page) = (kind.into(), name.into(), page.into());
    r
}
