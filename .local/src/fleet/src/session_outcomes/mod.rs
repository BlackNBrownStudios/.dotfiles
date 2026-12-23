//! Session outcomes: one line per finished session of what its work became, from transcript structure,
//! git and the PR store, never from what the agent said. `run` (also the bare call) appends the lines
//! and sends what follows from them, `langfuse` makes the one push by hand, and `worst`, `ran`, `ended`
//! and `card` read the store ([`outcome_rows`], a module of its own so a caller of one read does not
//! reach dispatch). `headless-rows` and `transcript-reads` are verbs too: one fleet host runs them on
//! another. `lessons`, `rework` and `backfill-harness` are the bash entry's, and what they read here
//! comes through `agentctl-session-outcomes store <op>`:
//! - `out-dir`: the outcomes store, which this crate resolves as its one writer.
//! - `queue-index [--since DAY]`: what the queue knows of each session.
//! - `harness-of QUEUE`: stdin's rows, each with no harness given one by the rule `run` uses.
//! - `rework-index DIR REF --since --until --vdays`: which fixes rewrote each commit's lines.
//! - `rework-commits DIR REF --since --until`: the commits of that window.
//!
//! Environment, for tests and other hosts: SO_SESSIONS SO_OUT SO_NOW SO_FINAL_DAYS SO_REWORK_VERIFY_DAYS
//! SO_PROJECT_MAP SO_HARNESSES SO_ROADMAP SO_TRANSCRIPT_ROOTS SO_QUEUE SO_BENCH SO_CURL
//! SO_VERDICTS SO_LF_URL SO_LF_KEY_FILE SO_LF_MAX_ROWS SO_FORGEJO_HOSTS SO_LESSONS_DIR SO_OPENCODE_DB
//! SO_CODEX_SESSIONS SO_AGY_RUNS SO_WORKERS SO_WORKER_RUN SO_WORKER_SECS SCHEDULES_SYNC.
//!
//! What a line says beyond its counts:
//! - PRs. A PR's state, merge and body come from the PR store (`schedules-sync prs`, one read per repo
//!   per run), a Forgejo PR (repo `host/owner/repo`) as a GitHub one. A transcript prints the public host
//!   and the store keys the repo under the project map's `forges.forgejo` host, so a claim's host is
//!   mapped to the store's first (`inputs`). A GitHub repo that moved has its claims put under the slug
//!   GitHub answers now. A failed read holds back the sessions naming that repo; a repo the store does
//!   not list has its claims dropped and named, unless the project map lists it: then the store's list has
//!   a gap, those sessions are held and the run ends STALLED after writing the rest.
//! - `class` is `{size, kind}` of the queue item the session worked: from the item's `row:` on its
//!   project's roadmap, else the item's own `type:`; the first item of a chain that has either wins.
//!   `system` is the `(area)` of that row's `type(area):` prefix. A session with no item, or a row with no
//!   well-formed prefix, has none: null, never a guess. A read that cannot resolve them keeps the last
//!   row's.
//! - `rework`: the fixes that rewrote each merged PR's lines, for a repo with a clone in the project map,
//!   from one blame pass per repo per run (`run/rework`). A session with a merged PR is observed once more
//!   when it turns 30 days old, so the verified count has had its whole window.
//! - Links: a PR whose body names a claude.ai/code session link is a PR of the session whose transcript
//!   or subagents recorded that link. A link no local transcript recorded, with a PR merged in the band,
//!   is a session that ran elsewhere: it gets a line of its own, harness claude-cloud.
//! - `project` on a merged PR is the app its changed paths belong to (`agent-queue credit-of`), and
//!   `projects` is the session's plus its PRs' and its items', which `worst --project` matches.

pub mod due;
mod env;
pub mod headless;
pub mod index;
pub mod inputs;
pub mod join;
mod push;
pub mod reads;
mod run;
mod workers;

use crate::dispatch::{ladder, sys};
use crate::front::Verb;
use crate::outcome_rows::{self, account_dir, NAME};
use fleet_base::call::{self, Call};
use fleet_base::json::{self, Value};

pub const TOOL: &str = "agentctl-session-outcomes";

/// The verbs that run natively, a bare call (`""`) among them; the rest are the bash entry's.
pub const VERBS: &[(&str, Verb)] = &[
    ("", run::verb),
    ("run", run::verb),
    ("langfuse", push::langfuse::verb),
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
        "queue-index" => &["--since"],
        "rework-index" => &["--since", "--until", "--vdays"],
        "rework-commits" => &["--since", "--until"],
        _ => &[],
    };
    c.refuse_unless(|f| takes.contains(&f))?;
    match c.op.as_str() {
        "out-dir" => env::out_op(c),
        "queue-index" => index::queue_op(c),
        "harness-of" => join::harness_op(c),
        "rework-index" => run::index_op(c),
        "rework-commits" => run::commits_op(c),
        op => Err(format!("no op {op}")),
    }
}

fn warn(msg: &str) {
    eprintln!("{NAME}: {msg}");
}

fn print(rows: &[Value]) {
    if !rows.is_empty() {
        call::emit(fleet_base::jsonl::text(rows));
    }
}

/// The first JSON value of a file the bash wrote; text that is not one is refused.
fn doc(c: &Call, i: usize, what: &str) -> Result<Value, String> {
    let rows = json::slurp(&c.read_file(what, c.word(i, what)?)?, what)?;
    Ok(rows.into_iter().next().unwrap_or(Value::Null))
}

/// The JSON rows on stdin.
fn stdin_rows(c: &Call) -> Result<Vec<Value>, String> {
    json::slurp(&c.stdin_text()?, "stdin")
}

/// The harness map; `SO_HARNESSES` names another file.
fn harness_map() -> Value {
    ladder::harness_map(&sys::var("SO_HARNESSES").unwrap_or_else(sys::harnesses))
}

/// The queue's CLI; `SO_QUEUE` names another.
fn queue() -> String {
    sys::var("SO_QUEUE").unwrap_or_else(|| "agent-queue".into())
}

/// `SO_CURL` names another.
fn curl() -> String {
    sys::var("SO_CURL").unwrap_or_else(|| "curl".into())
}

/// Whether `[--all]` was given; none, said on stderr, for any other word.
fn all_flag(verb: &str, args: &[String]) -> Option<bool> {
    match args.first().map_or("", String::as_str) {
        "" => Some(false),
        "--all" => Some(true),
        other => {
            eprintln!("{NAME} {verb}: unknown arg {other}");
            None
        }
    }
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
