//! The Settings tab: `hub_core::settings_page`, the page model the hub TUI draws too. One read
//! runs `settings --json` and words every registry key; Fleet and Bars are each one shared table of
//! those keys (`hub_core::settings_rows::SettingRow`, a section column and facet), cut to the view
//! their keys ask for, and `groups` keeps only the sections Flow's link panels draw. The writers (`set`, `end`) go through
//! `hub_core::settings`, which checks the key against the registry and the value's type, bounds and
//! times before any argv is built. What the CLI says on a refusal is the 400's body. History is read
//! when asked: one key's, or with no key the newest changes of every key (Fleet's Recent changes), a shared table under its own view keys. The project switches (intake and inbox on the Intake inner tab, dispatch and share on Projects) are
//! tags on each project's page: `POST /api/settings/project {profile, name, field, value}` writes
//! one through `projects::set_switch`, the one writer. The Apps inner tab is `hub_core::app_flags`: the
//! flags of home-config's apps read from Forgejo master, and one audited write, a commit that Flux
//! rolls out. The same read cut to one Releases app is that app's page's Flags (`?app=`), and its
//! sizes are the counts on a project's Releases tab (`/api/settings/apps/counts`).

use axum::extract::Query;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing;
use axum::{Json, Router};
use hub_core::app_flags::{self, Set as FlagSet};
use hub_core::layout;
use hub_core::projects;
use hub_core::release_lists;
use hub_core::session_actions::{Runner, System};
use hub_core::settings::{End, Set};
use hub_core::settings_live::{
    self, Live, ModeReq, QuarantineReq, UnquarantineReq, WatchReq, WatchRow,
};
use hub_core::settings_page::{self, Event, Item, Page, ProjectsGroup};
use hub_core::settings_rows::{setting_rows, DispatchSwitches, IntakeSwitches};
use hub_core::table::{Keys, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

use crate::cache::{off, ReadCache};
use crate::infra::ViewQuery;
use crate::queue::{act, act_as};
use crate::{bad, ApiResult};

/// A change arrives as an event (the watcher follows the overrides file) and a write drops the
/// read at once, so this only bounds the stale-days clock: a standing override turns stale by time.
const SETTINGS_SECS: u64 = 120;

pub(crate) static LAST: ReadCache<Page, SETTINGS_SECS> = ReadCache::new("settings");

/// Flow's two project tables read `notes projects --stats`, which is slow and moves with project
/// switches, not with the registry: a read of its own, so a Fleet read never waits on it.
const PROJECTS_SECS: u64 = 60; // mechanism: a freshness bound on one read, as SETTINGS_SECS; a project switch drops it at once

pub(crate) static PROJECTS: ReadCache<ProjectsGroup, PROJECTS_SECS> =
    ReadCache::new("settings-projects");

/// The live switches (holds, the machine mode, the watches) are files and a CLI no event
/// follows, so they are read again after this long, and at once after any write made here. The Settings
/// tab polls at the same pace.
const LIVE_SECS: u64 = 15;

static LIVE: ReadCache<Live, LIVE_SECS> = ReadCache::new("settings-live");

/// The Apps group reads Forgejo and the cluster, so no event moves it: a flip drops the read, and
/// this bounds how long a rollout state shown as pending stays so after Flux applied it.
const APPS_SECS: u64 = 30;

pub(crate) static APPS: ReadCache<app_flags::Page, APPS_SECS> = ReadCache::new("settings-apps");

/// The Settings tab's routes: the page, the history (one key's or every key's), the live switches, the Apps group, the project switches and the audited writes.
pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/api/settings", routing::get(get))
        .route("/api/settings/projects", routing::get(projects_get))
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

/// The page, unless it is the error page: that is answered and tried again on the next request.
pub async fn read() -> Result<Arc<Page>, String> {
    let read = off(|| settings_page::read_fleet(&System));
    LAST.get_if((), read, |p| p.error.is_none()).await
}

/// Flow's project tables' rows, unless the stats read failed: that is answered and tried again.
pub async fn projects_read() -> Result<Arc<ProjectsGroup>, String> {
    let read = off(|| settings_page::read_projects(&System));
    PROJECTS.get_if((), read, |g| g.error.is_none()).await
}

/// The view keys' prefixes of the registry, switch and history tables, the same in each page's URL
/// and here: Settings' Fleet and Bars (settings.js), Flow's intake link (flow-intake.js) and dispatch
/// link (flow-dispatch.js), Settings' Holds and Watches (settings-live.js) and Recent changes
/// (settings.js).
const FLEET_PRE: &str = "f";
const BARS_PRE: &str = "k";
const INTAKE_PRE: &str = "gb";
const DISPATCH_PRE: &str = "dp";
const HOLDS_PRE: &str = "h";
const WATCHES_PRE: &str = "w";
const RECENT_PRE: &str = "ch";

/// One switch table cut to the view `pre`'s keys ask for and paged at `section`'s size: the rows
/// it keeps and the controls that drew it.
fn cut<R: Row + Serialize>(
    rows: &[R],
    q: &HashMap<String, String>,
    pre: &str,
    section: &str,
) -> Value {
    Keys::of(q, pre).page_json(rows, layout::page_rows(section))
}

/// The projects group as Flow draws it: its rows twice, once per link panel's table, each with its
/// own view (`intake` under `gb`, `dispatch` under `dp`), in place of the one list.
fn projects_shown(g: &ProjectsGroup, q: &HashMap<String, String>) -> Value {
    let intake: Vec<_> = g.rows.iter().cloned().map(IntakeSwitches).collect();
    let dispatch: Vec<_> = g.rows.iter().cloned().map(DispatchSwitches).collect();
    json!({
        "error": g.error,
        "focus_hours": g.focus_hours,
        "dispatch_words": projects::dispatch_words(),
        "intake": cut(&intake, q, INTAKE_PRE, "flow/gates"),
        "dispatch": cut(&dispatch, q, DISPATCH_PRE, "flow/controls"),
    })
}

/// The registry page as Settings and Flow draw it: Fleet's and Bars' keys each one table cut to its
/// view (`f` and `k` keys), and `groups` only the sections Flow's link panels draw, so no key rides
/// twice. Its `projects` is Flow's, at `/api/settings/projects`, so it is not sent empty here.
fn page_shown(p: &Page, q: &HashMap<String, String>) -> Result<Value, String> {
    let mut v = serde_json::to_value(p).map_err(|e| e.to_string())?;
    let fleet = cut(&setting_rows(&p.groups, "fleet"), q, FLEET_PRE, "settings/fleet");
    let bars = cut(&setting_rows(&p.groups, "bars"), q, BARS_PRE, "settings/bars");
    if let Some(o) = v.as_object_mut() {
        o.remove("projects");
        if let Some(Value::Array(gs)) = o.get_mut("groups") {
            gs.retain(|g| matches!(g["inner"].as_str(), Some("intake" | "dispatch")));
        }
        o.insert("fleet".into(), fleet);
        o.insert("bars".into(), bars);
    }
    Ok(v)
}

pub async fn get(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let p = read()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    page_shown(&p, &q)
        .map(Json)
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))
}

/// Flow's intake and dispatch tables, each cut to the view the query's keys ask for.
pub async fn projects_get(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let g = projects_read()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(projects_shown(&g, &q)))
}

/// Every set and end of one key (`key`), newest first; with no key, the newest of every key. Cut to
/// the view the `ch` keys ask for: `{ rows, table }`, as the other tables answer.
pub async fn history(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let key = q.get("key").cloned();
    let events = off(move || settings_page::history(&System, key.as_deref()))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .map_err(|e| bad(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(history_shown(&events, &q)))
}

/// The history cut to the view the `ch` keys ask for.
fn history_shown(events: &[Event], q: &HashMap<String, String>) -> Value {
    cut(events, q, RECENT_PRE, "settings/recent")
}

/// A standing override or a window for a registry key: answers with the key's item as the store now holds it.
pub async fn set(Json(b): Json<Set>) -> ApiResult<Json<Item>> {
    let r = act_as(move |r| settings_page::set_item(r, &b)).await;
    if r.is_ok() {
        written();
    }
    r.map(Json)
}

/// End a window (by its start) or the standing override: answers with the key's item as the store now holds it.
pub async fn end(Json(b): Json<End>) -> ApiResult<Json<Item>> {
    let r = act_as(move |r| settings_page::end_item(r, &b)).await;
    if r.is_ok() {
        written();
    }
    r.map(Json)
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
    let r = crate::queue::act(move |r| {
        projects::set_switch(r, &b.profile, &b.name, &b.field, &b.value)
    })
    .await;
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

/// The switches, the holds and the watches each cut to the view the query asks for. `held` names
/// every hold in force whatever the view shows, so a hold's toast says what it replaced and a
/// standing hold warns the Switches head even when a search hides it.
fn live_shown(l: &Live, q: &HashMap<String, String>) -> Result<Value, String> {
    let mut v = serde_json::to_value(l).map_err(|e| e.to_string())?;
    let held: Vec<Value> = l
        .holds
        .rows
        .iter()
        .map(|r| json!({ "resource": r.resource, "by": r.by, "until": r.until, "level": r.level }))
        .collect();
    let holds = cut(&l.holds.rows, q, HOLDS_PRE, "settings/holds");
    let watches = cut::<WatchRow>(&l.watches.rows, q, WATCHES_PRE, "settings/watches");
    v["holds"]["rows"] = holds["rows"].clone();
    v["holds"]["table"] = holds["table"].clone();
    v["holds"]["held"] = held.into();
    v["watches"]["rows"] = watches["rows"].clone();
    v["watches"]["table"] = watches["table"].clone();
    Ok(v)
}

pub async fn live(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let l = live_read()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    live_shown(&l, &q)
        .map(Json)
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))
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
    PROJECTS.clear();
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
/// did not read. The flags ride once, as one table of every app's (`release_lists::flags`) under the view the
/// page's `rf` keys ask for, so each app keeps its rollout and commit and no `items`.
pub async fn apps(Query(q): Query<ViewQuery>) -> ApiResult<Response> {
    let app = q.get("app").map_or("", String::as_str);
    if app.is_empty() {
        return Ok(with_flags(&*flags().await?, &q));
    }
    let (p, rel) = tokio::try_join!(flags(), releases())?;
    match app_flags::of_app(&p, &rel, app) {
        Ok(Some(page)) => Ok(with_flags(&page, &q)),
        Ok(None) => Err(bad(
            StatusCode::NOT_FOUND,
            format!("Releases has no app {app}"),
        )),
        Err(e) => Err(bad(StatusCode::BAD_GATEWAY, e)),
    }
}

/// A flags read with its flags as the `flags` table in place of each app's `items`.
fn with_flags(p: &app_flags::Page, q: &ViewQuery) -> Response {
    let table = crate::releases::table_of(&release_lists::flags(p), q, "flags");
    let json = crate::infra::with_tables(p, [("flags", table)], |o| {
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
    });
    ([(header::CONTENT_TYPE, "application/json")], json).into_response()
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

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;
    use hub_core::settings_live::{HoldRow, WatchRow};
    use hub_core::settings_page::ProjectRow;

    fn q(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn names(v: &Value, key: &str) -> Vec<String> {
        v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r[key].as_str().unwrap().to_string())
            .collect()
    }

    fn live() -> Live {
        let hold = |resource: &str, by: &str| HoldRow {
            resource: resource.into(),
            kind: "resource".into(),
            by: by.into(),
            until: "-".into(),
            reason: Shown::note("held"),
            level: "ok",
            ..HoldRow::default()
        };
        let watch = |name: &str, state: &str| WatchRow {
            name: name.into(),
            state: state.into(),
            system: "fleet".into(),
            ..WatchRow::default()
        };
        let mut l = Live::default();
        l.holds.rows = vec![hold("dispatch", "human"), hold("gpu", "agent-3")];
        l.watches.rows = vec![
            watch("disk-pressure", "TRIP"),
            watch("gateway-latency", "OK"),
        ];
        l
    }

    #[test]
    fn each_live_table_takes_its_own_view_and_held_keeps_every_hold() {
        let v = live_shown(&live(), &q(&[("hq", "by:agent-3"), ("ws", "red")])).unwrap();
        assert_eq!(names(&v["holds"], "resource"), ["gpu"]);
        assert_eq!(v["holds"]["table"]["total"], 2);
        assert_eq!(
            v["holds"]["held"].as_array().unwrap().len(),
            2,
            "a search must not hide what a hold replaces"
        );
        assert_eq!(names(&v["watches"], "name"), ["disk-pressure"]);
        assert_eq!(v["watches"]["table"]["state"], "red");
    }

    #[test]
    fn flow_gets_the_projects_as_two_tables_with_their_own_views() {
        let row = |name: &str, intake: &'static str, dispatch: &'static str| ProjectRow {
            profile: "personal".into(),
            name: name.into(),
            intake: intake.into(),
            inbox: "on".into(),
            dispatch: dispatch.into(),
            prio: "normal".into(),
            ..ProjectRow::default()
        };
        let p = ProjectsGroup {
            rows: vec![
                row("dotfiles", "open", "off"),
                row("home-config", "paused", "on"),
            ],
            ..ProjectsGroup::default()
        };
        let g = &projects_shown(&p, &q(&[("gbs", "paused"), ("dpq", "dispatch:off")]));
        assert!(
            g.get("rows").is_none(),
            "the one list is gone, each panel draws its own table"
        );
        assert_eq!(
            g["dispatch_words"],
            serde_json::json!(["on", "core", "backfill", "off"])
        );
        assert_eq!(names(&g["intake"], "name"), ["home-config"]);
        assert_eq!(names(&g["dispatch"], "name"), ["dotfiles"]);
        assert_eq!(g["intake"]["table"]["total"], 2);
    }

    #[test]
    fn fleet_and_bars_are_tables_with_their_own_views_and_groups_keep_flows_sections() {
        use hub_core::settings_page::Group;
        let item = |key: &str| Item {
            key: key.into(),
            label: key.into(),
            ..Item::default()
        };
        let group = |id: &str, title: &str, inner: &'static str, keys: &[&str]| Group {
            id: id.into(),
            title: Shown::name(title),
            inner: inner.into(),
            items: keys.iter().map(|k| item(k)).collect(),
            runners: vec![],
        };
        let p = Page {
            groups: vec![
                group("capacity", "Capacity", "fleet", &["pace.A"]),
                group("hooks", "Hooks", "fleet", &["hook.B", "hook.C"]),
                group("kpi", "KPI bars", "bars", &["kpi.D"]),
                group("queue", "Queue", "intake", &["queue.E"]),
                group("dispatch", "Dispatch", "dispatch", &["dispatch.F"]),
            ],
            ..Page::default()
        };
        let v = page_shown(&p, &q(&[("fq", "section:hooks"), ("ks", "changed")])).unwrap();
        assert_eq!(names(&v["fleet"], "key"), ["hook.B", "hook.C"]);
        assert_eq!(v["fleet"]["table"]["total"], 3);
        assert_eq!(v["fleet"]["rows"][0]["section"], "Hooks");
        assert_eq!(v["bars"]["table"]["state"], "changed", "the k keys are Bars' own");
        assert_eq!(v["bars"]["table"]["total"], 1);
        let ids: Vec<_> = v["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["queue", "dispatch"], "only Flow's sections stay groups");
        assert!(v.get("projects").is_none());
        assert!(v.get("tally").is_some());
    }

    #[test]
    fn the_history_is_a_table_cut_to_the_ch_view() {
        let ev = |at: i64, key: &str, op: &str| Event {
            when: at,
            at: format!("t{at}"),
            key: key.into(),
            op: op.into(),
            by: "agent-web".into(),
            what: Shown::note(op),
        };
        let events = vec![
            ev(3, "pace.A", "set"),
            ev(2, "pace.B", "end"),
            ev(1, "pace.A", "refused"),
        ];
        let all = history_shown(&events, &q(&[]));
        assert_eq!(names(&all, "key"), ["pace.A", "pace.B", "pace.A"]);
        assert_eq!(all["table"]["total"], 3);
        let cut = history_shown(&events, &q(&[("chs", "refused"), ("hq", "ignored")]));
        assert_eq!(
            names(&cut, "key"),
            ["pace.A"],
            "the ch keys cut it, another table's keys do not"
        );
    }
}
