//! The Projects tab: one card per lab project with its open version's progress and what is in
//! flight on it, from `hub_core::projects::gather`, the join the hub TUI's Projects tab, the
//! waybar chip and the phone read. Each card carries `summary`, the one progress line every
//! surface prints word for word. `/api/projects` takes the table's `q`, `s`, `sort` and `dir`
//! (`impl table::Row for projects::Card`) and answers the cards the view keeps with `table`.
//! `/api/projects/{name}/page` is one project's page (`hub_core::page`: its flow, what needs the
//! human, epics by system, next stage and shipped versions), for a card to read when it is
//! opened, never for every card. Its chain is the Deliverables' kept read (`crate::epics`).
//! `POST /api/projects/intake {profile, name, intake}` pauses or reopens a project's intake
//! (`paused` or `open`) through `projects::set_intake`, the one writer: a paused board takes no new
//! agent row but the person's own words.
//! `POST /api/projects/prio {profile, name, prio, hours}` sets or clears a project's focus
//! (`focus` or `normal`) through `projects::set_prio`, the one writer: a focus lasts `hours`
//! (notes' default when absent).

use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::routing::{post, Router};
use axum::Json;
use hub_core::projects::{Card, Projects};
use hub_core::session_actions::System;
use hub_core::table::View;
use hub_core::{page, projects};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::cache::{off, ReadCache};
use crate::sessions::TableQuery;
use crate::{bad, ApiResult};

/// The one kept `projects::gather`, which the tab and Home's Projects card both read: a minute,
/// Home's cadence, answered stale and refreshed behind like every kept read.
pub static GATHERED: ReadCache<Projects, 60> = ReadCache::new("projects");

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
        board_7d: p.board_7d,
    });
    out["table"] = json!(table);
    out["focus"] = projects::focus_json(&p.cards);
    out
}

pub async fn get(Query(q): Query<TableQuery>) -> ApiResult<Json<Value>> {
    GATHERED
        .get((), off(projects::gather))
        .await
        .map(|p| Json(shown(&p, &q)))
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))
}

/// The two writes a project card makes, focus and intake.
pub fn writes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new()
        .route("/api/projects/prio", post(set_prio))
        .route("/api/projects/intake", post(set_intake))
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
/// page's next read shows the write.
pub async fn set_prio(Json(b): Json<PrioBody>) -> ApiResult<StatusCode> {
    let r = crate::queue::act(move || {
        projects::set_prio(&System, &b.profile, &b.name, &b.prio, b.hours)
    })
    .await;
    if r.is_ok() {
        GATHERED.clear();
    }
    r
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntakeBody {
    profile: String,
    name: String,
    intake: String,
}

/// Pause or reopen one project's intake. The cards read it, so their read is dropped and the
/// page's next read shows the write.
pub async fn set_intake(Json(b): Json<IntakeBody>) -> ApiResult<StatusCode> {
    let r =
        crate::queue::act(move || projects::set_intake(&System, &b.profile, &b.name, &b.intake))
            .await;
    if r.is_ok() {
        GATHERED.clear();
    }
    r
}

/// The page's chain comes from the one kept `fleet-bench epics` read (`crate::epics`), started
/// before the page's own reads so the two run side by side; a page opened again inside its
/// keep reads only its own few CLIs.
pub async fn page(Path(name): Path<String>) -> ApiResult<Json<Value>> {
    let chains = tokio::spawn(crate::epics::chains());
    // Overview's count includes the departments' needs, as the TUI's does: the Coverage read is
    // kept, and runs beside the page's own reads.
    let coverage = tokio::spawn(crate::departments::current());
    let rt = tokio::runtime::Handle::current();
    let p = tokio::task::spawn_blocking(move || {
        let (runner, now) = (&hub_core::session_actions::System, hub_core::jobs::now());
        let mut p = page::named_with(runner, &name, now, || {
            let all = rt.block_on(chains).map_err(|e| e.to_string())??;
            hub_core::epics::pick(&all, &name)
        })?;
        if let Some(groups) = p.check_read() {
            p.with_checks(&crate::releases::checks(&groups));
        }
        let cov = rt.block_on(coverage).ok();
        p.with_department_needs(cov.as_ref().and_then(|c| c.product(&name)));
        Ok::<_, String>(p)
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(page::to_json(&p)))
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
            errors: vec!["notes projects failed".into()],
            board_open: Some(7),
            board_7d: None,
        }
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
        assert_eq!(got["errors"][0], "notes projects failed");
        // The Focus strip offers every card, never only the view's.
        assert_eq!(got["focus"]["all"].as_array().unwrap().len(), 2);
        assert_eq!(got["board_open"].as_u64(), Some(7));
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
