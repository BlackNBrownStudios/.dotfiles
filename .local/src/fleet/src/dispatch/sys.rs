//! What the native verbs reach outside the store: the paths the bash entry sets (each the
//! environment's `DISPATCH_*` value, else the entry's default), the conf keys a verb reads, and the
//! programs it runs. A path or key keeps its bash home until the entry goes (P239): the entry and
//! these defaults name the same files.

use crate::ask::sys::{run, Opt, Ran};
use crate::call::say;
use std::path::PathBuf;

pub const TOOL: &str = "fleet-dispatch";
const EX_CONFIG: i32 = 78; // mechanism: sysexits, a conf that is missing or lost a key

/// `${VAR:-default}`: the variable when it is set and not empty.
pub fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

fn home() -> String {
    std::env::var("HOME").unwrap_or_default()
}

fn under_home(rel: &str) -> String {
    format!("{}/{rel}", home())
}

fn or_home(name: &str, rel: &str) -> String {
    var(name).unwrap_or_else(|| under_home(rel))
}

/// `${FLEET_DISPATCH_STATE:-$HOME/.local/state/agentctl/dispatch}`: this machine's dispatch state.
fn state() -> String {
    or_home("FLEET_DISPATCH_STATE", ".local/state/agentctl/dispatch")
}

/// The files a run's end is read from, as `item_end` reads them.
pub struct EndPaths {
    pub harnesses: String,
    pub run_types: String,
    /// A glob (`$HOME/.claude*/projects`): every account's transcripts.
    pub claude_projects: String,
    pub codex_sessions: String,
    pub codex_jq: String,
    pub oc_db: String,
    pub oc_jq: String,
    pub agy_runs: String,
    pub agy_jq: String,
}

impl EndPaths {
    pub fn from_env() -> EndPaths {
        EndPaths {
            harnesses: harnesses(),
            run_types: run_types(),
            claude_projects: or_home("DISPATCH_CLAUDE_PROJECTS", ".claude*/projects"),
            codex_sessions: or_home("DISPATCH_CODEX_SESSIONS", ".codex/sessions"),
            codex_jq: or_home("DISPATCH_CODEX_ROLLOUT_JQ", ".local/lib/codex-rollout.jq"),
            oc_db: or_home("DISPATCH_OPENCODE_DB", ".local/share/opencode/opencode.db"),
            oc_jq: or_home(
                "DISPATCH_OPENCODE_SESSION_JQ",
                ".local/lib/opencode-session.jq",
            ),
            agy_runs: var("DISPATCH_AGY_RUNS").unwrap_or_else(|| {
                agent_core::store::path("agy")
                    .join("runs")
                    .display()
                    .to_string()
            }),
            agy_jq: or_home("DISPATCH_AGY_RESULT_JQ", ".local/lib/agy-result.jq"),
        }
    }
}

/// HARNESSES: the gateway harness map.
pub fn harnesses() -> String {
    or_home("DISPATCH_HARNESSES", ".config/agentctl/harnesses.json")
}

/// DISPATCH_RUN_TYPES: the run-type profiles, the checkout's own file by default (run-types.sh).
pub fn run_types() -> String {
    var("DISPATCH_RUN_TYPES").unwrap_or_else(|| {
        crate::front::local()
            .map(|l| l.join("../.config/fleet-dispatch/run-types.json"))
            .unwrap_or_default()
            .display()
            .to_string()
    })
}

/// DIR: dispatch's synced store.
pub fn dir() -> PathBuf {
    agent_core::store::env_dir("FLEET_DISPATCH_DIR", "dispatch")
}

/// TRAINEE_DIR: each trainee run's patch and base.
pub fn trainee_dir() -> String {
    format!("{}/trainee", state())
}

/// PROVIDER_ENDS: the provider-ends ledger provider_hold_scan writes.
pub fn provider_ends() -> String {
    format!("{}/provider-ends.tsv", state())
}

/// LANE_RUNS and LANE_EVENTS: model-lane's run log and its demote events.
pub fn lane_log(name: &str, file: &str) -> String {
    var(name).unwrap_or_else(|| {
        agent_core::store::path("model-lane")
            .join(file)
            .display()
            .to_string()
    })
}

/// A conf line `DISPATCH_X=value`, quotes off, as dispatch_conf_pairs' sed reads it: a line with
/// anything after its closing quote but blanks (a trailing comment) sets nothing.
fn conf_line(l: &str) -> Option<(&str, &str)> {
    let (k, rest) = l.split_once('=')?;
    let name_ok = k.strip_prefix("DISPATCH_").is_some_and(|n| {
        n.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
    });
    if !name_ok {
        return None;
    }
    let rest = rest.strip_prefix(['"', '\'']).unwrap_or(rest);
    let end = rest.find(['"', '\'']).unwrap_or(rest.len());
    let (v, tail) = rest.split_at(end);
    let tail = tail.strip_prefix(['"', '\'']).unwrap_or(tail);
    tail.chars().all(char::is_whitespace).then_some((k, v))
}

/// The value in force for each of `keys`, as dispatch_conf_load sets it: the environment's when the
/// variable is set (empty too), else a live `dispatch.*` override, else the conf's first line of it.
/// A key nothing sets is exit 78 naming each, as the conf is the one home of the tuning.
pub fn conf(keys: &[&str]) -> Result<Vec<String>, i32> {
    let file = var("DISPATCH_CONF")
        .unwrap_or_else(|| under_home(".config/agentctl/agents/fleet-dispatch.conf"));
    let mut pairs: Vec<(String, String)> = vec![];
    if keys.iter().any(|k| std::env::var_os(k).is_none()) {
        let s = crate::front::settings().map_err(|e| {
            say(TOOL, &e);
            EX_CONFIG
        })?;
        let ov = s.overrides("dispatch").map_err(|e| {
            say(TOOL, &e);
            EX_CONFIG
        })?;
        pairs.extend(ov.into_iter().map(|(k, v)| (s.conf_name(&k), v)));
        let text = std::fs::read(&file).unwrap_or_default();
        let text = String::from_utf8_lossy(&text);
        pairs.extend(
            text.lines()
                .filter_map(conf_line)
                .map(|(k, v)| (k.to_string(), v.to_string())),
        );
    }
    let mut out = vec![];
    let mut missing = vec![];
    for k in keys {
        match std::env::var(k)
            .ok()
            .or_else(|| pairs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()))
        {
            Some(v) => out.push(v),
            None => missing.push(*k),
        }
    }
    if !missing.is_empty() {
        eprintln!("{TOOL}: {file} does not set {} (each a bare KEY=VALUE line, no trailing comment); that conf is the one home of the dispatch tuning and the code holds no default", missing.join(" "));
        return Err(EX_CONFIG);
    }
    Ok(out)
}

/// `$(words 2>/dev/null)`: the child's stdout, its trailing newlines cut, and its exit.
pub fn read(words: &[&str], stdin: Option<&str>) -> Ran {
    let mut r = run(
        words,
        &Opt {
            stdin,
            ..Opt::quiet()
        },
    );
    r.out.truncate(r.out.trim_end_matches('\n').len());
    r
}

/// `words >/dev/null`: the child's exit, its stderr shown.
pub fn quiet(words: &[&str]) -> i32 {
    run(
        words,
        &Opt {
            mute: true,
            ..Opt::default()
        },
    )
    .code
}

/// `words`: the child's exit, what it prints shown.
pub fn shown(words: &[&str]) -> i32 {
    let r = run(words, &Opt::default());
    if !r.out.is_empty() {
        use std::io::Write;
        let _ = std::io::stdout().write_all(r.out.as_bytes());
    }
    r.code
}

/// logline: one line to the journal under the tool's tag; a logger that fails is no failure.
pub fn logline(msg: &str) {
    run(&["logger", "-t", TOOL, "--", msg], &Opt::silent());
}

/// `agent-queue show <slug> --json`: the item, None when the queue has none or cannot be read.
pub fn show(slug: &str) -> Option<crate::json::Value> {
    let r = read(&["agent-queue", "show", slug, "--json"], None);
    (r.code == 0 && !r.out.trim().is_empty())
        .then(|| crate::json::parse(r.out.trim()))
        .flatten()
}

/// The bash's `[[ $w =~ ^[a-z0-9-]+$ ]]` (a harness) and `^[A-Za-z0-9_-]+$` (a session id).
pub fn harness_word(w: &str) -> bool {
    !w.is_empty()
        && w.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn id_word(w: &str) -> bool {
    !w.is_empty()
        && w.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conf_line_sets_its_key_with_quotes_off_and_no_trailing_comment() {
        assert_eq!(conf_line("DISPATCH_A=3"), Some(("DISPATCH_A", "3")));
        assert_eq!(
            conf_line("DISPATCH_TAGS=\"#size/s #low\"  "),
            Some(("DISPATCH_TAGS", "#size/s #low"))
        );
        assert_eq!(conf_line("DISPATCH_B='x'"), Some(("DISPATCH_B", "x")));
        // an unquoted value keeps its trailing blanks, as the sed's greedy class does
        assert_eq!(conf_line("DISPATCH_C=7 "), Some(("DISPATCH_C", "7 ")));
        // NEGATIVE CONTROL: a trailing comment, another prefix, a lower-case name
        assert_eq!(conf_line("DISPATCH_D=\"1\" # why"), None);
        assert_eq!(conf_line("OTHER_E=1"), None);
        assert_eq!(conf_line("DISPATCH_f=1"), None);
        assert_eq!(conf_line("# DISPATCH_G=1"), None);
    }

    #[test]
    fn words_are_the_harness_and_session_id_shapes() {
        assert!(harness_word("opencode-go") && id_word("ses_A-1"));
        // NEGATIVE CONTROL
        assert!(!harness_word("Codex") && !harness_word("") && !id_word("a b") && !id_word("../x"));
    }
}
