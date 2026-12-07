//! Home's Proposals section: hub_core::proposals filtered and sorted here by `hub_core::table`,
//! so the page only draws, and the accept and reject buttons.

use axum::extract::Query;
use axum::http::StatusCode;
use axum::Json;
use hub_core::home::{Home, SHOWN};
use hub_core::proposals::{self, Proposal, StreamRow};
use hub_core::table::{self, Summary, View};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::cache::{off, ReadCache};
use crate::queue::act;
use crate::{bad, ApiResult};

/// The table views, the same keys the page keeps in its URL: Proposals' plain ones and the
/// streams table's under the `t` prefix (`tq`, `ts`, `tsort`, `tdir`, `tpg`; home.js `STREAM_PRE`).
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct ViewQuery {
    q: String,
    s: String,
    sort: String,
    dir: String,
    pg: String,
    tq: String,
    ts: String,
    tsort: String,
    tdir: String,
    tpg: String,
}

/// Home with `proposals` cut to the rows the view keeps, and the controls that drew them.
#[derive(Serialize)]
pub struct HomePage {
    #[serde(flatten)]
    home: Home,
    proposals_table: Summary,
    /// Every open proposal one row per stream, cut to the streams table's view and page
    /// (`proposals::by_stream`), and the controls that drew them.
    streams: Vec<StreamRow>,
    streams_table: Summary,
    /// Grafana's base for the flow strip's graph link, as `/api/flow` sends it.
    grafana: Option<String>,
}

pub fn page(mut home: Home, q: &ViewQuery) -> HomePage {
    let kept = rows(&home.proposals, q);
    home.proposals = kept.proposals;
    HomePage {
        home,
        proposals_table: kept.proposals_table,
        streams: kept.streams,
        streams_table: kept.streams_table,
        grafana: hub_core::infra::grafana(),
    }
}

/// Just the Proposals section of `/api/home`: the rows the view keeps, their heading and the
/// controls, flat under the same keys, so the page can lay it over the Home it already holds.
#[derive(Serialize)]
pub struct ProposalsPage {
    proposals: Vec<Proposal>,
    proposals_head: String,
    proposals_table: Summary,
    streams: Vec<StreamRow>,
    streams_table: Summary,
}

/// One page of `SHOWN` rows: no other tab lists every proposal, so Home's glance pages them.
pub fn rows(open: &[Proposal], q: &ViewQuery) -> ProposalsPage {
    let view = View::new::<Proposal>(&q.q, &q.s, &q.sort, &q.dir);
    let (mut kept, mut proposals_table) = view.summary(open);
    table::page(
        &mut kept,
        &mut proposals_table,
        q.pg.parse().unwrap_or(1),
        SHOWN,
    );
    let by_stream = proposals::by_stream(open);
    let (mut shown, mut streams_table) =
        View::new::<StreamRow>(&q.tq, &q.ts, &q.tsort, &q.tdir).summary(&by_stream);
    table::page(
        &mut shown,
        &mut streams_table,
        q.tpg.parse().unwrap_or(1),
        SHOWN,
    );
    ProposalsPage {
        proposals_head: hub_core::proposals::heading(open),
        streams: shown.into_iter().cloned().collect(),
        streams_table,
        proposals: kept.into_iter().cloned().collect(),
        proposals_table,
    }
}

/// `GET /api/home/proposals`: a search keystroke or a sort changes only this section, and
/// `/api/home` reads the fleet state, the queue and its stats, the board and Prometheus to
/// answer it (about 1.6s at load 20, agent-queue's two reads being 1.5s of it). This reads
/// agent-propose alone.
pub async fn list(Query(q): Query<ViewQuery>) -> ApiResult<Json<ProposalsPage>> {
    let read = async { off(|| proposals::read(&hub_core::session_actions::System)).await? };
    let open = OPEN
        .get((), read)
        .await
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(rows(&open, &q)))
}

/// The open proposals, kept until agent-propose's store moves (`outdate`, from the watcher) or
/// this server accepts or rejects one: a search keystroke reads none.
static OPEN: ReadCache<Vec<Proposal>, OPEN_SECS> = ReadCache::new("proposals");
// mechanism: a backstop for a missed store event; the event outdates it first
const OPEN_SECS: u64 = 60;

/// agent-propose's store moved: the next list answers the kept one and reads behind it.
pub fn outdate() {
    OPEN.outdate();
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IdBody {
    id: String,
}

pub async fn accept(Json(b): Json<IdBody>) -> ApiResult<Json<Value>> {
    decide(b.id, "accepted", proposals::accept).await
}

pub async fn reject(Json(b): Json<IdBody>) -> ApiResult<Json<Value>> {
    decide(b.id, "rejected", proposals::reject).await
}

/// An accept or reject, answered with the id it decided and its new state, so the page drops
/// the row from what it holds without a re-read; agent-propose prints no record of its own.
async fn decide(
    id: String,
    state: &'static str,
    f: fn(&dyn hub_core::session_actions::Runner, &str) -> Result<String, String>,
) -> ApiResult<Json<Value>> {
    let target = id.clone();
    act(move |r| f(r, &id)).await?;
    OPEN.outdate();
    Ok(Json(json!({ "id": target, "state": state })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home() -> Home {
        let row = |id: &str, verb: &str| Proposal {
            id: id.into(),
            verb: verb.into(),
            ..Proposal::default()
        };
        Home {
            proposals: vec![row("aa", "queue"), row("bb", "none")],
            proposals_head: "2 from 1 stream".into(),
            ..Home::default()
        }
    }

    #[test]
    fn the_view_cuts_the_rows_and_keeps_the_totals() {
        let q = ViewQuery {
            s: "none".into(),
            ..ViewQuery::default()
        };
        let p = page(home(), &q);
        assert_eq!(p.home.proposals.len(), 1);
        assert_eq!(p.home.proposals[0].id, "bb");
        assert_eq!((p.proposals_table.shown, p.proposals_table.total), (1, 2));
        assert_eq!(p.home.proposals_head, "2 from 1 stream");
    }

    #[test]
    fn the_section_alone_matches_what_home_draws() {
        let q = ViewQuery {
            s: "none".into(),
            ..ViewQuery::default()
        };
        let open = home().proposals;
        let v = serde_json::to_value(rows(&open, &q)).unwrap();
        let full = serde_json::to_value(page(home(), &q)).unwrap();
        for k in [
            "proposals",
            "proposals_head",
            "proposals_table",
            "streams",
            "streams_table",
        ] {
            assert_eq!(v[k], full[k], "{k}");
        }
        assert_eq!(v.as_object().unwrap().len(), 5);
    }

    #[test]
    fn past_shown_rows_the_section_pages_and_counts_every_one() {
        let open: Vec<Proposal> = (0..SHOWN + 2)
            .map(|i| Proposal {
                id: format!("p{i}"),
                ..Proposal::default()
            })
            .collect();
        let q = ViewQuery {
            pg: "2".into(),
            ..ViewQuery::default()
        };
        let p = rows(&open, &q);
        assert_eq!(p.proposals.len(), 2);
        assert_eq!(p.proposals_table.shown, SHOWN + 2);
        assert_eq!(
            p.proposals_table.pager.map(|g| (g.page, g.pages)),
            Some((2, 2))
        );
        assert!(rows(&open[..SHOWN], &ViewQuery::default())
            .proposals_table
            .pager
            .is_none());
    }

    #[test]
    fn the_page_is_home_flat_with_the_table_beside_it() {
        let v = serde_json::to_value(page(home(), &ViewQuery::default())).unwrap();
        assert_eq!(v["proposals"].as_array().unwrap().len(), 2);
        assert_eq!(v["proposals_table"]["total"], 2);
        assert_eq!(
            v["streams"].as_array().unwrap().len(),
            1,
            "one row per stream"
        );
        assert!(v["needs"].is_array());
    }

    #[test]
    fn a_streams_query_keeps_the_matching_streams_and_counts_every_one() {
        let row = |id: &str, stream: &str, project: &str| Proposal {
            id: id.into(),
            stream: stream.into(),
            project: project.into(),
            ..Proposal::default()
        };
        let open = [
            row("a", "dream", "dotfiles"),
            row("b", "ci-failures", "unity"),
            row("c", "docs-cleanup", "dotfiles"),
        ];
        let q = ViewQuery {
            tq: "project:dotfiles".into(),
            ..ViewQuery::default()
        };
        let v = serde_json::to_value(rows(&open, &q)).unwrap();
        let names: Vec<&str> = v["streams"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["stream"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["dream", "docs-cleanup"]);
        assert_eq!(v["streams_table"]["q"], "project:dotfiles");
        assert_eq!(
            (
                v["streams_table"]["shown"].as_u64(),
                v["streams_table"]["total"].as_u64()
            ),
            (Some(2), Some(3))
        );
        assert_eq!(
            v["proposals_table"]["total"], 3,
            "the proposals' own view is untouched"
        );
    }
}
