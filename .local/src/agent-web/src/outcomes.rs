//! Log's Ranked inner tab: the week's sessions worst first, and a session's card when its row is
//! opened. Both go through `hub_core::outcomes`, which the hub TUI reads too, so the list and the
//! card read the same on both surfaces. The list is a table on the shared table
//! (`hub_core::table`, view keys under the `k` prefix: `kq`, `ks`, `ksort`, `kdir`, `kpg`), cut
//! from the kept ranking, so a keystroke in the search re-runs nothing.

use axum::extract::Query;
use axum::http::StatusCode;
use axum::Json;
use hub_core::outcomes::{self, Ranked};
use hub_core::session_actions::System;
use hub_core::table::{self, Keys};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

use crate::cache::{off, ReadCache};
use crate::{bad, ApiResult};

/// The week's ranking, kept: `agentctl-session-outcomes worst` takes a second or more, and a new
/// outcome row moves a week's order little, so a minute is fresh enough for Log's Ranked.
static RANKED: ReadCache<Vec<Ranked>, 60> = ReadCache::new("ranked");

/// The kept ranking; `warm::rest` fills it at start. A failed read is not kept.
pub async fn kept() -> Result<Arc<Vec<Ranked>>, String> {
    RANKED
        .get((), async { off(|| outcomes::ranked(&System)).await? })
        .await
}

/// The page of sessions the view keeps and the controls that drew them: `{rows, table}`.
fn shown(all: &[Ranked], k: Keys) -> Value {
    let (mut rows, mut t) = k.view::<Ranked>().summary(all);
    table::page(
        &mut rows,
        &mut t,
        k.page(),
        hub_core::layout::page_rows("log/ranked"),
    );
    json!({ "rows": rows, "table": t })
}

pub async fn ranked(Query(q): Query<HashMap<String, String>>) -> ApiResult<Json<Value>> {
    kept()
        .await
        .map(|r| Json(shown(&r, Keys::of(&q, "k"))))
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

#[derive(Deserialize)]
pub struct CardQuery {
    sid: String,
}

/// The card opened last, kept for its session: a finished session's outcome row does not change,
/// and a row opened twice (or the page's re-read on an event) answers from memory.
static CARD: ReadCache<String, CARD_SECS, String> = ReadCache::new("outcome-card");
// mechanism: bounds a card kept while its outcome row is rewritten, no operator choice
const CARD_SECS: u64 = 300;

/// The card is read on open, never for every row (dashboards rule 10). A failure is not kept.
pub async fn card(Query(q): Query<CardQuery>) -> ApiResult<String> {
    let sid = q.sid.clone();
    let read = async move { off(move || outcomes::card(&System, &sid)).await? };
    CARD.get(q.sid, read)
        .await
        .map(|c| String::clone(&c))
        .map_err(|e| bad(StatusCode::BAD_REQUEST, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, project: &str, friction: i64) -> Ranked {
        Ranked {
            session_id: id.into(),
            project: project.into(),
            friction,
            ..Ranked::default()
        }
    }

    #[test]
    fn the_ranked_view_narrows_the_rows_and_sends_the_table_that_drew_them() {
        let all = [
            row("aa", "dotfiles", 9),
            row("bb", "hub", 5),
            row("cc", "dotfiles", 2),
        ];
        let v = shown(
            &all,
            Keys {
                q: "project:dotfiles",
                ..Keys::default()
            },
        );
        let rows = v["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0]["session_id"], "aa",
            "the reader's worst-first order holds"
        );
        assert_eq!(v["table"]["total"], 3);
        assert_eq!(v["table"]["shown"], 2);
        assert_eq!(v["table"]["q"], "project:dotfiles");
    }
}
