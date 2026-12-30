//! Infra's Pipelines view: one row per workflow of each repo, from hub-core's `pipelines` over
//! the builds read the Runs and Tests sections share (`builds::current`) and state.json, the
//! night runners and their timers. The list is filtered and sorted here by `hub_core::table`,
//! so the page only draws; its view keys carry an `l` prefix (`lq`, `ls`, `lsort`, `ldir`; Pools has `p`). An
//! opened row reads `/api/pipelines/detail?repo=&file=`. A state.json write pushes the
//! `pipelines` event and drops the kept read; a ledger append pushes `builds`, which drops the
//! runs this view is built over.

use hub_core::pipelines::{self, Pipeline, Pipelines, Sources};
use hub_core::queue::Item;
use hub_core::session_actions::System;
use hub_core::table::View;
use serde::Deserialize;

use crate::builds;
use crate::cache::{failed, off, ReadCache};

/// The sources change by the hour (a sync, a timer firing), and their read lists systemd's
/// timers, so tabs and keystrokes share one read for this long.
const CACHE_SECS: u64 = 60;
pub(crate) static SOURCES: ReadCache<Sources, CACHE_SECS> = ReadCache::new("pipelines");

/// The table view, under the section's own key prefix (`l`, which Projects by stage shares).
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

fn rows_json(p: &Pipelines, q: &Query) -> String {
    let view = View::new::<Pipeline>(&q.lq, &q.ls, &q.lsort, &q.ldir);
    serde_json::json!({ "at": p.at, "red": p.red, "page": [pipelines::page::list(p, &view)] })
        .to_string()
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
        .map_or_else(|e| failed(&["rows"], e), |p| rows_json(&p, &q))
}

/// The opened pipeline's described fields and Last runs table, under the `lr` view keys.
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
    Ok(detail_json(&d, &view, page, s.at))
}

fn detail_json(d: &pipelines::Detail, view: &View, page: usize, now: i64) -> String {
    serde_json::json!({"page": [pipelines::page::detail(d, view, page, now)]}).to_string()
}

/// The view keys' prefix of an opened pipeline's Last runs (`lrq`, `lrs`, `lrsort`, `lrdir`, `lrpg`):
/// under Pipelines' `l`, since Infra's runners hold `r`.
pub const RUNS_PRE: &str = pipelines::page::RUNS_PRE;

#[cfg(test)]
mod tests {
    use super::*;

    fn row(state: &str, name: &str, trigger: &str) -> Pipeline {
        let mut r = Pipeline::default();
        r.state = state.into();
        r.repo = "Org/app".into();
        r.project = "app".into();
        r.pipeline = hub_core::display::Shown::name(name);
        r.file = format!(".github/workflows/{name}.yml");
        r.on = trigger.into();
        r.last_id = Some(7);
        r.last = Some(100);
        r.last_result = "failure".into();
        r.pass = Some(60);
        r.running = 2;
        r.usual = Some(1500);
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
        serde_json::from_str(&rows_json(&sample(), &q)).unwrap()
    }

    #[test]
    fn the_body_is_the_rows_the_view_keeps_with_its_controls_and_links() {
        let v = body(Query::default());
        let t = &v["page"][0]["parts"][0];
        assert_eq!(t["rows"].as_array().unwrap().len(), 2);
        assert_eq!(v["red"], 1);
        assert_eq!(t["rows"][0]["cells"][0]["tone"], "bad");
        assert_eq!(
            t["rows"][0]["cells"][0]["more"][0]["text"]["text"],
            "2 running"
        );
        assert_eq!(t["rows"][0]["cells"][7]["href"], "#infra/runs/app%2F7");
        assert_eq!(t["rows"][0]["cells"][8]["tone"], "bad");
        assert_eq!(t["rows"][0]["cells"][10]["v"], "25m");
        assert_eq!(t["view"]["total"], 2);
        assert_eq!(t["view"]["links"][0]["last"], "#infra/runs/app%2F7");
        assert_eq!(t["view"]["links"][0]["repo"], "#projects/app");
        let v = body(Query {
            lq: "trigger:cron".into(),
            ..Default::default()
        });
        let rows = v["page"][0]["parts"][0]["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0]["cells"][2]["v"], "tests",
            "one word of a joined trigger finds it"
        );
        let v = body(Query {
            ls: "ok".into(),
            ..Default::default()
        });
        assert_eq!(v["page"][0]["parts"][0]["rows"][0]["cells"][2]["v"], "lint");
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
            result: Some(c.into()),
            took: Some(60),
            link: Link::to(Kind::CiRun, format!("app/{id}")),
        };
        let d = pipelines::Detail {
            row: Pipeline::default(),
            purpose: None,
            crons: vec![],
            jobs: hub_core::display::Shown::default(),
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
        let v: serde_json::Value = serde_json::from_str(&detail_json(
            &d,
            &k.view::<pipelines::DetailRun>(),
            k.page(),
            300,
        ))
        .unwrap();
        let t = v["page"][0]["parts"].as_array().unwrap().last().unwrap();
        assert_eq!(t["rows"][0]["cells"][0]["href"], "#infra/runs/app%2F3");
        assert_eq!(t["rows"].as_array().unwrap().len(), 1);
        assert_eq!(t["view"]["total"], 3);
        assert_eq!(t["view"]["links"][0]["started"], "#infra/runs/app%2F3");
    }
}
