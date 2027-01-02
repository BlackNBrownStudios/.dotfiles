//! Claude Code's launch environment, the one definition of it: the launch defaults every start shares,
//! the OTel export and the LAN guard that keeps it on the home LAN ([`computed`]), the resource labels
//! and the launch-line prefix. A shell takes it by one line, `eval "$(agent-core telemetry env)"` (`.ai-rc`,
//! the agentctl unit); a Rust caller computes it in-process ([`sourced`], and [`headless`] for agentctl-run,
//! whose caller may hold none of it). `agent-core telemetry <verb>`:
//!
//! - `env`: `export NAME=<%q value>` lines for this process's environment and, on the LAN, the shell
//!   function `claude_telemetry_launch [dir]` that prints the labels of one start (`launch` below)
//! - `launch CURRENT ITEM DIR`: CURRENT labelled for one claude start in DIR: project= for DIR and
//!   queue.item= for ITEM, and with an ITEM service.name=claude-agentctl, agentctl.runner=fleet-dispatch
//! - `launch-env DIR`: the launch-line prefix for a claude started in DIR as a tmux pane command, on the
//!   queue item AGENT_QUEUE_ITEM names
//!
//! Each exits 0.
//!
//! THE LAN GUARD IS LOAD-BEARING FOR CONTENT PRIVACY: READ BEFORE WIDENING IT. The OTEL_LOG_* exports put
//! real prompt and response text into the self-hosted Langfuse on the home LAN; work sessions on a
//! corporate machine must never export. [`COLLECTOR`] resolving to its home address ([`home_answers`]) is the
//! only thing enforcing that, and every consumer gets the same guard because this is its one copy.
//!
//! Why the export is set for every process and not only interactive shells: systemd user services run
//! neither interactive nor login shells, and over 7 days 835 of 886 registered sessions were headless
//! runs that exported nothing, 47% of the fleet's token volume reporting no cost.

use super::{print_lines, usage};
use agent_core::conf::shell_quote;
use std::ffi::OsString;
use std::path::Path;
use std::process::{Command, Stdio};

/// Drops a parent Claude session's identity: a tmux server started from inside one holds its id,
/// CHILD_SESSION and ATTENDED flags and messaging socket.
const LAUNCH_PREFIX: &str = "claude-acct scope env -u CLAUDECODE -u CLAUDE_PID -u CLAUDE_CODE_SESSION_ID -u CLAUDE_CODE_CHILD_SESSION -u CLAUDE_CODE_SESSION_ATTENDED -u CLAUDE_CODE_BRIDGE_SESSION_ID -u CLAUDE_CODE_MESSAGING_SOCKET -u CLAUDE_CODE_MESSAGING_TOKEN -u CLAUDE_CODE_OAUTH_TOKEN ";

/// The launch settings every start carries, on or off the LAN. CLAUDE_AUTO_DROP_TOOLS is read by
/// the launcher (as --disallowedTools), never by claude, so it is not here.
const LAUNCH_VARS: &[&str] = &["ENABLE_CLAUDEAI_MCP_SERVERS", "CLAUDE_CODE_ARTIFACT"];

/// The collector's name on the home router's DNS, which the guard looks up and the endpoint names. Never
/// the bare `hp-victus`: Tailscale's MagicDNS answers that with the tailnet address, at home and away
/// alike, so the guard read away at home (ar-13412). By this name a session started at home stops
/// exporting once its machine leaves, which is the intent: content is exported on the home LAN only.
const COLLECTOR: &str = "hp-victus.lan";

/// The telemetry exports, set only where the LAN guard passed, each with its value; the export
/// interval keeps a launch-time value ([`computed`]).
const TELEMETRY: &[(&str, &str)] = &[
    ("CLAUDE_CODE_ENABLE_TELEMETRY", "1"),
    // Alloy on the home-k3s binds the OTLP port as a hostPort on every node; hp-victus is the stable
    // pick. It fans out to Prometheus and Loki (home-config apps/alloy). The host is [`COLLECTOR`].
    ("OTEL_EXPORTER_OTLP_ENDPOINT", "http://hp-victus.lan:4318"),
    ("OTEL_EXPORTER_OTLP_PROTOCOL", "http/protobuf"),
    ("OTEL_METRICS_EXPORTER", "otlp"),
    ("OTEL_LOGS_EXPORTER", "otlp"),
    // Claude Code defaults to delta temporality and otelcol.exporter.prometheus forwards only
    // cumulative: without this only target_info lands and every counter is dropped.
    (
        "OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE",
        "cumulative",
    ),
    // The SDK default is one export a minute, so a run that ends sooner never logs its cost;
    // cumulative counters make a repeat export restate the total, never double count.
    ("OTEL_METRIC_EXPORT_INTERVAL", "5000"),
    // Traces to Langfuse through the same receiver; tracing is beta and off without the flag.
    ("CLAUDE_CODE_ENHANCED_TELEMETRY_BETA", "1"),
    ("OTEL_TRACES_EXPORTER", "otlp"),
    // Full-fidelity content (see the privacy note above before touching these).
    ("OTEL_LOG_USER_PROMPTS", "1"),
    ("OTEL_LOG_ASSISTANT_RESPONSES", "1"),
    ("OTEL_LOG_TOOL_DETAILS", "1"),
    ("OTEL_LOG_TOOL_CONTENT", "1"),
];

/// The telemetry exports' names.
fn telemetry_vars() -> Vec<&'static str> {
    TELEMETRY.iter().map(|(k, _)| *k).collect()
}

/// The tools every automated start runs without, as --disallowedTools (fleet-dispatch's dropped_tools,
/// agentctl-run's claude harness, a claude-acct move). Their schemas ride on every turn of a session that
/// never calls them: in the 7 days to 2026-11-06 Workflow had 1 call and ScheduleWakeup 43 across about
/// 2,900 sessions, for about 10K chars a turn; Artifact had 11 calls a week, all from queue sessions.
const AUTO_DROP_TOOLS: &str = "Workflow,ScheduleWakeup,Artifact";

/// Whether `v` is a comma list of tool names, the only CLAUDE_AUTO_DROP_TOOLS that reaches a command line.
pub(crate) fn tool_list(v: &str) -> bool {
    v.split(',')
        .all(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// The environment one Claude start gets: each export with its value, and whether the LAN guard passed.
pub(crate) struct Computed {
    pub exports: Vec<(String, String)>,
    pub lan: bool,
}

/// The exports for a process whose environment `get` reads, `lan` the guard's answer.
/// - ENABLE_CLAUDEAI_MCP_SERVERS: the claude.ai connectors add about 2.7k tokens to every call and 2905
///   sessions made 10 connector calls in 30 days; settings `env` is read after they load (2026-11-02).
/// - CLAUDE_CODE_ARTIFACT: its schema is about 13K tokens on every call and 13 sessions used it in 7 days.
///
/// Both are off unless set at launch; CLAUDE_AUTO_DROP_TOOLS keeps a launch-time value, empty too, and a
/// value that is not a tool list drops none, said on stderr.
pub(crate) fn computed(get: &dyn Fn(&str) -> Option<String>, lan: bool) -> Computed {
    let or = |k: &str, d: &str| {
        get(k)
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| d.to_string())
    };
    let mut drop = get("CLAUDE_AUTO_DROP_TOOLS").unwrap_or_else(|| AUTO_DROP_TOOLS.to_string());
    if !drop.is_empty() && !tool_list(&drop) {
        eprintln!("agent-core telemetry: CLAUDE_AUTO_DROP_TOOLS is not a comma list of tool names: {drop}; dropping none");
        drop.clear();
    }
    let mut exports = vec![
        (
            "ENABLE_CLAUDEAI_MCP_SERVERS".to_string(),
            or("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
        ),
        (
            "CLAUDE_CODE_ARTIFACT".to_string(),
            or("CLAUDE_CODE_ARTIFACT", "0"),
        ),
        ("CLAUDE_AUTO_DROP_TOOLS".to_string(), drop),
    ];
    if lan {
        for (k, v) in TELEMETRY {
            let v = if *k == "OTEL_METRIC_EXPORT_INTERVAL" {
                or(k, v)
            } else {
                v.to_string()
            };
            exports.push((k.to_string(), v));
        }
        // service.name tells an unattended runner from a session the human sits at; agentctl.runner names
        // the runner (agentctl@.service sets AGENTCTL_NAME). project and queue.item are per launch
        // ([`launch`]), never set here: this env is inherited by a tmux server, so a value set now would
        // label a session started later in another directory, and an inherited one is dropped.
        let service = format!(
            "service.name={}",
            or("CLAUDE_TELEMETRY_SERVICE", "claude-code")
        );
        let host = format!("host.name={}", crate::hosts::host_name());
        let runner = format!(
            "agentctl.runner={}",
            get("AGENTCTL_NAME").unwrap_or_default()
        );
        let attrs = edit(
            &get("OTEL_RESOURCE_ATTRIBUTES").unwrap_or_default(),
            &[&service, &host, &runner, "project", "queue.item"],
        );
        exports.push(("OTEL_RESOURCE_ATTRIBUTES".to_string(), attrs));
    }
    Computed { exports, lan }
}

/// [`COLLECTOR`] resolves, within 0.3s, to CC_OTLP_ADDR, its address in the private command-center env. Off
/// the home LAN the resolver blocks about 8s on the name, which would stall every shell and runner, hence
/// the cut; a cut lookup is asked once more, since one stalled lookup kept a queue session dark for its
/// whole 98 minutes (ar-11353). An answer counts only when it holds the home address: a resolver on
/// another network can answer the name too (ar-12654). CC_OTLP_ADDR must never be the tailnet
/// address, which answers away from home as well. Any line of the answer counts. No address configured: false, with no lookup.
fn home_answers(home: &Path) -> bool {
    let text = std::fs::read_to_string(home.join(".config/command-center/env")).unwrap_or_default();
    let addr = agent_core::conf::kv(&text, &["CC_OTLP_ADDR"], &home.to_string_lossy())
        .remove("CC_OTLP_ADDR")
        .unwrap_or_default();
    if addr.is_empty() {
        return false;
    }
    let ask = || {
        let mut c = Command::new("timeout");
        c.args(["0.3", "getent", "ahostsv4", COLLECTOR]);
        c.stdin(Stdio::null()).stderr(Stdio::null());
        fleet_base::output(&mut c).ok()
    };
    let mut got = ask();
    if got.as_ref().and_then(|o| o.status.code()) == Some(124) {
        got = ask();
    }
    got.filter(|o| o.status.success())
        .is_some_and(|o| answers(&String::from_utf8_lossy(&o.stdout), &addr))
}

/// Whether a `getent ahostsv4` answer lists `addr`.
fn answers(got: &str, addr: &str) -> bool {
    got.lines().any(|l| {
        l.strip_prefix(addr)
            .is_some_and(|r| r.starts_with(char::is_whitespace))
    })
}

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

/// What a headless call in `dir` (agentctl-run) adds to the environment `get` reads: nothing when its caller
/// already exports, else the launch environment, labelled for the call. A call started outside the agentctl
/// unit and a shell inherits none: an answered ask's resume ran 2.5 hours dark that way (ar-13605).
/// A caller that turned the export off ([`opted_out`]) gets the launch defaults alone, with no lookup.
pub(crate) fn headless(
    get: &dyn Fn(&str) -> Option<String>,
    home: &Path,
    dir: &str,
) -> Vec<(String, String)> {
    if get("OTEL_EXPORTER_OTLP_ENDPOINT").is_some_and(|v| !v.is_empty()) {
        return Vec::new();
    }
    let lan = !opted_out(get) && home_answers(home);
    headless_exports(get, lan, &|| project_of(dir))
}

/// Whether a caller with no endpoint chose that: an empty endpoint, or its own CLAUDE_CODE_ENABLE_TELEMETRY.
/// Its prompts must not be exported over its choice.
fn opted_out(get: &dyn Fn(&str) -> Option<String>) -> bool {
    [
        "OTEL_EXPORTER_OTLP_ENDPOINT",
        "CLAUDE_CODE_ENABLE_TELEMETRY",
    ]
    .iter()
    .any(|k| get(k).is_some())
}

/// [`headless`] for a caller that exports nothing, `lan` the guard's answer. The runner label stays the
/// call's own name (AGENTCTL_NAME), never [`launch`]'s fleet-dispatch.
fn headless_exports(
    get: &dyn Fn(&str) -> Option<String>,
    lan: bool,
    project: &dyn Fn() -> String,
) -> Vec<(String, String)> {
    let unattended = |k: &str| {
        get(k).or_else(|| (k == "CLAUDE_TELEMETRY_SERVICE").then(|| "claude-agentctl".to_string()))
    };
    let mut exports = computed(&unattended, lan).exports;
    if let Some((_, attrs)) = exports
        .iter_mut()
        .find(|(k, _)| k == "OTEL_RESOURCE_ATTRIBUTES")
    {
        let project = format!("project={}", project());
        let item = format!("queue.item={}", get("AGENT_QUEUE_ITEM").unwrap_or_default());
        *attrs = edit(attrs, &[&project, &item]);
    }
    exports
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
        s += &assigns(&telemetry_vars(), env);
        s += &format!("OTEL_RESOURCE_ATTRIBUTES={} ", shell_quote(l));
    }
    s
}

/// This process's environment with the launch environment set on it, and whether the LAN guard passed.
pub struct Sourced {
    vars: Vec<(OsString, OsString)>,
    lan: bool,
}

/// The launch environment for this process, its guard read against `home`'s command-center env.
pub fn sourced(home: &Path) -> Sourced {
    let get = |k: &str| std::env::var(k).ok();
    let c = computed(&get, home_answers(home));
    let mut vars: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(k, _)| !c.exports.iter().any(|(n, _)| k == n.as_str()))
        .collect();
    vars.extend(c.exports.into_iter().map(|(k, v)| (k.into(), v.into())));
    Sourced { vars, lan: c.lan }
}

/// The `env` verb's text: an `export` per variable, and on the LAN the launch-label function, which runs
/// this binary by its own path.
fn env_text(c: &Computed, exe: &str) -> String {
    let mut s: String = c
        .exports
        .iter()
        .map(|(k, v)| format!("export {k}={}\n", shell_quote(v)))
        .collect();
    if c.lan {
        s += &format!(
            "claude_telemetry_launch() {{ {} telemetry launch \"${{OTEL_RESOURCE_ATTRIBUTES:-}}\" \"${{AGENT_QUEUE_ITEM:-}}\" \"${{1:-$PWD}}\"; }}\n",
            shell_quote(exe)
        );
    }
    s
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

    /// `export NAME=<%q value>...` of every launch variable, the LAN-only ones where the guard
    /// passed: a script that runs a claude-starting command under them (the shepherd's pass).
    pub fn exports(&self) -> String {
        let var = |k: &str| self.var(k);
        let mut s = assigns(LAUNCH_VARS, &var) + &assigns(&["CLAUDE_AUTO_DROP_TOOLS"], &var);
        if self.lan {
            s += &assigns(&telemetry_vars(), &var);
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
        ["env"] => {
            let get = |k: &str| std::env::var(k).ok();
            let c = computed(&get, home_answers(&agent_core::session::home()));
            let exe = fleet_base::checkout::own_exe().unwrap_or_else(|_| "agent-core".into());
            crate::out(&env_text(&c, &exe.to_string_lossy()));
            return 0;
        }
        ["launch", current, item, dir] => launch(current, item, &project_of(dir)),
        ["launch-env", dir] => {
            let item = std::env::var("AGENT_QUEUE_ITEM").unwrap_or_default();
            sourced(&agent_core::session::home()).prefix(dir, &item)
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
            "OTEL_EXPORTER_OTLP_ENDPOINT" => Some("http://hp-victus.lan:4318".to_string()),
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
            format!("{LAUNCH_PREFIX}ENABLE_CLAUDEAI_MCP_SERVERS=false OTEL_EXPORTER_OTLP_ENDPOINT=http://hp-victus.lan:4318 OTEL_LOG_USER_PROMPTS='' OTEL_RESOURCE_ATTRIBUTES=a=b\\ c ")
        );
    }

    #[test]
    fn the_guard_counts_only_an_answer_that_lists_the_home_address() {
        assert!(answers(
            "10.0.0.9        STREAM hp-victus.lan\n",
            "10.0.0.9"
        ));
        assert!(
            !answers(
                "100.67.175.8    STREAM hp-victus.example.ts.net\n",
                "10.0.0.9"
            ),
            "the tailnet address is not the home one"
        );
        assert!(
            answers(
                "172.17.0.1      STREAM hp-victus.lan\n10.0.0.9        STREAM\n",
                "10.0.0.9"
            ),
            "any line counts, not only the first"
        );
        assert!(!answers(
            "10.0.0.98       STREAM hp-victus.example\n",
            "10.0.0.9"
        ));
        assert!(
            !answers("10.0.0.90  STREAM x\n", "10.0.0.9"),
            "a longer address is another one"
        );
        assert!(!answers("", "10.0.0.9"));
    }

    #[test]
    fn the_endpoint_is_the_name_the_guard_looks_up() {
        let endpoint = TELEMETRY
            .iter()
            .find(|(k, _)| *k == "OTEL_EXPORTER_OTLP_ENDPOINT")
            .map(|(_, v)| v.to_string());
        assert_eq!(endpoint, Some(format!("http://{COLLECTOR}:4318")));
    }

    #[test]
    fn off_the_lan_only_the_launch_defaults_are_set_and_no_prompt_content_flag() {
        let none = |_: &str| None;
        let c = computed(&none, false);
        let names: Vec<&str> = c.exports.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            names,
            [
                "ENABLE_CLAUDEAI_MCP_SERVERS",
                "CLAUDE_CODE_ARTIFACT",
                "CLAUDE_AUTO_DROP_TOOLS"
            ]
        );
        assert_eq!(c.exports[0].1, "false");
        assert_eq!(c.exports[1].1, "0");
        assert_eq!(c.exports[2].1, AUTO_DROP_TOOLS);
        assert!(!env_text(&c, "/x/agent-core").contains("claude_telemetry_launch"));
    }

    #[test]
    fn on_the_lan_every_export_is_set_and_labels_are_kept_or_dropped() {
        let get = |k: &str| match k {
            "OTEL_RESOURCE_ATTRIBUTES" => {
                Some("deployment.environment=lab,project=stale,queue.item=old".into())
            }
            "AGENTCTL_NAME" => Some("shepherd".into()),
            "OTEL_METRIC_EXPORT_INTERVAL" => Some("1000".into()),
            _ => None,
        };
        let c = computed(&get, true);
        let v = |n: &str| {
            c.exports
                .iter()
                .find(|(k, _)| k == n)
                .map(|(_, v)| v.clone())
        };
        for (k, _) in TELEMETRY {
            assert!(v(k).is_some(), "{k} is exported on the LAN");
        }
        assert_eq!(v("OTEL_LOG_USER_PROMPTS").as_deref(), Some("1"));
        assert_eq!(
            v("OTEL_EXPORTER_OTLP_METRICS_TEMPORALITY_PREFERENCE").as_deref(),
            Some("cumulative")
        );
        assert_eq!(
            v("OTEL_METRIC_EXPORT_INTERVAL").as_deref(),
            Some("1000"),
            "a launch-time interval wins"
        );
        let host = crate::hosts::host_name();
        assert_eq!(
            v("OTEL_RESOURCE_ATTRIBUTES").unwrap(),
            format!("deployment.environment=lab,service.name=claude-code,host.name={host},agentctl.runner=shepherd")
        );
        let text = env_text(&c, "/x/agent-core");
        assert!(text.contains("export OTEL_LOG_USER_PROMPTS=1\n"));
        assert!(text.contains("claude_telemetry_launch() { /x/agent-core telemetry launch "));
    }

    #[test]
    fn a_headless_call_whose_caller_exports_nothing_gets_the_whole_environment_under_its_own_name()
    {
        let get = |k: &str| match k {
            "AGENTCTL_NAME" => Some("ask-resume".to_string()),
            "AGENT_QUEUE_ITEM" => Some("ask-resume-b6dc17".to_string()),
            _ => None,
        };
        let find = |e: &[(String, String)], n: &str| {
            e.iter().find(|(k, _)| k == n).map(|(_, v)| v.clone())
        };
        let on = headless_exports(&get, true, &|| "my-app".into());
        for (k, _) in TELEMETRY {
            assert!(find(&on, k).is_some(), "{k} is exported on the LAN");
        }
        let host = crate::hosts::host_name();
        assert_eq!(
            find(&on, "OTEL_RESOURCE_ATTRIBUTES").unwrap(),
            format!("service.name=claude-agentctl,host.name={host},agentctl.runner=ask-resume,project=my-app,queue.item=ask-resume-b6dc17")
        );
        let off = headless_exports(&get, false, &|| panic!("no label off the LAN"));
        assert!(!off.iter().any(|(k, _)| k.starts_with("OTEL_")));
        assert_eq!(
            find(&off, "CLAUDE_AUTO_DROP_TOOLS").unwrap(),
            AUTO_DROP_TOOLS
        );
    }

    #[test]
    fn a_headless_call_keeps_what_its_caller_already_exports() {
        let get = |k: &str| (k == "OTEL_EXPORTER_OTLP_ENDPOINT").then(|| "http://x:4318".into());
        assert!(headless(&get, Path::new("/nonexistent"), "/").is_empty());
    }

    #[test]
    fn a_launch_time_value_wins_and_a_bad_drop_list_drops_none() {
        let set =
            |k: &'static str, val: &'static str| move |n: &str| (n == k).then(|| val.to_string());
        let c = computed(&set("ENABLE_CLAUDEAI_MCP_SERVERS", "true"), false);
        assert_eq!(c.exports[0].1, "true");
        let c = computed(&set("CLAUDE_AUTO_DROP_TOOLS", ""), false);
        assert_eq!(c.exports[2].1, "", "an empty value keeps every tool");
        let c = computed(&set("CLAUDE_AUTO_DROP_TOOLS", "Workflow"), false);
        assert_eq!(c.exports[2].1, "Workflow");
        for bad in [
            "Bash(rm:*);x",
            "Workflow,",
            ",Workflow",
            "Workflow,,Artifact",
            "Workflow Artifact",
        ] {
            let get = move |n: &str| (n == "CLAUDE_AUTO_DROP_TOOLS").then(|| bad.to_string());
            assert_eq!(computed(&get, false).exports[2].1, "", "{bad}");
        }
    }
}
