//! Home's Proposals section: hub_core::proposals filtered and sorted here by `hub_core::table`,
//! so the page only draws. Decisions run through the action table.

use axum::extract::Query;
use axum::http::StatusCode;
use axum::Json;
use hub_core::home::{Home, SHOWN};
use hub_core::home_view;
use hub_core::proposals::{self, Proposal, StreamRow};
use hub_core::table::View;
use hub_core::view::Section;
use serde::{Deserialize, Serialize};

use crate::cache::{off, ReadCache};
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

/// The proposals the view keeps, for the cards a row opens, and the Proposals section drawn from
/// them (`home_view::proposals`): one page of `SHOWN` streams, and the records only while a
/// search or a state picks some. No other tab lists every proposal, so Home's glance pages them.
#[derive(Serialize)]
pub struct ProposalsPage {
    pub(crate) proposals: Vec<Proposal>,
    pub(crate) section: Section,
}

pub fn rows(home: &Home, q: &ViewQuery, now: i64) -> ProposalsPage {
    let open = &home.proposals;
    let view = View::new::<Proposal>(&q.q, &q.s, &q.sort, &q.dir);
    let (kept, table) = view.shown_page(open, q.pg.parse().unwrap_or(1), SHOWN);
    let by_stream = proposals::by_stream(open);
    let (shown, streams_table) = View::new::<StreamRow>(&q.tq, &q.ts, &q.tsort, &q.tdir)
        .shown_page(&by_stream, q.tpg.parse().unwrap_or(1), SHOWN);
    let shown: Vec<StreamRow> = shown.into_iter().cloned().collect();
    let searched = !(table.q.is_empty() && table.state.is_empty());
    let records = searched.then_some((&kept[..], table));
    let section = home_view::proposals(home, &shown, Some(streams_table), records, now);
    ProposalsPage {
        proposals: kept.into_iter().cloned().collect(),
        section,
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
    let home = Home {
        proposals_head: hub_core::display::Shown::sub(&proposals::heading(&open)),
        proposals: (*open).clone(),
        ..Home::default()
    };
    Ok(Json(rows(&home, &q, hub_core::jobs::now())))
}

/// The open proposals, kept until agent-propose's store moves (the watcher outdates it) or
/// this server accepts or rejects one: a search keystroke reads none.
pub(crate) static OPEN: ReadCache<Vec<Proposal>, OPEN_SECS> = ReadCache::new("proposals");
// mechanism: a backstop for a missed store event; the event outdates it first
const OPEN_SECS: u64 = 60;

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
            proposals_head: hub_core::display::Shown::sub("2 from 1 stream"),
            ..Home::default()
        }
    }

    fn page(h: &Home, q: &ViewQuery) -> serde_json::Value {
        serde_json::to_value(rows(h, q, 0)).unwrap()
    }

    #[test]
    fn a_state_cuts_the_records_and_keeps_the_totals() {
        let q = ViewQuery {
            s: "none".into(),
            ..ViewQuery::default()
        };
        let v = page(&home(), &q);
        assert_eq!(v["proposals"].as_array().unwrap().len(), 1);
        assert_eq!(v["proposals"][0]["id"], "bb");
        let records = &v["section"]["parts"][1];
        assert_eq!(records["id"], "home-prop");
        assert_eq!(
            (
                records["view"]["shown"].as_u64(),
                records["view"]["total"].as_u64()
            ),
            (Some(1), Some(2))
        );
        assert_eq!(v["section"]["head"]["count"], "2 from 1 stream");
    }

    #[test]
    fn with_no_search_the_section_lists_streams_alone() {
        let v = page(&home(), &ViewQuery::default());
        let parts = v["section"]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 1, "no records without a search");
        assert_eq!(parts[0]["id"], "home-str");
        assert_eq!(
            parts[0]["rows"].as_array().unwrap().len(),
            1,
            "one row per stream"
        );
        assert_eq!(
            v["proposals"].as_array().unwrap().len(),
            2,
            "the cards still have every kept proposal"
        );
    }

    #[test]
    fn past_shown_rows_the_records_page_and_count_every_one() {
        let h = Home {
            proposals: (0..SHOWN + 2)
                .map(|i| Proposal {
                    id: format!("p{i}"),
                    stream: "p".into(),
                    ..Proposal::default()
                })
                .collect(),
            ..Home::default()
        };
        let q = ViewQuery {
            q: "p".into(),
            pg: "2".into(),
            ..ViewQuery::default()
        };
        let v = page(&h, &q);
        assert_eq!(v["proposals"].as_array().unwrap().len(), 2);
        let view = &v["section"]["parts"][1]["view"];
        assert_eq!(view["shown"], SHOWN + 2);
        assert_eq!(
            (
                view["pager"]["page"].as_u64(),
                view["pager"]["pages"].as_u64()
            ),
            (Some(2), Some(2))
        );
    }

    #[test]
    fn a_streams_query_keeps_the_matching_streams_and_counts_every_one() {
        let row = |id: &str, stream: &str, project: &str| Proposal {
            id: id.into(),
            stream: stream.into(),
            project: project.into(),
            ..Proposal::default()
        };
        let h = Home {
            proposals: vec![
                row("a", "dream", "dotfiles"),
                row("b", "ci-failures", "unity"),
                row("c", "docs-cleanup", "dotfiles"),
            ],
            ..Home::default()
        };
        let q = ViewQuery {
            tq: "project:dotfiles".into(),
            ..ViewQuery::default()
        };
        let v = page(&h, &q);
        let streams = &v["section"]["parts"][0];
        let names: Vec<&str> = streams["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["key"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["dream", "docs-cleanup"]);
        assert_eq!(streams["view"]["q"], "project:dotfiles");
        assert_eq!(
            (
                streams["view"]["shown"].as_u64(),
                streams["view"]["total"].as_u64()
            ),
            (Some(2), Some(3))
        );
        assert_eq!(
            v["proposals"].as_array().unwrap().len(),
            3,
            "the proposals' own view is untouched"
        );
    }
}
