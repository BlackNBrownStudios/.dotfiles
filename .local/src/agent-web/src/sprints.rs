//! Projects' Sprints inner tab and an opened project's Sprint inner tab (`/api/sprints`): the
//! open and queued release windows with their times worked out now (`hub_core::tasks::SprintRow`)
//! as one shared table under the `sw` key prefix, whose open and queued chips split them. Unscoped
//! it adds each project's last score from the kept projects read (`sl`); scoped, the project's
//! scored past (`sh`). A project's By area across sprints table is `/api/sprints/across` (`sa`,
//! `hub_core::sprint_page::read_across`), kept apart so the open window never waits on one notes
//! read per window. `/api/sprints/page` is one window's own page (`hub_core::sprint_page`): its
//! rows under `sp` and its By area rollup under `sb`. The words are hub-core's, so the TUI's tab
//! says the same.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use hub_core::layout::page_rows;
use hub_core::session_actions::System;
use hub_core::table::Keys;
use hub_core::tasks::{self, Feed};
use hub_core::{project_sprints, sprint_page};
use serde_json::{json, Value};

use crate::cache::ReadCache;
use crate::{bad, ApiResult, Shared};

type Q = HashMap<String, String>;

/// `(key, head)` pairs as the `{key: head}` object a table's header is drawn from.
fn heads<'a>(pairs: impl IntoIterator<Item = &'a (&'a str, &'a str)>) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .map(|(k, h)| ((*k).to_string(), json!(h)))
            .collect(),
    )
}

/// Whose windows: `scope=<profile>/<project>`, blank for every project's; anything else is refused.
fn scope_of(q: &Q) -> Result<&str, (StatusCode, String)> {
    let scope = q.get("scope").map_or("", String::as_str);
    if !scope.is_empty() && !scope.contains('/') {
        let why = format!("scope is <profile>/<project>, not {scope}");
        return Err(bad(StatusCode::BAD_REQUEST, why));
    }
    Ok(scope)
}

/// The windows in scope at `now`, soonest cut first, as the `sw` view of them, with the column
/// heads of every table the Sprints and Sprint tabs draw (the windows', Past's, Last score's, and
/// By area across sprints' area column).
fn shown(f: &Feed, scope: Option<(&str, &str)>, now: chrono::NaiveDateTime, q: &Q) -> Value {
    let rows = f.sprint_rows(scope, now);
    let (kept, table) = Keys::of(q, "sw").cut(&rows, page_rows("sprints/windows"));
    json!({
        "rows": kept,
        "table": table,
        "heads": heads(&tasks::SPRINT_HEADS),
        "past_heads": heads(&project_sprints::PAST_HEADS),
        "last_heads": heads(&project_sprints::LAST_HEADS),
        "group_head": sprint_page::GROUP_HEAD,
    })
}

/// A project's scored windows, each linked to its page, as the `sh` view of them.
fn past_json(past: &[project_sprints::Past], profile: &str, project: &str, q: &Q, out: &mut Value) {
    let mut past = past.to_vec();
    for w in &mut past {
        w.link = Some(sprint_page::link(profile, project, &w.window.version));
    }
    let (kept, table) = Keys::of(q, "sh").cut(&past, page_rows("sprints/past"));
    out["past"] = json!(kept);
    out["past_table"] = json!(table);
}

/// Each project's scored past, kept so a keystroke in a table's search narrows the kept rows
/// instead of running `notes` again; a stale read answers and refreshes behind. The feed is the
/// Board's kept joined one (`board::joined`), and the windows' times are worked out at each
/// request from it.
static PAST: ReadCache<Vec<project_sprints::Past>, 60, String> = ReadCache::new("sprints-past");
static PAGE: ReadCache<sprint_page::Page, 15, String> = ReadCache::new("sprints-page");

/// A queue change: the windows and pages built on the feed answer once more and refresh behind,
/// and the page reads again when the refresh lands (`cache::ready`).
pub fn outdate() {
    PAGE.outdate();
    ACROSS.outdate();
}

/// A write this server made (a board row closed, moved or added): the next request is answered
/// from the kept reads at once and they refresh behind it; their `ready` redraws the page.
pub fn clear() {
    PAGE.clear();
}

async fn feed(s: &Shared) -> Result<Arc<Feed>, String> {
    crate::board::joined(s.queue.reads().await).await
}

pub async fn get(State(s): State<Shared>, Query(q): Query<Q>) -> ApiResult<Json<Value>> {
    let scope = scope_of(&q)?;
    let f = feed(&s)
        .await
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    let now = chrono::Local::now().naive_local();
    let one = scope.split_once('/');
    let mut out = shown(&f, one, now, &q);
    if let Some((profile, project)) = one {
        let name = project.to_string();
        let read = crate::cache::off(move || project_sprints::past(&System, &name));
        let (rows, errors) = match PAST
            .get(project.to_string(), async move { read.await? })
            .await
        {
            Ok(rows) => (rows, Vec::new()),
            Err(e) => (Arc::default(), vec![e]),
        };
        past_json(&rows, profile, project, &q, &mut out);
        out["errors"] = json!(errors);
    } else {
        let cards = crate::projects::kept()
            .await
            .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
        let last = project_sprints::last_scores(&cards.cards);
        let (kept, table) = Keys::of(&q, "sl").cut(&last, page_rows("sprints/last"));
        out["last"] = json!(kept);
        out["last_table"] = json!(table);
    }
    Ok(Json(out))
}

/// The last By area across sprints table, for the one project whose Sprint tab is open: it reads
/// every window, so a resync or queue change answers it from memory and refreshes it behind.
static ACROSS: ReadCache<sprint_page::Across, 60, String> = ReadCache::new("sprints-across");

/// The `sa` view of an across table's lines; `scope` is echoed, so a late answer for another
/// project is never drawn.
fn across_json(a: &sprint_page::Across, scope: &str, q: &Q) -> Value {
    let (kept, table) = Keys::of(q, "sa").cut(&a.lines, page_rows("sprints/across"));
    json!({
        "scope": scope,
        "heads": a.heads,
        "lines": kept,
        "table": table,
        "errors": a.errors,
    })
}

/// `scope=<profile>/<project>`'s By area across sprints table: its scored history plus the open
/// window the feed names (a queued one has no row done yet). A feed that fails is said in its errors.
pub async fn across(State(s): State<Shared>, Query(q): Query<Q>) -> ApiResult<Json<Value>> {
    let scope = scope_of(&q)?.to_string();
    let Some((profile, project)) = scope.split_once('/') else {
        return Err(bad(StatusCode::BAD_REQUEST, "scope is <profile>/<project>"));
    };
    let (profile, project) = (profile.to_string(), project.to_string());
    let f = feed(&s).await;
    let read = move || {
        let now = chrono::Local::now().naive_local();
        let (open, note) = match f {
            Ok(f) => (sprint_page::open_windows(&f, &profile, &project, now), None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let areas = hub_core::areas::Areas::load();
        let mut a = sprint_page::read_across(&System, areas, &profile, &project, &open);
        a.errors
            .extend(note.map(|e| hub_core::display::Shown::note(&e)));
        a
    };
    let a = ACROSS
        .get(scope.clone(), crate::cache::off(read))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(across_json(&a, &scope, &q)))
}

/// The page the rows are narrowed on: the header, the By area rollup of every row as the `sb`
/// table, then the rows the `sp` view keeps, with both tables' column heads. Neither prefix is
/// the Board tab's (`q`, `s`, `sort`, `dir`). `asked` echoes the version, so a late answer for
/// another page is never drawn.
fn page_json(page: &sprint_page::Page, version: &str, q: &Q) -> Value {
    let (kept, table) = Keys::of(q, "sp").cut(&page.rows, page_rows("sprints/rows"));
    let (areas, area_table) = Keys::of(q, "sb").cut(&page.by_area, page_rows("sprints/area"));
    let mut head = json!(page);
    for drawn in ["rows", "by_area"] {
        head.as_object_mut().map(|h| h.remove(drawn));
    }
    json!({
        "asked": version,
        "page": head,
        "rows": kept,
        "table": table,
        "areas": areas,
        "area_table": area_table,
        "heads": heads(&sprint_page::ROW_HEADS),
        "area_heads": heads(&sprint_page::area_heads(&page.state)),
    })
}

pub async fn page(State(s): State<Shared>, Query(q): Query<Q>) -> ApiResult<Json<Value>> {
    let arg = |k: &str| q.get(k).cloned().unwrap_or_default();
    let (profile, project, version) = (arg("profile"), arg("project"), arg("version"));
    if !hub_core::projects::safe_name(&profile)
        || !hub_core::projects::safe_name(&project)
        || !sprint_page::safe_version(&version)
    {
        return Err(bad(
            StatusCode::BAD_REQUEST,
            format!("refusing {profile}/{project}/{version}"),
        ));
    }
    let key = format!("{profile}/{project}/{version}");
    let f = feed(&s).await;
    let v = version.clone();
    let read = move || {
        // The open and queued windows are the feed's: they are the neighbours a scored history lacks.
        let now = chrono::Local::now().naive_local();
        let (windows, note): (Vec<String>, _) = match f {
            Ok(f) => {
                let rows = f.sprint_rows(Some((&profile, &project)), now);
                (rows.into_iter().map(|r| r.version).collect(), None)
            }
            Err(e) => (Vec::new(), Some(e)),
        };
        let areas = hub_core::areas::Areas::load();
        let mut page = sprint_page::read(&System, areas, &profile, &project, &v, &windows)?;
        page.errors
            .extend(note.map(|e| hub_core::display::Shown::note(&e)));
        Ok::<_, String>(page)
    };
    let page = PAGE
        .get(key, async move { crate::cache::off(read).await? })
        .await
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(page_json(&page, &version, &q)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn windowed() -> Feed {
        Feed {
            sprints: vec![hub_core::tasks::SprintLine {
                profile: "bnb".into(),
                project: "demo".into(),
                version: "v0.3.0".into(),
                done: 1,
                committed: 2,
                cut: Some("2026-01-01T14:00".into()),
                build: "held".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn ask(pairs: &[(&str, &str)]) -> Q {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn at(day: u32) -> chrono::NaiveDateTime {
        chrono::NaiveDate::from_ymd_opt(2026, 1, day)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap()
    }

    #[test]
    fn a_window_is_a_row_with_its_times_read_now_and_the_scope_narrows_it() {
        let none = shown(&Feed::default(), None, at(2), &Q::new());
        assert_eq!(none["rows"], json!([]), "no window, no row");
        assert_eq!(none["heads"]["finish"], "FINISH (7d rate)");
        // Every sprint table's header words ride the read, so sprints.js types none (ui.md rule 15).
        assert_eq!(none["past_heads"]["interrupted"], "INTERRUPTED");
        assert_eq!(none["last_heads"]["line"], "SCORE");
        assert_eq!(none["group_head"], "AREA");
        let all = shown(&windowed(), None, at(2), &Q::new());
        let row = &all["rows"][0];
        assert_eq!(
            (
                &row["project"],
                &row["done"]["text"],
                &row["left"]["text"],
                &row["build"]
            ),
            (
                &json!("demo"),
                &json!("1/2"),
                &json!("over"),
                &json!("held")
            )
        );
        assert_eq!(row["queued"], false);
        assert_eq!(
            shown(&windowed(), Some(("bnb", "other")), at(2), &Q::new())["rows"],
            json!([]),
            "another project's window is not this scope's"
        );
        assert_eq!(
            shown(&windowed(), Some(("bnb", "demo")), at(2), &Q::new())["rows"][0]["version"],
            "v0.3.0"
        );
    }

    #[test]
    fn the_across_table_reads_only_the_scopes_open_window() {
        let mut f = windowed();
        let mut queued = f.sprints[0].clone();
        queued.version = "v0.3.1".into();
        queued.queued = true;
        f.sprints.push(queued);
        assert_eq!(
            sprint_page::open_windows(&f, "bnb", "demo", at(2)),
            ["v0.3.0"],
            "a queued window has no row done yet"
        );
        assert!(sprint_page::open_windows(&f, "bnb", "other", at(2)).is_empty());
    }

    #[test]
    fn a_window_page_sends_the_rollup_of_every_row_and_the_rows_the_view_keeps() {
        let json = r#"{"version":"v0.5.5","state":"open","opened":"2026-11-19","committed":2,
            "delivered":1,"open":1,"dropped":0,"interrupted":0,
            "rows":[{"id":"a-1","type":"fix","area":"ci","title":"x","pts":2,"state":"done","outcome":"delivered","interrupt":false},
                    {"id":"a-2","type":"feat","area":"gameplay","title":"y","pts":3,"state":"open","outcome":"open","interrupt":false}]}"#;
        let areas = hub_core::areas::Areas::parse("ci  Tests\ngameplay  Engine\n");
        let page = sprint_page::build(json, &areas, "bnb", "unity", vec![]).unwrap();
        let q = ask(&[("spq", "group:Engine"), ("sbq", "tests")]);
        let out = page_json(&page, "v0.5.5", &q);
        assert_eq!(out["asked"], "v0.5.5");
        assert_eq!(
            out["rows"].as_array().unwrap().len(),
            1,
            "the view narrows the rows"
        );
        assert_eq!(
            out["areas"].as_array().unwrap().len(),
            1,
            "the sb view narrows the rollup, never the sp one"
        );
        assert_eq!(out["areas"][0]["group"], "Tests");
        assert_eq!(out["area_table"]["total"], 2);
        assert_eq!(out["table"]["total"], 2);
        assert_eq!(out["area_heads"]["pending"], "OPEN");
        assert_eq!(
            out["heads"]["group"], "AREA",
            "the rows' heads are hub_core's"
        );
        assert_eq!(out["heads"]["interrupt"], "INTERRUPT");
        assert!(out["page"].get("rows").is_none() || out["page"]["rows"] == json!([]));
    }

    #[test]
    fn a_prefixed_query_narrows_only_its_own_table() {
        let mut f = windowed();
        let mut other = f.sprints[0].clone();
        other.project = "garden".into();
        other.version = "v1.2.0".into();
        other.queued = true;
        f.sprints.push(other);
        let out = shown(&f, None, at(2), &ask(&[("swq", "project:garden")]));
        assert_eq!(out["rows"].as_array().unwrap().len(), 1);
        assert_eq!(out["rows"][0]["version"], "v1.2.0");
        assert_eq!(out["table"]["total"], 2, "the summary counts every window");
        let queued = shown(&f, None, at(2), &ask(&[("sws", "open")]));
        assert_eq!(
            queued["rows"][0]["project"], "demo",
            "the open chip drops the queued one"
        );
        let other_prefix = shown(&f, None, at(2), &ask(&[("shq", "project:garden")]));
        assert_eq!(
            other_prefix["rows"].as_array().unwrap().len(),
            2,
            "sh keys are Past's"
        );
    }

    #[test]
    fn the_past_and_across_tables_read_their_own_prefixes() {
        let past = vec![
            project_sprints::Past {
                window: agent_core::board_feed::Past {
                    version: "v0.5.4".into(),
                    ..Default::default()
                },
                link: None,
            },
            project_sprints::Past {
                window: agent_core::board_feed::Past {
                    version: "v0.5.3".into(),
                    ..Default::default()
                },
                link: None,
            },
        ];
        let mut out = json!({});
        past_json(
            &past,
            "bnb",
            "demo",
            &ask(&[("shq", "version:v0.5.3")]),
            &mut out,
        );
        assert_eq!(out["past"].as_array().unwrap().len(), 1);
        assert_eq!(out["past"][0]["version"], "v0.5.3");
        assert_eq!(
            out["past"][0]["link"],
            json!(sprint_page::link("bnb", "demo", "v0.5.3")),
            "each window links its page"
        );
        assert_eq!(out["past_table"]["total"], 2);

        let a = sprint_page::Across {
            lines: vec![
                sprint_page::AcrossLine {
                    area_group: "Engine".into(),
                    cells: vec![None],
                },
                sprint_page::AcrossLine {
                    area_group: "Tests".into(),
                    cells: vec![None],
                },
            ],
            ..Default::default()
        };
        let out = across_json(&a, "bnb/demo", &ask(&[("saq", "group:Tests")]));
        assert_eq!(out["lines"].as_array().unwrap().len(), 1);
        assert_eq!(out["lines"][0]["group"], "Tests");
        assert_eq!(
            (&out["scope"], &out["table"]["total"]),
            (&json!("bnb/demo"), &json!(2))
        );
    }
}
