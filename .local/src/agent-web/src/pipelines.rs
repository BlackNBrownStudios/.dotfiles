//! Infra's Pipelines view: one row per workflow of each repo, from hub-core's `pipelines` over
//! the builds read the Runs and Tests sections share (`builds::current`) and state.json, the
//! night runners and their timers. The list is filtered and sorted here by `hub_core::table`,
//! so the page only draws; its view keys carry an `l` prefix (`lq`, `ls`, `lsort`, `ldir`; Pools has `p`). An
//! opened row reads `/api/pipelines/detail?repo=&file=`. A state.json write pushes the
//! `pipelines` event and drops the kept read; a ledger append pushes `builds`, which drops the
//! runs this view is built over.

use hub_core::pipelines::{self, Detail, Pipeline, Pipelines, Sources};
use hub_core::queue::Item;
use hub_core::session_actions::System;
use hub_core::table::{Summary, View};
use serde::{Deserialize, Serialize};

use crate::builds;
use crate::cache::{failed, off, ReadCache};

/// The sources change by the hour (a sync, a timer firing), and their read lists systemd's
/// timers, so tabs and keystrokes share one read for this long.
const CACHE_SECS: u64 = 60;
static SOURCES: ReadCache<Sources, CACHE_SECS> = ReadCache::new("pipelines");

/// The table view, under the section's own key prefix.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Query {
    pub lq: String,
    pub ls: String,
    pub lsort: String,
    pub ldir: String,
}

/// An opened pipeline: its repo (slug or project name) and its file (path or file name).
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct DetailQuery {
    pub repo: String,
    pub file: String,
}

#[derive(Serialize)]
struct Shown<'a> {
    at: i64,
    red: usize,
    rows: Vec<&'a Pipeline>,
    errors: &'a [String],
    table: Summary,
}

fn render(p: &Pipelines, q: &Query) -> String {
    let view = View::new::<Pipeline>(&q.lq, &q.ls, &q.lsort, &q.ldir);
    let (rows, mut table) = view.summary(&p.rows);
    table.links = hub_core::table::links(&rows);
    let out = Shown {
        at: p.at,
        red: p.red,
        rows,
        errors: &p.errors,
        table,
    };
    serde_json::to_string(&out).unwrap_or_else(|e| failed(&["rows"], e.to_string()))
}

async fn sources() -> Result<std::sync::Arc<Sources>, String> {
    SOURCES.get((), off(|| pipelines::sources(&System))).await
}

/// The view `q` asks for.
pub async fn get(q: Query, items: (Vec<Item>, Option<String>)) -> String {
    let read = async {
        let b = builds::current(items).await?;
        let s = sources().await?;
        let mut p = pipelines::pipelines(&s, &b.rows);
        p.errors.extend(b.errors.iter().cloned());
        Ok::<_, String>(p)
    };
    read.await
        .map_or_else(|e| failed(&["rows"], e), |p| render(&p, &q))
}

/// The pipeline `q` names, opened; the error is a request that names none.
pub async fn detail(
    q: DetailQuery,
    view: View,
    page: usize,
    items: (Vec<Item>, Option<String>),
) -> Result<String, String> {
    let b = builds::current(items).await?;
    let s = sources().await?;
    let d = pipelines::detail(&s, &b.rows, &q.repo, &q.file)
        .ok_or_else(|| format!("{} has no pipeline {}", q.repo, q.file))?;
    detail_view(&d, &view, page)
}

/// The view keys' prefix of an opened pipeline's Last runs (`lrq`, `lrs`, `lrsort`, `lrdir`, `lrpg`):
/// under Pipelines' `l`, since Infra's runners hold `r`.
pub const RUNS_PRE: &str = "lr";

/// The opened pipeline with its last runs cut to `view`: `runs` is the page of rows, `runs_table`
/// the controls that drew them with each row's run page in `links`. At most `DETAIL_RUNS` come, so
/// the page size (the default) never cuts them.
fn detail_view(d: &Detail, view: &View, page: usize) -> Result<String, String> {
    let (mut rows, mut t) = view.summary(&d.runs);
    hub_core::table::page(
        &mut rows,
        &mut t,
        page,
        hub_core::layout::page_rows("pipelines"),
    );
    let mut v = serde_json::to_value(d).map_err(|e| e.to_string())?;
    v["runs"] = serde_json::json!(rows);
    v["runs_table"] = serde_json::json!(t);
    serde_json::to_string(&v).map_err(|e| e.to_string())
}

/// A state.json write: the kept sources are answered once more and refreshed behind them.
pub fn outdate() {
    SOURCES.outdate();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: &str, name: &str, trigger: &str) -> Pipeline {
        let mut r = Pipeline::default();
        r.state = state.into();
        r.repo = "Org/app".into();
        r.project = "app".into();
        r.pipeline = name.into();
        r.file = format!(".github/workflows/{name}.yml");
        r.trigger = trigger.into();
        r.last_id = Some(7);
        r
    }

    fn sample() -> Pipelines {
        Pipelines {
            at: 300,
            summary: hub_core::display::Shown::sub(
                "2 pipelines in 1 repos, 1 red, 0 held from the night",
            ),
            red: 1,
            rows: vec![
                row("red", "tests", "dispatch, cron"),
                row("ok", "lint", "pr"),
            ],
            errors: vec![],
        }
    }

    fn body(q: Query) -> serde_json::Value {
        serde_json::from_str(&render(&sample(), &q)).unwrap()
    }

    #[test]
    fn the_body_is_the_rows_the_view_keeps_with_its_controls_and_links() {
        let v = body(Query::default());
        assert_eq!(v["rows"].as_array().unwrap().len(), 2);
        assert_eq!(v["red"], 1);
        assert_eq!(v["table"]["total"], 2);
        assert_eq!(v["table"]["links"][0]["last"], "#infra/runs/app%2F7");
        assert_eq!(v["table"]["links"][0]["repo"], "#projects/app");
        let v = body(Query {
            lq: "trigger:cron".into(),
            ..Default::default()
        });
        let names: Vec<&str> = v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["pipeline"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["tests"], "one word of a joined trigger finds it");
        let v = body(Query {
            ls: "ok".into(),
            ..Default::default()
        });
        assert_eq!(v["rows"][0]["pipeline"], "lint");
    }

    #[test]
    fn an_opened_pipelines_runs_are_cut_to_the_lr_keys_with_their_links() {
        use hub_core::links::{Kind, Link};
        let run = |id: u64, branch: &str, c: &str| pipelines::DetailRun {
            id,
            attempt: 1,
            started: 100 - id as i64,
            branch: branch.into(),
            event: "push".into(),
            title: hub_core::display::Shown::title("t"),
            state: "green".into(),
            conclusion: Some(c.into()),
            took: Some(60),
            link: Link::to(Kind::CiRun, format!("app/{id}")),
        };
        let d = Detail {
            row: Pipeline::default(),
            purpose: None,
            crons: vec![],
            jobs: String::new(),
            night_title: None,
            runs: vec![
                run(1, "main", "success"),
                run(2, "fix", "failure"),
                run(3, "main", "failure"),
            ],
        };
        let uri = "/api/pipelines/detail?repo=app&file=t.yml&lrq=branch:main&lrs=failed"
            .parse()
            .unwrap();
        let axum::extract::Query(q) =
            axum::extract::Query::<std::collections::HashMap<String, String>>::try_from_uri(&uri)
                .unwrap();
        let k = hub_core::table::Keys::of(&q, RUNS_PRE);
        let v: serde_json::Value = serde_json::from_str(
            &detail_view(&d, &k.view::<pipelines::DetailRun>(), k.page()).unwrap(),
        )
        .unwrap();
        let runs = v["runs"].as_array().unwrap();
        assert_eq!(
            runs.len(),
            1,
            "a facet term and a chip keep only their rows"
        );
        assert_eq!(runs[0]["id"], 3);
        assert_eq!(v["runs_table"]["total"], 3);
        assert_eq!(
            v["runs_table"]["links"][0]["started"],
            "#infra/runs/app%2F3"
        );
    }
}
