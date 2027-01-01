//! A role: what an agent may do, from `<roles>/<name>.role` (contract keys: docs/contract.md).
//! Every capability key must be written down: a forgotten one is refused, never read as a no.

use std::path::{Path, PathBuf};

use super::{die, env::CallEnv, env_dir, listing, sourced, Exit};

/// The keys a role must set, each refused when it is missing.
const REQUIRED: [&str; 6] = [
    "ROLE_WRITE",
    "ROLE_TASK",
    "ROLE_BASH",
    "ROLE_MCP",
    "ROLE_MCP_DENY",
    "ROLE_APPROVE",
];

#[derive(Default)]
pub(crate) struct Role {
    pub name: String,
    pub desc: String,
    pub write: String,
    pub task: String,
    pub bash: String,
    pub mcp: String,
    pub mcp_deny: String,
    pub approve: String,
    pub deny_extra: String,
    pub model: String,
    pub family_exclude: String,
    pub opencode_agent: String,
    pub route: String,
    pub sandbox_profile: String,
    pub gh_token_file: String,
}

pub(crate) fn dir() -> PathBuf {
    env_dir("AGENTCTL_ROLES", ".config/agentctl/roles")
}

fn available(dir: &Path) -> String {
    listing(dir, ".role")
}

/// The role `name`, every contract key checked. The keys a role file may leave out and a runner's
/// environment may give (its route, opencode agent, sandbox and token file) are read from there.
pub(crate) fn load(name: &str, env: &CallEnv) -> Result<Role, Exit> {
    load_in(&dir(), name, env)
}

/// [`load`], from the roles in `dir`.
pub(crate) fn load_in(dir: &Path, name: &str, env: &CallEnv) -> Result<Role, Exit> {
    if name.is_empty() {
        return Err(die(format!(
            "no role set. Pass --role <name> or set ROLE in the agent's .conf.\nAvailable: {}",
            available(dir)
        )));
    }
    let f = dir.join(format!("{name}.role"));
    let Some(set) = sourced(&f, env)? else {
        return Err(die(format!(
            "unknown role '{name}' (no {}).\nAvailable: {}",
            f.display(),
            available(dir)
        )));
    };
    for k in REQUIRED {
        if !set.contains_key(k) {
            return Err(die(format!(
                "role '{name}' does not set {k}.\nEvery capability key must be explicit - see docs/contract.md. Use the empty\nstring or 'no' deliberately, but write it down. Refusing to guess."
            )));
        }
    }
    let get = |k: &str| set.get(k).cloned().unwrap_or_default();
    let or_env = |k: &str| set.get(k).cloned().unwrap_or_else(|| env.get(k));
    for k in ["ROLE_WRITE", "ROLE_TASK", "ROLE_BASH"] {
        if !matches!(get(k).as_str(), "yes" | "no") {
            return Err(die(format!(
                "role '{name}': {k} must be exactly 'yes' or 'no'."
            )));
        }
    }
    let role = Role {
        name: name.into(),
        desc: get("ROLE_DESC"),
        write: get("ROLE_WRITE"),
        task: get("ROLE_TASK"),
        bash: get("ROLE_BASH"),
        mcp: get("ROLE_MCP"),
        mcp_deny: get("ROLE_MCP_DENY"),
        approve: get("ROLE_APPROVE"),
        deny_extra: get("ROLE_DENY_EXTRA"),
        model: get("ROLE_MODEL"),
        family_exclude: get("ROLE_FAMILY_EXCLUDE"),
        opencode_agent: get("ROLE_OPENCODE_AGENT"),
        route: get("ROLE_ROUTE"),
        sandbox_profile: or_env("SANDBOX_PROFILE"),
        gh_token_file: or_env("GH_TOKEN_FILE"),
    };
    // With inherit nothing pins which servers spawn, so the denylist is the only enforcement.
    if role.mcp == "inherit" && role.mcp_deny.is_empty() {
        return Err(die(format!(
            "role '{name}' sets ROLE_MCP=inherit with an empty ROLE_MCP_DENY.\nWith inherit, nothing pins which servers spawn, so the denylist is the ONLY\nenforcement. An empty one means every user-scope server is callable."
        )));
    }
    Ok(role)
}

/// The model family of a model id or family slug, or `unknown`, which every check refuses: an
/// unknown family cannot be proven different from anything.
pub(crate) fn family_of(model: &str) -> &'static str {
    let m = model.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| m.contains(w));
    let starts = |words: &[&str]| words.iter().any(|w| m.starts_with(w));
    const SLUGS: [&str; 10] = [
        "anthropic",
        "openai",
        "google",
        "xai",
        "meta",
        "mistral",
        "deepseek",
        "moonshot",
        "qwen",
        "zhipu",
    ];
    if let Some(s) = SLUGS.iter().find(|s| **s == m) {
        return s;
    }
    let o_series = ["o1", "o3", "o4"]
        .iter()
        .any(|o| m == *o || m.starts_with(&format!("{o}-")));
    match () {
        _ if has(&["claude", "anthropic"]) || starts(&["opus", "sonnet", "haiku", "fable"]) => {
            "anthropic"
        }
        _ if has(&["gpt-", "codex", "luna"]) || starts(&["gpt"]) || o_series => "openai",
        _ if has(&["gemini", "gemma"]) => "google",
        _ if has(&["grok"]) => "xai",
        _ if has(&["llama"]) => "meta",
        _ if has(&["mistral", "mixtral", "magistral", "devstral"]) => "mistral",
        _ if has(&["deepseek"]) => "deepseek",
        _ if has(&["kimi", "moonshot"]) => "moonshot",
        _ if has(&["qwen", "qwq"]) => "qwen",
        _ if has(&["glm"]) => "zhipu",
        _ => "unknown",
    }
}

impl Role {
    /// The model this call runs on: the role's pin, else AGENTCTL_MODEL (the conf's MODEL), else
    /// the route's model. Empty when nothing names one.
    pub fn run_model(&self, model: &str, env: &CallEnv) -> String {
        [self.model.clone(), model.into(), env.get("ANTHROPIC_MODEL")]
            .into_iter()
            .find(|m| !m.is_empty())
            .unwrap_or_default()
    }

    /// Contract rule 4: ROLE_FAMILY_EXCLUDE (a comma list of families, or `author`, the family in
    /// AGENT_AUTHOR_FAMILY) refuses a run on an excluded family, and refuses on any doubt.
    pub fn family_check(&self, model: &str, env: &CallEnv) -> Result<(), Exit> {
        if self.family_exclude.is_empty() {
            return Ok(());
        }
        let name = &self.name;
        let mut excl = self.family_exclude.clone();
        if excl == "author" {
            let author = env.get("AGENT_AUTHOR_FAMILY");
            if author.is_empty() {
                return Err(die(format!("role '{name}' excludes the AUTHOR's model family, but $AGENT_AUTHOR_FAMILY\nis unset, so there is nothing to compare against. Refusing to run: an\nindependent review that cannot prove its independence is not one.\nSet AGENT_AUTHOR_FAMILY to the family (or model id) that produced the work.")));
            }
            excl = family_of(&author).into();
            if excl == "unknown" {
                return Err(die(format!("role '{name}': cannot classify the author's model '$AGENT_AUTHOR_FAMILY={author}'.\nRefusing rather than assuming it differs from the reviewer's - see\ndocs/contract.md, rule 4.")));
            }
        }
        let model = self.run_model(model, env);
        if model.is_empty() {
            return Err(die(format!("role '{name}' declares ROLE_FAMILY_EXCLUDE but no model is pinned, so the\nfamily it will run on is unknowable before launch. Set ROLE_MODEL in the role\nfile (a route with NO fallback edge - a router fallback silently re-crosses the\nfamily line), or pass AGENTCTL_MODEL.")));
        }
        let mine = family_of(&model);
        if mine == "unknown" {
            return Err(die(format!("role '{name}': cannot classify its own model '{model}', so independence from\n'{excl}' is unproven. Refusing - see docs/contract.md, rule 4.")));
        }
        if excl
            .split(',')
            .any(|f| !f.is_empty() && family_of(f) == mine)
        {
            return Err(die(format!("role '{name}' must not share the author's model family, but it would run on\n'{model}' (family: {mine}) and the excluded set is '{}'.\nRefusing. This is NOT a case to fall back on - a same-family review is\nself-review wearing a different persona, and it gets recorded as independent.", self.family_exclude)));
        }
        Ok(())
    }

    /// The MCP set's file, None for `inherit`; refused when it does not read, rather than
    /// inheriting every user-scope server.
    pub fn mcp_file(&self) -> Result<Option<PathBuf>, Exit> {
        if self.mcp == "inherit" {
            return Ok(None);
        }
        let f = agent_core::session::home()
            .join(".config/agentctl/mcp")
            .join(format!("{}.json", self.mcp));
        if std::fs::File::open(&f).is_err() {
            return Err(die(format!(
                "role '{}' wants MCP set '{}' but {} is unreadable.\nFailing closed rather than inheriting the full user-scope server list.",
                self.name,
                self.mcp,
                f.display()
            )));
        }
        Ok(Some(f))
    }

    /// What this role may not do, harness-neutral: harnesses translate it, never reinterpret it.
    /// Task goes with writes, since a subagent would launder a write past the parent's denylist.
    pub fn denied_tools(&self) -> String {
        let mut d = Vec::new();
        if self.write == "no" {
            d.push("Write,Edit,NotebookEdit");
        }
        if self.task == "no" {
            d.push("Task");
        }
        if self.bash == "no" {
            d.push("Bash");
        }
        for extra in [&self.mcp_deny, &self.deny_extra] {
            if !extra.is_empty() {
                d.push(extra);
            }
        }
        d.join(",")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_is_read_from_the_id_and_an_alias_is_unknown() {
        for (m, f) in [
            ("claude-sonnet-5", "anthropic"),
            ("Opus", "anthropic"),
            ("gpt-5.5", "openai"),
            ("o3-mini", "openai"),
            ("o3", "openai"),
            ("o30", "unknown"),
            ("gemini-3-pro", "google"),
            ("qwen3.5-9b", "qwen"),
            ("openai", "openai"),
            ("glm-5", "zhipu"),
            ("fast", "unknown"),
            ("", "unknown"),
        ] {
            assert_eq!(family_of(m), f, "{m}");
        }
    }

    #[test]
    fn denials_follow_the_keys_in_order() {
        let r = Role {
            write: "no".into(),
            task: "no".into(),
            bash: "yes".into(),
            mcp_deny: "mcp__x".into(),
            deny_extra: "WebFetch".into(),
            ..Role::default()
        };
        assert_eq!(
            r.denied_tools(),
            "Write,Edit,NotebookEdit,Task,mcp__x,WebFetch"
        );
        assert_eq!(Role::default().denied_tools(), "");
    }

    #[test]
    fn the_run_model_is_the_route_s_and_never_a_scrubbed_one() {
        let t = fleet_base::test_util::calls::Script::new();
        t.env("ANTHROPIC_MODEL", "claude-ambient");
        let r = Role {
            family_exclude: "openai".into(),
            ..Role::default()
        };
        let mut env = CallEnv::default();
        env.unset("ANTHROPIC_MODEL");
        assert_eq!(r.run_model("", &env), "");
        assert!(r.family_check("", &env).is_err());
        env.set("ANTHROPIC_MODEL", "claude-route");
        assert_eq!(r.run_model("", &env), "claude-route");
        assert_eq!(r.run_model("gpt-5", &env), "gpt-5");
        assert!(r.family_check("", &env).is_ok());
        assert!(r.family_check("gpt-5", &env).is_err());
    }
}
