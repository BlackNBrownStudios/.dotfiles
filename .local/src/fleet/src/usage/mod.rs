//! agent-usage: what a Claude session cost, in tokens, models, wall time and dollars, and what the
//! fleet pays this month (`budget`). Native in full: [`cli`] serves every verb in [`VERBS`], and
//! `usage.txt` is the one usage text.
//!
//! Two sources, and they are not equivalent:
//! 1. Prometheus: Claude Code's own OTel metrics, keyed by `session_id`, which is also the
//!    transcript's file name and the registry's `.session_id`. Complete: it counts the main thread,
//!    subagents and auxiliary calls, and carries the dollars Claude Code computed.
//! 2. The transcript: local, and older than telemetry, but the main thread only. On one measured
//!    session its output equalled Prometheus's `query_source="main"` exactly (227,983 tokens) while
//!    that session's subagents had spent another 7.4M tokens and $10.32, 16% of the cost.
//!
//! So a transcript figure is an undercount and always says `usage_partial: true`.
//!
//! There is no price table. One was tried on a session Claude Code billed at $68.49 and said
//! $164.66: the token sums matched, the published rates do not rebuild what is billed. A session
//! without telemetry has cost `null`, shown as `-`.
//!
//! `rows` and `rollup` are on the cockpit's render path (every fzf reload and keypress): they read
//! the registry and nothing else. `session` and `backfill` may query Prometheus.

pub mod backfill;
pub mod budget;
pub mod burn;
mod burn_lanes;
mod burn_peers;
mod burn_report;
mod burn_scan;
mod burn_sources;
pub mod changelog;
mod check;
pub(crate) mod command_words;
pub mod export;
mod fleet_cost;
pub mod langfuse;
pub mod registry;
pub mod requests;
pub mod session;
pub mod spend;
pub mod tokens;
pub mod transcript;
mod wakes;

use std::path::{Path, PathBuf};

use crate::front::Verb;

/// The verbs the front runs here.
pub const VERBS: &[(&str, Verb)] = &[
    ("burn", burn::run),
    ("session", session::run),
    ("rows", registry::rows_verb),
    ("rollup", registry::rollup_verb),
    ("changelog", changelog::run),
    ("backfill", backfill::run),
    ("tokens", tokens::run),
    ("langfuse", langfuse::run),
    ("spend", spend::run),
    ("export", export::run),
    ("fleet-cost", fleet_cost::run),
    ("wakes", wakes::run),
    ("budget", budget::run),
];

const USAGE_TEXT: &str = include_str!("usage.txt");

/// The whole command line: a verb in [`VERBS`] runs, no verb or `-h` prints the usage, and an
/// unknown one is refused with it.
pub fn cli(args: &[String]) -> i32 {
    let (verb, rest) = match args.split_first() {
        Some((verb, rest)) => (verb.as_str(), rest),
        None => ("", args),
    };
    if matches!(verb, "" | "-h" | "--help" | "help") {
        return put(USAGE_TEXT);
    }
    match VERBS.iter().find(|(name, _)| *name == verb) {
        Some((_, run)) => run(rest),
        None => {
            eprint!("agent-usage: unknown command '{verb}'\n{USAGE_TEXT}");
            1
        }
    }
}

/// A verb's command line: its one positional (the last wins) and its flags.
#[derive(Debug, Default, PartialEq)]
struct Args {
    what: String,
    set: Vec<(String, String)>,
}

impl Args {
    /// The value of `flag`, `default` when it was not given or was given empty.
    fn value<'a>(&'a self, flag: &str, default: &'a str) -> &'a str {
        self.set
            .iter()
            .rev()
            .find(|(k, _)| k == flag)
            .map(|(_, v)| v.as_str())
            .filter(|v| !v.is_empty())
            .unwrap_or(default)
    }

    fn has(&self, flag: &str) -> bool {
        self.set.iter().any(|(k, _)| k == flag)
    }
}

/// `args` against the flags a verb takes: `valued` ones eat the next argument, `switches` do not.
/// An unknown flag is said and returns the exit code.
fn args(args: &[String], valued: &[&str], switches: &[&str]) -> Result<Args, i32> {
    let mut got = Args::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if valued.contains(&a.as_str()) {
            got.set
                .push((a.clone(), it.next().cloned().unwrap_or_default()));
        } else if switches.contains(&a.as_str()) {
            got.set.push((a.clone(), String::new()));
        } else if a.starts_with('-') {
            eprintln!("agent-usage: unknown flag '{a}'");
            return Err(2);
        } else {
            got.what = a.clone();
        }
    }
    Ok(got)
}

/// Write a verb's whole output and return its exit code. A reader that left early (`rows | head`) is
/// no failure; `println!` panics on one.
fn put(text: &str) -> i32 {
    use std::io::{ErrorKind, Write};
    let mut out = std::io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Err(e) if e.kind() != ErrorKind::BrokenPipe => {
            eprintln!("agent-usage: stdout: {e}");
            1
        }
        _ => 0,
    }
}

/// The `*.jsonl` files one level under the folders of `root` whose name `dir` passes and whose mtime
/// (epoch seconds) `fresh` passes, in byte order.
fn jsonl_under(
    root: &Path,
    dir: impl Fn(&str) -> bool,
    fresh: impl Fn(f64) -> bool,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for d in std::fs::read_dir(root).into_iter().flatten().flatten() {
        if !dir(&d.file_name().to_string_lossy()) {
            continue;
        }
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
            let p = f.path();
            let new = f
                .metadata()
                .ok()
                .filter(|m| m.is_file())
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .is_some_and(|t| fresh(t.as_secs_f64()));
            if new && p.extension().is_some_and(|e| e == "jsonl") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

/// Where Claude Code keeps its transcripts: `$PROJECTS_ROOT`, else `~/.claude/projects`.
fn projects_root() -> PathBuf {
    std::env::var_os("PROJECTS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(fleet_base::var("HOME")).join(".claude/projects"))
}

/// A verb called without its positional: its usage line, exit 2.
fn usage(line: &str) -> i32 {
    eprintln!("usage: agent-usage {line}");
    2
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn flags_take_their_value_and_the_last_positional_wins() {
        let a = args(
            &v(&["one", "--since", "5", "--json", "two"]),
            &["--since"],
            &["--json"],
        )
        .unwrap();
        assert_eq!(a.what, "two");
        assert_eq!(a.value("--since", "0"), "5");
        assert!(a.has("--json"));
        assert_eq!(a.value("--until", "9"), "9");
    }

    #[test]
    fn a_flag_with_no_value_reads_its_default_and_an_unknown_one_is_refused() {
        let a = args(&v(&["p", "--since"]), &["--since"], &[]).unwrap();
        assert_eq!(a.value("--since", "0"), "0");
        assert_eq!(args(&v(&["--nope"]), &["--since"], &[]), Err(2));
    }
}
