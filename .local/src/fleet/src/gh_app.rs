//! gh-app: installation tokens of the fleet's GitHub App, for the gh wrapper's read-only calls. Every
//! agent account is the same GitHub user and shares one 5000/h REST budget; each App installation has
//! its own, so reads moved there stop starving pushes and merges.
//!
//!   gh-app token <owner>   a token for <owner>'s installation, minted or cached. Exit 2: off (no
//!                          config), no installation, or one on selected repos only; 1: mint failed.
//!   gh-app status          the config, each installation, and its token's REST calls left.
//!
//! Config: GH_APP_CONFIG (~/.config/gh-app/fleet.env) sets GH_APP_ID and GH_APP_KEY_FILE, as
//! `KEY=value` lines ($HOME and ~ expanded). Without it gh runs on the human's token as before. Setup:
//! docs/operations/github-app.md. The JWT is signed by `openssl dgst`, and the JWT and tokens reach
//! curl in its stdin config, never argv.

use crate::deploy::home;
use std::fs::DirBuilder;
use std::io::Write;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use agent_core::files::written_ago;
use fleet_base::clock::now;

const TOKEN_REUSE_S: i64 = 3000; // mechanism: a token lives 3600 s; leave 10 min for the call that takes it
const INSTALLS_TTL_S: i64 = 3600; // mechanism: installs change by hand, rarely; an hour-old list costs one refused mint
const FAIL_BACKOFF_S: i64 = 300; // mechanism: after a failed mint, reads go straight to the user instead of waiting on curl

/// Why a token is not handed out: off (exit 2, an optional reason) or a failure (exit 1).
enum No {
    Off(Option<String>),
    Fail(String),
}

impl No {
    fn code(&self) -> i32 {
        match self {
            No::Off(_) => 2,
            No::Fail(_) => 1,
        }
    }
    fn said(&self) -> Option<String> {
        match self {
            No::Off(m) => m.as_ref().map(|m| format!("gh-app: {m}")),
            No::Fail(m) => Some(format!("gh-app: {m}")),
        }
    }
}

struct App {
    config: PathBuf,
    cache: PathBuf,
    api: String,
    id: String,
    key: String,
}

/// `$NAME`, `${NAME}` and a leading `~` in a config value, as sourcing it expanded them.
fn expand(v: &str) -> String {
    let v = match v.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => format!("{}{rest}", home()),
        _ => v.to_string(),
    };
    let (mut out, b) = (String::new(), v.as_bytes());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'$' {
            let (start, braced) = if b.get(i + 1) == Some(&b'{') {
                (i + 2, true)
            } else {
                (i + 1, false)
            };
            let end = start
                + b[start..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphanumeric() || **c == b'_')
                    .count();
            if end > start && (!braced || b.get(end) == Some(&b'}')) {
                out.push_str(&fleet_base::var(&v[start..end]));
                i = end + usize::from(braced);
                continue;
            }
        }
        // Up to the next `$` byte, as a slice: `$` is ASCII, so it and `i` are char boundaries.
        let next = b[i + 1..]
            .iter()
            .position(|&c| c == b'$')
            .map_or(b.len(), |n| i + 1 + n);
        out.push_str(&v[i..next]);
        i = next;
    }
    out
}

/// The value of `key` in a `KEY=value` config, quotes stripped and expanded; the last one wins.
fn conf_value(text: &str, key: &str) -> Option<String> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let l = l.strip_prefix("export ").unwrap_or(l);
            let v = l.strip_prefix(key)?.strip_prefix('=')?;
            let v = v.split(" #").next().unwrap_or(v).trim();
            Some(match v.as_bytes() {
                [b'\'', .., b'\''] if v.len() >= 2 => v[1..v.len() - 1].to_string(),
                [b'"', .., b'"'] if v.len() >= 2 => expand(&v[1..v.len() - 1]),
                _ => expand(v),
            })
        })
        .next_back()
}

/// Base64url with no padding, as `openssl base64 -A | tr '+/' '-_' | tr -d '='`.
fn b64url(bytes: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16)
            | (u32::from(*c.get(1).unwrap_or(&0)) << 8)
            | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..=c.len() {
            out.push(A[((n >> (18 - 6 * k)) & 63) as usize] as char);
        }
    }
    out
}

impl App {
    fn from_env() -> App {
        let xdg = fleet_base::var_or("XDG_CACHE_HOME", &format!("{}/.cache", home()));
        App {
            config: PathBuf::from(fleet_base::var_or(
                "GH_APP_CONFIG",
                &format!("{}/.config/gh-app/fleet.env", home()),
            )),
            cache: PathBuf::from(fleet_base::var_or("GH_APP_CACHE", &format!("{xdg}/gh-app"))),
            api: fleet_base::var_or("GH_APP_API", "https://api.github.com"),
            id: String::new(),
            key: String::new(),
        }
    }

    /// A failure, marked in the cache so reads skip the App for FAIL_BACKOFF_S.
    fn fail(&self, msg: String) -> No {
        if self.cache.is_dir() {
            let _ = std::fs::write(self.cache.join("failed"), "");
        }
        No::Fail(msg)
    }

    fn load_config(&mut self) -> Result<(), No> {
        let Ok(text) = std::fs::read_to_string(&self.config) else {
            return Err(No::Off(None));
        };
        self.id = conf_value(&text, "GH_APP_ID").unwrap_or_default();
        self.key = conf_value(&text, "GH_APP_KEY_FILE").unwrap_or_default();
        if self.id.is_empty() || self.key.is_empty() || std::fs::File::open(&self.key).is_err() {
            return Err(self.fail(format!(
                "{} must set GH_APP_ID and a readable GH_APP_KEY_FILE",
                self.config.display()
            )));
        }
        let _ = DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.cache);
        Ok(())
    }

    /// The App's own credential, valid 9 minutes (GitHub allows 10; iat is backdated for skew).
    fn jwt(&self) -> Result<String, No> {
        let t = now();
        let head = b64url(br#"{"alg":"RS256","typ":"JWT"}"#);
        let body = b64url(
            format!(
                r#"{{"iat":{},"exp":{},"iss":"{}"}}"#,
                t - 60,
                t + 540,
                self.id
            )
            .as_bytes(),
        );
        let signed = format!("{head}.{body}");
        let mut cmd = Command::new("openssl");
        cmd.args(["dgst", "-sha256", "-sign", &self.key, "-binary"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let sig = fleet_base::spawn(&mut cmd).ok().and_then(|mut c| {
            let _ = c.stdin.take()?.write_all(signed.as_bytes());
            let o = c.wait_with_output().ok()?;
            (o.status.success() && !o.stdout.is_empty()).then_some(o.stdout)
        });
        match sig {
            Some(s) => Ok(format!("{signed}.{}", b64url(&s))),
            None => Err(self.fail(format!("signing with {} failed", self.key))),
        }
    }

    /// One GitHub API call, the body on success; the credential goes in curl's stdin config.
    fn api(&self, method: &str, path: &str, scheme: &str, cred: &str) -> Option<String> {
        let mut cmd = Command::new("curl");
        cmd.args(["-fsS", "--max-time", "15", "-X", method, "-K", "-"])
            .args(["-H", "Accept: application/vnd.github+json"])
            .args(["-H", "X-GitHub-Api-Version: 2022-11-28"])
            .arg(format!("{}{path}", self.api))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut c = fleet_base::spawn(&mut cmd).ok()?;
        let config = format!("header = \"Authorization: {scheme} {cred}\"\n");
        let _ = c.stdin.take()?.write_all(config.as_bytes());
        let o = c.wait_with_output().ok()?;
        o.status
            .success()
            .then(|| String::from_utf8_lossy(&o.stdout).into_owned())
    }

    /// `(login lowercased, installation id)` of each installation, from the cache when fresh.
    fn installs(&self) -> Result<Vec<(String, String)>, No> {
        let f = self.cache.join("installations");
        let fresh =
            agent_core::files::nonempty(&f) && written_ago(&f).is_some_and(|a| a < INSTALLS_TTL_S);
        let text = if fresh {
            std::fs::read_to_string(&f).unwrap_or_default()
        } else {
            let listed = self
                .api(
                    "GET",
                    "/app/installations?per_page=100",
                    "Bearer",
                    &self.jwt()?,
                )
                .and_then(|b| fleet_base::json::parse(&b))
                .filter(|v| matches!(v, fleet_base::json::Value::Arr(_)));
            let Some(list) = listed else {
                return Err(self.fail(format!("listing installations failed (App id {})", self.id)));
            };
            let text: String = list
                .items()
                .iter()
                .map(|i| {
                    format!(
                        "{} {}\n",
                        i.at("account").at("login").text().to_ascii_lowercase(),
                        i.at("id").text()
                    )
                })
                .collect();
            let _ = agent_core::files::replace_private(&f, text.as_bytes());
            text
        };
        Ok(text
            .lines()
            .filter_map(|l| {
                l.split_once(' ')
                    .map(|(a, b)| (a.to_string(), b.trim().to_string()))
            })
            .collect())
    }

    fn token(&mut self, owner: &str) -> Result<String, No> {
        let owner = owner.to_lowercase();
        self.load_config()?;
        let failed = self.cache.join("failed");
        if failed.is_file() && written_ago(&failed).is_some_and(|a| a < FAIL_BACKOFF_S) {
            return Err(No::Fail(format!(
                "a mint failed under {FAIL_BACKOFF_S}s ago; gh-app status retries now"
            )));
        }
        let f = self.cache.join(format!("token-{owner}"));
        if agent_core::files::nonempty(&f) && written_ago(&f).is_some_and(|a| a < TOKEN_REUSE_S) {
            let text = std::fs::read_to_string(&f).unwrap_or_default();
            let mut w = text.split_whitespace();
            let (sel, tok) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
            return if sel == "all" {
                Ok(tok.to_string())
            } else {
                Err(No::Off(None))
            };
        }
        let Some(id) = self
            .installs()?
            .into_iter()
            .find(|(l, _)| *l == owner)
            .map(|(_, id)| id)
        else {
            return Err(No::Off(None));
        };
        let reply = self
            .api(
                "POST",
                &format!("/app/installations/{id}/access_tokens"),
                "Bearer",
                &self.jwt()?,
            )
            .ok_or_else(|| {
                self.fail(format!(
                    "minting a token for {owner} (installation {id}) failed"
                ))
            })?;
        let v = fleet_base::json::parse(&reply).unwrap_or_default();
        let (sel, tok) = (v.at("repository_selection").text(), v.at("token").text());
        if tok.is_empty() || tok == "null" {
            return Err(self.fail(format!("GitHub returned no token for {owner}")));
        }
        let _ = agent_core::files::replace_private(&f, format!("{sel} {tok}\n").as_bytes());
        // A selected-repos install would 404 every other repo of the owner: reads stay on the user.
        if sel != "all" {
            return Err(No::Off(Some(format!(
                "{owner}'s installation covers selected repos only; install it on all"
            ))));
        }
        Ok(tok)
    }

    fn status(&mut self) -> i32 {
        if !self.config.is_file() {
            println!(
                "off: no {} (docs/operations/github-app.md)",
                self.config.display()
            );
            return 0;
        }
        if let Err(no) = self.load_config() {
            return said(no);
        }
        let _ = std::fs::remove_file(self.cache.join("failed"));
        println!("app {}, key {}", self.id, self.key);
        let installs = match self.installs() {
            Ok(i) => i,
            Err(no) => return said(no),
        };
        for (login, id) in installs {
            match self.token(&login) {
                Ok(tok) => {
                    let left = self
                        .api("GET", "/rate_limit", "token", &tok)
                        .and_then(|b| fleet_base::json::parse(&b))
                        .map(|v| {
                            let core = v.at("resources").at("core");
                            format!(
                                "{}/{} REST calls left",
                                core.at("remaining").text(),
                                core.at("limit").text()
                            )
                        })
                        .unwrap_or_else(|| "rate limit unreadable".into());
                    println!("{login} (installation {id}): {left}");
                }
                Err(no) => {
                    let why = no.said().unwrap_or_else(|| "off".into());
                    println!("{login} (installation {id}): no token: {why}");
                }
            }
        }
        0
    }
}

/// `no`'s reason on stderr, and its exit code.
fn said(no: No) -> i32 {
    if let Some(m) = no.said() {
        eprintln!("{m}");
    }
    no.code()
}

pub fn main(args: &[String]) -> i32 {
    let mut app = App::from_env();
    match (args.first().map(String::as_str), args.get(1)) {
        (Some("token"), Some(owner)) if !owner.is_empty() => match app.token(owner) {
            Ok(tok) => {
                println!("{tok}");
                0
            }
            Err(no) => said(no),
        },
        (Some("token"), _) => {
            eprintln!("gh-app: usage: gh-app token <owner>");
            1
        }
        (Some("status"), _) => app.status(),
        _ => {
            eprintln!("usage: gh-app token <owner> | gh-app status");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::conf_value;

    #[test]
    fn a_non_ascii_value_keeps_its_chars() {
        let text = "GH_APP_KEY_FILE=\"/k/cl\u{e9}s/app.pem\"\nGH_APP_ID=a$-\u{e9}\u{4e2d}";
        assert_eq!(
            conf_value(text, "GH_APP_KEY_FILE").as_deref(),
            Some("/k/cl\u{e9}s/app.pem")
        );
        assert_eq!(
            conf_value(text, "GH_APP_ID").as_deref(),
            Some("a$-\u{e9}\u{4e2d}")
        );
    }

    #[test]
    fn a_leading_or_after_var_non_ascii_char_does_not_panic() {
        assert_eq!(super::expand("\u{e9}/k"), "\u{e9}/k");
        let home = fleet_base::var("HOME");
        assert_eq!(super::expand("${HOME}\u{e9}"), format!("{home}\u{e9}"));
        assert_eq!(super::expand("$HOME\u{e9}"), format!("{home}\u{e9}"));
    }
}
