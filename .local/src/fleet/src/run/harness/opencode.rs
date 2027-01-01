//! opencode: the role as a named opencode agent. opencode has no per-run tool flags; capability
//! lives in named agents in opencode.json, so the mapping is role -> `--agent <name>`. That is a
//! real guarantee only when the agent's grants MATCH the contract, so its grants are read and
//! compared before the run: a role with ROLE_WRITE=no pointed at an agent with write:true would look
//! enforced and be wide open. ROLE_OPENCODE_AGENT names the agent when it is not the role's name.

use std::process::Stdio;

use super::{explain, input, print_value, replace};
use crate::run::{die, env::CallEnv, Call, Exit};
use fleet_base::json::{self, Value};

fn config(env: &CallEnv) -> String {
    env.filled("OPENCODE_CONFIG").unwrap_or_else(|| {
        format!(
            "{}/.config/opencode/opencode.json",
            agent_core::session::home().display()
        )
    })
}

fn agent(call: &Call) -> &str {
    match call.role.opencode_agent.as_str() {
        "" => &call.role.name,
        a => a,
    }
}

/// Whether the agent's `tools` grant `key`. An absent key is opencode's own default, which is
/// permissive: read it as granted. A present one is read by Python's truth, as the bash adapter
/// did (`bool(tools.get(k, True))`): null, false, 0, "", [] and {} grant nothing.
fn granted(tools: &Value, key: &str) -> bool {
    match tools.get(key) {
        None => true,
        Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::Str(s)) => !s.is_empty(),
        Some(Value::Arr(a)) => !a.is_empty(),
        Some(Value::Obj(o)) => !o.is_empty(),
        Some(v) => v.as_f64() != Some(0.0),
    }
}

pub(super) fn supports(call: &Call) -> Result<(), String> {
    let (file, name) = (config(&call.env), agent(call));
    let Some(cfg) = std::fs::read_to_string(&file)
        .ok()
        .and_then(|t| json::parse(&t))
    else {
        return Err(format!(
            "opencode config {file} is unreadable, so the agent's grants cannot be verified."
        ));
    };
    let Some(a) = cfg.at("agent").get(name) else {
        return Err(format!("opencode.json defines no agent '{name}'. Define it (with grants matching the role) before running this role on opencode."));
    };
    let tools = a.at("tools");
    let granted = |k: &str| granted(tools, k);
    let shown = match tools {
        Value::Null => "{}".to_string(),
        t => t.to_json(),
    };
    let mut bad = Vec::new();
    if call.role.write == "no" && (granted("write") || granted("edit")) {
        bad.push(format!(
            "role denies writes but opencode agent '{name}' grants write/edit (tools={shown})"
        ));
    }
    if call.role.bash == "no" && granted("bash") {
        bad.push(format!(
            "role denies bash but opencode agent '{name}' grants bash (tools={shown})"
        ));
    }
    if bad.is_empty() {
        return Ok(());
    }
    bad.push("Refusing to run: the harness cannot enforce this role. Fix opencode.json or run this role on a harness that can.".into());
    Err(bad.join("\n"))
}

pub(super) fn exec(call: &Call) -> Result<i32, Exit> {
    // opencode's MCP set lives in opencode.json's `mcp` block, so ROLE_MCP cannot be pinned per
    // run: said aloud, since an operator who set ROLE_MCP=none expects zero servers.
    if call.role.mcp != "inherit" {
        eprintln!(
            "agentctl-run: note - ROLE_MCP='{}' is not enforceable per-run on opencode;\n  its server set comes from the 'mcp' block in {}.",
            call.role.mcp,
            config(&call.env)
        );
    }
    let flags = vec!["--agent".to_string(), agent(call).to_string()];
    if call.explain {
        return Ok(explain("opencode", &flags));
    }
    // The print call's input goes on stdin (`opencode run` appends piped stdin to its message),
    // never as an argument; -p only marks the print call, so it and its value are dropped.
    let mut args = call.args.clone();
    let mut text = None;
    if let Some(p) = args.iter().position(|a| a == "-p" || a == "--print") {
        if print_value(&args) == Some(p + 1) {
            text = Some(args.remove(p + 1));
        }
        args.remove(p);
    }
    let mut cmd = call.env.command("opencode");
    cmd.arg("run").args(&flags).args(&args);
    if let Some(t) = text.filter(|t| !t.is_empty()) {
        let f = input(&t).map_err(|e| die(format!("no stdin for opencode: {e}")))?;
        cmd.stdin(Stdio::from(f));
    }
    Ok(replace(cmd))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools(t: &str) -> Value {
        json::parse(t).unwrap()
    }

    #[test]
    fn a_scrubbed_config_path_is_not_read() {
        let t = fleet_base::test_util::calls::Script::new();
        t.env("OPENCODE_CONFIG", "/ambient.json");
        let mut env = CallEnv::default();
        assert_eq!(config(&env), "/ambient.json");
        env.unset("OPENCODE_CONFIG");
        assert!(config(&env).ends_with("/.config/opencode/opencode.json"));
    }

    #[test]
    fn an_empty_array_grants_nothing() {
        assert!(!granted(&tools(r#"{"bash":[]}"#), "bash"));
    }

    #[test]
    fn an_empty_object_grants_nothing() {
        assert!(!granted(&tools(r#"{"write":{}}"#), "write"));
    }

    #[test]
    fn a_real_grant_and_an_absent_key_are_granted() {
        let t = tools(r#"{"bash":true,"edit":false}"#);
        assert!(granted(&t, "bash"));
        assert!(!granted(&t, "edit"));
        assert!(granted(&t, "write"));
    }
}
