//! `--agent <name>`: a registered agent's conf is the call's definition (~/.config/agentctl/README.md,
//! "What an agent is"): its role, model, prompt, route, data class, schema and harness.

use std::path::Path;

use super::{die, Exit};
use crate::judge_eval::{blob_sha, colon_list, expand, Confs};

/// What an agent's conf sets for a call.
#[derive(Default)]
pub(crate) struct Agent {
    pub name: String,
    pub kind: String,
    pub role: String,
    pub model: String,
    pub route: String,
    pub data_class: String,
    pub delay_rules: String,
    pub schema: String,
    pub harness: String,
    pub source: String,
    pub call_context: String,
    pub prompts: Vec<String>,
    /// The one PROMPT file the call runs, its sha, and whether the caller rendered it.
    pub prompt: String,
    pub sha: String,
    pub rendered: bool,
    pub max_tokens: String,
    pub temperature: String,
}

/// The expanded prompt file, as prompt_expand gives it.
pub(crate) fn expanded(file: &str) -> Result<Vec<u8>, String> {
    expand(Path::new(file), 0)
}

fn sha(file: &str) -> String {
    expanded(file).map(|b| blob_sha(&b)).unwrap_or_default()
}

/// Agent `name`'s conf, checked: its NAME, its JSON schema, its call context, its role and that
/// each PROMPT file expands.
pub(crate) fn load(name: &str) -> Result<Agent, Exit> {
    let named = name.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !named {
        return Err(die(format!("--agent '{name}' is not an agent name")));
    }
    let confs = Confs::from_env();
    let conf = confs.path(name);
    let shown = conf.display().to_string();
    if std::fs::File::open(&conf).is_err() {
        return Err(die(format!("no agent '{name}' ({shown}). Every model call is a registered agent:\nadd a KIND=call conf for it - see ~/.config/agentctl/README.md, \"What an agent is\".")));
    }
    let v = |k: &str| confs.var(name, k).map_err(die);
    let set = v("NAME")?;
    if set != name {
        return Err(die(format!(
            "agent conf {shown} has NAME='{set}', not '{name}'"
        )));
    }
    let mut a = Agent {
        name: name.into(),
        kind: v("KIND")?,
        role: v("ROLE")?,
        model: v("MODEL")?,
        route: v("ROUTE")?,
        data_class: v("DATA_CLASS")?,
        delay_rules: v("DELAY_RULES")?,
        schema: v("SCHEMA")?,
        harness: v("HARNESS")?,
        source: v("SOURCE")?,
        call_context: v("CALL_CONTEXT")?,
        max_tokens: v("MAX_TOKENS")?,
        temperature: v("TEMPERATURE")?,
        ..Agent::default()
    };
    let [call, day, hour] = crate::budget::conf(name);
    for (k, val) in [
        ("BUDGET_CALL_USD", call),
        ("BUDGET_DAY_USD", day),
        ("MAX_CALLS_HOUR", hour),
    ] {
        std::env::set_var(k, val);
    }
    a.prompts = colon_list(&v("PROMPT")?);
    a.check(&shown)?;
    if let [one] = a.prompts.as_slice() {
        a.prompt = one.clone();
        a.sha = sha(one);
    }
    Ok(a)
}

impl Agent {
    /// The conf's schema reads as JSON, its call context is known, it names a role, and each
    /// PROMPT file expands; `shown` is the conf's path for the refusal.
    fn check(&self, shown: &str) -> Result<(), Exit> {
        let name = &self.name;
        if !self.schema.is_empty() && !super::json_file(&self.schema) {
            return Err(die(format!(
                "agent '{name}' SCHEMA={} is not a readable JSON file",
                self.schema
            )));
        }
        if !matches!(self.call_context.as_str(), "" | "lean") {
            return Err(die(format!(
                "agent '{name}' CALL_CONTEXT='{}' is not empty or lean ({shown})",
                self.call_context
            )));
        }
        if self.role.is_empty() {
            return Err(die(format!("agent '{name}' declares no ROLE ({shown})")));
        }
        if let Some(p) = self.prompts.iter().find(|p| expanded(p).is_err()) {
            return Err(die(format!(
                "agent '{name}' PROMPT={p} is not readable ({shown})"
            )));
        }
        Ok(())
    }
}

/// Whether the runner switch lets the agent call: `no` and a malformed override both stop it
/// with EX_TEMPFAIL, as a budget stop does.
pub(crate) fn enabled_check(name: &str) -> Result<(), Exit> {
    let conf = Confs::from_env().path(name);
    use agent_core::settings::{checkout, Paths, Settings};
    let paths = Paths::from_env(&checkout(&crate::front::local().unwrap_or_default()));
    let s = Settings::load(paths.clone()).unwrap_or_else(|_| Settings::empty(paths));
    let on = s.runner_enabled(name, &conf);
    let why = match on.as_str() {
        "no" => format!("{name} is off (runner.{name}.ENABLED=no); not calling. agentctl enable {name} turns it on"),
        "invalid" => format!("runner.{name}.ENABLED has a malformed override row; not calling (settings end runner.{name}.ENABLED)"),
        _ => return Ok(()),
    };
    eprintln!("agentctl-run: {why}");
    Err(Exit(crate::EX_TEMPFAIL, String::new()))
}

impl Agent {
    /// `--rendered-prompt F`: the caller filled one of the conf's PROMPT files, so the call records
    /// that file and its sha, and the text arrives already filled.
    pub fn rendered(&mut self, file: &str) -> Result<(), Exit> {
        let real = |p: &str| std::fs::canonicalize(p).ok();
        let want = real(file);
        let hit = self
            .prompts
            .iter()
            .find(|p| want.is_some() && real(p) == want)
            .cloned();
        let Some(p) = hit else {
            let list = if self.prompts.is_empty() {
                "none".into()
            } else {
                self.prompts.join(" ")
            };
            return Err(die(format!("--rendered-prompt {file} is not one of agent '{}'s PROMPT files ({list}): name it in the conf", self.name)));
        };
        self.sha = sha(&p);
        self.prompt = p;
        self.rendered = true;
        Ok(())
    }

    /// A template never reaches a model as it is: several PROMPT files, or one holding a
    /// `{{name}}`, need the caller's rendered copy.
    pub fn prompt_check(&self) -> Result<(), Exit> {
        if self.rendered {
            return Ok(());
        }
        let n = self.prompts.len();
        if n > 1 {
            return Err(die(format!("agent '{}' names {n} PROMPT files: its caller passes --rendered-prompt <file> with the one it filled in", self.name)));
        }
        if self.prompt.is_empty() {
            return Ok(());
        }
        let text = expanded(&self.prompt).unwrap_or_default();
        if has_vars(&String::from_utf8_lossy(&text)) {
            return Err(die(format!("agent '{}' PROMPT={} is a template: its caller fills it (prompt_render) and passes --rendered-prompt", self.name, self.prompt)));
        }
        Ok(())
    }

    /// The call's args with the expanded PROMPT ahead of the `-p` input, for every harness but raw,
    /// which sends it as the system message itself.
    pub fn prompt_args(&self, args: &mut [String]) -> Result<(), Exit> {
        if self.prompt.is_empty() || self.rendered {
            return Ok(());
        }
        let at = args.iter().position(|a| a == "-p" || a == "--print");
        let Some(i) = at.filter(|i| i + 1 < args.len()) else {
            return Err(die(format!(
                "agent PROMPT={} needs a print call: -p \"<input>\"",
                self.prompt
            )));
        };
        let p = expanded(&self.prompt).unwrap_or_default();
        args[i + 1] = format!(
            "{}\n\n{}",
            String::from_utf8_lossy(&p).trim_end_matches('\n'),
            args[i + 1]
        );
        Ok(())
    }

    /// The prompt, schema and limits the harness and the call log read, exported.
    pub fn export(&self) {
        for (k, v) in [
            ("AGENT_PROMPT", self.prompt.as_str()),
            ("AGENT_PROMPT_SHA", &self.sha),
            (
                "AGENT_PROMPT_RENDERED",
                if self.rendered { "1" } else { "" },
            ),
            ("AGENT_SCHEMA", &self.schema),
            ("AGENT_MAX_TOKENS", &self.max_tokens),
            ("AGENT_TEMPERATURE", &self.temperature),
            ("AGENT_CALL_CONTEXT", &self.call_context),
        ] {
            std::env::set_var(k, v);
        }
        let otel = crate::var("OTEL_RESOURCE_ATTRIBUTES");
        if !otel.is_empty() {
            let a = crate::core_cli::telemetry::set_attr(&otel, "agentctl.runner", &self.name);
            std::env::set_var("OTEL_RESOURCE_ATTRIBUTES", a);
        }
    }
}

/// Whether a prompt holds a `{{name}}`, `{{#name}}`, `{{^name}}` or `{{/name}}`.
fn has_vars(t: &str) -> bool {
    // every offset, not match_indices: `{{{name}}}` holds its variable at the second brace
    (0..t.len())
        .filter(|&i| t.as_bytes()[i..].starts_with(b"{{"))
        .any(|i| {
            let rest = &t[i + 2..];
            let rest = rest.strip_prefix(['#', '^', '/']).unwrap_or(rest);
            let name_len = rest
                .char_indices()
                .take_while(|(j, c)| {
                    if *j == 0 {
                        c.is_ascii_lowercase()
                    } else {
                        c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_'
                    }
                })
                .count();
            name_len > 0 && rest[name_len..].starts_with("}}")
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_is_a_lowercase_name_in_braces() {
        assert!(has_vars("x {{name}} y"));
        assert!(has_vars("{{#rows}}{{/rows}}"));
        assert!(has_vars("{{{name}}}"));
        assert!(has_vars("\u{e9}{{name}}"));
        assert!(has_vars("{{^a_1}}"));
        assert!(!has_vars("{{> rule.md}}"));
        assert!(!has_vars("{{Name}} {{ name }} {{1x}}"));
    }
}
