//! Session outcomes: agentctl-session-outcomes' reads of what happened. `headless-rows` and
//! `transcript-reads` are native verbs (one fleet host runs them on another), as are the readers of
//! the outcomes store, `worst`, `ran`, `ended` and `card` ([`outcome_rows`], a module of its own so a
//! caller of one read does not reach dispatch). The reads `run` and `backfill-harness` still make from
//! bash come through `agentctl-session-outcomes store <op>`:
//! - `due-rows SEEN ALL LANDED --now --days --vdays`: the registry lines on stdin due an observation.
//! - `queue-index [--since DAY]`: what the queue knows of each session.
//! - `queue-since DUE --now`: the day `queue-index` reads from for those rows.
//! - `roadmap-index QUEUE DUE`: the size, kind and area of the rows those sessions' items name.
//! - `queue-join QUEUE ROADMAP --map FILE`: stdin's due rows with their items, class, harness and PRs.
//! - `harness-of QUEUE`: stdin's rows, each with no harness given one by the same rule.
//! - `headless-rows NOTES`: this machine's headless rows and every worker's; what went unread, a line
//!   each, to the NOTES file.
//! - `run-inputs WORK ALL --map --now --days --vdays`: the due rows' transcripts, PRs and links, left in
//!   `run`'s WORK dir; stdout the count and the notes. `--calls LEDGER` names each due session's runner.

pub mod due;
pub mod headless;
pub mod index;
pub mod inputs;
pub mod join;
pub mod reads;
mod workers;

use crate::call::{self, Call};
use crate::dispatch::{ladder, sys};
use crate::front::Verb;
use crate::json::{self, Value};
use crate::outcome_rows::{self, account_dir, NAME};

pub const TOOL: &str = "agentctl-session-outcomes";

/// The verbs that run natively; the rest are the bash entry's.
pub const VERBS: &[(&str, Verb)] = &[
    ("headless-rows", headless::verb),
    ("transcript-reads", reads::verb),
    ("worst", |a| outcome_rows::verb("worst", a)),
    ("ran", |a| outcome_rows::verb("ran", a)),
    ("ended", |a| outcome_rows::verb("ended", a)),
    ("card", |a| outcome_rows::verb("card", a)),
];

/// `agentctl-session-outcomes store <op>`.
pub fn store(args: &[String]) -> i32 {
    call::front(TOOL, args, &[], dispatch)
}

fn dispatch(c: &Call) -> Result<i32, String> {
    let takes: &[&str] = match c.op.as_str() {
        "due-rows" => &["--now", "--days", "--vdays"],
        "queue-index" => &["--since"],
        "queue-since" => &["--now"],
        "queue-join" => &["--map"],
        "run-inputs" => &["--map", "--calls", "--now", "--days", "--vdays"],
        _ => &[],
    };
    c.refuse_unless(|f| takes.contains(&f))?;
    match c.op.as_str() {
        "due-rows" => due::op(c),
        "queue-index" => index::queue_op(c),
        "queue-since" => index::since_op(c),
        "roadmap-index" => index::roadmap_op(c),
        "queue-join" => join::queue_op(c),
        "harness-of" => join::harness_op(c),
        "headless-rows" => headless::op(c),
        "run-inputs" => inputs::op(c),
        op => Err(format!("no op {op}")),
    }
}

fn warn(msg: &str) {
    eprintln!("{NAME}: {msg}");
}

fn print(rows: &[Value]) {
    if !rows.is_empty() {
        call::emit(crate::jsonl::text(rows));
    }
}

/// The first JSON value of a file the bash wrote; text that is not one is refused.
fn doc(c: &Call, i: usize, what: &str) -> Result<Value, String> {
    let first = file_rows(c, i, what)?.into_iter().next();
    Ok(first.unwrap_or(Value::Null))
}

/// The JSON rows of a file the bash wrote.
fn file_rows(c: &Call, i: usize, what: &str) -> Result<Vec<Value>, String> {
    json::slurp(&c.read_file(what, c.word(i, what)?)?, what)
}

/// The JSON rows on stdin.
fn stdin_rows(c: &Call) -> Result<Vec<Value>, String> {
    json::slurp(&c.stdin_text()?, "stdin")
}

/// The harness map; `SO_HARNESSES` names another file.
fn harness_map() -> Value {
    ladder::harness_map(&sys::var("SO_HARNESSES").unwrap_or_else(sys::harnesses))
}

/// `owner/repo#N`, a host before the owner or not: the repo and the number.
fn pr_ref(r: &str) -> Option<(&str, f64)> {
    let (repo, n) = r.split_once('#')?;
    let (owner, name) = repo.split_once('/')?;
    if owner.is_empty() || name.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((repo, n.parse().ok()?))
}

fn pr(repo: &str, number: f64) -> Value {
    Value::obj(vec![
        ("repo", Value::Str(repo.to_string())),
        ("number", Value::Num(number)),
    ])
}

/// The words of a space-separated field.
fn words(v: &Value) -> Vec<String> {
    match v {
        Value::Null => vec![],
        v => v
            .text()
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect(),
    }
}
