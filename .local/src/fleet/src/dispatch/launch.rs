//! The launch flags of a claude start (launch.sh, depth 0): effort, context, pin, the claude-only
//! candidate test and a harness's key file.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! claude-effort                          ` --effort <level>` of an item, or nothing; exit 2 refuses an unknown level (launch.sh)
//! claude-context [--sandbox P]           the launch flags of an item's `context:`; exit 2 refuses an unknown one, or any under lane sandbox P (launch.sh)
//! claude-pin                             the model a claude item no start ran names, or one a start ran as its pin (pin:), or nothing (launch.sh, ladder.sh)
//! claude-only                            exit 0 when every start candidate on stdin is claude, else 1 (launch.sh)
//! harness-key-file --harnesses F H       the key file harness H spends, from the harness map F; exit 1 for none (launch.sh, hosts.sh)
//! harness-route --harnesses F H M        the route id model M of harness H runs on, from the harness map F, or nothing (launch.sh, canary-return.sh; depth 1, P216)

use super::key_text;
use super::op::{self, item, text_out, Ops};
use fleet_base::call::{emit, need, Call};
use fleet_base::json::{self, Value};

/// ` --effort <level>` for an item that carries an effort (a canary lane's), or nothing. A level
/// claude does not take is the refusal's text, so a typo never runs, and scores, at the default
/// effort under the lane's name.
pub fn effort(it: &Value) -> Result<String, String> {
    match key_text(it, "effort").as_str() {
        "" => Ok(String::new()),
        e @ ("low" | "medium" | "high" | "xhigh" | "max") => Ok(format!(" --effort {e}")),
        e => Err(format!(
            "start: effort '{e}' is not one claude takes (low, medium, high, xhigh, max)"
        )),
    }
}

/// The launch flags of an item's `context:` (fleet-triage canary queue --context): nothing for
/// full; domain keeps the repo's CLAUDE.md and AGENTS.md alone, minimal no CLAUDE.md.
/// --setting-sources drops the files on the subscription, so no --bare (API key only). Every hook
/// goes, the project's too: there the project settings hold the fleet's hooks. A lane sandbox
/// (`sandbox`, empty for none) is refused, as its --settings and this one would replace each other,
/// and so is an unknown condition, so a typo never scores as full.
pub fn context(it: &Value, sandbox: &str) -> Result<String, String> {
    let c = key_text(it, "context");
    let src = match c.as_str() {
        "" | "full" => return Ok(String::new()),
        "domain" => "project,local",
        "minimal" => "local",
        _ => {
            return Err(format!(
                "start: context '{c}' is not one a claude start takes (full, domain, minimal)"
            ))
        }
    };
    if !sandbox.is_empty() {
        return Err(format!("start: context '{c}' turns every hook off, which lane sandbox '{sandbox}' would not survive; nothing started"));
    }
    // The settings JSON as bash's printf %q quotes it, so the launch line's eval reads it back whole.
    Ok(format!(
        r#" --setting-sources {src} --disable-slash-commands --settings \{{\"disableAllHooks\":true\}}"#
    ))
}

/// The model a claude item names before any start ran it (a canary lane's, fleet-triage canary
/// queue --model): a pin like --model, so the lane is the model it says. Once a start ran it (the
/// item has sessions), `model:` is what that start recorded: a pin still when the start ran the pin
/// (`pin:`, start_claude_cmd), so a requeue after an oom or a validate fail restarts on it (ar-10913),
/// and a lane's pick otherwise, so a requeued item is picked afresh.
pub fn pin(it: &Value) -> String {
    let agent = it.at("agent");
    let claude = !agent.truthy() || agent.as_str() == Some("claude");
    let sessions = it.at("sessions");
    let fresh = !sessions.truthy() || sessions.as_str() == Some("");
    if claude && (fresh || !key_text(it, "pin").is_empty()) {
        key_text(it, "model")
    } else {
        String::new()
    }
}

/// True when claude is the one harness among a start's candidates (an array of `{harness, ...}`),
/// so no source but a Claude account can take the item (claude_only_skip). No candidates is true,
/// as jq's `all` of none is; a value that is no list of candidates is false.
pub fn claude_only(cands: &Value) -> bool {
    let claude = |x: &Value| x.at("harness").as_str() == Some("claude");
    match cands {
        Value::Arr(a) => a.iter().all(claude),
        Value::Obj(kv) => kv.iter().all(|(_, v)| claude(v)),
        _ => false,
    }
}

/// The key file a harness spends, from the harness map: its own `key_file`, else the gateway's (the
/// eval key), a leading `~` read as `home`. None when neither names a path.
pub fn key_file(map: &Value, harness: &str, home: &str) -> Option<String> {
    let own = map.at("harnesses").at(harness).at("key_file");
    let v = if own.truthy() {
        own
    } else {
        map.at("gateway").at("key_file")
    };
    let path = v.as_str()?;
    let path = match path.strip_prefix('~') {
        Some(rest) => format!("{home}{rest}"),
        None => path.to_string(),
    };
    Some(path.trim_end_matches('\n').to_string())
}

/// The route id (the gateway deployment) a harness's model runs on: the map's
/// `harnesses[h].models[m]`, its provider prefix cut (up to the first `/`) when an opencode
/// launcher runs it (`harnesses[h].launcher`, else the harness itself). Empty for none.
pub fn route(map: &Value, harness: &str, model: &str) -> String {
    let h = map.at("harnesses").at(harness);
    let id = key_text(h.at("models"), model);
    let launcher = h.or("launcher", &Value::Null);
    let opencode = if launcher.truthy() {
        launcher.as_str() == Some("opencode")
    } else {
        harness == "opencode"
    };
    match id.split_once('/') {
        Some((_, rest)) if opencode => rest.to_string(),
        _ => id,
    }
}

pub(crate) const OPS: &Ops = &[
    ("claude-effort", &[], 0, |c| {
        Ok(op::flags(effort(&item(c)?)))
    }),
    ("claude-context", &["--sandbox"], 0, |c| {
        Ok(op::flags(context(
            &item(c)?,
            c.flag("--sandbox").unwrap_or(""),
        )))
    }),
    ("claude-pin", &[], 0, |c| Ok(text_out(&pin(&item(c)?)))),
    ("claude-only", &[], 0, claude_only_op),
    ("harness-key-file", &["--harnesses"], 1, harness_key_file),
    ("harness-route", &["--harnesses"], 2, harness_route),
];

fn harness_route(c: &Call) -> Result<i32, String> {
    let (h, m) = (c.word(0, "a harness")?, c.word(1, "a model")?);
    Ok(text_out(&route(&harness_map(c)?, h, m)))
}

/// The harness map in the `--harnesses` file: null when it cannot be read or holds no JSON, as jq's
/// 2>/dev/null read it, so a caller routes nothing and trains no harness.
pub(crate) fn harness_map(c: &Call) -> Result<Value, String> {
    let text = std::fs::read_to_string(need(c, "--harnesses")?).unwrap_or_default();
    Ok(json::parse(text.trim()).unwrap_or(Value::Null))
}

fn claude_only_op(c: &Call) -> Result<i32, String> {
    // jq -e read a text that is no JSON, or none, as false
    let text = c.stdin_text()?;
    let only = json::parse(text.trim()).is_some_and(|v| claude_only(&v));
    Ok(if only { 0 } else { 1 })
}

fn harness_key_file(c: &Call) -> Result<i32, String> {
    let h = c.word(0, "a harness")?;
    let f = need(c, "--harnesses")?;
    let map = match std::fs::read_to_string(f).map(|t| json::parse(t.trim())) {
        Ok(Some(m)) => m,
        Ok(None) => return Err(format!("harness-key-file: {f} is no JSON value")),
        Err(e) => return Err(format!("harness-key-file: {f}: {e}")),
    };
    let home = std::env::var("HOME").unwrap_or_default();
    Ok(match key_file(&map, h, &home) {
        Some(p) => {
            emit(p);
            0
        }
        None => 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::parse;

    fn v(s: &str) -> Value {
        parse(s).unwrap()
    }

    #[test]
    fn effort_takes_the_five_levels_and_refuses_any_other() {
        assert_eq!(
            effort(&v(r#"{"effort":"high"}"#)).unwrap(),
            " --effort high"
        );
        assert_eq!(effort(&v(r#"{"effort":"max"}"#)).unwrap(), " --effort max");
        assert_eq!(effort(&Value::Null).unwrap(), "");
        assert_eq!(effort(&v(r#"{"effort":null}"#)).unwrap(), "");
        // NEGATIVE CONTROL: a typo is refused, never run at the default
        let e = effort(&v(r#"{"effort":"hihg"}"#)).unwrap_err();
        assert_eq!(
            e,
            "start: effort 'hihg' is not one claude takes (low, medium, high, xhigh, max)"
        );
        assert!(effort(&v(r#"{"effort":3}"#)).unwrap_err().contains("'3'"));
    }

    #[test]
    fn context_gives_the_flags_of_domain_and_minimal_and_refuses_a_sandbox_or_a_typo() {
        assert_eq!(context(&v(r#"{"task":"x"}"#), "").unwrap(), "");
        assert_eq!(context(&v(r#"{"context":"full"}"#), "strict").unwrap(), "");
        assert_eq!(
            context(&v(r#"{"context":"domain"}"#), "").unwrap(),
            r#" --setting-sources project,local --disable-slash-commands --settings \{\"disableAllHooks\":true\}"#
        );
        assert!(context(&v(r#"{"context":"minimal"}"#), "")
            .unwrap()
            .starts_with(" --setting-sources local "));
        // NEGATIVE CONTROL: a sandboxed lane and an unknown condition both refuse the start
        assert!(context(&v(r#"{"context":"minimal"}"#), "strict")
            .unwrap_err()
            .contains("lane sandbox 'strict' would not survive"));
        assert!(context(&v(r#"{"context":"tiny"}"#), "")
            .unwrap_err()
            .contains("context 'tiny' is not one"));
    }

    #[test]
    fn pin_is_the_model_of_a_claude_item_no_start_ran() {
        assert_eq!(pin(&v(r#"{"model":"sonnet"}"#)), "sonnet");
        assert_eq!(
            pin(&v(r#"{"agent":"claude","sessions":"","model":"haiku"}"#)),
            "haiku"
        );
        assert_eq!(pin(&Value::Null), "");
        // a start that ran the pin keeps it past a requeue (ar-10913)
        assert_eq!(
            pin(&v(r#"{"model":"sonnet","sessions":"abc","pin":"1"}"#)),
            "sonnet"
        );
        // NEGATIVE CONTROL: a lane's pick a start recorded, a cleared pin, or another agent's model is no pin
        assert_eq!(pin(&v(r#"{"model":"sonnet","sessions":"abc"}"#)), "");
        assert_eq!(pin(&v(r#"{"model":"opus","sessions":"abc","pin":""}"#)), "");
        assert_eq!(pin(&v(r#"{"model":"","sessions":"abc","pin":"1"}"#)), "");
        assert_eq!(pin(&v(r#"{"model":"gpt","agent":"codex"}"#)), "");
        assert_eq!(pin(&v(r#"{"model":"gpt","agent":"codex","pin":"1"}"#)), "");
    }

    #[test]
    fn claude_only_is_true_when_every_candidate_is_claude() {
        assert!(claude_only(&v(
            r#"[{"harness":"claude"},{"harness":"claude"}]"#
        )));
        assert!(claude_only(&v("[]")));
        // NEGATIVE CONTROL: one other harness, or no list, is false
        assert!(!claude_only(&v(
            r#"[{"harness":"claude"},{"harness":"qwen"}]"#
        )));
        assert!(!claude_only(&Value::Null));
        assert!(!claude_only(&v(r#"[1]"#)));
    }

    #[test]
    fn route_is_the_model_s_id_with_an_opencode_launcher_s_prefix_cut() {
        let m = v(r#"{"harnesses":{
            "codex":{"models":{"gpt":"azure/gpt-5"}},
            "oc":{"launcher":"opencode","models":{"qwen":"litellm/qwen3/x"}},
            "opencode":{"models":{"k":"p/k2"}}}}"#);
        assert_eq!(route(&m, "codex", "gpt"), "azure/gpt-5");
        assert_eq!(route(&m, "oc", "qwen"), "qwen3/x");
        assert_eq!(route(&m, "opencode", "k"), "k2");
        // NEGATIVE CONTROL: an unknown model, harness or map routes nothing
        assert_eq!(route(&m, "codex", "zz"), "");
        assert_eq!(route(&m, "zz", "gpt"), "");
        assert_eq!(route(&Value::Null, "codex", "gpt"), "");
    }

    #[test]
    fn key_file_is_the_harness_own_else_the_gateway_s_with_home_for_tilde() {
        let m = v(
            r#"{"harnesses":{"a":{"key_file":"~/k/a"},"b":{}},"gateway":{"key_file":"/etc/gw"}}"#,
        );
        assert_eq!(key_file(&m, "a", "/home/u").as_deref(), Some("/home/u/k/a"));
        assert_eq!(key_file(&m, "b", "/home/u").as_deref(), Some("/etc/gw"));
        assert_eq!(key_file(&m, "zz", "/home/u").as_deref(), Some("/etc/gw"));
        // NEGATIVE CONTROL: a map with no key file names no path
        assert_eq!(key_file(&v(r#"{"harnesses":{}}"#), "a", "/h"), None);
        assert_eq!(
            key_file(&v(r#"{"gateway":{"key_file":7}}"#), "a", "/h"),
            None
        );
    }
}
