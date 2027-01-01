//! The Costs tab: `hub_core::costs`, the reader and view the hub TUI draws too. The view (cut,
//! window, query, sort) is in the request, so a URL such as `#costs?by=model&w=7d&q=harness:codex`
//! is the whole state. Each section table keeps its own view keys under its prefix (table.js `pre`):
//! `s` Sections, `c` Consumers, `b` the bills, `gr` the spend groups, `h` the period rows, `a` Burn,
//! `t` the tool table, `l` the slowest tools and `u` the CPU block. `tw=day` picks the tool table's
//! day window and `tok` the tool rows opened (comma-joined paths).
//!
//! The answer is the page hub-core describes (`costs::page`, the one both hubs draw), the main
//! table's summary for its bar, the read's errors and the inner tabs that need a look.
//!
//! One read shells out twice and parses calls.jsonl and a month of snapshots (about 1s), and
//! every figure in it moves nightly or per call, so every open tab and view shares one read for
//! `COSTS_SECS`. The lock is held across the read, so tabs that refresh together wait on one.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::Query;
use axum::http::StatusCode;
use axum::Json;
use hub_core::costs::{self, Board, Costs, Line};
use hub_core::display::Shown;
use hub_core::layout::page_rows;
use hub_core::session_actions::System;
use hub_core::table::{self, Keys, Summary};
use hub_core::view::Section;
use serde::{Deserialize, Serialize};

use crate::cache::{off, ReadCache};
use crate::{bad, ApiResult};

const COSTS_SECS: u64 = 120;
/// Each token snapshot outdates the read, and it took 21 s at the median on razer (496 runs a
/// day): about four times that, under its TTL (`cache::EVENT_FLOOR`).
// mechanism: a bound on how often a costly read reruns, no operator choice
const COSTS_EVERY: Duration = Duration::from_secs(90);

pub(crate) static LAST: ReadCache<Costs, COSTS_SECS> =
    ReadCache::new("costs").at_most_every(COSTS_EVERY);

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct CostsQuery {
    pub by: String,
    pub w: String,
    pub q: String,
    pub sort: String,
    pub dir: String,
    /// The spend table's page.
    pub pg: String,
    /// The Spend table: the day shown, the cut (`g`) and the group opened (`gv`), the session
    /// table's own sort, and the session opened.
    pub day: String,
    pub dsort: String,
    pub ddir: String,
    pub sid: String,
    pub g: String,
    pub gv: String,
    /// The tool table's window (`day`, else 7d) and its opened rows.
    pub tw: String,
    pub tok: String,
}

/// What the tab draws: the page, the main table's summary (the bar over its rows), the errors a
/// failed read shows instead, and the inner tabs that need a look.
#[derive(Serialize)]
pub struct Answer {
    pub at: i64,
    pub table: Summary,
    pub errors: Vec<Shown>,
    pub amber: Vec<&'static str>,
    pub page: Vec<Section>,
}

/// The board's page under the request's tool-table keys.
fn answer(b: Board, q: &CostsQuery) -> Answer {
    let o = costs::Opts {
        tok_day: q.tw == "day",
        tok_open: q
            .tok
            .split(',')
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect(),
    };
    Answer {
        page: costs::page(&b, &o),
        at: b.at,
        table: b.table,
        errors: b.errors,
        amber: b.amber,
    }
}

/// A write the page shows (a budget raise, a settings override): the next read waits for the
/// fresh one.
pub fn written() {
    LAST.clear();
}

/// A read that found no spend (no live file, no nightly day) and hit an error is not kept: the
/// next refresh tries again.
fn kept(c: &Costs) -> bool {
    c.live.is_some() || !c.spend_days.is_empty() || c.errors.is_empty()
}

/// The one kept read, the tab's and the Overview's Costs card's.
pub async fn read() -> Result<Arc<Costs>, String> {
    let read = off(|| {
        let now = chrono::Utc::now().timestamp();
        costs::read(&System, &costs::Paths::from_env(), now)
    });
    LAST.get_if((), read, kept).await
}

pub async fn get(
    Query(q): Query<CostsQuery>,
    Query(all): Query<HashMap<String, String>>,
) -> ApiResult<Json<Answer>> {
    let c = read()
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(answer(board(&c, &q, &all), &q)))
}

/// The board under the request's view. The spend table and each section table send one page of
/// their section's `page_rows`; their `table.shown` still counts every row. Consumers is built
/// again here under its own view.
fn board(c: &Costs, q: &CostsQuery, all: &HashMap<String, String>) -> Board {
    let sec = Keys::of(all, "s");
    let mut b = costs::board(
        c,
        &q.by,
        &q.w,
        &q.q,
        &q.sort,
        &q.dir,
        sec,
        &hub_core::spend_history::Pick {
            day: &q.day,
            sort: &q.dsort,
            dir: &q.ddir,
            sid: &q.sid,
            group: &q.g,
            in_group: &q.gv,
        },
    );
    let mut rows: Vec<&Line> = b.rows.iter().collect();
    table::page(
        &mut rows,
        &mut b.table,
        q.pg.parse().unwrap_or(1),
        page_rows("table"),
    );
    b.rows = rows.into_iter().cloned().collect();
    if let Some(t) = b.sections.table.as_mut() {
        t.cut(&mut b.sections.rows, sec.page(), page_rows("sections"));
    }
    b.consumers = costs::consumers(c, Keys::of(all, "c"));
    b.budget.view(Keys::of(all, "b"), page_rows("budget"));
    b.day
        .view_groups(Keys::of(all, "gr"), page_rows("spend-groups"));
    b.history
        .view(Keys::of(all, "h"), page_rows("spend-periods"));
    b.burn.view(Keys::of(all, "a"), page_rows("burn"));
    b.cpu.view(Keys::of(all, "u"), page_rows("cpu"));
    if let Some(t) = b.tokens.as_mut() {
        t.view(Keys::of(all, "t"), Keys::of(all, "l"), page_rows("tokens"));
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_read_that_found_no_spend_is_not_kept() {
        let failed = Costs {
            errors: vec![hub_core::display::Shown::note("fleet-cost.json: missing")],
            ..Costs::default()
        };
        assert!(!kept(&failed));
        assert!(kept(&Costs::default()), "a quiet day is kept");
    }

    #[test]
    fn the_spend_table_and_sections_send_one_page_and_count_every_row() {
        let (per, sper) = (page_rows("table"), page_rows("sections"));
        let c = Costs {
            at: 1_000,
            calls: (0..per + 3)
                .map(|i| costs::Call {
                    runner: format!("r{i}"),
                    at: 1_000,
                    cost: Some(i as f64),
                    ..Default::default()
                })
                .collect(),
            sections: hub_core::sections::Sections {
                days: 7,
                all: hub_core::sections::Section {
                    prs: 1,
                    ..Default::default()
                },
                rows: (0..sper + 2)
                    .map(|i| hub_core::sections::Section {
                        area: format!("s{i}"),
                        ..Default::default()
                    })
                    .collect(),
            },
            ..Costs::default()
        };
        let q = CostsQuery {
            by: "runner".into(),
            pg: "2".into(),
            ..CostsQuery::default()
        };
        let b = board(&c, &q, &HashMap::from([("spg".into(), "2".into())]));
        assert_eq!(b.rows.len(), 3);
        assert_eq!(b.table.shown, per + 3, "shown counts every page");
        assert_eq!(b.table.pager.map(|p| (p.page, p.pages)), Some((2, 2)));
        let s = b.sections.table.as_ref().unwrap();
        assert_eq!((b.sections.rows.len(), s.shown), (2, sper + 2));
        assert_eq!(s.pager.map(|p| p.page), Some(2));
        let keys: Vec<_> = s.picks.rows.iter().map(|p| p.key.clone()).collect();
        assert_eq!(
            keys,
            [format!("s{sper}"), format!("s{}", sper + 1)],
            "a box for each row sent"
        );
        let first = board(
            &c,
            &CostsQuery {
                by: "runner".into(),
                ..CostsQuery::default()
            },
            &HashMap::new(),
        );
        assert_eq!(first.rows.len(), per, "no page asked is the first");
    }

    #[test]
    fn a_section_table_s_prefixed_query_sends_only_its_matching_rows_and_a_summary() {
        let acct = |name: &str, kind: &str| hub_core::burn::Account {
            account: name.into(),
            kind: kind.into(),
            ..Default::default()
        };
        let bill = |name: &str, group: &str| hub_core::budget::Bill {
            account: name.into(),
            group: hub_core::display::Shown::name(group),
            ..Default::default()
        };
        let c = Costs {
            burn: hub_core::burn::Burn {
                accounts: vec![acct("main", "claude"), acct("codex", "codex")],
                ..Default::default()
            },
            budget: hub_core::budget::Budget {
                groups: vec![hub_core::budget::Group {
                    name: hub_core::display::Shown::name("CI"),
                    bills: vec![bill("github", "CI"), bill("aws", "Infra")],
                    ..Default::default()
                }],
                ..Default::default()
            },
            ..Costs::default()
        };
        let all = HashMap::from([
            ("aq".to_string(), "kind:codex".to_string()),
            ("bq".to_string(), "group:infra".to_string()),
        ]);
        let b = board(&c, &CostsQuery::default(), &all);
        let names: Vec<&str> = b.burn.accounts.iter().map(|a| a.account.as_str()).collect();
        assert_eq!(names, ["codex"]);
        let t = b.burn.table.as_ref().unwrap();
        assert_eq!((t.total, t.shown), (2, 1));
        let bills: Vec<&str> = b.budget.rows.iter().map(|r| r.account.as_str()).collect();
        assert_eq!(bills, ["aws"], "the bills table reads only its own prefix");
        assert_eq!(b.budget.table.as_ref().map(|t| t.total), Some(2));
    }

    #[test]
    fn the_answer_is_the_page_in_layout_order_under_the_tool_table_keys() {
        let q = CostsQuery {
            tw: "day".into(),
            tok: "Bash,,Other".into(),
            ..CostsQuery::default()
        };
        let a = answer(board(&Costs::default(), &q, &HashMap::new()), &q);
        let ids: Vec<&str> = a.page.iter().map(|s| s.id).collect();
        assert_eq!(
            ids,
            [
                "totals",
                "sessions",
                "spend",
                "table",
                "burn",
                "consumers",
                "tokens",
                "budget"
            ],
            "a section with nothing read is left out, the rest keep the layout's order"
        );
        let json = serde_json::to_value(&a).unwrap();
        assert!(json["page"][0]["parts"][0]["tiles"].is_array(), "{json}");
    }
}
