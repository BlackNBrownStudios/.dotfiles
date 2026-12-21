//! Read-only ask routes: the Full log and preview images.

use axum::extract::Path as UrlPath;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use hub_core::boards;
pub(crate) use hub_core::boards::ask_id_ok;

use crate::{bad, cache, ApiResult};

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
