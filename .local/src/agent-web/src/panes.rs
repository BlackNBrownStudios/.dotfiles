//! The live agents and their panes: the agent list, a transcript's pages, the live screen, typing
//! into a pane and acting on its session.

use super::*;

// mechanism: the transcript page a request with no size gets, no operator choice
const PAGE_DEFAULT: usize = 150;
const PAGE_MAX: usize = 1000; // limit(size): one transcript page the browser draws; no work waits on it
                              // mechanism: the scrollback tmux captures for the live screen, no operator choice
const SCREEN_LINES: i32 = -200;
/// Keys the quick-key row may send. Enough to answer a permission prompt, move a
/// menu, or interrupt; deliberately no C-c / C-d, which end the session.
pub(super) const KEYS: &[&str] = &[
    "Enter", "Escape", "Up", "Down", "Left", "Right", "Tab", "BTab", "Space", "1", "2", "3", "4",
    "5", "6", "7", "8", "9",
];
/// The most text one send types into a pane; a paste past this is refused, not cut.
pub(super) const MAX_SEND: usize = 64 * 1024; // limit(size): a paste typed into a pane; no work waits on it

pub(super) async fn collect() -> Vec<agent::Agent> {
    tokio::task::spawn_blocking(agent::collect)
        .await
        .unwrap_or_default()
}

/// A failed call to a pane or a host, as the error the page shows.
pub(super) fn pane_err(host: Option<&str>, e: remote::Failed) -> (StatusCode, String) {
    match (e, host) {
        // ssh names an address, not the host.
        (remote::Failed::Unreachable(why), Some(h)) if !why.contains(h) => {
            bad(StatusCode::BAD_GATEWAY, format!("{h}: {why}"))
        }
        (remote::Failed::Unreachable(why), _) => bad(StatusCode::BAD_GATEWAY, why),
        (remote::Failed::Exit(c, why), Some(h)) => {
            bad(StatusCode::BAD_GATEWAY, format!("on {h}, exit {c}: {why}"))
        }
        (remote::Failed::Exit(_, why), None) => bad(StatusCode::BAD_GATEWAY, why),
    }
}

/// The live agent behind a target, here or on the fleet worker a `<host>@...` target names. Only
/// targets that are agents right now are accepted, so the API cannot be pointed at an arbitrary
/// tmux pane. A worker's is read from the snapshot the minute record publishes, never over ssh.
pub(super) async fn find(target: &str) -> ApiResult<remote::Live> {
    let gone = || bad(StatusCode::NOT_FOUND, format!("no live agent at {target}"));
    if let Some((host, _)) = session_table::split_worker(target) {
        return remote::find(&boards::worker_panel(), target)
            .await
            .map_err(|e| pane_err(Some(host), e))?
            .ok_or_else(gone);
    }
    collect()
        .await
        .into_iter()
        .find(|a| a.target == target)
        .map(|a| remote::Live {
            host: None,
            pane: a.pane,
        })
        .ok_or_else(gone)
}

/// A live or parked session behind a target, for reading its transcript.
pub(super) async fn find_any(target: &str) -> ApiResult<agent::Agent> {
    let t = target.to_string();
    tokio::task::spawn_blocking(move || agent::collect_all().into_iter().find(|a| a.target == t))
        .await
        .ok()
        .flatten()
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, format!("no session at {target}")))
}

/// The sidebar every page draws first, from memory: a session event outdates the read of the
/// sessions, and it is refreshed behind the answer. The queue items in each pane are joined on
/// each request from the queue's own kept read, so a queue change shows without a new read.
pub(super) async fn agents(State(s): State<Shared>) -> Response {
    let (live, items) = tokio::join!(s.live.get((), Live::read), s.queue.active());
    // The build clones and serializes every session, so it runs off the async workers.
    let body = match live {
        Ok(l) => cache::off(move || agents_body(&l, &items)).await,
        Err(e) => Err(e),
    }
    .unwrap_or_else(|_| Bytes::from_static(b"[]"));
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

/// `/api/agents`' body: the sessions with their queue items, then the workers' rows.
pub(super) fn agents_body(live: &Live, items: &[hub_core::queue::Item]) -> Bytes {
    serde_json::to_vec(&live.sidebar(items)).map_or_else(|_| Bytes::from_static(b"[]"), Bytes::from)
}

#[derive(Deserialize)]
pub(super) struct PageQuery {
    pub(super) t: String,
    pub(super) before: Option<u64>,
    pub(super) after: Option<u64>,
    pub(super) limit: Option<usize>,
}

pub(super) async fn transcript_page(
    State(s): State<Shared>,
    Query(q): Query<PageQuery>,
) -> ApiResult<Response> {
    let want = transcript::Want {
        before: q.before,
        after: q.after,
        limit: q.limit.unwrap_or(PAGE_DEFAULT).clamp(1, PAGE_MAX),
    };
    let Ok(agent) = find_any(&q.t).await else {
        return ended_page(&s, &q.t, want).await;
    };
    let path = agent
        .jsonl
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, "agent has no transcript yet"))?;
    let page =
        tokio::task::spawn_blocking(move || transcript::page(&path, transcript::parse_line, want))
            .await
            .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
            .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(page).into_response())
}

/// What this machine keeps of session `id`; the error is a log here that cannot be read.
pub(super) async fn kept_here(id: &str, want: transcript::Want) -> ApiResult<Option<Response>> {
    let id = id.to_string();
    let page = tokio::task::spawn_blocking(move || conversation::of(&id, want))
        .await
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(page.map(|p| Json(p).into_response()))
}

/// A session on no pane: what its harness kept of it, here or on the machine that ran it. A 404 when
/// none kept anything, naming each machine that could not say; a log here that cannot be read is a 500.
pub(super) async fn ended_page(s: &Shared, t: &str, want: transcript::Want) -> ApiResult<Response> {
    let mut here = kept_here(t, want).await;
    if let Ok(Some(page)) = here {
        return Ok(page);
    }
    // Named by its item, it is under another id. The table is read only now: a session kept here
    // under its own id does not wait for it.
    let named = s.session_table.session_id(s, t).await;
    let id = named
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))?
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, format!("{t} records no session")))?;
    if id != t {
        here = kept_here(&id, want).await;
        if let Ok(Some(page)) = here {
            return Ok(page);
        }
    }
    let (page, unread) = remote::ended_page(&id, want).await;
    if let Some(body) = page {
        return Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response());
    }
    here?;
    let mut why = format!("no machine keeps a conversation of {id}");
    if !unread.is_empty() {
        why += &format!("; not read: {}", unread.join("; "));
    }
    Err(bad(StatusCode::NOT_FOUND, why))
}

#[derive(Deserialize)]
pub(super) struct TargetQuery {
    pub(super) t: String,
}

pub(super) async fn screen(Query(q): Query<TargetQuery>) -> ApiResult<String> {
    let live = find(&q.t).await?;
    live.capture(SCREEN_LINES)
        .await
        .map_err(|e| pane_err(live.host.as_deref(), e))
}

/// The account names a move can pick (`hub_core::session_actions::options`); the session rows
/// themselves are the action table's, run through `POST /api/action/{name}`.
pub(super) async fn session_options() -> Json<actions::Options> {
    Json(actions::options())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SendBody {
    /// The session to type into. Defaulted so a body with none reaches `send`, which says what is
    /// missing, in place of serde's "missing field" 422.
    #[serde(default)]
    pub(super) t: String,
    #[serde(default)]
    pub(super) text: String,
    /// Press Enter after the text. Defaults to true; ignored when `text` is empty.
    pub(super) submit: Option<bool>,
    pub(super) key: Option<String>,
}

pub(super) async fn send(Json(b): Json<SendBody>) -> ApiResult<StatusCode> {
    if b.t.trim().is_empty() {
        return Err(bad(
            StatusCode::BAD_REQUEST,
            "send needs t, the session to type into",
        ));
    }
    if let Some(k) = b.key.as_deref() {
        if !KEYS.contains(&k) {
            return Err(bad(
                StatusCode::BAD_REQUEST,
                format!("key not allowed: {k}"),
            ));
        }
    }
    if b.text.is_empty() && b.key.is_none() {
        return Err(bad(StatusCode::BAD_REQUEST, "nothing to send"));
    }
    let text = cli::plain_text(&b.text)
        .filter(|t| t.len() <= MAX_SEND)
        .ok_or_else(|| bad(StatusCode::BAD_REQUEST, "text is plain lines, under 64 KB"))?;
    let not_taken = || {
        bad(
            StatusCode::CONFLICT,
            "the session did not take the Enter; the text is in its input box",
        )
    };
    let live = find(&b.t).await?;
    // agent-panel send owns typing into a pane: the bracketed paste, waiting for it to be drawn
    // before Enter, and the check that the Enter was taken. tmux sends the key.
    let taken = live
        .send(&text, b.submit.unwrap_or(true), b.key.as_deref())
        .await
        .map_err(|e| pane_err(live.host.as_deref(), e))?;
    if taken {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(not_taken())
    }
}
