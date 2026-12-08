//! The Releases tab: every app with what is deployed where, its channels on open, from hub-core's
//! `releases`. The list is filtered and sorted here by `hub_core::table`, so the page only draws.
//! No read cache for the snapshot: it is one small file, and a new snapshot pushes the `releases`
//! event. The apps' build runs come from the builds read and its cache; their CHECKS cell from
//! `app_status::badges`, two VictoriaMetrics calls kept `CHECKS_SECS`, since the page re-reads
//! every minute while it shows (Prometheus has no push); a project page's checks line keeps its
//! own read, so opening a project does not evict the tab's.

use crate::cache::{failed, ReadCache};
use axum::extract::Query as UrlQuery;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use hub_core::queue::Item;
use hub_core::releases::{self, App, Releases};
use hub_core::session_actions::{Runner, System};
use hub_core::table::{Summary, View};
use serde::{Deserialize, Serialize};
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

/// The table view (`q`, `s`, `sort`, `dir`, the keys the page keeps in its URL) and the app whose
/// page is open (`#releases/apps/<name>`, links::Kind::App), read whatever the view hides.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Query {
    pub q: String,
    pub s: String,
    pub sort: String,
    pub dir: String,
    pub app: String,
}

/// The read with the view applied: the apps drawn, the channels it could not read, the controls.
#[derive(Serialize)]
struct Shown<'a> {
    at: i64,
    gaps: &'a str,
    /// `Releases::coverage`: how full each history column is, over every app.
    coverage: &'a str,
    /// `Releases::state`: whether the snapshot is older than the collector's cadence.
    reading: hub_core::reading::State,
    rows: Vec<&'a App>,
    errors: &'a [String],
    /// `Releases::needs_look`: the count on the Apps inner tab.
    look: bool,
    table: Summary,
    /// The words a cell says when the fact is absent (`releases::BLANKS`), which the page dims.
    blanks: &'static [&'static str],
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
}

fn render(s: &Releases, q: &Query) -> String {
    let view = View::new::<App>(&q.q, &q.s, &q.sort, &q.dir);
    let (rows, table) = view.summary(&s.apps);
    let app = (!q.app.is_empty())
        .then(|| s.apps.iter().find(|a| a.project == q.app))
        .flatten();
    let out = Shown {
        at: s.at,
        gaps: &s.gaps,
        coverage: &s.coverage,
        reading: s.state(hub_core::jobs::now()),
        rows,
        errors: &s.errors,
        look: s.needs_look(),
        table,
        blanks: &releases::BLANKS,
        asked: &q.app,
        app,
        app_links: app.map(|a| hub_core::table::links(&[a]).pop().unwrap_or_default()),
    };
    serde_json::to_string(&out).unwrap_or_else(|e| failed(&["rows"], e.to_string()))
}

/// The view `q` asks for, over a read of its own joined to the queue `items`, each app with its
/// build runs from the builds read Release runs lists (`builds::current`, kept a few seconds).
pub async fn get(q: Query, (items, queue_error): (Vec<Item>, Option<String>)) -> String {
    let runs = crate::builds::current((items.clone(), None)).await;
    let read = move || {
        let mut r = releases::read(&System, &items);
        r.errors.extend(queue_error);
        r.with_checks(&tab_checks(&r.check_groups()));
        match runs {
            Ok(b) => {
                r.with_builds(&b.rows);
                r.release_runs = Some(b.release_line());
            }
            Err(e) => {
                r.errors.push(format!("build runs: {e}"));
                r.release_runs = Some(hub_core::count_line::CountLine::unread(
                    "Release runs",
                    hub_core::links::Link::to(hub_core::links::Kind::ReleaseRuns, ""),
                ));
            }
        }
        r
    };
    match tokio::task::spawn_blocking(read).await {
        Ok(s) => render(&s, &q),
        Err(e) => failed(&["rows"], e.to_string()),
    }
}

/// Releases > Flow's project and window (`hub_core::lanes::WINDOWS`); empty is the default.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct LanesQuery {
    pub project: String,
    pub window: String,
}

/// Releases > Flow: one project's CI and release lanes (`hub_core::lanes::build`), over the
/// builds read Release runs shares (`builds::current`) and a releases read of its own.
pub async fn lanes(q: LanesQuery, (items, queue_error): (Vec<Item>, Option<String>)) -> String {
    let runs = crate::builds::current((items.clone(), None)).await;
    let read = move || {
        let mut rel = releases::read(&System, &items);
        rel.errors.extend(queue_error);
        let b = runs.unwrap_or_else(|e| {
            Arc::new(hub_core::builds::Builds {
                errors: vec![format!("build runs: {e}")],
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
        errors: vec![e],
        ..Default::default()
    };
    serde_json::to_string(&flow).unwrap_or_default()
}

/// One release's page: the app and the version (`0.5.3`) or one cut's tag after the app page's
/// slash (`#releases/apps/<app>/<version>`).
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ReleaseQuery {
    pub app: String,
    pub version: String,
}

/// A page's reads: the releases snapshot, the build runs (an empty read naming why when they
/// failed), and every error either read, or the queue, gave.
fn page_reads(
    items: &[Item],
    queue_error: Option<String>,
    runs: Result<Arc<hub_core::builds::Builds>, String>,
) -> (Releases, Arc<hub_core::builds::Builds>, Vec<String>) {
    let rel = releases::read(&System, items);
    let mut errors: Vec<String> = rel.errors.clone();
    errors.extend(queue_error);
    let b = runs.unwrap_or_else(|e| {
        Arc::new(hub_core::builds::Builds {
            errors: vec![format!("build runs: {e}")],
            ..Default::default()
        })
    });
    errors.extend(b.errors.iter().cloned());
    (rel, b, errors)
}

/// `#releases/apps/<app>/<version>` (`hub_core::release_page`): the app's cuts of the version,
/// their runs from the builds read Release runs shares, and those runs' jobs from the archive. An
/// unknown app or a version with no cut is a 404.
pub async fn release(
    q: ReleaseQuery,
    (items, queue_error): (Vec<Item>, Option<String>),
) -> Result<String, (StatusCode, String)> {
    let runs = crate::builds::current((items.clone(), None)).await;
    let read = move || {
        let (rel, b, errors) = page_reads(&items, queue_error, runs);
        let app = rel
            .apps
            .iter()
            .find(|a| a.project == q.app)
            .ok_or_else(|| {
                let why = rel.errors.first().cloned().unwrap_or_default();
                (
                    StatusCode::NOT_FOUND,
                    format!("no such app: {} {why}", q.app).trim().to_string(),
                )
            })?;
        let keys = hub_core::release_page::run_keys(app, &b.rows, &q.version);
        let jobs = hub_core::builds::Paths::from_env().jobs;
        let records = hub_core::release_page::records(&jobs, &keys);
        let page = hub_core::release_page::build(app, &b.rows, &records, &q.version).ok_or((
            StatusCode::NOT_FOUND,
            format!("{} has no tag of version {}", q.app, q.version),
        ))?;
        serde_json::to_string(
            &serde_json::json!({ "asked": q.version, "page": page, "errors": errors }),
        )
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    };
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// `/api/releases/version?project=&version=`, a version page's read.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct VersionQuery {
    pub project: String,
    pub version: String,
}

/// `#releases/versions/<project>/<version>` (`hub_core::version_page`): the rows aimed at the
/// version, then each app's cut of it, from the same reads as the release page. A 404 when no app
/// of the project has a cut of it and no row names it.
pub async fn version(
    q: VersionQuery,
    (items, queue_error): (Vec<Item>, Option<String>),
) -> Result<String, (StatusCode, String)> {
    let runs = crate::builds::current((items.clone(), None)).await;
    let read = move || {
        let (rel, b, errors) = page_reads(&items, queue_error, runs);
        let paths = hub_core::builds::Paths::from_env();
        let page = hub_core::version_page::read(
            &System, &rel, &b.rows, &items, &paths, &q.project, &q.version,
        )
        .ok_or((
            StatusCode::NOT_FOUND,
            format!(
                "{} has no cut of version {} and no row names it",
                q.project, q.version
            ),
        ))?;
        serde_json::to_string(&serde_json::json!({ "page": page, "errors": errors }))
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
    };
    tokio::task::spawn_blocking(read)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

impl crate::infra::Pages {
    /// `#releases/apps/<app>`'s read (`hub_core::app_status`): release-state and eight
    /// VictoriaMetrics queries, so it is kept `CACHE_SECS` like a machine's page.
    pub async fn app(&self, app: String) -> Result<String, (StatusCode, String)> {
        let a = app.clone();
        self.get(app, async move {
            let now = hub_core::jobs::now();
            move || {
                hub_core::app_status::read(&System, &a, now)
                    .and_then(|p| serde_json::to_string(&p).map_err(|e| e.to_string()))
            }
        })
        .await
        .map(|s| (*s).clone())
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
/// and a project's newest moves with a release snapshot (`outdate`, from the watcher).
static CHANGELOG: ReadCache<String, CHANGELOG_SECS, (String, String)> = ReadCache::new("changelog");
// mechanism: a backstop for a missed snapshot event; the event outdates it first
const CHANGELOG_SECS: u64 = 300;

/// release-state wrote a snapshot: the next changelog answers the kept one and reads behind it.
pub fn outdate() {
    CHANGELOG.outdate();
}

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
        assert_eq!(v["errors"], serde_json::json!(["boom"]));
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
            question: "What is deployed where?".into(),
            summary: hub_core::display::Shown::sub("2 apps: 1 drift, 1 ok"),
            gaps: "1 channel not read: steam 403 (1)".into(),
            coverage: "prev 2/2, deployed 1/2".into(),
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

    #[test]
    fn the_plain_view_lists_every_app_and_says_what_it_could_not_read() {
        let v = body(Query::default());
        let rows: Vec<&str> = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["project"].as_str().unwrap())
            .collect();
        assert_eq!(
            rows,
            ["game", "site"],
            "nothing folded: the green app shows too"
        );
        assert!(v.get("fold").is_none());
        assert_eq!(v["gaps"], "1 channel not read: steam 403 (1)");
        assert_eq!(v["coverage"], "prev 2/2, deployed 1/2");
        assert_eq!(v["table"]["total"], 2);
        assert_eq!(
            v["reading"]["state"], "stale",
            "a fixture snapshot is long past the cadence"
        );
    }

    #[test]
    fn a_chip_keeps_the_apps_under_it() {
        let v = body(Query {
            s: "ok".into(),
            ..Default::default()
        });
        assert_eq!(v["rows"].as_array().unwrap().len(), 1);
        assert_eq!(v["rows"][0]["project"], "site");
    }

    #[test]
    fn an_app_page_reads_its_app_whatever_the_view_hides_and_links_its_project() {
        let v = body(Query {
            s: "ok".into(),
            app: "game".into(),
            ..Default::default()
        });
        assert_eq!(
            v["rows"].as_array().unwrap().len(),
            1,
            "the view still applies"
        );
        assert_eq!(v["app"]["project"], "game");
        assert_eq!(v["app_links"]["project"], "#projects/game");
        assert_eq!(v["blanks"][0], "none declared");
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
}
