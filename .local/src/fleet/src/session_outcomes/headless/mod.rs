//! One registry-shaped line per session of a headless launcher, none of which has a Stop hook:
//! opencode's DBs (the shared one, and each lane sandbox's own), Codex's rollouts and agy's run logs.
//! A source that cannot be read (a DB opencode's next upgrade reshapes) loses only its own lines,
//! never every Claude session's row, and nothing reads as zero: no line is written, and a note says so.

pub mod agy;
mod codex;
pub mod opencode;
#[cfg(test)]
mod tests;
mod workers;

use super::{harness_map, print, reads::time_use_row, warn};
use crate::call::Call;
use crate::dispatch::{ladder, sys};
use crate::json::{self, count, Value};
use agent_core::transcript::{prs, Commands};
use std::path::{Path, PathBuf};

/// The most of a source's error a note repeats.
const NOTE_CHARS: usize = 120; // mechanism: one line of a note, never a cut of a row

/// Where each launcher keeps its runs, for the rows here and for a session's conversation
/// (hub-core `conversation`).
pub struct Stores {
    /// opencode's DBs: the shared one, then each lane sandbox's own.
    pub opencode: Vec<String>,
    /// Codex's rollouts, by day.
    pub codex: PathBuf,
    /// The logs agent-agy keeps of fleet-dispatch's agy runs.
    pub agy: PathBuf,
}

impl Stores {
    pub fn load() -> Stores {
        Stores::of(&harness_map())
    }

    fn of(map: &Value) -> Stores {
        let home = agent_core::session::home();
        let at =
            |name: &str, rel: &str| sys::var(name).map_or_else(|| home.join(rel), PathBuf::from);
        let shared = at("SO_OPENCODE_DB", ".local/share/opencode/opencode.db");
        let mut opencode = vec![shared.display().to_string()];
        opencode.extend(ladder::harness_run_dbs(map));
        Stores {
            opencode,
            codex: at("SO_CODEX_SESSIONS", ".codex/sessions"),
            agy: match sys::var("SO_AGY_RUNS") {
                Some(d) => d.into(),
                None => agent_core::store::path("agy").join("runs"),
            },
        }
    }

    /// The rollout of Codex thread `id`; None when there is none, an error for a dir it cannot list.
    pub fn rollout(&self, id: &str) -> Result<Option<PathBuf>, String> {
        let tail = format!("-{id}.jsonl");
        let named = |n: &str| n.starts_with("rollout-") && n.ends_with(&tail);
        Ok(files(&self.codex, &named)?.pop())
    }
}

/// Whether `id` can be a session's, whichever harness made it (`ses_...`, `agy_...`, a uuid). It
/// becomes a file name, a query's text and a command's argument, so nothing else reaches one.
pub fn plain_id(id: &str) -> bool {
    let fits = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    !id.is_empty() && !id.starts_with('-') && id.bytes().all(fits)
}

/// The stores and what reading their rows needs.
struct Sources {
    /// The harness map: Codex's prices.
    map: Value,
    stores: Stores,
    commands: Commands,
}

impl Sources {
    fn load() -> Sources {
        let map = harness_map();
        Sources {
            stores: Stores::of(&map),
            map,
            commands: super::reads::commands(),
        }
    }

    /// Every source's rows, and what could not be read added to `notes`.
    fn rows(&self, notes: &mut Vec<String>) -> Vec<Value> {
        let mut out = Vec::new();
        let mut take = |what: &str, got: Result<Vec<Value>, String>| match got {
            Ok(rows) => out.extend(rows),
            Err(e) => note(notes, format!("{what}: {}", brief(&e))),
        };
        for db in &self.stores.opencode {
            take(
                &format!("opencode rows unread from {db}"),
                opencode::rows(db),
            );
        }
        let prices = self.map.at("harnesses").at("codex").at("prices");
        take(
            "codex rows unread",
            codex::rows(&self.stores.codex, prices, &self.commands),
        );
        take(
            "agy rows unread",
            agy::rows(&self.stores.agy, &self.commands),
        );
        out
    }
}

/// `headless-rows`: this machine's rows alone, the read a lease holder's `run` makes of a worker.
pub fn verb(_: &[String]) -> i32 {
    print(&Sources::load().rows(&mut Vec::new()));
    0
}

/// `store headless-rows NOTES`: this machine's rows and every fleet worker's.
pub fn op(c: &Call) -> Result<i32, String> {
    let file = c.word(0, "NOTES")?;
    let mut notes = Vec::new();
    let mut rows = Sources::load().rows(&mut notes);
    rows.extend(workers::rows(&mut notes));
    print(&rows);
    let text: String = notes.iter().map(|n| format!("{n}\n")).collect();
    std::fs::write(file, text).map_err(|e| format!("headless-rows: {file}: {e}"))?;
    Ok(0)
}

/// What went unread, for the run's own line and for stderr.
fn note(notes: &mut Vec<String>, msg: String) {
    warn(&msg);
    notes.push(msg);
}

/// An error's start, on one line.
fn brief(e: &str) -> String {
    json::head(&e.trim().replace('\n', " "), NOTE_CHARS).to_string()
}

/// The registry project a session's directory belongs to; null for a row that names none.
fn project(dir: &Value) -> Value {
    match dir.as_str() {
        Some(d) => Value::Str(project_map::project_for_path(d)),
        None => Value::Null,
    }
}

/// jq's `+` over numbers that may be missing: null only when none is there.
fn total<'a>(parts: impl IntoIterator<Item = &'a Value>) -> Value {
    let known: Vec<f64> = parts.into_iter().filter_map(Value::as_f64).collect();
    if known.is_empty() {
        return Value::Null;
    }
    Value::Num(known.iter().sum())
}

/// The PRs the output of PR calls printed.
fn claims(outputs: impl IntoIterator<Item = String>) -> Value {
    let mut found: Vec<prs::Claim> = outputs.into_iter().flat_map(|o| prs::pr_refs(&o)).collect();
    found.sort();
    found.dedup();
    super::reads::claims_value(&found)
}

/// The files under `dir` whose name `keep` takes, sorted; none for a missing dir.
fn files(dir: &Path, keep: &dyn Fn(&str) -> bool) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    if dir.is_dir() {
        super::reads::walk(dir, keep, &mut out)?;
    }
    out.sort();
    Ok(out)
}

/// The commands of `class`.
fn of_class<'a>(cmds: &'a [Command], class: &'a str) -> impl Iterator<Item = &'a Command> + 'a {
    cmds.iter().filter(move |c| c.class == class)
}

/// One shell command a run ran. `exit` is None when the log has no exit code for it.
struct Command {
    exit: Option<f64>,
    class: &'static str,
}

impl Command {
    fn failed(&self) -> bool {
        self.exit.is_some_and(|x| x != 0.0)
    }
}

/// What a run did, as its log counts it. A fact the log lacks is null, never 0.
struct Did {
    api_errors: Value,
    tool_errors: Value,
    tool_calls: Value,
    test_failures: Value,
    messages: Value,
    tokens: Value,
    work_min: Value,
}

impl Did {
    /// `metrics` in the shape a Claude transcript's read gives, so one row builder reads every
    /// harness. Its `prs` stay empty: a headless run's are on the row itself.
    fn metrics(self, cmds: &[Command]) -> Value {
        let of = |class| count(of_class(cmds, class).count());
        let hard_errors = vec![
            ("api_error", self.api_errors),
            ("denied", Value::Null),
            ("tool_errors", self.tool_errors),
        ];
        let activity = vec![
            ("tool_calls", self.tool_calls),
            ("test_runs", of("test")),
            ("test_failures", self.test_failures),
            ("ci_polls", of("gate")),
            ("api_messages", self.messages),
            ("tokens", self.tokens),
            ("tokens_after_last_edit", Value::Null),
            ("compactions", Value::Null),
        ];
        Value::obj(vec![
            ("prs", Value::Arr(vec![])),
            ("hard_errors", Value::obj(hard_errors)),
            ("activity", Value::obj(activity)),
            // the log says only how long it worked
            (
                "time_use",
                time_use_row(self.work_min, [const { Value::Null }; 5]),
            ),
        ])
    }
}
