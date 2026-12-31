//! Claude Code's launch environment: `.config/shared-hooks/claude-telemetry.sh` holds the exports and the
//! LAN guard (the env a shell sources); this sources it once for a Rust caller ([`sourced`]) and computes
//! the resource labels and launch-line prefix from what it gives. `agent-core telemetry <verb>`:
//!
//! - `attr CURRENT KEY[=VALUE]...`: CURRENT (an OTEL_RESOURCE_ATTRIBUTES value) with each KEY set to
//!   VALUE in turn, or dropped when VALUE is empty or missing; every other attribute kept in order
//! - `launch CURRENT ITEM DIR`: CURRENT labelled for one claude start in DIR: project= for DIR and
//!   queue.item= for ITEM, and with an ITEM service.name=claude-agentctl, agentctl.runner=fleet-dispatch
//! - `launch-env DIR`: the launch-line prefix for a claude started in DIR as a tmux pane command, on the
//!   queue item AGENT_QUEUE_ITEM names, from the sourced file; exit 1 when it cannot be sourced
//!
//! Each prints one line and exits 0 unless said.

use super::{print_lines, usage};
use agent_core::conf::shell_quote;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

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
pub(crate) fn set_attr(attrs: &str, key: &str, value: &str) -> String {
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

/// The project `dir` belongs to, as `agent-core project for-path` gives it.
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

/// `~/.config/shared-hooks/claude-telemetry.sh`, the one home of a Claude start's export environment, of
/// the tools an automated start drops and of the guard that keeps the export on the LAN.
pub fn file(home: &Path) -> PathBuf {
    home.join(FILE)
}

const FILE: &str = ".config/shared-hooks/claude-telemetry.sh";

/// Sources the file in a bash whose HOME is the one it is read from, then prints whether its LAN
/// guard passed (it defines claude_telemetry_launch only then) and the whole environment, NUL
/// separated.
fn source_script() -> String {
    format!(
        ". \"$HOME/{FILE}\" || exit 1\n\
         if declare -F claude_telemetry_launch >/dev/null; then printf 'on\\0'; else printf 'off\\0'; fi\n\
         exec env -0"
    )
}

/// The environment sourcing claude-telemetry.sh gives this process, and whether its LAN guard passed.
pub struct Sourced {
    vars: Vec<(OsString, OsString)>,
    lan: bool,
}

/// The file sourced once; Err names why there is no environment (not deployed, or it failed to source,
/// its own words on stderr), so no start ever waits on telemetry working.
pub fn sourced(home: &Path) -> Result<Sourced, String> {
    let f = file(home);
    if !f.is_file() {
        return Err(format!("{} is missing", f.display()));
    }
    let mut cmd = Command::new("bash");
    cmd.args(["-c", &source_script()]).env("HOME", home);
    cmd.stdin(Stdio::null()).stderr(Stdio::inherit());
    let out = fleet_base::output(&mut cmd)
        .ok()
        .filter(|o| o.status.success());
    let out = out.map_or_else(Vec::new, |o| o.stdout);
    let mut fields = out.split(|b| *b == 0);
    let lan = match fields.next() {
        Some(b"on") => true,
        Some(b"off") => false,
        _ => return Err(format!("{} failed to source", f.display())),
    };
    let vars = fields.filter_map(env_pair).collect();
    Ok(Sourced { vars, lan })
}

/// One `NAME=value` of an `env -0`.
fn env_pair(line: &[u8]) -> Option<(OsString, OsString)> {
    let at = line.iter().position(|b| *b == b'=').filter(|at| *at > 0)?;
    let word = |b: &[u8]| OsStr::from_bytes(b).to_os_string();
    Some((word(&line[..at]), word(&line[at + 1..])))
}

impl Sourced {
    /// One variable of the sourced environment.
    pub fn var(&self, name: &str) -> Option<String> {
        self.vars
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.to_string_lossy().into_owned())
    }

    /// The launch's OTEL_RESOURCE_ATTRIBUTES for a claude in `dir` working `item`; None off the LAN.
    fn labels(&self, dir: &str, item: &str) -> Option<String> {
        let current = self.var("OTEL_RESOURCE_ATTRIBUTES").unwrap_or_default();
        self.lan.then(|| launch(&current, item, &project_of(dir)))
    }

    /// The environment for a claude this process starts in `dir` working `item`: the sourced one, with
    /// the launch labels on the LAN.
    pub fn launch_vars(self, dir: &str, item: &str) -> Vec<(OsString, OsString)> {
        let labels = self.labels(dir, item);
        let mut vars = self.vars;
        if let Some(l) = labels {
            vars.retain(|(k, _)| k != "OTEL_RESOURCE_ATTRIBUTES");
            vars.push(("OTEL_RESOURCE_ATTRIBUTES".into(), l.into()));
        }
        vars
    }

    /// `export NAME=<%q value>...` of every variable the file exports, the LAN-only ones where its
    /// guard passed: a script that runs a claude-starting command under them (the shepherd's pass).
    pub fn exports(&self) -> String {
        let var = |k: &str| self.var(k);
        let mut s = assigns(LAUNCH_VARS, &var) + &assigns(&["CLAUDE_AUTO_DROP_TOOLS"], &var);
        if self.lan {
            s += &assigns(TELEMETRY_VARS, &var);
            s += &assigns(&["OTEL_RESOURCE_ATTRIBUTES"], &var);
        }
        if s.is_empty() {
            return s;
        }
        format!("export {}\n", s.trim_end())
    }

    /// The launch-line prefix for a claude started as a tmux pane command in `dir` working `item`. A
    /// pane runs no rc file and gets the tmux server's environment, which a server started from inside
    /// a Claude session holds that session's identity and no telemetry endpoint in (measured
    /// 2026-11-08: 16 of 16 live queue sessions exported no cost), so only its launch line carries these.
    pub fn prefix(&self, dir: &str, item: &str) -> String {
        launch_env(&|k: &str| self.var(k), self.labels(dir, item).as_deref())
    }
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let line = match a.as_slice() {
        ["attr", current, edits @ ..] if !edits.is_empty() => edit(current, edits),
        ["launch", current, item, dir] => launch(current, item, &project_of(dir)),
        ["launch-env", dir] => {
            let item = std::env::var("AGENT_QUEUE_ITEM").unwrap_or_default();
            match sourced(&agent_core::session::home()) {
                Ok(s) => s.prefix(dir, &item),
                Err(why) => {
                    eprintln!("telemetry: no launch env: {why}");
                    return 1;
                }
            }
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
