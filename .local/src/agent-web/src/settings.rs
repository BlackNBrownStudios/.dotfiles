//! The Settings tab: `hub_core::settings_page`, the page model the hub TUI draws too. One read
//! runs `settings --json` and words every registry key; the writers (`set`, `end`) go through
//! `hub_core::settings`, which checks the key against the registry and the value's type, bounds and
//! times before any argv is built. What the CLI says on a refusal is the 400's body. History is read
//! per key, when a row opens. The project switches (intake and inbox on the Intake inner tab, dispatch and share on Projects) are
//! tags on each project's page: `POST /api/settings/project {profile, name, field, value}` writes
//! one through `projects::set_switch`, the one writer. The Apps inner tab is `hub_core::app_flags`: the
//! flags of home-config's apps read from Forgejo master, and one audited write, a commit that Flux
//! rolls out. The same read cut to one Releases app is that app's page's Flags (`?app=`), and its
//! sizes are the counts on a project's Releases tab (`/api/settings/apps/counts`).

use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing;
use axum::{Json, Router};
use hub_core::app_flags::{self, Set as FlagSet};
use hub_core::projects;
use hub_core::release_lists;
use hub_core::session_actions::{Runner, System};
use hub_core::settings::{self, End, Set};
use hub_core::settings_live::{self, Live, ModeReq, QuarantineReq, UnquarantineReq, WatchReq};
use hub_core::settings_page::{self, Event, Page};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::cache::{off, ReadCache};
use crate::infra::ViewQuery;
use crate::queue::act;
use crate::{bad, ApiResult};

/// A change arrives as an event (the watcher follows the overrides file) and a write drops the
/// read at once, so this only bounds the stale-days clock: a standing override turns stale by time.
const SETTINGS_SECS: u64 = 120;

static LAST: ReadCache<Page, SETTINGS_SECS> = ReadCache::new("settings");

/// The live switches (holds, the machine mode, the watches) are files and a CLI no event
/// follows, so they are read again after this long, and at once after any write made here. The Settings
/// tab polls at the same pace.
const LIVE_SECS: u64 = 15;

static LIVE: ReadCache<Live, LIVE_SECS> = ReadCache::new("settings-live");

/// The Apps group reads Forgejo and the cluster, so no event moves it: a flip drops the read, and
/// this bounds how long a rollout state shown as pending stays so after Flux applied it.
const APPS_SECS: u64 = 30;

static APPS: ReadCache<app_flags::Page, APPS_SECS> = ReadCache::new("settings-apps");

/// The Settings tab's routes: the page, one key's history, the live switches, the Apps group, the project switches and the audited writes.
pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/api/settings", routing::get(get))
        .route("/api/settings/history", routing::get(history))
        .route("/api/settings/set", routing::post(set))
        .route("/api/settings/end", routing::post(end))
        .route("/api/settings/project", routing::post(set_project))
        .route("/api/settings/live", routing::get(live))
        .route("/api/settings/mode", routing::post(mode))
        .route("/api/settings/watch", routing::post(watch))
        .route("/api/settings/quarantine", routing::post(quarantine))
        .route("/api/settings/unquarantine", routing::post(unquarantine))
        .route("/api/settings/apps", routing::get(apps))
        .route("/api/settings/apps/counts", routing::get(counts))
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
    let r = act(move |r| settings::set(r, &b)).await;
    if r.is_ok() {
        written();
    }
    r
}

/// End a window (by its start) or the standing override.
pub async fn end(Json(b): Json<End>) -> ApiResult<StatusCode> {
    let r = act(move |r| settings::end(r, &b)).await;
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
    let r = act(move |r| projects::set_switch(r, &b.profile, &b.name, &b.field, &b.value)).await;
    if r.is_ok() {
        crate::projects::GATHERED.clear();
        written();
    }
    r
}

/// The live switches as they are now. A section that cannot be read says so itself; only a read that
/// did not run at all is an error, never an empty list that would show a held fleet as free.
pub async fn live_read() -> Result<Arc<Live>, String> {
    LIVE.get((), off(|| settings_live::read(&System))).await
}

pub async fn live() -> ApiResult<Json<Live>> {
    let l = live_read()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json((*l).clone()))
}

/// Switch the machine mode, or `auto` to give it back to the clock.
pub async fn mode(Json(b): Json<ModeReq>) -> ApiResult<StatusCode> {
    live_act(move |r| settings_live::mode(r, &b)).await
}

/// Pause or resume one Sentinel watch.
pub async fn watch(Json(b): Json<WatchReq>) -> ApiResult<StatusCode> {
    live_act(move |r| settings_live::watch(r, &b)).await
}

/// Park a red watch under its owner for a span (`watch-companion-loop quarantine`).
pub async fn quarantine(Json(b): Json<QuarantineReq>) -> ApiResult<StatusCode> {
    live_act(move |r| settings_live::quarantine(r, &b)).await
}

/// End a quarantine early (`watch-companion-loop unquarantine`).
pub async fn unquarantine(Json(b): Json<UnquarantineReq>) -> ApiResult<StatusCode> {
    live_act(move |r| settings_live::unquarantine(r, &b)).await
}

/// A live write; the switches are read afresh whether it worked or not, since a refusal can come from
/// what changed under the page.
async fn live_act(
    f: impl FnOnce(&dyn Runner) -> Result<String, String> + Send + 'static,
) -> ApiResult<StatusCode> {
    let r = act(f).await;
    live_written();
    r
}

/// The live switches read afresh: a live write, or an `/api/action` row that set or lifted a hold.
pub(crate) fn live_written() {
    LIVE.clear();
}

/// The page, and Costs' allowance line, read afresh. The Projects tab's focus write calls it too, because the page's projects group shows the focus.
pub(crate) fn written() {
    LAST.clear();
    crate::costs::written();
}

/// The flags read, kept `APPS_SECS`. An unread page is answered and tried again on the next request.
async fn flags() -> ApiResult<Arc<app_flags::Page>> {
    let read = off(|| app_flags::read(&System));
    APPS.get_if((), read, |p| p.error.is_none())
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))
}

/// The Releases read the flags are joined to (one small file, so not kept).
async fn releases() -> ApiResult<hub_core::releases::Releases> {
    off(|| hub_core::releases::read(&System, &[]))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))
}

/// Every app's flags on master, the rollout and the links to in-app flag screens; with `app`, only
/// that Releases app's (`app_flags::of_app`): a 404 when Releases has no such app, a 502 when it
/// did not read.
/// The flags ride once, as one table of every app's (`release_lists::flags`) under the view the
/// page's `rf` keys ask for, so each app keeps its rollout and commit and no `items`.
pub async fn apps(Query(q): Query<ViewQuery>) -> ApiResult<Json<Value>> {
    let app = q.get("app").map_or("", String::as_str);
    if app.is_empty() {
        return Ok(Json(with_flags(&*flags().await?, &q)));
    }
    let (p, rel) = tokio::try_join!(flags(), releases())?;
    match app_flags::of_app(&p, &rel, app) {
        Ok(Some(page)) => Ok(Json(with_flags(&page, &q))),
        Ok(None) => Err(bad(
            StatusCode::NOT_FOUND,
            format!("Releases has no app {app}"),
        )),
        Err(e) => Err(bad(StatusCode::BAD_GATEWAY, e)),
    }
}

/// A flags read with its flags as the `flags` table in place of each app's `items`.
fn with_flags(p: &app_flags::Page, q: &ViewQuery) -> Value {
    let table = crate::releases::table_of(&release_lists::flags(p), q, "flags");
    let mut v = serde_json::to_value(p).unwrap_or_else(|e| json!({ "error": e.to_string() }));
    if let Some(o) = v.as_object_mut() {
        for a in o
            .get_mut("apps")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Some(a) = a.as_object_mut() {
                a.remove("items");
            }
        }
        o.insert("tables".into(), json!({ "flags": table }));
    }
    v
}

#[derive(Deserialize)]
pub struct CountsQuery {
    project: String,
}

/// A project's Releases tab: each of its apps' flag count, linking to the app's page.
pub async fn counts(Query(q): Query<CountsQuery>) -> ApiResult<Json<app_flags::Counts>> {
    let (p, rel) = tokio::try_join!(flags(), releases())?;
    Ok(Json(app_flags::counts(&p, &rel, &q.project)))
}

/// Flip one flag on master: a commit that Flux rolls out, so the page reads again at once and shows
/// it pending until the cluster holds it.
pub async fn flip(Json(b): Json<FlagSet>) -> ApiResult<StatusCode> {
    let r = act(move |r| app_flags::set(r, &b)).await;
    if r.is_ok() {
        APPS.clear();
    }
    r
}
