//! `/api/action/{name}`: the one route over `hub_core::action_table`. The table owns each action's
//! params, confirm and command, so this route only names the row, hands it the request's params
//! and answers with what it printed; an unknown name or a refused param is a 400 and writes
//! nothing. A `do` row is a POST (audited, `audit::ROUTES`); a `view` row, a read, is a GET with
//! its params in the query, and each method refuses the other kind. `GET /api/action` lists the
//! rows, so a page draws a row's button and asks the confirm it words (`static/actbar.js`), and
//! `GET /api/sessions/snapshot` is the read beside the fleet's spin-down and up rows.

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use hub_core::action_table::{self, Args, Ctx, Def, Record, SnapshotStatus};
use hub_core::session_actions::{Fail, System};
use serde::Deserialize;

use crate::audit::Actor;
use crate::cache::{off, ReadCache};
use crate::{bad, failed, ApiResult, Shared};

/// The params are the row's own, flat beside `confirm`; the table refuses one it does not declare.
#[derive(Deserialize)]
pub struct Body {
    #[serde(default)]
    confirm: bool,
    #[serde(flatten)]
    params: Args,
}

/// The routes; `main.rs` merges them, and `audit::ROUTES` names the POST.
pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/action", get(rows))
        .route("/api/action/{name}", post(run).get(view))
        .route("/api/sessions/snapshot", get(snapshot))
}

/// Every row's name, words, confirm, record and params: what a button draws.
async fn rows() -> Json<Vec<Def>> {
    Json(action_table::table())
}

/// `session-snapshot status`: whether the fleet is down for a planned reboot, and its words.
async fn snapshot() -> ApiResult<Json<SnapshotStatus>> {
    let read = async { off(|| action_table::snapshot_status(&System)).await? };
    SNAPSHOT
        .get((), read)
        .await
        .map(|s| Json(SnapshotStatus::clone(&s)))
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// The snapshot status, kept: the Sessions header reads it on every refresh, and only a
/// spin-down or up (a `Fleet` row, `written`) changes it.
static SNAPSHOT: ReadCache<SnapshotStatus, SNAPSHOT_SECS> = ReadCache::new("session-snapshot");
// mechanism: a backstop for a spin-down run outside this server; this server's own outdate it
const SNAPSHOT_SECS: u64 = 60;

/// The row named `name` when it is of the kind the method serves, else a 400.
fn row(name: &str, view: bool) -> ApiResult<action_table::Def> {
    let def = action_table::find(name)
        .ok_or_else(|| bad(StatusCode::BAD_REQUEST, format!("no action {name}")))?;
    match (def.is_view(), view) {
        (true, false) => Err(bad(
            StatusCode::BAD_REQUEST,
            format!("{name} is a view: GET it"),
        )),
        (false, true) => Err(bad(
            StatusCode::BAD_REQUEST,
            format!("{name} changes something: POST it"),
        )),
        _ => Ok(def),
    }
}

async fn view(
    UrlPath(name): UrlPath<String>,
    Query(params): Query<Args>,
) -> ApiResult<Json<serde_json::Value>> {
    let def = row(&name, true)?;
    let out = tokio::task::spawn_blocking(move || {
        action_table::run(&def, &params, false, &Ctx::new(&System)).map(|o| (def.name, o))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(failed)?;
    Ok(Json(
        serde_json::json!({ "action": out.0, "output": out.1 }),
    ))
}

async fn run(
    State(s): State<Shared>,
    Extension(Actor(actor)): Extension<Actor>,
    UrlPath(name): UrlPath<String>,
    Json(b): Json<Body>,
) -> ApiResult<Json<serde_json::Value>> {
    if action_table::find(&name).is_none() {
        let f = tokio::task::spawn_blocking(move || {
            action_table::refuse_unknown(
                &name,
                &b.params,
                &Ctx::new(&System).audited(&actor, "web"),
            )
        })
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        return Err(failed(f));
    }
    let def = row(&name, false)?;
    let on = def.on;
    let params = b.params.clone();
    // The action table writes the row's audit line (`Ctx::audited`), the one writer.
    let out = tokio::task::spawn_blocking(move || {
        let ctx = Ctx::new(&System).audited(&actor, "web");
        action_table::run(&def, &b.params, b.confirm, &ctx).map(|o| (def.name, o))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    // An action can change a queue item, and the sidebar joins the Queue cache's items; a reload
    // re-arms a timer the Sessions header reads. A command that failed or ran out of time may
    // have written part of its change, so only a refusal, which ran nothing, keeps them. A hold
    // or mode row's refusal can come from switches that moved under the page (an undo whose mode
    // moved since), so those are read afresh either way.
    if !matches!(&out, Err(f) if f.kind == Fail::Refused) {
        s.queue.clear();
        s.session_table.clear_capacity();
        written(&s, on);
    } else if matches!(on, Record::Hold) {
        crate::settings::live_written();
    }
    let (action, output) = out.map_err(failed)?;
    Ok(Json(answer(action, on, &params, output).await))
}

/// What a `do` row answers, so the page can put the change into what it holds: the row's name,
/// what it printed, the kind of record it wrote (`on`) and its `target` param. A row on one queue
/// item adds the item as agent-queue holds it now (`queue::shown`), a row on one setting the key's
/// row as the registry holds it now (`settings::shown`); a row whose command printed
/// JSON adds that as `record`. A board write adds the tagged raw line as `record.row`, so
/// another write can address it before the board read catches up. Other stdout stays in `output`.
async fn answer(
    action: &'static str,
    on: Record,
    params: &Args,
    output: String,
) -> serde_json::Value {
    let target = params.get("target").cloned();
    let record = if action == "board-write" {
        action_table::board_write(params)
            .ok()
            .map(|write| serde_json::json!({ "row": hub_core::tasks::tagged_row(&write, &output) }))
    } else {
        serde_json::from_str::<serde_json::Value>(output.trim())
            .ok()
            .filter(|v| v.is_object() || v.is_array())
    };
    let item = match (&on, &target) {
        (Record::Item, Some(slug)) => crate::queue::shown(slug.clone()).await,
        (Record::Setting, Some(key)) => crate::settings::shown(key).await,
        _ => None,
    };
    serde_json::json!({
        "action": action,
        "output": output,
        "on": on,
        "target": target,
        "record": record,
        "item": item,
    })
}

/// The kept reads a row of this kind writes to and no file event refreshes (`crate::watcher`
/// covers the queue store, the settings overrides and stages.json). A project's cards are dropped
/// by `wrote`, and so is Home.
fn written(s: &Shared, on: Record) {
    match on {
        Record::Board => {
            crate::board::clear();
            crate::projects::GATHERED.clear();
            crate::projects::written();
        }
        // agent-hold writes its own dir; Settings' live switches and Alerts' hold rows show it.
        Record::Hold => {
            crate::settings::live_written();
            s.alerts.written();
        }
        // A recheck, resolve or pass writes the watches' state, which Alerts shows.
        Record::Watch | Record::Sentinel => s.alerts.written(),
        // A budget raise or a run writes agentctl's state, which Costs and Settings show.
        Record::Runner | Record::Runners => crate::settings::written(),
        // A registry key set or ended: the Settings page and Costs' allowance line.
        Record::Setting => crate::settings::written(),
        // An app flag's flip: the flags read, so the flag shows pending at once.
        Record::Flag => crate::settings::APPS.clear(),
        // A sprint lock, stage, target or version, or a project switch: the Settings page shows
        // the project's stage and switches, and the project cards read intake.
        Record::Project => {
            crate::projects::GATHERED.clear();
            crate::settings::written();
        }
        // A spin-down or back up: the Sessions header's snapshot status.
        Record::Fleet => SNAPSHOT.clear(),
        // A Resend: the pages ntfy took leave the spool.
        Record::Pager => s.alerts.pending_written(),
        Record::Proposal => crate::proposals::OPEN.outdate(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_is_the_confirm_and_the_rows_own_params() {
        let b: Body =
            serde_json::from_str(r#"{"confirm":true,"target":"lab/x:1","account":"bnb"}"#).unwrap();
        assert!(b.confirm);
        assert_eq!(b.params.len(), 2);
        let b: Body = serde_json::from_str(r#"{"target":"lab/x:1"}"#).unwrap();
        assert!(!b.confirm, "no confirm is not a confirm");
        assert!(serde_json::from_str::<Body>(r#"{"confirm":"yes"}"#).is_err());
    }

    #[test]
    fn a_row_is_described_in_the_words_the_page_keys_on() {
        let d = serde_json::to_value(action_table::find("focus-move").unwrap()).unwrap();
        assert_eq!(d["on"], "focus");
        assert_eq!(d["confirm"], "once");
        let kinds: Vec<_> = d["params"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["name"].as_str().unwrap(), p["kind"].as_str().unwrap()))
            .collect();
        assert_eq!(
            kinds,
            [
                ("target", "line"),
                ("to", "word"),
                ("tag", "word"),
                ("untag", "flag")
            ]
        );
        assert_eq!(
            serde_json::to_value(action_table::find("inbox-capture").unwrap()).unwrap()["on"],
            "daily"
        );
    }

    #[tokio::test]
    async fn a_board_tag_answers_the_new_raw_address_for_the_next_write() {
        let params = Args::from([
            ("verb".into(), "priority".into()),
            ("profile".into(), "home".into()),
            ("project".into(), "demo".into()),
            ("owner".into(), "agent".into()),
            ("raw".into(), "  - [ ] tidy #normal".into()),
            ("priority".into(), "high".into()),
        ]);
        let output = "tagged - [ ] tidy #high\n";
        let got = answer("board-write", Record::Board, &params, output.into()).await;
        assert_eq!(got["output"], output);
        assert_eq!(got["record"]["row"], "  - [ ] tidy #high");
        let got = answer("board-write", Record::Board, &params, "no row".into()).await;
        assert!(got["record"]["row"].is_null(), "no fabricated raw address");
    }

    #[test]
    fn an_unknown_name_is_no_row() {
        assert!(action_table::find("rm-rf").is_none());
        assert!(row("rm-rf", false).is_err());
    }

    #[test]
    fn a_view_is_read_with_get_and_a_do_row_posted() {
        assert!(row("intake", true).is_ok());
        assert!(row("intake", false).is_err());
        assert!(row("park", false).is_ok());
        assert!(row("park", true).is_err());
    }
}
