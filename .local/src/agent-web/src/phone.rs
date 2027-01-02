//! `/api/phone`: the daily note's phone section (`notes phone`, which is its only writer) for
//! the HA dashboard. `GET /api/phone` is `notes phone list --json` as it prints it, and each
//! `POST /api/phone/{add,done,undo,rm,edit}` runs the verb of that name.
//!
//! Two things open these routes, and only these: a signed-in session, and the HA bearer token
//! (`AGENT_WEB_HA_TOKEN`) from the LAN or the cluster. The token is its own secret: the widget
//! key does not open this, this does not open `/widget.json`, and `require_auth` (cookie only)
//! never sees it, so it opens no `/api/*` route. A token request that came through the
//! Cloudflare tunnel (`CF-Connecting-IP` is set), whose proxy header names a client off the LAN, or from a peer outside loopback, RFC1918 and
//! IPv6 unique-local space (the cluster's 10.42.0.0/16 pods and 10.43.0.0/16 services are in
//! 10.0.0.0/8) gets a 403, so a leaked token is useless off the home network.
//!
//! A verb that finds no line to act on exits 3 (`notes-cli`'s `phone::EXIT_NOT_FOUND`): the line
//! changed since the client read it, so it answers 409 and the client reads the list again.
//! Any other failure is a 502 with the CLI's words.
//!
//! `GET /healthz/phone` needs no key and says how the token fared since the start: whether one is
//! set, and when HA's last call was accepted, refused 401 (a bearer that is not the token) or
//! refused 403 (the token off the LAN). Times and counts only, never the token or a header value.

use std::net::{IpAddr, SocketAddr};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;

use crate::{auth, bad, signed_in, widget, ApiResult, Shared};

/// The audit actor of a request the HA token opened (a login names a session's).
pub const TOKEN_ACTOR: &str = "ha-token";
/// The longest item text or line one request takes, in bytes: a checkbox line, not a note.
const TEXT_MAX: usize = 1024; // limit(size): one checkbox line; no work waits on it
/// The longest `line` naming an existing item: a hand-written item may be longer than `TEXT_MAX`.
const SELECTOR_MAX: usize = 16 * 1024; // limit(size): one line passed as an argument
/// The longest a `notes` run may take. A hung CLI answers a 502 instead of holding the request.
const RUN_MAX: Duration = Duration::from_secs(10);
/// What `notes phone` exits with when no line matches.
const NOT_FOUND: i32 = 3;

/// What the phone routes read from the environment, once, at start.
pub struct Config {
    /// The HA bearer token, when `AGENT_WEB_HA_TOKEN` is set to one of `auth::usable_key`'s length.
    token: Option<String>,
    /// The `notes` program; a test points it at a stub.
    notes: String,
    /// How each token request fared, in memory only (`GET /healthz/phone`).
    verdicts: Mutex<Verdicts>,
    started: Instant,
}

/// When a verdict last fell and how often since the start.
#[derive(Default, Clone, Copy)]
struct Seen {
    last: Option<Instant>,
    count: u64,
}

impl Seen {
    fn note(&mut self) {
        self.last = Some(Instant::now());
        self.count += 1;
    }

    fn json(&self, now: Instant) -> (Option<u64>, u64) {
        (
            self.last
                .map(|t| now.saturating_duration_since(t).as_secs()),
            self.count,
        )
    }
}

#[derive(Default)]
struct Verdicts {
    ok: Seen,
    refused_401: Seen,
    refused_403: Seen,
}

impl Config {
    pub fn load() -> Self {
        let set = std::env::var("AGENT_WEB_HA_TOKEN").ok();
        let token = set.as_deref().and_then(auth::usable_key);
        if set.is_some() && token.is_none() {
            eprintln!("agent-web: AGENT_WEB_HA_TOKEN is too short to be a key: /api/phone takes a session only");
        }
        Self::new(token, "notes")
    }

    pub fn new(token: Option<String>, notes: &str) -> Self {
        Self {
            token,
            notes: notes.into(),
            verdicts: Mutex::default(),
            started: Instant::now(),
        }
    }

    fn record(&self, f: impl FnOnce(&mut Verdicts)) {
        // A poisoned lock still holds plain counters.
        f(&mut self.verdicts.lock().unwrap_or_else(|e| e.into_inner()));
    }

    /// The `/healthz/phone` document: nothing from a request, nothing of the token.
    fn health(&self) -> serde_json::Value {
        let now = Instant::now();
        let v = self.verdicts.lock().unwrap_or_else(|e| e.into_inner());
        let (ok, ok_n) = v.ok.json(now);
        let (r401, n401) = v.refused_401.json(now);
        let (r403, n403) = v.refused_403.json(now);
        serde_json::json!({
            "token_set": self.token.is_some(),
            "last_ok_secs": ok,
            "ok_count": ok_n,
            "last_401_secs": r401,
            "count_401": n401,
            "last_403_secs": r403,
            "count_403": n403,
            "uptime_secs": now.saturating_duration_since(self.started).as_secs(),
        })
    }

    /// Whether the request names the HA token. False when none is set.
    pub fn keyed(&self, headers: &HeaderMap) -> bool {
        let given = widget::given_key(None, headers);
        given
            .zip(self.token.as_deref())
            .is_some_and(|(g, t)| auth::matches(g, t))
    }
}

/// Whether `ip` is the machine itself or a private network: loopback, RFC1918, IPv6 loopback or
/// unique-local. An IPv4-mapped IPv6 address is read as the IPv4 one.
fn lan(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(v) => v.is_loopback() || v.is_private(),
        IpAddr::V6(v) => v.is_loopback() || v.segments()[0] & 0xfe00 == 0xfc00,
    }
}

/// Why a token request may not come from where it did, None when it may. No peer address (the
/// server was not started with `into_make_service_with_connect_info`) is refused, never assumed local.
fn off_lan(req: &Request) -> Option<&'static str> {
    if req.headers().contains_key("cf-connecting-ip") {
        return Some("came through the Cloudflare tunnel");
    }
    // A proxy on this machine or in the cluster is a LAN peer whatever it relays, so every client
    // it names must be on the LAN too: each hop appends to the list, so the first entry is the
    // sender's own word and the last is the proxy's. The ingress names the LAN client; a public
    // one, or something that is no address, is refused.
    for v in ["x-forwarded-for", "x-real-ip"]
        .iter()
        .flat_map(|n| req.headers().get_all(*n))
    {
        let on_lan = |f: &str| f.trim().parse::<IpAddr>().ok().is_some_and(lan);
        if !v.to_str().is_ok_and(|v| v.split(',').all(on_lan)) {
            return Some("a proxy named a client that is not on the LAN");
        }
    }
    let peer = req.extensions().get::<ConnectInfo<SocketAddr>>();
    match peer {
        Some(ConnectInfo(a)) if lan(a.ip()) => None,
        Some(_) => Some("peer is not on the LAN or in the cluster"),
        None => Some("no peer address"),
    }
}

/// The only check on `/api/phone*`: the HA token from the LAN, or a session. A bearer that is
/// not the token, and no session, is a 401.
pub async fn gate(State(s): State<Shared>, req: Request, next: Next) -> Response {
    let mut refused = None;
    if s.phone.keyed(req.headers()) {
        match off_lan(&req) {
            None => {
                s.phone.record(|v| v.ok.note());
                return next.run(req).await;
            }
            Some(why) => {
                eprintln!("agent-web: phone token refused: {why}");
                s.phone.record(|v| v.refused_403.note());
                refused = Some(why);
            }
        }
    }
    // A session that rides along with a refused token still opens the routes.
    if signed_in(&s, req.headers()).is_some() {
        return next.run(req).await;
    }
    match refused {
        Some(_) => (
            StatusCode::FORBIDDEN,
            "the token opens this from the LAN only",
        )
            .into_response(),
        None => {
            // A bare probe or a scanner sends no bearer and is not drift; HA with a stale one is.
            // HA is on the LAN: a bearer from the tunnel or a public peer is noise, not HA.
            if widget::given_key(None, req.headers()).is_some() && off_lan(&req).is_none() {
                s.phone.record(|v| v.refused_401.note());
            }
            (StatusCode::UNAUTHORIZED, "unauthorized").into_response()
        }
    }
}

/// `GET /healthz/phone`: how the token fared, for a watch that holds no credential.
pub async fn health(State(s): State<Shared>) -> Json<serde_json::Value> {
    Json(s.phone.health())
}

/// A line or text one request names: one line, not empty, no control byte, under `max` bytes.
fn checked<'a>(what: &str, v: &'a str, max: usize) -> ApiResult<&'a str> {
    let t = v.trim();
    if t.is_empty() {
        return Err(bad(StatusCode::BAD_REQUEST, format!("{what} is empty")));
    }
    if t.len() > max || t.chars().any(char::is_control) {
        return Err(bad(
            StatusCode::BAD_REQUEST,
            format!("{what} must be one line of at most {max} bytes"),
        ));
    }
    Ok(t)
}

/// An item the list gave back, named to act on it: the list's own text may be longer than a new
/// one may be, so only a new text is held to `TEXT_MAX`.
fn selector(v: &str) -> ApiResult<&str> {
    checked("line", v, SELECTOR_MAX)
}

/// What a finished `notes phone` run means: its stdout on success (a write's one-line report, or the list), 409 when no line
/// matched, else 502 with the CLI's words.
fn answer(code: Option<i32>, stdout: &str, stderr: &str) -> ApiResult<String> {
    let said = |fallback: String| {
        let e = stderr.trim();
        if e.is_empty() {
            fallback
        } else {
            e.to_string()
        }
    };
    match code {
        Some(0) => Ok(stdout.trim().to_string()),
        Some(NOT_FOUND) => Err(bad(StatusCode::CONFLICT, said("no such line".into()))),
        _ => Err(bad(
            StatusCode::BAD_GATEWAY,
            said(format!("notes phone: exit {code:?}")),
        )),
    }
}

/// Run `notes phone <args>`, mapped by `answer`.
async fn run(s: &Shared, args: &[&str]) -> ApiResult<String> {
    let out = tokio::process::Command::new(&s.phone.notes)
        .arg("phone")
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(RUN_MAX, out).await {
        Ok(Ok(o)) => answer(
            o.status.code(),
            &String::from_utf8_lossy(&o.stdout),
            &String::from_utf8_lossy(&o.stderr),
        ),
        Ok(Err(e)) => Err(bad(StatusCode::BAD_GATEWAY, format!("notes: {e}"))),
        Err(_) => Err(bad(StatusCode::BAD_GATEWAY, "notes phone: timed out")),
    }
}

pub async fn list(State(s): State<Shared>) -> ApiResult<Response> {
    let out = run(&s, &["list", "--json"]).await?;
    serde_json::from_str::<serde_json::Value>(&out)
        .map_err(|e| bad(StatusCode::BAD_GATEWAY, format!("notes phone list: {e}")))?;
    Ok(([(header::CONTENT_TYPE, "application/json")], out).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Add {
    text: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Line {
    line: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rename {
    line: String,
    new: String,
}

/// The reply of a write: the CLI's one-line report of the line it wrote.
fn wrote(message: String) -> Json<serde_json::Value> {
    Json(serde_json::json!({"ok": true, "message": message}))
}

pub async fn add(
    State(s): State<Shared>,
    Json(b): Json<Add>,
) -> ApiResult<Json<serde_json::Value>> {
    let text = checked("text", &b.text, TEXT_MAX)?;
    Ok(wrote(run(&s, &["add", text]).await?))
}

/// `done`, `undo` and `rm` differ by their verb only.
async fn on_line(s: &Shared, verb: &str, b: Line) -> ApiResult<Json<serde_json::Value>> {
    let line = selector(&b.line)?;
    Ok(wrote(run(s, &[verb, "--exact", line]).await?))
}

pub async fn done(
    State(s): State<Shared>,
    Json(b): Json<Line>,
) -> ApiResult<Json<serde_json::Value>> {
    on_line(&s, "done", b).await
}

pub async fn undo(
    State(s): State<Shared>,
    Json(b): Json<Line>,
) -> ApiResult<Json<serde_json::Value>> {
    on_line(&s, "undo", b).await
}

pub async fn rm(
    State(s): State<Shared>,
    Json(b): Json<Line>,
) -> ApiResult<Json<serde_json::Value>> {
    on_line(&s, "rm", b).await
}

pub async fn edit(
    State(s): State<Shared>,
    Json(b): Json<Rename>,
) -> ApiResult<Json<serde_json::Value>> {
    let (line, new) = (selector(&b.line)?, checked("new", &b.new, TEXT_MAX)?);
    Ok(wrote(run(&s, &["edit", "--exact", line, new]).await?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lan_is_loopback_private_and_unique_local_space() {
        for ok in [
            "127.0.0.1",
            "10.42.3.4",
            "10.43.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.7.7",
            "::1",
            "fd12:3456::1",
            "::ffff:192.168.7.7",
        ] {
            assert!(lan(ok.parse().unwrap()), "{ok}");
        }
        for no in [
            "8.8.8.8",
            "172.32.0.1",
            "192.169.0.1",
            "100.64.0.1",
            "169.254.1.1",
            "2606:4700::1",
            "::ffff:8.8.8.8",
        ] {
            assert!(!lan(no.parse().unwrap()), "{no}");
        }
    }

    #[test]
    fn a_line_is_one_short_line() {
        assert_eq!(
            checked("line", "  buy milk ", TEXT_MAX).unwrap(),
            "buy milk"
        );
        for bad in [
            "",
            "   ",
            "a\nb",
            "a\tb",
            "a\u{1b}[2J",
            &"x".repeat(TEXT_MAX + 1),
        ] {
            assert_eq!(
                checked("line", bad, TEXT_MAX).unwrap_err().0,
                StatusCode::BAD_REQUEST
            );
        }
        assert!(checked("line", &"x".repeat(TEXT_MAX), TEXT_MAX).is_ok());
        // An item the list gave back may be longer than a new text may be.
        assert!(selector(&"x".repeat(TEXT_MAX + 1)).is_ok());
        assert!(selector(&"x".repeat(SELECTOR_MAX + 1)).is_err());
    }

    #[test]
    fn exit_codes_map_to_200_409_and_502() {
        assert_eq!(answer(Some(0), "- [x] a\n", "").unwrap(), "- [x] a");
        let (code, msg) = answer(Some(NOT_FOUND), "", "no item\n").unwrap_err();
        assert_eq!((code, msg.as_str()), (StatusCode::CONFLICT, "no item"));
        for c in [Some(1), Some(2), None] {
            assert_eq!(
                answer(c, "", "boom").unwrap_err().0,
                StatusCode::BAD_GATEWAY,
                "{c:?}"
            );
        }
        assert!(answer(Some(1), "", "").unwrap_err().1.contains("exit"));
    }

    #[test]
    fn only_the_exact_token_is_keyed() {
        let key = "k".repeat(40);
        let with = |v: &str| {
            let mut h = HeaderMap::new();
            h.insert(header::AUTHORIZATION, v.parse().unwrap());
            h
        };
        let c = Config::new(Some(key.clone()), "notes");
        assert!(c.keyed(&with(&format!("Bearer {key}"))));
        assert!(!c.keyed(&with(&format!("Bearer {key}x"))));
        assert!(!c.keyed(&with("Bearer ")));
        assert!(!c.keyed(&HeaderMap::new()));
        // No token set: no bearer opens anything, not even an empty one.
        let none = Config::new(None, "notes");
        assert!(!none.keyed(&with("Bearer ")));
        assert!(!none.keyed(&with(&format!("Bearer {key}"))));
    }
}
