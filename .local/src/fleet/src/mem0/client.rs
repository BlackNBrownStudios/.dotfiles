//! The mem0 server: where it is, the credentials it takes, and one function per call.
//!
//! The endpoint, the user and the secret's path are private, so they stay out of this public repo, in
//! `~/.config/agentctl/mem0.env` (`$MEM0_ENV` names another), one plain assignment each:
//! `MEM0_BASE_URL`, `MEM0_USER_ID`, and `MEM0_SECRET`, the sops file that holds `MEM0_API_KEY` and, for
//! the public host, the Cloudflare Access pair `CF_ACCESS_CLIENT_ID` and `CF_ACCESS_CLIENT_SECRET`.
//! A name already exported wins over its file, one by one; a process that holds the key and the pair
//! never runs sops.

use std::io::Write;
use std::process::{Command, Stdio};

use fleet_base::json::{self, text, Value};

const KEY: &str = "MEM0_API_KEY";
const ACCESS_ID: &str = "CF_ACCESS_CLIENT_ID";
const ACCESS_SECRET: &str = "CF_ACCESS_CLIENT_SECRET";

/// A read's own limit in seconds, and how often it is sent in all (`MEM0_TIMEOUT`, `MEM0_TRIES`).
const READ_SECS: &str = "8"; // mechanism: a guard on one external call
const READ_TRIES: u32 = 3; // mechanism: the default of MEM0_TRIES, a guard on one external call
/// A write's limit: storing embeds the text.
const WRITE_SECS: &str = "30"; // mechanism: a guard on one external call
/// The longest pause between two sends of a read, whatever Retry-After asks.
const MAX_WAIT: u64 = 5; // limit(load): a busy server gets a pause, and a caller waits on this read

/// Where the server is and who asks.
pub struct Config {
    base_url: String,
    user: String,
    pub secret: String,
}

impl Config {
    pub fn load() -> Result<Config, String> {
        let file = fleet_base::env_set("MEM0_ENV").unwrap_or_else(|| {
            let home = agent_core::session::home();
            home.join(".config/agentctl/mem0.env")
                .to_string_lossy()
                .into_owned()
        });
        let text =
            std::fs::read_to_string(&file).map_err(|_| format!("no mem0 config at {file}"))?;
        let set = agent_core::conf::read(&text, &fleet_base::env_set).set;
        let value = |name: &str| -> Result<String, String> {
            if let Some(v) = fleet_base::env_set(name) {
                return Ok(v);
            }
            match set.iter().rev().find(|a| a.key == name) {
                Some(a) => match &a.unread {
                    Some(why) => Err(format!("{file}: {name}: {why}")),
                    None => Ok(a.value.clone()),
                },
                None => Ok(String::new()),
            }
        };
        let c = Config {
            base_url: value("MEM0_BASE_URL")?,
            user: value("MEM0_USER_ID")?,
            secret: value("MEM0_SECRET")?,
        };
        if [&c.base_url, &c.user, &c.secret]
            .iter()
            .any(|v| v.is_empty())
        {
            return Err(format!(
                "{file} needs MEM0_BASE_URL, MEM0_USER_ID and MEM0_SECRET"
            ));
        }
        Ok(c)
    }
}

/// The client key, and the Access pair when both halves are known: the public host sits behind Access
/// and needs it, and the LAN host ignores the headers. No Debug, so no message can print one.
pub struct Credentials {
    key: String,
    access: Option<(String, String)>,
}

impl Credentials {
    /// Each from the environment, else from the sops file `secret`, decrypted at most once.
    pub fn read(secret: &str) -> Result<Credentials, String> {
        let held = [KEY, ACCESS_ID, ACCESS_SECRET].map(fleet_base::env_set);
        let file = if held.iter().all(Option::is_some) {
            String::new()
        } else {
            // sops stays quiet: a missing age key and a wrong path both read as no value
            fleet_base::stdout_of(Command::new("sops").args(["-d", secret])).unwrap_or_default()
        };
        let source = match held[0] {
            Some(_) => format!("the exported {KEY}"),
            None => secret.to_string(),
        };
        let [key, id, sec] = held;
        let from = |v: Option<String>, name| v.or_else(|| field(&file, name)).unwrap_or_default();
        let (key, id, sec) = (
            from(key, KEY),
            from(id, ACCESS_ID),
            from(sec, ACCESS_SECRET),
        );
        // Only a key that looks like one passes, so a partial read never comes back as a silent 401.
        if !key.starts_with("m0sk_") {
            return Err(format!("no mem0 key could be read from {source}"));
        }
        let access = (!id.is_empty() && !sec.is_empty()).then_some((id, sec));
        Ok(Credentials { key, access })
    }

    /// The curl config with the headers, which goes to curl on stdin. None when a value holds a
    /// character that would end its line early and let the rest read as another option.
    fn curl_config(&self) -> Option<String> {
        let mut headers = vec![("X-API-Key", &self.key)];
        if let Some((id, sec)) = &self.access {
            headers.push(("CF-Access-Client-Id", id));
            headers.push(("CF-Access-Client-Secret", sec));
        }
        let bad = |c: char| c == '"' || c == '\\' || c.is_control();
        headers
            .iter()
            .map(|(name, v)| (!v.contains(bad)).then(|| format!("header = \"{name}: {v}\"\n")))
            .collect()
    }
}

/// The value of a `NAME: value` line of decrypted YAML, its quotes dropped.
fn field(yaml: &str, name: &str) -> Option<String> {
    yaml.lines().find_map(|l| {
        let mut words = l.split_whitespace();
        let key = words.next()?.strip_suffix(':')?;
        (key == name)
            .then(|| words.next())?
            .map(|v| v.replace('"', ""))
    })
}

/// curl's answer: the status (`000` when none came), Retry-After's text, and the body.
struct Answer {
    code: String,
    wait: String,
    body: String,
}

/// The pause before send number `sent + 1`: Retry-After's seconds, else 1, 2, 4..., at most MAX_WAIT.
fn pause(retry_after: &str, sent: u32) -> u64 {
    let asked = retry_after.parse::<u64>().ok();
    asked.unwrap_or(1 << (sent - 1).min(8)).min(MAX_WAIT)
}

/// `8-4-4-4-12` lower-case hex. An empty id would turn a DELETE of one memory into a call on all of
/// them.
fn is_id(id: &str) -> bool {
    let parts: Vec<&str> = id.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .concat()
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub struct Client {
    config: Config,
    credentials: Credentials,
}

impl Client {
    pub fn new(credentials: Credentials, config: Config) -> Client {
        Client {
            config,
            credentials,
        }
    }

    /// The names a process needs to call the server with no sops: the config file, which [`Config::load`] still reads, yields to them.
    pub fn exports(&self) -> Vec<(&'static str, &str)> {
        let (c, k) = (&self.config, &self.credentials);
        let mut out = vec![
            ("MEM0_BASE_URL", c.base_url.as_str()),
            ("MEM0_USER_ID", c.user.as_str()),
            ("MEM0_SECRET", c.secret.as_str()),
            (KEY, k.key.as_str()),
        ];
        if let Some((id, sec)) = &k.access {
            out.push((ACCESS_ID, id));
            out.push((ACCESS_SECRET, sec));
        }
        out
    }

    /// The `n` memories closest to `query`, best first.
    pub fn search(&self, query: &str, n: &str) -> Result<Vec<Value>, String> {
        let filters = Value::obj(vec![("user_id", text(&self.config.user))]);
        let n = json::number(n).ok_or_else(|| format!("'{n}' is no row count"))?;
        let ask = Value::obj(vec![
            ("query", text(query)),
            ("filters", filters),
            ("top_k", n),
        ]);
        let out = self.read("POST", "/search", Some(&ask))?;
        let out = json::parse(&out).ok_or("mem0 search answered with no JSON")?;
        Ok(out.at("results").items().to_vec())
    }

    /// One memory. The server answers an id it does not hold with 200 and `null`.
    pub fn get(&self, id: &str) -> Result<Value, String> {
        let out = self.read("GET", &memory_path(id)?, None)?;
        json::parse(&out)
            .filter(|v| matches!(v, Value::Obj(_)))
            .ok_or_else(|| format!("no memory {id}"))
    }

    /// Store `fact` as written; the ids it got. `infer` is false because the server's extractor drops
    /// a dense fact and still answers 200, with no results.
    pub fn add(&self, fact: &str) -> Result<String, String> {
        let message = Value::obj(vec![("role", text("user")), ("content", text(fact))]);
        let out = self.write(
            "POST",
            "/memories",
            Some(&Value::obj(vec![
                ("messages", Value::Arr(vec![message])),
                ("user_id", text(&self.config.user)),
                ("infer", Value::Bool(false)),
            ])),
        )?;
        let parsed = json::parse(&out).unwrap_or_default();
        let ids: Vec<&str> = parsed
            .at("results")
            .items()
            .iter()
            .filter(|r| r.str_at("event") == "ADD")
            .map(|r| r.str_at("id"))
            .collect();
        if ids.is_empty() {
            return Err(format!("mem0 stored nothing: {out}"));
        }
        Ok(ids.join(" "))
    }

    pub fn set(&self, id: &str, fact: &str) -> Result<(), String> {
        let body = Value::obj(vec![("text", text(fact))]);
        self.write("PUT", &memory_path(id)?, Some(&body)).map(drop)
    }

    pub fn drop(&self, id: &str) -> Result<(), String> {
        self.write("DELETE", &memory_path(id)?, None).map(drop)
    }

    /// A call that changes nothing: a 429 or 5xx is tried again.
    fn read(&self, method: &str, path: &str, body: Option<&Value>) -> Result<String, String> {
        let secs = fleet_base::env_set("MEM0_TIMEOUT").unwrap_or_else(|| READ_SECS.into());
        let tries = fleet_base::env_set("MEM0_TRIES").and_then(|t| t.parse().ok());
        self.call(method, path, body, &secs, tries.unwrap_or(READ_TRIES))
    }

    /// A call that stores: sent once, as a lost answer does not say whether it was stored.
    fn write(&self, method: &str, path: &str, body: Option<&Value>) -> Result<String, String> {
        self.call(method, path, body, WRITE_SECS, 1)
    }

    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        secs: &str,
        tries: u32,
    ) -> Result<String, String> {
        let config = self
            .credentials
            .curl_config()
            .ok_or("a mem0 credential holds a quote, a backslash or a control character")?;
        let mut sent = 0;
        loop {
            let a = self.send(method, path, body, secs, &config);
            sent += 1;
            let busy = a.code == "429" || a.code.starts_with('5');
            if a.code.starts_with('2') {
                return Ok(a.body);
            }
            if !busy || sent >= tries {
                let code = if a.code.is_empty() { "none" } else { &a.code };
                return Err(format!("mem0 {method} {path} failed (HTTP {code})"));
            }
            // The pause the server asked for (Retry-After) or a backoff.
            std::thread::sleep(std::time::Duration::from_secs(pause(&a.wait, sent)));
        }
    }

    fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        secs: &str,
        config: &str,
    ) -> Answer {
        let mut cmd = Command::new("curl");
        // The status and Retry-After come back as one last line, after the body.
        cmd.args(["-sS", "-K", "-", "--max-time", secs]).args([
            "-w",
            "\n%{http_code} %header{retry-after}",
            "-X",
            method,
        ]);
        if let Some(b) = body {
            cmd.args(["-H", "Content-Type: application/json", "--data-binary"])
                .arg(b.to_json());
        }
        cmd.arg(format!("{}{path}", self.config.base_url))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let out = fleet_base::spawn(&mut cmd).and_then(|mut c| {
            if let Some(mut stdin) = c.stdin.take() {
                // curl that has gone answers with no status, which the caller reports
                let _ = stdin.write_all(config.as_bytes());
            }
            c.wait_with_output()
        });
        let out = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
        let out = out.unwrap_or_default();
        let (body, last) = out.rsplit_once('\n').unwrap_or(("", &out));
        let (code, wait) = last.split_once(' ').unwrap_or((last, ""));
        Answer {
            code: code.trim().to_string(),
            wait: wait.trim().to_string(),
            body: body.to_string(),
        }
    }
}

fn memory_path(id: &str) -> Result<String, String> {
    if is_id(id) {
        Ok(format!("/memories/{id}"))
    } else {
        Err(format!("'{id}' is no memory id: `search` prints them"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_is_the_servers_or_a_backoff_and_never_over_the_cap() {
        assert_eq!(pause("9", 1), MAX_WAIT);
        assert_eq!(pause("2", 1), 2);
        assert_eq!([1, 2, 3, 4, 40].map(|n| pause("", n)), [1, 2, 4, 5, 5]);
        assert_eq!(pause("Wed, 01 Jan", 2), 2);
    }

    #[test]
    fn only_a_whole_lower_case_uuid_is_an_id() {
        assert!(is_id("11111111-2222-3333-4444-5555555555af"));
        for bad in [
            "",
            "?user_id=me",
            "../search",
            "11111111-2222-3333-4444-5555555555AF",
            "11111111-2222-3333-4444-555555555555/x",
            "111111112222-3333-4444-555555555555",
        ] {
            assert!(!is_id(bad), "{bad}");
        }
    }

    #[test]
    fn a_header_that_could_open_another_option_is_refused() {
        let with = |key: &str| Credentials {
            key: key.into(),
            access: Some(("id".into(), "sec".into())),
        };
        assert_eq!(
            with("m0sk_a").curl_config().unwrap(),
            "header = \"X-API-Key: m0sk_a\"\nheader = \"CF-Access-Client-Id: id\"\nheader = \"CF-Access-Client-Secret: sec\"\n"
        );
        assert!(with("m0sk_a\"\nurl = \"x").curl_config().is_none());
    }

    #[test]
    fn a_field_is_its_whole_name_and_its_quotes_go() {
        let yaml = "X_MEM0_API_KEY: no\nMEM0_API_KEY: \"m0sk_a\"\n";
        assert_eq!(field(yaml, KEY).as_deref(), Some("m0sk_a"));
        assert_eq!(field(yaml, ACCESS_ID), None);
    }
}
