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
// The dead-code gate rustc can run: tests/rust.sh's clippy -D warnings fails on a dependency this crate never uses.
#![warn(unused_crate_dependencies)]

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
mod factory;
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
mod task_page;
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

mod access;
mod action;
mod home;
mod panes;
mod routes;
mod views;
mod warm;
mod watcher;
use access::*;
use home::*;
use panes::*;
use routes::*;
use views::*;
use watcher::*;

const DEFAULT_ADDR: &str = "0.0.0.0:8790";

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
    // process would run `settings` as that session, which refuses it. They go from the
    // process, as its children and the libraries it calls read them too; no thread has started yet.
    for v in agent_core::settings::AGENT_ENV {
        #[allow(
            clippy::disallowed_methods,
            reason = "its children and libraries read it too; no thread has started yet"
        )]
        // SAFETY: main has started no thread yet, so nothing else reads the environment.
        unsafe {
            std::env::remove_var(v)
        };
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
    // a read waits for one instead of starting beside it (77 processes, 3.1 GB).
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

#[cfg(test)]
mod tests;
