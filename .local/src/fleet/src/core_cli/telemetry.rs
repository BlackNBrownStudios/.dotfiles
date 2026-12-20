//! `agent-core telemetry <verb>`: the resource labels and launch-line prefix
//! `.config/shared-hooks/claude-telemetry.sh`'s functions wrap. The exports and the LAN guard stay in
//! that file (they are the env a shell sources); this is what it computes from them.
//!
//! - `attr CURRENT KEY[=VALUE]...`: CURRENT (an OTEL_RESOURCE_ATTRIBUTES value) with each KEY set to
//!   VALUE in turn, or dropped when VALUE is empty or missing; every other attribute kept in order
//! - `launch CURRENT ITEM DIR`: CURRENT labelled for one claude start in DIR: project= for DIR and
//!   queue.item= for ITEM, and with an ITEM service.name=claude-agentctl, agentctl.runner=fleet-dispatch
//! - `launch-env on|off [DIR]`: the launch-line prefix for a claude started as a tmux pane command in
//!   DIR (default the cwd), read from this process's env; `on` (the LAN guard passed) adds the
//!   telemetry exports and the launch's OTEL_RESOURCE_ATTRIBUTES (from AGENT_QUEUE_ITEM)
//!
//! Each prints one line and exits 0.

use super::{print_lines, usage};
use crate::acct::accounts::shell_quote;

/// Drops a parent Claude session's identity: a tmux server started from inside one holds its id,
/// CHILD_SESSION and ATTENDED flags and messaging socket.
const LAUNCH_PREFIX: &str = "claude-acct scope env -u CLAUDECODE -u CLAUDE_PID -u CLAUDE_CODE_SESSION_ID -u CLAUDE_CODE_CHILD_SESSION -u CLAUDE_CODE_SESSION_ATTENDED -u CLAUDE_CODE_BRIDGE_SESSION_ID -u CLAUDE_CODE_MESSAGING_SOCKET -u CLAUDE_CODE_MESSAGING_TOKEN -u CLAUDE_CODE_OAUTH_TOKEN ";

/// The launch settings every start carries, on or off the LAN. CLAUDE_AUTO_DROP_TOOLS is read by
/// the launcher (as --disallowedTools), never by claude, so it is not here.
const LAUNCH_VARS: &[&str] = &["ENABLE_CLAUDEAI_MCP_SERVERS", "CLAUDE_CODE_ARTIFACT"];

/// The telemetry exports, carried only where the LAN guard passed. tests/unit/claude_telemetry.bats
/// checks this list against every `export` in claude-telemetry.sh.
const TELEMETRY_VARS: &[&str] = &[
    "CLAUDE_CODE_ENABLE_TELEMETRY",
    "OTEL_EXPORTER_OTLP_ENDPOINT",
    "OTEL_EXPORTER_OTLP_PROTOCOL",
    "OTEL_METRICS_EXPORTER",
    "OTEL_LOGS_EXPORTER",
    "OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE",
    "OTEL_METRIC_EXPORT_INTERVAL",
    "CLAUDE_CODE_ENHANCED_TELEMETRY_BETA",
    "OTEL_TRACES_EXPORTER",
    "OTEL_LOG_USER_PROMPTS",
    "OTEL_LOG_ASSISTANT_RESPONSES",
    "OTEL_LOG_TOOL_DETAILS",
    "OTEL_LOG_TOOL_CONTENT",
];

/// `attrs` with `key` set to `value`, or dropped when `value` is empty; every other attribute kept
/// in order, empty ones dropped, so a value someone else set survives and a second source stacks nothing.
fn set_attr(attrs: &str, key: &str, value: &str) -> String {
    let mut kept: Vec<String> = attrs
        .split(',')
        .filter(|a| !a.is_empty() && a.split('=').next() != Some(key))
        .map(str::to_string)
        .collect();
    if !value.is_empty() {
        kept.push(format!("{key}={value}"));
    }
    kept.join(",")
}

/// `attrs` with each `KEY[=VALUE]` edit applied in turn.
fn edit(attrs: &str, edits: &[&str]) -> String {
    edits.iter().fold(attrs.to_string(), |a, e| {
        let (k, v) = e.split_once('=').unwrap_or((e, ""));
        set_attr(&a, k, v)
    })
}

/// `attrs` labelled for one claude start in `dir` working `item`. A launch with an item is
/// fleet-dispatch's whoever ran the start: the caller's runner leaked in before, so on 2026-11-11
/// 16 of 24 queue sessions past 1h exported as shepherd, inbox-plan or claude-code.
fn launch(attrs: &str, item: &str, project: &str) -> String {
    let mut edits = Vec::new();
    if !item.is_empty() {
        edits.extend([
            "service.name=claude-agentctl",
            "agentctl.runner=fleet-dispatch",
        ]);
    }
    let project = format!("project={project}");
    let item_kv = format!("queue.item={item}");
    edits.extend([project.as_str(), item_kv.as_str()]);
    edit(attrs, &edits)
}

/// The project `dir` belongs to, as resolve_project_name gives it.
fn project_of(dir: &str) -> String {
    let reg = project_map::cached();
    super::project::for_path(reg.as_deref(), dir)
}

/// `NAME=<%q value> ` for each of `vars` set in `env` (an empty value is set).
fn assigns(vars: &[&str], env: &dyn Fn(&str) -> Option<String>) -> String {
    vars.iter()
        .filter_map(|v| env(v).map(|val| format!("{v}={} ", shell_quote(&val))))
        .collect()
}

/// The launch-line prefix; `labels` is the launch's OTEL_RESOURCE_ATTRIBUTES, None off the LAN.
fn launch_env(env: &dyn Fn(&str) -> Option<String>, labels: Option<&str>) -> String {
    let mut s = format!("{LAUNCH_PREFIX}{}", assigns(LAUNCH_VARS, env));
    if let Some(l) = labels {
        s += &assigns(TELEMETRY_VARS, env);
        s += &format!("OTEL_RESOURCE_ATTRIBUTES={} ", shell_quote(l));
    }
    s
}

fn cwd() -> String {
    std::env::current_dir()
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let line = match a.as_slice() {
        ["attr", current, edits @ ..] if !edits.is_empty() => edit(current, edits),
        ["launch", current, item, dir] => launch(current, item, &project_of(dir)),
        ["launch-env", mode @ ("on" | "off"), rest @ ..] if rest.len() <= 1 => {
            let env = |k: &str| std::env::var(k).ok();
            let dir = rest
                .first()
                .filter(|d| !d.is_empty())
                .map_or_else(cwd, |d| d.to_string());
            let labels = (*mode == "on").then(|| {
                launch(
                    &env("OTEL_RESOURCE_ATTRIBUTES").unwrap_or_default(),
                    &env("AGENT_QUEUE_ITEM").unwrap_or_default(),
                    &project_of(&dir),
                )
            });
            launch_env(&env, labels.as_deref())
        }
        [verb, ..] => {
            return usage(&format!(
                "telemetry: unknown verb or wrong arguments '{verb}'"
            ))
        }
        [] => return usage("telemetry: no verb"),
    };
    print_lines([line])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attribute_is_set_or_dropped_and_the_rest_kept_in_order() {
        assert_eq!(
            edit(
                "deployment.environment=lab,,service.name=old",
                &[
                    "service.name=claude-code",
                    "host.name=h",
                    "agentctl.runner",
                    "project=",
                    "queue.item"
                ]
            ),
            "deployment.environment=lab,service.name=claude-code,host.name=h"
        );
        // A second pass stacks nothing.
        assert_eq!(
            edit(
                "service.name=claude-code,host.name=h",
                &["service.name=claude-code", "host.name=h"]
            ),
            "service.name=claude-code,host.name=h"
        );
        // A key is the part before the first `=`, so a prefix of a key is another key.
        assert_eq!(edit("project.x=1,project=a", &["project"]), "project.x=1");
        assert_eq!(edit("", &["a=b=c"]), "a=b=c");
    }

    #[test]
    fn a_queue_launch_is_fleet_dispatchs_and_a_plain_one_keeps_the_callers_labels() {
        let base =
            "service.name=claude-agentctl,host.name=h,agentctl.runner=shepherd,queue.item=stale";
        assert_eq!(
            launch(base, "gm-1", "my-app"),
            "host.name=h,service.name=claude-agentctl,agentctl.runner=fleet-dispatch,project=my-app,queue.item=gm-1"
        );
        assert_eq!(
            launch(base, "", "my-app"),
            "service.name=claude-agentctl,host.name=h,agentctl.runner=shepherd,project=my-app"
        );
        assert_eq!(launch("", "", ""), "", "no project, no item: nothing");
    }

    #[test]
    fn the_launch_prefix_carries_telemetry_only_on_the_lan() {
        let env = |k: &str| match k {
            "ENABLE_CLAUDEAI_MCP_SERVERS" => Some("false".to_string()),
            "OTEL_EXPORTER_OTLP_ENDPOINT" => Some("http://hp-victus:4318".to_string()),
            "OTEL_LOG_USER_PROMPTS" => Some(String::new()),
            _ => None,
        };
        let off = launch_env(&env, None);
        assert_eq!(
            off,
            format!("{LAUNCH_PREFIX}ENABLE_CLAUDEAI_MCP_SERVERS=false ")
        );
        let on = launch_env(&env, Some("a=b c"));
        assert_eq!(
            on,
            format!("{LAUNCH_PREFIX}ENABLE_CLAUDEAI_MCP_SERVERS=false OTEL_EXPORTER_OTLP_ENDPOINT=http://hp-victus:4318 OTEL_LOG_USER_PROMPTS='' OTEL_RESOURCE_ATTRIBUTES=a=b\\ c ")
        );
    }
}
