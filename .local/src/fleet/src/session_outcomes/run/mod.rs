//! `run`: one line per session that is due an observation, appended to its project's month in the
//! outcomes store, and the pushes that follow from the lines.
//!
//! A session is due when it was never observed, went on, turned final (the revert window passed), had
//! its rework window pass, or was credited with a PR its last row lacks (`due`). It is read from its
//! transcript, the PR store, the queue and roadmap, git and the bench. Everything is read before the
//! first line is written, so a run that fails leaves the store as it was: it says why, reports STALLED
//! and exits 1. What a line can do without (an unread worker, a bench that failed) is a note on the
//! run's one line, never a stall. A session whose PRs or transcript could not be read whole gets no
//! line, so the next run finds it due again and never records a lasting UNKNOWN.

mod credit;
mod lines;
mod rework;

pub use rework::{commits_op, index_op};

use super::due::due_rows;
use super::env::Env;
use super::inputs::{Asked, Inputs};
use super::{headless, index, join, push, warn};
use crate::ask::sys;
use crate::json::{self, Value};
use crate::outcome_rows::NAME;
use crate::{front, jsonl, outcomes, proof};
use credit::Credit;
use lines::Facts;
use std::io::Write;

/// How many days a lesson's before and after windows span, as `lessons` prints them by default.
const LESSON_DAYS: &str = "14"; // mechanism: the window every cached count was read with

/// `run [--all]`: `--all` observes every session again.
pub fn verb(args: &[String]) -> i32 {
    let all = match args.first().map_or("", String::as_str) {
        "" => false,
        "--all" => true,
        other => {
            eprintln!("{NAME} run: unknown arg {other}");
            return 2;
        }
    };
    let done = Env::load().and_then(|env| run(&env, all));
    done.unwrap_or_else(|why| {
        warn(&why);
        proof::outcome(&proof::Env::from_env(), NAME, "STALLED", &why, &[]);
        1
    })
}

/// `; <note>` for each, on one line.
fn clauses<'a>(notes: impl IntoIterator<Item = &'a String>) -> String {
    let one = |n: &String| format!("; {}", n.replace('\n', " "));
    notes.into_iter().map(one).collect()
}

fn run(env: &Env, all: bool) -> Result<i32, String> {
    let seen = env.newest().map_err(|e| {
        warn(&e);
        format!("could not read {}", env.out.display())
    })?;
    let mut unread = Vec::new();
    let headless = headless::all(&mut unread);
    // a queue that does not read credits nothing tonight; the next run finds those rows due
    let landed = index::read(&env.band_day()).unwrap_or(Value::Obj(vec![]));
    let registry = registry(env, &headless).map_err(|e| {
        warn(&e);
        "could not read the session registry".to_string()
    })?;
    let mut due = due_rows(&registry, &seen, all, &landed, &env.when());
    if due.is_empty() {
        println!("{NAME}: nothing due");
        let sent = pushes(env, false, &Ok(seen));
        let detail = format!("nothing due{}; {sent}", clauses(&unread));
        proof::report(&proof::Env::from_env(), NAME, "NOOP", &detail, &[]);
        return Ok(0);
    }

    let queue_note = join_queue(env, &mut due)?;
    let mut inputs = Inputs::load(Asked {
        map: &env.map,
        all,
        when: env.when(),
        due,
        seen,
        landed,
    })?;
    let (lines, measured) = observe(env, &mut inputs)?;
    append(env, &lines)?;

    let n = &inputs.notes;
    let hosts = measured.bench.iter().chain(&unread).chain(&n.host);
    let forge = queue_note.iter().chain(&n.forge).chain(&measured.rework);
    let rest = measured.credit.iter().chain(&n.cloud).chain(&n.list);
    let notes = clauses(hosts.chain(forge).chain(rest));
    println!(
        "{NAME}: observed {} session(s) ({} due), {} repo(s) checked{notes}",
        lines.len(),
        inputs.due.len(),
        inputs.prs.repos.len(),
    );
    let sent = pushes(env, true, &env.newest());
    let detail = format!("observed {}{notes}; {sent}", lines.len());
    Ok(report(&inputs.prs.unstored, detail))
}

/// Puts what the queue and the roadmap say of the due sessions on their rows. The note says the queue
/// did not read.
fn join_queue(env: &Env, due: &mut Vec<Value>) -> Result<Option<String>, String> {
    let queue = index::read(&index::queue_since(due, env.now));
    let note = queue
        .is_none()
        .then(|| "queue unreadable, harness read as claude, items unknown".to_string());
    let queue = queue.unwrap_or(Value::Obj(vec![]));
    let roadmap = index::roadmap(&queue, due);
    join::rows(due, &queue, &roadmap, &env.map).map_err(|e| {
        warn(&e);
        "could not join the due sessions to the queue".to_string()
    })?;
    Ok(note)
}

/// What the bench, the rework blame and the credit could not read.
struct Measured {
    bench: Option<String>,
    rework: Vec<String>,
    credit: Option<String>,
}

/// The lines to write, the held ones left out and counted in the notes.
fn observe(env: &Env, inputs: &mut Inputs) -> Result<(Vec<Value>, Measured), String> {
    let (index, merged) = inputs.named()?;
    let (rework, rework_notes) = rework::of(&merged, &inputs.prs, env.now, env.verify_days);
    let (credit, credit_note) = Credit::read(env, &merged, &inputs.prs);
    let mut facts = Facts::new(env.now, index, inputs.prs.gone.clone(), rework, credit);
    let (bench, bench_note) = credit::bench(&inputs.due);
    facts.bench = bench;
    facts.agents = credit::agents();
    let (lines, held) = hold(lines(&facts, inputs)?, inputs);
    if !inputs.held_repos.is_empty() {
        let note = format!("{held} session(s) held for the next run");
        inputs.notes.forge.push(note);
    }
    let measured = Measured {
        bench: bench_note,
        rework: rework_notes,
        credit: credit_note,
    };
    Ok((lines, measured))
}

/// The lesson scan and each push, one phrase apiece. The ledger's push only follows new lines.
fn pushes(env: &Env, wrote: bool, newest: &Result<Vec<Value>, String>) -> String {
    let mut said = vec![lessons(env)];
    let items = push::items(env);
    if wrote {
        said.push(push::ledger::push(items.as_deref(), newest));
    }
    said.push(push::gateway::push(env, items.as_deref()));
    said.push(push::langfuse::push(env, false, newest));
    said.join("; ")
}

/// Reports the run and gives its exit: STALLED and 1 when the PR store lacks a repo the project map
/// lists.
fn report(unstored: &[String], detail: String) -> i32 {
    let env = proof::Env::from_env();
    if unstored.is_empty() {
        proof::report(&env, NAME, "WORKED", &detail, &[]);
        return 0;
    }
    let gap = format!(
        "the PR store lacks repos the project map lists, their sessions held: {} (add the repo to the store's list, or its host to SO_FORGEJO_HOSTS)",
        unstored.join(",")
    );
    warn(&gap);
    proof::outcome(&env, NAME, "STALLED", &format!("{gap}; {detail}"), &[]);
    1
}

/// The registry's lines, one project's file after another, then the headless rows.
fn registry(env: &Env, headless: &[Value]) -> Result<String, String> {
    let mut out = String::new();
    let files = outcomes::files(&env.sessions)?;
    for f in files.iter().filter(|f| f.ends_with("sessions.jsonl")) {
        out.push_str(&outcomes::read(f)?);
        out.push('\n');
    }
    out.push_str(&jsonl::text(headless));
    Ok(out)
}

/// The nightly scan of each lesson's before and after windows, the bash entry's until `lessons` is
/// native. A failed scan is said, not fatal: the next run scans the windows again.
fn lessons(env: &Env) -> String {
    let entry = front::local().map(|l| l.join("src").join(super::TOOL).join(super::TOOL));
    let now = env.now.to_string();
    let scan = |entry: std::path::PathBuf| {
        let words = [&entry.display().to_string(), "lessons-refresh", LESSON_DAYS];
        let opt = sys::Opt {
            env: &[("SO_NOW", &now)],
            ..sys::Opt::default()
        };
        let got = sys::run(&words, &opt);
        got.ok().then(|| got.out.trim_end().to_string())
    };
    match entry.ok().and_then(scan) {
        Some(n) => format!("lessons: {n} window(s) scanned"),
        None => "lessons: scan failed".to_string(),
    }
}

fn lines(facts: &Facts, inputs: &Inputs) -> Result<Vec<Value>, String> {
    let none = &Value::Null;
    let line = |row: &Value| {
        let sid = row.at("session_id").text();
        let metrics = inputs.metrics.get(&sid).unwrap_or(none);
        let time_use = inputs.time_use.get(&sid).unwrap_or(none);
        facts.line(row, metrics, time_use)
    };
    inputs.due.iter().map(line).collect()
}

/// The lines to write, and how many more a repo whose read failed held back. A session whose
/// transcript's host did not answer has its own note.
fn hold(mut lines: Vec<Value>, inputs: &Inputs) -> (Vec<Value>, usize) {
    lines.retain(|l| !inputs.held.contains(&l.at("session_id").text()));
    let read = lines.len();
    let held = |p: &Value| inputs.held_repos.contains(&p.at("repo").text());
    lines.retain(|l| !l.at("prs").items().iter().any(held));
    let more = read - lines.len();
    (lines, more)
}

fn append(env: &Env, lines: &[Value]) -> Result<(), String> {
    for line in lines {
        let dir = env.out.join(line.at("project").text());
        let made = std::fs::create_dir_all(&dir);
        made.map_err(|e| format!("mkdir {} failed: {e}", dir.display()))?;
        let updated = line.at("updated").text();
        let file = dir.join(format!("{}.jsonl", json::head(&updated, 7)));
        let open = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&file);
        open.and_then(|mut f| f.write_all(format!("{}\n", line.to_json()).as_bytes()))
            .map_err(|e| format!("append to {} failed: {e}", file.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
