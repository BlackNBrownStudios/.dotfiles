//! codex: the role as `codex exec` flags (Codex CLI, headless). The role-to-flag table and why each
//! row holds is docs/contract.md "Harness mapping". Codex bills a ChatGPT plan, so its calls.jsonl
//! lines carry tokens and no cost_usd: dollar caps do not bind it, MAX_CALLS_HOUR does.

use std::path::Path;
use std::process::Stdio;

use super::{explain, input, made, named, prompt, record, replace, Held};
use crate::run::{die, env::CallEnv, role::family_of, Call, Exit};
use fleet_base::json::{self, Value};

fn bin() -> String {
    fleet_base::var_or("CODEX_BIN", "codex")
}

pub(super) fn supports(call: &Call) -> Result<(), String> {
    let r = &call.role;
    if r.bash == "no" && r.write != "no" {
        return Err("role denies bash but grants writes; codex cannot remove its shell, and a writable sandbox lets the shell do anything.".into());
    }
    Ok(())
}

/// codex confines writes only, so a profile that also hides paths or lists hosts is refused rather
/// than run with less isolation than it names. An older codex refuses a writing role, since codex
/// with no sandbox flag would run on whatever ~/.codex/config.toml sets.
pub(super) fn sandbox(call: &Call, profile: &Value) -> Result<Held, String> {
    if let Some(why) = crate::sandbox::codex_refusal(profile) {
        eprintln!(
            "codex cannot hold lane sandbox '{}': {why}.",
            fleet_base::var("SANDBOX_PROFILE")
        );
        return Err(String::new());
    }
    if call.role.write == "no" {
        return Ok(Held::default());
    }
    if let Some(why) = crate::sandbox::codex_version_refusal(&bin()) {
        return Err(why);
    }
    Ok(Held {
        codex_flags: crate::sandbox::codex_flags(profile, Path::new(".")).to_vec(),
        ..Held::default()
    })
}

/// One -c override each, pinning the run to ROLE_MCP's set: every enabled server outside it off,
/// and each server in it with a command defined.
fn mcp_flags(file: &Path, env: &CallEnv) -> Vec<String> {
    let set = std::fs::read_to_string(file)
        .ok()
        .and_then(|t| json::parse(&t))
        .unwrap_or(Value::Null);
    let servers = set.at("mcpServers");
    let (_, listed) = fleet_base::code_and_out(
        env.command(bin())
            .args(["mcp", "list", "--json"])
            .stderr(Stdio::null()),
    );
    let mut out: Vec<String> = json::parse(&listed)
        .map(|v| v.items().to_vec())
        .unwrap_or_default()
        .iter()
        .filter(|s| s.at("enabled").truthy() && servers.get(s.str_at("name")).is_none())
        .map(|s| format!("mcp_servers.{}.enabled=false", s.str_at("name")))
        .collect();
    for (k, v) in servers.entries() {
        if !v.at("command").truthy() {
            continue;
        }
        let args = match v.at("args") {
            Value::Null => Value::Arr(vec![]),
            a => a.clone(),
        };
        let env: Vec<String> = v
            .at("env")
            .entries()
            .iter()
            .map(|(ek, ev)| format!("{}={}", json::quote(ek), ev.to_json()))
            .collect();
        out.push(format!(
            "mcp_servers.{k}={{command={}, args={}, env={{{}}}}}",
            v.at("command").to_json(),
            args.to_json(),
            env.join(",")
        ));
    }
    out
}

/// One reply folded from `codex exec --json`'s event stream, the shape calls.jsonl reads: the last
/// agent message, the thread, and usage with the cached input taken out, as claude counts it.
fn fold(events: &str, model: &str, schema: bool) -> String {
    let ev: Vec<Value> = events.lines().filter_map(json::parse).collect();
    let of = |t: &'static str| ev.iter().filter(move |e| e.str_at("type") == t);
    let last = of("item.completed")
        .rfind(|e| e.dig(&["item", "type"]).as_str() == Some("agent_message"))
        .map(|e| e.dig(&["item", "text"]).clone());
    let u = of("turn.completed")
        .next_back()
        .map(|e| e.at("usage").clone())
        .unwrap_or(Value::Null);
    let cached = u.at("cached_input_tokens");
    let input = u.at("input_tokens").as_f64().map_or(Value::Null, |n| {
        Value::Num(n - cached.as_f64().unwrap_or(0.0))
    });
    let last_text = last.as_ref().and_then(|v| v.as_str()).unwrap_or("");
    let mut r = Value::obj(vec![
        ("result", last.clone().unwrap_or(Value::Str(String::new()))),
        (
            "session_id",
            of("thread.started")
                .map(|e| e.at("thread_id").clone())
                .next()
                .unwrap_or(Value::Null),
        ),
        (
            "is_error",
            Value::Bool(
                ev.iter()
                    .any(|e| matches!(e.str_at("type"), "turn.failed" | "error")),
            ),
        ),
        ("model", json::str_or_null(model)),
        (
            "usage",
            Value::obj(vec![
                ("input_tokens", input),
                ("output_tokens", u.at("output_tokens").clone()),
                ("cache_read_input_tokens", cached.clone()),
            ]),
        ),
    ]);
    if schema {
        r.put(
            "structured_output",
            json::parse(last_text).unwrap_or(Value::Null),
        );
    }
    r.to_json()
}

/// The codex exec flags: the model, the role as sandbox and feature flags, its MCP set and schema.
fn flags(call: &Call, held: &Held, model: &str, schema: &str) -> Result<Vec<String>, Exit> {
    let role = &call.role;
    let mut flags: Vec<String> = Vec::new();
    let mut add = |f: &[&str]| flags.extend(f.iter().map(|s| s.to_string()));
    if !model.is_empty() {
        add(&["-m", model]);
    }
    if role.write == "no" {
        add(&["--sandbox", "read-only"]);
    } else if call.sandbox.is_some() {
        // A sandboxed lane writes only its workspace, the profile's roots and the git paths a
        // commit writes, through the permission profile sandbox() built.
        for o in &held.codex_flags {
            add(&["-c", o]);
        }
    } else {
        add(&["--dangerously-bypass-approvals-and-sandbox"]);
    }
    if role.task == "no" {
        add(&["--disable", "multi_agent"]);
    }
    if let Some(f) = role.mcp_file()? {
        for o in mcp_flags(&f, &call.env) {
            add(&["-c", &o]);
        }
    }
    if !schema.is_empty() {
        add(&["--output-schema", schema]);
    }
    add(&["--skip-git-repo-check", "--color", "never"]);
    Ok(flags)
}

pub(super) fn exec(call: &Call, held: &Held) -> Result<i32, Exit> {
    let model = call.env.get("ANTHROPIC_MODEL");
    if !model.is_empty() && family_of(&model) != "openai" {
        eprintln!("agentctl-run: model '{model}' is not a Codex model; set MODEL to an OpenAI id for HARNESS=codex.");
        return Ok(2);
    }
    let schema = call.env.get("AGENT_SCHEMA");
    let flags = flags(call, held, &model, &schema)?;
    // Callers speak claude's dialect (-p "<prompt>"): the prompt goes in on stdin.
    let (text, rest) = prompt(&call.args);
    if call.explain {
        return Ok(explain("codex", &[flags, rest].concat()));
    }
    let stdin = input(&text).map_err(|e| die(format!("no stdin for codex: {e}")))?;
    let mut cmd = call.env.command(bin());
    cmd.arg("exec");
    if named(call) {
        cmd.arg("--json")
            .args(&flags)
            .args(&rest)
            .arg("-")
            .stdin(Stdio::from(stdin))
            .stderr(Stdio::null());
        let has_schema = !schema.is_empty();
        return Ok(record(
            made(call, "codex", model.clone()),
            cmd,
            Some(&|out: &str| fold(out, &model, has_schema)),
        ));
    }
    cmd.args(&flags)
        .args(&rest)
        .arg("-")
        .stdin(Stdio::from(stdin));
    Ok(replace(cmd))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mcp_list_is_read_with_the_call_s_environment() {
        use fleet_base::test_util::{calls::Script, write, Scratch};
        let t = Script::new();
        t.env("CODEX_BIN", "codex").ok(
            "codex mcp list --json",
            r#"[{"name":"extra","enabled":true},{"name":"off","enabled":false}]"#,
        );
        let d = Scratch::new("run-codex-mcp");
        let f = d.join("none.json");
        write(&f, r#"{"mcpServers":{}}"#);
        assert_eq!(
            mcp_flags(&f, &CallEnv::default()),
            ["mcp_servers.extra.enabled=false"]
        );
    }

    #[test]
    fn the_fold_takes_the_last_message_and_uncached_input() {
        let ev = r#"{"type":"thread.started","thread_id":"t1"}
{"type":"item.completed","item":{"type":"agent_message","text":"a"}}
{"type":"item.completed","item":{"type":"agent_message","text":"{\"x\":1}"}}
{"type":"turn.completed","usage":{"input_tokens":10,"cached_input_tokens":4,"output_tokens":3}}"#;
        let r = json::parse(&fold(ev, "gpt-5", true)).unwrap();
        assert_eq!(r.str_at("result"), "{\"x\":1}");
        assert_eq!(r.str_at("session_id"), "t1");
        assert_eq!(r.dig(&["usage", "input_tokens"]).as_f64(), Some(6.0));
        assert_eq!(r.dig(&["structured_output", "x"]).as_f64(), Some(1.0));
        assert!(!r.at("is_error").truthy());
        let r = json::parse(&fold(r#"{"type":"error"}"#, "", false)).unwrap();
        assert!(r.at("is_error").truthy());
        assert_eq!(r.str_at("result"), "");
        assert!(r.get("structured_output").is_none());
    }
}
