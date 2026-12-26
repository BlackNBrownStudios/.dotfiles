//! Sign in with Forgejo (OAuth2 authorization-code flow), or with a local sign-in key.
//!
//! The page can type into live agent sessions, so the LAN allowlist at the ingress is
//! not enough on its own. A signed-out visit is sent to Forgejo (on another host than the front
//! site, through the front: `Handoffs`); on return agent-web
//! exchanges the code for the user's login name, checks it against an allowlist, and
//! hands the browser an opaque session id. Sessions live in
//! `~/.config/agent-web/sessions.json` (0600) so a restart does not sign anyone out.
//!
//! The sign-in key (`login.key`, see `login_key`) is the way in that does not need Forgejo, so a
//! Forgejo outage does not lock the dashboard.
//!
//! The OAuth app's client id and secret are read from `~/.config/agent-web/oauth.json`.
//! The two Forgejo calls go through `curl`, with the secret on stdin rather than argv.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Mutex;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;

/// Each cookie is `__Host-`: the browser keeps it to the one host that set it (no `Domain`, `Path=/`,
/// `Secure`), so a session made on `ops.` is never sent to a sibling host, and a sibling cannot
/// plant one. Every `*.<domain>` host is same-site, so SameSite alone would not keep them apart.
pub const SESSION_COOKIE: &str = "__Host-agent_web";
pub const STATE_COOKIE: &str = "__Host-agent_web_state";
/// The page a Forgejo sign-in returns to, kept beside the state cookie for the same TTL.
pub const NEXT_COOKIE: &str = "__Host-agent_web_next";
/// The nonce a host sets as it sends a signed-out browser to the front site; its handoff code is
/// bound to it, so only the browser that asked can redeem the code.
pub const HANDOFF_COOKIE: &str = "__Host-agent_web_handoff";
pub const NEXT_MAX: usize = 512;
const SESSION_TTL_SECS: u64 = 90 * 24 * 3600;
const STATE_TTL_SECS: u64 = 600;
const DEFAULT_ALLOWED: &str = "kblack0610";

pub(crate) fn config_dir() -> PathBuf {
    hub_core::sites::agent_web_dir()
}

/// The unix second, as the session store counts it.
fn now() -> u64 {
    hub_core::jobs::now().max(0) as u64
}

pub fn random_hex(bytes: usize) -> Result<String> {
    let mut raw = vec![0u8; bytes];
    fs::File::open("/dev/urandom")?.read_exact(&mut raw)?;
    Ok(raw.iter().map(|b| format!("{b:02x}")).collect())
}

/// The home-screen widget's key (`widget.token` beside the sessions file, mode 600): it opens
/// `/widget.json` and the two push routes and nothing else. home-config's
/// ansible writes the same one on every lease host; this server only reads it, on each request, so a
/// change needs no restart. None when the file is missing or empty.
pub fn widget_token() -> Option<String> {
    read_token(&widget_token_path())
}

pub fn widget_token_path() -> PathBuf {
    config_dir().join("widget.token")
}

pub fn read_token(path: &std::path::Path) -> Option<String> {
    let t = fs::read_to_string(path).ok()?;
    let t = t.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// Writes `bytes` to `path`, mode 600, creating its directory (700) when missing. A new file
/// renamed over the old, so a reader sees the old content or the new, never half, and an old file
/// with looser bits does not keep them.
pub(crate) fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    let dir = path.parent().context("the path has no directory")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    // Its own temp name per write, so two writes at once never share one.
    let tmp = path.with_extension(format!("new.{}", random_hex(6)?));
    let wrote = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .and_then(|mut f| f.write_all(bytes))
        .and_then(|()| fs::rename(&tmp, path));
    if wrote.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    Ok(wrote?)
}

/// The sign-in key that does not depend on Forgejo (`login.key` beside the sessions file, mode
/// 600). Read on each request, so a rewrite rotates it and a delete turns the form off with no
/// restart. None when the file is missing or shorter than `KEY_MIN_LEN`.
pub fn login_key() -> Option<String> {
    usable_key(&fs::read_to_string(config_dir().join("login.key")).ok()?)
}

pub fn usable_key(text: &str) -> Option<String> {
    let t = text.trim();
    (t.len() >= KEY_MIN_LEN).then(|| t.to_string())
}

/// A key shorter than this is treated as no key (`openssl rand -hex 24` makes 48). There is no
/// lockout on wrong keys: a key this long cannot be guessed, and a lock any visitor could trip
/// would shut the owner out during the Forgejo outage this sign-in exists for.
const KEY_MIN_LEN: usize = 32;

/// Constant-time equality, so response timing does not leak a prefix of the secret.
pub fn matches(given: &str, secret: &str) -> bool {
    let (a, b) = (given.as_bytes(), secret.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The value of one cookie from a `Cookie` header.
pub fn cookie<'a>(header: Option<&'a str>, name: &str) -> Option<&'a str> {
    header?.split(';').find_map(|kv| {
        let (k, v) = kv.trim().split_once('=')?;
        (k == name).then_some(v)
    })
}

/// Lax, not Strict: the callback is a top-level navigation from Forgejo, and Strict
/// would drop the state cookie on exactly that request.
pub fn set_cookie(name: &str, value: &str, max_age: u64) -> String {
    format!("{name}={value}; HttpOnly; Secure; SameSite=Lax; Path=/; Max-Age={max_age}")
}

pub fn session_cookie(id: &str) -> String {
    set_cookie(SESSION_COOKIE, id, SESSION_TTL_SECS)
}

pub fn state_cookie(state: &str) -> String {
    set_cookie(STATE_COOKIE, state, STATE_TTL_SECS)
}

pub fn handoff_cookie(nonce: &str) -> String {
    set_cookie(HANDOFF_COOKIE, nonce, STATE_TTL_SECS)
}

pub fn next_cookie(next: &str) -> String {
    set_cookie(NEXT_COOKIE, next_path(Some(next)), STATE_TTL_SECS)
}

/// Where a sign-in sends the browser after it: `raw` when it is a path on this site, else `/`.
/// Only a path that starts with one `/` and holds URL-safe bytes passes, so `//host`, a scheme
/// (no `:`) and a backslash never leave the site, and what passes is safe as a cookie value, a
/// `Location` and, with `&` escaped, an HTML attribute. The sign-in routes themselves are refused
/// too, so a sign-in never lands on `/oauth/callback`'s "expired" page or starts over.
pub fn next_path(raw: Option<&str>) -> &str {
    match raw {
        Some(p)
            if p.len() <= NEXT_MAX
                && p.starts_with('/')
                && !p.starts_with("//")
                && !["/login", "/oauth/", "/logout"]
                    .iter()
                    .any(|r| p.starts_with(r))
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/-._~%?=&+".contains(&b)) =>
        {
            p
        }
        _ => "/",
    }
}

pub fn clear_cookie(name: &str) -> String {
    set_cookie(name, "", 0)
}

/// Percent-encode for a query string or form body (RFC 3986 unreserved set kept).
pub fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[derive(Deserialize)]
struct Credentials {
    client_id: String,
    client_secret: String,
}

pub struct OAuth {
    client_id: String,
    client_secret: String,
    forgejo: String,
    /// `AGENT_WEB_BASE_URL`: the address the widget's taps open and the one base when there is no
    /// site list. Under a list each request's own host builds its base (`sites`), and this one
    /// stays the widget's.
    base: String,
    allowed: Vec<String>,
    /// `AGENT_WEB_VIEWERS`: logins that may sign in to read, every write refused (`Role::Viewer`).
    viewers: Vec<String>,
}

/// What a session may do. A viewer reads (GET and HEAD) and signs out; every other request is a
/// 403 (main.rs `reads_only`). A login on both lists is `Full`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Full,
    Viewer,
}

impl OAuth {
    /// Reads `oauth.json` plus the required `AGENT_WEB_FORGEJO_URL` and
    /// `AGENT_WEB_BASE_URL`, and the optional `AGENT_WEB_ALLOWED_USERS` and `AGENT_WEB_VIEWERS` (comma
    /// separated; no viewers when unset).
    /// The URLs are env, not constants, because this source is public.
    pub fn load() -> Result<Self> {
        let path = config_dir().join("oauth.json");
        let raw = fs::read_to_string(&path).with_context(|| {
            format!(
                "no OAuth app credentials at {} (register one in Forgejo: Settings -> Applications)",
                path.display()
            )
        })?;
        let c: Credentials = serde_json::from_str(&raw).with_context(|| {
            format!(
                "{} is not {{client_id, client_secret}} JSON",
                path.display()
            )
        })?;
        let required = |k: &str| -> Result<String> {
            let v = std::env::var(k).with_context(|| format!("{k} is not set"))?;
            Ok(v.trim_end_matches('/').to_string())
        };
        let allowed =
            std::env::var("AGENT_WEB_ALLOWED_USERS").unwrap_or_else(|_| DEFAULT_ALLOWED.into());
        Ok(Self {
            client_id: c.client_id,
            client_secret: c.client_secret,
            forgejo: required("AGENT_WEB_FORGEJO_URL")?,
            base: required("AGENT_WEB_BASE_URL")?,
            allowed: parse_allowed(&allowed),
            viewers: parse_allowed(&std::env::var("AGENT_WEB_VIEWERS").unwrap_or_default()),
        })
    }

    /// An app for a test of the router: no Forgejo, `kblack0610` the one allowed login.
    #[cfg(test)]
    pub(crate) fn for_test(base: &str) -> Self {
        Self {
            client_id: "id".into(),
            client_secret: "secret".into(),
            forgejo: "https://forgejo.invalid".into(),
            base: base.into(),
            allowed: parse_allowed(DEFAULT_ALLOWED),
            viewers: Vec::new(),
        }
    }

    /// The login a key sign-in starts a session for: the first allowed user.
    pub fn key_user(&self) -> Option<&str> {
        self.allowed.first().map(String::as_str)
    }

    /// `AGENT_WEB_BASE_URL`, with no trailing slash.
    pub fn base(&self) -> &str {
        &self.base
    }

    /// The role a Forgejo sign-in by `login` gets: `Full` on `AGENT_WEB_ALLOWED_USERS`, else
    /// `Viewer` on `AGENT_WEB_VIEWERS`, else None (refused).
    pub fn role(&self, login: &str) -> Option<Role> {
        let on = |list: &[String]| list.iter().any(|a| a.eq_ignore_ascii_case(login));
        if on(&self.allowed) {
            Some(Role::Full)
        } else if on(&self.viewers) {
            Some(Role::Viewer)
        } else {
            None
        }
    }

    /// The callback of the site at `base`. Only the front site (or the one base with no site list)
    /// runs the Forgejo flow, so its callback is the one redirect URI the Forgejo app lists; every
    /// other host signs in through it (`Handoffs`).
    fn redirect_uri(base: &str) -> String {
        format!("{base}/oauth/callback")
    }

    /// The Forgejo URL that starts a sign-in to the site served at `base`.
    pub fn authorize_url(&self, base: &str, state: &str) -> String {
        format!(
            "{}/login/oauth/authorize?client_id={}&redirect_uri={}&response_type=code&state={}",
            self.forgejo,
            pct_encode(&self.client_id),
            pct_encode(&Self::redirect_uri(base)),
            pct_encode(state)
        )
    }

    /// Trade the authorization code for the signed-in user's Forgejo login name.
    pub async fn login_for_code(&self, base: &str, code: &str) -> Result<String> {
        let body = format!(
            "client_id={}&client_secret={}&code={}&grant_type=authorization_code&redirect_uri={}",
            pct_encode(&self.client_id),
            pct_encode(&self.client_secret),
            pct_encode(code),
            pct_encode(&Self::redirect_uri(base))
        );
        let reply = curl(&format!(
            "url = \"{}/login/oauth/access_token\"\nheader = \"Accept: application/json\"\ndata = \"{body}\"\n",
            self.forgejo
        ))
        .await?;
        let access = reply
            .get("access_token")
            .and_then(|v| v.as_str())
            .context("Forgejo returned no access token")?
            .to_string();
        let user = curl(&format!(
            "url = \"{}/api/v1/user\"\nheader = \"Authorization: Bearer {access}\"\n",
            self.forgejo
        ))
        .await?;
        user.get("login")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .context("Forgejo returned no login name")
    }
}

fn parse_allowed(list: &str) -> Vec<String> {
    list.split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Run curl with its config on stdin (keeps secrets out of argv) and parse the JSON reply.
async fn curl(config: &str) -> Result<serde_json::Value> {
    let mut child = tokio::process::Command::new("curl")
        .args(["-sS", "--fail-with-body", "--max-time", "15", "-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not run curl")?;
    child
        .stdin
        .take()
        .context("curl has no stdin")?
        .write_all(config.as_bytes())
        .await?;
    let out = child.wait_with_output().await?;
    if !out.status.success() {
        bail!(
            "Forgejo request failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    serde_json::from_slice(&out.stdout).context("Forgejo reply was not JSON")
}

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    user: String,
    expires: u64,
    /// The front site's session this one was handed out from (`Handoffs`): one browser's sessions
    /// on every host share it, so signing out on any host signs that browser out on all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    /// A read-only session (`Role::Viewer`). Absent in a session stored before roles, all of
    /// which were full.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    viewer: bool,
}

pub struct Sessions {
    path: PathBuf,
    map: Mutex<HashMap<String, Entry>>,
}

impl Sessions {
    pub fn load() -> Self {
        Self::at(config_dir().join("sessions.json"))
    }

    pub(crate) fn at(path: PathBuf) -> Self {
        let map = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            map: Mutex::new(map),
        }
    }

    pub fn create(&self, user: &str, role: Role) -> Result<String> {
        self.insert(user, Some(role), None)
    }

    /// A session for `user` handed out from the front site's session `from`, with its role. It
    /// ends when that one does, and a `from` that has already ended starts none.
    pub fn create_from(&self, user: &str, from: &str) -> Result<String> {
        self.insert(user, None, Some(from))
    }

    /// `role` is None only with a `from`, whose role the new session takes.
    fn insert(&self, user: &str, role: Option<Role>, from: Option<&str>) -> Result<String> {
        let id = random_hex(32)?;
        let mut map = self.held();
        let t = now();
        map.retain(|_, e| e.expires > t);
        let mut expires = t + SESSION_TTL_SECS;
        let mut viewer = role == Some(Role::Viewer);
        if let Some(f) = from {
            let Some(root) = map.get(f) else {
                anyhow::bail!("the front session it came from has ended");
            };
            expires = expires.min(root.expires);
            viewer = root.viewer;
        }
        map.insert(
            id.clone(),
            Entry {
                user: user.to_string(),
                expires,
                from: from.map(str::to_string),
                viewer,
            },
        );
        self.save(&map)?;
        Ok(id)
    }

    pub fn user(&self, id: &str) -> Option<String> {
        self.get(id).map(|(user, _)| user)
    }

    /// The user and role of the live session `id`.
    pub fn get(&self, id: &str) -> Option<(String, Role)> {
        let map = self.held();
        map.get(id).filter(|e| e.expires > now()).map(|e| {
            let role = if e.viewer { Role::Viewer } else { Role::Full };
            (e.user.clone(), role)
        })
    }

    /// Ends the browser's sign-in on every host: the session `id`, the front session it was
    /// handed out from, and every other session handed out from that one.
    pub fn revoke(&self, id: &str) {
        let mut map = self.held();
        let Some(root) = map
            .get(id)
            .map(|e| e.from.clone().unwrap_or_else(|| id.to_string()))
        else {
            return;
        };
        map.retain(|k, e| *k != root && e.from.as_deref() != Some(root.as_str()));
        let _ = self.save(&map);
    }

    /// The map, even after a request panicked holding it: each change to it is one insert, retain
    /// or remove, so it is whole, and without this every later sign-in check would panic too.
    fn held(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn save(&self, map: &HashMap<String, Entry>) -> Result<()> {
        write_private(&self.path, serde_json::to_string(map)?.as_bytes())
    }
}

/// How long a handoff code lives: one redirect from the front site to the host it names.
const HANDOFF_TTL_SECS: u64 = 60; // mechanism: covers one redirect; a longer life only widens a replay

struct Handoff {
    site: String,
    nonce: String,
    user: String,
    from: String,
    expires: u64,
}

/// One-time codes that carry a sign-in from the front site to another host. The front, signed in,
/// mints one bound to the target site and to the nonce that host set in the browser
/// ([`HANDOFF_COOKIE`]), and redirects there; the target redeems it once, within
/// `HANDOFF_TTL_SECS`, from that browser only, and sets its own host-only cookie. One process serves every host, so the
/// codes live in memory: a restart between the two redirects costs one more click.
#[derive(Default)]
pub struct Handoffs {
    map: Mutex<HashMap<String, Handoff>>,
}

impl Handoffs {
    /// A code for `user`, from the front session `from`, that only site `site` can redeem, and
    /// only with `nonce`.
    pub fn mint(&self, site: &str, nonce: &str, user: &str, from: &str) -> Result<String> {
        let code = random_hex(32)?;
        let mut map = self
            .map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let t = now();
        map.retain(|_, h| h.expires > t);
        map.insert(
            code.clone(),
            Handoff {
                site: site.to_string(),
                nonce: nonce.to_string(),
                user: user.to_string(),
                from: from.to_string(),
                expires: t + HANDOFF_TTL_SECS,
            },
        );
        Ok(code)
    }

    /// The user and front session of `code`, if site `site` may redeem it now with `nonce`. A code
    /// is gone after its first try, right or wrong.
    pub fn redeem(&self, code: &str, site: &str, nonce: &str) -> Option<(String, String)> {
        let h = self
            .map
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(code)?;
        (h.site == site && matches(nonce, &h.nonce) && h.expires > now())
            .then_some((h.user, h.from))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_that_panicked_holding_the_sessions_does_not_lock_out_the_rest() {
        let dir = std::env::temp_dir().join(format!("agent-web-auth-{}", random_hex(6).unwrap()));
        let s = std::sync::Arc::new(Sessions::at(dir.join("sessions.json")));
        let held = s.clone();
        let _ = std::thread::spawn(move || {
            let _g = held.map.lock().unwrap();
            panic!("a request panicked holding the lock");
        })
        .join();
        assert_eq!(s.user("nope"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_handoff_code_is_single_use_for_its_own_site_and_browser_and_expires() {
        let h = Handoffs::default();
        let c = h.mint("ops", "n1", "alice", "front-1").unwrap();
        assert_eq!(
            h.redeem(&c, "ops", "n1"),
            Some(("alice".into(), "front-1".into()))
        );
        assert_eq!(h.redeem(&c, "ops", "n1"), None, "a reused code");
        // A code is refused on another site or from another browser, and is spent by the try.
        for (site, nonce) in [("ops", "n1"), ("work", "n2"), ("work", "")] {
            let c = h.mint("work", "n1", "alice", "front-1").unwrap();
            assert_eq!(h.redeem(&c, site, nonce), None, "{site} {nonce}");
            assert_eq!(h.redeem(&c, "work", "n1"), None, "spent by {site} {nonce}");
        }
        let c = h.mint("ops", "n1", "alice", "front-1").unwrap();
        h.map.lock().unwrap().get_mut(&c).unwrap().expires = 1;
        assert_eq!(h.redeem(&c, "ops", "n1"), None, "an expired code");
        assert_eq!(h.redeem("nope", "ops", "n1"), None);
    }

    #[test]
    fn a_handed_session_ends_with_the_front_one_and_none_starts_from_an_ended_one() {
        let dir = std::env::temp_dir().join(format!("agent-web-test-{}", random_hex(6).unwrap()));
        let s = Sessions::at(dir.join("sessions.json"));
        let front = s.create("alice", Role::Full).unwrap();
        s.map.lock().unwrap().get_mut(&front).unwrap().expires = now() + 5;
        let ops = s.create_from("alice", &front).unwrap();
        assert_eq!(s.map.lock().unwrap()[&ops].expires, now() + 5);
        s.revoke(&front);
        assert!(s.create_from("alice", &front).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn signing_out_on_one_host_ends_that_browsers_sessions_on_every_host_only() {
        let dir = std::env::temp_dir().join(format!("agent-web-test-{}", random_hex(6).unwrap()));
        let s = Sessions::at(dir.join("sessions.json"));
        let front = s.create("alice", Role::Full).unwrap();
        let ops = s.create_from("alice", &front).unwrap();
        let work = s.create_from("alice", &front).unwrap();
        let phone = s.create("alice", Role::Full).unwrap();
        let phone_ops = s.create_from("alice", &phone).unwrap();
        s.revoke(&ops);
        for gone in [&front, &ops, &work] {
            assert_eq!(s.user(gone), None);
        }
        // Another browser's sign-in is its own.
        for kept in [&phone, &phone_ops] {
            assert_eq!(s.user(kept).as_deref(), Some("alice"));
        }
        s.revoke(&phone);
        assert_eq!(s.user(&phone_ops), None);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_private_file_is_0600_in_a_0700_dir_and_a_looser_old_one_is_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let top = std::env::temp_dir().join(format!("agent-web-auth-{}", random_hex(6).unwrap()));
        let (dir, file) = (top.join("agent-web"), top.join("agent-web/f.json"));
        let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        write_private(&file, b"one").unwrap();
        assert_eq!((mode(&dir), mode(&file)), (0o700, 0o600));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&file, b"two").unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"two");
        assert_eq!(mode(&file), 0o600);
        let _ = fs::remove_dir_all(top);
    }

    #[test]
    fn private_writes_at_once_all_succeed_and_leave_one_whole_file() {
        let dir = std::env::temp_dir().join(format!("agent-web-auth-{}", random_hex(6).unwrap()));
        let file = dir.join("f.json");
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| write_private(&file, &[b'x'; 48]).unwrap());
            }
        });
        assert_eq!(fs::read(&file).unwrap(), [b'x'; 48]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn next_path_keeps_a_path_on_this_site_and_sends_anything_else_home() {
        for keep in ["/widget/setup", "/", "/?next=%2Fx&y=1", "/a-b_c.d~e+f"] {
            assert_eq!(next_path(Some(keep)), keep);
        }
        let long = format!("/{}", "a".repeat(NEXT_MAX));
        for bad in [
            None,
            Some(""),
            Some("widget/setup"),
            Some("//evil.com"),
            Some("https://evil.com"),
            Some("javascript:alert(1)"),
            Some("/\\evil.com"),
            Some("/a\r\nSet-Cookie: x=1"),
            Some("/a\"b"),
            Some("/a;b"),
            Some("/a b"),
            Some("/login?next=/x"),
            Some("/oauth/callback?state=a"),
            Some("/logout"),
            Some(long.as_str()),
        ] {
            assert_eq!(next_path(bad), "/", "{bad:?}");
        }
    }

    #[test]
    fn the_next_cookie_holds_only_a_checked_path() {
        assert!(next_cookie("/widget/setup").starts_with("__Host-agent_web_next=/widget/setup;"));
        assert!(next_cookie("//evil.com").starts_with("__Host-agent_web_next=/;"));
    }

    fn oauth() -> OAuth {
        OAuth {
            client_id: "id-1".into(),
            client_secret: "s3cret".into(),
            forgejo: "https://git.example".into(),
            base: "https://agents.example".into(),
            allowed: parse_allowed("alice, Bob ,"),
            viewers: parse_allowed("carol, alice"),
        }
    }

    #[test]
    fn compares_secrets() {
        assert!(matches("abc", "abc"));
        assert!(!matches("abd", "abc"));
        assert!(!matches("ab", "abc"));
        assert!(!matches("", "abc"));
    }

    #[test]
    fn reads_one_cookie_by_exact_name() {
        assert_eq!(
            cookie(Some("a=1; __Host-agent_web=tok; b=2"), SESSION_COOKIE),
            Some("tok")
        );
        assert_eq!(
            cookie(Some("__Host-agent_web_state=x"), SESSION_COOKIE),
            None
        );
        assert_eq!(cookie(None, SESSION_COOKIE), None);
    }

    #[test]
    fn encodes_reserved_characters() {
        assert_eq!(pct_encode("a b/c:d"), "a%20b%2Fc%3Ad");
        assert_eq!(pct_encode("Az09-_.~"), "Az09-_.~");
    }

    #[test]
    fn authorize_url_carries_state_and_callback() {
        let u = oauth().authorize_url("https://agents.example", "st8");
        assert!(u.starts_with("https://git.example/login/oauth/authorize?client_id=id-1"));
        assert!(u.contains("redirect_uri=https%3A%2F%2Fagents.example%2Foauth%2Fcallback"));
        assert!(u.ends_with("&state=st8"));
    }

    #[test]
    fn allowlist_ignores_case_and_blanks_and_the_full_list_wins() {
        let o = oauth();
        assert_eq!(o.role("ALICE"), Some(Role::Full), "on both lists");
        assert_eq!(o.role("bob"), Some(Role::Full));
        assert_eq!(o.role("Carol"), Some(Role::Viewer));
        assert_eq!(o.role("mallory"), None);
        assert_eq!(o.role(""), None);
    }

    #[test]
    fn a_viewer_session_persists_and_a_handed_one_takes_the_front_ones_role() {
        let dir = std::env::temp_dir().join(format!("agent-web-test-{}", random_hex(6).unwrap()));
        let path = dir.join("sessions.json");
        let s = Sessions::at(path.clone());
        let front = s.create("carol", Role::Viewer).unwrap();
        let ops = s.create_from("carol", &front).unwrap();
        let full = s.create("alice", Role::Full).unwrap();
        let reloaded = Sessions::at(path);
        assert_eq!(reloaded.get(&front), Some(("carol".into(), Role::Viewer)));
        assert_eq!(reloaded.get(&ops), Some(("carol".into(), Role::Viewer)));
        assert_eq!(reloaded.get(&full), Some(("alice".into(), Role::Full)));
        // A session stored before roles has no `viewer` key, and is full.
        let old = Sessions::at(dir.join("old.json"));
        fs::write(&old.path, r#"{"x":{"user":"alice","expires":99999999999}}"#).unwrap();
        assert_eq!(
            Sessions::at(old.path.clone()).get("x"),
            Some(("alice".into(), Role::Full))
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn key_user_is_the_first_allowed_login() {
        assert_eq!(oauth().key_user(), Some("alice"));
    }

    #[test]
    fn a_short_or_blank_key_is_no_key() {
        assert_eq!(usable_key(""), None);
        assert_eq!(usable_key("  \n"), None);
        assert_eq!(usable_key("short"), None);
        let k = "a".repeat(KEY_MIN_LEN);
        assert_eq!(usable_key(&format!("{k}\n")), Some(k));
    }

    #[test]
    fn sessions_persist_expire_and_revoke() {
        let dir = std::env::temp_dir().join(format!("agent-web-test-{}", random_hex(6).unwrap()));
        let path = dir.join("sessions.json");
        let s = Sessions::at(path.clone());
        let id = s.create("alice", Role::Full).unwrap();
        assert_eq!(s.user(&id).as_deref(), Some("alice"));
        assert_eq!(s.user("nope"), None);

        let reloaded = Sessions::at(path.clone());
        assert_eq!(reloaded.user(&id).as_deref(), Some("alice"));

        reloaded.map.lock().unwrap().get_mut(&id).unwrap().expires = 1;
        assert_eq!(reloaded.user(&id), None);

        s.revoke(&id);
        assert_eq!(s.user(&id), None);
        let _ = fs::remove_dir_all(dir);
    }
}
