//! Sign-in: the page, the Forgejo OAuth flow, the local key, sign-out, and the `?next=` page
//! each one returns to.
//!
//! Under a site list only the front site signs in. Another host sets a nonce cookie
//! (`auth::HANDOFF_COOKIE`) and sends a signed-out visit to the front's
//! `/handoff?to=<site>&n=<nonce>&next=<path>`; the front, once signed in, mints a one-time code
//! bound to that site and nonce (`auth::Handoffs`) and sends the browser back to
//! `<host>/oauth/handoff`, which redeems it with the nonce cookie and sets that host's own cookie. A
//! browser that keeps no cookie for the host gets an error page there, not a redirect loop. So one sign-in covers every host, the Forgejo app lists one
//! callback, and the cookies stay host-only.

use axum::extract::{Form, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Router};
use serde::Deserialize;

use crate::assets::{self, LOGIN};
use crate::hosts::Here;
use crate::{auth, cookie_header, signed_in, AppState, Shared};

/// The sign-in routes: the page, both ways in, the front's handoff and its redemption, sign-out.
pub(crate) fn routes() -> Router<Shared> {
    Router::new()
        .route("/", get(index))
        .route("/login", get(login))
        .route("/login/key", post(login_key))
        .route("/oauth/callback", get(callback))
        .route("/handoff", get(handoff))
        .route("/oauth/handoff", get(redeem))
        .route("/logout", post(logout))
}

/// `?next=<path>`: the page a sign-in returns to (`auth::next_path` checks it).
#[derive(Deserialize)]
struct NextQuery {
    next: Option<String>,
}

/// The request's `?next=`, None for none or a query that does not parse: a stray query never
/// turns the app or the sign-in page into a 400.
fn next_of(uri: &axum::http::Uri) -> Option<String> {
    Query::<NextQuery>::try_from_uri(uri).ok()?.0.next
}

/// The app for a signed-in browser, the sign-in page otherwise. A page behind sign-in sends a
/// signed-out visit here with `?next=` its own path, so the sign-in returns to it.
pub(crate) async fn index(
    State(s): State<Shared>,
    Extension(here): Extension<Here>,
    headers: HeaderMap,
    uri: axum::http::Uri,
) -> Response {
    let next = next_of(&uri);
    let next = auth::next_path(next.as_deref());
    match signed_in(&s, &headers) {
        // Signed in on another tab since this link was made: go where it was headed.
        Some(_) if next != "/" => see_other(next, &[]),
        Some(_) => Html(app_page(&s, &here)).into_response(),
        None => match front_of(&s, &here) {
            Some(front) => via_front(&s, &front, &here, next),
            None => Html(login_page(&s, &here, "", next)).into_response(),
        },
    }
}

/// The front site's origin when the request is on another site of the list, which signs in
/// through it. None on the front itself and with no list: that host runs the Forgejo flow.
fn front_of(s: &AppState, here: &Here) -> Option<String> {
    let list = s.sites.current()?;
    let site = here.site.as_deref()?;
    let front = list.front();
    (front.id != site).then(|| list.origin(front))
}

/// To the front's `/handoff`, which signs in there and hands the session back to this host: a
/// fresh nonce in this host's cookie and in the URL, so the code comes back to this browser only.
fn via_front(s: &AppState, front: &str, here: &Here, next: &str) -> Response {
    let Ok(nonce) = auth::random_hex(16) else {
        return denied(
            s,
            here,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not start sign-in.",
            next,
        );
    };
    let to = here.site.as_deref().unwrap_or_default();
    see_other(
        &handoff_path(front, to, &nonce, next),
        &[auth::handoff_cookie(&nonce)],
    )
}

/// `<front>/handoff?to=&n=&next=`, the `next` dropped to `/` when the whole would pass
/// `auth::NEXT_MAX`: the front's sign-in page carries this path as its own `next`.
fn handoff_path(front: &str, to: &str, nonce: &str, next: &str) -> String {
    let path = |next: &str| {
        format!(
            "/handoff?to={}&n={nonce}&next={}",
            auth::pct_encode(to),
            auth::pct_encode(next)
        )
    };
    let full = path(next);
    let path = if full.len() > auth::NEXT_MAX {
        path("/")
    } else {
        full
    };
    format!("{front}{path}")
}

/// `/handoff?to=<site>&n=<nonce>&next=<path>` and `/oauth/handoff?code=<code>&next=<path>`. A
/// query that does not read is all None, never a rejection, so every refusal is the handler's.
#[derive(Deserialize, Default)]
pub(crate) struct HandoffQuery {
    to: Option<String>,
    n: Option<String>,
    code: Option<String>,
    next: Option<String>,
}

impl HandoffQuery {
    /// The checked page to land on (`auth::next_path`).
    fn next(&self) -> &str {
        auth::next_path(self.next.as_deref())
    }
}

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for HandoffQuery {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut axum::http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(Query::<Self>::try_from_uri(&parts.uri)
            .map(|q| q.0)
            .unwrap_or_default())
    }
}

/// On the front site only: hand this browser's sign-in to the site `to`. Signed in, the browser
/// goes to that site's `/oauth/handoff` with a one-time code; signed out, it gets the front's
/// sign-in page, which comes back here. The target's origin is built from the list entry, never
/// from the request, and a `to` that is not another site of the list, or a request with no nonce
/// from it, is a 404.
pub(crate) async fn handoff(
    State(s): State<Shared>,
    Extension(here): Extension<Here>,
    headers: HeaderMap,
    q: HandoffQuery,
) -> Response {
    let next = q.next();
    let list = s.sites.current();
    let target = list.as_deref().and_then(|l| {
        let front = l.front();
        let to = l.site(q.to.as_deref()?)?;
        (here.site.as_deref() == Some(front.id.as_str()) && to.id != front.id)
            .then(|| (to.id.clone(), l.origin(to), l.origin(front)))
    });
    let nonce =
        q.n.as_deref()
            .filter(|n| n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit()));
    let (Some((to, origin, front)), Some(nonce)) = (target, nonce) else {
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let id = auth::cookie(cookie_header(&headers), auth::SESSION_COOKIE);
    let user = id.and_then(|id| s.sessions.user(id).map(|u| (id, u)));
    let Some((id, user)) = user else {
        let back = handoff_path(&front, &to, nonce, next);
        let back = back.strip_prefix(&front).unwrap_or("/");
        return Html(login_page(&s, &here, "", back)).into_response();
    };
    match s.handoffs.mint(&to, nonce, &user, id) {
        Ok(code) => see_other(
            &format!(
                "{origin}/oauth/handoff?code={code}&next={}",
                auth::pct_encode(next)
            ),
            &[],
        ),
        Err(e) => {
            eprintln!("agent-web: could not mint a handoff: {e:#}");
            denied(
                &s,
                &here,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not start sign-in.",
                "/",
            )
        }
    }
}

/// The words for a handoff this host refused: no nonce cookie means the browser kept none.
const NO_COOKIE: &str =
    "This browser did not keep this site's sign-in cookie. Allow cookies for it and try again.";
const SPENT: &str = "That sign-in link was used or has expired. Try again.";

/// On a site other than the front: redeem the front's one-time code, with this browser's nonce
/// cookie, for this host's own session.
pub(crate) async fn redeem(
    State(s): State<Shared>,
    Extension(here): Extension<Here>,
    headers: HeaderMap,
    q: HandoffQuery,
) -> Response {
    let site = here.site.as_deref().unwrap_or_default();
    let next = q.next();
    let nonce = auth::cookie(cookie_header(&headers), auth::HANDOFF_COOKIE);
    let redeemed = q
        .code
        .as_deref()
        .and_then(|c| s.handoffs.redeem(c, site, nonce.unwrap_or_default()));
    let Some((user, from)) = redeemed else {
        eprintln!("agent-web: handoff refused on site {site:?}: code missing, spent, expired, for another site or browser");
        record_signin("handoff", "signin.refused", Some("handoff"));
        let why = if nonce.is_none() { NO_COOKIE } else { SPENT };
        return denied(&s, &here, StatusCode::BAD_REQUEST, why, next);
    };
    match s.sessions.create_from(&user, Some(&from)) {
        Ok(id) => {
            record_signin(&user, "signin.started", Some("handoff"));
            signed_in_to(&id, next)
        }
        Err(e) => {
            eprintln!("agent-web: could not store session: {e:#}");
            denied(
                &s,
                &here,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not start a session.",
                next,
            )
        }
    }
}

/// The app for the host: its own site's tabs under a site list, every tab without one.
fn app_page(s: &AppState, here: &Here) -> String {
    match (s.sites.current(), here.site.as_deref()) {
        (Some(list), Some(id)) => assets::index_for(&list, id, s.sites.failed().as_deref()),
        _ => assets::index().to_string(),
    }
}

fn denied(s: &AppState, here: &Here, code: StatusCode, msg: &str, next: &str) -> Response {
    let err = format!(r#"<div class="err">{msg}</div>"#);
    (code, Html(login_page(s, here, &err, next))).into_response()
}

/// The sign-in page for the host's site: the Forgejo button always, the key form while
/// `login.key` holds a key.
fn login_page(s: &AppState, here: &Here, error: &str, next: &str) -> String {
    let list = s.sites.current();
    let site = list
        .as_deref()
        .zip(here.site.as_deref())
        .and_then(|(l, id)| l.site(id));
    let site = assets::site_name(site);
    login_html(&site, error, auth::login_key().is_some(), next)
}

/// The page under `site`'s name (HTML text). Both ways in carry `next`, already checked: the
/// Forgejo link as `/login?next=`, the key form as a hidden field. `next_path` lets no quote or
/// angle bracket through, so `&` is all to escape.
fn login_html(site: &str, error: &str, with_key: bool, next: &str) -> String {
    let next = auth::next_path(Some(next));
    let link = match next {
        "/" => "/login".to_string(),
        n => format!("/login?next={}", auth::pct_encode(n)),
    };
    let form = if with_key {
        KEY_FORM.replace("{{next}}", &next.replace('&', "&amp;"))
    } else {
        String::new()
    };
    assets::card_page(LOGIN)
        .replace("{{site}}", site)
        .replace("{{login}}", &link)
        .replace("{{key_form}}", &form)
        .replace("{{error}}", error)
}

/// One sign-in line in the audit log, written off the request's thread. `method` is `key` for the
/// local key and None for Forgejo.
fn record_signin(actor: &str, action: &str, method: Option<&str>) {
    let mut e = hub_core::audit::Entry::new(actor, action, "agent-web", "web");
    if let Some(m) = method {
        e = e.to(serde_json::json!({ "method": m }));
    }
    tokio::task::spawn_blocking(move || hub_core::audit::record(&e));
}

const KEY_FORM: &str = r#"<form method="post" action="/login/key"><input type="hidden" name="next" value="{{next}}"><input type="password" name="key" autocomplete="current-password" placeholder="Sign-in key" required><button class="btn" type="submit">Sign in with key</button></form>"#;

/// Start the OAuth flow: remember a random state, and the checked `?next=`, in short-lived
/// cookies and hand the browser to Forgejo. Under a site list only the front runs it; another
/// host goes through `via_front`. Forgejo shows its own sign-in form if there is no
/// session there.
pub(crate) async fn login(
    State(s): State<Shared>,
    Extension(here): Extension<Here>,
    uri: axum::http::Uri,
) -> Response {
    let next = next_of(&uri);
    let next = auth::next_path(next.as_deref());
    if let Some(front) = front_of(&s, &here) {
        return via_front(&s, &front, &here, next);
    }
    let Ok(state) = auth::random_hex(16) else {
        return denied(
            &s,
            &here,
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not start sign-in.",
            next,
        );
    };
    see_other(
        &s.oauth.authorize_url(&here.origin, &state),
        &[auth::state_cookie(&state), auth::next_cookie(next)],
    )
}

/// A 303 to `to` that sets each cookie, one `Set-Cookie` header apiece.
fn see_other(to: &str, cookies: &[String]) -> Response {
    let mut resp = Response::builder()
        .status(StatusCode::SEE_OTHER)
        .header(header::LOCATION, to)
        .body(axum::body::Body::empty())
        .expect("the target is a configured URL, a checked path or percent-encoded parts");
    for c in cookies {
        let c = c
            .parse()
            .expect("a cookie holds a token we made or a checked path");
        resp.headers_mut().append(header::SET_COOKIE, c);
    }
    resp
}

/// A new session's way out of sign-in: its cookie set, the flow's cookies cleared, and the
/// browser back on `next`, checked again here since a cookie or a form field is the browser's.
fn signed_in_to(id: &str, next: &str) -> Response {
    see_other(
        auth::next_path(Some(next)),
        &[
            auth::session_cookie(id),
            auth::clear_cookie(auth::STATE_COOKIE),
            auth::clear_cookie(auth::NEXT_COOKIE),
            auth::clear_cookie(auth::HANDOFF_COOKIE),
        ],
    )
}

#[derive(Deserialize)]
pub(crate) struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

pub(crate) async fn callback(
    State(s): State<Shared>,
    Extension(here): Extension<Here>,
    headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> Response {
    let expected = auth::cookie(cookie_header(&headers), auth::STATE_COOKIE);
    let next = auth::next_path(auth::cookie(cookie_header(&headers), auth::NEXT_COOKIE));
    let state_ok =
        matches!((q.state.as_deref(), expected), (Some(a), Some(b)) if auth::matches(a, b));
    if q.error.is_some() || !state_ok {
        return denied(
            &s,
            &here,
            StatusCode::BAD_REQUEST,
            "Sign-in was cancelled or expired. Try again.",
            next,
        );
    }
    let Some(code) = q.code.as_deref() else {
        return denied(
            &s,
            &here,
            StatusCode::BAD_REQUEST,
            "Forgejo sent no code. Try again.",
            next,
        );
    };
    let login = match s.oauth.login_for_code(&here.origin, code).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("agent-web: sign-in failed: {e:#}");
            return denied(
                &s,
                &here,
                StatusCode::BAD_GATEWAY,
                "Could not reach Forgejo to finish sign-in.",
                next,
            );
        }
    };
    if s.oauth.role(&login).is_none() {
        eprintln!("agent-web: rejected Forgejo user {login}");
        record_signin(&login, "signin.refused", None);
        return denied(
            &s,
            &here,
            StatusCode::FORBIDDEN,
            "That Forgejo account is not allowed here.",
            next,
        );
    }
    start_session(&s, &here, &login, None, next)
}

/// Both ways in end here: a session for `user`, recorded with its `method`, and the browser back
/// on `next`; or the sign-in page saying no session could start.
fn start_session(
    s: &AppState,
    here: &Here,
    user: &str,
    method: Option<&str>,
    next: &str,
) -> Response {
    match s.sessions.create(user) {
        Ok(id) => {
            record_signin(user, "signin.started", method);
            signed_in_to(&id, next)
        }
        Err(e) => {
            eprintln!("agent-web: could not store session: {e:#}");
            denied(
                s,
                here,
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not start a session.",
                next,
            )
        }
    }
}

#[derive(Deserialize)]
pub(crate) struct KeyForm {
    key: String,
    /// The page to return to, from the form's hidden field; absent from an older page.
    #[serde(default)]
    next: Option<String>,
}

/// Sign in with the local key, for when Forgejo is down. Same session as the OAuth callback
/// makes, for the first allowed user, so that name is whoever holds the key.
pub(crate) async fn login_key(
    State(s): State<Shared>,
    Extension(here): Extension<Here>,
    Form(f): Form<KeyForm>,
) -> Response {
    let next = auth::next_path(f.next.as_deref());
    let (Some(key), Some(user)) = (auth::login_key(), s.oauth.key_user()) else {
        return denied(
            &s,
            &here,
            StatusCode::NOT_FOUND,
            "Key sign-in is not set up.",
            next,
        );
    };
    if !auth::matches(f.key.trim(), &key) {
        record_signin("login-key", "signin.refused", Some("key"));
        return denied(
            &s,
            &here,
            StatusCode::FORBIDDEN,
            "That key is not right.",
            next,
        );
    }
    start_session(&s, &here, user, Some("key"), next)
}

pub(crate) async fn logout(
    State(s): State<Shared>,
    Extension(here): Extension<Here>,
    headers: HeaderMap,
) -> Response {
    let saved = match auth::cookie(cookie_header(&headers), auth::SESSION_COOKIE) {
        Some(id) => s.sessions.revoke(id),
        None => Ok(()),
    };
    let clear = auth::clear_cookie(auth::SESSION_COOKIE);
    if let Err(e) = saved {
        eprintln!("agent-web: could not save the sign-out: {e:#}");
        let msg = "Signed out here, but the sign-out was not saved: the session may work again after a restart.";
        let mut r = denied(&s, &here, StatusCode::INTERNAL_SERVER_ERROR, msg, "/");
        if let Ok(v) = clear.parse() {
            r.headers_mut().insert(header::SET_COOKIE, v);
        }
        return r;
    }
    (
        StatusCode::SEE_OTHER,
        [
            (header::SET_COOKIE, clear),
            (header::LOCATION, "/".to_string()),
        ],
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_in_page_shows_the_key_form_only_with_a_key_and_leaves_no_placeholder() {
        let with = login_html("Agents", "", true, "/");
        let without = login_html("Agents", "", false, "/");
        assert!(with.contains(r#"action="/login/key""#));
        assert!(!without.contains("/login/key"));
        assert!(!with.contains("{{") && !without.contains("{{"));
        assert!(login_html("Agents", "<b>x</b>", false, "/").contains("<b>x</b>"));
    }

    #[test]
    fn next_of_reads_the_query_and_never_fails_on_a_bad_one() {
        let uri = |s: &str| s.parse::<axum::http::Uri>().unwrap();
        assert_eq!(
            next_of(&uri("/?next=%2Fwidget%2Fsetup")).as_deref(),
            Some("/widget/setup")
        );
        assert_eq!(next_of(&uri("/")), None);
        assert_eq!(next_of(&uri("/?other=1")), None);
    }

    #[test]
    fn the_sign_in_page_carries_next_on_both_ways_in() {
        let h = login_html("Agents", "", true, "/widget/setup?a=1&b=2");
        assert!(
            h.contains(r#"href="/login?next=%2Fwidget%2Fsetup%3Fa%3D1%26b%3D2""#),
            "{h}"
        );
        assert!(
            h.contains(r#"name="next" value="/widget/setup?a=1&amp;b=2""#),
            "{h}"
        );
        assert!(login_html("Agents", "", true, "/").contains(r#"href="/login""#));
        // A path next_path refuses is home on both ways in.
        let bad = login_html("Agents", "", true, "//evil.com");
        assert!(bad.contains(r#"href="/login""#), "{bad}");
        assert!(bad.contains(r#"name="next" value="/""#), "{bad}");
        assert!(!bad.contains("evil"), "{bad}");
    }

    #[test]
    fn a_new_session_goes_back_to_next_and_clears_the_flow_cookies() {
        let r = signed_in_to("abc", "/widget/setup");
        assert_eq!(r.status(), StatusCode::SEE_OTHER);
        assert_eq!(r.headers()[header::LOCATION], "/widget/setup");
        let set: Vec<&str> = r
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap())
            .collect();
        assert_eq!(set.len(), 4, "{set:?}");
        assert!(set[0].starts_with("__Host-agent_web=abc;"), "{set:?}");
        for name in [auth::STATE_COOKIE, auth::NEXT_COOKIE, auth::HANDOFF_COOKIE] {
            assert!(
                set.iter()
                    .any(|c| c.starts_with(&format!("{name}=;")) && c.contains("Max-Age=0")),
                "{name} not cleared: {set:?}"
            );
        }
        // Negative control: an off-site next from a tampered cookie or field lands on Home.
        for bad in ["//evil.com", "https://evil.com", "/\\evil.com"] {
            assert_eq!(signed_in_to("abc", bad).headers()[header::LOCATION], "/");
        }
    }

    #[test]
    fn starting_sign_in_sets_the_state_and_next_cookies_apart() {
        let r = see_other(
            "https://git.example/login/oauth/authorize",
            &[auth::state_cookie("s1"), auth::next_cookie("/widget/setup")],
        );
        assert_eq!(r.status(), StatusCode::SEE_OTHER);
        let set: Vec<&str> = r
            .headers()
            .get_all(header::SET_COOKIE)
            .iter()
            .map(|v| v.to_str().unwrap())
            .collect();
        assert!(set[0].starts_with("__Host-agent_web_state=s1;"), "{set:?}");
        assert!(
            set[1].starts_with("__Host-agent_web_next=/widget/setup;"),
            "{set:?}"
        );
    }
}
