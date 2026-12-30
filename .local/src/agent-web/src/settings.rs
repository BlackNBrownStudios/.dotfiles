//! The Settings tab: `hub_core::settings_page`, the page model the hub TUI draws too. One read
//! runs `settings --json` and words every registry key; Fleet is one shared table of those keys
//! (`hub_core::settings_rows::SettingRow`, a section column and facet), cut to the view its keys
//! ask for, and `groups` keeps only the sections Flow's link panels draw. History is read
//! when asked: one key's, or with no key the newest changes of every key (Fleet's Recent changes), a shared table under its own view keys. The writes are action table rows through `/api/action` (`hub_core::action_table`, `write_rows`): `setting-set` and `setting-end` check the key against the registry and the value's type, bounds and times before any argv is built, `project-switch` sets a project's switch (intake and inbox on the Intake inner tab, dispatch and share on Projects) through `notes projects`, `machine-mode` switches the live mode and `flag-set` flips an app flag; `action::written` drops these reads after each. The Apps inner tab is `hub_core::app_flags`: the
//! flags of home-config's apps read from Forgejo master; a flip is a commit that Flux rolls out. The same read cut to one Releases app is that app's page's Flags (`?app=`), and its
//! sizes are the counts on a project's Releases tab (`/api/settings/apps/counts`).

use axum::extract::Query;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing;
use axum::{Json, Router};
use hub_core::app_flags;
use hub_core::flow::{controls, gates};
use hub_core::layout;
use hub_core::session_actions::System;
use hub_core::settings_live::{self, Live};
use hub_core::settings_page::{self, Event, Page, ProjectsGroup};
use hub_core::settings_rows::{setting_rows, DispatchSwitches, IntakeSwitches};
use hub_core::settings_view;
use hub_core::table::{Keys, Row};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

use crate::cache::{off, ReadCache};
use crate::infra::ViewQuery;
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

/// The live switches (holds, the machine mode) are files and a CLI no event
/// follows, so they are read again after this long, and at once after any write made here. The Settings
/// tab polls at the same pace.
const LIVE_SECS: u64 = 15;

static LIVE: ReadCache<Live, LIVE_SECS> = ReadCache::new("settings-live");

/// The Apps group reads Forgejo and the cluster, so no event moves it: a flip drops the read, and
/// this bounds how long a rollout state shown as pending stays so after Flux applied it.
const APPS_SECS: u64 = 30;

pub(crate) static APPS: ReadCache<app_flags::Page, APPS_SECS> = ReadCache::new("settings-apps");

/// The Settings tab's routes: the page, the history (one key's or every key's), the live switches and the Apps group. The registry, project switch, machine mode and app flag writes are `/api/action` rows.
pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/api/settings", routing::get(get))
        .route("/api/settings/projects", routing::get(projects_get))
        .route("/api/settings/history", routing::get(history))
        .route("/api/settings/live", routing::get(live))
        .route("/api/settings/apps", routing::get(apps))
        .route("/api/settings/apps/counts", routing::get(counts))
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
/// and here: Settings' Fleet (settings.js), Flow's intake link (intake.js) and dispatch
/// link (dispatch.js), Settings' Holds (settings-live.js) and Recent changes
/// (settings.js).
const INTAKE_PRE: &str = "gb";
const DISPATCH_PRE: &str = "dp";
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

/// Flow's gates, described once (`hub_core::flow::gates`): the boards cut to the view the `gb`
/// keys ask for, in `page` (the table's view rides on it).
fn gates_shown(g: &ProjectsGroup, rows: &[IntakeSwitches], q: &HashMap<String, String>) -> Value {
    let (kept, table) = Keys::of(q, INTAKE_PRE).shown_page(rows, layout::page_rows("flow/gates"));
    let kept: Vec<_> = kept.iter().map(|r| &r.0).collect();
    let section = gates::gates(&kept, rows.len(), g.error.as_ref(), Some(table));
    json!({ "page": [section] })
}

/// Flow's dispatch controls, described once (`hub_core::flow::controls`): each project's switch
/// and focus cut to the view the `dp` keys ask for, in `page`.
fn controls_shown(
    g: &ProjectsGroup,
    rows: &[DispatchSwitches],
    q: &HashMap<String, String>,
) -> Value {
    let (kept, table) =
        Keys::of(q, DISPATCH_PRE).shown_page(rows, layout::page_rows("flow/controls"));
    let kept: Vec<_> = kept.iter().map(|r| &r.0).collect();
    let section = controls::controls(
        &kept,
        rows.len(),
        g.error.as_ref(),
        Some(table),
        &g.focus_hours,
    );
    json!({ "page": [section] })
}

/// The projects group as Flow draws it: its rows twice, once per link panel's table, each with its
/// own view (`intake` under `gb`, `dispatch` under `dp`), in place of the one list.
fn projects_shown(g: &ProjectsGroup, q: &HashMap<String, String>) -> Value {
    let intake: Vec<_> = g.rows.iter().cloned().map(IntakeSwitches).collect();
    let dispatch: Vec<_> = g.rows.iter().cloned().map(DispatchSwitches).collect();
    json!({
        "error": g.error,
        "intake": gates_shown(g, &intake, q),
        "dispatch": controls_shown(g, &dispatch, q),
    })
}

/// The registry page as Settings and Flow draw it: Fleet described once (`settings_view::fleet`,
/// its keys cut to the view the `f` keys ask for) in `page`, the keys it keeps in `items` for their
/// editors, and `groups` only the sections Flow's link panels draw, so no key rides twice. Its
/// `projects` is Flow's, at `/api/settings/projects`, so it is not sent empty here.
fn page_shown(p: &Page, q: &HashMap<String, String>) -> Value {
    let flow: Vec<_> = p
        .groups
        .iter()
        .filter(|g| matches!(&*g.inner, "intake" | "dispatch"))
        .collect();
    let rows = setting_rows(&p.groups, "fleet");
    let (kept, view) = Keys::of(q, settings_view::FLEET_PRE)
        .shown_page(&rows, layout::page_rows("settings/fleet"));
    json!({
        "error": p.error,
        "tally": p.tally,
        "groups": flow,
        "items": kept.iter().map(|r| &r.item).collect::<Vec<_>>(),
        "page": [settings_view::fleet(p, &kept, Some(view))],
    })
}

pub async fn get(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    let p = read()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(page_shown(&p, &q)))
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

/// The live switches as they are now. A section that cannot be read says so itself; only a read that
/// did not run at all is an error, never an empty list that would show a held fleet as free.
pub async fn live_read() -> Result<Arc<Live>, String> {
    LIVE.get((), off(|| settings_live::read(&System))).await
}

/// The switches, and Switches described once (`settings_view::switches`, the holds cut to the view
/// the `h` keys ask for) in `page`. `held` names every hold in force whatever the view shows, so a
/// hold's toast says what it replaced; the page reads them all for the Switches head.
fn live_shown(l: &Live, q: &HashMap<String, String>) -> Result<Value, String> {
    let mut v = serde_json::to_value(l).map_err(|e| e.to_string())?;
    let held: Vec<Value> = l
        .holds
        .rows
        .iter()
        .map(|r| json!({ "resource": r.resource, "by": r.by, "until": r.until, "level": r.level }))
        .collect();
    let (kept, view) = Keys::of(q, settings_view::HOLDS_PRE)
        .shown_page(&l.holds.rows, layout::page_rows("settings/holds"));
    v["page"] = serde_json::to_value(settings_view::switches(l, &kept, Some(view)))
        .map_err(|e| e.to_string())?;
    if let Some(h) = v["holds"].as_object_mut() {
        h.remove("rows");
        h.insert("held".into(), held.into());
    }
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

/// One key's row as the store holds it now, what a `setting-set` or `setting-end` answers with so
/// the page shows it before its re-read lands; the read refills the page's cache, which `written`
/// cleared. None when the registry cannot be read or holds no such key.
pub(crate) async fn shown(key: &str) -> Option<serde_json::Value> {
    let page = read().await.ok()?;
    let item = page
        .groups
        .iter()
        .flat_map(|g| &g.items)
        .find(|i| i.key == key)?;
    serde_json::to_value(item).ok()
}

/// The live switches read afresh: an `/api/action` row that set or lifted a hold or switched the machine mode.
pub(crate) fn live_written() {
    LIVE.clear();
}

/// The page, and Costs, which shows the runners' budgets, read afresh. The Projects tab's focus write calls it too, because the page's projects group shows the focus.
pub(crate) fn written() {
    LAST.clear();
    PROJECTS.clear();
    crate::costs::written();
}

/// The flags read, kept `APPS_SECS`. An unread page is answered and tried again on the next request.
pub(crate) async fn flags() -> ApiResult<Arc<app_flags::Page>> {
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
/// did not read. Served as the page `releases::page::flags` describes, its table under the view
/// the page's `rf` keys ask for.
pub async fn apps(Query(q): Query<ViewQuery>) -> ApiResult<Response> {
    let app = q.get("app").map_or("", String::as_str);
    if app.is_empty() {
        return Ok(described(&*flags().await?, &q, None));
    }
    let (p, rel) = tokio::try_join!(flags(), releases())?;
    match app_flags::of_app(&p, &rel, app) {
        Ok(Some(page)) => Ok(described(&page, &q, Some(app))),
        Ok(None) => Err(bad(
            StatusCode::NOT_FOUND,
            format!("Releases has no app {app}"),
        )),
        Err(e) => Err(bad(StatusCode::BAD_GATEWAY, e)),
    }
}

/// A flags read as its page: every app's, or `app`'s own.
fn described(p: &app_flags::Page, q: &ViewQuery, app: Option<&str>) -> Response {
    let page = hub_core::releases::page::flags(p, q, app);
    Json(json!({ "page": page })).into_response()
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

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;
    use hub_core::settings_live::HoldRow;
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
        let mut l = Live::default();
        l.holds.rows = vec![hold("dispatch", "human"), hold("gpu", "agent-3")];
        l
    }

    #[test]
    fn the_holds_take_their_own_view_and_held_keeps_every_hold() {
        let v = live_shown(&live(), &q(&[("hq", "by:agent-3")])).unwrap();
        let holds = &v["page"][2]["parts"][1];
        assert_eq!(holds["rows"].as_array().map(Vec::len), Some(1));
        assert_eq!(holds["rows"][0]["cells"][0]["v"], "gpu");
        assert_eq!(holds["view"]["total"], 2);
        assert!(
            v["holds"].get("rows").is_none(),
            "the description owns the rows"
        );
        assert_eq!(
            v["holds"]["held"].as_array().unwrap().len(),
            2,
            "a search must not hide what a hold replaces"
        );
    }

    #[test]
    fn flow_gets_the_projects_as_two_tables_with_their_own_views() {
        let row = |name: &str, intake: &'static str, dispatch: &'static str| ProjectRow {
            profile: "personal".into(),
            project: name.into(),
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
        let boards_part = &g["intake"]["page"][0]["parts"][1];
        let boards = &boards_part["rows"];
        assert_eq!(boards.as_array().map(Vec::len), Some(1));
        assert_eq!(boards[0]["cells"][0]["v"], "personal/home-config");
        assert!(
            g["intake"].get("rows").is_none(),
            "the description owns the rows"
        );
        let dispatch_part = &g["dispatch"]["page"][0]["parts"][1];
        assert_eq!(dispatch_part["rows"].as_array().map(Vec::len), Some(1));
        assert_eq!(
            dispatch_part["rows"][0]["cells"][0]["v"],
            "personal/dotfiles"
        );
        assert_eq!(dispatch_part["view"]["total"], 2);
        assert_eq!(boards_part["view"]["total"], 2);
    }

    #[test]
    fn fleet_is_one_table_with_its_own_view_and_groups_keep_flows_sections() {
        use hub_core::settings_page::{Group, Item};
        let item = |key: &str| Item {
            key: key.into(),
            label: hub_core::display::Shown::name(key),
            ..Item::default()
        };
        let group = |id: &str, title: &str, inner: &'static str, keys: &[&str]| Group {
            id: id.into(),
            title: Shown::name(title),
            inner: inner.into(),
            items: keys.iter().map(|k| item(k)).collect(),
        };
        let p = Page {
            groups: vec![
                group("capacity", "Capacity", "fleet", &["pace.A"]),
                group("hooks", "Hooks", "fleet", &["hook.B", "hook.C"]),
                group("queue", "Queue", "intake", &["queue.E"]),
                group("dispatch", "Dispatch", "dispatch", &["dispatch.F"]),
            ],
            ..Page::default()
        };
        let v = page_shown(&p, &q(&[("fq", "section:hooks")]));
        assert_eq!(
            names(&json!({ "rows": v["items"] }), "key"),
            ["hook.B", "hook.C"]
        );
        let fleet = &v["page"][0]["parts"][1];
        assert_eq!(fleet["view"]["total"], 3);
        assert_eq!(fleet["rows"][0]["key"], "hook.B");
        assert_eq!(fleet["rows"][0]["cells"][1]["v"], "Hooks");
        assert!(v.get("bars").is_none());
        let ids: Vec<_> = v["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            ["queue", "dispatch"],
            "only Flow's sections stay groups"
        );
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
