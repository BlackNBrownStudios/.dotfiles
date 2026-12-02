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

mod alerts;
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
use departments::get_project as project_departments;
mod epics;
mod feed;
mod fleet;
mod focus;
mod infra;
mod intake;
mod jobs;
mod outbox;
mod outcomes;
mod phone;
mod pipelines;
mod projects;
mod proposals;
mod push;
mod queue;
mod releases;
mod remote;
mod reports;
mod reqlog;
mod schedules;
mod sessions;
mod settings;
mod setup;
mod shepherd;
mod signin;
mod sites;
mod sprints;
mod stack;
mod stages;
mod suites;
mod widget;
mod worklog;

use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use agent_core::paths::{JSON, JSONL, MD};
use agent_core::{agent, parked, session};
use anyhow::Result;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event as SseEvent, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hub_core::action_table::{self, Args, Ctx};
use hub_core::home::{Home, Need};
use hub_core::session_actions::{self as actions, Action};
use hub_core::session_table::{self, Live};
use hub_core::table::{self, Summary, View};
use hub_core::{boards, transcript};
use notify::{EventKind, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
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
/// The most text one ask answer takes; agent-ask flattens it to one line.
const MAX_ANSWER: usize = 8 * 1024;

struct AppState {
    oauth: auth::OAuth,
    sessions: auth::Sessions,
    /// The kblab sites and which host serves each (`sites`); none means every tab on every host.
    sites: Arc<sites::Sites>,
    events: broadcast::Sender<String>,
    /// True once the server is stopping: each live-update stream ends, so the drain finishes.
    stopping: watch::Receiver<bool>,
    /// The paths agent-web could not watch, so changes there reach no page until a retry works.
    watch_off: WatchOff,
    infra: infra::Cache,
    machines: infra::Pages,
    pools: infra::Pages,
    /// `#releases/apps/<app>`'s read (`hub_core::app_status`).
    apps: infra::Pages,
    alerts: alerts::Cache,
    jobs: jobs::Cache,
    actions: feed::Cache,
    work: worklog::Cache,
    intake: intake::Cache,
    schedules: schedules::Cache,
    stack: stack::Cache,
    session_table: sessions::Cache,
    briefing: briefing::Cache,
    queue: queue::Cache,
    /// judge-eval's answer, which Runners, Log Judges and a judge's runner page read (`fleet.rs`).
    fleet: fleet::Cache,
    /// `fleet-shepherd stats`, which Log's Rundowns and Sessions' Shepherd read (`shepherd.rs`).
    shepherd: shepherd::Cache,
    /// The one read of the sessions, which `/api/agents` (the sidebar every page draws first) and the Sessions table share.
    live: cache::EventCache<Live, AGENTS_SECS>,
    /// Home's own reads (`HomeParts`), joined with the queue and infra caches per request.
    home: cache::EventCache<HomeParts, HOME_SECS>,
    /// Wakes the Tilecast push sender (`push::run`).
    push: push::Pusher,
    /// What `/api/phone*` reads from the environment: the HA token, and the `notes` it runs.
    phone: phone::Config,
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
/// The board (`notes board`) pushes no event, so Home's parts are not kept past this.
const HOME_SECS: u64 = 30;
/// The Watch tab's sources: the fleet state and shepherd log (`classify`), and asks.
const WATCH_KINDS: [&str; 2] = ["watch", "asks"];
/// A session's status in the fleet state moves without an event too, so not kept past this.
const WATCH_SECS: u64 = 15;
type ApiResult<T> = Result<T, (StatusCode, String)>;

fn bad(code: StatusCode, msg: impl Into<String>) -> (StatusCode, String) {
    (code, msg.into())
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
        sites,
        phone,
        actions: feed::Cache::new(events.subscribe()),
        work: worklog::Cache::new(events.subscribe()),
        intake: intake::Cache::new(events.subscribe()),
        alerts: alerts::Cache::new(events.subscribe()),
        queue: queue::Cache::new(&events),
        fleet: fleet::Cache::new(events.subscribe()),
        shepherd: shepherd::Cache::new(events.subscribe()),
        live: cache::EventCache::new(events.subscribe(), &AGENTS_KINDS, "agents"),
        home: cache::EventCache::new(events.subscribe(), &HOME_KINDS, "home"),
        watch: cache::EventCache::new(events.subscribe(), &WATCH_KINDS, "watch"),
        events,
        watch_off,
        infra: infra::Cache::default(),
        machines: infra::Pages::new("machine-page"),
        pools: infra::Pages::new("pool-page"),
        apps: infra::Pages::new("app-page"),
        jobs: jobs::Cache::default(),
        schedules: schedules::Cache::default(),
        stack: stack::Cache::default(),
        session_table: sessions::Cache::default(),
        briefing: briefing::Cache::default(),
        push: push::Pusher::default(),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let oauth = auth::OAuth::load()?;
    let sessions = auth::Sessions::load();
    // Read before it serves, so the Host allowlist is in force from the first request; a failed
    // read leaves the last good copy (or none: every host serves every tab, as before the split).
    let sites = Arc::new(sites::Sites::load(
        std::env::var("AGENT_WEB_SITES_URL").ok().filter(|u| !u.trim().is_empty()),
        oauth.scheme(),
        auth::config_dir().join("sites.json"),
    ));
    sites.read().await;
    tokio::spawn(sites.clone().run());
    // Transcripts alone write about four events a second; a cache read less often than the
    // channel holds takes a lag as a change and reads again, so it holds about a quarter hour.
    let (events, _) = broadcast::channel(EVENT_BACKLOG);
    cache::announce_to(events.clone());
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

/// The Log tab's per-record routes: one read-only table over each record.
fn log_routes() -> Router<Shared> {
    Router::new()
        .route("/api/log/work", get(worklog::get))
        .route("/api/log/intake", get(intake::get))
}

/// Every route, behind the layers each one needs.
fn router(state: Shared) -> Router {
    let api = Router::new()
        .route("/api/agents", get(agents))
        .route("/api/transcript", get(transcript_page))
        .route("/api/screen", get(screen))
        .route("/api/send", post(send))
        .route("/api/session/{target}/{action}", post(session_action))
        .route("/api/session-options", get(session_options))
        .route("/api/sessions/table", get(sessions_table))
        .route("/api/sessions/page", get(sessions_page))
        .route("/api/sessions/capacity", get(sessions_capacity))
        .route("/api/asks", get(asks))
        .route("/api/asks/answer", post(answer))
        .route("/api/asks/parked", get(parked_asks))
        .route("/api/asks/park", post(park))
        .route("/api/asks/{id}/trace", get(ask_trace))
        .route("/api/asks/{id}/preview/{n}", get(ask_preview))
        .route("/api/watch", get(watch_board))
        .route("/api/log", get(log_day))
        .route("/api/log/history", get(log_history))
        .route("/api/home", get(home_board))
        .route("/api/home/waiting", get(home_waiting))
        .route("/api/home/proposals", get(proposals::list))
        .merge(head_routes())
        .route("/api/briefing", get(briefing_night))
        .route("/api/proposals/accept", post(proposals::accept))
        .route("/api/proposals/reject", post(proposals::reject))
        .route("/api/infra", get(infra_board))
        .route("/api/infra/machine", get(infra_machine))
        .route("/api/infra/pool", get(infra_pool))
        .route("/api/fleet", get(fleet_board))
        .route("/api/fleet/runner", get(fleet_runner))
        .route("/api/flow", get(flow_strip))
        .route("/api/jobs", get(jobs_list))
        .route("/api/jobs/log", get(job_log))
        .route("/api/schedules", get(schedules_list))
        .route("/api/stack", get(stack_list))
        .route("/api/stack/flow", get(stack_flow))
        .route("/api/stack/flow.svg", get(stack_flow_svg))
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
        .route("/api/board", get(board::feed).post(board::write))
        .route("/api/sprints", get(sprints::get))
        .route("/api/sprints/page", get(sprints::page))
        .route("/api/sprints/across", get(sprints::across))
        .route("/api/deliverables", get(deliverables::get))
        .route("/api/stages", get(stages::get))
        .route("/api/stages/requirements", get(stages::get_requirements))
        .route("/api/projects", get(projects::get))
        .route("/api/projects/prio", post(projects::set_prio))
        .route("/api/projects/{name}/page", get(projects::page))
        .route("/api/projects/{name}/departments", get(project_departments))
        .route("/api/coverage", get(departments::get))
        .route("/api/focus", get(focus::get).put(focus::save))
        .route("/api/reports", get(reports::get))
        .route("/api/reports/read", post(reports::read))
        .route("/api/queue", get(queue::list).post(queue::add))
        .route("/api/queue/cancel", post(queue::cancel))
        .route("/api/queue/bump", post(queue::bump))
        .merge(settings::routes().merge(action::routes()))
        .merge(outbox::routes())
        .route("/api/queue/projects", get(queue::projects))
        .route("/api/queue/stats", get(queue::stats))
        .route("/api/queue/candidates", get(queue::candidates))
        .route("/api/queue/history", get(queue::history))
        .route("/api/shepherd", get(shepherd::get))
        .route("/api/outcomes", get(outcomes::ranked))
        .route("/api/outcomes/card", get(outcomes::card))
        .route("/api/alerts", get(alerts_board))
        .route("/api/costs", get(costs::get))
        .route("/api/actions", get(feed::get))
        .merge(log_routes())
        .route("/api/events", get(events_stream))
        .layer(middleware::from_fn_with_state(state.clone(), wrote))
        .layer(middleware::from_fn_with_state(state.clone(), require_auth));

    let app = Router::new()
        .route("/", get(signin::index))
        .route("/login", get(signin::login))
        .route("/login/key", post(signin::login_key))
        .route("/oauth/callback", get(signin::callback))
        .route("/logout", post(signin::logout))
        .route("/healthz", get(|| async { "ok" }))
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
        .route("/widget/setup/new-key", post(setup::new_key))
        .merge(api.merge(phone_routes(&state)));
    guard_writes(app, state.oauth.base())
        .layer(middleware::from_fn_with_state(state.clone(), by_host))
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
    tokio::select! {
        r = serve => r,
        _ = async {
            let _ = stopped.wait_for(|s| *s).await;
            tokio::time::sleep(drain).await;
        } => {
            eprintln!("agent-web: stopped with requests still in flight after {drain:?}");
            Ok(())
        }
    }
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
    auth::cookie(cookie_header(headers), auth::SESSION_COOKIE).and_then(|id| s.sessions.user(id))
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

/// The write guards every route sits behind: `same_origin`, and a body limit pinned to the
/// audit buffer's (axum's own default is the same 2 MiB; this keeps the two one constant). The
/// one place they are mounted, so the tests that drive this prove what `router` serves.
fn guard_writes<S: Clone + Send + Sync + 'static>(app: Router<S>, base: &str) -> Router<S> {
    app.layer(middleware::from_fn_with_state(
        Arc::<str>::from(base),
        same_origin,
    ))
    .layer(DefaultBodyLimit::max(audit::BODY_MAX))
}

/// The site a request is for: its base URL (`scheme://host`, built from the site list's entry the
/// Host names, never from the header) and the site's id. With no site list, or for a machine or
/// the legacy host, `origin` is `AGENT_WEB_BASE_URL` and there is no site: every tab shows.
#[derive(Clone)]
pub(crate) struct Here {
    pub origin: String,
    pub site: Option<String>,
}

/// Routes a machine calls with a key rather than a browser with a session: the probe, the widget
/// and its push, the HA token's phone list. They arrive by address (a LAN IP, the cluster), carry no
/// cookie, and open nothing without their key, so a Host the list does not name is no reason to
/// refuse them.
const MACHINE_PATHS: [&str; 4] = ["/healthz", "/widget.json", "/widget/push-", "/api/phone"];

/// Picks the site by `Host`. With a site list, a Host it does not name gets a 404 and builds
/// nothing, apart from the machine routes and the legacy `AGENT_WEB_BASE_URL` host, which keep
/// working as they did. The request carries a `Here` for the handlers below.
async fn by_host(State(s): State<Shared>, mut req: Request, next: Next) -> Response {
    let base = s.oauth.base();
    let legacy = || Here {
        origin: base.to_string(),
        site: None,
    };
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .or_else(|| req.uri().authority().map(|a| a.as_str()))
        .unwrap_or("")
        .to_string();
    let here = match s.sites.current() {
        None => legacy(),
        Some(list) => match list.site_for(&host) {
            Some(site) => Here {
                origin: list.origin(site),
                site: Some(site.id.clone()),
            },
            None if sites::host_only(&host) == sites::host_only(base_host(base)) => legacy(),
            None if MACHINE_PATHS.iter().any(|p| req.uri().path().starts_with(p)) => legacy(),
            None => return (StatusCode::NOT_FOUND, "not found").into_response(),
        },
    };
    req.extensions_mut().insert(here);
    next.run(req).await
}

/// The authority of a base URL (`https://agents.example` -> `agents.example`).
fn base_host(base: &str) -> &str {
    base.split_once("://").map_or(base, |(_, h)| h)
}

/// Every write a browser makes comes from this server's own pages. A write naming another
/// `Origin` is refused, and so is one that carries the session cookie with no `Origin` at all
/// (browsers send it on every POST, PUT and DELETE). A write with neither, the Tilecast app's
/// push register or agent-mqtt-publish's poke, carries no cookie to ride on and passes to the
/// route's own key check. SameSite=Lax already keeps the cookie off another site's POST, and every
/// `*.<domain>` host is same-site, so a sibling host's page is not stopped by it; this holds
/// without it, and covers the sign-in form, which has no cookie yet. The `Origin` must be exactly
/// the host the request is for (`Here`, from `by_host`), else `base`, the one base of a bare router.
async fn same_origin(State(base): State<Arc<str>>, req: Request, next: Next) -> Response {
    let m = req.method();
    if m == axum::http::Method::GET || m == axum::http::Method::HEAD {
        return next.run(req).await;
    }
    let base = req
        .extensions()
        .get::<Here>()
        .map_or_else(|| base.to_string(), |h| h.origin.clone());
    let h = req.headers();
    let ok = match h.get(header::ORIGIN).map(|v| v.to_str()) {
        Some(o) => o.is_ok_and(|o| o == base),
        None => auth::cookie(cookie_header(h), auth::SESSION_COOKIE).is_none(),
    };
    if ok {
        next.run(req).await
    } else {
        eprintln!(
            "agent-web: {} {} refused: origin {:?} is not {base:?}",
            m,
            req.uri().path(),
            h.get(header::ORIGIN)
        );
        (StatusCode::FORBIDDEN, "cross-origin request refused").into_response()
    }
}

/// After a write through this server (an answer, a park, a board or session action), the first
/// paint's own caches are dropped, so the page's next read waits for the fresh answer and shows
/// the write before its file event lands. A module with its own cache clears it in its handler
/// (`queue`, `epics`). Typing into a pane (`/api/send`) writes no ledger they read.
async fn wrote(State(s): State<Shared>, req: Request, next: Next) -> Response {
    let write = req.method() == axum::http::Method::POST && req.uri().path() != "/api/send";
    let res = next.run(req).await;
    if write && res.status().is_success() {
        s.live.clear();
        s.home.clear();
        s.watch.clear();
        projects::GATHERED.clear();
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

/// A failed call to a pane, as the error the page shows.
fn pane_err(host: Option<&str>, e: remote::Failed) -> (StatusCode, String) {
    match (e, host) {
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

async fn transcript_page(Query(q): Query<PageQuery>) -> ApiResult<Json<transcript::Page>> {
    let path = match find_any(&q.t).await {
        Ok(agent) => agent
            .jsonl
            .ok_or_else(|| bad(StatusCode::NOT_FOUND, "agent has no transcript yet"))?,
        // An ended session is on no pane; the registry still names its transcript.
        Err(gone) => {
            let id = q.t.clone();
            tokio::task::spawn_blocking(move || {
                session_table::transcript(&session_table::registry(), &id)
            })
            .await
            .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
            .ok_or(gone)?
        }
    };
    let limit = q.limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX);
    let page = tokio::task::spawn_blocking(move || match q.after {
        Some(after) => transcript::page_after(&path, after, limit),
        None => transcript::page_before(&path, q.before, limit),
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(page))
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionBody {
    /// The account a move resumes on.
    #[serde(default)]
    account: String,
}

/// Run one session action. `hub_core::session_actions` checks the target against the live and
/// parked sessions and the account against the accounts file, then runs the command that owns
/// the action (claude-acct, agent-queue, tmux); its stderr comes back as the error.
async fn session_action(
    State(s): State<Shared>,
    UrlPath((target, action)): UrlPath<(String, String)>,
    Json(b): Json<ActionBody>,
) -> ApiResult<Json<serde_json::Value>> {
    let act = Action::parse(&action)
        .ok_or_else(|| bad(StatusCode::BAD_REQUEST, format!("no action {action}")))?;
    let out = tokio::task::spawn_blocking(move || {
        let def = action_table::find(act.name()).ok_or("no such action")?;
        let params = Args::from([
            ("target".to_string(), target),
            ("account".to_string(), b.account),
        ]);
        // The page confirmed with the prompt the table words.
        action_table::run(&def, &params, true, &Ctx::new(&actions::System))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| bad(StatusCode::BAD_REQUEST, e))?;
    // A cancel or a stop changes a queue item, and the sidebar joins the Queue cache's items.
    s.queue.clear();
    Ok(Json(
        serde_json::json!({ "action": act.name(), "output": out }),
    ))
}

/// What the page's buttons and confirms say for each action, and the account names a move can
/// pick (`hub_core::session_actions::options`).
async fn session_options() -> Json<actions::Options> {
    Json(actions::options())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendBody {
    t: String,
    #[serde(default)]
    text: String,
    /// Press Enter after the text. Defaults to true; ignored when `text` is empty.
    submit: Option<bool>,
    key: Option<String>,
}

async fn send(Json(b): Json<SendBody>) -> ApiResult<StatusCode> {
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

/// Run `prog` with plain arguments (never a shell), `stdin` piped in when given: its stdout on
/// success, its stderr as a 400 the page shows otherwise.
async fn run_cmd(prog: &str, args: &[&str], stdin: Option<&str>) -> ApiResult<String> {
    let err = |e: std::io::Error| bad(StatusCode::INTERNAL_SERVER_ERROR, format!("{prog}: {e}"));
    let mut child = tokio::process::Command::new(prog)
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(err)?;
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(text.as_bytes()).await.map_err(err)?;
    }
    let out = child.wait_with_output().await.map_err(err)?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(bad(
            StatusCode::BAD_REQUEST,
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}

/// The asks `set` names, from the one reader (`boards::ask_list`). A failed `agent-ask` is a 502
/// the page says, never an empty list it would draw as nothing waiting.
async fn read_asks(set: boards::AskSet) -> ApiResult<Json<Vec<boards::Ask>>> {
    cache::off(move || boards::ask_list(&actions::System, set))
        .await
        .and_then(|r| r)
        .map(Json)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// What waits on the human now: a parked ask is left out until its date (agent-ask list --pending).
async fn asks() -> ApiResult<Json<Vec<boards::Ask>>> {
    read_asks(boards::AskSet::Pending).await
}

/// The parked asks, for Home's Parked fold.
async fn parked_asks() -> ApiResult<Json<Vec<boards::Ask>>> {
    read_asks(boards::AskSet::Parked).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ParkBody {
    id: String,
    /// true puts a parked ask back on the boards now.
    #[serde(default)]
    unpark: bool,
}

/// Park an ask until the revisit date agent-ask gives it from its item's priority, or unpark it.
async fn park(Json(b): Json<ParkBody>) -> ApiResult<StatusCode> {
    if !ask_id_ok(&b.id) {
        return Err(bad(StatusCode::BAD_REQUEST, "bad ask id"));
    }
    let verb = if b.unpark { "unpark" } else { "park" };
    run_cmd("agent-ask", &[verb, &b.id], None).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerBody {
    id: String,
    answer: String,
}

/// An ask id as agent-ask makes them (mktemp's letters and digits), so nothing else reaches argv.
fn ask_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// One ask's Full log (`boards::ask_trace`): its timeline and the judge's call line as worded
/// rows, and the Langfuse link. Read only when the card's Full log fold is opened.
async fn ask_trace(UrlPath(id): UrlPath<String>) -> ApiResult<Json<boards::AskTrace>> {
    if !ask_id_ok(&id) {
        return Err(bad(StatusCode::BAD_REQUEST, "bad ask id"));
    }
    cache::off(move || boards::ask_trace(&actions::System, &id))
        .await
        .and_then(|r| r)
        .map(Json)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// An ask's `n`th preview image, only one under the outbound ledger (hub-core `outbound::preview`).
async fn ask_preview(UrlPath((id, n)): UrlPath<(String, usize)>) -> ApiResult<Response> {
    if !ask_id_ok(&id) {
        return Err(bad(StatusCode::BAD_REQUEST, "bad ask id"));
    }
    let (mime, bytes) = tokio::task::spawn_blocking(move || {
        let ledger = hub_core::boards::outbound_dir();
        let (path, mime) = hub_core::outbound::preview(&boards::asks_dir(), &ledger, &id, n)?;
        std::fs::read(&path)
            .map(|b| (mime, b))
            .map_err(|e| format!("{}: {e}", path.display()))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    // A preview is the ledger's copy and never changes, so the browser keeps it across re-renders.
    let keep = "private, max-age=86400, immutable";
    Ok((
        [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, keep)],
        bytes,
    )
        .into_response())
}

async fn answer(Json(b): Json<AnswerBody>) -> ApiResult<StatusCode> {
    if !ask_id_ok(&b.id) {
        return Err(bad(StatusCode::BAD_REQUEST, "bad ask id"));
    }
    let answer = cli::plain_text(b.answer.trim(), MAX_ANSWER).ok_or_else(|| {
        bad(
            StatusCode::BAD_REQUEST,
            "an answer is plain text, under 8 KB",
        )
    })?;
    if answer.is_empty() {
        return Err(bad(StatusCode::BAD_REQUEST, "empty answer"));
    }
    let out = tokio::process::Command::new("agent-ask")
        .args(["answer", &b.id, &answer])
        .output()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, format!("agent-ask: {e}")))?;
    if out.status.success() {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(bad(
            StatusCode::BAD_REQUEST,
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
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

/// `/api/watch`'s body, and whether it may be kept: a failed `agent-ask list` is named in the
/// state's `unreadable` and served, never kept. Blocking: the fleet state read runs it.
fn read_watch() -> (Bytes, bool) {
    let watch = boards::watch(
        &boards::fleet_state(),
        &boards::shepherd_dir().join("watch.log"),
        &actions::System,
    );
    let asks_read = !watch.state["unreadable"]
        .as_array()
        .is_some_and(|u| u.iter().any(|s| s == "agent-ask"));
    match serde_json::to_vec(&watch) {
        Ok(b) => (Bytes::from(b), asks_read),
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

async fn log_day(Query(q): Query<LogQuery>) -> ApiResult<Json<serde_json::Value>> {
    if q.date.as_deref().is_some_and(|d| !boards::is_day(d)) {
        return Err(bad(StatusCode::BAD_REQUEST, "date is YYYY-MM-DD"));
    }
    tokio::task::spawn_blocking(move || {
        boards::record(&boards::daylog_dir(), q.date.as_deref())
            .map(|r| boards::log_view(r, &chrono::Local))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map(Json)
    .ok_or_else(|| bad(StatusCode::NOT_FOUND, "no day-log record for that day"))
}

#[derive(Deserialize)]
struct HistoryQuery {
    days: Option<usize>,
}

async fn log_history(Query(q): Query<HistoryQuery>) -> ApiResult<Json<Vec<boards::DayRow>>> {
    let n = q.days.unwrap_or(30);
    tokio::task::spawn_blocking(move || boards::history(&boards::daylog_dir(), n))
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

/// Home with a view on Needs you and Proposals, and the controls that drew each.
#[derive(Serialize)]
struct HomeShown {
    #[serde(flatten)]
    page: proposals::HomePage,
    table: Summary,
}

/// The view narrows `needs` here and nowhere else: `build` and everything else that reads Home
/// (the TUI's counts, waybar, the phone) keep the whole list, and so do the totals. Home is a
/// glance: no other tab lists every need, so Needs you sends a page of `SHOWN` rows.
fn home_shown(mut home: Home, q: &HomeQuery) -> HomeShown {
    use hub_core::home::SHOWN;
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
        .filter(|n| open.contains(&need_key(n).as_str()))
        .filter(|n| !rows.iter().any(|r| std::ptr::eq(*r, *n)))
        .collect();
    if !moved.is_empty() {
        rows.extend(moved);
        table.links = table::links(&rows);
    }
    home.needs = rows.into_iter().cloned().collect();
    HomeShown {
        page: proposals::page(home, &q.proposals),
        table,
    }
}

/// A Needs you row's key, `<kind>:<id>`, as the page keys its open rows (home.js `needKey`).
fn need_key(n: &Need) -> String {
    let kind = serde_json::to_value(n.kind).unwrap_or_default();
    format!("{}:{}", kind.as_str().unwrap_or_default(), n.id)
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
    Ok(Json(home_shown(home, &q)))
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
        let why = infra.error.as_deref().unwrap_or("did not answer");
        return Err(bad(StatusCode::BAD_GATEWAY, format!("Prometheus: {why}")));
    }
    Ok(Json(serde_json::json!({
        "vitals": hub_core::vitals::read(&infra),
        "grafana": hub_core::infra::grafana(),
    })))
}

/// Home as `/api/home` builds it, before a view narrows it; the widget counts its needs too.
async fn home_read(s: &Shared) -> Result<Home, String> {
    let (home, _, _) = home_inputs(s.clone()).await?;
    Ok(home)
}

/// Home over the cached state, queue and infra reads, with the state and queue it was built from,
/// for a reader that joins more onto them (the briefing), so none of them reads twice.
async fn home_inputs(
    s: Shared,
) -> Result<(Home, serde_json::Value, hub_core::queue::Queue), String> {
    let (infra, queue, parts) = tokio::join!(
        s.infra.infra(),
        s.queue.queue(),
        s.home.get((), HomeParts::read)
    );
    let p = parts?;
    // The build walks every row of the state, board and queue: off the async workers.
    cache::off(move || {
        let mut home = hub_core::home::build(
            Some(&p.state),
            Some(&queue),
            Some(&p.board),
            Some(&infra),
            hub_core::jobs::now(),
        );
        home.set_proposals(&p.open);
        (home, p.state.clone(), queue)
    })
    .await
}

/// Home's reads that no other tab keeps: the fleet state with its live asks, the board and the
/// open proposals. `home_read` joins them with the queue and infra caches on each request, so
/// Home is as fresh as the freshest of them and never caches another cache.
struct HomeParts {
    state: serde_json::Value,
    board: Result<hub_core::tasks::Feed, String>,
    open: Result<Vec<hub_core::proposals::Proposal>, String>,
}

impl HomeParts {
    fn read() -> Self {
        HomeParts {
            state: boards::state(&boards::fleet_state(), &actions::System),
            board: hub_core::tasks::feed(&actions::System),
            open: hub_core::proposals::read(&actions::System),
        }
    }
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
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.infra.get(q).await,
    )
        .into_response()
}

#[derive(Deserialize)]
struct MachineQuery {
    host: String,
}

/// One machine's page, read only when `#infra/machines/<host>` opens. An unknown name is a 404.
async fn infra_machine(
    State(s): State<Shared>,
    Query(q): Query<MachineQuery>,
) -> ApiResult<Response> {
    let json = s.machines.machine(s.clone(), q.host).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

#[derive(Deserialize)]
struct AppQuery {
    app: String,
}

/// One app's status page, read only when `#releases/apps/<app>` opens. An unknown name is a 404.
async fn releases_app(State(s): State<Shared>, Query(q): Query<AppQuery>) -> ApiResult<Response> {
    let json = s.apps.app(q.app).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

#[derive(Deserialize)]
struct PoolQuery {
    name: String,
}

/// One pool's page, read only when `#infra/pools/<pool>` opens. An unknown name is a 404.
async fn infra_pool(State(s): State<Shared>, Query(q): Query<PoolQuery>) -> ApiResult<Response> {
    let json = s.pools.pool(s.clone(), q.name).await?;
    Ok(([(header::CONTENT_TYPE, "application/json")], json).into_response())
}

/// The pipeline line (hub_core::flow::Rail) over the live queue, fleet-bench's snapshot and the stage
/// registry with its holds.
async fn flow_strip(State(s): State<Shared>) -> ApiResult<Json<serde_json::Value>> {
    // The flow verdict's lines are drawn under the node each names, so the line reads it with the queue.
    let (mut queue, verdict) = tokio::join!(s.queue.queue(), queue::verdict());
    queue.verdict = Some(verdict);
    tokio::task::spawn_blocking(move || {
        let read = hub_core::pipeline::read();
        let stages = hub_core::stage_switch::Stages::read();
        let now = chrono::Utc::now().timestamp();
        let line = hub_core::flow::Rail::build(Some(&queue), Some(&read), &stages, now);
        serde_json::json!({ "line": line, "grafana": hub_core::infra::grafana() })
    })
    .await
    .map(Json)
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// The reads that head the front pages: the Overview's vitals, then Home's chain strip and card grid.
fn head_routes() -> Router<Shared> {
    Router::new()
        .route("/api/vitals", get(vitals_board))
        .route("/api/home/chain", get(home_chain))
        .route("/api/home/cards", get(cards::get))
}

/// Home's head strip: the work chain (`hub_core::chain::Chain`, the document `hub bar --json` publishes as
/// `.chain`) over the live queue and the pipeline read, built without the bar's session feeds.
async fn home_chain(State(s): State<Shared>) -> ApiResult<Json<hub_core::chain::Chain>> {
    let queue = s.queue.queue().await;
    tokio::task::spawn_blocking(move || {
        hub_core::chain::Chain::live(&queue, chrono::Utc::now().timestamp())
    })
    .await
    .map(Json)
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

async fn fleet_board(State(s): State<Shared>, Query(q): Query<fleet::FleetQuery>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        fleet::get(&s.fleet, q).await,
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

async fn releases_list(State(s): State<Shared>, Query(q): Query<releases::Query>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        releases::get(q, s.queue.items().await).await,
    )
        .into_response()
}

/// One release's page (`hub_core::release_page`), read when `#releases/apps/<app>/<version>` opens.
async fn releases_release(
    State(s): State<Shared>,
    Query(q): Query<releases::ReleaseQuery>,
) -> Response {
    match releases::release(q, s.queue.items().await).await {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(e) => e.into_response(),
    }
}

/// One version's page (`hub_core::version_page`), read when `#releases/versions/<project>/<version>` opens.
async fn releases_version(
    State(s): State<Shared>,
    Query(q): Query<releases::VersionQuery>,
) -> Response {
    match releases::version(q, s.queue.items().await).await {
        Ok(body) => ([(header::CONTENT_TYPE, "application/json")], body).into_response(),
        Err(e) => e.into_response(),
    }
}

/// Releases > Flow's lanes (`hub_core::lanes`).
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

/// The opened run's header, jobs and steps.
async fn build_detail(
    State(s): State<Shared>,
    Query(key): Query<hub_core::builds::RunKey>,
) -> ApiResult<Response> {
    let body = builds::detail(key, s.queue.items().await)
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

async fn pipelines_detail(
    State(s): State<Shared>,
    Query(q): Query<pipelines::DetailQuery>,
) -> ApiResult<Response> {
    let body = pipelines::detail(q, s.queue.items().await)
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

async fn alerts_board(State(s): State<Shared>, Query(q): Query<alerts::Query>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.alerts.get(&s.infra, q).await,
    )
        .into_response()
}

async fn schedules_list(State(s): State<Shared>, Query(q): Query<schedules::Query>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.schedules.get(&s.alerts, q).await,
    )
        .into_response()
}

async fn stack_list(State(s): State<Shared>, Query(q): Query<stack::Query>) -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        s.stack.get(q).await,
    )
        .into_response()
}

#[derive(Deserialize)]
struct FlowQuery {
    name: String,
}

/// A Flows row opened: its doc section as markdown, and whether it has a picture.
async fn stack_flow(State(s): State<Shared>, Query(q): Query<FlowQuery>) -> ApiResult<Response> {
    let body = s
        .stack
        .flow(q.name)
        .await
        .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
}

/// A flow's picture, served here because the page's CSP is `img-src 'self'`. The page draws it as
/// an `<img>`; opened on its own, the sandbox CSP keeps any script in it from running here.
async fn stack_flow_svg(
    State(s): State<Shared>,
    Query(q): Query<FlowQuery>,
) -> ApiResult<Response> {
    let bytes = s
        .stack
        .picture(q.name)
        .await
        .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    Ok((
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CONTENT_SECURITY_POLICY, "sandbox"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        bytes,
    )
        .into_response())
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
