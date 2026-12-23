//! `lessons`: did a lesson change behaviour. For each lesson with a sig, the share of its project's
//! sessions (the lesson file's name) whose Bash commands match the sig in the days before the day it was
//! written, against the days after that day.
//!
//! The sessions are the registry's, since an outcome row keeps only whether its transcript was read: one
//! sits in the window its last stop falls in, and only one whose transcript is still on disk counts, hit
//! or not. The sig is matched afresh rather than read from a row's `lesson_hits`, which counts only after
//! the lesson's date and so has no before window. Each window is scanned once, when it is whole, and kept
//! in `lesson-effect.jsonl` of the outcomes store: transcripts are pruned, so a window cannot be read
//! again. `run` scans nightly; fleet-bench's KPI `lesson_held_share` reads `lessons --cached --json`.

use super::{sigs, Lesson};
use crate::ask::sys::{run, Opt};
use crate::call;
use crate::clock;
use crate::dispatch::sys::var;
use crate::json::{self, count, Value};
use crate::outcome_rows::{DAY, NAME};
use crate::outcomes;
use crate::session_outcomes::env::Env;
use agent_core::files;
use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;

/// The window the nightly scan caches and `lessons` reads by default.
const DAYS: i64 = 14; // mechanism: another length starts every lesson's cache over
/// How long after a window ends it is whole: the 02:30 run has rows for it.
const LAG_DAYS: i64 = 2; // mechanism: the run at 02:30 of the second day holds the window's last rows
/// A lesson held when the share after it is at most this much of the share before.
const HELD_RATIO: f64 = 0.5; // mechanism: what the verdict word held means, not a knob; provisional (standards.md): revisit once 10 lessons have a verdict
/// Fewer sessions than this in a window are too few to call.
const MIN_SESSIONS: f64 = 5.0; // mechanism: what the verdict word thin means; provisional, same revisit
/// The most characters of a claim the table shows.
const ROW_CHARS: usize = 70; // mechanism: one table cell

/// How many of the transcripts after the sig, one array of commands a line, hold a command it matches.
/// jq, since the sigs are its regexes.
const HITS: &str =
    r#"input as $re | [inputs | select(any(.[]; try test($re) catch false))] | length"#;

const USAGE: &str = "lessons [--days N] [--json] [--cached]";

/// The two windows of a lesson, `[from, to)`.
fn windows(day: i64, days: i64) -> [(&'static str, i64, i64); 2] {
    let after = day + DAY;
    [
        ("before", day - days * DAY, day),
        ("after", after, after + days * DAY),
    ]
}

/// The cached windows of `days` days. A torn line is no window, so its scan runs again.
fn cached(env: &Env, days: i64) -> Vec<Value> {
    let text = std::fs::read(env.out.join("lesson-effect.jsonl")).unwrap_or_default();
    let rows = String::from_utf8_lossy(&text);
    let of = |r: &Value| r.at("days").as_f64() == Some(days as f64);
    rows.lines().filter_map(json::parse).filter(of).collect()
}

fn is_window(row: &Value, lesson: &Lesson, window: &str) -> bool {
    row.at("sig").as_str() == Some(&lesson.sig)
        && row.at("since").as_str() == Some(&lesson.since)
        && row.at("window").as_str() == Some(window)
}

/// Scans every whole window of the default length not yet in the cache, for `run`; how many it added.
pub fn refresh(env: &Env) -> Result<usize, String> {
    scan(env, &sigs(&super::dir()), DAYS)
}

fn scan(env: &Env, lessons: &[Lesson], days: i64) -> Result<usize, String> {
    let cache = cached(env, days);
    let mut due = Vec::new();
    for lesson in lessons {
        let Some(day) = clock::epoch_of(&lesson.since) else {
            continue;
        };
        for (window, from, to) in windows(day, days) {
            let whole = env.now >= to + LAG_DAYS * DAY;
            if whole && !cache.iter().any(|r| is_window(r, lesson, window)) {
                due.push((lesson, window, from, to));
            }
        }
    }
    if due.is_empty() {
        return Ok(0);
    }
    let registry = registry(env)?;
    for (lesson, window, from, to) in &due {
        let (sessions, hits) = measure(&registry, lesson, *from as f64, *to as f64)?;
        let row = Value::obj(vec![
            ("sig", json::text(&lesson.sig)),
            ("since", json::text(&lesson.since)),
            ("project", json::text(lesson.project())),
            ("days", Value::Num(days as f64)),
            ("window", json::text(window)),
            ("sessions", count(sessions)),
            ("hits", count(hits)),
            ("at", Value::Num(env.now as f64)),
        ]);
        let file = env.out.join("lesson-effect.jsonl");
        std::fs::create_dir_all(&env.out)
            .and_then(|()| files::append(&file, &format!("{}\n", row.to_json())))
            .map_err(|e| format!("append to {} failed: {e}", file.display()))?;
    }
    Ok(due.len())
}

/// The registry's newest row of each session.
fn registry(env: &Env) -> Result<Vec<Value>, String> {
    let mut newest = HashMap::<String, Value>::new();
    let files = outcomes::files(&env.sessions)?;
    for f in files.iter().filter(|f| f.ends_with("sessions.jsonl")) {
        for row in json::slurp(&outcomes::read(f)?, &f.display().to_string())? {
            let Some(updated) = row.at("updated").as_f64() else {
                continue;
            };
            if !row.at("session_id").truthy() {
                continue;
            }
            let kept = newest.entry(row.at("session_id").text());
            let kept = kept.or_insert_with(|| row.clone());
            if updated >= kept.at("updated").f() {
                *kept = row;
            }
        }
    }
    Ok(newest.into_values().collect())
}

/// The project's sessions that stopped in the window with a transcript on disk, and how many of them ran
/// a command the sig matches.
fn measure(
    registry: &[Value],
    lesson: &Lesson,
    from: f64,
    to: f64,
) -> Result<(usize, usize), String> {
    let inside = |r: &&Value| {
        let updated = r.at("updated").f();
        r.at("project").as_str() == Some(lesson.project()) && updated >= from && updated < to
    };
    let paths = registry.iter().filter(inside);
    let paths = paths.filter_map(|r| r.at("transcript").as_str().map(Path::new));
    let paths: Vec<&Path> = paths.filter(|p| p.is_file()).collect();
    if paths.is_empty() {
        return Ok((0, 0));
    }
    let mut input = json::text(&lesson.sig).to_json();
    for path in &paths {
        let ran = commands(path).map_err(|e| format!("{}: {e}", path.display()))?;
        input.push('\n');
        input.push_str(&Value::Arr(ran).to_json());
    }
    let opt = Opt {
        stdin: Some(&input),
        ..Opt::default()
    };
    let got = run(&["jq", "-n", HITS], &opt);
    match got.out.trim().parse() {
        Ok(hits) if got.ok() => Ok((paths.len(), hits)),
        _ => Err(format!("sig {} unread (jq exit {})", lesson.sig, got.code)),
    }
}

/// Each Bash command a transcript ran.
fn commands(transcript: &Path) -> std::io::Result<Vec<Value>> {
    let mut file = BufReader::new(std::fs::File::open(transcript)?);
    let (mut out, mut line) = (Vec::new(), Vec::new());
    while file.read_until(b'\n', &mut line)? > 0 {
        let text = String::from_utf8_lossy(&line);
        // a tool result can be megabytes; only a line that names the tool is worth a parse
        let record = text.contains("\"Bash\"").then(|| json::parse(&text));
        if let Some(r) = record.flatten().filter(|r| r.str_at("type") == "assistant") {
            let bash = |b: &&Value| b.str_at("type") == "tool_use" && b.str_at("name") == "Bash";
            let blocks = r.at("message").at("content").items();
            out.extend(
                blocks
                    .iter()
                    .filter(bash)
                    .map(|b| b.at("input").at("command").clone()),
            );
        }
        line.clear();
    }
    Ok(out)
}

/// `lessons`: the windows' counts and a verdict per lesson, after a scan unless `--cached`.
pub fn verb(args: &[String]) -> i32 {
    let (mut days, mut as_json, mut only_cached) = (DAYS, false, false);
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        match a.as_str() {
            "--json" => as_json = true,
            "--cached" => only_cached = true,
            "--days" => match rest.next().and_then(|n| whole_days(n)) {
                Some(n) => days = n,
                None => return usage(),
            },
            _ => return usage(),
        }
    }
    match report(days, as_json, only_cached) {
        Ok(text) => {
            call::emit(text);
            0
        }
        Err(why) => {
            eprintln!("{NAME} lessons: {why}");
            1
        }
    }
}

fn usage() -> i32 {
    eprintln!("usage: {NAME} {USAGE}");
    2
}

/// A day count of one or more, no sign or leading zero.
pub(in crate::session_outcomes) fn whole_days(text: &str) -> Option<i64> {
    let plain = !text.starts_with(['0', '+', '-']);
    text.parse().ok().filter(|_| plain)
}

fn report(days: i64, as_json: bool, only_cached: bool) -> Result<String, String> {
    let env = Env::load()?;
    let dir = super::dir();
    let lessons = sigs(&dir);
    if !only_cached {
        scan(&env, &lessons, days).map_err(|e| format!("scan failed: {e}"))?;
    }
    let bar = Bar {
        ratio: setting("SO_LESSON_HELD_RATIO", HELD_RATIO)?,
        min: setting("SO_LESSON_MIN_SESSIONS", MIN_SESSIONS)?,
    };
    let cache = cached(&env, days);
    let rows: Vec<Row> = lessons.iter().map(|l| Row::of(l, &cache, &bar)).collect();
    let corpus = super::files(&dir);
    let lines = corpus.iter().flat_map(|(_, text)| text.lines());
    let dream: Vec<&str> = lines.filter(|l| l.contains("dream sweep")).collect();
    let with_sig = dream.iter().filter(|l| l.contains("<!-- sig:")).count();
    Ok(match as_json {
        true => document(&rows, days, dream.len(), with_sig).to_json(),
        false => table(&rows, days, dream.len(), with_sig),
    })
}

fn setting(name: &str, default: f64) -> Result<f64, String> {
    let Some(v) = var(name) else {
        return Ok(default);
    };
    v.parse().map_err(|_| format!("{name}='{v}' is no number"))
}

/// What the verdict words mean.
struct Bar {
    ratio: f64,
    min: f64,
}

/// A window's counts.
#[derive(Clone, Copy)]
struct Side {
    sessions: f64,
    hits: f64,
}

impl Side {
    fn of(cache: &[Value], lesson: &Lesson, window: &str) -> Option<Side> {
        let row = cache.iter().rfind(|r| is_window(r, lesson, window))?;
        Some(Side {
            sessions: row.at("sessions").f(),
            hits: row.at("hits").f(),
        })
    }

    /// The share of the sessions that hit; none with no session.
    fn share(&self) -> Option<f64> {
        (self.sessions > 0.0).then(|| self.hits / self.sessions)
    }

    fn value(&self) -> Value {
        Value::obj(vec![
            ("sessions", Value::Num(self.sessions)),
            ("hits", Value::Num(self.hits)),
        ])
    }

    fn cell(&self) -> String {
        let pct = percent(self.hits, self.sessions);
        format!("{}/{} {pct}", self.hits, self.sessions)
    }
}

/// `a` of `b` as a percentage with one decimal, `-` of none.
pub(in crate::session_outcomes) fn percent(a: f64, b: f64) -> String {
    match b == 0.0 {
        true => "-".to_string(),
        false => format!("{}%", (a / b * 1000.0).round() / 10.0),
    }
}

/// The verdicts, in the order the counts are given.
const VERDICTS: [&str; 5] = ["held", "recurring", "no-baseline", "thin", "early"];

struct Row<'a> {
    lesson: &'a Lesson,
    before: Option<Side>,
    after: Option<Side>,
    verdict: &'static str,
}

impl Row<'_> {
    fn of<'a>(lesson: &'a Lesson, cache: &[Value], bar: &Bar) -> Row<'a> {
        let before = Side::of(cache, lesson, "before");
        let after = Side::of(cache, lesson, "after");
        Row {
            lesson,
            before,
            after,
            verdict: verdict(before, after, bar),
        }
    }

    fn value(&self) -> Value {
        let side = |s: &Option<Side>| s.as_ref().map_or(Value::Null, Side::value);
        Value::obj(vec![
            ("sig", json::text(&self.lesson.sig)),
            ("since", json::text(&self.lesson.since)),
            ("claim", json::text(&self.lesson.claim)),
            ("project", json::text(self.lesson.project())),
            ("before", side(&self.before)),
            ("after", side(&self.after)),
            ("verdict", json::text(self.verdict)),
        ])
    }

    fn line(&self) -> String {
        let side = |s: &Option<Side>| s.as_ref().map_or("-".to_string(), Side::cell);
        let claim = self.lesson.claim.replace(['|', '\n'], " ");
        format!(
            "| {} | {} | {} | {} | {} | {} |",
            self.verdict,
            self.lesson.project(),
            self.lesson.since,
            side(&self.before),
            side(&self.after),
            json::head(&claim, ROW_CHARS)
        )
    }
}

/// `early` is a window not whole yet, `no-baseline` a mistake no session made before, so there is nothing
/// to compare, and `thin` a whole window with too few sessions.
fn verdict(before: Option<Side>, after: Option<Side>, bar: &Bar) -> &'static str {
    let Some(before) = before else {
        return "early";
    };
    if before.hits == 0.0 {
        return "no-baseline";
    }
    let Some(after) = after else {
        return "early";
    };
    if before.sessions < bar.min || after.sessions < bar.min {
        return "thin";
    }
    match after.share() <= before.share().map(|s| bar.ratio * s) {
        true => "held",
        false => "recurring",
    }
}

fn tally(rows: &[Row]) -> [usize; 5] {
    VERDICTS.map(|v| rows.iter().filter(|r| r.verdict == v).count())
}

fn document(rows: &[Row], days: i64, dream: usize, with_sig: usize) -> Value {
    let lessons = rows.iter().map(Row::value).collect();
    let mut out = Value::obj(vec![
        ("lessons", Value::Arr(lessons)),
        ("days", Value::Num(days as f64)),
    ]);
    for (verdict, n) in VERDICTS.iter().zip(tally(rows)) {
        out.put(&verdict.replace('-', "_"), count(n));
    }
    out.put("dream_lessons", count(dream));
    out.put("dream_with_sig", count(with_sig));
    out
}

/// The last line counts the dream-sweep lessons and how many carry a sig: one with none is not measured.
fn table(rows: &[Row], days: i64, dream: usize, with_sig: usize) -> String {
    let mut out = Vec::new();
    if rows.is_empty() {
        out.push("_(no lesson carries a sig, so none is measured)_".to_string());
    } else {
        out.push("| verdict | project | since | before | after | lesson |".to_string());
        out.push("|---|---|---|---|---|---|".to_string());
        out.extend(rows.iter().map(Row::line));
    }
    let counts = VERDICTS.iter().zip(tally(rows));
    let counts: Vec<String> = counts.map(|(v, n)| format!("{n} {v}")).collect();
    out.push(format!(
        "{} ({days}d windows); {with_sig} of {dream} dream-sweep lessons carry a sig",
        counts.join(", ")
    ));
    out.join("\n")
}
