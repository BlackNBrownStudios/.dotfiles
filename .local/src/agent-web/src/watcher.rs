//! The live-event watcher: file watches, retries and the event classifier.

use super::*;
use agent_core::seglog::Log;

/// A directory just created directly under `projects`: a new project, whose transcripts need a
/// watch of their own.
pub(super) fn is_new_project(kind: &EventKind, p: &Path, projects: &Path) -> bool {
    matches!(kind, EventKind::Create(_)) && p.parent() == Some(projects)
}

/// How long a failed watch waits before it is tried again, doubling up to the cap. The usual
/// failure is a per-user inotify limit (another program holds the watches or the instances), and
/// nothing sends an event when it frees some, so this is a retry with backoff.
pub(super) const WATCH_RETRY_FIRST: Duration = Duration::from_secs(10);
pub(super) const WATCH_RETRY_MAX: Duration = Duration::from_secs(300);

pub(super) type WatchOff = Arc<std::sync::Mutex<Vec<String>>>;
pub(super) type Target = (PathBuf, RecursiveMode);
type Rx<T> = tokio::sync::mpsc::UnboundedReceiver<T>;

/// Watch each target; return the ones that failed, each logged. A failed watch is not fatal:
/// the server still answers, the page says live updates are off, and the watch is retried.
pub(super) fn add_watches(w: &mut impl Watcher, targets: Vec<Target>) -> Vec<Target> {
    targets
        .into_iter()
        .filter(|(p, mode)| match w.watch(p, *mode) {
            Ok(()) => false,
            Err(e) => {
                eprintln!("agent-web: cannot watch {}: {e}", p.display());
                true
            }
        })
        .collect()
}

/// Make the watcher if it is not up, then watch each target; return the ones still unwatched.
/// Making it fails at the per-user inotify instance limit (`fs.inotify.max_user_instances`), and
/// then every target stays failed for the next retry, so the server answers with live updates off.
pub(super) fn connect<W: Watcher>(
    w: &mut Option<W>,
    make: impl FnOnce() -> notify::Result<W>,
    targets: Vec<Target>,
) -> Vec<Target> {
    if w.is_none() {
        match make() {
            Ok(new) => *w = Some(new),
            Err(e) => eprintln!("agent-web: cannot start the file watcher: {e}"),
        }
    }
    match w {
        Some(w) => add_watches(w, targets),
        None => targets,
    }
}

/// Each project dir under `projects`, as a flat watch target: its transcripts sit directly in it.
pub(super) fn project_dirs(projects: &Path) -> impl Iterator<Item = Target> {
    std::fs::read_dir(projects)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .map(|p| (p, RecursiveMode::NonRecursive))
}

/// What a retry tries: the failed targets less any project dir gone since (`now` is the project
/// dirs there are), and, when the watcher was `down`, each project in `now` not yet a target, since
/// no watcher sent its create. Anything else failed waits to exist.
pub(super) fn retry_targets(
    failed: Vec<Target>,
    projects: &Path,
    now: Vec<Target>,
    down: bool,
) -> Vec<Target> {
    let mut out: Vec<Target> = failed
        .into_iter()
        .filter(|t| t.0.parent() != Some(projects) || now.contains(t))
        .collect();
    if down {
        for t in now {
            if !out.contains(&t) {
                out.push(t);
            }
        }
    }
    out
}

/// The watcher started late, so every change while it was down went unsent: drop each kept read
/// and tell the pages and the event caches to read afresh.
pub(super) fn resync(tx: &broadcast::Sender<String>) {
    costs::LAST.outdate();
    settings::LAST.outdate();
    builds::READ.outdate();
    pipelines::SOURCES.outdate();
    stages::READ.outdate();
    proposals::OPEN.outdate();
    releases::CHANGELOG.outdate();
    let _ = tx.send(RESYNC_EVENT.to_string());
}

/// The SSE message that tells the page which paths are not watched (none: live updates on).
pub(super) fn live_msg(off: &[String]) -> String {
    serde_json::json!({"kind": "live", "off": off}).to_string()
}

/// Record the failed set and tell the pages, if it changed.
pub(super) fn publish_off(off: &WatchOff, tx: &broadcast::Sender<String>, failed: &[Target]) {
    let now: Vec<String> = failed
        .iter()
        .map(|(p, _)| p.display().to_string())
        .collect();
    let mut cur = off.lock().unwrap_or_else(|e| e.into_inner());
    if *cur != now {
        let _ = tx.send(live_msg(&now));
        *cur = now;
    }
}

/// inotify on the session registry and the transcripts. Each change becomes one
/// small SSE message; the browser decides whether it cares. Transcripts sit directly in each
/// project dir, so nothing below it is watched: a recursive watch took one inotify watch per
/// `tool-results` and `subagents` dir.
pub(super) fn watch(tx: broadcast::Sender<String>, off: WatchOff) -> Result<()> {
    let claude = session::home().join(".claude");
    let projects = claude.join("projects");
    let (new_dirs, new_dirs_rx) = tokio::sync::mpsc::unbounded_channel::<PathBuf>();
    let (raw, raw_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let handler = event_handler(projects.clone(), new_dirs, raw);
    let targets = watch_targets(&claude, &projects)?;
    let make = move || notify::recommended_watcher(handler.clone());
    let mut w = None;
    let failed = connect(&mut w, &make, targets);
    publish_off(&off, &tx, &failed);
    tokio::spawn(watch_loop(
        w,
        make,
        failed,
        projects,
        (tx, off),
        (new_dirs_rx, raw_rx),
    ));
    Ok(())
}

/// The inotify handler: a new project dir asks for a watch, and every event is turned into its
/// SSE messages. It is cloned for each watcher made, since the first may fail and a retry makes
/// another.
fn event_handler(
    watched: PathBuf,
    new_dirs: tokio::sync::mpsc::UnboundedSender<PathBuf>,
    raw: tokio::sync::mpsc::UnboundedSender<String>,
) -> impl Fn(notify::Result<notify::Event>) + Clone + Send + 'static {
    move |res| {
        let Ok(ev) = res else { return };
        if matches!(ev.kind, EventKind::Access(_)) {
            return;
        }
        for p in &ev.paths {
            if is_new_project(&ev.kind, p, &watched) {
                let _ = new_dirs.send(p.clone());
            }
            // The task below gathers each burst (`Burst`) and sends it once.
            for msg in events(p) {
                let _ = raw.send(msg);
            }
        }
    }
}

/// Every directory the page's live updates come from, made where the first write must still push.
fn watch_targets(claude: &Path, projects: &Path) -> Result<Vec<Target>> {
    let flat = RecursiveMode::NonRecursive;
    let mut targets: Vec<Target> = vec![
        (claude.join("sessions"), flat),
        (projects.to_path_buf(), flat),
    ];
    targets.extend(project_dirs(projects));
    let asks = boards::asks_dir();
    if asks.is_dir() {
        targets.push((asks, RecursiveMode::Recursive));
    }
    // claude-acct's park ledgers: a parked session is a row with no live claude.
    let parked = parked::root();
    std::fs::create_dir_all(&parked)?;
    targets.push((parked, flat));
    // agent-queue's store; its states and done/<date>/ come and go, so watch it whole.
    let queue = hub_core::queue::store_dir();
    std::fs::create_dir_all(&queue)?;
    targets.push((queue, RecursiveMode::Recursive));
    // agent-propose's store: Home's Proposals section.
    let proposals = boards::proposals_dir();
    std::fs::create_dir_all(&proposals)?;
    targets.push((proposals, flat));
    // The nightly token snapshots: Costs' Where the tokens go. The first one must still push.
    let tokens = boards::token_usage_dir();
    std::fs::create_dir_all(&tokens)?;
    targets.push((tokens, flat));
    // release-state's snapshot, replaced by a rename: the Releases tab.
    let snapshots = boards::releases_dir();
    std::fs::create_dir_all(&snapshots)?;
    targets.push((snapshots, flat));
    state_targets(&mut targets)?;
    notes_targets(&mut targets);
    Ok(targets)
}

/// The one-file path that names the shepherd's log.
fn shepherd_log() -> PathBuf {
    boards::shepherd_dir().join("log.md")
}

/// The segment directories of the fleet's logs (verdicts, operator audit, shepherd), made so the first line reaches an open page.
fn log_targets(targets: &mut Vec<Target>) -> Result<()> {
    let flat = RecursiveMode::NonRecursive;
    // fleet-dispatch's verdicts log is per-host segments in `verdicts.d/` (agent_core::seglog), not
    // a file of `dispatch/`. Made here, so the first verdict reaches an open page.
    let verdicts = agent_core::store::dispatch_dir().join("verdicts.d");
    std::fs::create_dir_all(&verdicts)?;
    targets.push((verdicts, flat));
    // The segments of the operator audit log and of the shepherd's log, for Log's Actions section. Made
    // here, so the first line reaches an open page.
    let audit = hub_core::audit::segments_dir().map_err(std::io::Error::other)?;
    targets.push((audit, flat));
    let segments = Log::at(&shepherd_log())?.dir().to_path_buf();
    std::fs::create_dir_all(&segments)?;
    targets.push((segments, flat));
    Ok(())
}

/// The schedulers' and boards' state directories, made so the first write reaches an open page.
fn state_targets(targets: &mut Vec<Target>) -> Result<()> {
    let flat = RecursiveMode::NonRecursive;
    // schedules-sync's run ledger and its sync record: Infra's Runs inner tab.
    if let Some(dir) = hub_core::builds::Paths::from_env().ledger.parent() {
        std::fs::create_dir_all(dir)?;
        targets.push((dir.to_path_buf(), flat));
    }
    // schedules-sync's state.json (Infra's Pipelines) and the settings overrides (Settings), each a rename.
    for dir in renamed_state_dirs() {
        std::fs::create_dir_all(&dir)?;
        targets.push((dir, flat));
    }
    // The boards' files: watch a directory, not the file, since each is replaced by a rename.
    for dir in [
        boards::fleet_state().parent().map(Path::to_path_buf),
        Some(boards::shepherd_dir()),
        Some(boards::daylog_dir()),
        // Sessions' Runners run ledger, and fleet-dispatch's verdicts.
        Some(hub_core::jobs::Paths::from_env().agentctl),
        Some(agent_core::store::dispatch_dir()),
        // agent-notify's ledger, for Log's Actions section.
        hub_core::actions::Paths::from_env()
            .notify_log
            .parent()
            .map(Path::to_path_buf),
    ]
    .into_iter()
    .flatten()
    {
        if dir.is_dir() {
            targets.push((dir, flat));
        }
    }
    log_targets(targets)?;
    // fleet-dispatch's state directory, for its Candidates snapshot (replaced by a rename). Made
    // here, as the queue's is, so the first snapshot reaches an open page.
    let dispatch_state = boards::dispatch_state_dir();
    std::fs::create_dir_all(&dispatch_state)?;
    targets.push((dispatch_state, flat));
    // The shepherd's kept rundowns: a directory of whole files, each landed by a rename.
    // Made here, as the queue's is, so the first record reaches an open page.
    let rundowns = boards::shepherd_dir().join("rundowns");
    std::fs::create_dir_all(&rundowns)?;
    targets.push((rundowns, flat));
    // watch.log's segments, for the Sessions tab and Log's Changes.
    let segments = boards::watch_log().dir().to_path_buf();
    std::fs::create_dir_all(&segments)?;
    targets.push((segments, flat));
    Ok(())
}

/// The notes tool's own state and the stage and sentinel files.
fn notes_targets(targets: &mut Vec<Target>) {
    let flat = RecursiveMode::NonRecursive;
    // Daily's outbox: the outbox's directory, from the CLI that owns its path, and the notes
    // state directory that holds ingest.jsonl. Both files are replaced by a rename.
    if let Some(dir) = hub_core::outbox::doc(&hub_core::session_actions::System)
        .ok()
        .and_then(|d| PathBuf::from(d.path).parent().map(Path::to_path_buf))
    {
        targets.push((dir, flat));
    }
    let notes_state = agent_core::paths::home_state("notes");
    if notes_state.is_dir() {
        targets.push((notes_state, flat));
    }
    // The nightly stage pass's stages.json, replaced by a rename: Projects' Ladder.
    if let Some(dir) = STAGES_FILE.parent().filter(|d| d.is_dir()) {
        targets.push((dir.to_path_buf(), flat));
    }
    // Sentinel's state files: a watch tripping, clearing or failing pushes the Alerts tab.
    let sentinel = hub_core::alerts::watch_dirs().1;
    if sentinel.is_dir() {
        targets.push((sentinel, flat));
    }
}

/// The task owns the watcher, so it lives as long as the server. The watch calls happen here
/// because notify must not be called from inside its own event handler.
async fn watch_loop(
    mut w: Option<notify::RecommendedWatcher>,
    make: impl Fn() -> notify::Result<notify::RecommendedWatcher> + Send + 'static,
    mut failed: Vec<Target>,
    projects: PathBuf,
    out: (broadcast::Sender<String>, WatchOff),
    (mut new_dirs_rx, mut raw_rx): (Rx<PathBuf>, Rx<String>),
) {
    let (tx, off) = out;
    let flat = RecursiveMode::NonRecursive;
    let mut retry = Retry::default();
    let mut burst = Burst::default();
    loop {
        let retry_at = retry.due(!failed.is_empty());
        tokio::select! {
            dir = new_dirs_rx.recv() => {
                let Some(dir) = dir else { break };
                failed.extend(connect(&mut w, &make, vec![(dir, flat)]));
            }
            Some(msg) = raw_rx.recv() => burst.push(msg, tokio::time::Instant::now()),
            () = tokio::time::sleep_until(burst.due.unwrap_or_else(tokio::time::Instant::now)), if burst.due.is_some() => send_burst(&tx, burst.take()),
            () = tokio::time::sleep_until(retry_at.unwrap_or_else(tokio::time::Instant::now)), if retry_at.is_some() => {
                let down = w.is_none();
                let now = project_dirs(&projects).collect();
                let targets = retry_targets(std::mem::take(&mut failed), &projects, now, down);
                failed = connect(&mut w, &make, targets);
                if down && w.is_some() {
                    resync(&tx);
                }
                retry.fired(failed.is_empty());
            }
        }
        publish_off(&off, &tx, &failed);
    }
}

/// When the failed watches are tried again. The deadline is set once and kept, so the file events
/// that wake the loop do not push it back; it doubles after each failed try.
pub(super) struct Retry {
    delay: Duration,
    at: Option<tokio::time::Instant>,
}

impl Default for Retry {
    fn default() -> Self {
        Self {
            delay: WATCH_RETRY_FIRST,
            at: None,
        }
    }
}

impl Retry {
    /// The deadline while watches are failing, else none.
    pub(super) fn due(&mut self, failing: bool) -> Option<tokio::time::Instant> {
        if !failing {
            self.at = None;
            return None;
        }
        Some(
            *self
                .at
                .get_or_insert_with(|| tokio::time::Instant::now() + self.delay),
        )
    }

    /// A try ran: the next waits `WATCH_RETRY_FIRST` if it worked, else twice as long as this one.
    pub(super) fn fired(&mut self, ok: bool) {
        self.at = None;
        self.delay = if ok {
            WATCH_RETRY_FIRST
        } else {
            (self.delay * 2).min(WATCH_RETRY_MAX)
        };
    }
}

/// How long the first event of a burst waits for the rest before the burst is sent. One write
/// lands as several file events (a queue move is a create, a rename and a delete), and each sent
/// event made every open page and every cache of its kind read again; nothing marks a burst's
/// end, so it is a window. Short, as the page shows the change this much later.
// mechanism: a coalescing window for one write's file events, not an operator setting
pub(super) const BURST: Duration = Duration::from_millis(250);

/// The events gathered since the first of a burst, each once, in the order first seen. The window
/// opens at the first and does not move, so a steady stream (a transcript being written) still
/// goes out once a `BURST`.
#[derive(Default)]
pub(super) struct Burst {
    pending: Vec<String>,
    pub(super) due: Option<tokio::time::Instant>,
}

impl Burst {
    pub(super) fn push(&mut self, msg: String, now: tokio::time::Instant) {
        if !self.pending.contains(&msg) {
            self.pending.push(msg);
        }
        self.due.get_or_insert(now + BURST);
    }

    /// The burst to send, which closes the window.
    pub(super) fn take(&mut self) -> Vec<String> {
        self.due = None;
        std::mem::take(&mut self.pending)
    }
}

/// Send a gathered burst. A kept read is outdated before the page is told, so a refresh that
/// raced ahead cannot get the old snapshot back.
fn send_burst(tx: &broadcast::Sender<String>, burst: Vec<String>) {
    for msg in burst {
        if CACHED_EVENTS.contains(&msg.as_str()) {
            outdate_for(&msg);
        }
        let _ = tx.send(msg); // no subscribers is fine
    }
}

/// Events may have been missed: every page refetches and every event cache reads afresh.
pub(super) const RESYNC_EVENT: &str = r#"{"kind":"resync"}"#;
/// A new token snapshot, or a line on the chain record (Burn's drip): the Costs tab reads afresh.
pub(super) const COSTS_EVENT: &str = r#"{"kind":"costs"}"#;
/// Events whose kept read is dropped before the page is told: a refresh that raced ahead would
/// get the old snapshot back.
const CACHED_EVENTS: [&str; 9] = [
    COSTS_EVENT,
    QUEUE_EVENT,
    OUTBOX_EVENT,
    BUILDS_EVENT,
    PIPELINES_EVENT,
    STAGES_EVENT,
    SETTINGS_EVENT,
    PROPOSALS_EVENT,
    RELEASES_EVENT,
];

/// Outdate the kept read an event stands for: the next request answers the kept one once more and
/// refreshes it behind.
fn outdate_for(msg: &str) {
    match msg {
        BUILDS_EVENT => builds::READ.outdate(),
        PIPELINES_EVENT => pipelines::SOURCES.outdate(),
        STAGES_EVENT => stages::READ.outdate(),
        QUEUE_EVENT => {
            sprints::outdate();
            board::outdate();
            task_page::PAGE.outdate();
        }
        OUTBOX_EVENT => {
            board::outdate();
            task_page::PAGE.outdate();
        }
        SETTINGS_EVENT => {
            settings::LAST.outdate();
            costs::LAST.outdate();
        }
        PROPOSALS_EVENT => proposals::OPEN.outdate(),
        RELEASES_EVENT => releases::CHANGELOG.outdate(),
        _ => costs::LAST.outdate(),
    }
}

/// agent-propose's store moved: Home's Proposals section reads afresh.
pub(super) const PROPOSALS_EVENT: &str = r#"{"kind":"proposals"}"#;
/// release-state wrote a snapshot: the Releases tab and a project's newest changelog read afresh.
pub(super) const RELEASES_EVENT: &str = r#"{"kind":"releases"}"#;

pub(super) const BUILDS_EVENT: &str = r#"{"kind":"builds"}"#;
/// A queue item changed: the windows' state, the sprint pages' rows and the board feed read it.
pub(super) const QUEUE_EVENT: &str = r#"{"kind":"queue"}"#;
/// The outbox or notes' ingest log moved, which `notes` appends each row write to: the board
/// feed and its stats read afresh.
pub(super) const OUTBOX_EVENT: &str = r#"{"kind":"outbox"}"#;
/// A runner ledger moved: Runners, a runner's page and the judge-eval cache read afresh.
pub(super) const FLEET_EVENT: &str = r#"{"kind":"fleet"}"#;
/// `settings` wrote the overrides file: the Settings tab reads afresh.
pub(super) const SETTINGS_EVENT: &str = r#"{"kind":"settings"}"#;
/// schedules-sync wrote state.json: the Pipelines section reads afresh.
pub(super) const PIPELINES_EVENT: &str = r#"{"kind":"pipelines"}"#;

pub(super) fn schedules_state() -> PathBuf {
    hub_core::schedules::state_path(&session::home().to_string_lossy())
}
/// `settings` wrote the overrides file, so the Settings tab reads afresh. It replaces the file by a
/// rename in `~/.agent/settings`, which is watched for this one path.
pub(super) fn settings_overrides() -> PathBuf {
    agent_core::paths::env_path("SETTINGS_OVERRIDES")
        .unwrap_or_else(|| agent_core::store::path("settings").join("overrides"))
}
/// The directories of the state files that are replaced by a rename, so the watcher follows the
/// directory and not the file.
pub(super) fn renamed_state_dirs() -> Vec<PathBuf> {
    [schedules_state(), settings_overrides()]
        .iter()
        .filter_map(|p| p.parent().map(Path::to_path_buf))
        .collect()
}
/// The nightly stage pass wrote stages.json: Projects' Ladder reads afresh.
pub(super) const STAGES_EVENT: &str = r#"{"kind":"stages"}"#;
pub(super) static STAGES_FILE: std::sync::LazyLock<PathBuf> =
    std::sync::LazyLock::new(|| hub_core::stages::Paths::from_env().stages);
/// fleet-dispatch wrote its Candidates snapshot: the Flow tab reads the counts afresh.
pub(super) const CANDIDATES_EVENT: &str = r#"{"kind":"candidates"}"#;
/// A Sentinel watch changed state: the Alerts tab reads afresh.
pub(super) const ALERTS_EVENT: &str = r#"{"kind":"alerts"}"#;

/// The events a changed path stands for: its `classify` kind, and for the chain record (notes'
/// `ingest.jsonl`) `costs` too. Its `outbox` refreshes Daily's outbox, the board feed and Runners
/// (dispatch's day, the intake runner's steps); `costs` refreshes Burn's dispatch drip. Not
/// `fleet`: that outdates judge-eval (35 s), which does not read the record.
pub(super) fn events(p: &Path) -> Vec<String> {
    let mut events: Vec<String> = classify(p).into_iter().collect();
    if is_chain_record(p) {
        events.push(COSTS_EVENT.to_string());
    }
    events
}

/// notes' chain event log, `<state>/notes/ingest.jsonl`.
fn is_chain_record(p: &Path) -> bool {
    p.file_name().is_some_and(|n| n == "ingest.jsonl")
        && p.parent()
            .and_then(Path::file_name)
            .is_some_and(|n| n == "notes")
}

/// The fleet's run log and dispatch's verdicts log (one file, or per-host segments in `verdicts.d/`).
fn is_fleet_log(parent: &str, name: &str) -> bool {
    matches!(
        (parent, name),
        ("agentctl", "runs.jsonl") | ("dispatch", "verdicts.jsonl")
    ) || parent == "verdicts.d"
}

pub(super) fn classify(p: &Path) -> Option<String> {
    if p == agent_core::vocab::fleet_state_file() || boards::watch_log().is_part(p) {
        return Some(r#"{"kind":"watch"}"#.to_string());
    }
    // The token snapshots are named by day too, so they go before day-log's rule below.
    if p.parent()? == boards::token_usage_dir().as_path() {
        return agent_core::paths::has_suffix(p, JSON).then(|| COSTS_EVENT.to_string());
    }
    if boards::is_release_snapshot(&boards::releases_dir(), p) {
        return Some(RELEASES_EVENT.to_string());
    }
    if hub_core::builds::Paths::from_env().is_ledger_file(p) {
        return Some(BUILDS_EVENT.to_string());
    }
    if p == schedules_state() {
        return Some(PIPELINES_EVENT.to_string());
    }
    if p == settings_overrides() {
        return Some(SETTINGS_EVENT.to_string());
    }
    if p == *STAGES_FILE {
        return Some(STAGES_EVENT.to_string());
    }
    // fleet-dispatch's ranked snapshot, replaced by a rename: the Flow tab's Candidates counts.
    if p == boards::candidates_file() {
        return Some(CANDIDATES_EVENT.to_string());
    }
    // Only day-log names its files by day; its `.tmp` and `.lock` never match.
    if let Some(day) = agent_core::paths::strip_suffix(p.file_name()?.to_str()?, JSON) {
        if boards::is_day(day) {
            return Some(serde_json::json!({"kind": "log", "date": day}).to_string());
        }
    }
    // A park ledger is named by its tmux session; one starting with `.` is still being written.
    if p.parent()? == parked::root() && !p.file_name()?.to_str()?.starts_with('.') {
        return Some(r#"{"kind":"sessions"}"#.to_string());
    }
    // A watch's state, written only when it changes (its lastrun and out files are not news).
    if p.extension().is_some_and(|e| e == "state")
        && p.parent() == Some(hub_core::alerts::watch_dirs().1.as_path())
    {
        return Some(ALERTS_EVENT.to_string());
    }
    let parent = p.parent()?.file_name()?.to_str()?;
    let name = p.file_name()?.to_str()?;
    // fleet-shepherd's ledger: the Sessions tab's shepherd due lines, the pass running now and the last
    // one scored. Dotfiles have no extension, so this comes before the `ext` match.
    if parent == "shepherd" && matches!(name, ".due" | ".lease" | ".pass" | "passes.tsv") {
        return Some(r#"{"kind":"shepherd"}"#.to_string());
    }
    // Log's Actions section's own ledgers: the shepherd's log, agent-notify's (which has no
    // extension) and the audit log. Dispatch's events (the chain record), the run ledger and the queue
    // reach it as their own kinds.
    if Log::at(&shepherd_log()).is_ok_and(|l| l.is_part(p))
        || (parent == "agent-notify" && name == "log")
        || hub_core::audit::is_part(p)
    {
        return Some(r#"{"kind":"actions"}"#.to_string());
    }
    // Daily's outbox: the doc and the chain event log of what intake did with its lines. Before
    // `ext`, which reads any other `.jsonl` as a transcript.
    if name == "outbox.md" || is_chain_record(p) {
        return Some(OUTBOX_EVENT.to_string());
    }
    let ext = p.extension()?.to_str()?;
    if is_fleet_log(parent, name) {
        return Some(FLEET_EVENT.to_string());
    }
    match ext {
        JSON if parent == "sessions" => Some(r#"{"kind":"sessions"}"#.to_string()),
        JSON if boards::is_proposal_file(&boards::proposals_dir(), p) => {
            Some(PROPOSALS_EVENT.to_string())
        }
        MD if p.starts_with(hub_core::queue::store_dir()) => Some(QUEUE_EVENT.to_string()),
        MD if p.starts_with(boards::asks_dir()) => Some(r#"{"kind":"asks"}"#.to_string()),
        MD if parent == "rundowns" => Some(r#"{"kind":"shepherd"}"#.to_string()),
        JSONL => {
            let stem = p.file_stem()?.to_str()?;
            Some(serde_json::json!({"kind": "transcript", "session": stem}).to_string())
        }
        _ => None,
    }
}
