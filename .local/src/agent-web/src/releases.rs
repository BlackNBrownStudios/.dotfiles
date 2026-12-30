//! The Releases tab: every app with what is deployed where, its channels on open, from hub-core's
//! `releases`. The list is filtered and sorted here by `hub_core::table`, so the page only draws.
//! No read cache for the snapshot: it is one small file, and a new snapshot pushes the `releases`
//! event. The apps' build runs come from the builds read and its cache; their CHECKS cell from
//! `app_status::badges`, two VictoriaMetrics calls kept `CHECKS_SECS`, since the page re-reads
//! every minute while it shows (Prometheus has no push); a project page's checks line keeps its
//! own read, so opening a project does not evict the tab's.

use crate::cache::{failed, off, ReadCache};
use crate::infra::ViewQuery;
use axum::extract::Query as UrlQuery;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use hub_core::app_status::AppStatus;
use hub_core::queue::Item;
use hub_core::releases::{self, page, App, Releases};
use hub_core::session_actions::{Runner, System};
use hub_core::table::{Row, View};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// How long one read of a set of apps' checks answers again.
const CHECKS_SECS: u64 = 30;
type Groups = Vec<(String, Vec<String>)>;
type Checks = Result<HashMap<String, releases::Badge>, String>;
type ChecksCache = ReadCache<HashMap<String, releases::Badge>, CHECKS_SECS, Groups>;
/// The tab's last read (every app's groups).
static TAB_CHECKS: ChecksCache = ReadCache::new("releases-checks");
/// A project page's last read (one app's groups).
static PROJECT_CHECKS: ChecksCache = ReadCache::new("project-checks");

/// The Releases tab's checks, through `TAB_CHECKS`.
fn tab_checks(groups: &[(String, Vec<String>)]) -> Checks {
    checks_in(&TAB_CHECKS, groups)
}

/// A project page's checks line, through `PROJECT_CHECKS`.
pub fn checks(groups: &[(String, Vec<String>)]) -> Checks {
    checks_in(&PROJECT_CHECKS, groups)
}

/// The checks of `groups` (`hub_core::app_status::badges`), from `cache`'s last read of the same
/// groups while it is under `CHECKS_SECS` old, refreshed behind once it is older. Called from a
/// blocking task, so it waits on the runtime it runs beside.
fn checks_in(cache: &ChecksCache, groups: &[(String, Vec<String>)]) -> Checks {
    let asked = groups.to_vec();
    let read = {
        let asked = asked.clone();
        async move {
            tokio::task::spawn_blocking(move || {
                hub_core::app_status::badges(&System, &asked, hub_core::jobs::now())
            })
            .await
            .map_err(|e| e.to_string())?
        }
    };
    tokio::runtime::Handle::current()
        .block_on(cache.get(asked, read))
        .map(|kept| (*kept).clone())
}

/// The tab's tables past the Apps one, each with the prefix its view keys carry in the page's URL
/// (static/releases.js `REL_TABLES`): `rc` reads `rcq`, `rcs`, `rcsort`, `rcdir` and `rcpg`.
pub const TABLES: [(&str, &str); 8] = [
    ("channels", "rc"),
    ("history", "rh"),
    ("builds", "rb"),
    ("incidents", "ri"),
    ("flags", "rf"),
    ("cuts", "rk"),
    ("rows", "rv"),
    ("apps", "ra"),
];

/// `name`'s rows (one of `TABLES`) under the view its prefix asks for, paged at
/// `layout::page_rows("releases/<name>")`, and the controls that drew them.
pub fn table_of<R: Row + Serialize>(rows: &[R], q: &ViewQuery, name: &str) -> Value {
    let pre = TABLES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, p)| *p)
        .expect("a releases table is one of TABLES");
    crate::infra::paged(
        rows,
        q,
        pre,
        hub_core::layout::page_rows(&format!("releases/{name}")),
    )
}

/// A query key, blank when absent.
fn key(q: &ViewQuery, k: &str) -> String {
    q.get(k).cloned().unwrap_or_default()
}

/// The table view (`q`, `s`, `sort`, `dir`, the keys the page keeps in its URL), the app whose
/// page is open (`#releases/apps/<name>`, links::Kind::App), read whatever the view hides, and
/// every key, for that page's own tables (`TABLES`).
#[derive(Default)]
pub struct Query {
    pub q: String,
    pub s: String,
    pub sort: String,
    pub dir: String,
    pub app: String,
    pub view: ViewQuery,
}

impl From<ViewQuery> for Query {
    fn from(view: ViewQuery) -> Self {
        Query {
            q: key(&view, "q"),
            s: key(&view, "s"),
            sort: key(&view, "sort"),
            dir: key(&view, "dir"),
            app: key(&view, "app"),
            view,
        }
    }
}

/// The Apps page under the view (`hub_core::releases::page`), with what the rest of the tab reads
/// beside it: the build tags the Queue build dialog offers, the reads' errors, the opened app.
#[derive(Serialize)]
struct Shown<'a> {
    page: Vec<hub_core::view::Section>,
    /// The newest build tags of each app (`TAGS_PER_APP`), newest app first, each once.
    tags: Vec<&'a str>,
    errors: &'a [hub_core::display::Shown],
    /// `Releases::needs_look`: the count on the Apps inner tab.
    look: bool,
    /// The app this read was asked for (`Query::app`), so a page can tell a read still on its way
    /// from an app the snapshot does not have.
    #[serde(skip_serializing_if = "str::is_empty")]
    asked: &'a str,
    /// The app `Query::app` names, absent when none is asked or no app has that name, and the
    /// records its cells link to.
    #[serde(skip_serializing_if = "Option::is_none")]
    app: Option<&'a App>,
    #[serde(skip_serializing_if = "Option::is_none")]
    app_links: Option<BTreeMap<std::borrow::Cow<'static, str>, String>>,
    /// The open app's channels, history and builds as tables, each under its own view.
    #[serde(skip_serializing_if = "Option::is_none")]
    tables: Option<Map<String, Value>>,
}

/// An app's page's lists from the snapshot, each under the view `q` asks for.
fn app_tables(a: &App, q: &ViewQuery) -> Map<String, Value> {
    let mut t = Map::new();
    t.insert("channels".into(), table_of(&a.channels, q, "channels"));
    t.insert("history".into(), table_of(&a.history, q, "history"));
    t.insert("builds".into(), table_of(&a.builds, q, "builds"));
    t
}

/// How many of an app's newest releases the Queue build dialog offers as tags.
const TAGS_PER_APP: usize = 6; // mechanism: the dialog's list length, carried over from releases.js, not an operator choice

fn render(s: &Releases, q: &Query) -> String {
    let o = page::Opts {
        apps: View::new::<App>(&q.q, &q.s, &q.sort, &q.dir),
        runs: s.release_runs.as_ref(),
        now: hub_core::jobs::now(),
    };
    let mut tags: Vec<&str> = vec![];
    for h in s
        .apps
        .iter()
        .flat_map(|a| a.history.iter().take(TAGS_PER_APP))
    {
        if !tags.contains(&h.tag.as_str()) {
            tags.push(&h.tag);
        }
    }
    let app = (!q.app.is_empty())
        .then(|| s.apps.iter().find(|a| a.project == q.app))
        .flatten();
    let out = Shown {
        page: page::page(s, &o),
        tags,
        errors: &s.errors,
        look: s.needs_look(),
        asked: &q.app,
        app,
        app_links: app.map(|a| hub_core::table::links(&[a]).pop().unwrap_or_default()),
        tables: app.map(|a| app_tables(a, &q.view)),
    };
    serde_json::to_string(&out).unwrap_or_else(|e| failed(&["page"], e.to_string()))
}

/// The view `q` asks for, over a read of its own joined to the queue `items`, each app with its
/// build runs from the builds read Release runs lists (`builds::current`, kept a few seconds).
pub async fn get(q: Query, (items, queue_error): (Vec<Item>, Option<String>)) -> String {
    let runs = crate::builds::current((items.clone(), None)).await;
    let read = move || {
        let mut r = releases::read(&System, &items);
        r.errors
            .extend(queue_error.map(|e| hub_core::display::Shown::note(&e)));
        r.with_checks(&tab_checks(&r.check_groups()));
        match runs {
            Ok(b) => {
                r.with_builds(&b.rows);
                r.release_runs = Some(b.release_line());
            }
            Err(e) => {
                r.errors
                    .push(hub_core::display::Shown::note(&format!("build runs: {e}")));
                r.release_runs = Some(hub_core::count_line::CountLine::unread(
                    "Release runs",
                    hub_core::links::Link::to(hub_core::links::Kind::ReleaseRuns, ""),
                ));
            }
        }
        r
    };
    match off(read).await {
        Ok(s) => render(&s, &q),
        Err(e) => failed(&["page"], e),
    }
}

/// Releases > Timeline's project and window (`hub_core::lanes::WINDOWS`); empty is the default.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct LanesQuery {
    pub project: String,
    pub window: String,
}

/// Releases > Timeline: one project's CI and release lanes (`hub_core::lanes::build`), over the
/// builds read Release runs shares (`builds::current`) and a releases read of its own.
pub async fn lanes(q: LanesQuery, (items, queue_error): (Vec<Item>, Option<String>)) -> String {
    let runs = crate::builds::current((items.clone(), None)).await;
    let read = move || {
        let mut rel = releases::read(&System, &items);
        rel.errors
            .extend(queue_error.map(|e| hub_core::display::Shown::note(&e)));
        let b = runs.unwrap_or_else(|e| {
            Arc::new(hub_core::builds::Builds {
                errors: vec![hub_core::display::Shown::note(&format!("build runs: {e}"))],
                ..Default::default()
            })
        });
        let flow = hub_core::lanes::build(&b, &rel, &q.project, &q.window, hub_core::jobs::now());
        serde_json::to_string(&flow).unwrap_or_else(|e| flow_failed(e.to_string()))
    };
    tokio::task::spawn_blocking(read)
        .await
        .unwrap_or_else(|e| flow_failed(e.to_string()))
}

/// A Flow read that failed: an empty `Flow` naming why, so the page draws its error, not a
/// shape it cannot read.
fn flow_failed(e: String) -> String {
    let flow = hub_core::lanes::Flow {
        errors: vec![hub_core::display::Shown::note(&e)],
        ..Default::default()
    };
    serde_json::to_string(&flow).unwrap_or_default()
}

/// A page's reads: the releases snapshot, the build runs (an empty read naming why when they
/// failed), and every error either read, or the queue, gave.
fn page_reads(
    items: &[Item],
    queue_error: Option<String>,
    runs: Result<Arc<hub_core::builds::Builds>, String>,
) -> (Releases, Arc<hub_core::builds::Builds>, Vec<String>) {
    let rel = releases::read(&System, items);
    let mut errors: Vec<String> = rel.errors.iter().map(|e| e.full().to_string()).collect();
    errors.extend(queue_error);
    let b = runs.unwrap_or_else(|e| {
        Arc::new(hub_core::builds::Builds {
            errors: vec![hub_core::display::Shown::note(&format!("build runs: {e}"))],
            ..Default::default()
        })
    });
    errors.extend(b.errors.iter().map(|e| e.full().to_string()));
    (rel, b, errors)
}

/// `#releases/apps/<app>/<version>` (`hub_core::release_page`): the app's cuts of the version
/// (`app`, and `version`, `0.5.3` or one cut's tag), their runs from the builds read Release runs
/// shares, and those runs' jobs from the archive; the cuts also as a table under the view `q`
/// asks for. An unknown app or a version with no cut is a 404.
pub async fn release(
    q: ViewQuery,
    (items, queue_error): (Vec<Item>, Option<String>),
) -> Result<String, (StatusCode, String)> {
    let runs = crate::builds::current((items.clone(), None)).await;
    let read = move || {
        let (rel, b, errors) = page_reads(&items, queue_error, runs);
        let (name, version) = (key(&q, "app"), key(&q, "version"));
        let app = rel.apps.iter().find(|a| a.project == name).ok_or_else(|| {
            let why = rel
                .errors
                .first()
                .map(|e| e.full().to_string())
                .unwrap_or_default();
            (
                StatusCode::NOT_FOUND,
                format!("no such app: {name} {why}").trim().to_string(),
            )
        })?;
        let keys = hub_core::release_page::run_keys(app, &b.rows, &version);
        let jobs = hub_core::builds::Paths::from_env().jobs;
        let records = hub_core::release_page::records(&jobs, &keys);
        let page = hub_core::release_page::build(app, &b.rows, &records, &version).ok_or((
            StatusCode::NOT_FOUND,
            format!("{name} has no tag of version {version}"),
        ))?;
        let tables = json!({ "cuts": table_of(&page.cuts, &q, "cuts") });
        Ok(
            json!({ "asked": version, "page": page, "errors": errors, "tables": tables })
                .to_string(),
        )
    };
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// `#releases/versions/<project>/<version>` (`hub_core::version_page`, `project` and `version`):
/// the rows aimed at the version, then each app's cut of it, from the same reads as the release
/// page. A 404 when no app of the project has a cut of it and no row names it.
pub async fn version(
    q: ViewQuery,
    (items, queue_error): (Vec<Item>, Option<String>),
) -> Result<String, (StatusCode, String)> {
    let runs = crate::builds::current((items.clone(), None)).await;
    let read = move || {
        let (rel, b, errors) = page_reads(&items, queue_error, runs);
        let paths = hub_core::builds::Paths::from_env();
        let (project, version) = (key(&q, "project"), key(&q, "version"));
        let page = hub_core::version_page::read(
            &System, &rel, &b.rows, &items, &paths, &project, &version,
        )
        .ok_or((
            StatusCode::NOT_FOUND,
            format!("{project} has no cut of version {version} and no row names it"),
        ))?;
        Ok(version_json(&page, &errors, &q))
    };
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// A version's page with its rows, apps and every app's cuts as tables under the view `q` asks
/// for. Each app's release page rides once, in `page.apps` (its pipeline); the rows only in their
/// table.
fn version_json(page: &hub_core::version_page::Page, errors: &[String], q: &ViewQuery) -> String {
    let cuts: Vec<&hub_core::release_page::Cut> = page
        .apps
        .iter()
        .filter_map(|a| a.page.as_ref())
        .flat_map(|p| &p.cuts)
        .collect();
    let mut apps = table_of(&page.apps, q, "apps");
    for r in apps["rows"].as_array_mut().into_iter().flatten() {
        if let Some(o) = r.as_object_mut() {
            o.remove("page");
        }
    }
    let tables = json!({ "rows": table_of(&page.rows, q, "rows"), "apps": apps, "cuts": table_of(&cuts, q, "cuts") });
    let mut body = json!({ "page": page, "errors": errors, "tables": tables });
    if let Some(p) = body["page"].as_object_mut() {
        p.remove("rows");
    }
    body.to_string()
}

/// An app's status page (`hub_core::app_status`) with its incidents as the `incidents` table under
/// the view the page's `ri` keys ask for, sent once.
pub fn app_page(p: &AppStatus, q: &ViewQuery) -> String {
    crate::infra::with_tables(
        p,
        [("incidents", table_of(&p.incidents, q, "incidents"))],
        |_| {},
    )
}

impl crate::infra::Pages<AppStatus> {
    /// `#releases/apps/<app>`'s read (`hub_core::app_status`): release-state and eight
    /// VictoriaMetrics queries, so it is kept `CACHE_SECS` like a machine's page, and each request
    /// draws its own view of it (`app_page`).
    pub async fn app(&self, app: String, q: ViewQuery) -> Result<String, (StatusCode, String)> {
        let a = app.clone();
        let page = self
            .get(app, async move {
                let now = hub_core::jobs::now();
                move || hub_core::app_status::read(&System, &a, now)
            })
            .await?;
        crate::infra::as_json(page, q, app_page).await
    }
}

/// Which tag of which project; no tag is the project's newest release.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ChangelogQuery {
    pub project: String,
    pub tag: String,
}

/// The body for one tag's changelog, or the status and words of why there is none: 400 for a
/// query the collector is never asked, 502 for its own failure.
fn changelog_body(runner: &dyn Runner, q: &ChangelogQuery) -> Result<String, (StatusCode, String)> {
    let tag = Some(q.tag.as_str()).filter(|t| !t.is_empty());
    if !releases::askable(&q.project, tag) {
        return Err((
            StatusCode::BAD_REQUEST,
            "a project and a tag name are required".into(),
        ));
    }
    let c =
        releases::changelog(runner, &q.project, tag).map_err(|e| (StatusCode::BAD_GATEWAY, e))?;
    serde_json::to_string(&c).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// The changelog opened last, kept for its project and tag: a tag's changelog does not change,
/// and a project's newest moves with a release snapshot (the watcher outdates it).
pub(crate) static CHANGELOG: ReadCache<String, CHANGELOG_SECS, (String, String)> =
    ReadCache::new("changelog");
// mechanism: a backstop for a missed snapshot event; the event outdates it first
const CHANGELOG_SECS: u64 = 300;

/// What `tag` of `project` shipped, with the tags to pick from (docs/operations/release-state.md).
/// A refusal or failure is answered with its status and not kept.
pub async fn changelog(UrlQuery(q): UrlQuery<ChangelogQuery>) -> Response {
    let key = (q.project.clone(), q.tag.clone());
    let read = async move {
        match tokio::task::spawn_blocking(move || changelog_body(&System, &q)).await {
            Ok(r) => r,
            Err(e) => Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
        }
    };
    match CHANGELOG.get(key, read).await {
        Ok(body) => (
            [(header::CONTENT_TYPE, "application/json")],
            String::clone(&body),
        )
            .into_response(),
        Err(e) => e.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_flow_read_is_still_a_flow_that_names_the_error() {
        let v: serde_json::Value = serde_json::from_str(&flow_failed("boom".into())).unwrap();
        for k in ["projects", "windows", "keys", "ci", "release"] {
            assert!(v[k].is_array(), "{k}: {v}");
        }
        assert_eq!(v["errors"][0]["text"], "boom");
        assert_eq!(v["errors"].as_array().unwrap().len(), 1);
    }

    struct Says(Result<String, String>);
    impl Runner for Says {
        fn run(&self, _: &[String]) -> Result<String, String> {
            self.0.clone()
        }
    }

    fn ask(project: &str, tag: &str) -> ChangelogQuery {
        ChangelogQuery {
            project: project.into(),
            tag: tag.into(),
        }
    }

    #[test]
    fn a_changelog_body_is_the_collectors_answer_and_its_failure_is_said() {
        let ok = Says(Ok(
            r#"{"project":"p","tag":"p-v1","tags":["p-v1"],"text":"- a"}"#.into(),
        ));
        let v: serde_json::Value =
            serde_json::from_str(&changelog_body(&ok, &ask("p", "")).unwrap()).unwrap();
        assert_eq!(
            (v["tag"].as_str(), v["tags"][0].as_str()),
            (Some("p-v1"), Some("p-v1"))
        );
        let no = Says(Err("release-state: x is not a release tag of p".into()));
        let (status, words) = changelog_body(&no, &ask("p", "x")).unwrap_err();
        assert!(status == StatusCode::BAD_GATEWAY && words.contains("not a release tag"));
        for (p, t) in [("", ""), ("-h", ""), ("p", "-h")] {
            let (status, _) = changelog_body(&ok, &ask(p, t)).unwrap_err();
            assert_eq!(status, StatusCode::BAD_REQUEST, "{p:?} {t:?}");
        }
    }

    fn app(project: &str, level: releases::Level) -> App {
        App {
            project: project.into(),
            status: "ok".into(),
            level,
            ..Default::default()
        }
    }

    fn sample() -> Releases {
        Releases {
            at: 300,
            question: hub_core::display::Shown::sub("What is deployed where?"),
            summary: hub_core::display::Shown::sub("2 apps: 1 drift, 1 ok"),
            gaps: hub_core::display::Shown::note("1 channel not read: steam 403 (1)"),
            coverage: hub_core::display::Shown::note("prev 2/2, deployed 1/2"),
            apps: vec![
                app("game", releases::Level::Bad),
                app("site", releases::Level::Ok),
            ],
            ..Default::default()
        }
    }

    fn body(q: Query) -> serde_json::Value {
        serde_json::from_str(&render(&sample(), &q)).unwrap()
    }

    /// The served Apps table (`page::page`'s one `table` part).
    fn apps(v: &serde_json::Value) -> &serde_json::Value {
        v["page"][0]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["kind"] == "table")
            .unwrap()
    }

    fn projects(v: &serde_json::Value) -> Vec<&str> {
        apps(v)["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["go"]["pick"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn the_plain_view_lists_every_app_and_says_what_it_could_not_read() {
        let v = body(Query::default());
        assert_eq!(
            projects(&v),
            ["game", "site"],
            "nothing folded: the green app shows too"
        );
        let page = v["page"].to_string();
        assert!(page.contains("1 channel not read: steam 403 (1)"), "{page}");
        assert!(page.contains("prev 2/2, deployed 1/2"), "{page}");
        assert!(
            page.contains("Snapshot taken"),
            "a fixture snapshot is long past the cadence: {page}"
        );
        assert_eq!(apps(&v)["view"]["total"], 2);
    }

    #[test]
    fn a_chip_keeps_the_apps_under_it() {
        let v = body(Query {
            s: "ok".into(),
            ..Default::default()
        });
        assert_eq!(projects(&v), ["site"]);
    }

    #[test]
    fn an_app_page_reads_its_app_whatever_the_view_hides_and_links_its_project() {
        let v = body(Query {
            s: "ok".into(),
            app: "game".into(),
            ..Default::default()
        });
        assert_eq!(projects(&v).len(), 1, "the view still applies");
        assert_eq!(v["app"]["project"], "game");
        assert_eq!(v["app_links"]["project"], "#projects/game");
        let none = body(Query {
            app: "nope".into(),
            ..Default::default()
        });
        assert!(none.get("app").is_none() && body(Query::default()).get("app").is_none());
        assert_eq!(
            none["asked"], "nope",
            "an unknown app's read says what it was asked"
        );
        assert!(body(Query::default()).get("asked").is_none());
    }

    fn view(pairs: &[(&str, &str)]) -> ViewQuery {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn an_app_pages_tables_read_their_own_prefixed_view_keys() {
        let mut s = sample();
        s.apps[0].channels = ["prod", "beta"]
            .map(|c| releases::Release {
                channel: c.into(),
                ..Default::default()
            })
            .to_vec();
        let q = Query::from(view(&[("app", "game"), ("rcq", "channel:prod"), ("q", "")]));
        let v: Value = serde_json::from_str(&render(&s, &q)).unwrap();
        assert_eq!(projects(&v).len(), 2, "the Apps table keeps its own view");
        let ch = &v["tables"]["channels"];
        assert_eq!(ch["rows"].as_array().unwrap().len(), 1);
        assert_eq!(ch["rows"][0]["channel"], "prod");
        assert_eq!(ch["table"]["total"], 2);
        assert!(
            v["tables"]["history"]["table"].is_object() && v["tables"]["builds"]["rows"].is_array()
        );
        assert!(
            body(Query::default()).get("tables").is_none(),
            "no app, no app tables"
        );
    }

    #[test]
    fn an_app_status_page_sends_its_incidents_as_a_table_under_ri() {
        use hub_core::app_status::Incident;
        let inc = |check: &str, from: i64, to: Option<i64>| Incident {
            check_name: check.into(),
            from,
            to,
            fails: 1,
            text: hub_core::display::Shown::default(),
        };
        let p = AppStatus {
            app: "home".into(),
            groups: vec![],
            unchecked: vec![],
            banner: hub_core::display::Shown::default(),
            level: hub_core::releases::Level::Ok,
            newest: None,
            context: vec![],
            checks: vec![],
            incidents: vec![inc("home", 10, None), inc("api", 5, Some(8))],
            monitor: None,
            errors: vec![],
            at: 0,
        };
        let v: Value = serde_json::from_str(&app_page(&p, &view(&[("ris", "ongoing")]))).unwrap();
        assert!(
            v.get("incidents").is_none(),
            "the incidents ride once, in the table"
        );
        let t = &v["tables"]["incidents"];
        assert_eq!(t["rows"].as_array().unwrap().len(), 1);
        assert_eq!(t["rows"][0]["check"], "home");
        assert_eq!(v["app"], "home", "the page's own fields stay");
    }

    #[test]
    fn a_version_page_lists_every_apps_cuts_in_one_table_and_its_rows_once() {
        use hub_core::release_page::{Cut, Page as Release};
        use hub_core::version_page::{AppRelease, Page, Row};
        let cut = |app: &str, state: &str| Cut {
            app: app.into(),
            tag: format!("{app}-v1"),
            state: state.into(),
            ..Default::default()
        };
        let app = |name: &str, state: &str| AppRelease {
            app: name.into(),
            page: Some(Release {
                cuts: vec![cut(name, state)],
                ..Default::default()
            }),
            ..Default::default()
        };
        let page = Page {
            rows: vec![Row {
                id: "ar-1".into(),
                state: "open".into(),
                ..Default::default()
            }],
            apps: vec![app("game", "red"), app("site", "green")],
            ..Default::default()
        };
        let q = view(&[("rkq", "app:site"), ("rvs", "open")]);
        let v: Value = serde_json::from_str(&version_json(&page, &[], &q)).unwrap();
        assert_eq!(v["tables"]["cuts"]["rows"].as_array().unwrap().len(), 1);
        assert_eq!(v["tables"]["cuts"]["rows"][0]["app"], "site");
        assert_eq!(v["tables"]["cuts"]["table"]["total"], 2);
        assert_eq!(v["tables"]["rows"]["rows"][0]["id"], "ar-1");
        assert!(
            v["page"].get("rows").is_none(),
            "the rows ride once, in their table"
        );
        assert!(v["tables"]["apps"]["rows"][0].get("page").is_none());
        assert!(
            v["page"]["apps"][0]["page"].is_object(),
            "the pipelines keep their pages"
        );
    }

    #[test]
    fn every_releases_table_has_its_own_prefix() {
        let mut pre: Vec<&str> = TABLES.iter().map(|(_, p)| *p).collect();
        pre.push("");
        let n = pre.len();
        pre.sort();
        pre.dedup();
        assert_eq!(pre.len(), n, "{TABLES:?}");
    }
}
