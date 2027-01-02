//! claude: the role as --allowedTools / --disallowedTools / --mcp-config flags, the lane sandbox as
//! --settings, and a named print call recorded from its JSON reply.

use std::process::{Command, Stdio};

use super::{explain, input, made, named, print_value, record, replace, Held};
use crate::run::{Call, Exit};
use fleet_base::json::Value;

const PRINT_RULE: &str = "You are running headless on a timer with no human present. Never enter plan mode, never write a plan file, and never ask for approval - there is nobody to answer. Execute the task directly and report what you did.";
const SESSION_RULE: &str = "You are a scheduled run in a tmux window that a human may attach to. Nobody is waiting on you when you start: never enter plan mode, never write a plan file, and never ask for approval. Execute the task directly and report what you did. If a human types to you, answer them.";

/// claude's own switch for a run that reads no CLAUDE.md.
const NO_CLAUDE_MDS: &str = "CLAUDE_CODE_DISABLE_CLAUDE_MDS";

pub(super) fn sandbox(profile: &Value) -> Result<Held, String> {
    if let Some(why) = crate::sandbox::claude_refusal() {
        return Err(why);
    }
    let here = std::path::Path::new(".");
    Ok(Held {
        claude_settings: crate::sandbox::claude_settings(profile, here)?.to_json(),
        ..Held::default()
    })
}

/// `agent-core sandbox hold`, which keeps a plain clone's commondir in place while a sandboxed lane runs.
fn hold_cmd(call: &Call) -> Command {
    let core = fleet_base::checkout::own_exe()
        .map(|e| e.with_file_name("agent-core"))
        .unwrap_or_else(|_| "agent-core".into());
    let mut c = call.env.command(core);
    c.args(["sandbox", "hold", "claude"]);
    c
}

/// claude, held when the call is sandboxed; `lean` leaves the CLAUDE.md files out of its context.
fn command(call: &Call, lean: bool) -> Command {
    let mut c = if call.sandbox.is_some() {
        hold_cmd(call)
    } else {
        call.env.command("claude")
    };
    if lean {
        c.env(NO_CLAUDE_MDS, "1");
    } else {
        c.env_remove(NO_CLAUDE_MDS);
    }
    c
}

/// The claude flags for this call: the role's tools, MCP set and sandbox settings, and for a print
/// call its budget cap, schema and lean context. Also says whether the call runs lean.
fn flags(call: &Call, held: &Held, print: bool) -> Result<(Vec<String>, bool), Exit> {
    let role = &call.role;
    let mcp = role.mcp_file()?;
    let mut denied = role.denied_tools();
    if let Some(drop) = call.env.filled("CLAUDE_AUTO_DROP_TOOLS") {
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
        add(&["--setting-sources", crate::sandbox::CLAUDE_SOURCES]);
        add(&["--settings", &held.claude_settings]);
    }
    let schema = call.env.get("AGENT_SCHEMA");
    let cap = crate::budget::call_usd(&call.env.caps());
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
    let lean = print && call.env.get("AGENT_CALL_CONTEXT") == "lean";
    if lean {
        let tools = if schema.is_empty() {
            ""
        } else {
            "StructuredOutput"
        };
        add(&["--disable-slash-commands", "--tools", tools]);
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
            println!("env:         {NO_CLAUDE_MDS}=1");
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
    let recorded = named(call) && print && !own;
    let mut cmd = command(call, lean);
    if recorded {
        cmd.args(["--output-format", "json"]);
    }
    cmd.args(&flags).args(&args);
    if let Some(f) = stdin {
        cmd.stdin(Stdio::from(f));
    }
    Ok(if recorded {
        let model = call.env.get("ANTHROPIC_MODEL");
        record(made(call, "claude", model), cmd, None)
    } else {
        replace(cmd)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::env::given;
    use crate::run::harness::tests::call;
    use fleet_base::test_util::calls::Script;

    #[test]
    fn a_lean_print_call_gets_its_flags_and_runs_without_the_claude_mds() {
        let t = Script::new();
        t.env(NO_CLAUDE_MDS, "1");
        let mut c = call();
        c.env.set("AGENTCTL_AGENT", "judge");
        c.env.set("AGENT_CALL_CONTEXT", "lean");
        c.env.set("BUDGET_CALL_USD", "0.5");
        let held = Held::default();
        let (f, lean) = flags(&c, &held, true).ok().unwrap();
        assert!(lean && f.iter().any(|a| a == "--disable-slash-commands"));
        assert!(f.windows(2).any(|w| w == ["--max-budget-usd", "0.5"]));
        let cmd = command(&c, lean);
        assert_eq!(given(&cmd, NO_CLAUDE_MDS), Some(Some("1".into())));
        // A session never runs lean, and a parent's switch does not reach it.
        let (_, lean) = flags(&c, &held, false).ok().unwrap();
        assert_eq!(given(&command(&c, lean), NO_CLAUDE_MDS), Some(None));
    }
}
