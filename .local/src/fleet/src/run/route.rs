//! A route: whose wire, whose money, whose data (`<routes>/<name>.route`, routes/README.md). It is
//! loaded, checked against the call's data class and applied before any harness runs, so the
//! harness is never invoked on a refused pair.

use std::collections::HashMap;
use std::path::PathBuf;

use super::{die, env::CallEnv, sourced, Exit};
use fleet_base::json::Value;

const TRANSPORTS: [&str; 5] = [
    "anthropic-native",
    "openai-native",
    "google-native",
    "anthropic-gateway",
    "openai-compatible",
];

/// The keys a route must set: a forgotten one must not read as a no.
const REQUIRED: [&str; 6] = [
    "ROUTE_DESC",
    "ROUTE_TRANSPORT",
    "ROUTE_PAYER",
    "ROUTE_PERSONAL_SAFE",
    "ROUTE_WORK_SAFE",
    "ROUTE_FALLBACK_SAFE",
];

#[derive(Default)]
pub(crate) struct Route {
    pub name: String,
    pub file: PathBuf,
    pub set: HashMap<String, String>,
    /// Where the call named it.
    pub from: &'static str,
    /// The claude-acct account a subscription run picked, and how.
    pub account: Option<(String, &'static str)>,
    /// The claude-acct source a plan run checked.
    pub source: Option<String>,
}

/// Where routes are looked up: AGENTCTL_ROUTES alone when set, else the user's, then the repo's.
fn dirs() -> Vec<PathBuf> {
    match fleet_base::env_set("AGENTCTL_ROUTES") {
        Some(d) => vec![d.into()],
        None => {
            let mut v = vec![agent_core::session::home().join(".config/agentctl/routes")];
            v.extend(super::lib_dir().map(|d| d.join("routes")));
            v
        }
    }
}

/// The file of route `name`, the first dir that has it.
pub(crate) fn file(name: &str) -> Option<PathBuf> {
    dirs()
        .into_iter()
        .map(|d| d.join(format!("{name}.route")))
        .find(|f| std::fs::File::open(f).is_ok())
}

fn list() -> String {
    let mut names: Vec<String> = dirs()
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            n.strip_suffix(".route").map(str::to_string)
        })
        .collect();
    names.sort();
    names.dedup();
    names.iter().map(|n| format!("{n} ")).collect()
}

/// The route a call runs on: the declared one, else the role's, else the harness's own login.
pub(crate) fn resolve(declared: &str, role_route: &str, harness: &str) -> String {
    let def = match harness {
        "codex" => "chatgpt",
        "agy" => "antigravity",
        _ => "subscription",
    };
    [declared, role_route, def]
        .into_iter()
        .find(|r| !r.is_empty())
        .unwrap_or(def)
        .into()
}

/// The keys a route file sets, None when there is no such route; Err for one that does not read.
pub(crate) fn read(name: &str, env: &CallEnv) -> Result<Option<Route>, Exit> {
    let Some(f) = file(name) else {
        return Ok(None);
    };
    let set = sourced(&f, env)?.unwrap_or_default();
    Ok(Some(Route {
        name: name.into(),
        file: f,
        set,
        ..Route::default()
    }))
}

/// Route `name`, loaded and checked against the invariants a route file must keep.
pub(crate) fn load(name: &str, env: &CallEnv) -> Result<Route, Exit> {
    let Some(r) = read(name, env)? else {
        return Err(die(format!(
            "unknown route '{name}'.\nAvailable: {}",
            list()
        )));
    };
    let f = r.file.display();
    for k in REQUIRED {
        if !r.set.contains_key(k) {
            return Err(die(format!("route '{name}' ({f}) does not set {k}.\nEvery key is explicit here on purpose: a forgotten one must not read as a 'no'.")));
        }
    }
    let t = r.transport();
    if !TRANSPORTS.contains(&t) {
        return Err(die(format!(
            "route '{name}': ROUTE_TRANSPORT='{t}' is not one of {}",
            TRANSPORTS.join("|")
        )));
    }
    let yes = |k: &str| r.get(k) == "yes";
    if yes("ROUTE_PERSONAL_SAFE") && !r.native() && !yes("ROUTE_FALLBACK_SAFE") {
        return Err(die(format!("route '{name}' claims PERSONAL_SAFE=yes on a non-native transport while\nFALLBACK_SAFE=no. A failover edge fires inside the router, after the key check,\nso that combination cannot be honoured. Refusing to load it.")));
    }
    let pin = r.get("ROUTE_MODEL_CLAUDE");
    let bare = |s: &str| {
        s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && s.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    };
    if !pin.is_empty() && !bare(pin) {
        return Err(die(format!("route '{name}': ROUTE_MODEL_CLAUDE='{pin}' is not a bare\ncanonical id. Claude Code drops what it cannot parse, so this pin would silently\ndo nothing. Use ROUTE_MODEL_RAW for ids with spaces or parentheses.")));
    }
    if yes("ROUTE_FALLBACK_SAFE")
        && !r.native()
        && (r.get("ROUTE_VERIFY_MODEL").is_empty() || r.get("ROUTE_VERIFY_API_BASE").is_empty())
    {
        return Err(die(format!("route '{name}' claims FALLBACK_SAFE=yes but names no ROUTE_VERIFY_MODEL /\nROUTE_VERIFY_API_BASE, so nothing can ever check it.")));
    }
    if yes("ROUTE_PERSONAL_SAFE") && r.get("ROUTE_PAYER") == "client" {
        return Err(die(format!(
            "route '{name}': PERSONAL_SAFE=yes with PAYER=client is a contradiction."
        )));
    }
    if r.native() && !r.get("ROUTE_BASE_URL").is_empty() {
        return Err(die(format!(
            "route '{name}': {t} must not set ROUTE_BASE_URL."
        )));
    }
    Ok(r)
}

impl Route {
    /// A key as the route file sets it; the defaults of the optional ones are empty, but
    /// ROUTE_KEY_SOURCE's is none.
    pub fn get(&self, k: &str) -> &str {
        match self.set.get(k) {
            Some(v) => v,
            None if k == "ROUTE_KEY_SOURCE" => "none",
            None => "",
        }
    }

    pub fn transport(&self) -> &str {
        self.get("ROUTE_TRANSPORT")
    }

    fn native(&self) -> bool {
        matches!(
            self.transport(),
            "anthropic-native" | "openai-native" | "google-native"
        )
    }

    /// Whether data class `class` may go on this route with `harness`; Err refuses the pair.
    pub fn check_pair(&self, class: &str, harness: &str) -> Result<(), Exit> {
        let name = &self.name;
        match class {
            "personal" if self.get("ROUTE_PERSONAL_SAFE") != "yes" => {
                return Err(die(format!("REFUSED: DATA_CLASS=personal on route '{name}'\n(PERSONAL_SAFE={}, payer={}). Personal data does not go there.\nSet DATA_CLASS explicitly if this work is genuinely not personal.", self.get("ROUTE_PERSONAL_SAFE"), self.get("ROUTE_PAYER"))));
            }
            "work" if self.get("ROUTE_WORK_SAFE") != "yes" => {
                return Err(die(format!(
                    "REFUSED: DATA_CLASS=work on route '{name}'\n(WORK_SAFE={}).",
                    self.get("ROUTE_WORK_SAFE")
                )));
            }
            "personal" | "work" | "public" => {}
            _ => {
                return Err(die(format!(
                "REFUSED: unknown DATA_CLASS='{class}'. An unrecognised label is not permissive."
            )))
            }
        }
        let hs = self.get("ROUTE_HARNESSES");
        if !hs.is_empty() && !harness.is_empty() && !hs.split_whitespace().any(|h| h == harness) {
            return Err(die(format!("REFUSED: route '{name}' does not support harness '{harness}'\n(ROUTE_HARNESSES='{hs}'). This is a declared incompatibility, not a guess.")));
        }
        Ok(())
    }

    /// The route's key from the first ROUTE_KEY_SOURCE that has one; empty for none or oauth (the
    /// CLI's own login). A key file others can read is refused.
    pub fn key(&self, env: &CallEnv) -> Result<String, Exit> {
        let srcs = self.get("ROUTE_KEY_SOURCE").replace(',', " ");
        for src in srcs.split_whitespace() {
            if src == "none" || src == "oauth" {
                return Ok(String::new());
            }
            if let Some(f) = src.strip_prefix("file:") {
                let f = match f.strip_prefix('~') {
                    Some(rest) => format!("{}{rest}", agent_core::session::home().display()),
                    None => f.to_string(),
                };
                let Ok(text) = std::fs::read(&f) else {
                    continue;
                };
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(&f).map_or(0, |m| m.permissions().mode() & 0o777);
                if mode & 0o7 != 0 {
                    return Err(die(format!(
                        "route '{}': key file {f} is mode {mode:o}; run: chmod 600 {f}",
                        self.name
                    )));
                }
                let text = String::from_utf8_lossy(&text);
                return Ok(text.chars().filter(|c| *c != '\r' && *c != '\n').collect());
            }
            if let Some(n) = src.strip_prefix("rbw:") {
                if fleet_base::which("rbw").is_none() {
                    continue;
                }
                // mechanism: rbw blocks on a locked vault's pinentry; a key call must not hang
                let (_, v) =
                    fleet_base::code_and_out(env.command("timeout").args(["5", "rbw", "get", n]));
                let v = rbw_value(&v);
                if !v.is_empty() {
                    return Ok(v.into());
                }
                continue;
            }
            if let Some(v) = src.strip_prefix("env:") {
                return Ok(env.get(v));
            }
        }
        Ok(String::new())
    }

    /// Point the call's environment at the route: the endpoint, model and key a harness
    /// reads, the account of a subscription run, the source room of a plan run.
    pub fn apply(&mut self, env: &mut CallEnv) -> Result<(), Exit> {
        let key = self.key(env)?;
        let oauth = self.get("ROUTE_KEY_SOURCE") == "oauth";
        let pin = self.get("ROUTE_MODEL_CLAUDE").to_string();
        match self.transport() {
            "anthropic-native" => {
                env.set_some("ANTHROPIC_MODEL", &pin);
                if oauth {
                    self.account(env)?;
                }
            }
            "anthropic-gateway" => {
                env.set("ANTHROPIC_BASE_URL", self.get("ROUTE_BASE_URL"));
                env.set_some("ANTHROPIC_MODEL", &pin);
                env.set_some("ANTHROPIC_AUTH_TOKEN", &key);
                env.unset("ANTHROPIC_API_KEY");
            }
            "openai-native" if oauth => self.source_room("codex", env)?,
            "google-native" if oauth => self.source_room("agy", env)?,
            "openai-compatible" => {
                env.set("LLM_BASE_URL", self.get("ROUTE_BASE_URL"));
                env.set_some("LLM_MODEL", self.get("ROUTE_MODEL_RAW"));
                env.set_some("LLM_API_KEY", &key);
            }
            _ => {}
        }
        Ok(())
    }

    /// The claude-acct account a subscription run spends: AGENTCTL_ACCOUNT (`default`, a config
    /// dir, or a name to pick), else `claude-acct pick`. Its OAuth token, when it has one, replaces
    /// whatever token the caller held.
    fn account(&mut self, env: &mut CallEnv) -> Result<(), Exit> {
        let cmd = fleet_base::var_or("AGENTCTL_ACCT_CMD", "claude-acct");
        let want = env.get("AGENTCTL_ACCOUNT");
        let from = if want.is_empty() {
            "claude-acct pick"
        } else {
            "$AGENTCTL_ACCOUNT"
        };
        let on_path = fleet_base::which(&cmd).is_some();
        let dir = if want == "default" {
            String::new()
        } else if want.starts_with('/') {
            want.clone()
        } else {
            if !on_path {
                return Err(die(format!("no {cmd} on PATH: a subscription run must pick its account. Install it or set AGENTCTL_ACCOUNT.")));
            }
            let mut c = env.command(&cmd);
            c.arg("pick").args((!want.is_empty()).then_some(&want));
            c.stderr(std::process::Stdio::null());
            match fleet_base::code_and_out(&mut c) {
                (0, out) => out.trim_end_matches('\n').to_string(),
                _ => {
                    return Err(die(format!(
                        "{cmd} pick {want} failed: no account to run on."
                    )))
                }
            }
        };
        if dir.is_empty() {
            env.unset("CLAUDE_CONFIG_DIR");
        } else {
            env.set("CLAUDE_CONFIG_DIR", &dir);
        }
        env.unset("CLAUDE_CODE_OAUTH_TOKEN");
        if on_path {
            let arg = if dir.is_empty() { "-" } else { &dir };
            let mut c = env.command(&cmd);
            c.args(["token", arg]).stderr(std::process::Stdio::null());
            if let (0, tok) = fleet_base::code_and_out(&mut c) {
                let tok = tok.trim_end_matches('\n');
                if tok.starts_with("sk-ant-oat") {
                    env.set("CLAUDE_CODE_OAUTH_TOKEN", tok);
                }
            }
        }
        let shown = if dir.is_empty() {
            "default".into()
        } else {
            dir
        };
        self.account = Some((shown, from));
        Ok(())
    }

    /// A plan run's room on its claude-acct source (SOURCE, else the harness's own): a source
    /// held at a cap refuses the run; one whose state did not read is let through.
    fn source_room(&mut self, default: &str, env: &CallEnv) -> Result<(), Exit> {
        let cmd = fleet_base::var_or("AGENTCTL_ACCT_CMD", "claude-acct");
        let src = env.get_or("SOURCE", default);
        if fleet_base::which(&cmd).is_none() {
            return Err(die(format!(
                "no {cmd} on PATH: a plan run must check its source ({src})."
            )));
        }
        let mut c = env.command(&cmd);
        c.args(["room", "--source", &src, "--json"])
            .stderr(std::process::Stdio::null());
        let (rc, row) = fleet_base::code_and_out(&mut c);
        match rc {
            0 | 2 => {}
            1 => {
                let Some(v) = fleet_base::json::parse(&row) else {
                    return Err(die(format!(
                        "{cmd} room --source {src} printed no row."
                    )));
                };
                let held: Vec<&str> = v
                    .dig(&["room", "reasons"])
                    .items()
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|r| matches!(*r, "capped" | "reserve" | "five_hour" | "parent"))
                    .collect();
                if !held.is_empty() {
                    return Err(die(format!(
                        "source {src} has no room ({}): {}",
                        held.join(","),
                        v.dig(&["room", "why"]).text()
                    )));
                }
            }
            _ => {
                return Err(die(format!(
                    "no claude-acct source '{src}' (SOURCE={}): name a row of ~/.config/claude-acct/sources.",
                    env.get("SOURCE")
                )))
            }
        }
        self.source = Some(if rc == 2 {
            format!("{src} (unread, let through)")
        } else {
            src
        });
        Ok(())
    }

    /// The route lines of `--explain`.
    pub fn explain(&self, class: &str, env: &CallEnv) -> Result<String, Exit> {
        let base = self.get("ROUTE_BASE_URL");
        let mut s = format!(
            "route:       {}  (from: {})\nroute file:  {}\ntransport:   {}{}\npayer:       {}\n",
            self.name,
            self.from,
            self.file.display(),
            self.transport(),
            if base.is_empty() {
                String::new()
            } else {
                format!(" -> {base}")
            },
            self.get("ROUTE_PAYER")
        );
        if let Some((a, from)) = &self.account {
            s += &format!("account:     {a}  (from: {from})\n");
        }
        if let Some(src) = &self.source {
            s += &format!("source:      {src}\n");
        }
        s += &format!(
            "safety:      personal={} work={} fallback={}\ndata class:  {class}  -> ALLOW\n",
            self.get("ROUTE_PERSONAL_SAFE"),
            self.get("ROUTE_WORK_SAFE"),
            self.get("ROUTE_FALLBACK_SAFE")
        );
        let k = self.key(env)?;
        let ks = self.get("ROUTE_KEY_SOURCE");
        s += &if k.is_empty() {
            format!("key:         {ks} (none sent)\n")
        } else {
            let sha = fleet_base::sha256::hex(k.as_bytes());
            format!("key:         {ks} (present, sha256:{})\n", &sha[..12])
        };
        let note = self.get("ROUTE_NOTE");
        if !note.is_empty() {
            s += &format!("note:        {note}\n");
        }
        Ok(s)
    }
}

/// The key in `rbw get`'s output: every trailing newline goes, as bash's `$(rbw get)` dropped them.
fn rbw_value(out: &str) -> &str {
    out.trim_end_matches('\n')
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::env::given;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn a_route_resolves_declared_then_role_then_the_harness_login() {
        assert_eq!(resolve("x", "y", "codex"), "x");
        assert_eq!(resolve("", "y", "codex"), "y");
        assert_eq!(resolve("", "", "codex"), "chatgpt");
        assert_eq!(resolve("", "", "agy"), "antigravity");
        assert_eq!(resolve("", "", "claude"), "subscription");
    }

    #[test]
    fn an_rbw_key_loses_every_trailing_newline() {
        assert_eq!(rbw_value("sk-1\n\n"), "sk-1");
        assert_eq!(rbw_value("sk-1"), "sk-1");
        assert_eq!(rbw_value("\n"), "");
    }

    /// A route holding `lines`, each `KEY=value` as a route file writes it.
    fn route(lines: &[&str]) -> Route {
        Route {
            name: "r".into(),
            set: lines
                .iter()
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            ..Route::default()
        }
    }

    fn some(v: &str) -> Option<Option<String>> {
        Some(Some(v.into()))
    }

    #[test]
    fn a_gateway_route_reaches_the_child_and_drops_the_other_key() {
        let t = Script::new();
        t.env("RUN_T_KEY", "k1").env("ANTHROPIC_API_KEY", "other");
        let mut r = route(&[
            "ROUTE_TRANSPORT=anthropic-gateway",
            "ROUTE_BASE_URL=http://gw",
            "ROUTE_MODEL_CLAUDE=m-1",
            "ROUTE_KEY_SOURCE=env:RUN_T_KEY",
        ]);
        let mut env = CallEnv::default();
        assert!(r.apply(&mut env).is_ok());
        let cmd = env.command("claude");
        assert_eq!(given(&cmd, "ANTHROPIC_BASE_URL"), some("http://gw"));
        assert_eq!(given(&cmd, "ANTHROPIC_MODEL"), some("m-1"));
        assert_eq!(given(&cmd, "ANTHROPIC_AUTH_TOKEN"), some("k1"));
        assert_eq!(given(&cmd, "ANTHROPIC_API_KEY"), Some(None));
    }

    #[test]
    fn an_openai_compatible_route_sets_the_llm_names() {
        let mut r = route(&[
            "ROUTE_TRANSPORT=openai-compatible",
            "ROUTE_BASE_URL=http://llm/v1",
            "ROUTE_MODEL_RAW=qwen",
        ]);
        let mut env = CallEnv::default();
        assert!(r.apply(&mut env).is_ok());
        assert_eq!(env.get("LLM_BASE_URL"), "http://llm/v1");
        assert_eq!(env.get("LLM_MODEL"), "qwen");
        // No key to send: the call's own LLM_API_KEY is left as the scrub left it.
        assert_eq!(given(&env.command("x"), "LLM_API_KEY"), None);
    }

    #[test]
    fn a_key_the_scrub_took_is_not_read_back() {
        let t = Script::new();
        t.env("LLM_API_KEY", "ambient");
        let r = route(&["ROUTE_KEY_SOURCE=env:LLM_API_KEY"]);
        let mut env = CallEnv::default();
        env.unset("LLM_API_KEY");
        assert_eq!(r.key(&env).ok().unwrap(), "");
    }

    #[test]
    fn a_subscription_run_spends_the_account_it_names_with_its_token() {
        let t = Script::new();
        // `true` stands for claude-acct: the account step looks its command up on the real PATH.
        t.env("AGENTCTL_ACCT_CMD", "true")
            .env("AGENTCTL_ACCOUNT", "/acct/b")
            .env("CLAUDE_CODE_OAUTH_TOKEN", "ambient")
            .ok("true token /acct/b", "sk-ant-oat-1\n");
        let mut r = route(&["ROUTE_TRANSPORT=anthropic-native", "ROUTE_KEY_SOURCE=oauth"]);
        let mut env = CallEnv::default();
        assert!(r.apply(&mut env).is_ok());
        let cmd = env.command("claude");
        assert_eq!(given(&cmd, "CLAUDE_CONFIG_DIR"), some("/acct/b"));
        assert_eq!(given(&cmd, "CLAUDE_CODE_OAUTH_TOKEN"), some("sk-ant-oat-1"));
        assert_eq!(r.account, Some(("/acct/b".into(), "$AGENTCTL_ACCOUNT")));
    }
}
