//! Every signed-in request that can change something (any method but GET and HEAD) writes one line on the
//! operator audit log (`hub_core::audit`): the signed-in login as the actor, the route's
//! `noun.verb`, its target, what was asked, and how it went. ROUTES names each mutating route;
//! `every_mutating_route_is_named` fails on a route in any source file that is not here, and a request to
//! one anyway is still recorded, as `<METHOD> <path>`, never dropped.

use axum::body::{to_bytes, Body, HttpBody};
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use hub_core::action_table;
use hub_core::audit::{self, Entry};
use serde_json::{Map, Value};

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::{hosts, phone, Shared};

/// The largest body read, and the largest any route takes (`router`'s DefaultBodyLimit): a
/// note save is up to 1 MB of text.
pub const BODY_MAX: usize = 2 * 1024 * 1024;
/// The largest failed answer whose words go into the outcome (and into reqlog's line).
pub const ERROR_BODY_MAX: usize = 64 * 1024;

/// The entry a route builds itself from its fields (path parameters, then body keys): None when
/// the body is not one it reads, which is then recorded as `<METHOD> <path>`.
type Own = fn(&str, &Map<String, Value>) -> Option<Entry>;

/// One mutating route: its method and path as main.rs routes it, then either the action it
/// records, the fields that name its target and the body keys it records as `to`, or `own`.
pub struct Route {
    pub method: &'static str,
    pub path: &'static str,
    action: fn(&Map<String, Value>) -> String,
    target: &'static [&'static str],
    to: &'static [&'static str],
    own: Option<Own>,
}

const fn route(
    method: &'static str,
    path: &'static str,
    action: fn(&Map<String, Value>) -> String,
    target: &'static [&'static str],
    to: &'static [&'static str],
) -> Route {
    Route {
        method,
        path,
        action,
        target,
        to,
        own: None,
    }
}

const fn own(method: &'static str, path: &'static str, own: Own) -> Route {
    Route {
        method,
        path,
        action: |_| String::new(),
        target: &[],
        to: &[],
        own: Some(own),
    }
}

/// What was sent to a pane is kept as its length: a pane at a password prompt gets the password.
fn sent(actor: &str, f: &Map<String, Value>) -> Option<Entry> {
    let mut to = Map::new();
    for k in ["key", "submit"] {
        if let Some(v) = f.get(k) {
            to.insert(k.into(), v.clone());
        }
    }
    let chars = s(f, "text").chars().count();
    if chars > 0 {
        to.insert("chars".into(), chars.into());
    }
    Some(Entry::new(actor, "session.sent", s(f, "t"), "web").to(Value::Object(to)))
}

fn s<'a>(f: &'a Map<String, Value>, k: &str) -> &'a str {
    f.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The params an `/api/action` row is aimed at, recorded as its target in this order.
const ACTION_TARGET: [&str; 4] = ["profile", "target", "line", "session_id"];

/// An `/api/action` row records its target params as the target and every other param it
/// declares as `to`, read from the row (`action_table::Def::params`), so a new row's params are
/// recorded with no list here to keep up. A name with no row is `action.refused`, with the fields
/// sent. Free text typed into a session (`fleet-shepherd say`'s `text`) is recorded as its
/// length, as `/api/send` records it.
fn action_row(actor: &str, f: &Map<String, Value>) -> Option<Entry> {
    let def = action_table::find(s(f, "name"));
    let action = def
        .as_ref()
        .map_or_else(|| "action.refused".into(), action_table::audit_action);
    let sent: Vec<&str> = match &def {
        Some(d) => d.params.iter().map(|p| p.name).collect(),
        None => f
            .keys()
            .map(String::as_str)
            .filter(|k| !["name", "confirm"].contains(k))
            .collect(),
    };
    let mut fields = f.clone();
    if let Some(text) = fields.remove("text") {
        let chars = text.as_str().map_or(0, |t| t.chars().count());
        fields.insert("chars".into(), chars.into());
    }
    let to: Vec<&str> = sent
        .into_iter()
        .map(|k| if k == "text" { "chars" } else { k })
        .filter(|k| !ACTION_TARGET.contains(k))
        .collect();
    Some(built(actor, &action, &ACTION_TARGET, &to, &fields))
}

/// The entry for `action` on `fields`: the `target` fields that are set, joined, and the `to`
/// fields that are set.
fn built(
    actor: &str,
    action: &str,
    target: &[&str],
    to: &[&str],
    fields: &Map<String, Value>,
) -> Entry {
    let target = target
        .iter()
        .filter_map(|k| fields.get(*k))
        .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_string))
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let to: Map<String, Value> = to
        .iter()
        .filter_map(|k| Some((k.to_string(), fields.get(*k)?.clone())))
        .filter(|(_, v)| !v.is_null() && v != "" && v != &Value::Array(vec![]))
        .collect();
    let e = Entry::new(actor, action, &target, "web");
    if to.is_empty() {
        e
    } else {
        e.to(Value::Object(to))
    }
}

/// Sign-in is recorded where it happens, by `record_signin` in the OAuth callback and `login_key`
/// (`signin.started`, `signin.refused`); `layer` skips `SIGNIN_KEY`, whose ROUTES entry only
/// satisfies `every_mutating_route_is_named`.
const SIGNIN_KEY: &str = "/login/key";

pub const ROUTES: &[Route] = &[
    own("POST", "/api/send", sent),
    own("POST", "/api/action/{name}", action_row),
    route(
        "POST",
        "/api/asks/answer",
        |_| "ask.answered".into(),
        &["id"],
        &["answer"],
    ),
    route(
        "POST",
        "/api/asks/park",
        |f| {
            if f.get("unpark") == Some(&Value::Bool(true)) {
                "ask.unparked"
            } else {
                "ask.parked"
            }
            .into()
        },
        &["id"],
        &[],
    ),
    route(
        "POST",
        "/api/proposals/accept",
        |_| "proposal.accepted".into(),
        &["id"],
        &[],
    ),
    route(
        "POST",
        "/api/proposals/reject",
        |_| "proposal.rejected".into(),
        &["id"],
        &[],
    ),
    own("POST", "/api/board", crate::board::audit_entry),
    route("PUT", "/api/focus", |_| "note.saved".into(), &["t"], &[]),
    route(
        "POST",
        "/api/reports/read",
        |_| "report.read".into(),
        &["id"],
        &[],
    ),
    route(
        "POST",
        "/api/projects/prio",
        |_| "project.prio-set".into(),
        &["name"],
        &["profile", "prio", "hours"],
    ),
    route("PUT", "/api/outbox", |_| "outbox.saved".into(), &[], &[]),
    route(
        "POST",
        "/api/queue",
        |_| "queue.added".into(),
        &["project"],
        &["task", "priority", "mode", "tags", "after", "row"],
    ),
    route(
        "POST",
        "/api/queue/bump",
        |_| "queue.bumped".into(),
        &["slug"],
        &["priority"],
    ),
    route(
        "POST",
        "/api/settings/set",
        |_| "settings.set".into(),
        &["key"],
        &["value", "from", "until"],
    ),
    route(
        "POST",
        "/api/settings/end",
        |_| "settings.ended".into(),
        &["key"],
        &["from"],
    ),
    route(
        "POST",
        "/api/settings/project",
        |_| "settings.project-set".into(),
        &["name"],
        &["profile", "field", "value"],
    ),
    route(
        "POST",
        "/api/settings/mode",
        |_| "machine.mode".into(),
        &["mode"],
        &[],
    ),
    route(
        "POST",
        "/api/alerts/watch",
        |f| {
            if f.get("paused") == Some(&Value::Bool(false)) {
                "watch.resumed"
            } else {
                "watch.paused"
            }
            .into()
        },
        &["name"],
        &["paused"],
    ),
    route(
        "POST",
        "/api/alerts/quarantine",
        |_| "watch.quarantined".into(),
        &["name"],
        &["hours", "why"],
    ),
    route(
        "POST",
        "/api/alerts/unquarantine",
        |_| "watch.unquarantined".into(),
        &["name"],
        &[],
    ),
    route(
        "POST",
        "/api/settings/apps/set",
        |_| "settings.flag_flipped".into(),
        &["app", "name"],
        &["value"],
    ),
    route("POST", SIGNIN_KEY, |_| "signin.started".into(), &[], &[]),
    route("POST", "/logout", |_| "signin.ended".into(), &[], &[]),
    // The widget key's push routes open with no session, so `layer` never records them; the
    // entries only name them. The push result has its own file (`push::result_file`).
    route(
        "POST",
        "/widget/push-register",
        |_| "push.registered".into(),
        &[],
        &[],
    ),
    route(
        "DELETE",
        "/widget/push-register",
        |_| "push.unregistered".into(),
        &[],
        &[],
    ),
    route(
        "POST",
        "/widget/push-send",
        |_| "push.poked".into(),
        &[],
        &[],
    ),
    // `phone::gate` takes a session or the HA token; `layer` names either one as the actor.
    route(
        "POST",
        "/api/phone/add",
        |_| "phone.added".into(),
        &["text"],
        &[],
    ),
    route(
        "POST",
        "/api/phone/done",
        |_| "phone.done".into(),
        &["line"],
        &[],
    ),
    route(
        "POST",
        "/api/phone/undo",
        |_| "phone.undone".into(),
        &["line"],
        &[],
    ),
    route(
        "POST",
        "/api/phone/rm",
        |_| "phone.removed".into(),
        &["line"],
        &[],
    ),
    route(
        "POST",
        "/api/phone/edit",
        |_| "phone.edited".into(),
        &["line"],
        &["new"],
    ),
];

/// The path parameters of `pattern` (`{name}` segments) when `path` matches it.
fn matched(pattern: &str, path: &str) -> Option<Map<String, Value>> {
    let (p, q): (Vec<&str>, Vec<&str>) = (pattern.split('/').collect(), path.split('/').collect());
    if p.len() != q.len() {
        return None;
    }
    let mut params = Map::new();
    for (a, b) in p.iter().zip(&q) {
        match a.strip_prefix('{').and_then(|a| a.strip_suffix('}')) {
            Some(name) => {
                params.insert(name.into(), Value::String(decoded(b)));
            }
            None if a == b => {}
            None => return None,
        }
    }
    Some(params)
}

/// A percent-encoded path segment as the handler's `Path` reads it (`hub%3Aagent-4` is
/// `hub:agent-4`); a malformed escape is kept as written.
fn decoded(seg: &str) -> String {
    let b = seg.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The entry a request writes before its outcome is known.
fn entry(actor: &str, method: &Method, path: &str, body: &[u8]) -> Entry {
    let json = serde_json::from_slice::<Value>(body).ok();
    let body = json.as_ref().and_then(Value::as_object);
    for r in ROUTES.iter().filter(|r| r.method == method.as_str()) {
        let Some(mut fields) = matched(r.path, path) else {
            continue;
        };
        if let Some(b) = body {
            for (k, v) in b {
                fields.entry(k.clone()).or_insert_with(|| v.clone());
            }
        }
        if let Some(own) = r.own {
            match own(actor, &fields) {
                Some(e) => return e,
                None => break,
            }
        }
        return built(actor, &(r.action)(&fields), r.target, r.to, &fields);
    }
    Entry::new(actor, &format!("{method} {path}"), "", "web")
}

/// A write from a page the cookie is not sent to (another host, another scheme) has no actor,
/// and the guards answer it before require_auth: the one refusal the log would miss, so the guard
/// marks its answer (`hosts::Refused`) and it is recorded here, once a minute per write and origin.
async fn unsigned(req: Request, next: Next) -> Response {
    let (method, path) = (req.method().clone(), req.uri().path().to_string());
    let res = next.run(req).await;
    if let Some(r) = res.extensions().get::<hosts::Refused>() {
        if first_refusal(&format!("{method} {path} {}", r.origin)) {
            record(refused(&method, &path, &r.origin, res.status())).await;
        }
    }
    res
}

pub async fn layer(State(s): State<Shared>, req: Request, next: Next) -> Response {
    if matches!(*req.method(), Method::GET | Method::HEAD) || req.uri().path() == SIGNIN_KEY {
        return next.run(req).await;
    }
    // A signed-out request changes nothing: require_auth refuses it, and /logout has no session.
    // The HA token is no session, but a request naming it is recorded, refused or not.
    let keyed = || {
        s.phone
            .keyed(req.headers())
            .then(|| phone::TOKEN_ACTOR.to_string())
    };
    let Some(actor) = crate::signed_in(&s, req.headers()).or_else(keyed) else {
        return unsigned(req, next).await;
    };
    let (parts, body) = req.into_parts();
    let bytes = match to_bytes(body, BODY_MAX).await {
        Ok(b) => b,
        Err(e) => {
            let mut e2 = entry(&actor, &parts.method, parts.uri.path(), &[]);
            e2.result = audit::failed(&format!("body not read: {e}"));
            record(e2).await;
            return (StatusCode::PAYLOAD_TOO_LARGE, "request body too large").into_response();
        }
    };
    let mut e = entry(&actor, &parts.method, parts.uri.path(), &bytes);
    let res = next
        .run(Request::from_parts(parts, Body::from(bytes)))
        .await;
    if res.status().is_success() || res.status().is_redirection() {
        record(e).await;
        return res;
    }
    let status = res.status();
    // The body's own size: Content-Length is only set once the response is written.
    let small = HttpBody::size_hint(res.body())
        .upper()
        .is_some_and(|n| n <= ERROR_BODY_MAX as u64);
    if !small {
        e.result = audit::failed(&status.to_string());
        record(e).await;
        return res;
    }
    let (parts, body) = res.into_parts();
    let bytes = to_bytes(body, ERROR_BODY_MAX).await.unwrap_or_default();
    e.result = audit::failed(&format!(
        "{status} {}",
        String::from_utf8_lossy(&bytes).trim()
    ));
    record(e).await;
    Response::from_parts(parts, Body::from(bytes))
}

/// How long a refusal of one write from one origin is recorded once: anyone who can reach the
/// port can send a loop of them, and the operator log is the human's.
const REFUSED_ONCE: Duration = Duration::from_secs(60);
// mechanism: bounds the memory of the refusals seen; a flood of distinct origins clears it
const REFUSED_SEEN_MAX: usize = 256;

/// True the first time `key` is seen in `REFUSED_ONCE`.
pub(crate) fn first_refusal(key: &str) -> bool {
    static SEEN: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let seen = g.get_or_insert_with(HashMap::new);
    let now = Instant::now();
    if seen.len() >= REFUSED_SEEN_MAX {
        seen.retain(|_, at| now.duration_since(*at) < REFUSED_ONCE);
        if seen.len() >= REFUSED_SEEN_MAX {
            return false;
        }
    }
    match seen.get(key) {
        Some(at) if now.duration_since(*at) < REFUSED_ONCE => false,
        _ => {
            seen.insert(key.to_string(), now);
            true
        }
    }
}

/// A write refused before any session was known: no actor, the path as the target, and the
/// origin (or unknown host) it came from.
pub(crate) fn refused(method: &Method, path: &str, origin: &str, status: StatusCode) -> Entry {
    let mut e = Entry::new(
        "unsigned",
        "write.refused",
        &format!("{method} {path}"),
        "web",
    )
    .to(serde_json::json!({ "origin": origin }));
    e.result = audit::failed(&status.to_string());
    e
}

async fn record(e: Entry) {
    let _ = tokio::task::spawn_blocking(move || audit::record(&e)).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(method, path)` for each mutating method a `.route("<path>", ...)` line in `src` names, with or
    /// without an `axum::routing::` prefix.
    fn mutating_routes(src: &str) -> Vec<(String, String)> {
        let mut out = vec![];
        for chunk in src.split(".route(").skip(1) {
            let Some(rest) = chunk.trim_start().strip_prefix('"') else {
                continue;
            };
            let Some((path, handlers)) = rest.split_once('"') else {
                continue;
            };
            let handlers = handlers.split("))").next().unwrap_or("");
            let handlers = handlers.replace("axum::", "").replace("routing::", "");
            for m in ["post", "put", "patch", "delete"] {
                let at_start = handlers
                    .trim_start_matches([',', ' ', '\n'])
                    .starts_with(&format!("{m}("));
                if at_start || handlers.contains(&format!(".{m}(")) {
                    out.push((m.to_uppercase(), path.to_string()));
                }
            }
        }
        out
    }

    #[test]
    fn every_mutating_route_is_named() {
        // main.rs routes most, and a tab's own `routes()` is merged into it, so every source file
        // is read, in every directory: a new file that routes is scanned with no list here to keep
        // up. This file and tests.rs (with its `tests/` modules) hold made-up routes for their own
        // checks.
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let (mut files, mut dirs) = (vec![], vec![src.clone()]);
        while let Some(dir) = dirs.pop() {
            for p in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
                if p.is_dir() {
                    if !p.ends_with("tests") {
                        dirs.push(p);
                    }
                } else if p.extension().is_some_and(|x| x == "rs")
                    && !["audit.rs", "tests.rs"].iter().any(|n| p.ends_with(n))
                {
                    files.push(p);
                }
            }
        }
        files.sort();
        assert!(
            files.iter().any(|p| p.ends_with("main.rs")),
            "no main.rs under {src:?}"
        );
        let found = mutating_routes(
            &files
                .iter()
                .map(|p| std::fs::read_to_string(p).unwrap())
                .collect::<String>(),
        );
        for (method, path) in &found {
            assert!(
                ROUTES.iter().any(|r| r.method == method && r.path == path),
                "{method} {path} changes something and is not in audit::ROUTES"
            );
        }
        assert_eq!(
            found.len(),
            ROUTES.len(),
            "a ROUTES entry main.rs no longer routes: {found:?}"
        );
        // Negative control: the scan sees a route of each shape the sources use, a handler
        // named bare, by `routing::` or by `axum::routing::`.
        let fake = r#".route("/api/x", post(x)).route("/api/y", get(a).put(b)).route("/api/z", get(z))
            .route("/api/v", routing::post(v)).route("/api/w", axum::routing::delete(w))"#;
        assert_eq!(
            mutating_routes(fake),
            [
                ("POST".to_string(), "/api/x".to_string()),
                ("PUT".into(), "/api/y".into()),
                ("POST".into(), "/api/v".into()),
                ("DELETE".into(), "/api/w".into())
            ]
        );
    }

    #[test]
    fn every_param_an_action_row_takes_is_recorded() {
        let mut missing = vec![];
        for d in action_table::table() {
            for p in d.params {
                let body = serde_json::json!({ p.name: "v", "confirm": true }).to_string();
                let e = entry(
                    "ken",
                    &Method::POST,
                    &format!("/api/action/{}", d.name),
                    body.as_bytes(),
                );
                let key = if p.name == "text" { "chars" } else { p.name };
                if e.target != "v" && e.to.get(key).is_none() {
                    missing.push(format!("{}.{}", d.name, p.name));
                }
            }
        }
        assert!(missing.is_empty(), "not recorded: {missing:?}");
        // Negative control: a field no row declares is not recorded.
        let e = entry(
            "ken",
            &Method::POST,
            "/api/action/sprint-lock",
            br#"{"target":"t","nope":"v"}"#,
        );
        assert_eq!((e.target.as_str(), &e.to), ("t", &Value::Null));
        // A name with no row records what was sent; text typed into a session only its length.
        let e = entry(
            "ken",
            &Method::POST,
            "/api/action/gone",
            br#"{"target":"t","hours":"8","confirm":true}"#,
        );
        assert_eq!(e.verb, "action.refused");
        assert_eq!(e.to, serde_json::json!({"hours": "8"}));
        let e = entry(
            "ken",
            &Method::POST,
            "/api/action/shepherd-say",
            br#"{"target":"t","text":"land #12","confirm":true}"#,
        );
        assert_eq!(e.to, serde_json::json!({"chars": 8}));
    }

    #[test]
    fn a_project_action_names_its_profile_and_project() {
        let e = entry(
            "ken",
            &Method::POST,
            "/api/action/sprint-lock",
            br#"{"target":"dotfiles","profile":"personal","hours":"8","confirm":true}"#,
        );
        assert_eq!(
            (e.verb.as_str(), e.target.as_str()),
            ("project.sprint-locked", "personal dotfiles")
        );
        assert_eq!(e.to, serde_json::json!({"hours": "8"}));
    }

    #[test]
    fn a_request_names_its_action_target_and_what_was_asked() {
        let e = entry(
            "ken",
            &Method::POST,
            "/api/action/approve-plan",
            br#"{"target":"hub:agent-4"}"#,
        );
        assert_eq!(
            (e.verb.as_str(), e.target.as_str(), &e.to),
            ("session.plan-approved", "hub:agent-4", &Value::Null)
        );
        let e = entry(
            "ken",
            &Method::POST,
            "/api/action/move",
            br#"{"target":"hub:agent-4","account":"bnb","confirm":true}"#,
        );
        assert_eq!(
            (e.verb.as_str(), e.target.as_str()),
            ("session.moved", "hub:agent-4")
        );
        assert_eq!(e.to, serde_json::json!({"account": "bnb"}));
        let e = entry(
            "ken",
            &Method::POST,
            "/api/queue/bump",
            br#"{"slug":"fix-x","priority":"high"}"#,
        );
        assert_eq!(
            (e.verb.as_str(), e.target.as_str()),
            ("queue.bumped", "fix-x")
        );
        assert_eq!(e.to, serde_json::json!({"priority": "high"}));
        let e = entry(
            "ken",
            &Method::POST,
            "/api/asks/park",
            br#"{"id":"abc","unpark":true}"#,
        );
        assert_eq!(e.verb, "ask.unparked");
        let e = entry(
            "ken",
            &Method::PUT,
            "/api/focus",
            br#"{"t":"status/inbox","base":"x","text":"long"}"#,
        );
        assert_eq!(
            (e.verb.as_str(), e.target.as_str(), &e.to),
            ("note.saved", "status/inbox", &Value::Null)
        );
    }

    #[test]
    fn a_notes_action_names_the_row_it_acts_on_and_where_it_goes() {
        let e = entry(
            "ken",
            &Method::POST,
            "/api/action/focus-move",
            br#"{"target":"- [ ] a","to":"work","confirm":true}"#,
        );
        assert_eq!(
            (e.verb.as_str(), e.target.as_str()),
            ("note.focus-moved", "- [ ] a")
        );
        assert_eq!(e.to, serde_json::json!({"to": "work"}));
    }

    #[test]
    fn an_encoded_name_reads_as_the_handler_reads_it() {
        let e = entry(
            "ken",
            &Method::POST,
            "/api/action/p%61rk",
            br#"{"target":"hub:agent-4","confirm":true}"#,
        );
        assert_eq!(
            (e.verb.as_str(), e.target.as_str()),
            ("session.parked", "hub:agent-4")
        );
        assert_eq!(decoded("a%2"), "a%2", "a cut escape is kept");
        assert_eq!(decoded("%E2%9C%93"), "\u{2713}");
    }

    #[test]
    fn what_was_sent_to_a_pane_is_kept_as_its_length() {
        let e = entry(
            "ken",
            &Method::POST,
            "/api/send",
            br#"{"t":"hub:agent-4","text":"hunter2","submit":true}"#,
        );
        assert_eq!(
            (e.verb.as_str(), e.target.as_str()),
            ("session.sent", "hub:agent-4")
        );
        assert_eq!(e.to, serde_json::json!({"submit": true, "chars": 7}));
        assert!(!serde_json::to_string(&e).unwrap().contains("hunter2"));
    }

    #[test]
    fn a_board_write_records_what_the_hub_records() {
        let e = entry(
            "ken",
            &Method::POST,
            "/api/board",
            br#"{"verb":"move","profile":"home","project":"demo","owner":"agent","raw":"- [ ] tidy","dest":"garden"}"#,
        );
        assert_eq!(
            (e.verb.as_str(), e.target.as_str()),
            ("board.moved", "demo - [ ] tidy")
        );
        assert_eq!(e.to["project"], "garden");
        let bad = entry("ken", &Method::POST, "/api/board", br#"{"verb":"nuke"}"#);
        assert_eq!(
            bad.verb, "POST /api/board",
            "a body it cannot read is still recorded"
        );
    }

    #[test]
    fn an_unnamed_route_is_still_recorded() {
        let e = entry("ken", &Method::DELETE, "/api/nothing", b"");
        assert_eq!(
            (e.verb.as_str(), e.actor.as_str()),
            ("DELETE /api/nothing", "ken")
        );
    }
}
