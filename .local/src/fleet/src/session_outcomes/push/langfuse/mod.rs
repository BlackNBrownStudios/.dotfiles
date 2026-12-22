//! `langfuse`: every session's newest row, as scores on its Langfuse session, then the judge lanes'
//! verdicts as scores on the session each call ran as. Scores there are a view that lets Langfuse filter
//! traces by them: the rows and verdicts they come from stay canonical, so a push that failed says so and
//! the mark it did not move has it retried next run. The marks sit in a dot directory of the store, which
//! no reader of its months sees.

mod events;
mod ingest;
#[cfg(test)]
mod tests;

use crate::dispatch::sys::var;
use crate::json::{self, Value};
use crate::outcome_rows::{DAY, NAME};
use crate::session_outcomes::env::{put, Env};
use crate::session_outcomes::warn;
use crate::{calls, dispatch_conf, judge};
use ingest::{Client, Failed, BATCH};
use std::path::{Path, PathBuf};

/// Langfuse keeps traces 90 days; a score on a session older than that has nothing to point at.
const TTL_DAYS: i64 = 90; // mechanism: the server's retention
/// Rows one push sends at most, whole runs oldest first; the rest go next run, so a push fits its step
/// and moves the mark. It is above the largest run measured (3,629 rows, 2026-12-08); a backlog drains
/// about 2,000 rows a night. Unbounded, a lost mark sent 90 days (278k events, about 50 min) and ran past
/// STEP_TIMEOUT before moving the mark, every night (ar-4272). A hand `langfuse --all` stays uncapped.
const MAX_ROWS: &str = "4000"; // mechanism: a page size that keeps one push inside its step; tests lower it

/// `langfuse [--all]`: the push by hand, `--all` past the mark and the cap.
pub fn verb(args: &[String]) -> i32 {
    let all = match args.first().map_or("", String::as_str) {
        "" => false,
        "--all" => true,
        other => {
            eprintln!("{NAME} langfuse: unknown arg {other}");
            return 2;
        }
    };
    match Env::load() {
        Ok(env) => {
            println!("{}", push(&env, all, &env.newest()));
            0
        }
        Err(why) => {
            warn(&why);
            2
        }
    }
}

/// `~/x` under the home directory: systemd's EnvironmentFile and the harness map expand nothing.
pub fn home_path(at: &str) -> PathBuf {
    match at.strip_prefix("~/") {
        Some(rest) => agent_core::session::home().join(rest),
        None => PathBuf::from(at),
    }
}

/// Send the newest rows observed after the mark, then the verdicts, and say what went.
pub fn push(env: &Env, all: bool, newest: &Result<Vec<Value>, String>) -> String {
    // the private runner conf sets both: this repo is public
    let Some(url) = var("SO_LF_URL") else {
        return "langfuse: no URL (SO_LF_URL)".into();
    };
    let file = var("SO_LF_KEY_FILE").map(|f| home_path(&f));
    let key = file
        .as_deref()
        .and_then(|f| std::fs::read_to_string(f).ok());
    let key: String = key.unwrap_or_default().split_whitespace().collect();
    if key.is_empty() {
        let file = file.map_or("no SO_LF_KEY_FILE".into(), |f| f.display().to_string());
        return format!("langfuse: no key ({file})");
    }
    let curl = var("SO_CURL").unwrap_or_else(|| "curl".into());
    let Some(client) = Client::new(curl, url, &key) else {
        return "langfuse: FAILED, no private directory to send from".into();
    };
    let since = env.now - TTL_DAYS * DAY;
    let marks = env.out.join(".langfuse");
    let set = var("SO_LF_MAX_ROWS").unwrap_or_else(|| MAX_ROWS.into());
    let Some(cap) = cap(&set, all) else {
        let judged = push_verdicts(&client, all, since, &marks);
        return format!(
            "langfuse: FAILED, SO_LF_MAX_ROWS='{set}' is not a whole number of rows{judged}"
        );
    };
    let rows = match newest {
        Ok(rows) => rows,
        Err(why) => {
            warn(&format!(
                "langfuse: could not read {}: {why}",
                env.out.display()
            ));
            return "langfuse: FAILED reading outcomes".into();
        }
    };
    let scored = push_scores(&client, all, since, cap, &marks, rows);
    scored + &push_verdicts(&client, all, since, &marks)
}

/// The most rows this push sends; none when the setting is not a whole number above 0.
fn cap(set: &str, all: bool) -> Option<usize> {
    if all {
        return Some(usize::MAX);
    }
    let digits = set.bytes().all(|b| b.is_ascii_digit());
    set.parse().ok().filter(|n| digits && *n > 0)
}

fn observed(row: &Value) -> &str {
    row.at("observed").as_str().unwrap_or_default()
}

/// The rows one push sends: all that are due when they fit, else the oldest runs through the one that
/// reaches the cap. That run goes whole, so the mark, the newest `observed` sent, never splits a run.
fn within<'a>(due: &[&'a Value], cap: usize) -> Vec<&'a Value> {
    let mut at: Vec<&str> = due.iter().map(|r| observed(r)).collect();
    at.sort_unstable();
    match at.get(cap.saturating_sub(1)) {
        Some(cut) if due.len() > cap => due
            .iter()
            .filter(|r| observed(r) <= *cut)
            .copied()
            .collect(),
        _ => due.to_vec(),
    }
}

fn read_mark(marks: &Path, name: &str, all: bool) -> String {
    let read = || std::fs::read_to_string(marks.join(name)).unwrap_or_default();
    match all {
        true => String::new(),
        false => read().trim().to_string(),
    }
}

/// A mark that does not land has its scores sent again, over themselves: their ids are the same.
fn move_mark(marks: &Path, name: &str, to: &str) {
    let file = marks.join(name);
    if let Err(e) = put(&file, &format!("{to}\n")) {
        warn(&format!(
            "langfuse: could not write {}: {e}",
            file.display()
        ));
    }
}

fn push_scores(
    client: &Client,
    all: bool,
    since: i64,
    cap: usize,
    marks: &Path,
    newest: &[Value],
) -> String {
    let mark = read_mark(marks, "mark", all);
    let recent = |r: &&Value| {
        r.at("updated_epoch")
            .as_f64()
            .is_some_and(|t| t >= since as f64)
    };
    let due: Vec<&Value> = newest
        .iter()
        .filter(|r| observed(r) > mark.as_str())
        .filter(recent)
        .collect();
    let rows = within(&due, cap);
    let Some(last) = rows.iter().map(|r| observed(r)).max() else {
        return "langfuse: nothing new".into();
    };
    let scores: Vec<Value> = rows.iter().flat_map(|r| events::scores(r)).collect();
    let gone: Vec<String> = rows.iter().flat_map(|r| events::unscored(r)).collect();
    let done = client.ingest(&scores, BATCH).and_then(|sent| {
        let deleted = client.delete(&gone);
        let deleted = deleted.map_err(|status| Failed { status, sent })?;
        Ok((sent, deleted))
    });
    let (sent, deleted) = match done {
        Ok(done) => done,
        Err(f) => {
            return format!(
                "langfuse: FAILED (HTTP {}) after {} score(s), retried next run",
                f.status, f.sent
            )
        }
    };
    move_mark(marks, "mark", last);
    let mut said = format!("langfuse: {sent} score(s) for {} session(s)", rows.len());
    if deleted > 0 {
        said += &format!(", {deleted} deleted");
    }
    if due.len() > rows.len() {
        let left = due.len() - rows.len();
        said += &format!(", {left} left for the next run (SO_LF_MAX_ROWS={cap})");
    }
    said
}

/// Each verdict judged after its own mark, as `; judge: ...`, and nothing when there was none to send.
fn push_verdicts(client: &Client, all: bool, since: i64, marks: &Path) -> String {
    let mark = read_mark(marks, "judge-mark", all).parse().unwrap_or(0);
    let file = agent_core::paths::env_path("SO_VERDICTS");
    let file = file.unwrap_or_else(dispatch_conf::verdicts_file);
    let verdicts = judge::verdicts(&agent_core::asks::root(), &file).join("\n");
    let calls = std::fs::read_to_string(calls::path()).unwrap_or_default();
    let events = judge::langfuse_events(&calls, since, mark, &verdicts);
    let events: Vec<Value> = events.iter().filter_map(|t| json::parse(t)).collect();
    let last = events.iter().map(|e| e.at("epoch").f()).fold(0.0, f64::max);
    if events.is_empty() {
        return String::new();
    }
    let own = |e: &Value| {
        let kept = e.entries().iter().filter(|(k, _)| k != "epoch");
        Value::Obj(kept.cloned().collect())
    };
    let send: Vec<Value> = events.iter().map(own).collect();
    match client.ingest(&send, BATCH) {
        Ok(sent) => {
            move_mark(marks, "judge-mark", &json::num(last));
            format!("; judge: {sent} score(s)")
        }
        Err(f) => format!(
            "; judge: FAILED (HTTP {}) after {} score(s), retried next run",
            f.status, f.sent
        ),
    }
}
