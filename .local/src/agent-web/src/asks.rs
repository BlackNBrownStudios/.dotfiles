//! The ask routes: answer, park and unpark, an ask's Full log and its preview images. Answer and
//! park write the store in process through hub-core's `boards` wrappers (fleet's ask module).

use axum::extract::Path as UrlPath;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use hub_core::boards;
use hub_core::session_actions as actions;
use serde::Deserialize;

use crate::{bad, cache, cli, ApiResult, MAX_ANSWER};

/// One ask write, run in this process off the async threads (`boards::ask_answer`, `ask_park`): a
/// verb that did not take is the tool behind this server's failure (502), in the words it said,
/// and one still running at `RUN_MAX` (a `set:` option's settings command that hangs) is a timeout
/// (504), left to finish as `System` leaves a command, since a write stopped halfway is half a
/// change.
async fn ask_write(
    write: impl FnOnce() -> Result<String, String> + Send + 'static,
) -> ApiResult<StatusCode> {
    let Ok(done) = tokio::time::timeout(actions::RUN_MAX, cache::off(write)).await else {
        return Err(bad(
            StatusCode::GATEWAY_TIMEOUT,
            format!(
                "agent-ask: no answer in {} s; it was left running, so read again for its result",
                actions::RUN_MAX.as_secs()
            ),
        ));
    };
    done.map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .map(|_| StatusCode::NO_CONTENT)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ParkBody {
    pub(crate) id: String,
    /// true puts a parked ask back on the boards now.
    #[serde(default)]
    pub(crate) unpark: bool,
}

/// Park an ask until the revisit date agent-ask gives it from its item's priority, or unpark it.
pub(crate) async fn park(Json(b): Json<ParkBody>) -> ApiResult<StatusCode> {
    if !ask_id_ok(&b.id) {
        return Err(bad(StatusCode::BAD_REQUEST, "bad ask id"));
    }
    ask_write(move || boards::ask_park(&b.id, b.unpark)).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AnswerBody {
    pub(crate) id: String,
    pub(crate) answer: String,
}

/// An ask id as agent-ask makes them (mktemp's letters and digits), so nothing else names a file in
/// the store.
pub(crate) fn ask_id_ok(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// One ask's Full log (`boards::ask_trace`): its timeline and the judge's call line as worded
/// rows, and the Langfuse link. Read only when the card's Full log fold is opened.
pub(crate) async fn ask_trace(UrlPath(id): UrlPath<String>) -> ApiResult<Json<boards::AskTrace>> {
    if !ask_id_ok(&id) {
        return Err(bad(StatusCode::BAD_REQUEST, "bad ask id"));
    }
    cache::off(move || boards::ask_trace(&id))
        .await
        .and_then(|r| r)
        .map(Json)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, e))
}

/// An ask's `n`th preview image, only one under the outbound ledger (hub-core `outbound::preview`).
pub(crate) async fn ask_preview(UrlPath((id, n)): UrlPath<(String, usize)>) -> ApiResult<Response> {
    if !ask_id_ok(&id) {
        return Err(bad(StatusCode::BAD_REQUEST, "bad ask id"));
    }
    let (mime, bytes) = tokio::task::spawn_blocking(move || {
        let ledger = hub_core::boards::outbound_dir();
        let (path, mime) = hub_core::outbound::preview(&boards::asks_dir(), &ledger, &id, n)?;
        std::fs::read(&path)
            .map(|b| (mime, b))
            .map_err(|e| format!("{}: {e}", path.display()))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| bad(StatusCode::NOT_FOUND, e))?;
    // A preview is the ledger's copy and never changes, so the browser keeps it across re-renders.
    let keep = "private, max-age=86400, immutable";
    Ok((
        [(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, keep)],
        bytes,
    )
        .into_response())
}

pub(crate) async fn answer(Json(b): Json<AnswerBody>) -> ApiResult<StatusCode> {
    if !ask_id_ok(&b.id) {
        return Err(bad(StatusCode::BAD_REQUEST, "bad ask id"));
    }
    let answer = cli::plain_text(b.answer.trim(), MAX_ANSWER).ok_or_else(|| {
        bad(
            StatusCode::BAD_REQUEST,
            "an answer is plain text, under 8 KB",
        )
    })?;
    if answer.is_empty() {
        return Err(bad(StatusCode::BAD_REQUEST, "empty answer"));
    }
    ask_write(move || boards::ask_answer(&b.id, &answer)).await
}
