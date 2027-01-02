//! Infra's Jobs section: every job that runs on its own, from hub-core's `jobs`, and one run's log.
//! The list is filtered and sorted here by `hub_core::table`, so the page only draws.

use std::sync::Arc;

use hub_core::jobs::{self, Job, Jobs, LogRef, Opts, Paths, Source};
use hub_core::layout;
use hub_core::table::View;
use serde::{Deserialize, Serialize};

use crate::cache::{failed, off, Keep, ReadCache};

/// The default list folds concurrent tabs, quick reloads and every keystroke in the search
/// into one collection; a one-job history (`name=`) is asked for by a click and is always fresh.
const CACHE_SECS: u64 = 15;
/// The longest history a request may ask for: the journal and the exporter hold about a day,
/// the ledgers longer.
// limit(size): the history one read folds; a longer window is cut to it, not refused
const MAX_WINDOW_SECS: i64 = 7 * 24 * 3600;

/// What to collect (`name`, `window`, `source`) and the table view over it (`q`, `s`,
/// `sort`, `dir`, `pg`, the same keys the page keeps in its URL).
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct JobsQuery {
    pub name: Option<String>,
    pub window: Option<i64>,
    pub source: Option<Source>,
    pub q: String,
    pub s: String,
    pub sort: String,
    pub dir: String,
    pub pg: String,
}

/// The collection with the view applied: one page of the rows it keeps (`layout`'s `jobs`
/// size), whose log and run a click opens, the title of each one's log pane
/// (`jobs::page::log_title`), and the page hub-core describes over them
/// (`jobs::page::jobs_page`), which the page and the terminal draw.
#[derive(Serialize)]
struct Shown<'a> {
    jobs: Vec<&'a Job>,
    titles: Vec<String>,
    page: Vec<hub_core::view::Section>,
}

pub struct Cache(ReadCache<Jobs, CACHE_SECS>);

impl Default for Cache {
    fn default() -> Self {
        Self(ReadCache::new("jobs"))
    }
}

/// The read `q` names, owning its options, so a cache can run it behind a stale answer.
fn collect(
    q: &JobsQuery,
) -> impl std::future::Future<Output = Result<Jobs, String>> + Send + 'static {
    let mut opts = Opts {
        job: q.name.clone().filter(|n| !n.is_empty()),
        ..Opts::default()
    };
    if let Some(w) = q.window {
        opts.window_secs = w.clamp(60, MAX_WINDOW_SECS);
    }
    if let Some(s) = q.source {
        opts.sources = vec![s];
    }
    off(move || jobs::collect(&Paths::from_env(), &opts))
}

fn render(js: &Jobs, q: &JobsQuery) -> String {
    let view = View::new::<Job>(&q.q, &q.s, &q.sort, &q.dir);
    let (rows, table) = view.shown_page(
        &js.jobs,
        q.pg.parse().unwrap_or(1),
        layout::page_rows("jobs"),
    );
    let name = q.name.as_deref().filter(|n| !n.is_empty());
    let at = jobs::now();
    let out = Shown {
        page: jobs::page::jobs_page(js, name, &rows, table),
        titles: rows.iter().map(|j| jobs::page::log_title(j, at)).collect(),
        jobs: rows,
    };
    serde_json::to_string(&out).unwrap_or_else(|e| failed(&["jobs"], e.to_string()))
}

impl Cache {
    /// Its read, kept across a restart (`warm::kept`).
    pub(crate) fn keep(&self) -> &dyn Keep {
        &self.0
    }

    /// The view `q` asks for. The plain collection (no name, window or source) is shared for
    /// `CACHE_SECS`, and every view is applied to it outside the lock.
    pub async fn get(&self, q: JobsQuery) -> String {
        let plain = q.name.is_none() && q.window.is_none() && q.source.is_none();
        let js = if plain {
            self.0.get((), collect(&q)).await
        } else {
            collect(&q).await.map(Arc::new)
        };
        js.map_or_else(|e| failed(&["jobs"], e), |js| render(&js, &q))
    }
}

/// The log behind a row. `raw` is the row's own `log` object as JSON, which `read_log` checks.
/// The outer error is a reference that does not parse; the inner one, a log that cannot be read.
pub async fn log(raw: String) -> Result<Result<String, String>, String> {
    let r: LogRef = serde_json::from_str(&raw).map_err(|e| format!("bad log reference: {e}"))?;
    off(move || jobs::read_log(&Paths::from_env(), &r)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::jobs::State;

    /// The described Jobs table of a rendered body.
    fn table_of(v: &serde_json::Value) -> &serde_json::Value {
        v["page"][0]["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["kind"] == "table")
            .expect("the jobs table")
    }

    #[test]
    fn the_body_is_the_rows_the_view_keeps_with_its_controls() {
        let mut a = Job::new(Source::Unity, "playground / Tests", State::Done);
        a.ok = Some(false);
        a.started = Some(100);
        let mut b = Job::new(Source::Agentctl, "dream", State::Done);
        b.started = Some(200);
        let js = Jobs {
            at: 300,
            window_secs: 86400,
            jobs: vec![
                a,
                b,
                Job::new(Source::Unity, "platform / e2e", State::Running),
            ],
            errors: vec![],
            ci: None,
        };
        let q = JobsQuery {
            q: "source:unity".into(),
            sort: "started".into(),
            dir: "asc".into(),
            ..Default::default()
        };
        let v: serde_json::Value = serde_json::from_str(&render(&js, &q)).unwrap();
        let names: Vec<&str> = v["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|j| j["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            ["playground / Tests", "platform / e2e"],
            "no start sorts last"
        );
        let t = &table_of(&v)["view"];
        assert_eq!(t["total"], 3);
        assert_eq!(t["dir"], "asc");
        assert_eq!(t["states"][4]["name"], "failed");
        assert_eq!(t["states"][4]["n"], 1);
        assert_eq!(t["facets"][1]["key"], "source");
        assert_eq!(t["facets"][1]["on"], serde_json::json!(["unity"]));
        assert!(t.get("pager").is_none(), "one page is unpaged");
        assert_eq!(
            table_of(&v)["rows"].as_array().unwrap().len(),
            2,
            "the described rows are the page's rows"
        );
    }

    #[test]
    fn the_list_pages_at_its_layout_size() {
        let per = layout::page_rows("jobs");
        let js = Jobs {
            jobs: (0..per + 2)
                .map(|i| Job::new(Source::Agentctl, format!("job {i}"), State::Done))
                .collect(),
            ..Default::default()
        };
        let q = JobsQuery {
            pg: "2".into(),
            ..Default::default()
        };
        let v: serde_json::Value = serde_json::from_str(&render(&js, &q)).unwrap();
        assert_eq!(v["jobs"].as_array().unwrap().len(), 2);
        let t = &table_of(&v)["view"];
        assert_eq!(t["pager"]["page"], 2);
        assert_eq!(t["shown"], per + 2, "the count is every page's");
    }

    #[test]
    fn the_ci_runs_are_one_line_and_never_rows() {
        let js = Jobs {
            ci: Some(hub_core::builds::Counts {
                total: 9,
                running: 1,
                queued: 0,
                red: 2,
                recent_red: 2,
            }),
            ..Default::default()
        };
        let v: serde_json::Value =
            serde_json::from_str(&render(&js, &JobsQuery::default())).unwrap();
        let ci = &v["page"][0]["parts"][0]["runs"][1];
        assert_eq!(ci["href"], "#infra/runs");
        assert_eq!(ci["tone"], "bad");
        assert!(ci["text"]
            .to_string()
            .contains("9 runs in 30 days: 1 running, 0 queued, 2 red"));
        assert!(v["jobs"].as_array().unwrap().is_empty());
        let v: serde_json::Value =
            serde_json::from_str(&render(&Jobs::default(), &JobsQuery::default())).unwrap();
        assert!(
            !v["page"].to_string().contains("#infra/runs"),
            "a list with no ledger read draws no line"
        );
    }
}
