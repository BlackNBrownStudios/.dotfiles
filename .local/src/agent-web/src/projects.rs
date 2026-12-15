//! The Projects tab: one card per lab project with its open version's progress and what is in
//! flight on it, from `hub_core::projects::gather`, the join the hub TUI's Projects tab, the
//! waybar chip and the phone read. Each card carries `summary`, the one progress line every
//! surface prints word for word. `/api/projects` takes the table's `q`, `s`, `sort` and `dir`
//! (`impl table::Row for projects::Card`) and answers the cards the view keeps with `table`.
//! `/api/projects/{name}/page` is one project's page (`hub_core::page`: its flow, what needs the
//! human, epics by system, next stage and shipped versions), for a card to read when it is
//! opened, never for every card. Its chain is the Deliverables' kept read (`crate::epics`).
//! A project's intake pause is set on Flow's intake panel (`settings::set_project`), not here.
//! `POST /api/projects/prio {profile, name, prio, hours}` sets or clears a project's focus
//! (`focus` or `normal`) through `projects::set_prio`, the one writer: a focus lasts `hours`
//! (notes' default when absent).

use std::collections::HashMap;
use std::convert::Infallible;
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::Json;
use hub_core::projects::{Card, Projects};
use hub_core::table::View;
use hub_core::{page, projects};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::cache::{self, off, within, ReadCache};
use crate::sessions::TableQuery;
use crate::{bad, ApiResult};

/// The one kept `projects::gather`, which the tab and Home's Projects card both read: a minute,
/// Home's cadence, answered stale and refreshed behind like every kept read.
pub static GATHERED: ReadCache<Projects, 60> = ReadCache::new("projects");

/// The kept gather, over the board feed Home keeps (`board::kept`), so it adds no `notes board`
/// read of its own (1.3 s at load 30 on the lease holder, agent-web-bug-bash-1207).
pub async fn kept() -> Result<Arc<Projects>, String> {
    GATHERED
        .get((), async {
            let feed = crate::board::kept().await.ok();
            off(move || {
                let feed = feed.as_deref().and_then(|f| f.as_ref().ok());
                projects::gather_with(feed)
            })
            .await
        })
        .await
}

/// The cards the view keeps, in its order, with the controls that drew them. What no card
/// claims and what failed are the whole tab's, so no view narrows them.
fn shown(p: &Projects, q: &TableQuery) -> Value {
    let view = View::new::<Card>(&q.q, &q.s, &q.sort, &q.dir);
    let (cards, mut table) = view.summary(&p.cards);
    table.links = hub_core::table::links(&cards);
    let mut out = projects::to_json(&Projects {
        cards: cards.into_iter().cloned().collect(),
        unlinked: p.unlinked.clone(),
        errors: p.errors.clone(),
        board_open: p.board_open,
        board_backlog: p.board_backlog,
        board_running: p.board_running,
        board_queued: p.board_queued,
        board_waiting: p.board_waiting,
        board_epics: p.board_epics,
        board_human: p.board_human,
        board_profiles: p.board_profiles.clone(),
        board_7d: p.board_7d,
    });
    out["table"] = json!(table);
    out["focus"] = projects::focus_json(&p.cards);
    out
}

pub async fn get(Query(q): Query<TableQuery>) -> ApiResult<Json<Value>> {
    kept()
        .await
        .map(|p| Json(shown(&p, &q)))
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PrioBody {
    profile: String,
    name: String,
    prio: String,
    #[serde(default)]
    hours: Option<u32>,
}

/// Set or clear one project's focus. The cards read it, so their read is dropped and the
/// page's next read shows the write, and so does the Settings page's projects group.
pub async fn set_prio(Json(b): Json<PrioBody>) -> ApiResult<StatusCode> {
    let r =
        crate::queue::act(move |r| projects::set_prio(r, &b.profile, &b.name, &b.prio, b.hours))
            .await;
    if r.is_ok() {
        GATHERED.clear();
        crate::settings::written();
    }
    r
}

/// How long a project's kept page answers without a read behind it: a minute, the cards' keep.
const PAGE_SECS: u64 = 60; // mechanism: the cards' keep, and a write clears it, so no operator choice

/// How long an open waits on a cold page read before it answers that the page is still reading,
/// under reqlog's `SLOW`: the page's CLIs and a cold epics read took 4 to 24 s (ar-7993).
const PAGE_WAIT: Duration = Duration::from_millis(1500);

/// The most projects kept at once; past it the kept pages are dropped, so a name typed into the
/// URL cannot grow the map without bound.
const PAGES_MAX: usize = 64; // mechanism: a memory bound above the project count

/// What one read of a page keeps: the JSON the page route answers, and the `Page` the project's
/// lists (`project_lists`) narrow, so a keystroke in a list's search box never re-runs the page's reads.
#[derive(Clone, Debug)]
struct Kept {
    json: Value,
    page: Arc<page::Page>,
}

/// A page read: its JSON, or why it failed, which is kept too so a failure is answered at once and
/// read again behind the next open.
type Read = Result<Kept, String>;
type Pages = ReadCache<Read, PAGE_SECS>;

/// One kept page per project: a reopen inside `PAGE_SECS` is answered from memory, and an older one
/// at once with its `read_at` while one read runs behind.
static PAGES: LazyLock<Mutex<HashMap<String, Arc<Pages>>>> = LazyLock::new(Mutex::default);

fn kept_page(name: &str) -> Arc<Pages> {
    let mut pages = PAGES.lock().unwrap_or_else(|p| p.into_inner());
    if !pages.contains_key(name) && pages.len() >= PAGES_MAX {
        pages.clear();
    }
    pages
        .entry(name.to_string())
        .or_insert_with(|| Arc::new(ReadCache::new("project-page")))
        .clone()
}

/// A write through this server (`wrote`): every kept page is stale, answered at once and read
/// again behind, so the page shows the write when its `ready` comes.
pub fn written() {
    let pages = PAGES.lock().unwrap_or_else(|p| p.into_inner());
    pages.values().for_each(|c| c.clear());
}

/// One project's page, kept (`PAGES`). A cold read is waited on at most `PAGE_WAIT`; past it the
/// answer is `reading`, the read goes on, and its `ready` (`project-page`) has the open page read
/// again.
pub async fn page(Path(name): Path<String>) -> ApiResult<Json<Value>> {
    let read = read_page(name.clone());
    answered(kept_page(&name), PAGE_WAIT, read)
        .await
        .map(Json)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// The kept page, or past `wait` on a cold `read`, a body that says it is still reading.
async fn answered(
    pages: Arc<Pages>,
    wait: Duration,
    read: impl Future<Output = Read> + Send + 'static,
) -> Result<Value, String> {
    let name = pages.name();
    let kept = async move {
        let read = async move { Ok::<_, Infallible>(read.await) };
        pages.get_if((), read, |r| r.is_ok()).await
    };
    match within(wait, kept, move |_| cache::ready(name)).await {
        Some(Ok(Ok(r))) => (*r).clone().map(|k| k.json),
        Some(Ok(Err(never))) => match never {},
        Some(Err(panicked)) => Err(panicked),
        None => Ok(json!({ "reading": "still reading the page; it draws when the read lands" })),
    }
}

/// One project's `Page` for its lists: the kept read, waited on whole when it is cold (a list has no
/// "still reading" body of its own; the table's wait line covers it).
pub async fn read(name: &str) -> ApiResult<Arc<page::Page>> {
    let n = name.to_string();
    let read = async move { Ok::<_, Infallible>(read_page(n).await) };
    let got = match kept_page(name).get_if((), read, |r| r.is_ok()).await {
        Ok(got) => got,
        Err(never) => match never {},
    };
    match &*got {
        Ok(k) => Ok(k.page.clone()),
        Err(e) => Err(bad(StatusCode::BAD_GATEWAY, e.clone())),
    }
}

/// The page's chain comes from the one kept `fleet-bench epics` read (`crate::epics`), started
/// before the page's own reads so the two run side by side. `read_at` is when the read started,
/// so a kept page says how old it is.
async fn read_page(name: String) -> Read {
    let read_at = hub_core::jobs::now();
    let chains = tokio::spawn(crate::cache::carried(crate::epics::chains()));
    // Overview's count includes the departments' needs, as the TUI's does: the Coverage read is
    // kept, and runs beside the page's own reads.
    let coverage = tokio::spawn(crate::cache::carried(crate::departments::current()));
    let rt = tokio::runtime::Handle::current();
    let p = tokio::task::spawn_blocking(move || {
        let (runner, now) = (&hub_core::session_actions::System, read_at);
        let mut p = page::named_with(runner, &name, now, || {
            let all = rt.block_on(chains).map_err(|e| e.to_string())??;
            hub_core::epics::pick(&all, &name)
        })?;
        if let Some(groups) = p.check_read() {
            p.with_checks(&crate::releases::checks(&groups));
        }
        let cov = rt.block_on(coverage).ok();
        p.with_department_needs(cov.as_ref().and_then(|c| c.product(&name)));
        // Today's day record, the one the Log tab reads: the page holds this project's row of it.
        let today = chrono::Local::now().date_naive().to_string();
        let day = hub_core::boards::record(&hub_core::boards::daylog_dir(), Some(&today));
        p.with_merges_today(day.as_ref(), &chrono::Local);
        Ok::<_, String>(p)
    })
    .await
    .map_err(|e| e.to_string())??;
    let mut json = page::to_json(&p);
    json["read_at"] = json!(read_at);
    Ok(Kept {
        json,
        page: Arc::new(p),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cards() -> Projects {
        let card = |name: &str, stage: &str, waiting: usize| Card {
            profile: "personal".into(),
            name: name.into(),
            stage: stage.into(),
            waiting,
            ..Default::default()
        };
        Projects {
            cards: vec![card("garden", "alpha", 1), card("demo", "beta", 0)],
            unlinked: vec!["dotfiles: tidy".into()],
            errors: vec![hub_core::display::Shown::note("notes projects failed")],
            board_open: Some(7),
            board_running: Some(2),
            board_queued: Some(1),
            board_waiting: Some(4),
            board_epics: Some(3),
            board_7d: None,
            ..Default::default()
        }
    }

    /// A name the warm list's scan does not take for a cache of the server's.
    const TEST_PAGES: &str = "project-page-test";

    fn pages() -> Arc<Pages> {
        Arc::new(ReadCache::new(TEST_PAGES))
    }

    fn kept(json: Value) -> Read {
        Ok(Kept {
            json,
            page: Arc::default(),
        })
    }

    /// A read that never lands: a cold epics or coverage read, or the page's CLIs under load.
    fn never() -> impl Future<Output = Read> + Send + 'static {
        std::future::pending()
    }

    #[tokio::test(start_paused = true)]
    async fn a_cold_page_answers_reading_at_the_wait_and_the_read_it_started_fills_the_next_open() {
        let pages = pages();
        let (tx, rx) = tokio::sync::oneshot::channel::<Read>();
        let started = tokio::time::Instant::now();
        let got = answered(pages.clone(), PAGE_WAIT, async move { rx.await.unwrap() }).await;
        assert_eq!(
            started.elapsed(),
            PAGE_WAIT,
            "it waits the bound and no longer"
        );
        assert!(
            PAGE_WAIT < crate::reqlog::SLOW,
            "a cold open never logs slow"
        );
        assert!(got.unwrap()["reading"].is_string());
        // The read goes on behind the answer; the next open gets it, and never reads again.
        tx.send(kept(json!({ "project": "agent-runtime" })))
            .unwrap();
        let got = answered(pages, PAGE_WAIT, never()).await.unwrap();
        assert_eq!(got["project"], "agent-runtime");
    }

    #[tokio::test(start_paused = true)]
    async fn a_kept_page_is_answered_at_once_while_its_refresh_hangs_behind() {
        let pages = pages();
        let first = answered(pages.clone(), PAGE_WAIT, async { kept(json!({ "n": 1 })) }).await;
        assert_eq!(first.unwrap()["n"], 1);
        tokio::time::advance(Duration::from_secs(PAGE_SECS + 1)).await;
        pages.clear();
        let started = tokio::time::Instant::now();
        let got = answered(pages, PAGE_WAIT, never()).await.unwrap();
        assert_eq!(
            got["n"], 1,
            "the kept page, with its read_at, while the refresh runs"
        );
        assert!(started.elapsed() < PAGE_WAIT);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_read_is_answered_as_the_error_and_read_again_behind() {
        let pages = pages();
        let got = answered(pages.clone(), PAGE_WAIT, async {
            Err("notes projects lists no project x".to_string())
        })
        .await;
        assert_eq!(got.unwrap_err(), "notes projects lists no project x");
        // NEGATIVE CONTROL: the failure is not settled, so the next open reads again behind it.
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        let again = async move {
            let _ = tx.send(());
            kept(json!({ "n": 2 }))
        };
        assert!(answered(pages, PAGE_WAIT, again).await.is_err());
        rx.await.expect("a read started behind the kept failure");
    }

    #[test]
    fn the_view_keeps_cards_and_never_narrows_what_no_card_claims() {
        let q = TableQuery {
            q: "stage:beta".into(),
            ..Default::default()
        };
        let got = shown(&cards(), &q);
        assert_eq!(got["cards"].as_array().unwrap().len(), 1);
        assert_eq!(got["cards"][0]["name"], "demo");
        assert_eq!(got["cards"][0]["pace"], 0.0);
        assert_eq!(got["table"]["total"], 2);
        assert_eq!(got["table"]["shown"], 1);
        assert_eq!(got["unlinked"][0], "dotfiles: tidy");
        assert_eq!(got["errors"][0]["text"], "notes projects failed");
        // The Focus strip offers every card, never only the view's.
        assert_eq!(got["focus"]["all"].as_array().unwrap().len(), 2);
        assert_eq!(got["board_open"].as_u64(), Some(7));
        assert_eq!(
            [
                &got["board_running"],
                &got["board_queued"],
                &got["board_waiting"],
                &got["board_epics"]
            ]
            .map(|v| v.as_u64()),
            [Some(2), Some(1), Some(4), Some(3)],
            "the view keeps the board's split"
        );
    }

    #[test]
    fn a_plain_read_is_every_card_in_its_own_order_with_the_chips_counted() {
        let got = shown(&cards(), &TableQuery::default());
        assert_eq!(got["cards"][0]["name"], "garden");
        assert_eq!(got["cards"][1]["name"], "demo");
        let chips = got["table"]["states"].as_array().unwrap();
        assert_eq!(chips[0]["n"], 2);
        assert_eq!(chips[1]["name"], "in flight");
        assert_eq!(chips[1]["n"], 1);
        assert_eq!(chips[2]["name"], "waiting");
        assert_eq!(chips[2]["n"], 1);
    }
}
