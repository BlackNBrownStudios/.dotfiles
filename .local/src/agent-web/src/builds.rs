//! Infra's CI runs section, and Releases' Release runs: CI runs of the last 30 days from hub-core's
//! `builds`, `scope=release` cutting them to the runs the graph tied to a release
//! (`Scope::Release`). The list is filtered and sorted here by `hub_core::table`, so the page
//! only draws, a page at a time. Its view keys carry a `b` prefix (`bq`, `bs`, `bsort`, `bdir`,
//! `bpg`) because the table
//! beside it on either tab keeps the plain ones. A new ledger line pushes the `builds` event; a
//! run's log and its detail (jobs and steps) are read when it is opened. The drawn view is kept
//! for the read it was drawn from (`SHOWN`), so a reload or a second tab on the same view is not drawn again. It is
//! one slot: two views asked in turn draw each time, as before.

use hub_core::builds::{self, Builds, Paths, Run, RunKey, Scope, STALE_SECS};
use hub_core::jobs::{self, now};
use hub_core::layout;
use hub_core::queue::Item;
use hub_core::session_actions::System;
use hub_core::table::{self, Summary, View};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::cache::{failed, off, ReadCache, Same, ViewCache, KEPT_VIEW_SECS};

/// Quick reloads and each keystroke in the search share one read of a 7 MB ledger.
const CACHE_SECS: u64 = 5;
pub(crate) static READ: ReadCache<Builds, CACHE_SECS> = ReadCache::new("builds");

/// The view drawn from one read of the ledger, for the view keys that asked for it (`ViewCache`):
/// filtering, sorting and serializing 30 days of runs is most of a request.
type Shown = ViewCache<String, KEPT_VIEW_SECS, (Same<Builds>, Query)>;
static SHOWN: Shown = ViewCache::new("builds-view");

/// The table view, under the section's own key prefix.
#[derive(Deserialize, Default, Clone, PartialEq)]
#[serde(default)]
pub struct Query {
    pub bq: String,
    pub bs: String,
    pub bsort: String,
    pub bdir: String,
    pub bpg: String,
    /// `release`: only the runs tied to a release (Releases' Release runs).
    pub scope: String,
}

/// The read with the view applied: the page of rows drawn and the controls.
#[derive(Serialize)]
struct Drawn<'a> {
    at: i64,
    stale_after: i64,
    rows: Vec<&'a Run>,
    /// The scope's counts, whatever the view: Runners' `failed 24h` is `recent_red`.
    counts: &'a builds::Counts,
    errors: &'a [hub_core::display::Shown],
    /// What each class of run cost over 24 hours and the window; none for the release scope, whose
    /// runs are a slice of them.
    class_totals: &'a [builds::ClassTotal],
    /// `Builds::needs_look`: the count on the inner tab the runs are on.
    look: bool,
    table: Summary,
    /// The list as hub-core describes it (`builds::runs_page`): what the page and the terminal draw.
    page: Vec<hub_core::view::Section>,
}

fn render(b: &Builds, q: &Query) -> String {
    let scope = Scope::named(&q.scope);
    let s = b.scoped(scope);
    let view = View::new::<Run>(&q.bq, &q.bs, &q.bsort, &q.bdir);
    let (mut rows, mut table) = view.summary(&s.rows);
    let page = q.bpg.parse().unwrap_or(1);
    table::page(&mut rows, &mut table, page, layout::page_rows("runs"));
    let rows: Vec<&Run> = rows.into_iter().copied().collect();
    let page = builds::runs_page(b, scope, &rows, table.clone(), 0, "Runs", now());
    let out = Drawn {
        at: b.at,
        stale_after: STALE_SECS,
        rows,
        counts: s.counts,
        errors: s.errors,
        class_totals: if scope == Scope::All {
            &b.class_totals
        } else {
            &[]
        },
        look: b.needs_look(scope),
        table,
        page,
    };
    serde_json::to_string(&out).unwrap_or_else(|e| failed(&["rows"], e.to_string()))
}

/// The ledger's read, joined to the PR store, the queue `items` and the releases, kept a few
/// seconds: the Tests section picks its runs from the same one.
pub async fn current(
    (items, queue_error): (Vec<Item>, Option<String>),
) -> Result<Arc<Builds>, String> {
    READ.get((), async {
        off(move || {
            let join = builds::Join {
                runner: &System,
                items: &items,
            };
            let mut b = builds::read(&Paths::from_env(), Some(join), now());
            b.errors
                .extend(queue_error.map(|e| hub_core::display::Shown::note(&e)));
            b
        })
        .await
    })
    .await
}

/// The view `q` asks for.
pub async fn get(q: Query, items: (Vec<Item>, Option<String>)) -> String {
    match current(items).await {
        Ok(b) => shown(&SHOWN, b, q, render).await,
        Err(e) => failed(&["rows"], e),
    }
}

/// `draw` of read `b` for `q`, kept in `cache` while the ledger read is the same one.
async fn shown(
    cache: &Shown,
    b: Arc<Builds>,
    q: Query,
    draw: impl FnOnce(&Builds, &Query) -> String + Send + 'static,
) -> String {
    let key = (Same::of(&b), q.clone());
    cache.body(key, &["rows"], move || draw(&b, &q)).await
}

/// The log tail of the run `key` names. The outer error is a request that names no run; the
/// inner one, a log that could not be fetched.
pub async fn log(key: RunKey) -> Result<String, String> {
    off(move || builds::log(&Paths::from_env(), &jobs::Paths::from_env(), &key, now()))
        .await
        .and_then(|r| r)
}

/// The run `key` names, opened: header, jobs and steps from the ledger and the job archive, and
/// its page's sections. A GitHub run the archive has not finished is read once from GitHub
/// (kept 30 s), and its Changes read the repo's clone; the joined read is the table's own. Its jobs
/// are cut to `view`, and described with the table that drew them, as the response's `page_view`.
pub async fn detail(
    key: RunKey,
    view: View,
    page: usize,
    items: (Vec<Item>, Option<String>),
) -> Result<String, String> {
    let b = current(items).await?;
    off(move || {
        let cache = jobs::Paths::from_env().cache;
        let d = builds::open_detail(&b, &Paths::from_env(), &cache, &key, now())?;
        let run = b
            .rows
            .iter()
            .find(|r| r.key() == key)
            .ok_or("that run is not in the ledger")?;
        let sections = sections(run, &d, &view, page);
        let mut v = serde_json::to_value(&d).map_err(|e| e.to_string())?;
        v["page_view"] = serde_json::json!(sections);
        serde_json::to_string(&v).map_err(|e| e.to_string())
    })
    .await?
}

/// The opened run's sections, its jobs cut to `view` and `page` and the table that drew them.
fn sections(
    run: &Run,
    d: &hub_core::run_detail::RunDetail,
    view: &View,
    page: usize,
) -> Vec<hub_core::view::Section> {
    let (mut kept, mut jobs_table) = view.summary(&d.jobs);
    table::page(&mut kept, &mut jobs_table, page, layout::page_rows("jobs"));
    builds::run_sections(run, d, &kept, Some(jobs_table))
}

/// The view keys' prefix of an opened run's Jobs table (`jq`, `js`, `jsort`, `jdir`, `jpg`).
pub const JOBS_PRE: &str = "j";

/// The log of job `id` of the run `key` names, once the job has ended.
pub async fn job_log(
    key: RunKey,
    id: u64,
    items: (Vec<Item>, Option<String>),
) -> Result<String, builds::JobLogError> {
    let up = builds::JobLogError::Upstream;
    let b = current(items).await.map_err(up)?;
    off(move || {
        builds::open_job_log(
            &b,
            &Paths::from_env(),
            &jobs::Paths::from_env(),
            &key,
            id,
            now(),
        )
    })
    .await
    .map_err(builds::JobLogError::Upstream)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(id: u64, state: &str) -> Run {
        Run {
            id,
            repo: "Org/app".into(),
            state: state.into(),
            ..Default::default()
        }
    }

    fn sample() -> Builds {
        let rows = vec![run(1, "running"), run(2, "red"), run(3, "green")];
        Builds {
            at: 300,
            counts: builds::Counts {
                total: 3,
                running: 1,
                queued: 0,
                red: 1,
                ..Default::default()
            },
            rows,
            errors: vec![],
            ..Default::default()
        }
    }

    fn body(q: Query) -> serde_json::Value {
        serde_json::from_str(&render(&sample(), &q)).unwrap()
    }

    #[test]
    fn the_plain_view_lists_every_run() {
        let v = body(Query::default());
        assert_eq!(v["rows"].as_array().unwrap().len(), 3);
        assert!(v["table"].get("pager").is_none(), "one page sends no pager");
        assert_eq!(v["table"]["total"], 3);
        assert_eq!(v["stale_after"], STALE_SECS);
        assert_eq!(v["counts"]["red"], 1, "the counts ride whatever the view");
        assert!(v.get("times").is_none(), "the Run times fold is retired");
    }

    #[test]
    fn the_class_totals_ride_the_plain_scope_and_the_release_scope_sends_none() {
        let mut b = sample();
        b.class_totals = vec![builds::ClassTotal {
            class: "gate".into(),
            ..Default::default()
        }];
        b.rows[2].release = Some(hub_core::release_graph::RunRelease {
            project: "app".into(),
            tag: "v1.0.0".into(),
        });
        let get =
            |q: &Query| -> serde_json::Value { serde_json::from_str(&render(&b, q)).unwrap() };
        assert_eq!(get(&Query::default())["class_totals"][0]["class"], "gate");
        let release = Query {
            scope: "release".into(),
            ..Default::default()
        };
        assert_eq!(get(&release)["class_totals"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn the_release_scope_lists_only_the_runs_tied_to_a_release() {
        let mut b = sample();
        b.rows[2].release = Some(hub_core::release_graph::RunRelease {
            project: "app".into(),
            tag: "v1.0.0".into(),
        });
        // What the read counts the release scope with.
        b.released = builds::Counts {
            total: 1,
            ..Default::default()
        };
        let v: serde_json::Value = serde_json::from_str(&render(
            &b,
            &Query {
                scope: "release".into(),
                ..Default::default()
            },
        ))
        .unwrap();
        assert_eq!(v["rows"].as_array().unwrap().len(), 1);
        assert_eq!(v["rows"][0]["release"]["tag"], "v1.0.0");
        assert_eq!(v["counts"]["total"], 1, "the scope's own counts");
        // negative control: the plain read keeps every run.
        assert_eq!(body(Query::default())["rows"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn a_chip_keeps_its_state_and_the_total_still_counts_every_run() {
        let v = body(Query {
            bs: "red".into(),
            ..Default::default()
        });
        assert_eq!(v["rows"].as_array().unwrap().len(), 1);
        assert_eq!(v["rows"][0]["id"], 2);
        assert_eq!(v["table"]["total"], 3);
    }

    #[test]
    fn a_long_list_pages_at_the_runs_size_and_bpg_picks_the_page() {
        let per = layout::page_rows("runs");
        let b = Builds {
            rows: (0..per as u64 + 5).map(|i| run(i, "green")).collect(),
            ..Default::default()
        };
        let page = |bpg: &str| -> serde_json::Value {
            let q = Query {
                bpg: bpg.into(),
                ..Default::default()
            };
            serde_json::from_str(&render(&b, &q)).unwrap()
        };
        let v = page("");
        assert_eq!(v["rows"].as_array().unwrap().len(), per);
        assert_eq!(v["table"]["pager"]["page"], 1);
        assert_eq!(v["table"]["pager"]["pages"], 2);
        assert_eq!(
            v["table"]["shown"],
            per + 5,
            "the summary counts every page"
        );
        let v = page("2");
        assert_eq!(v["rows"].as_array().unwrap().len(), 5);
        assert_eq!(v["rows"][0]["id"], per);
        assert_eq!(v["table"]["pager"]["page"], 2);
        assert!(v.get("more").is_none());
    }

    #[test]
    fn an_opened_runs_jobs_are_cut_to_the_j_keys_with_the_table_that_drew_them() {
        let job = |name: &str, class: &str| hub_core::run_detail::JobRow {
            job: name.into(),
            class: class.into(),
            result: "success".into(),
            ..Default::default()
        };
        let d = hub_core::run_detail::RunDetail {
            jobs: vec![
                job("lint", "light"),
                job("unit", "pool"),
                job("e2e", "pool"),
            ],
            ..Default::default()
        };
        let uri = "/api/builds/detail?run_id=7&jq=class:pool&q=lint"
            .parse()
            .unwrap();
        let axum::extract::Query(q) =
            axum::extract::Query::<std::collections::HashMap<String, String>>::try_from_uri(&uri)
                .unwrap();
        let k = table::Keys::of(&q, JOBS_PRE);
        let secs = sections(
            &run(7, "green"),
            &d,
            &k.view::<hub_core::run_detail::JobRow>(),
            k.page(),
        );
        let t = secs
            .iter()
            .flat_map(|s| s.parts.iter())
            .find_map(|p| match p {
                hub_core::view::Part::Table(t) if t.id == "bldj" => Some(t),
                _ => None,
            })
            .expect("the Jobs table");
        let names: Vec<&str> = t.rows.iter().map(|r| r.cells[0].value.as_str()).collect();
        assert_eq!(
            names,
            ["unit", "e2e"],
            "a plain `q` is another table's, not the jobs'"
        );
        let sum = t.view.as_ref().unwrap();
        assert_eq!((sum.total, sum.shown), (3, 2));
    }

    /// A draw that counts itself: how many times `shown` drew.
    fn counted(n: &Arc<std::sync::atomic::AtomicUsize>) -> impl FnOnce(&Builds, &Query) -> String {
        let n = n.clone();
        move |b: &Builds, q: &Query| {
            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            render(b, q)
        }
    }

    #[tokio::test]
    async fn a_second_request_on_the_same_read_is_not_drawn_again_and_a_new_read_is() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let cache: Shown = ViewCache::new("test");
        let drawn = Arc::new(AtomicUsize::new(0));
        let (b, q) = (Arc::new(sample()), Query::default());
        let first = shown(&cache, b.clone(), q.clone(), counted(&drawn)).await;
        let again = shown(&cache, b.clone(), q.clone(), counted(&drawn)).await;
        assert_eq!(first, again);
        assert_eq!(drawn.load(SeqCst), 1, "the same read and view draw once");
        // negative controls: a refreshed read and another view are each drawn.
        let fresh = Arc::new(sample());
        shown(&cache, fresh.clone(), q.clone(), counted(&drawn)).await;
        assert_eq!(drawn.load(SeqCst), 2, "a new read is a new key");
        let red = Query {
            bs: "red".into(),
            ..Default::default()
        };
        let body = shown(&cache, fresh, red, counted(&drawn)).await;
        assert_eq!(drawn.load(SeqCst), 3, "another view is a new key");
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["rows"].as_array().unwrap().len(), 1);
    }
}
