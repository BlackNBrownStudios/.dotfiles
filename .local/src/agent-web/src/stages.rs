//! Projects' Ladder inner tab: the gate, filer and kinds tiles, Projects by stage and the
//! Requirements of stages.md, as `hub_core::stages::page` describes them (the page the hub TUI
//! draws).
//! Two tables, each with its own key prefix because the project list keeps the plain ones:
//! `/api/stages` is Projects by stage (`lq`, `ls`, `lsort`, `ldir`) with the tab's lines, and
//! `/api/stages/requirements` the Requirements (`rq`, `rs`, `rsort`, `rdir`). Both views narrow
//! one kept read, which the `stages` event (a new stages.json) drops.

use std::sync::Arc;

use axum::extract::Query;
use axum::Json;
use hub_core::display::Shown;
use hub_core::stages::{self, page, Ladder, Paths, Project, Requirement};
use hub_core::table::View;
use serde::Deserialize;

use crate::cache::{off, ReadCache};
// Projects by stage takes the same `l` view keys as Pipelines.
use crate::pipelines::Query as LadderQuery;

/// A strip click and the two tables' reads share one run of `project-stage-check --requirements`.
const CACHE_SECS: u64 = 10;
pub(crate) static READ: ReadCache<Ladder, CACHE_SECS> = ReadCache::new("stages");

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ReqQuery {
    rq: String,
    rs: String,
    rsort: String,
    rdir: String,
}

fn projects(l: &Ladder, q: &LadderQuery) -> serde_json::Value {
    let view = View::new::<Project>(&q.lq, &q.ls, &q.lsort, &q.ldir);
    // `failing` is the strip's count on the Ladder tab.
    serde_json::json!({ "page": [page::projects_page(l, &view)], "failing": l.failing })
}

fn requirements(l: &Ladder, q: &ReqQuery) -> serde_json::Value {
    let view = View::new::<Requirement>(&q.rq, &q.rs, &q.rsort, &q.rdir);
    serde_json::json!({ "page": [page::requirements_page(l, &view)] })
}

pub(crate) async fn current() -> Arc<Ladder> {
    let read = READ
        .get((), async {
            off(|| {
                stages::read(
                    &hub_core::session_actions::System,
                    &Paths::from_env(),
                    chrono::Local::now(),
                )
            })
            .await
        })
        .await;
    // `off` fails only when the blocking task panicked; each part's own failure is in its words.
    read.unwrap_or_else(|e| {
        Arc::new(Ladder {
            projects_says: Shown::note(&format!("{}: {e}", hub_core::reading::NOT_READ)),
            requirements_says: Shown::note(&format!("{}: {e}", hub_core::reading::NOT_READ)),
            ..Default::default()
        })
    })
}

pub async fn get_projects(Query(q): Query<LadderQuery>) -> Json<serde_json::Value> {
    Json(projects(&*current().await, &q))
}

pub async fn get_requirements(Query(q): Query<ReqQuery>) -> Json<serde_json::Value> {
    Json(requirements(&*current().await, &q))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ladder() -> Ladder {
        let p = |name: &str, state: &'static str| Project {
            project: name.into(),
            profile: "bnb".into(),
            state: state.into(),
            ..Default::default()
        };
        Ladder {
            projects: vec![p("busy", "failing"), p("calm", "met")],
            requirements: vec![Requirement {
                stage: "dev".into(),
                check_kind: "test".into(),
                ..Default::default()
            }],
            gate_says: Shown::note("report only"),
            failing: 1,
            ..Default::default()
        }
    }

    /// A table part of a page answer, by its element id.
    fn table<'a>(got: &'a serde_json::Value, id: &str) -> &'a serde_json::Value {
        got["page"][0]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["kind"] == "table" && p["id"] == id)
            .expect("the table")
    }

    #[test]
    fn each_table_narrows_its_own_rows_by_its_own_keys() {
        let uri: axum::http::Uri = "/api/stages?ls=met&rs=human&q=other".parse().unwrap();
        let Query(lq) = Query::<LadderQuery>::try_from_uri(&uri).unwrap();
        let Query(rq) = Query::<ReqQuery>::try_from_uri(&uri).unwrap();
        let got = projects(&ladder(), &lq);
        let t = table(&got, page::PROJECTS_ID);
        assert_eq!(t["rows"].as_array().unwrap().len(), 1);
        assert_eq!(t["rows"][0]["cells"][0]["v"], "calm");
        assert_eq!(
            t["rows"][0]["cells"][0]["href"],
            "#projects/bnb%2Fcalm%2Fstage"
        );
        assert_eq!(
            (t["view"]["total"].as_u64(), got["failing"].as_u64()),
            (Some(2), Some(1))
        );
        assert_eq!(
            got["page"][0]["parts"][0]["tiles"][0]["sub"][0]["text"]["text"],
            "report only"
        );
        // NEGATIVE CONTROL: the requirements' `human` chip keeps no `test` row.
        let r = requirements(&ladder(), &rq);
        let t = table(&r, page::REQS_ID);
        assert_eq!(t["rows"].as_array().unwrap().len(), 0);
        assert_eq!(t["view"]["total"], 1);
    }
}
