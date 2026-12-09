//! `/api/projects/{name}/lists/{kind}`: one list of an opened project's page on the shared table
//! (`hub_core::project_lists`): its systems, versions and apps, the Knowledge tab's documents, and a
//! department's outbound ledger, checklist and pipelines (`dept=<id>`). The rows are the page's
//! kept read (`projects::read`) or Coverage's, so a keystroke in a list's search box narrows what
//! is held and re-runs no `notes`, `fleet-bench` or `agentctl` call. Each list reads its view keys
//! under its own prefix (`hub_core::project_lists::LISTS`) and answers `rows` and `table`.

use std::collections::HashMap;

use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use hub_core::departments::Dept;
use hub_core::page::Page;
use hub_core::project_lists::{self, DocRow};
use hub_core::table::{Keys, Row};
use serde::Serialize;
use serde_json::Value;

use crate::{bad, ApiResult};

/// The rows of `rows` the view keeps, paged by the list's own size (`layout::PAGE_ROWS`, else
/// `FOLD_ROWS`), with the controls that drew them.
fn shown<R: Row + Serialize>(rows: &[R], k: Keys, kind: &str) -> Value {
    k.page_json(
        rows,
        hub_core::layout::page_rows(&format!("projects/{kind}")),
    )
}

fn docs<'a, T>(items: impl IntoIterator<Item = &'a T>) -> Vec<DocRow>
where
    T: 'a,
    DocRow: From<&'a T>,
{
    items.into_iter().map(DocRow::from).collect()
}

/// A page list by kind; None for a kind the page does not hold (a department's, or no such list).
fn page_list(p: &Page, kind: &str, k: Keys) -> Option<Value> {
    let tab = &p.release_tab;
    let space = p.space.as_ref();
    let repo = space.and_then(|s| s.repo.as_ref());
    let rows = |d: Vec<DocRow>| shown(&d, k, kind);
    Some(match kind {
        "systems" => shown(&p.systems, k, kind),
        "versions" => shown(&tab.versions, k, kind),
        "legacy-versions" => shown(&tab.legacy_versions, k, kind),
        "apps" => shown(&tab.apps, k, kind),
        "legacy-apps" => shown(&tab.legacy_apps, k, kind),
        "lab" => rows(docs(
            space
                .map(|s| s.lab.core.iter().chain(&s.lab.docs))
                .into_iter()
                .flatten(),
        )),
        "repo" => rows(docs(repo.map(|r| &r.docs).into_iter().flatten())),
        "adrs" => rows(docs(repo.map(|r| &r.adrs).into_iter().flatten())),
        "plans" => rows(docs(space.map(|s| &s.agent.plans).into_iter().flatten())),
        "sessions" => rows(docs(space.map(|s| &s.agent.sessions).into_iter().flatten())),
        "outcomes" => rows(docs(space.map(|s| &s.agent.outcomes).into_iter().flatten())),
        "notes" => rows(docs(space.map(|s| &s.knowledge).into_iter().flatten())),
        _ => return None,
    })
}

/// A department list by kind.
fn dept_list(d: &Dept, kind: &str, k: Keys) -> Option<Value> {
    Some(match kind {
        "outbound" => shown(&d.outbound, k, kind),
        "checks" => shown(&d.checks, k, kind),
        "pipes" => shown(&d.pipes, k, kind),
        _ => return None,
    })
}

/// The opened page and its lists: the page route re-reads the kept page the lists answer from.
pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/api/projects/{name}/page", get(crate::projects::page))
        .route("/api/projects/{name}/lists/{kind}", get(list))
}

pub async fn list(
    Path((name, kind)): Path<(String, String)>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let Some(pre) = project_lists::prefix(&kind) else {
        return Err(bad(StatusCode::NOT_FOUND, format!("no list {kind}")));
    };
    let k = Keys::of(&q, pre);
    let out = match kind.as_str() {
        "outbound" | "checks" | "pipes" => {
            let cov = crate::departments::current().await;
            let dept = q.get("dept").map_or("", String::as_str);
            // A product or department the Coverage read does not hold is no empty list: say so.
            let Some(d) = cov.product(&name).and_then(|p| p.dept(dept)) else {
                return Err(bad(
                    StatusCode::NOT_FOUND,
                    format!("no department {dept} of {name}"),
                ));
            };
            dept_list(d, &kind, k)
        }
        _ => {
            let p = crate::projects::read(&name).await?;
            page_list(&p, &kind, k)
        }
    };
    out.map(Json)
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, format!("no list {kind}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::departments::Check;
    use hub_core::page::System;
    use hub_core::space::{Doc, Space};

    fn keys<'a>(q: &'a HashMap<String, String>, kind: &str) -> Keys<'a> {
        Keys::of(q, project_lists::prefix(kind).unwrap())
    }

    fn query(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn page() -> Page {
        let sys = |id: &str, behind| System {
            id: id.into(),
            behind,
            ..Default::default()
        };
        let doc = |path: &str| Doc {
            path: path.into(),
            ..Default::default()
        };
        let mut space = Space::default();
        space.agent.plans = vec![doc("plans/a.md"), doc("plans/b.md")];
        Page {
            systems: vec![sys("ui", 0), sys("api", 2)],
            space: Some(space),
            ..Default::default()
        }
    }

    #[test]
    fn a_prefixed_query_keeps_only_the_rows_it_names_and_sends_the_summary() {
        let p = page();
        let q = query(&[("ysq", "api")]);
        let v = page_list(&p, "systems", keys(&q, "systems")).unwrap();
        assert_eq!(v["rows"].as_array().unwrap().len(), 1);
        assert_eq!(v["rows"][0]["id"], "api");
        assert_eq!(v["table"]["total"], 2);
        let q = query(&[("yss", "behind")]);
        let v = page_list(&p, "systems", keys(&q, "systems")).unwrap();
        assert_eq!(v["rows"][0]["id"], "api", "a state chip keeps its rows");
        let q = query(&[("q", "api")]);
        let v = page_list(&p, "systems", keys(&q, "systems")).unwrap();
        assert_eq!(
            v["rows"].as_array().unwrap().len(),
            2,
            "another table's keys narrow nothing here"
        );
    }

    #[test]
    fn each_list_reads_its_own_documents() {
        let p = page();
        let q = query(&[("ypq", "b.md")]);
        let v = page_list(&p, "plans", keys(&q, "plans")).unwrap();
        assert_eq!(v["rows"].as_array().unwrap().len(), 1);
        assert_eq!(v["rows"][0]["path"], "plans/b.md");
        let none = query(&[]);
        let v = page_list(&p, "adrs", keys(&none, "adrs")).unwrap();
        assert!(v["rows"].as_array().unwrap().is_empty(), "no repo, no ADRs");
        assert!(
            page_list(&p, "outbound", keys(&none, "outbound")).is_none(),
            "a department's list is not the page's"
        );
    }

    #[test]
    fn a_late_lab_document_is_found_by_its_query() {
        let mut p = page();
        let space = p.space.as_mut().unwrap();
        space.lab.docs = (0..70)
            .map(|i| Doc {
                path: format!("docs/a{i:02}.md"),
                ..Default::default()
            })
            .chain([Doc {
                path: "docs/usage-cleanup-p8-allowance.md".into(),
                ..Default::default()
            }])
            .collect();
        let q = query(&[("ylq", "usage-cleanup-p8-allowance")]);
        let v = page_list(&p, "lab", keys(&q, "lab")).unwrap();
        assert_eq!(v["rows"].as_array().unwrap().len(), 1);
        assert_eq!(v["table"]["total"], 71);
    }

    #[test]
    fn a_department_list_is_its_own() {
        let none = query(&[]);
        let d = Dept {
            checks: vec![
                Check {
                    item: "icon",
                    state: "ok",
                    ..Default::default()
                },
                Check {
                    item: "privacy",
                    state: "gap",
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let q = query(&[("yks", "gap")]);
        let v = dept_list(&d, "checks", keys(&q, "checks")).unwrap();
        assert_eq!(v["rows"].as_array().unwrap().len(), 1);
        assert_eq!(v["rows"][0]["item"], "privacy");
        assert!(dept_list(&d, "systems", keys(&none, "systems")).is_none());
    }
}
