//! Which site a request is for: the Host header picks it from the site list (`sites`), and every
//! handler below reads the answer as a `Here` extension.

use axum::extract::{Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::Router;

use std::sync::Arc;

use crate::{sites, Shared};

/// Mounts `by_host` outside everything already on `app`, so each handler and guard sees `Here`.
pub(crate) fn mount<S: Clone + Send + Sync + 'static>(app: Router<S>, state: &Shared) -> Router<S> {
    app.layer(middleware::from_fn_with_state(state.clone(), by_host))
}

/// The request's own base URL, when `by_host` ran.
pub(crate) fn origin_of(req: &Request) -> Option<String> {
    req.extensions().get::<Here>().map(|h| h.origin.clone())
}

/// The site a request is for: its base URL (`scheme://host`, built from the site list's entry the
/// Host names, never from the header) and the site's id. With no site list, or for a machine or
/// the legacy host, `origin` is `AGENT_WEB_BASE_URL` and there is no site: every tab shows.
#[derive(Clone)]
pub(crate) struct Here {
    pub origin: String,
    pub site: Option<String>,
}

/// Routes a machine calls with a key rather than a browser with a session: the probe, the widget
/// and its push, the HA token's phone list. They arrive by address (a LAN IP, the cluster), carry no
/// cookie, and open nothing without their key, so a Host the list does not name is no reason to
/// refuse them.
const MACHINE_PATHS: [&str; 4] = ["/healthz", "/widget.json", "/widget/push-", "/api/phone"];

/// Picks the site by `Host`. With a site list, a Host it does not name gets a 404 and builds
/// nothing, apart from the machine routes and the legacy `AGENT_WEB_BASE_URL` host, which keep
/// working as they did. The request carries a `Here` for the handlers below.
async fn by_host(State(s): State<Shared>, mut req: Request, next: Next) -> Response {
    let base = s.oauth.base();
    let legacy = || Here {
        origin: base.to_string(),
        site: None,
    };
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .or_else(|| req.uri().authority().map(|a| a.as_str()))
        .unwrap_or("")
        .to_string();
    let here = match s.sites.current() {
        None => legacy(),
        Some(list) => match list.site_for(&host) {
            Some(site) => Here {
                origin: list.origin(site),
                site: Some(site.id.clone()),
            },
            None if sites::host_only(&host) == sites::host_only(base_host(base)) => legacy(),
            None if MACHINE_PATHS
                .iter()
                .any(|p| req.uri().path().starts_with(p)) =>
            {
                legacy()
            }
            None => return (StatusCode::NOT_FOUND, "not found").into_response(),
        },
    };
    req.extensions_mut().insert(here);
    next.run(req).await
}

/// The authority of a base URL (`https://agents.example` -> `agents.example`).
fn base_host(base: &str) -> &str {
    base.split_once("://").map_or(base, |(_, h)| h)
}

/// Every write a browser makes comes from this server's own pages. A write naming another
/// `Origin` is refused, and so is one that carries the session cookie with no `Origin` at all
/// (browsers send it on every POST, PUT and DELETE). A write with neither, the Tilecast app's
/// push register or agent-mqtt-publish's poke, carries no cookie to ride on and passes to the
/// route's own key check. SameSite=Lax already keeps the cookie off another site's POST, and every
/// `*.<domain>` host is same-site, so a sibling host's page is not stopped by it; this holds
/// without it, and covers the sign-in form, which has no cookie yet. The `Origin` must be exactly
/// the host the request is for (`Here`, from `by_host`), else `base`, the one base of a bare router.
pub(crate) async fn same_origin(
    State(base): State<Arc<str>>,
    req: Request,
    next: Next,
) -> Response {
    let m = req.method();
    if m == Method::GET || m == Method::HEAD {
        return next.run(req).await;
    }
    let base = origin_of(&req).unwrap_or_else(|| base.to_string());
    let h = req.headers();
    let ok = match h.get(header::ORIGIN).map(|v| v.to_str()) {
        Some(o) => o.is_ok_and(|o| o == base),
        None => crate::auth::cookie(crate::cookie_header(h), crate::auth::SESSION_COOKIE).is_none(),
    };
    if ok {
        next.run(req).await
    } else {
        eprintln!(
            "agent-web: {} {} refused: origin {:?} is not {base:?}",
            m,
            req.uri().path(),
            h.get(header::ORIGIN)
        );
        (StatusCode::FORBIDDEN, "cross-origin request refused").into_response()
    }
}
