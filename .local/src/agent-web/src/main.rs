//! agent-web: a web view of the Claude agents running in tmux on this machine.
//!
//! Lists every agent (the same pane x `~/.claude/sessions` join agent-panel uses),
//! pages through any agent's transcript, shows its live screen, types into its
//! pane, acts on the session (`hub_core::session_actions`: interrupt, park, unpark,
//! move, stop, cancel), and answers the headless `agent-ask` queue. The board tabs show what the
//! tmux hub boards write (`boards`). Changes are pushed to the browser over SSE
//! from inotify, so nothing polls.
//!
//! Served behind the home cluster ingress (home-config `apps/agents`),
//! which only proxies; Sign in with Forgejo (see `auth`) is the real gate.
// The dead-code gate rustc can run (ar-10441): tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses,
// and on a pub item only tests call (a bin exports nothing, so pub hides no caller).
#![warn(unused_crate_dependencies, dead_code_pub_in_binary)]

mod agent_lanes;
mod alerts;
mod asks;
mod assets;
mod audit;
mod auth;
mod board;
mod briefing;
mod builds;
mod cache;
mod cards;
mod cli;
mod costs;
mod deliverables;
mod departments;
mod dispatch_now;
use departments::get_project as project_departments;
mod epics;
mod feed;
mod fleet;
mod flow_lanes;
mod focus;
mod heap;
mod hosts;
mod infra;
mod intake;
mod intake_dropped;
mod jobs;
mod logbench;
mod outbox;
mod parked_asks;
mod phone;
mod pipelines;
mod project_lists;
mod projects;
mod proposals;
mod push;
mod queue;
mod releases;
mod remote;
mod reports;
mod reqlog;
mod restarts;
mod schedules;
mod scorecard;
mod sessions;
mod settings;
mod setup;
mod shepherd;
mod signin;
mod sites;
mod sprints;
mod stages;
mod suites;
mod tab_hits;
mod tasks;
mod widget;
mod worklog;

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent_core::paths::{JSON, JSONL, MD};
use agent_core::{agent, parked, session};
use anyhow::Result;
use asks::{ask_preview, ask_trace};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_core::home::{Home, Need};
use hub_core::session_actions::{self as actions, Fail, Failure};
use hub_core::session_table::{self, Live};
use hub_core::table::{self, View};
use hub_core::{boards, conversation, transcript};
use notify::{EventKind, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch};
use tokio_stream::wrappers::{BroadcastStream, WatchStream};
use tokio_stream::{Stream, StreamExt};
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::compression::CompressionLayer;

mod action;
mod warm;
mod watcher;
use watcher::*;

const DEFAULT_ADDR: &str = "0.0.0.0:8790";
const PAGE_DEFAULT: usize = 150;
const PAGE_MAX: usize = 1000;
const SCREEN_LINES: i32 = -200;
/// Keys the quick-key row may send. Enough to answer a permission prompt, move a
/// menu, or interrupt; deliberately no C-c / C-d, which end the session.
const KEYS: &[&str] = &[
    "Enter", "Escape", "Up", "Down", "Left", "Right", "Tab", "BTab", "Space", "1", "2", "3", "4",
    "5", "6", "7", "8", "9",
];
/// The most text one send types into a pane; a paste past this is refused, not cut.
const MAX_SEND: usize = 64 * 1024;

struct AppState {
    oauth: auth::OAuth,
    sessions: auth::Sessions,
    /// The front site's one-time codes that sign another host in (`signin::handoff`).
    handoffs: auth::Handoffs,
    /// The kblab sites and which host serves each (`sites`); none means every tab on every host.
    sites: Arc<sites::Sites>,
    events: broadcast::Sender<String>,
    /// True once the server is stopping: each live-update stream ends, so the drain finishes.
    stopping: watch::Receiver<bool>,
    /// The paths agent-web could not watch, so changes there reach no page until a retry works.
    watch_off: WatchOff,
    infra: infra::Cache,
    machines: infra::Pages<hub_core::machine_page::MachinePage>,
    pools: infra::Pages<hub_core::pool_page::PoolPage>,
    /// `#releases/apps/<app>`'s read (`hub_core::app_status`).
    apps: infra::Pages<hub_core::app_status::AppStatus>,
    alerts: alerts::Cache,
    jobs: jobs::Cache,
    actions: feed::Cache,
    intake: intake::Cache,
    dropped: intake_dropped::Cache,
    /// The inbox lines the task list joins (`outbox::ReviewCache`).
    inbox: outbox::ReviewCache,
    /// Daily's outbox "Handled today" (`outbox::handled`).
    steps: outbox::StepsCache,
    /// Log Day's sessions with a time record (`logbench::get`).
    bench: logbench::Cache,
    schedules: schedules::Cache,
    session_table: sessions::Cache,
    briefing: briefing::Cache,
    queue: queue::Cache,
    /// judge-eval's answer, which Runners and a judge's runner page read (`fleet.rs`).
    fleet: fleet::Cache,
    /// The shepherd's stats, which Reports' Rundowns and Sessions' Shepherd read (`shepherd.rs`).
    shepherd: shepherd::Cache,
    /// The one read of the sessions, which `/api/agents` (the sidebar every page draws first) and the Sessions table share.
    live: cache::EventCache<Live, AGENTS_SECS>,
    /// Home's own reads (`HomeParts`), joined with the queue and infra caches per request.
    home: cache::EventCache<HomeParts, HOME_SECS>,
    /// Wakes the Tilecast push sender (`push::run`).
    push: push::Pusher,
    /// What `/api/phone*` reads from the environment: the HA token, and the `notes` it runs.
    phone: phone::Config,
    restarts: restarts::Sources,
    /// `/api/watch` as served: the fleet state with its asks, and the shepherd's transitions.
    watch: cache::EventCache<(Bytes, bool), WATCH_SECS>,
}

type Shared = Arc<AppState>;
/// The events a slow subscriber may fall behind by before it lags (see `main`).
const EVENT_BACKLOG: usize = 4096;
/// The sidebar's sources: the session registry and park ledgers, the fleet state's phases, asks.
const AGENTS_KINDS: [&str; 3] = ["sessions", "watch", "asks"];
/// A session's status moves without a file event (tmux, a transcript's last line), so the
/// sidebar is not kept past this.
const AGENTS_SECS: u64 = 15;
/// Home's own sources (`HomeParts`); the queue and infra parts are their own caches.
const HOME_KINDS: [&str; 4] = ["watch", "sessions", "asks", "proposals"];
/// The fleet state's sessions move without an event too, so past this Home's parts are read again.
const HOME_SECS: u64 = 30;
/// `home::build` judges the fleet state in Home's parts against the clock, so parts kept long
/// enough read as stopped while the timer runs: past this a request waits on a fresh read. With
/// no page open the cards are the only reader, one `READ_EVERY` apart (ar-11316). Half the stale
/// limit leaves the other half for the timer's period and a slow run.
// mechanism: follows FLEET_STATE_STALE_SECS, no operator choice of its own
const HOME_MAX_AGE: Duration =
    Duration::from_secs(hub_core::home::FLEET_STATE_STALE_SECS as u64 / 2);
/// Home's parts took 2.7 s at the median on razer: four times that (`cache::EVENT_FLOOR`).
// mechanism: a bound on how often a costly read reruns, no operator choice
const HOME_EVERY: Duration = Duration::from_secs(10);
/// The Watch tab's sources: the fleet state and shepherd log (`classify`), and asks.
const WATCH_KINDS: [&str; 2] = ["watch", "asks"];
/// A session's status in the fleet state moves without an event too, so not kept past this.
const WATCH_SECS: u64 = 15;
type ApiResult<T> = Result<T, (StatusCode, String)>;

fn bad(code: StatusCode, msg: impl Into<String>) -> (StatusCode, String) {
    (code, msg.into())
}

/// A command's failure as the page gets it, mapped here once (`hub_core::session_actions::Fail`):
/// a refusal is the request's fault (400), a command that failed or could not start is the tool
/// behind this server's (502), and one still running at `RUN_MAX` is a timeout (504).
fn failed(f: Failure) -> (StatusCode, String) {
    let code = match f.kind {
        Fail::Refused => StatusCode::BAD_REQUEST,
        Fail::Failed | Fail::NotRun => StatusCode::BAD_GATEWAY,
        Fail::TimedOut => StatusCode::GATEWAY_TIMEOUT,
    };
    (code, f.words().to_string())
}

/// The state every handler shares, over one event channel. Its own function so a test builds the
/// same state `main` serves and drives `router` with it.
fn new_state(
    oauth: auth::OAuth,
    sessions: auth::Sessions,
    sites: Arc<sites::Sites>,
    phone: phone::Config,
    events: broadcast::Sender<String>,
    stopping: watch::Receiver<bool>,
    watch_off: WatchOff,
) -> AppState {
    AppState {
        stopping,
        oauth,
        sessions,
        handoffs: auth::Handoffs::default(),
        sites,
        phone,
        restarts: restarts::Sources::load(),
        actions: feed::Cache::new(events.subscribe()),
        intake: intake::Cache::new(events.subscribe()),
        dropped: intake_dropped::Cache::new(events.subscribe()),
        inbox: outbox::ReviewCache::new(events.subscribe()),
        steps: outbox::StepsCache::new(events.subscribe()),
        bench: logbench::Cache::new(events.subscribe()),
        alerts: alerts::Cache::new(events.subscribe()),
        queue: queue::Cache::new(&events),
        fleet: fleet::Cache::new(events.subscribe()),
        shepherd: shepherd::Cache::new(events.subscribe()),
        live: cache::EventCache::new(events.subscribe(), &AGENTS_KINDS, "agents"),
        home: home_cache(events.subscribe()),
        watch: cache::EventCache::new(events.subscribe(), &WATCH_KINDS, "watch"),
        events,
        watch_off,
        infra: infra::Cache::default(),
        machines: infra::Pages::new("machine-page"),
        pools: infra::Pages::new("pool-page"),
        apps: infra::Pages::new("app-page"),
        jobs: jobs::Cache::default(),
        schedules: schedules::Cache::default(),
        session_table: sessions::Cache::default(),
        briefing: briefing::Cache::default(),
        push: push::Pusher::default(),
    }
}

fn main() -> Result<()> {
    // Its clicks are the human's: started from an agent session's shell, an answer it applies in this
    // process would run `settings` as that session, which refuses it. Before any thread reads the env.
    for v in agent_core::settings::AGENT_ENV {
        std::env::remove_var(v);
    }
    heap::runtime()?.block_on(serve())
}

/// The most heap one command agent-web runs through `System` may take: `AGENT_WEB_CHILD_MEM_MB`
/// when it is a whole number of at least `MIN_MB`, else `CHILD_MEM_MB`. The default sits above the
/// largest reader seen (`fleet-bench kpi`, 1.7 GB resident on 2026-12-07) and under the unit's
/// `MemoryMax`, so one runaway `jq` fails its own read.
fn child_data_limit() -> u64 {
    const CHILD_MEM_MB: u64 = 4096; // mechanism: default above the largest reader, see above
    const MIN_MB: u64 = 256; // mechanism: under this no reader starts, so it is a typo, not a cap
    let mb = std::env::var("AGENT_WEB_CHILD_MEM_MB")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|mb| *mb >= MIN_MB)
        .unwrap_or(CHILD_MEM_MB);
    mb.saturating_mul(1 << 20)
}

async fn serve() -> Result<()> {
    // A request is held open while its command runs, so the runner answers at RUN_MAX.
    actions::answer_within(actions::RUN_MAX);
    actions::cap_children(child_data_limit());
    // Live reader and writer CLIs at once: the two refresh slots, the warm's step, and a few
    // cold reads and clicks. A slow one past RUN_MAX keeps its place until it ends, so under load
    // a read waits for one instead of starting beside it (77 processes, 3.1 GB, ar-11780).
    const CHILDREN_MAX: usize = 8; // limit(load): live CLIs at once, a read waits for a place
    actions::limit_children(CHILDREN_MAX);
    // The queue table draws a `size` column, so every list here joins the board rows' sizes.
    hub_core::queue::join_sizes();
    let oauth = auth::OAuth::load()?;
    let sessions = auth::Sessions::load();
    // Read before it serves, so the Host allowlist is in force from the first request.
    let sites = Arc::new(sites::Sites::from_env(oauth.base()));
    sites.read().await;
    tokio::spawn(sites.clone().run());
    // Transcripts alone write about four events a second; a cache read less often than the
    // channel holds takes a lag as a change and reads again, so it holds about a quarter hour.
    let (events, _) = broadcast::channel(EVENT_BACKLOG);
    cache::announce_to(events.clone());
    cache::limit_refreshes(cache::REFRESH_SLOTS);
    let watch_off = WatchOff::default();
    watch(events.clone(), watch_off.clone())?;
    let (stop, stopping) = watch::channel(false);
    let state = Arc::new(new_state(
        oauth,
        sessions,
        sites,
        phone::Config::load(),
        events,
        stopping,
        watch_off,
    ));
    warm::keep_across_restarts(&state);
    tokio::spawn(warm::rest(state.clone()));
    tokio::spawn(keep_tests(state.clone(), state.events.subscribe()));
    tokio::spawn(push::run(state.clone()));

    let app = router(state.clone());

    // Last before the bind, so the tasks above already hold their event subscriptions.
    warm::sidebar(&state, warm::SIDEBAR_MAX).await;
    let addr = std::env::var("AGENT_WEB_ADDR").unwrap_or_else(|_| DEFAULT_ADDR.into());
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    let term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    eprintln!("agent-web: listening on {addr}");
    serve_until(listener, app, stop_signal(term), stop, DRAIN).await?;
    Ok(())
}

/// `/api/phone*`: merged beside `api` after its `require_auth` (cookie only) was layered on, so outside it, behind `phone::gate`, which
/// also takes the HA token from the LAN. Nothing else takes that token.
fn phone_routes(state: &Shared) -> Router<Shared> {
    Router::new()
        .route("/api/phone", get(phone::list))
        .route("/api/phone/add", post(phone::add))
        .route("/api/phone/done", post(phone::done))
        .route("/api/phone/undo", post(phone::undo))
        .route("/api/phone/rm", post(phone::rm))
        .route("/api/phone/edit", post(phone::edit))
        .layer(middleware::from_fn_with_state(state.clone(), phone::gate))
}

/// The probe and the keyless health documents: no credential and nothing from a request, so a watch needs no Secret.
fn health_routes() -> Router<Shared> {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/healthz/phone", get(phone::health))
        .route("/healthz/restarts", get(restarts::health))
}

/// The Log tab's per-record routes: one read-only table over each record.
fn log_routes() -> Router<Shared> {
    Router::new()
        .route("/api/log/intake", get(intake::get))
        .route("/api/intake/dropped", get(intake_dropped::get))
        .route("/api/log/intake/hours", get(intake::hours))
        .route("/api/log/bench", get(logbench::get))
        .route("/api/log/changes", get(log_changes))
        .route("/api/outbox/handled", get(outbox::handled))
}

/// Every route, behind the layers each one needs.
fn router(state: Shared) -> Router {
    let api = Router::new()
        .route("/api/agents", get(agents))
        .route("/api/transcript", get(transcript_page))
        .route("/api/screen", get(screen))
        .route("/api/send", post(send))
        .route("/api/session-options", get(session_options))
        .route("/api/sessions/table", get(sessions_table))
        .route("/api/sessions/page", get(sessions_page))
        .route("/api/sessions/capacity", get(sessions_capacity))
        .route("/api/asks/parked", get(parked_asks::get))
        .route("/api/asks/{id}/trace", get(ask_trace))
        .route("/api/asks/{id}/preview/{n}", get(ask_preview))
        .route("/api/watch", get(watch_board))
        .route("/api/log", get(log_day))
        .route("/api/home", get(home_board))
        .route("/api/home/waiting", get(home_waiting))
        .route("/api/home/proposals", get(proposals::list))
        .merge(head_routes())
        .route("/api/briefing", get(briefing_night))
        .route("/api/infra", get(infra_board))
        .route("/api/infra/machine", get(infra_machine))
        .route("/api/infra/pool", get(infra_pool))
        .route("/api/fleet", get(fleet_board))
        .route("/api/fleet/runner", get(fleet_runner))
        .merge(flow_lanes::routes().merge(agent_lanes::routes().merge(scorecard::routes())))
        .route("/api/jobs", get(jobs_list))
        .route("/api/jobs/log", get(job_log))
        .route("/api/schedules", get(schedules_list))
        .route("/api/releases", get(releases_list))
        .route("/api/releases/changelog", get(releases::changelog))
        .route("/api/releases/app", get(releases_app))
        .route("/api/releases/lanes", get(releases_lanes))
        .route("/api/releases/release", get(releases_release))
        .route("/api/releases/version", get(releases_version))
        .route("/api/builds", get(builds_list))
        .route("/api/builds/log", get(build_log))
        .route("/api/builds/detail", get(build_detail))
        .route("/api/builds/joblog", get(build_job_log))
        .route("/api/tests", get(tests_list))
        .route("/api/pipelines", get(pipelines_list))
        .route("/api/pipelines/detail", get(pipelines_detail))
        .route("/api/tests/cases", get(tests_cases))
        .route("/api/board", get(board::feed))
        .route("/api/sprints", get(sprints::get))
        .route("/api/sprints/page", get(sprints::page))
        .route("/api/sprints/across", get(sprints::across))
        .route("/api/deliverables", get(deliverables::get))
        .route("/api/stages", get(stages::get_projects))
        .route("/api/stages/requirements", get(stages::get_requirements))
        .route("/api/projects", get(projects::get))
        .merge(project_lists::routes())
        .route("/api/projects/{name}/departments", get(project_departments))
        .route("/api/coverage", get(departments::get))
        .route("/api/focus", get(focus::get).put(focus::save))
        .merge(reports::routes())
        .merge(settings::routes().merge(action::routes()))
        .merge(outbox::routes().merge(queue::routes()))
        .merge(alerts::routes().merge(tab_hits::routes()))
        .route("/api/shepherd", get(shepherd::get))
        .route("/api/costs", get(costs::get))
        .route("/api/actions", get(feed::get))
        .merge(log_routes())
        .route("/api/events", get(events_stream))
        .layer(middleware::from_fn_with_state(state.clone(), wrote))
        .layer(middleware::from_fn_with_state(state.clone(), require_auth));

    let app = signin::routes()
        .merge(health_routes())
        // The assets are this public repo's code and carry no data, so they load with no cookie;
        // every read of data stays behind sign-in or the widget key.
        .route("/static/{name}", get(static_file))
        .route("/widget.json", get(widget::doc))
        // A literal, not push::REGISTER, so audit's route test reads it.
        .route(
            "/widget/push-register",
            post(push::register).delete(push::register),
        )
        .route("/widget/push-send", post(push::send))
        // Behind the session sign-in, which each handler checks: never the widget key.
        .route("/widget/setup", get(setup::page))
        .merge(api.merge(phone_routes(&state)));
    outer_layers(app, state)
}

/// The layers over every route, innermost first: the viewer refusal, the write guards, the site
/// by Host, the audit log, the asset headers, the request log, compression.
fn outer_layers(app: Router<Shared>, state: Shared) -> Router {
    let app = guard_writes(reads_only(app, &state), state.oauth.base());
    hosts::mount(app, &state)
        .layer(middleware::from_fn_with_state(state.clone(), audit::layer))
        .layer(middleware::map_response(assets::headers))
        .layer(middleware::from_fn(reqlog::log))
        .layer(compression())
        .with_state(state)
}

/// How long a stop waits for the requests in flight: a cold project page reads for about 10s.
const DRAIN: Duration = Duration::from_secs(30);

/// SIGTERM (systemd's stop, so a rebuild's restart; installed before the listener serves, so a
/// failure to install it stops the start) or Ctrl-C.
async fn stop_signal(mut term: tokio::signal::unix::Signal) {
    tokio::select! {
        _ = term.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}

/// Serve `app` until `signal`; then take no new connection, set `stop` (each live-update stream
/// ends), and answer the requests in flight for at most `drain`, so a restart drops none of them.
async fn serve_until(
    listener: tokio::net::TcpListener,
    app: Router,
    signal: impl std::future::Future<Output = ()> + Send + 'static,
    stop: watch::Sender<bool>,
    drain: Duration,
) -> std::io::Result<()> {
    let mut stopped = stop.subscribe();
    // The peer address, which `phone::gate` reads to keep the HA token on the LAN.
    let serve = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        signal.await;
        eprintln!("agent-web: stopping; answering the requests in flight first");
        let _ = stop.send(true);
    });
    let served = tokio::select! {
        r = serve => r,
        _ = async {
            let _ = stopped.wait_for(|s| *s).await;
            tokio::time::sleep(drain).await;
        } => {
            eprintln!("agent-web: stopped with requests still in flight after {drain:?}");
            Ok(())
        }
    };
    // After the drain, so a refresh that landed during it is the one kept.
    let _ = tokio::task::spawn_blocking(cache::save_on_stop).await;
    served
}

/// `stream` until `stopping` turns true.
fn until_stopped<T: Send + 'static>(
    stream: impl Stream<Item = T> + Send + 'static,
    stopping: watch::Receiver<bool>,
) -> impl Stream<Item = T> + Send + 'static {
    let stop = WatchStream::new(stopping).filter(|s| *s).map(|_| None);
    stream
        .map(Some)
        .merge(stop)
        .take_while(Option::is_some)
        .map(|o| o.expect("take_while kept only Some"))
}

fn cookie_header(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::COOKIE).and_then(|v| v.to_str().ok())
}

fn signed_in(s: &AppState, headers: &HeaderMap) -> Option<String> {
    session(s, headers).map(|(user, _)| user)
}

/// The signed-in user and role of the request's session cookie. The role is read from the lists
/// now, so a login moved to `AGENT_WEB_VIEWERS` is read-only at once and one taken off both lists
/// is signed out, its open sessions included.
fn session(s: &AppState, headers: &HeaderMap) -> Option<(String, auth::Role)> {
    let user = auth::cookie(cookie_header(headers), auth::SESSION_COOKIE)
        .and_then(|id| s.sessions.user(id))?;
    let role = s.oauth.role(&user)?;
    Some((user, role))
}

async fn require_auth(
    State(s): State<Shared>,
    headers: HeaderMap,
    req: Request,
    next: Next,
) -> Response {
    match signed_in(&s, &headers) {
        Some(_) => next.run(req).await,
        None => (StatusCode::UNAUTHORIZED, "unauthorized").into_response(),
    }
}

/// A viewer session (`AGENT_WEB_VIEWERS`) reads, signs out and signs in again, nothing else:
/// any other request on any route is a 403, `/api/send` included. Over every route, so a route
/// added later is covered. What a viewer may read: README `AGENT_WEB_VIEWERS`.
fn reads_only(app: Router<Shared>, state: &Shared) -> Router<Shared> {
    app.layer(middleware::from_fn_with_state(state.clone(), viewer_reads))
}

async fn viewer_reads(State(s): State<Shared>, req: Request, next: Next) -> Response {
    let viewer = session(&s, req.headers()).is_some_and(|(_, role)| role == auth::Role::Viewer);
    let read = [Method::GET, Method::HEAD].contains(req.method())
        || ["/logout", "/login/key"].contains(&req.uri().path());
    if viewer && !read {
        return (StatusCode::FORBIDDEN, "this sign-in is read-only").into_response();
    }
    next.run(req).await
}

/// The write guards every route sits behind: `same_origin`, and a body limit pinned to the
/// audit buffer's (axum's own default is the same 2 MiB; this keeps the two one constant). The
/// one place they are mounted, so the tests that drive this prove what `router` serves.
fn guard_writes<S: Clone + Send + Sync + 'static>(app: Router<S>, base: &str) -> Router<S> {
    app.layer(middleware::from_fn_with_state(
        Arc::<str>::from(base),
        hosts::same_origin,
    ))
    .layer(DefaultBodyLimit::max(audit::BODY_MAX))
}

/// A request that writes: every method but a read (a PUT saves the Daily note or the outbox, a
/// DELETE drops a row), except typing into a pane.
fn is_write(method: &Method, path: &str) -> bool {
    ![Method::GET, Method::HEAD, Method::OPTIONS].contains(method) && path != "/api/send"
}

/// After a write through this server (an answer, a park, a board or session action), the first
/// paint's own caches are outdated before its file event lands: the page's next read answers at
/// once and refreshes behind (`cache::ReadCache::clear`). A module with its own cache clears it in its handler
/// (`queue`, `epics`). Typing into a pane (`/api/send`) writes no ledger they read. An answer
/// made from a kept read such a write outdated carries `x-before-write: 1` (`cache::stamped`),
/// so the page keeps the write it settled on top of it (static/query.js `queryPinned`). The deploy
/// check's requests are answered from the kept reads alone (`cache::asks_kept_only`).
async fn wrote(State(s): State<Shared>, req: Request, next: Next) -> Response {
    let write = is_write(req.method(), req.uri().path());
    let kept = cache::asks_kept_only(req.headers());
    let (mut res, before) = cache::stamped(cache::kept_only_if(kept, next.run(req))).await;
    if before {
        res.headers_mut().insert(
            header::HeaderName::from_static(cache::BEFORE_WRITE),
            header::HeaderValue::from_static("1"),
        );
    }
    if write && res.status().is_success() {
        s.live.clear();
        s.home.clear();
        s.watch.clear();
        s.inbox.clear();
        s.dropped.clear();
        s.steps.clear();
        projects::GATHERED.clear();
        projects::written();
        board::clear();
        sprints::clear();
    }
    res
}

/// Outermost, so every body leaves compressed: Cloudflare compresses off the LAN, and nothing
/// did on it. SSE, images, fonts (woff2 is compressed already) and bodies under 32 bytes go as
/// they are.
fn compression() -> CompressionLayer<impl Predicate> {
    CompressionLayer::new()
        .compress_when(DefaultPredicate::new().and(NotForContentType::const_new("font/")))
}

async fn collect() -> Vec<agent::Agent> {
    tokio::task::spawn_blocking(agent::collect)
        .await
        .unwrap_or_default()
}

/// A failed call to a pane or a host, as the error the page shows.
fn pane_err(host: Option<&str>, e: remote::Failed) -> (StatusCode, String) {
    match (e, host) {
        // ssh names an address, not the host.
        (remote::Failed::Unreachable(why), Some(h)) if !why.contains(h) => {
            bad(StatusCode::BAD_GATEWAY, format!("{h}: {why}"))
        }
        (remote::Failed::Unreachable(why), _) => bad(StatusCode::BAD_GATEWAY, why),
        (remote::Failed::Exit(c, why), Some(h)) => {
            bad(StatusCode::BAD_GATEWAY, format!("on {h}, exit {c}: {why}"))
        }
        (remote::Failed::Exit(_, why), None) => bad(StatusCode::BAD_GATEWAY, why),
    }
}

/// The live agent behind a target, here or on the fleet worker a `<host>@...` target names. Only
/// targets that are agents right now are accepted, so the API cannot be pointed at an arbitrary
/// tmux pane. A worker's is read from the snapshot the minute record publishes, never over ssh.
async fn find(target: &str) -> ApiResult<remote::Live> {
    let gone = || bad(StatusCode::NOT_FOUND, format!("no live agent at {target}"));
    if let Some((host, _)) = session_table::split_worker(target) {
        return remote::find(&boards::worker_panel(), target)
            .await
            .map_err(|e| pane_err(Some(host), e))?
            .ok_or_else(gone);
    }
    collect()
        .await
        .into_iter()
        .find(|a| a.target == target)
        .map(|a| remote::Live {
            host: None,
            pane: a.pane,
        })
        .ok_or_else(gone)
}

/// A live or parked session behind a target, for reading its transcript.
async fn find_any(target: &str) -> ApiResult<agent::Agent> {
    let t = target.to_string();
    tokio::task::spawn_blocking(move || agent::collect_all().into_iter().find(|a| a.target == t))
        .await
        .ok()
        .flatten()
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, format!("no session at {target}")))
}

/// The sidebar every page draws first, from memory: a session event outdates the read of the
/// sessions, and it is refreshed behind the answer. The queue items in each pane are joined on
/// each request from the queue's own kept read, so a queue change shows without a new read.
async fn agents(State(s): State<Shared>) -> Response {
    let (live, items) = tokio::join!(s.live.get((), Live::read), s.queue.active());
    // The build clones and serializes every session, so it runs off the async workers.
    let body = match live {
        Ok(l) => cache::off(move || agents_body(&l, &items)).await,
        Err(e) => Err(e),
    }
    .unwrap_or_else(|_| Bytes::from_static(b"[]"));
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// `/api/agents`' body: the sessions with their queue items, then the workers' rows.
fn agents_body(live: &Live, items: &[hub_core::queue::Item]) -> Bytes {
    serde_json::to_vec(&live.sidebar(items)).map_or_else(|_| Bytes::from_static(b"[]"), Bytes::from)
}

#[derive(Deserialize)]
struct PageQuery {
    t: String,
    before: Option<u64>,
    after: Option<u64>,
    limit: Option<usize>,
}

async fn transcript_page(
    State(s): State<Shared>,
    Query(q): Query<PageQuery>,
) -> ApiResult<Response> {
    let want = transcript::Want {
        before: q.before,
        after: q.after,
        limit: q.limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX),
    };
    let Ok(agent) = find_any(&q.t).await else {
        return ended_page(&s, &q.t, want).await;
    };
    let path = agent
        .jsonl
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, "agent has no transcript yet"))?;
    let page =
        tokio::task::spawn_blocking(move || transcript::page(&path, transcript::parse_line, want))
            .await
            .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
            .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(page).into_response())
}

/// What this machine keeps of session `id`; the error is a log here that cannot be read.
async fn kept_here(id: &str, want: transcript::Want) -> ApiResult<Option<Response>> {
    let id = id.to_string();
    let page = tokio::task::spawn_blocking(move || conversation::of(&id, want))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(page.map(|p| Json(p).into_response()))
}

/// A session on no pane: what its harness kept of it, here or on the machine that ran it. A 404 when
/// none kept anything, naming each machine that could not say; a log here that cannot be read is a 500.
async fn ended_page(s: &Shared, t: &str, want: transcript::Want) -> ApiResult<Response> {
    let mut here = kept_here(t, want).await;
    if let Ok(Some(page)) = here {
        return Ok(page);
    }
    // Named by its item, it is under another id. The table is read only now: a session kept here
    // under its own id does not wait for it.
    let named = s.session_table.session_id(s, t).await;
    let id = named
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, format!("{t} records no session")))?;
    if id != t {
        here = kept_here(&id, want).await;
        if let Ok(Some(page)) = here {
            return Ok(page);
        }
    }
    let (page, unread) = remote::ended_page(&id, want).await;
    if let Some(body) = page {
        return Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response());
    }
    here?;
    let mut why = format!("no machine keeps a conversation of {id}");
    if !unread.is_empty() {
        why += &format!("; not read: {}", unread.join("; "));
    }
    Err(bad(StatusCode::NOT_FOUND, why))
}

#[derive(Deserialize)]
struct TargetQuery {
    t: String,
}

async fn screen(Query(q): Query<TargetQuery>) -> ApiResult<String> {
    let live = find(&q.t).await?;
    live.capture(SCREEN_LINES)
        .await
        .map_err(|e| pane_err(live.host.as_deref(), e))
}

/// The account names a move can pick (`hub_core::session_actions::options`); the session rows
/// themselves are the action table's, run through `POST /api/action/{name}`.
async fn session_options() -> Json<actions::Options> {
    Json(actions::options())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendBody {
    /// The session to type into. Defaulted so a body with none reaches `send`, which says what is
    /// missing, in place of serde's "missing field" 422.
    #[serde(default)]
    t: String,
    #[serde(default)]
    text: String,
    /// Press Enter after the text. Defaults to true; ignored when `text` is empty.
    submit: Option<bool>,
    key: Option<String>,
}

async fn send(Json(b): Json<SendBody>) -> ApiResult<StatusCode> {
    if b.t.trim().is_empty() {
        return Err(bad(
            StatusCode::BAD_REQUEST,
            "send needs t, the session to type into",
        ));
    }
    if let Some(k) = b.key.as_deref() {
        if !KEYS.contains(&k) {
            return Err(bad(
                StatusCode::BAD_REQUEST,
                format!("key not allowed: {k}"),
            ));
        }
    }
    if b.text.is_empty() && b.key.is_none() {
        return Err(bad(StatusCode::BAD_REQUEST, "nothing to send"));
    }
    let text = cli::plain_text(&b.text, MAX_SEND)
        .ok_or_else(|| bad(StatusCode::BAD_REQUEST, "text is plain lines, under 64 KB"))?;
    let not_taken = || {
        bad(
            StatusCode::CONFLICT,
            "the session did not take the Enter; the text is in its input box",
        )
    };
    let live = find(&b.t).await?;
    // agent-panel send owns typing into a pane: the bracketed paste, waiting for it to be drawn
    // before Enter, and the check that the Enter was taken. tmux sends the key.
    let taken = live
        .send(&text, b.submit.unwrap_or(true), b.key.as_deref())
        .await
        .map_err(|e| pane_err(live.host.as_deref(), e))?;
    if taken {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(not_taken())
    }
}

async fn watch_board(State(s): State<Shared>) -> ApiResult<Response> {
    let read = s
        .watch
        .get_if((), read_watch, |(_, keep)| *keep)
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], read.0.clone()).into_response())
}

/// `/api/watch`'s body, and whether it may be kept: one that did not serialize is served, never
/// kept. Blocking: the fleet state read runs it.
fn read_watch() -> (Bytes, bool) {
    let watch = boards::watch(
        &boards::fleet_state(),
        &boards::shepherd_dir().join("watch.log"),
        &actions::System,
    );
    match serde_json::to_vec(&watch) {
        Ok(b) => (Bytes::from(b), true),
        Err(e) => {
            eprintln!("agent-web: watch: {e}");
            (
                Bytes::from_static(br#"{"state":null,"transitions":[]}"#),
                false,
            )
        }
    }
}

#[derive(Deserialize)]
struct LogQuery {
    date: Option<String>,
}

/// Log's Day: `hub_core::day`'s sections for the URL's day (or the latest) and the history
/// charts, as `page`, with the days either side of it and the latest, so the stepper asks for
/// nothing else.
async fn log_day(Query(q): Query<LogQuery>) -> ApiResult<Json<serde_json::Value>> {
    if q.date.as_deref().is_some_and(|d| !boards::is_day(d)) {
        return Err(bad(StatusCode::BAD_REQUEST, "date is YYYY-MM-DD"));
    }
    tokio::task::spawn_blocking(move || {
        let dir = boards::daylog_dir();
        let rec = boards::record(&dir, q.date.as_deref());
        if q.date.is_some() && rec.is_none() {
            return None;
        }
        let days = boards::days(&dir);
        let date = rec
            .as_ref()
            .and_then(|r| r["date"].as_str())
            .unwrap_or("")
            .to_string();
        let at = days.iter().position(|d| *d == date);
        let near = |i: Option<usize>| i.and_then(|i| days.get(i)).cloned();
        let grid = boards::merges_by_hour(
            rec.as_ref().unwrap_or(&serde_json::Value::Null),
            &chrono::Local,
        );
        let mut page = hub_core::day::day(rec.as_ref(), &grid, chrono::Local::now().timestamp());
        page.extend(hub_core::day::history(
            &boards::history(&dir, hub_core::day::CHART_DAYS),
            &date,
        ));
        Some(serde_json::json!({
            "date": date,
            "prev": near(at.and_then(|i| i.checked_sub(1))),
            "next": near(at.map(|i| i + 1)),
            "latest": days.last(),
            "page": page,
        }))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map(Json)
    .ok_or_else(|| bad(StatusCode::NOT_FOUND, "no day-log record for that day"))
}

#[derive(Deserialize)]
struct ChangesQuery {
    #[serde(default)]
    noisy: String,
}

/// Log's Changes: `hub_core::changes::feed` over watch.log's last lines, as `page`.
async fn log_changes(Query(q): Query<ChangesQuery>) -> ApiResult<Json<serde_json::Value>> {
    let noisy = q.noisy == "1";
    tokio::task::spawn_blocking(move || {
        let all = boards::transitions(&boards::shepherd_dir().join("watch.log"));
        let now = chrono::Local::now().naive_local();
        let kept = hub_core::changes::kept(&all, noisy, now);
        let today = now.date().to_string();
        let vocab = hub_core::vocab::Vocab::read();
        let sec = hub_core::changes::feed(&kept, noisy, &today, &vocab);
        serde_json::json!({ "page": [sec] })
    })
    .await
    .map(Json)
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// `/api/home`'s view keys, the ones the page keeps in its URL. Two tables share Home, so Needs
/// you's are n-prefixed (`nq`, `ns`, `nsort`, `ndir`, `npg`) and Proposals keeps the plain ones.
/// `nopen` is the Needs you rows the page has open, `<kind>:<id>` joined by commas.
#[derive(Deserialize, Default)]
#[serde(default)]
struct HomeQuery {
    #[serde(flatten)]
    proposals: proposals::ViewQuery,
    #[serde(rename = "nq")]
    q: String,
    #[serde(rename = "ns")]
    s: String,
    #[serde(rename = "nsort")]
    sort: String,
    #[serde(rename = "ndir")]
    dir: String,
    npg: String,
    nopen: String,
}

/// Home's own fields, the answer cards read (`needs` and `proposals` cut to the rows drawn), and
/// the page both hubs draw (`home_view`): what could not be read, Needs you, Decide and Proposals.
#[derive(Serialize)]
struct HomeShown {
    #[serde(flatten)]
    home: Home,
    page: Vec<hub_core::view::Section>,
}

/// The view narrows `needs` here and nowhere else: `build` and everything else that reads Home
/// (the TUI's counts, waybar, the phone) keep the whole list, and so do the totals. Home is a
/// glance: no other tab lists every need, so Needs you sends a page of `SHOWN` rows.
fn home_shown(mut home: Home, q: &HomeQuery) -> HomeShown {
    use hub_core::home::SHOWN;
    use hub_core::home_view;
    let now = hub_core::jobs::now();
    let view = View::new::<Need>(&q.q, &q.s, &q.sort, &q.dir);
    let (mut rows, mut table) = view.summary(&home.needs);
    // An open row a rerank moved off this page stays under it, so an answer being typed never
    // leaves the page.
    let open: Vec<&str> = q.nopen.split(',').filter(|k| !k.is_empty()).collect();
    let all = if open.is_empty() {
        Vec::new()
    } else {
        rows.clone()
    };
    table::page(&mut rows, &mut table, q.npg.parse().unwrap_or(1), SHOWN);
    let moved: Vec<&Need> = all
        .into_iter()
        .filter(|n| open.contains(&n.key().as_str()))
        .filter(|n| !rows.iter().any(|r| std::ptr::eq(*r, *n)))
        .collect();
    if !moved.is_empty() {
        rows.extend(moved);
        table.links = table::links(&rows);
    }
    let props = proposals::rows(&home, &q.proposals, now);
    let page = [
        Some(home_view::errors(&home.errors)),
        Some(home_view::needs(&rows, table, 0, now)),
        home_view::decide(&home.decisions, now),
        Some(props.section),
    ];
    home.needs = rows.into_iter().cloned().collect();
    home.proposals = props.proposals;
    HomeShown {
        home,
        page: page.into_iter().flatten().collect(),
    }
}

/// The Home tab: hub_core::home over the fleet state (asks read live), the queue and the cached
/// Prometheus answer, the same join the hub TUI's Home draws.
async fn home_board(
    State(s): State<Shared>,
    Query(q): Query<HomeQuery>,
) -> ApiResult<Json<HomeShown>> {
    let home = home_read(&s)
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(home_shown((*home).clone(), &q)))
}

/// How many rows Needs you lists and where they are answered (`Home::waiting`): the one count the
/// sidebar badge, the Queue and Log show. A failed read is a 502 the badge says, never a 0.
async fn home_waiting(State(s): State<Shared>) -> ApiResult<Json<hub_core::home::Waiting>> {
    home_read(&s)
        .await
        .map(|h| Json(h.waiting()))
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// The Overview's vitals: `hub_core::vitals` over the cached infra read, which Home used to carry
/// as its own section; a Prometheus that did not answer is a 502 the page says, never a blank.
async fn vitals_board(State(s): State<Shared>) -> ApiResult<Json<serde_json::Value>> {
    let infra = s.infra.infra().await;
    if !infra.ok {
        let why = infra.error.as_ref().map_or("did not answer", |e| e.full());
        return Err(bad(StatusCode::BAD_GATEWAY, format!("Prometheus: {why}")));
    }
    Ok(Json(serde_json::json!({
        "vitals": hub_core::vitals::read(&infra),
        "grafana": hub_core::infra::grafana(),
    })))
}

/// The kblab Overview's Directory (`hub_core::sites::List::directory`) from the site list in use,
/// the last good one while a read fails, as one shared table under the view keys (q, s, sort,
/// dir); a 503 saying why when there is none.
async fn directory(
    State(s): State<Shared>,
    Query(v): Query<infra::ViewQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    match s.sites.current() {
        Some(list) => {
            let d = list.directory();
            let key = |k: &str| v.get(k).map_or("", String::as_str);
            let view =
                View::new::<hub_core::sites::DirHost>(key("q"), key("s"), key("sort"), key("dir"));
            let (rows, mut table) = view.summary(&d.rows);
            table.links = table::links(&rows);
            Ok(Json(serde_json::json!({
                "rows": rows,
                "skipped": d.skipped,
                "unlisted": d.unlisted,
                "table": table,
            })))
        }
        None if s.sites.configured() => Err(bad(
            StatusCode::SERVICE_UNAVAILABLE,
            "The site list has not been read yet, so there is no Directory.",
        )),
        None => Err(bad(
            StatusCode::SERVICE_UNAVAILABLE,
            "This agent-web has no site list set, so there is no Directory.",
        )),
    }
}

/// Home as `/api/home` builds it, before a view narrows it; the widget counts its needs too. The
/// build is kept while each read under it is the same one (`cards::home_from`).
async fn home_read(s: &Shared) -> Result<Arc<Home>, String> {
    home_built(s).await.map(|(home, _)| home)
}

/// Home and the reads it was built from.
async fn home_built(s: &Shared) -> Result<(Arc<Home>, cards::HomeReads), String> {
    let (infra, queue, parts, feed) = tokio::join!(
        s.infra.answer(),
        s.queue.reads(),
        s.home.get((), HomeParts::read),
        board::kept()
    );
    cards::home_from(&cards::API_HOME, parts, feed, Ok(queue), Ok(infra)).await
}

/// Home with the state and queue it was built from, for a reader that joins more onto them (the
/// briefing), so none of them reads twice.
async fn home_inputs(
    s: Shared,
) -> Result<(Home, serde_json::Value, hub_core::queue::Queue), String> {
    let (home, reads) = home_built(&s).await?;
    cache::off(move || {
        let queue = reads.queue.queue();
        ((*home).clone(), reads.parts.state.clone(), queue)
    })
    .await
}

/// Home's reads that no other tab keeps: the fleet state with its live asks and the open
/// proposals. `home_read` joins them with the queue, infra and board caches on each request, so
/// Home is as fresh as the freshest of them and never caches another cache.
#[derive(Serialize, Deserialize)]
struct HomeParts {
    state: serde_json::Value,
    open: Result<Vec<hub_core::proposals::Proposal>, String>,
}

impl HomeParts {
    fn read() -> Self {
        HomeParts {
            state: boards::state(&boards::fleet_state(), &actions::System),
            open: hub_core::proposals::read(&actions::System),
        }
    }
}

/// The one cache of Home's parts, as the server and its tests build it.
fn home_cache(
    events: tokio::sync::broadcast::Receiver<String>,
) -> cache::EventCache<HomeParts, HOME_SECS> {
    cache::EventCache::new(events, &HOME_KINDS, "home")
        .at_most_every(HOME_EVERY)
        .never_older_than(HOME_MAX_AGE)
}

/// A run finishing outdates the builds read; when its refresh lands, the tab's newest run is a
/// new key whose first read downloads its results (5.5 to 5.9 s on 2026-11-19, `agent-web-slow`).
/// Read it here, behind the event, so no visitor waits on it.
async fn keep_tests(s: Shared, mut events: tokio::sync::broadcast::Receiver<String>) {
    use tokio::sync::broadcast::error::RecvError;
    loop {
        match events.recv().await {
            Ok(msg) if cache::is_ready(&msg, "builds") => {
                suites::keep_newest(s.queue.items().await).await
            }
            Ok(_) | Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => break,
        }
    }
}

/// Home's "Since last night" (briefing.rs): the briefing's areas that are not ok since last night.
async fn briefing_night(State(s): State<Shared>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.briefing.get(home_inputs(s.clone())).await,
    )
        .into_response()
}

async fn infra_board(State(s): State<Shared>, Query(q): Query<infra::ViewQuery>) -> Response {
    // The CI runs that failed in 24h, the CI section's warn line: the same count Runs shows.
    let failed = async {
        let b = builds::current(s.queue.items().await).await.ok()?;
        Some(b.counts.recent_red)
    };
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.infra.get(q, failed).await,
    )
        .into_response()
}

#[derive(Deserialize)]
struct MachineQuery {
    host: String,
    /// Its tables' view keys (`hub_core::infra::page::MACHINE_TABLES`).
    #[serde(flatten)]
    view: infra::ViewQuery,
}

/// One machine's page, read only when `#infra/machines/<host>` opens. An unknown name is a 404.
async fn infra_machine(
    State(s): State<Shared>,
    Query(q): Query<MachineQuery>,
) -> ApiResult<Response> {
    let json = s.machines.machine(s.clone(), q.host, q.view).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

/// One app's status page, read only when `#releases/apps/<app>` opens, its incidents under the
/// view the page's `ri` keys ask for. An unknown name is a 404.
async fn releases_app(
    State(s): State<Shared>,
    Query(q): Query<infra::ViewQuery>,
) -> ApiResult<Response> {
    let app = q.get("app").cloned().unwrap_or_default();
    if app.is_empty() {
        return Err(bad(StatusCode::BAD_REQUEST, "an app is required"));
    }
    let json = s.apps.app(app, q).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

#[derive(Deserialize)]
struct PoolQuery {
    name: String,
    /// Its tables' view keys (`hub_core::infra::page::POOL_TABLES`).
    #[serde(flatten)]
    view: infra::ViewQuery,
}

/// One pool's page, read only when `#infra/pools/<pool>` opens. An unknown name is a 404.
async fn infra_pool(State(s): State<Shared>, Query(q): Query<PoolQuery>) -> ApiResult<Response> {
    let json = s.pools.pool(s.clone(), q.name, q.view).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

/// The reads that head the front pages: the Overview's vitals, sections and Directory.
fn head_routes() -> Router<Shared> {
    Router::new()
        .route("/api/vitals", get(vitals_board))
        .route("/api/overview", get(cards::overview))
        .route("/api/directory", get(directory))
}

async fn fleet_board(State(s): State<Shared>, Query(q): Query<fleet::FleetQuery>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        fleet::get(s, q).await,
    )
        .into_response()
}

async fn fleet_runner(
    State(s): State<Shared>,
    Query(q): Query<fleet::RunnerQuery>,
) -> ApiResult<Response> {
    let json = fleet::runner(s, q)
        .await
        .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

async fn jobs_list(State(s): State<Shared>, Query(q): Query<jobs::JobsQuery>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.jobs.get(q).await,
    )
        .into_response()
}

async fn releases_list(State(s): State<Shared>, Query(q): Query<infra::ViewQuery>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        releases::get(q.into(), s.queue.items().await).await,
    )
        .into_response()
}

/// One release's page (`hub_core::release_page`), read when `#releases/apps/<app>/<version>` opens.
async fn releases_release(State(s): State<Shared>, Query(q): Query<infra::ViewQuery>) -> Response {
    match releases::release(q, s.queue.items().await).await {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(e) => e.into_response(),
    }
}

/// One version's page (`hub_core::version_page`), read when `#releases/versions/<project>/<version>` opens.
async fn releases_version(State(s): State<Shared>, Query(q): Query<infra::ViewQuery>) -> Response {
    match releases::version(q, s.queue.items().await).await {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(e) => e.into_response(),
    }
}

/// Releases > Timeline's lanes (`hub_core::lanes`).
async fn releases_lanes(
    State(s): State<Shared>,
    Query(q): Query<releases::LanesQuery>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        releases::lanes(q, s.queue.items().await).await,
    )
        .into_response()
}

async fn builds_list(State(s): State<Shared>, Query(q): Query<builds::Query>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        builds::get(q, s.queue.items().await).await,
    )
        .into_response()
}

/// The run is named by its ledger key, never by a URL or a path.
async fn build_log(Query(key): Query<hub_core::builds::RunKey>) -> ApiResult<Response> {
    let text = builds::log(key)
        .await
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

/// The opened run's header, jobs and steps, its jobs cut to the view keys under `j` (`builds::JOBS_PRE`).
async fn build_detail(
    State(s): State<Shared>,
    Query(key): Query<hub_core::builds::RunKey>,
    Query(view): Query<std::collections::HashMap<String, String>>,
) -> ApiResult<Response> {
    let keys = hub_core::table::Keys::of(&view, builds::JOBS_PRE);
    let body = builds::detail(
        key,
        keys.view::<hub_core::run_detail::JobRow>(),
        keys.page(),
        s.queue.items().await,
    )
    .await
    .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

/// A job of an opened run, named by the run's key and the job's id (it must be one of that run's).
#[derive(serde::Deserialize)]
struct BuildJobLogQuery {
    forge: String,
    repo: String,
    run: u64,
    attempt: u32,
    job: u64,
}

async fn build_job_log(
    State(s): State<Shared>,
    Query(q): Query<BuildJobLogQuery>,
) -> ApiResult<Response> {
    let key = hub_core::builds::RunKey {
        forge: q.forge,
        repo: q.repo,
        id: q.run,
        attempt: q.attempt,
    };
    let text = builds::job_log(key, q.job, s.queue.items().await)
        .await
        .map_err(|e| match e {
            hub_core::builds::JobLogError::Refused(m) => bad(StatusCode::NOT_FOUND, m),
            hub_core::builds::JobLogError::Upstream(m) => bad(StatusCode::BAD_GATEWAY, m),
        })?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

async fn tests_list(State(s): State<Shared>, Query(q): Query<suites::Query>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        suites::get(q, s.queue.items().await).await,
    )
        .into_response()
}

async fn pipelines_list(State(s): State<Shared>, Query(q): Query<pipelines::Query>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        pipelines::get(q, s.queue.items().await).await,
    )
        .into_response()
}

/// The pipeline `q` names, its last runs cut to the view keys under `lr` (`pipelines::RUNS_PRE`).
async fn pipelines_detail(
    State(s): State<Shared>,
    Query(q): Query<pipelines::DetailQuery>,
    Query(view): Query<std::collections::HashMap<String, String>>,
) -> ApiResult<Response> {
    let keys = hub_core::table::Keys::of(&view, pipelines::RUNS_PRE);
    let body = pipelines::detail(
        q,
        keys.view::<hub_core::pipelines::DetailRun>(),
        keys.page(),
        s.queue.items().await,
    )
    .await
    .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

/// A suite is named by its run and its place in that run's results, never by a path.
async fn tests_cases(
    State(s): State<Shared>,
    Query(q): Query<suites::CasesQuery>,
) -> ApiResult<Response> {
    let body = suites::cases(q, s.queue.items().await)
        .await
        .map_err(|(code, e)| bad(code, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

async fn schedules_list(State(s): State<Shared>, Query(q): Query<schedules::Query>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.schedules.get(&s.alerts, q).await,
    )
        .into_response()
}

async fn sessions_table(
    State(s): State<Shared>,
    Query(q): Query<sessions::TableQuery>,
) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.session_table.table(&s, q).await,
    )
        .into_response()
}

async fn sessions_page(
    State(s): State<Shared>,
    Query(q): Query<TargetQuery>,
) -> ApiResult<Json<serde_json::Value>> {
    let page = s
        .session_table
        .page(&s, q.t)
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let page = (*page)
        .as_ref()
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, "no such session"))?;
    Ok(Json(serde_json::json!(page)))
}

async fn sessions_capacity(State(s): State<Shared>) -> ApiResult<Json<serde_json::Value>> {
    let got = s
        .session_table
        .capacity()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(serde_json::json!(&*got)))
}

#[derive(Deserialize)]
struct JobLogQuery {
    #[serde(rename = "ref")]
    log: String,
}

async fn job_log(Query(q): Query<JobLogQuery>) -> ApiResult<Response> {
    let text = jobs::log(q.log)
        .await
        .map_err(|e| bad(StatusCode::BAD_REQUEST, e))?
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

#[derive(Deserialize)]
struct StaticQuery {
    v: Option<String>,
}

async fn static_file(UrlPath(name): UrlPath<String>, Query(q): Query<StaticQuery>) -> Response {
    assets::file(&name, q.v.as_deref())
}

async fn events_stream(
    State(s): State<Shared>,
) -> Sse<impl Stream<Item = Result<SseEvent, Infallible>>> {
    // Each page first learns whether live updates are on, then gets the changes.
    let off = live_msg(&s.watch_off.lock().unwrap_or_else(|e| e.into_inner()));
    let changes = BroadcastStream::new(s.events.subscribe()).map(|m| {
        // A lagged receiver skipped messages; tell the page to refetch everything.
        m.unwrap_or_else(|_| RESYNC_EVENT.to_string())
    });
    // A stop ends the stream, so the drain is not held open by a page that is only listening.
    let stream = until_stopped(tokio_stream::once(off).chain(changes), s.stopping.clone())
        .map(|data| Ok(SseEvent::default().data(data)));
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[cfg(test)]
mod tests;
