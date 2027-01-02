//! The reads of the outcomes store: `worst` (the sessions, hooks or skills to look at first), `ran`
//! (each skill's newest sessions), `ended` (the Sessions table's ended rows) and `card` (one session
//! in full). Each answers as text or refuses, and prints nothing itself: the front prints the answer
//! ([`verb`]), hub-core takes it in its own process ([`run`]) and agent-ask takes a row ([`session`]).

mod card;
mod ended;
pub(crate) mod friction;
mod newest;
mod ran;
#[cfg(test)]
mod tests;
mod worst;

use fleet_base::call;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::path::PathBuf;

/// The name the tool's notes go by, on stderr and in the run's line.
pub const NAME: &str = "session-outcomes";

pub(crate) use fleet_base::clock::DAY;

/// What the readers read, and the time their windows end at. `SO_OUT`, `SO_SESSIONS` and `SO_NOW`
/// name others, as they do for the bash entry.
struct Stores {
    outcomes: PathBuf,
    sessions: PathBuf,
    now: i64,
}

impl Stores {
    fn load() -> Stores {
        Stores {
            outcomes: agent_core::store::env_dir("SO_OUT", "outcomes"),
            sessions: agent_core::store::env_dir("SO_SESSIONS", "sessions"),
            now: std::env::var("SO_NOW")
                .ok()
                .and_then(|t| t.parse().ok())
                .unwrap_or_else(fleet_base::clock::now),
        }
    }

    /// The start of a window of `days`.
    fn since(&self, days: u32) -> i64 {
        self.now - i64::from(days) * DAY
    }

    /// The newest row of each session updated in the last `days`, in session order.
    fn recent(&self, days: u32) -> Result<impl Iterator<Item = Value>, String> {
        let since = self.since(days);
        let rows = newest::since(&self.outcomes, since, Default::default())?;
        Ok(rows
            .into_values()
            .filter(move |r| r.at("updated_epoch").f() >= since as f64))
    }
}

/// Why a read gave no answer, in the words for stderr, and the exit code.
#[derive(Debug, PartialEq)]
pub struct Refused {
    pub code: i32,
    pub text: String,
}

/// A store that cannot be read.
impl From<String> for Refused {
    fn from(e: String) -> Refused {
        Refused {
            code: 1,
            text: format!("{NAME}: {e}"),
        }
    }
}

fn usage(text: String) -> Refused {
    Refused { code: 2, text }
}

fn unknown(verb: &str, arg: &str) -> Refused {
    usage(format!("{NAME} {verb}: unknown arg {arg}"))
}

/// The whole number `flag` was given.
fn whole(verb: &str, flag: &str, value: Option<&String>) -> Result<u32, Refused> {
    value
        .and_then(|v| v.parse().ok())
        .ok_or_else(|| usage(format!("{NAME} {verb}: {flag} takes a number")))
}

type Reader = fn(&Stores, &[String]) -> Result<String, Refused>;

fn reader(name: &str) -> Option<Reader> {
    Some(match name {
        "worst" => worst::answer,
        "ran" => ran::answer,
        "ended" => ended::answer,
        "card" => card::answer,
        _ => return None,
    })
}

/// Whether `args` starts with a verb [`run`] answers.
pub fn runs(args: &[String]) -> bool {
    args.first().is_some_and(|v| reader(v).is_some())
}

/// `agentctl-session-outcomes <args>` in this process, for the four verbs; `None` for any other.
pub fn run(args: &[String]) -> Option<Result<String, Refused>> {
    let (name, rest) = args.split_first()?;
    Some(reader(name)?(&Stores::load(), rest))
}

/// One of the four as a command: its answer on stdout, or why there is none on stderr.
pub fn verb(name: &str, args: &[String]) -> i32 {
    let answer = reader(name).map(|r| r(&Stores::load(), args));
    match answer {
        Some(Ok(text)) if text.is_empty() => 0,
        Some(Ok(text)) => {
            call::emit(text);
            0
        }
        Some(Err(r)) => {
            eprintln!("{}", r.text);
            r.code
        }
        None => fleet_base::EX_USAGE,
    }
}

/// The newest row of the one session whose id starts with `prefix`, with its friction and why.
pub fn session(prefix: &str) -> Result<Value, Refused> {
    card::row(&Stores::load(), prefix)
}

/// Whether `id` can be a session's, whichever harness made it (`ses_...`, `agy_...`, a uuid). It
/// becomes a file name, a query's text and a command's argument, so nothing else reaches one.
pub fn plain_id(id: &str) -> bool {
    let fits = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'-';
    !id.is_empty() && !id.starts_with('-') && id.bytes().all(fits)
}

/// How much of the session's tokens came after its last edit, in percent; none for a session with
/// no edit or no count.
fn after_last_edit(row: &Value) -> Option<String> {
    let a = row.at("activity");
    let (tokens, after) = (a.at("tokens").f(), a.at("tokens_after_last_edit"));
    (a.at("edit_calls").f() > 0.0 && tokens > 0.0 && *after != Value::Null)
        .then(|| format!("{}%", json::num((after.f() * 100.0 / tokens).round())))
}

/// A row's title, empty for none.
fn title(row: &Value) -> &str {
    row.at("title").as_str().unwrap_or_default()
}

/// A transcript's path under a Claude config dir; group 1 is the account the dir belongs to.
pub(crate) fn account_dir() -> Ere {
    Ere::new(r"/\.(claude[^/]*)/projects/")
}
