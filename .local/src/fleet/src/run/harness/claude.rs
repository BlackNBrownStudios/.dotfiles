//! claude: the role as --allowedTools / --disallowedTools / --mcp-config flags, the lane sandbox as
//! --settings, and a named print call recorded from its JSON reply.

use std::process::{Command, Stdio};

use super::{explain, input, named, print_value, record, replace, Held};
use crate::run::{Call, Exit};
use fleet_base::json::Value;

const PRINT_RULE: &str = "You are running headless on a timer with no human present. Never enter plan mode, never write a plan file, and never ask for approval - there is nobody to answer. Execute the task directly and report what you did.";
const SESSION_RULE: &str = "You are a scheduled run in a tmux window that a human may attach to. Nobody is waiting on you when you start: never enter plan mode, never write a plan file, and never ask for approval. Execute the task directly and report what you did. If a human types to you, answer them.";

pub(super) fn sandbox(profile: &Value) -> Result<Held, String> {
    if let Some(why) = crate::sandbox::claude_refusal() {
        return Err(why);
    }
    let here = std::path::Path::new(".");
    Ok(Held {
        claude_settings: crate::sandbox::claude_settings(profile, here).to_json(),
        ..Held::default()
    })
}

/// `agent-core sandbox hold`, which keeps a plain clone's commondir in place while a sandboxed lane runs.
fn hold_cmd() -> Command {
    let core = fleet_base::checkout::own_exe()
        .map(|e| e.with_file_name("agent-core"))
        .unwrap_or_else(|_| "agent-core".into());
    let mut c = Command::new(core);
    c.args(["sandbox", "hold", "claude"]);
    c
}

/// The claude flags for this call: the role's tools, MCP set and sandbox settings, and for a print
/// call its budget cap, schema and lean context. Also says whether the call runs lean.
fn flags(call: &Call, held: &Held, print: bool) -> Result<(Vec<String>, bool), Exit> {
    let role = &call.role;
    let mcp = role.mcp_file()?;
    let mut denied = role.denied_tools();
    if let Some(drop) = fleet_base::env_set("CLAUDE_AUTO_DROP_TOOLS") {
        denied = [denied, drop]
            .into_iter()
            .filter(|d| !d.is_empty())
            .collect::<Vec<_>>()
            .join(",");
    }
    let mut flags: Vec<String> = Vec::new();
    let mut add = |f: &[&str]| flags.extend(f.iter().map(|s| s.to_string()));
    if !role.approve.is_empty() {
        add(&["--allowedTools", &role.approve]);
    }
    if !denied.is_empty() {
        add(&["--disallowedTools", &denied]);
    }
    add(&["--dangerously-skip-permissions"]);
    if let Some(f) = &mcp {
        add(&["--mcp-config", &f.to_string_lossy(), "--strict-mcp-config"]);
    }
    if call.sandbox.is_some() {
        add(&["--settings", &held.claude_settings]);
    }
    let schema = fleet_base::var("AGENT_SCHEMA");
    let cap = crate::budget::call_usd();
    if print && !cap.is_empty() {
        add(&["--max-budget-usd", &cap]);
    }
    if print && !schema.is_empty() {
        let compact = std::fs::read_to_string(&schema)
            .ok()
            .and_then(|t| fleet_base::json::parse(&t))
            .map(|v| v.to_json())
            .unwrap_or_default();
        add(&["--json-schema", &compact]);
    }
    std::env::remove_var("CLAUDE_CODE_DISABLE_CLAUDE_MDS");
    let lean = print && fleet_base::var("AGENT_CALL_CONTEXT") == "lean";
    if lean {
        let tools = if schema.is_empty() {
            ""
        } else {
            "StructuredOutput"
        };
        add(&["--disable-slash-commands", "--tools", tools]);
        std::env::set_var("CLAUDE_CODE_DISABLE_CLAUDE_MDS", "1");
    }
    add(&[
        "--append-system-prompt",
        if print { PRINT_RULE } else { SESSION_RULE },
    ]);
    Ok((flags, lean))
}

pub(super) fn exec(call: &Call, held: &Held) -> Result<i32, Exit> {
    let mut args = call.args.clone();
    let print = args.iter().any(|a| a == "-p" || a == "--print");
    // The -p value goes on stdin: an argument is capped at 128 KiB by the kernel.
    let text = print_value(&args).map(|i| args.remove(i));
    let (flags, lean) = flags(call, held, print)?;
    if call.explain {
        explain("claude", &flags);
        if lean {
            println!("env:         CLAUDE_CODE_DISABLE_CLAUDE_MDS=1");
        }
        return Ok(0);
    }
    // An empty -p value leaves the caller's stdin as it is, as bash's `[ -z "$input" ] ||` did.
    let stdin = match text.filter(|t| !t.is_empty()) {
        Some(t) => {
            Some(input(&t).map_err(|e| crate::run::die(format!("no stdin for claude: {e}")))?)
        }
        None => None,
    };
    let own = args
        .iter()
        .any(|a| a == "--output-format" || a.starts_with("--output-format="));
    let recorded = named() && print && !own;
    let mut cmd = if call.sandbox.is_some() {
        hold_cmd()
    } else {
        Command::new("claude")
    };
    if recorded {
        cmd.args(["--output-format", "json"]);
    }
    cmd.args(&flags).args(&args);
    if let Some(f) = stdin {
        cmd.stdin(Stdio::from(f));
    }
    Ok(if recorded {
        record("claude", cmd, None)
    } else {
        replace(cmd)
    })
}
