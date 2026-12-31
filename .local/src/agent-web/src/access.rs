//! Who may do what: the sign-in cookie, the viewer's read-only gate, and the audit of each write.

use super::*;

pub(super) fn cookie_header(headers: &HeaderMap) -> Option<&str> {
    headers.get(header::COOKIE).and_then(|v| v.to_str().ok())
}

pub(super) fn signed_in(s: &AppState, headers: &HeaderMap) -> Option<String> {
    session(s, headers).map(|(user, _)| user)
}

/// The signed-in user and role of the request's session cookie. The role is read from the lists
/// now, so a login moved to `AGENT_WEB_VIEWERS` is read-only at once and one taken off both lists
/// is signed out, its open sessions included.
pub(super) fn session(s: &AppState, headers: &HeaderMap) -> Option<(String, auth::Role)> {
    let user = auth::cookie(cookie_header(headers), auth::SESSION_COOKIE)
        .and_then(|id| s.sessions.user(id))?;
    let role = s.oauth.role(&user)?;
    Some((user, role))
}

pub(super) async fn require_auth(
    State(s): State<Shared>,
    headers: HeaderMap,
    req: Request,
    next: Next,
) -> Response {
    match signed_in(&s, &headers) {
        Some(_) => next.run(req).await,
        None => (StatusCode::UNAUTHORIZED, "unauthorized").into_response(),
    }
}

/// A viewer session (`AGENT_WEB_VIEWERS`) reads, signs out and signs in again, nothing else:
/// any other request on any route is a 403, `/api/send` included. Over every route, so a route
/// added later is covered. What a viewer may read: README `AGENT_WEB_VIEWERS`.
pub(super) fn reads_only(app: Router<Shared>, state: &Shared) -> Router<Shared> {
    app.layer(middleware::from_fn_with_state(state.clone(), viewer_reads))
}

pub(super) async fn viewer_reads(State(s): State<Shared>, req: Request, next: Next) -> Response {
    let viewer = session(&s, req.headers()).is_some_and(|(_, role)| role == auth::Role::Viewer);
    let read = [Method::GET, Method::HEAD].contains(req.method())
        || ["/logout", "/login/key"].contains(&req.uri().path());
    if viewer && !read {
        return (StatusCode::FORBIDDEN, "this sign-in is read-only").into_response();
    }
    next.run(req).await
}

/// The write guards every route sits behind: `same_origin`, and a body limit pinned to the
/// audit buffer's (axum's own default is the same 2 MiB; this keeps the two one constant). The
/// one place they are mounted, so the tests that drive this prove what `router` serves.
pub(super) fn guard_writes<S: Clone + Send + Sync + 'static>(
    app: Router<S>,
    base: &str,
) -> Router<S> {
    app.layer(middleware::from_fn_with_state(
        Arc::<str>::from(base),
        hosts::same_origin,
    ))
    .layer(DefaultBodyLimit::max(audit::BODY_MAX))
}

/// A request that writes: every method but a read (a PUT saves the Daily note or the outbox, a
/// DELETE drops a row), except typing into a pane.
pub(super) fn is_write(method: &Method, path: &str) -> bool {
    ![Method::GET, Method::HEAD, Method::OPTIONS].contains(method) && path != "/api/send"
}

/// After a write through this server (an answer, a park, a board or session action), the first
/// paint's own caches are outdated before its file event lands: the page's next read answers at
/// once and refreshes behind (`cache::ReadCache::clear`). A module with its own cache clears it in its handler
/// (`queue`, `epics`). Typing into a pane (`/api/send`) writes no ledger they read. An answer
/// made from a kept read such a write outdated carries `x-before-write: 1` (`cache::stamped`),
/// so the page keeps the write it settled on top of it (static/query.js `queryPinned`). The deploy
/// check's requests are answered from the kept reads alone (`cache::asks_kept_only`).
pub(super) async fn wrote(State(s): State<Shared>, req: Request, next: Next) -> Response {
    let write = is_write(req.method(), req.uri().path());
    let kept = cache::asks_kept_only(req.headers());
    let (mut res, before) = cache::stamped(cache::kept_only_if(kept, next.run(req))).await;
    if before {
        res.headers_mut().insert(
            header::HeaderName::from_static(cache::BEFORE_WRITE),
            header::HeaderValue::from_static("1"),
        );
    }
    if write && res.status().is_success() {
        s.live.clear();
        s.home.clear();
        s.watch.clear();
        s.inbox.clear();
        s.dropped.clear();
        s.steps.clear();
        projects::GATHERED.clear();
        projects::written();
        board::clear();
        sprints::clear();
        task_page::PAGE.clear();
    }
    res
}
