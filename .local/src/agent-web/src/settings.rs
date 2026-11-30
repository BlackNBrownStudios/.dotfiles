//! The Settings tab: `hub_core::settings_page`, the page model the hub TUI draws too. One read
//! runs `settings --json` and words every registry key; the writers (`set`, `end`) go through
//! `hub_core::settings`, which checks the key against the registry and the value's type, bounds and
//! times before any argv is built. What the CLI says on a refusal is the 400's body. History is read
//! per key, when a row opens. The Projects group's switches (intake, inbox, dispatch, share) are
//! tags on each project's page: `POST /api/settings/project {profile, name, field, value}` writes
//! one through `projects::set_switch`, the one writer. The Apps group is `hub_core::app_flags`: the
//! flags of home-config's apps read from Forgejo master, and one audited write, a commit that Flux
//! rolls out.

use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing;
use axum::{Json, Router};
use hub_core::app_flags::{self, Set as FlagSet};
use hub_core::projects;
use hub_core::session_actions::System;
use hub_core::settings::{self, End, Set};
use hub_core::settings_page::{self, Event, Page};
use serde::Deserialize;
use std::sync::Arc;

use crate::cache::{off, ReadCache};
use crate::queue::act;
use crate::{bad, ApiResult};

/// A change arrives as an event (the watcher follows the overrides file) and a write drops the
/// read at once, so this only bounds the stale-days clock: a standing override turns stale by time.
const SETTINGS_SECS: u64 = 120;

static LAST: ReadCache<Page, SETTINGS_SECS> = ReadCache::new("settings");

/// The Apps group reads Forgejo and the cluster, so no event moves it: a flip drops the read, and
/// this bounds how long a rollout state shown as pending stays so after Flux applied it.
const APPS_SECS: u64 = 30;

static APPS: ReadCache<app_flags::Page, APPS_SECS> = ReadCache::new("settings-apps");

/// The Settings tab's routes: the page, one key's history, and the four audited writes.
pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/api/settings", routing::get(get))
        .route("/api/settings/history", routing::get(history))
        .route("/api/settings/set", routing::post(set))
        .route("/api/settings/end", routing::post(end))
        .route("/api/settings/project", routing::post(set_project))
        .route("/api/settings/apps", routing::get(apps))
        .route("/api/settings/apps/set", routing::post(flip))
}

/// The overrides file changed, or a write was made: the next read is afresh.
pub fn outdate() {
    LAST.outdate();
}

/// The page, unless it is the error page: that is answered and tried again on the next request.
pub async fn read() -> Result<Arc<Page>, String> {
    let read = off(|| settings_page::read(&System));
    LAST.get_if((), read, |p| {
        p.error.is_none() && p.projects.error.is_none()
    })
    .await
}

pub async fn get() -> ApiResult<Json<Page>> {
    let p = read()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json((*p).clone()))
}

#[derive(Deserialize)]
pub struct HistoryQuery {
    pub key: String,
}

/// Every set and end of one key, newest first.
pub async fn history(Query(q): Query<HistoryQuery>) -> ApiResult<Json<Vec<Event>>> {
    off(move || settings_page::history(&System, &q.key))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .map(Json)
        .map_err(|e| bad(StatusCode::BAD_REQUEST, e))
}

/// A standing override or a window for a registry key.
pub async fn set(Json(b): Json<Set>) -> ApiResult<StatusCode> {
    let r = act(move || settings::set(&System, &b)).await;
    if r.is_ok() {
        written();
    }
    r
}

/// End a window (by its start) or the standing override.
pub async fn end(Json(b): Json<End>) -> ApiResult<StatusCode> {
    let r = act(move || settings::end(&System, &b)).await;
    if r.is_ok() {
        written();
    }
    r
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectBody {
    profile: String,
    name: String,
    /// One of `projects::SWITCHES`.
    field: String,
    value: String,
}

/// Set one project's switch. The cards read intake, so their read is dropped with the page's.
pub async fn set_project(Json(b): Json<ProjectBody>) -> ApiResult<StatusCode> {
    let r =
        act(move || projects::set_switch(&System, &b.profile, &b.name, &b.field, &b.value)).await;
    if r.is_ok() {
        crate::projects::GATHERED.clear();
        written();
    }
    r
}

/// The page, and Costs' allowance line, read afresh.
fn written() {
    LAST.clear();
    crate::costs::outdate();
}

/// The Apps group: every app's flags on master, the rollout and the links to in-app flag screens.
/// An unread page is answered and tried again on the next request.
pub async fn apps() -> ApiResult<Json<app_flags::Page>> {
    let read = off(|| app_flags::read(&System));
    let p = APPS
        .get_if((), read, |p| p.error.is_none())
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json((*p).clone()))
}

/// Flip one flag on master: a commit that Flux rolls out, so the page reads again at once and shows
/// it pending until the cluster holds it.
pub async fn flip(Json(b): Json<FlagSet>) -> ApiResult<StatusCode> {
    let r = act(move || app_flags::set(&System, &b)).await;
    if r.is_ok() {
        APPS.clear();
    }
    r
}
