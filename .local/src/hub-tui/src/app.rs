//! `hub`: the state, the keys and the drawing. Reads run in worker threads and come back as
//! messages; a read asked for while one is running is coalesced into one more after it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Duration;

use hub_core::action_table;
use hub_core::alerts::Alert;
use hub_core::boards::{self, DayRow, Watch};
use hub_core::builds::{self, Builds, Scope};
use hub_core::fleet::who::Who;
use hub_core::home::Need;
use hub_core::infra::Infra;
use hub_core::jobs::{self, Job, Jobs, LogRef, Opts, Paths};
use hub_core::links::{Kind, Link};
use hub_core::proposals::{self, Proposal};
use hub_core::queue::{Candidate, Candidates, Queue};
use hub_core::releases::{App as ReleaseApp, Changelog, Releases};
use hub_core::schedules::{Schedule, Schedules};
use hub_core::session_actions::{self as actions, Runner, Snapshot};
use hub_core::tasks::Feed;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

use crate::alertstab::{self, AlertsView};
use crate::builds as bv;
use crate::controls::{Ask, Controls};
use crate::datatable::{DataTable, Took};
use crate::flowline;
use crate::fmt::{clock, Palette};
use crate::infrapage::InfraPage;
use crate::jobs::{log_lines, JobsView, LogPane};
use crate::projtab::{self, ProjView};
use crate::proptab::ProposalsView;
use crate::queuetab::{self, QueueView};
use crate::releases::{self, ReleasesView};
use crate::schedules::{self, SchedulesView};
use crate::tasktab::{self, TaskView};
use crate::{board, fleet, fleettab, focustab, hometab, innertabs, logtab, outboxtab, reportstab};

/// How often Prometheus is read again, and the job sources with no file to watch (CI, k8s,
/// timers in the journal). A genuine UI cadence: Prometheus has no push, and its rules
/// evaluate every 30-60s anyway.
pub const PROM_REFRESH: Duration = Duration::from_secs(60);
/// One `fleet-bench reds` read takes about 6s (more under load) and a fix moves in minutes, so the tick re-reads
/// Red fixes only this often; entering Infra and `r` still read it at once.
pub const REDS_REFRESH: Duration = Duration::from_secs(300);
/// VictoriaMetrics has no push and a check runs every one to five minutes, so the tick re-reads
/// the open app's checks this often, the web page's cadence.
pub const APP_STATUS_REFRESH: Duration = Duration::from_secs(60);
/// One `fleet-bench epics` read takes about 6s and an epic moves in hours, so the tick re-reads
/// Deliverables only this often; entering Projects and `r` still read it at once.
pub const DELIVERABLES_REFRESH: Duration = Duration::from_secs(300);
/// A Schedules read shells out to systemd and Prometheus for seconds, and a schedule changes by
/// the hour: agent-web's cache keeps one this long too.
pub const SCHEDULES_REFRESH: Duration = Duration::from_secs(60);
/// The floor between two reads of the fleet watch a file event asked for (`Read::paced`). About
/// 35 Claude sessions write their status file every few seconds between them and the asks are
/// rewritten as often, while one watch read takes one to two seconds (signals' curl waits up to
/// 2s), so with no floor the reads ran back to back: half a core (2026-12-31). The first change
/// after a quiet spell still shows at once; `r` and a tab switch read at once too.
pub const WATCH_GAP: Duration = Duration::from_secs(15);
/// A setting changes by hand (agent-web or the `settings` CLI) and no file is watched, so the tick
/// re-reads the registry this often while the tab is shown; `r` reads it at once.
pub const SETTINGS_REFRESH: Duration = Duration::from_secs(60);
/// The scorecard's reads (fleet-bench's gauges, its bottleneck and queue reads) move by the
/// minute at most and no file is watched, so the tick re-reads them this often while the tab is
/// shown; entering it and `r` read at once. agent-web keeps its read as long.
pub const SCORECARD_REFRESH: Duration = Duration::from_secs(300);
/// The Costs sources are written nightly or per call and none is watched, so the tick re-reads
/// them this often while the tab is shown; entering it and `r` read at once.
pub const COSTS_REFRESH: Duration = Duration::from_secs(300);
/// The Trader card's Prometheus read: the paper league marks every few minutes and the broker read
/// runs hourly, so the tick re-reads it this often while a card page is shown, as agent-web keeps it.
pub const TRADER_REFRESH: Duration = Duration::from_secs(300);
/// Shepherd's pass card reads the shepherd's stats (its ledger, plus tmux and the registry about a
/// running pass) at most this often; the ledger's due list, a file, is read on every refresh.
/// agent-web keeps the same stats as long (`STATS_SECS`).
pub const SHEPHERD_STATS_REFRESH: Duration = Duration::from_secs(30);
/// A Coverage read probes every product's URLs and VictoriaMetrics, and a department's row moves
/// in days, so showing it again re-reads it only this often; `r` still reads it at once.
pub const COVERAGE_REFRESH: Duration = Duration::from_secs(300);
/// Under this many body lines the Projects rows keep the whole window and get no preview pane.
const PREVIEW_MIN_HEIGHT: u16 = 18;

/// Which of Infra's tables is opened whole over its summary: the jobs table or CI's runs table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Opened {
    Jobs,
    Runs,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Home,
    Daily,
    Reports,
    Flow,
    Projects,
    Tasks,
    Sessions,
    Alerts,
    Infra,
    Log,
    Schedules,
    Costs,
    Scorecard,
    Releases,
    Settings,
}

impl Tab {
    /// The Overview draws the headline cards, so it keeps every card's reads fresh.
    pub fn cards(self) -> bool {
        self == Tab::Overview
    }
    /// Home, and the Overview, whose Needs you card is Home's count: both keep Home's reads fresh.
    pub fn home_reads(self) -> bool {
        self == Tab::Home || self.cards()
    }
    /// hub-core's layout order, every page the TUI can show (`tabs_are_the_layout` checks).
    pub const ALL: [Tab; 16] = [
        Tab::Overview,
        Tab::Home,
        // The daily note; `o` shows the outbox under it (`hub --tab outbox` opens it there).
        Tab::Daily,
        Tab::Reports,
        Tab::Projects,
        // Every project's rows, off the bar: Tab from Projects reaches it.
        Tab::Tasks,
        Tab::Flow,
        Tab::Sessions,
        Tab::Log,
        Tab::Costs,
        // The scorecard, off the bar: Tab from Costs reaches it.
        Tab::Scorecard,
        Tab::Settings,
        Tab::Alerts,
        Tab::Infra,
        Tab::Releases,
        Tab::Schedules,
    ];
    /// The tabs on the bar, in `ALL`'s order; digit N opens `SHOWN[N - 1]` and 0 the tenth, past
    /// which a tab has no digit and Tab reaches it (`hub_core::layout::bar_digit`). Daily is left
    /// off: agent-web keeps it, and `hub --tab daily` still opens it. Tasks and
    /// Scorecard are left off too (`hub_core::layout::OFF_BAR`).
    pub const SHOWN: [Tab; 13] = [
        Tab::Overview,
        Tab::Home,
        Tab::Reports,
        Tab::Projects,
        Tab::Flow,
        Tab::Sessions,
        Tab::Log,
        Tab::Costs,
        Tab::Settings,
        Tab::Alerts,
        Tab::Infra,
        Tab::Releases,
        Tab::Schedules,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Tab::Overview => "Overview",
            Tab::Home => "Home",
            Tab::Daily => "Daily",
            Tab::Reports => "Reports",
            Tab::Flow => "Flow",
            Tab::Projects => "Projects",
            Tab::Tasks => "Tasks",
            Tab::Sessions => "Sessions",
            Tab::Alerts => "Alerts",
            Tab::Infra => "Infra",
            Tab::Log => "Log",
            Tab::Schedules => "Schedules",
            Tab::Costs => "Costs",
            Tab::Scorecard => "Scorecard",
            Tab::Releases => "Releases",
            Tab::Settings => "Settings",
        }
    }
    /// A tab by its title, or by a name hub-core's layout knows (an id or a retired name such as
    /// `overview`), so `hub --tab <old>` still lands.
    pub fn parse(s: &str) -> Option<Tab> {
        let by_title = |n: &str| {
            Tab::ALL
                .into_iter()
                .find(|t| t.title().eq_ignore_ascii_case(n))
        };
        by_title(s).or_else(|| by_title(hub_core::layout::resolve(s)?.title))
    }
    /// The next tab in layout order (`ALL`), or the one before when `back`, wrapping, so the
    /// tabs past the tenth digit and Tasks are reached too; Daily, which only agent-web lists, is stepped over.
    fn step(self, back: bool) -> Tab {
        let tabs: Vec<Tab> = Tab::ALL.into_iter().filter(|t| *t != Tab::Daily).collect();
        let at = tabs.iter().position(|t| *t == self).unwrap_or(0);
        tabs[(at + if back { tabs.len() - 1 } else { 1 }) % tabs.len()]
    }
    /// The tabs that draw the board's rows: Projects (a project's) and Tasks (every project's).
    pub fn rows(self) -> bool {
        matches!(self, Tab::Projects | Tab::Tasks)
    }
    /// The digit that opens this tab, as the tab bar shows it; a tab off the bar, or past the
    /// tenth, has none.
    fn digit(self) -> char {
        Tab::SHOWN
            .iter()
            .position(|t| *t == self)
            .filter(|i| *i < 10)
            .and_then(|i| char::from_digit((i as u32 + 1) % 10, 10))
            .unwrap_or(' ')
    }
    /// The tab a digit opens, along the number row: 1 for the first, 0 for the tenth.
    fn by_digit(c: char) -> Option<Tab> {
        Tab::SHOWN.get((c.to_digit(10)? as usize + 9) % 10).copied()
    }
    /// The Grafana dashboard that keeps this page's trends; the file-fed pages have none.
    fn dashboard(self) -> Option<&'static str> {
        match self {
            Tab::Home => Some("kb-command-center"),
            Tab::Infra => Some("kb-ci-runners"),
            Tab::Overview | Tab::Flow | Tab::Costs => Some(hub_core::costs::DASHBOARD),
            Tab::Daily
            | Tab::Reports
            | Tab::Projects
            | Tab::Tasks
            | Tab::Sessions
            | Tab::Alerts
            | Tab::Log
            | Tab::Schedules
            | Tab::Scorecard
            | Tab::Releases
            | Tab::Settings => None,
        }
    }
}

/// Log's sections after Work, the day and its history, their keys and headings, in the page's
/// order (hub_core::layout's Log sections; `log_folds_are_the_layout` checks). A key opens the
/// inner tab holding its section.
const FOLDS: [(&str, char, &str); 2] = [("actions", 'a', "ACTIONS"), ("changes", 'c', "CHANGES")];

/// A Log table's keys. Esc or Backspace with nothing to clear gives the keys back to Log; a key
/// that is not the table's is Log's, so `n` still jumps and `a` still folds.
fn log_table_key<R: hub_core::table::Row>(t: &mut DataTable, has: &mut bool, k: KeyEvent) -> bool {
    if t.is_default() && matches!(k.code, KeyCode::Esc | KeyCode::Backspace) {
        *has = false;
        return true;
    }
    if t.typing.is_none() && k.code == KeyCode::Esc {
        t.clear();
        return true;
    }
    t.key::<R>(k.code) != Took::No
}

/// How many job rows Infra's Jobs section shows; Enter opens the whole table.
const JOBS_SHOWN: usize = 8;
/// How many rows Log's Work lists once it has the keys and scrolls; unfocused it lists
/// `layout::FOLD_ROWS`. The TUI's own number: agent-web's page size is `layout::page_rows("work")`.
const WORK_FOCUSED_ROWS: usize = 200;
/// Lines an opened run's log keeps under its detail, however many jobs the detail lists.
const BUILD_LOG_MIN: usize = 6;

/// The tabs that read the CI runs ledger: Infra's Runs, and Releases for its Release runs count.
fn reads_runs(t: Tab) -> bool {
    matches!(t, Tab::Releases | Tab::Infra)
}
/// The footer while a table's query is being typed.
pub(crate) const QUERY_HINT: &str =
    "type a query (word, key:value, -key:value), Enter applies, Esc cancels";

/// The files the Sessions and Log tabs are read from.
#[derive(Clone)]
pub struct BoardFiles {
    pub state: PathBuf,
    /// agent-ask's store: Home's asks are read live, so an ask filed or answered re-reads them.
    pub asks: PathBuf,
    /// agent-propose's store: a proposal filed or decided re-reads Home's section.
    pub proposals: PathBuf,
    /// Claude's session files: a dialog opening or answered changes NEEDS YOU at once.
    pub sessions: PathBuf,
    pub shepherd: PathBuf,
    pub daylog: PathBuf,
    /// The nightly token snapshots behind Costs' Where the tokens go.
    pub tokens: PathBuf,
    /// `release-state`'s directory: its snapshot is replaced by a rename when a refresh finishes.
    pub releases: PathBuf,
    /// schedules-sync's run ledger behind Infra's CI runs and Releases' Release runs count.
    pub builds: builds::Paths,
    /// The Flow tab's Candidates: this machine's path to the snapshot each real `fleet-dispatch run`
    /// writes on the lease holder, read there (`hub_core::dispatch_snapshot::read`).
    pub candidates: PathBuf,
    /// Sentinel's state directory: a watch tripping or clearing rewrites its `.state` file.
    pub watches: PathBuf,
}

impl BoardFiles {
    pub fn from_env() -> BoardFiles {
        BoardFiles {
            state: boards::fleet_state(),
            asks: boards::asks_dir(),
            proposals: boards::proposals_dir(),
            sessions: agent_core::session::sessions_dir(),
            shepherd: boards::shepherd_dir(),
            daylog: boards::daylog_dir(),
            tokens: boards::token_usage_dir(),
            releases: boards::releases_dir(),
            builds: builds::Paths::from_env(),
            candidates: boards::candidates_file(),
            watches: hub_core::alerts::watch_dirs().1,
        }
    }
    fn watch_log(&self) -> PathBuf {
        self.shepherd.join("watch.log")
    }
    /// The shepherd's ledger behind Sessions' Shepherd: what is due (`.due`) and the pass lease.
    pub fn is_due_file(&self, p: &Path) -> bool {
        p.parent() == Some(self.shepherd.as_path())
            && p.file_name().is_some_and(|n| n == ".due" || n == ".lease")
    }
    /// The shepherd's kept rundowns (`fleet-shepherd log --rundown`), one `.md` file each.
    pub fn rundowns(&self) -> PathBuf {
        self.shepherd.join("rundowns")
    }
    pub fn is_session_file(&self, p: &Path) -> bool {
        p.parent() == Some(self.sessions.as_path()) && p.extension().is_some_and(|e| e == "json")
    }

    pub fn is_proposal_file(&self, p: &Path) -> bool {
        hub_core::boards::is_proposal_file(&self.proposals, p)
    }

    pub fn is_token_file(&self, p: &Path) -> bool {
        p.parent() == Some(self.tokens.as_path()) && p.extension().is_some_and(|e| e == "json")
    }

    pub fn is_build_file(&self, p: &Path) -> bool {
        self.builds.is_ledger_file(p)
    }

    pub fn is_watch_file(&self, p: &Path) -> bool {
        p.parent() == Some(self.watches.as_path()) && p.extension().is_some_and(|e| e == "state")
    }

    pub fn is_release_file(&self, p: &Path) -> bool {
        hub_core::boards::is_release_snapshot(&self.releases, p)
    }

    /// Whether a changed path is one the fleet watch reads: the fleet state, watch.log or an ask.
    /// Only the watch is read again for it (`Msg::FleetFiles`), never the day records.
    pub fn is_fleet_file(&self, p: &Path) -> bool {
        p == self.state
            || p == self.watch_log()
            || p.starts_with(&self.asks) && p.extension().is_some_and(|e| e == "md")
    }

    /// Whether a changed path is one the board tabs read besides the watch: a kept rundown or a
    /// day record (the shepherd dir holds other files).
    pub fn is_board_file(&self, p: &Path) -> bool {
        p.parent() == Some(self.rundowns().as_path()) && p.extension().is_some_and(|e| e == "md")
            || p.parent() == Some(self.daylog.as_path())
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_suffix(".json"))
                    .is_some_and(boards::is_day)
    }
}

/// One read of the board files.
pub struct Boards {
    pub watch: Watch,
    pub days: Vec<String>,
    pub rec: Option<serde_json::Value>,
    pub hist: Vec<DayRow>,
    /// The shepherd's kept rundowns, newest first, at most `FOLD_ROWS`, and how many there are.
    pub rundowns: Vec<boards::Rundown>,
    pub rundowns_total: usize,
    /// Today's merges per project per hour, for done's detail on the Flow rail: read from
    /// today's record whatever day Log shows, None while day-log has written none today.
    pub today: Option<hub_core::boards::HourGrid>,
}

impl Boards {
    pub fn read(f: &BoardFiles, day: Option<&str>) -> Boards {
        let rec = boards::record(&f.daylog, day);
        let today = chrono::Local::now().date_naive().to_string();
        let today_rec = match day {
            Some(d) if d != today => boards::record(&f.daylog, Some(&today)),
            _ => None,
        };
        let today = today_rec
            .as_ref()
            .or(rec.as_ref())
            .filter(|r| r["date"].as_str() == Some(today.as_str()))
            .map(|r| hub_core::boards::merges_by_hour(r, &chrono::Local));
        Boards {
            watch: boards::watch(&f.state, &f.watch_log(), &actions::System),
            days: boards::days(&f.daylog),
            rec,
            today,
            hist: boards::history(&f.daylog, boards::HISTORY_MAX_DAYS),
            rundowns: boards::rundowns(&f.rundowns(), hub_core::layout::FOLD_ROWS),
            rundowns_total: boards::rundown_files(&f.rundowns()).len(),
        }
    }
}

/// The pass card: the shepherd's numbers worded, or why there are none.
pub type PassCard = Result<hub_core::shepherd::Card, String>;

/// One shepherd read: the ledger and the pass card.
pub type ShepherdRead = (boards::Due, Option<PassCard>);

pub enum Msg {
    Input(Event),
    Tick,
    /// agent-propose wrote a record.
    ProposalFiles,
    /// A Claude session's status changed; only Home's NEEDS YOU reads it live, by a watch read.
    SessionFiles,
    /// The fleet state, watch.log or an ask changed: the watch is read again, not the day records.
    FleetFiles,
    /// A watch read alone (`App::read_watch`), for the boards already read.
    Watch(Box<Watch>),
    /// The watch's floor (`WATCH_GAP`) ended with a read asked for inside it.
    WatchDue,
    Proposals(Box<Result<Vec<Proposal>, String>>),
    /// Home's Since last night (hub_core::briefing::night).
    Night(Box<hub_core::briefing::Night>),
    /// What Queue a fix answered for the area it names.
    FixQueued(String, Result<String, String>),
    /// What an accept or a reject answered.
    ProposalActed(Result<String, String>),
    /// A job source's file changed (a run started or ended).
    Files,
    /// agentctl made a job dir: watch it (main.rs), then read as for `Files`.
    JobDir(PathBuf),
    /// The nightly token run wrote a snapshot (`~/.agent/token-usage`): Costs' token folds.
    TokenFiles,
    /// A kept rundown or a day record changed.
    BoardFiles,
    /// `hub tab <name> [words]` asked for a page (tabreq.rs); the words name a project to open.
    Tab(Tab, Option<String>),
    Boards(Box<Boards>),
    Infra(Box<Infra>),
    /// provider-status's answer (`hub_core::providers`), read beside each Infra read.
    Providers(Box<hub_core::providers::Providers>),
    /// Sessions' Lanes table (`hub_core::agent_lanes`), read while it is shown.
    Lanes(Box<hub_core::agent_lanes::Lanes>),
    /// The Scorecard tab's reads (`hub_core::scorecard`), read while it is shown.
    Scorecard(Box<hub_core::scorecard::Scorecard>),
    Jobs(Box<Jobs>),
    Schedules(Box<Schedules>),
    Releases(Box<Releases>),
    /// `release-state` wrote a new snapshot.
    ReleaseFile,
    /// One project's changelog for the ask numbered first, or why it could not be read.
    Changelog(Result<Changelog, String>),
    /// The opened project's Changelog tab: the read asked for (`App::read_proj_changelog`).
    ProjChangelog(String, Result<Changelog, String>),
    /// One app's checks (`hub_core::app_status`), for the project named.
    AppStatus(String, Box<Result<hub_core::app_status::AppStatus, String>>),
    /// A release or version page read (`ReleasesView::answer`).
    Page(releases::PageRead),
    Builds(Box<Builds>),
    /// The Pipelines view's sources, read with the runs on Infra.
    Pipes(Box<hub_core::pipelines::Sources>),
    /// schedules-sync appended to the run ledger.
    BuildFile,
    /// The Sessions table's ended rows, then its header.
    SessionFeed(Box<hub_core::session_table::Feed>),
    Capacity(Box<hub_core::capacity::Capacity>),
    /// One session's page (hub_core::session_page), for the row it was read for.
    SessionPage(Box<(String, Option<hub_core::session_page::SessionPage>)>),
    /// The history of the queue item whose detail is open, by slug.
    ItemHistory(Box<(String, Result<hub_core::item_history::History, String>)>),
    /// `fleet-bench reds`, split for Alerts' Fixes section and its owners, or why it failed.
    Reds(Result<hub_core::reds::Reds, String>),
    /// The Alerts tab's join (hub_core::alerts) over the held Infra and reds.
    Alerts(Box<hub_core::alerts::Alerts>),
    /// A Sentinel watch's state file changed (a trip, a clear, an error).
    WatchFiles,
    /// The Projects tab's Ladder (hub_core::stages::read).
    Ladder(Box<hub_core::stages::Ladder>),
    /// Projects > Coverage and the department tabs (hub_core::departments::read).
    Coverage(Box<hub_core::departments::Coverage>),
    /// The nightly stage pass wrote a new stages.json.
    StagesFile,
    /// `fleet-bench epics --json` for the Projects tab's Deliverables section, or why it failed.
    Deliverables(Result<hub_core::deliverables::Deliverables, String>),
    /// An opened project's sprint page (hub_core::sprint_page::read): its version, then the page
    /// or why it failed.
    SprintPage(String, Box<Result<hub_core::sprint_page::Page, String>>),
    /// An opened project's By area across sprints (hub_core::sprint_page::read_across): the
    /// `<profile>/<project>` it was asked for, then the table.
    SprintAcross(String, Box<hub_core::sprint_page::Across>),
    /// The Costs tab's one read of every source it cuts (hub_core::costs::read).
    Costs(Box<hub_core::costs::Costs>),
    /// The Trader card's read of the paper accounts since midnight (hub_core::money::trader_today).
    Trader(Vec<hub_core::money::Source>),
    /// The Settings tab's read: the registry and the live switches (settingstab::read).
    Settings(Box<crate::settingstab::Read>),
    Fleet(Box<hub_core::fleet::Fleet>),
    /// The shepherd's ledger, for Sessions' Shepherd.
    Shepherd(Box<ShepherdRead>),
    /// The shepherd wrote its ledger (`.due`, `.lease`).
    ShepherdFiles,
    /// One runner's page (hub_core::fleet::runner), for the name it was read for.
    Runner(Box<(String, Result<hub_core::fleet::runner::Runner, String>)>),
    /// An Infra page's read (`infrapage`), for the page it was read for.
    InfraPage(Box<InfraPage>),
    /// The pipeline summary from `agent_chain_*` (hub_core::pipeline); Ok(None) when absent.
    Pipeline(Result<Option<hub_core::pipeline::Pipeline>, String>),
    /// The stage registry joined to the holds, read beside the pipeline for the flow strip's arrows.
    Stages(Box<hub_core::stage_switch::Stages>),
    /// The merge queue, read with the stages.
    Merges(hub_core::flow::merge_queue::Queues),
    /// The machinery's actions over the last `logtab::ACTIONS_HOURS`, for Log's Actions section.
    Actions(Box<hub_core::actions::Gathered>),
    /// Log's Work table, every project's done and not done.
    Work(Box<hub_core::worklog::Gathered>),
    /// A day's note through `notes show --json` (hub_core::focus), or why it failed.
    Focus(Box<Result<hub_core::focus::View, String>>),
    /// The outbox and today's intake steps (hub_core::outbox), or why the read failed.
    Outbox(Box<Result<hub_core::outbox::View, String>>),
    /// Every report agents filed (hub_core::reports), or why `notes report list` failed.
    Reports(Box<Result<hub_core::reports::View, String>>),
    Log(u64, Result<String, String>),
    /// The opened run's detail, for the open numbered first (`hub_core::builds::detail`).
    BuildDetail(u64, Box<Result<hub_core::run_detail::RunDetail, String>>),
    /// The live and parked agent sessions, for the Sessions tab's controls.
    Sessions(Box<Snapshot>),
    /// A session action ended: its output, or why it failed.
    Acted(Result<String, String>),
    /// An item file under the queue dir was written, moved or removed.
    QueueFiles,
    /// The held queue memo's kept list lapses now, so a write it has not seen shows (`queue_files`).
    QueueDue,
    Queue(Box<Queue>),
    /// A Flow write (a bump, a promote, a menu's run) ended: its output, or why it failed.
    QueueActed(Result<String, String>),
    /// The Flow tab's inbox read (`hub_core::intake_review`).
    Inbox(Box<hub_core::intake_review::Review>),
    /// A Flow link panel's read (`flowgates::read`) and the link it was read for.
    Gates(&'static str, Box<crate::flowgates::Gates>),
    /// fleet-dispatch's Candidates snapshot (hub_core::queue::candidates), or why it failed.
    Candidates(Result<Candidates, String>),
    /// `notes board --json`, or why it failed.
    Tasks(Box<Result<Feed, String>>),
    /// A board write ended: notes' output, or why it failed.
    TasksActed(Result<String, String>),
    /// `notes projects --stats --json` and the project map, for the Projects tab's cards.
    Projects(Box<projtab::Loaded>),
    /// The opened card's page (hub_core::page).
    ProjPage(Box<hub_core::page::Page>),
}

/// Log's own view state.
#[derive(Default)]
pub(crate) struct LogView {
    /// The day list (`h`) is open in place of the day.
    pub days: bool,
    /// The day list's picked row, newest first.
    pub day_sel: usize,
    /// The Work table has the keys.
    work: bool,
    /// The Actions table has the keys: its own letters are not Log's.
    actions: bool,
    /// Changes lists sync- and tree-only changes too (`s`).
    noisy: bool,
}

/// One background read: never two at once, and a request during one runs once after it.
#[derive(Default)]
pub(crate) struct Read {
    busy: bool,
    again: bool,
    /// A deferred read is on its way (`queue_files`, `paced`), so another request arms none.
    armed: bool,
    /// When the last paced read was let through (`paced`).
    last: Option<std::time::Instant>,
}

impl Read {
    /// True when the caller should start a read now.
    pub(crate) fn want(&mut self) -> bool {
        if self.busy {
            self.again = true;
            false
        } else {
            self.busy = true;
            true
        }
    }
    /// A read finished; true when another was asked for meanwhile.
    pub(crate) fn done(&mut self) -> bool {
        self.busy = false;
        std::mem::take(&mut self.again)
    }
    /// A read file events ask for, at most one per `gap`: true when the caller may start it now
    /// (`want` still says whether one runs). Inside the gap it arms one `wake` for the gap's end,
    /// and every request until then rides on it; the woken read clears `armed` and asks again.
    pub(crate) fn paced(&mut self, gap: Duration, tx: &Sender<Msg>, wake: Msg) -> bool {
        if self.armed {
            return false;
        }
        let left = self
            .last
            .map_or(Duration::ZERO, |t| gap.saturating_sub(t.elapsed()));
        if left.is_zero() {
            self.last = Some(std::time::Instant::now());
            return true;
        }
        self.armed = true;
        let tx = tx.clone();
        // A deadline, not a poll: nothing signals the gap ending, so one timer per burst.
        std::thread::spawn(move || {
            std::thread::sleep(left);
            let _ = tx.send(wake);
        });
        false
    }
}

/// The polled reads: the Settings tab's (`SETTINGS_REFRESH`);
/// Infra's Providers, read beside each Infra read; Sessions' Lanes, read while it is shown;
/// the Trader card's (`TRADER_REFRESH`).
#[derive(Default)]
pub struct Polls {
    pub settings: Polled<crate::settingstab::Read>,
    pub providers: Polled<hub_core::providers::Providers>,
    pub lanes: Polled<hub_core::agent_lanes::Lanes>,
    /// Sessions' Lanes table: `/` query, `f` state, `s`/`S` sort, `x` clear; no row is picked.
    pub lanes_table: DataTable,
    pub trader: Polled<Vec<hub_core::money::Source>>,
    pub scorecard: Polled<hub_core::scorecard::Scorecard>,
}

/// A read no file feeds (a tab's, Shepherd's pass card): the last result, the read in flight and
/// when it finished, for the tick's refresh (`Polled::due`).
pub struct Polled<T> {
    pub data: Option<T>,
    read: Read,
    at: Option<std::time::Instant>,
}

impl<T> Default for Polled<T> {
    fn default() -> Self {
        Self {
            data: None,
            read: Read::default(),
            at: None,
        }
    }
}

impl<T> Polled<T> {
    /// True when no read is in flight and the last one is `every` old or there is none.
    fn due(&self, every: Duration) -> bool {
        !self.read.busy && self.at.is_none_or(|t| t.elapsed() >= every)
    }
    /// Keep a finished read and when it finished.
    fn got(&mut self, v: T) -> &T {
        self.at = Some(std::time::Instant::now());
        self.data.insert(v)
    }
}

/// The pipeline line's sources: fleet-bench's snapshot (None until the first read) and the stage
/// registry with its holds (empty until then), read together by `read_pipeline`.
#[derive(Default)]
pub struct LineRead {
    pub pipeline: Option<Result<Option<hub_core::pipeline::Pipeline>, String>>,
    pub stages: hub_core::stage_switch::Stages,
    /// GitHub's merge queue as the PR store has it; None until the first read.
    pub merges: Option<hub_core::flow::merge_queue::Queues>,
}

pub struct App {
    pub tab: Tab,
    pub p: Palette,
    /// The views over Infra's machines, pools and CI tables (`infratables`).
    pub itab: crate::infratables::InfraTables,
    pub paths: Paths,
    pub infra: Option<Infra>,
    pub jobs: Option<Jobs>,
    pub jv: JobsView,
    /// The view over Home's Needs you table.
    pub hv: hometab::HomeView,
    pub sv: SchedulesView,
    pub schedules: Option<Schedules>,
    pub rv: ReleasesView,
    pub releases: Option<Releases>,
    /// Every CI run: Infra's CI runs table (`ci`); Releases counts the ones tied to a release.
    pub builds: Option<Builds>,
    pub ci: bv::BuildsView,
    /// Infra's Pipelines table and its opened row (`pipetab`).
    pub plv: crate::pipetab::PipelinesView,
    /// What the Pipelines view is built from (state.json, the night runners and their starts),
    /// read with the runs on Infra; `pipes` is it over the runs read, rebuilt when either lands.
    pipe_src: Option<hub_core::pipelines::Sources>,
    pub pipes: Option<hub_core::pipelines::Pipelines>,
    /// A run's record asked for (`hub tab 'infra runs/<repo>/<run>'`) before a ledger read has it:
    /// it opens when one does, unless the page moved first.
    run_want: Option<String>,
    /// A session asked for (`hub tab 'sessions <id>'`) before the sessions
    /// feed has it: it opens when the feed does, unless the page moved first.
    session_want: Option<String>,
    pub files: BoardFiles,
    pub boards: Option<Boards>,
    /// `fleet-bench reds`, the Alerts tab's Fixes and owners; None until the first read.
    pub reds: Option<Result<hub_core::reds::Reds, String>>,
    /// The Alerts tab's join; None until Prometheus and the reds have both answered.
    pub alerts: Option<hub_core::alerts::Alerts>,
    /// The Alerts tab's table view, opened row and Watches fold.
    pub av: AlertsView,
    alerts_read: Read,
    /// The Projects tab's Ladder; None until the first read.
    pub ladder: Option<hub_core::stages::Ladder>,
    /// Coverage and every product's department tabs; None until the first read.
    pub coverage: Option<hub_core::departments::Coverage>,
    /// The Projects tab's Deliverables section; None until the first read.
    pub deliverables: Option<Result<hub_core::deliverables::Deliverables, String>>,
    /// The Costs tab's read, None until the first; `--once` and `hub cards` hold only the card's sources here
    /// (`costs::read_card`), which no tab renders.
    pub costs: Option<hub_core::costs::Costs>,
    /// The Costs tab's cut, window, query and sort.
    pub cv: crate::coststab::CostsView,
    /// The reads no file feeds: Settings, Providers and the Trader card.
    pub polls: Polls,
    pub fleet: Option<hub_core::fleet::Fleet>,
    /// The Flow tab's pipeline line's sources.
    pub line: LineRead,
    /// Sessions' Runners table: `/` query, `f` state, `s`/`S` sort, `x` clear (datatable), and
    /// the row j/k pick and Enter opens, an index into `fleettab::shown`.
    pub fleet_table: DataTable,
    /// A key moved the Runners selection: the next draw scrolls its row into view.
    fleet_follow: bool,
    /// The Sessions inner tab shown (`hub_core::layout`'s Sessions groups): Sessions, Runners,
    /// Shepherd or Lanes; only the shown one is read.
    pub sessions_inner: &'static str,
    /// Shepherd's read of `fleet-shepherd`'s ledger; None until the first.
    pub shepherd: Option<boards::Due>,
    /// The pass card beside it: the shepherd's stats worded by `hub_core::shepherd::Card`, or why
    /// there is none, and the read of both (`shepherd.rs`). No data until the first read.
    pub shepherd_pass: Polled<PassCard>,
    /// The runner whose page is open (Enter on a Runners row, or `hub tab 'fleet <runner>'`);
    /// None is the Runners table.
    pub fleet_page: Option<String>,
    /// That page's read; None until it comes back.
    pub fleet_runner: Option<Result<hub_core::fleet::runner::Runner, String>>,
    /// The page open in place of Infra's tables, a machine's or a pool's, with its read (Enter
    /// on its row, a link to it, or `hub tab 'infra machines/<host>'`); None is the tab.
    pub infra_page: Option<InfraPage>,
    /// The Daily tab's note; None until the first read.
    pub focus: Option<Result<hub_core::focus::View, String>>,
    /// The Daily tab shows the outbox (`o`) in place of the note.
    pub daily_outbox: bool,
    /// The outbox under the Daily tab; None until the first read.
    pub outbox: Option<Result<hub_core::outbox::View, String>>,
    /// What Enter on the outbox did: the editor opened, or why it did not.
    pub outbox_said: Option<Result<String, String>>,
    /// The Reports tab's view; None until the first read.
    pub reports: Option<Result<hub_core::reports::View, String>>,
    /// The inner tab shown on Reports and on Settings.
    pub on: InnerOn,
    /// The day the Daily tab shows (`YYYY-MM-DD`); None is today.
    pub focus_day: Option<String>,
    /// agent-queue's items and week, for the Flow tab and Home's running list and numbers.
    pub queue: Option<Queue>,
    pub qv: QueueView,
    /// The ranked board rows for the Flow tab's Candidates fold.
    pub candidates: Option<Result<Candidates, String>>,
    /// agent-queue's store, watched so the Flow tab follows it; it is never read here.
    pub queue_dir: PathBuf,
    /// Every project's open rows, for the Projects tab; None until the first read.
    pub tasks: Option<Result<Feed, String>>,
    pub proposals: Option<Result<Vec<Proposal>, String>>,
    pub night: Option<hub_core::briefing::Night>,
    night_read: Read,
    night_at: Option<std::time::Instant>,
    /// Queue a fix per area name: None while it runs, then what agent-queue answered.
    pub fixes: hub_core::home_view::Fixes,
    pub prv: ProposalsView,
    pub tv: TaskView,
    /// The Projects tab's card inputs; None until the first read.
    pub projects: Option<projtab::Loaded>,
    pub pv: ProjView,
    /// The opened card's page, read on open and on r, never for the list (dashboards rule 10).
    pub proj_page: Option<hub_core::page::Page>,
    /// The project the last page read was started for.
    proj_page_for: Option<String>,
    /// The Sessions tab's session list, selection and confirm.
    pub controls: Controls,
    /// Runs a session action's commands; tests swap in a fake.
    pub runner: Arc<dyn Runner + Send + Sync>,
    /// The reads tests swap for fixtures.
    pub seams: Seams,
    /// The day Log shows; None follows the newest record.
    pub day: Option<String>,
    /// Log's inner tab shown (`hub_core::layout`'s Log groups): only its sections are drawn and read.
    pub log_inner: &'static str,
    /// Log's Work table; None until Log is first read.
    pub work: Option<hub_core::worklog::Gathered>,
    /// The view of Log's Work table.
    pub work_table: DataTable,
    /// Which of `logtab::WORK_WINDOWS` the Work table keeps, when no past day is open.
    work_window: usize,
    /// Log's Actions section; None until it is first opened.
    pub actions: Option<hub_core::actions::Gathered>,
    /// The view of Log's Actions table.
    pub actions_table: DataTable,
    /// Which Log table has the keys, and Changes' switch.
    log: LogView,
    /// Where the page's sections start, from the last draw (n/N jump between them on Log and
    /// Infra), with the `hub_core::layout` section names.
    sections: Vec<(&'static str, usize)>,
    /// A section to scroll to once the page draws (`hub --tab ci`, `hub --tab actions`).
    seek: Option<&'static str>,
    /// Infra's table opened whole over the summary: the Jobs section's or CI's Runs.
    pub infra_open: Option<Opened>,
    /// Infra's inner tab shown (a `hub_core::layout::Inner` id of Infra).
    pub infra_inner: &'static str,
    /// Infra shows every inner tab's sections under the strip: the printed page (`hub --once`),
    /// which has no keys to switch with.
    pub infra_all: bool,
    /// Lines scrolled down on every page but Jobs.
    pub scroll: usize,
    pub quit: bool,
    /// `hub --popup`: a floating window, so Esc with nothing left to close quits.
    pub popup: bool,
    tx: Sender<Msg>,
    infra_read: Read,
    jobs_read: Read,
    feed_read: Read,
    boards_read: Read,
    /// The fleet watch read alone, for a session, state or ask change (`read_watch`).
    watch_read: Read,
    /// A board file changed while no page shown draws it (`boards_shown`): read it when one shows.
    boards_stale: bool,
    reds_read: Read,
    deliverables_read: Read,
    ladder_read: Read,
    /// The Ladder showed at the last check, so coming into view again reads it afresh.
    ladder_seen: bool,
    coverage_read: Read,
    /// When the last Coverage read finished, for `COVERAGE_REFRESH`.
    coverage_at: Option<std::time::Instant>,
    schedules_read: Read,
    releases_read: Read,
    builds_read: Read,
    /// When the last reds read finished, for `REDS_REFRESH`.
    reds_at: Option<std::time::Instant>,
    /// When the last Deliverables read finished, for `DELIVERABLES_REFRESH`.
    deliverables_at: Option<std::time::Instant>,
    /// When the last Schedules read finished, for `SCHEDULES_REFRESH`.
    schedules_at: Option<std::time::Instant>,
    costs_read: Read,
    costs_at: Option<std::time::Instant>,
    actions_read: Read,
    work_read: Read,
    fleet_read: Read,
    fleet_runner_read: Read,
    infra_page_read: Read,
    pipeline_read: Read,
    focus_read: Read,
    outbox_read: Read,
    reports_read: Read,
    sessions_read: Read,
    queue_read: Read,
    candidates_read: Read,
    tasks_read: Read,
    proposals_read: Read,
    projects_read: Read,
    proj_page_read: Read,
    log_gen: u64,
    /// The body's last height, for paging.
    page: usize,
    /// Why a file watch could not be set (inotify full), shown in the tab bar.
    pub watch_failed: Option<String>,
    /// Why `hub tab` cannot reach this hub (its socket would not bind), shown in the tab bar.
    pub tab_failed: Option<String>,
}

/// The Sessions tab's open detail, as a section `seek` goes to.
const DETAIL: &str = "detail";

mod changelog;
mod read;

mod acts;

mod handle;

mod keys;

mod draw;
mod entered;
mod queuedue;
mod shepherd;
mod trader;

/// The inner tab shown on the tabs whose Left and Right only step it (`App::inner_key`), and the
/// view on the Settings tables it shows.
#[derive(Debug)]
pub struct InnerOn {
    /// Reports: Today or Archive.
    pub reports: &'static str,
    /// Settings: Fleet or Switches.
    pub settings: &'static str,
    /// Settings' Fleet table view (`settingstab::Tables`).
    pub tables: crate::settingstab::Tables,
}

impl Default for InnerOn {
    fn default() -> Self {
        InnerOn {
            reports: "today",
            settings: "fleet",
            tables: crate::settingstab::Tables::default(),
        }
    }
}

/// The reads a test swaps for a fixture, so none runs the real tools or reads the real ledger.
#[derive(Clone, Copy)]
pub struct Seams {
    /// Reads the sessions an action may target.
    pub gather: fn(&dyn Runner) -> Snapshot,
    /// Reads the shepherd's stats from its ledger, in process.
    pub stats: fn(&Path) -> Result<serde_json::Value, String>,
    /// The one instant every draw and handler reads, when pinned; `None` reads the wall clock.
    /// A test pins it so two renders of one screen match across a turning minute.
    pub now: Option<i64>,
}

impl Default for Seams {
    fn default() -> Self {
        Seams {
            gather: actions::gather,
            stats: hub_core::shepherd::read,
            now: None,
        }
    }
}

impl App {
    /// Epoch seconds now: the pinned instant (`Seams::now`) or the wall clock.
    pub fn now(&self) -> i64 {
        self.seams.now.unwrap_or_else(jobs::now)
    }

    /// The Flow tab's rail over the queue `q` at `now`; the inbox and Board counts are the board
    /// feed's (`tasks`, `-` until it is read).
    pub fn rail(&self, q: &hub_core::queue::Queue, now: i64) -> hub_core::flow::Rail {
        let l = &self.line;
        let feed = self.tasks.as_ref().and_then(|r| r.as_ref().ok());
        let board = hub_core::flow::Board::of(feed);
        let rail = hub_core::flow::Rail::build(Some(q), l.pipeline.as_ref(), board, &l.stages, now);
        match &l.merges {
            Some(m) => rail.with_merge_queue(m.clone(), now),
            None => rail,
        }
    }

    /// Flow's Stats tables under the queue `q` at `now`: the stages and the lanes, as hub-core
    /// describes them (flow/stats.rs, flow/lanes.rs), every row in its default order (no pager key here); none until
    /// the snapshot answers.
    pub fn flow_stats(&self, q: &hub_core::queue::Queue, now: i64) -> Vec<hub_core::view::Section> {
        use hub_core::flow::{lanes, stats};
        let Some(read) = &self.line.pipeline else {
            return vec![];
        };
        let p = read.as_ref().map(Option::as_ref).map_err(String::as_str);
        let none = std::collections::HashMap::new();
        let rows = p
            .map(|p| hub_core::flow::stats(p, &self.line.stages))
            .map_err(str::to_string);
        vec![
            stats::stages(rows, &hub_core::table::Keys::of(&none, stats::PRE), false),
            lanes::section(
                lanes::read(q, p),
                &hub_core::table::Keys::of(&none, lanes::PRE),
                now,
                false,
            ),
        ]
    }

    pub fn new(tab: Tab, tx: Sender<Msg>) -> App {
        App {
            tab,
            p: Palette::from_env(),
            itab: Default::default(),
            paths: Paths::from_env(),
            infra: None,
            jobs: None,
            jv: JobsView::default(),
            hv: hometab::HomeView::default(),
            sv: SchedulesView::default(),
            schedules: None,
            rv: ReleasesView::default(),
            releases: None,
            builds: None,
            ci: bv::BuildsView::default(),
            plv: crate::pipetab::PipelinesView::default(),
            pipe_src: None,
            pipes: None,
            run_want: None,
            session_want: None,
            files: BoardFiles::from_env(),
            boards: None,
            reds: None,
            alerts: None,
            av: AlertsView::default(),
            alerts_read: Read::default(),
            deliverables: None,
            ladder: None,
            coverage: None,
            costs: None,
            polls: Polls::default(),
            cv: crate::coststab::CostsView::default(),
            fleet: None,
            line: LineRead::default(),
            focus: None,
            daily_outbox: false,
            fleet_table: DataTable::default(),
            fleet_follow: false,
            sessions_inner: innertabs::first("sessions"),
            shepherd: None,
            shepherd_pass: Polled::default(),
            fleet_page: None,
            fleet_runner: None,
            infra_page: None,
            outbox: None,
            outbox_said: None,
            reports: None,
            on: InnerOn::default(),
            focus_day: None,
            queue: None,
            qv: QueueView::default(),
            candidates: None,
            queue_dir: hub_core::queue::store_dir(),
            tasks: None,
            proposals: None,
            night: None,
            night_read: Read::default(),
            night_at: None,
            fixes: Default::default(),
            prv: ProposalsView::default(),
            tv: TaskView::default(),
            projects: None,
            pv: ProjView::default(),
            controls: Controls::default(),
            runner: Arc::new(actions::System),
            seams: Seams::default(),
            day: None,
            log_inner: innertabs::first("log"),
            actions: None,
            actions_table: DataTable::default(),
            work: None,
            work_table: DataTable::default(),
            work_window: 0,
            log: LogView::default(),
            sections: vec![],
            seek: None,
            infra_open: None,
            infra_inner: innertabs::first("infra"),
            infra_all: false,
            scroll: 0,
            quit: false,
            popup: false,
            tx,
            infra_read: Read::default(),
            jobs_read: Read::default(),
            feed_read: Read::default(),
            boards_read: Read::default(),
            watch_read: Read::default(),
            boards_stale: false,
            reds_read: Read::default(),
            deliverables_read: Read::default(),
            ladder_read: Read::default(),
            ladder_seen: false,
            coverage_read: Read::default(),
            coverage_at: None,
            schedules_read: Read::default(),
            releases_read: Read::default(),
            builds_read: Read::default(),
            reds_at: None,
            deliverables_at: None,
            schedules_at: None,
            costs_read: Read::default(),
            costs_at: None,
            actions_read: Read::default(),
            work_read: Read::default(),
            fleet_read: Read::default(),
            fleet_runner_read: Read::default(),
            infra_page_read: Read::default(),
            pipeline_read: Read::default(),
            focus_read: Read::default(),
            outbox_read: Read::default(),
            reports_read: Read::default(),
            sessions_read: Read::default(),
            queue_read: Read::default(),
            candidates_read: Read::default(),
            tasks_read: Read::default(),
            proposals_read: Read::default(),
            projects_read: Read::default(),
            proj_page_read: Read::default(),
            proj_page: None,
            proj_page_for: None,
            log_gen: 0,
            page: 20,
            watch_failed: None,
            tab_failed: None,
        }
    }

    /// The directories to watch: agentctl's ledger and run markers and the Unity gate ledger (a
    /// job started or ended), then the board files and agent-queue's store.
    pub fn watched(&self) -> Vec<(PathBuf, bool)> {
        let mut v = vec![
            (self.paths.agentctl.clone(), false),
            (self.files.shepherd.clone(), false),
            (self.files.rundowns(), false),
            (self.files.daylog.clone(), false),
            (self.queue_dir.clone(), true),
            (self.files.asks.clone(), true),
            (self.files.proposals.clone(), false),
            (self.files.sessions.clone(), false),
            (self.files.tokens.clone(), false),
            (self.files.releases.clone(), false),
            (self.files.watches.clone(), false),
        ];
        v.extend(
            job_dirs(&self.paths.agentctl)
                .into_iter()
                .map(|d| (d, false)),
        );
        if let Some(d) = self.files.builds.ledger.parent() {
            v.push((d.to_path_buf(), false));
        }
        // The nightly stage pass's stages.json, unless its dir is agentctl's or a job dir,
        // watched already; one deeper under agentctl is not.
        let stages = hub_core::stages::Paths::from_env().stages;
        let st = self.paths.agentctl.as_path();
        if let Some(d) = stages
            .parent()
            .filter(|d| *d != st && d.parent() != Some(st))
        {
            v.push((d.to_path_buf(), false));
        }
        for f in [&self.paths.unity_runs, &self.files.state] {
            if let Some(d) = f.parent() {
                v.push((d.to_path_buf(), false));
            }
        }
        v
    }
}

/// Whether a watch event wrote something. notify also asks inotify for opens, and every read
/// here opens the files it watches: counted as changes, each read started the next one, back to
/// back for as long as hub ran (a full 24h journalctl each time).
pub fn is_write(k: &notify::EventKind) -> bool {
    use notify::EventKind::{Create, Modify, Remove};
    matches!(k, Create(_) | Modify(_) | Remove(_))
}

/// An action's answer as the status line says it: its output on one line, or why it failed.
fn said(label: &str, r: Result<String, String>) -> Result<String, String> {
    match r {
        Ok(out) if out.trim().is_empty() => Ok(format!("{label}: done")),
        Ok(out) => Ok(format!(
            "{label}: {}",
            out.lines().collect::<Vec<_>>().join("; ")
        )),
        Err(e) => Err(format!("{label}: {e}")),
    }
}

/// The candidates read, or none while it is reading or failed.
fn open_rows(p: &Option<Result<Vec<proposals::Proposal>, String>>) -> &[proposals::Proposal] {
    match p {
        Some(Ok(r)) => r,
        _ => &[],
    }
}

fn cands_of(c: &Option<Result<Candidates, String>>) -> &[Candidate] {
    match c {
        Some(Ok(c)) => c.shown(),
        _ => &[],
    }
}

/// Whether a changed path is a queue item: agent-queue writes `<state>/<slug>.md` and
/// `done/<date>/<slug>.md`, and nothing else under the dir means a change.
pub fn is_queue_file(dir: &Path, p: &Path) -> bool {
    p.starts_with(dir) && p.extension().is_some_and(|e| e == "md")
}

/// agentctl's job dirs, where each run writes its `run` marker. Each is watched flat, never the
/// tree: a job keeps its own files below its dir (an opencode lane its whole sandbox, temp dirs
/// and all), and a recursive watch took one inotify watch per dir in it, 196k on razer, until
/// systemd could not watch a path unit.
pub fn job_dirs(agentctl: &Path) -> Vec<PathBuf> {
    agent_core::paths::subdirs(agentctl)
}

/// What a watch event on agentctl's dirs asks for: a new job dir to watch, or a jobs read when a
/// run started or ended.
pub fn job_msg(paths: &Paths, e: &notify::Event) -> Option<Msg> {
    match new_job_dir(paths, e) {
        Some(d) => Some(Msg::JobDir(d)),
        None => e
            .paths
            .iter()
            .any(|p| is_job_file(paths, p))
            .then_some(Msg::Files),
    }
}

/// A job dir agentctl made after the watch was set, to be watched too (`job_dirs`).
pub fn new_job_dir(paths: &Paths, e: &notify::Event) -> Option<PathBuf> {
    use notify::event::{CreateKind, EventKind};
    if !matches!(e.kind, EventKind::Create(CreateKind::Folder)) {
        return None;
    }
    e.paths
        .iter()
        .find(|p| p.parent() == Some(paths.agentctl.as_path()))
        .cloned()
}

/// Whether a changed path means a job started or ended (agentctl's stdout logs change all the
/// time and mean neither).
pub fn is_job_file(paths: &Paths, p: &std::path::Path) -> bool {
    p == paths.unity_runs
        || matches!(
            p.file_name().and_then(|n| n.to_str()),
            Some("runs.jsonl" | "run")
        ) && p.starts_with(&paths.agentctl)
}

/// Open a sheet at a line in `$EDITOR` (nvim when unset), in a new window of the tmux session
/// the hub runs in, so quitting the editor lands back here.
fn edit_in_tmux(sheet: &str, line: usize) -> Result<String, String> {
    if std::env::var_os("TMUX").is_none() {
        return Err(format!("not in tmux: open {sheet}:{line} by hand"));
    }
    let editor = std::env::var("EDITOR")
        .ok()
        .filter(|e| !e.trim().is_empty() && !e.contains(char::is_whitespace))
        .unwrap_or_else(|| "nvim".into());
    let ok = fleet_base::status(
        std::process::Command::new("tmux")
            .args(["new-window", "-n", "sheet", "--", &editor])
            .arg(format!("+{}", line.max(1)))
            .arg(sheet)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    )
    .is_ok_and(|s| s.success());
    if ok {
        Ok(format!("opened {sheet}:{line}"))
    } else {
        Err(format!(
            "tmux new-window failed: open {sheet}:{line} by hand"
        ))
    }
}

/// Open a URL in the desktop's browser, detached: the board never waits on it.
fn open(url: &str) {
    let _ = fleet_base::spawn(
        std::process::Command::new("xdg-open")
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null()),
    );
}

/// An audit line for a change made from this terminal, under the local user (`hub_core::audit`).
fn entry(action: &str, target: &str) -> hub_core::audit::Entry {
    hub_core::audit::Entry::new(&hub_core::audit::local_actor(), action, target, "hub")
}

/// Record `e` with how `r` went. This crate's tests drive these actions with a fake runner, so
/// they write no line on the real log.
fn audited<T>(e: hub_core::audit::Entry, r: &Result<T, String>) {
    let e = e.outcome_of(r);
    if cfg!(test) {
        return;
    }
    hub_core::audit::record(&e);
}

/// The context an action-table row runs under from this terminal: the table (`action_table::run`)
/// writes its audit line under `actor` as `hub`. This crate's tests drive rows with a fake runner,
/// so there it records nothing.
fn table_ctx<'a>(
    runner: &'a dyn Runner,
    gather: fn(&dyn Runner) -> Snapshot,
    actor: &'a str,
) -> action_table::Ctx<'a> {
    let ctx = action_table::Ctx {
        gather,
        ..action_table::Ctx::new(runner)
    };
    if cfg!(test) {
        ctx
    } else {
        ctx.audited(actor, "hub")
    }
}

/// Run a row selected by a key or an already confirmed menu.
fn run_table(
    runner: &dyn Runner,
    gather: fn(&dyn Runner) -> Snapshot,
    name: &str,
    args: &action_table::Args,
) -> Result<String, String> {
    let actor = hub_core::audit::local_actor();
    let ctx = table_ctx(runner, gather, &actor);
    action_table::run_named(name, args, true, &ctx).map_err(String::from)
}

/// The card the views have open, by name and stage; None on the list or with All open.
fn opened(
    pv: &ProjView,
    tv: &TaskView,
    cards: Vec<hub_core::projects::Card>,
) -> Option<(String, String)> {
    if !pv.open {
        return None;
    }
    let (profile, name) = tv.project.as_ref()?;
    cards
        .into_iter()
        .find(|c| c.profile == *profile && c.project == *name)
        .map(|c| (c.project, c.stage))
}

#[cfg(test)]
mod tests;
