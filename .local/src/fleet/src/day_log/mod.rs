//! day-log's gather, the sections of a day's record that join other tools' numbers: `store enrich`
//! adds `work`, `agents` and `ci` to the record the bash entry built, and `store ci` reads a finished
//! day's CI, minutes of GitHub reads that only `day-log nightly` makes, outside the record's lock.
//!
//! No counter of its own: each number comes from the tool that owns it (agent-queue, fleet-bench,
//! fleet-sessions, `notes board --weigh`, agent-usage, judge-eval, hub, ci-failures.py, a repo's
//! ci-cost.py), so this only joins them. A source it cannot read keeps the previous record's value
//! and is named in `.unreadable`. The entry sets and exports every `DAYLOG_*` seam read here.

mod agents;
mod board;
mod ci;
mod credits;
#[cfg(test)]
mod tests;

use fleet_base::call::{emit, front, whole, Call};
use fleet_base::json::{self, Value};
use std::process::{Command, Stdio};

const TOOL: &str = "day-log";

/// A guard, so a hung read fails its section instead of stalling the nightly.
const CALL_TIMEOUT_S: &str = "3600"; // mechanism: far past the slowest read, a busy repo's ci-failures

/// The ops the bash entry calls.
pub fn store(args: &[String]) -> i32 {
    front(TOOL, args, &[], |c| match c.op.as_str() {
        "enrich" => {
            c.refuse_unless(|f| matches!(f, "--start" | "--end" | "--prev" | "--ci-file"))?;
            enrich(c)
        }
        "ci" => {
            c.refuse_unless(|f| f == "--day")?;
            ci::run_day(fleet_base::call::need(c, "--day")?)
        }
        op => Err(format!("no op '{op}'")),
    })
}

// --- the reads every section shares ------------------------------------------

/// A command seam's words: the variable, else `default`, split on blanks as the entry's unquoted
/// expansion of the same variable splits it.
fn words(var: &str, default: &str) -> Result<Vec<String>, String> {
    let set = fleet_base::var(var);
    let text = if set.is_empty() { default } else { &set };
    let w: Vec<String> = text.split_whitespace().map(String::from).collect();
    if w.is_empty() {
        return Err(format!("{var} is not set"));
    }
    Ok(w)
}

/// `var`'s command with `args` after it.
fn seam(var: &str, args: &[&str]) -> Result<Vec<String>, String> {
    let mut w = words(var, "")?;
    w.extend(args.iter().map(|a| a.to_string()));
    Ok(w)
}

/// What a program that ran to its end left: its exit code and both its streams.
struct Ran {
    code: i32,
    out: Vec<u8>,
    err: String,
}

impl Ran {
    fn text(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.out)
    }

    /// Why it failed: its last stderr line, else `exit N`.
    fn why(&self) -> String {
        match self.err.trim().lines().last() {
            Some(l) => l.to_string(),
            None if self.code == 124 => format!("no answer in {CALL_TIMEOUT_S} s"),
            None => format!("exit {}", self.code),
        }
    }
}

/// Run `argv` to its end under the guard, with `input` on its stdin.
fn run(argv: &[String], input: &[u8]) -> Result<Ran, String> {
    let mut child = fleet_base::spawn(
        Command::new("timeout")
            .arg(CALL_TIMEOUT_S)
            .args(argv)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped()),
    )
    .map_err(|e| format!("timeout: {e}"))?;
    let stdin = child.stdin.take();
    // Written beside the read: a program that answers before its input ends would block both.
    let done = std::thread::scope(|s| {
        s.spawn(move || {
            if let Some(mut w) = stdin {
                // A program that ends without reading its input says why itself.
                let _ = std::io::Write::write_all(&mut w, input);
            }
        });
        child.wait_with_output()
    })
    .map_err(|e| format!("{}: {e}", argv[0]))?;
    Ok(Ran {
        code: done.status.code().unwrap_or(1),
        out: done.stdout,
        err: String::from_utf8_lossy(&done.stderr).into_owned(),
    })
}

/// `argv`'s stdout as one JSON value; an exit code outside `ok` is an error.
fn run_json(argv: &[String], ok: &[i32]) -> Result<Value, String> {
    let r = run(argv, b"")?;
    if !ok.contains(&r.code) {
        return Err(r.why());
    }
    json::parse(&r.text()).ok_or_else(|| "output is not JSON".into())
}

/// `argv`'s stdout as JSON lines.
fn run_lines(argv: &[String]) -> Result<Vec<Value>, String> {
    let r = run(argv, b"")?;
    if r.code != 0 {
        return Err(r.why());
    }
    json::slurp(&r.text(), "output").map_err(|_| "output is not JSON".into())
}

/// A file's JSON value, null when it is missing or not JSON.
fn load(path: &str) -> Value {
    std::fs::read(path)
        .ok()
        .and_then(|b| json::parse(&String::from_utf8_lossy(&b)))
        .unwrap_or(Value::Null)
}

/// `v` says something: not null, false, zero, or an empty text, list or object. The sources write
/// each of those for "none".
fn filled(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => false,
        Value::Str(s) => !s.is_empty(),
        Value::Arr(a) => !a.is_empty(),
        Value::Obj(o) => !o.is_empty(),
        n => n.as_f64() != Some(0.0),
    }
}

/// `v` when it says something, else null.
fn or_null(v: &Value) -> Value {
    if filled(v) {
        v.clone()
    } else {
        Value::Null
    }
}

/// The items of the list `record.key`, to change in place.
fn items_mut<'a>(record: &'a mut Value, key: &str) -> &'a mut [Value] {
    let Value::Obj(kv) = record else {
        return &mut [];
    };
    match kv.iter_mut().find(|(k, _)| k == key) {
        Some((_, Value::Arr(a))) => a,
        _ => &mut [],
    }
}

/// `x` to `places` decimals, the exact value rounded, a tie to the even digit. `* 10 | round / 10`
/// instead lifts 0.285 to 0.29, because the product rounds before the round.
fn round(x: f64, places: usize) -> f64 {
    format!("{x:.places$}").parse().unwrap_or(x)
}

/// Epoch seconds of an ISO stamp, its fraction kept; a stamp with no zone is local time.
fn epoch(stamp: &str) -> Option<f64> {
    let (civil, rest) = (stamp.get(..19)?, stamp.get(19..)?);
    let (part, zone) = match rest.strip_prefix('.') {
        Some(r) => {
            let end = r.find(|c: char| !c.is_ascii_digit()).unwrap_or(r.len());
            (format!("0.{}", &r[..end]).parse().ok()?, &r[end..])
        }
        None => (0.0, rest),
    };
    Some(fleet_base::clock::iso_epoch(&format!("{civil}{zone}"))? as f64 + part)
}

/// The epoch of `clock` (`HH:MM`) local time on the day `days` after `day` (`YYYY-MM-DD`): mktime
/// carries a day of the month past either end into the next or last month, and knows a 23 or 25
/// hour day.
fn local(day: &str, days: i64, clock: &str) -> Result<i64, String> {
    let bad = || format!("'{day}' is not a day YYYY-MM-DD");
    fleet_base::clock::day_num(day).ok_or_else(bad)?;
    let of_month: i64 = day[8..].parse().map_err(|_| bad())?;
    // The day before the 1st is day 00, which mktime reads as the last of the month before.
    fleet_base::clock::local_epoch(&format!("{}{:02} {clock}", &day[..8], of_month + days))
        .ok_or_else(bad)
}

// --- the record ----------------------------------------------------------------

/// The sections as they are gathered: what the last record held, and each source that failed.
struct Gather<'a> {
    prev: &'a Value,
    bad: Vec<Value>,
}

impl Gather<'_> {
    fn name(&mut self, text: String) {
        self.bad.push(Value::Str(text));
    }

    /// The section `got`, or the previous record's value at `path` with the source named: a section
    /// that fails costs that section, never the snapshot that carries the rest.
    fn read(&mut self, name: &str, path: [&str; 2], got: Result<Value, String>) -> Value {
        let why = match got {
            Ok(Value::Null) => "an empty answer".into(),
            Ok(v) => return v,
            Err(e) => e,
        };
        self.name(format!("{name}: {why}"));
        self.prev.dig(&path).clone()
    }
}

/// `agent-queue stats --flow`'s day: arrivals per step, done as ok, failed and cancelled, waits.
fn queue_flow(day: &str) -> Result<Value, String> {
    let argv = seam(
        "DAYLOG_QUEUE_CMD",
        &["stats", "--json", "--flow", "--since", day],
    )?;
    let stats = run_json(&argv, &[0])?;
    if !filled(&stats) {
        return Ok(Value::Null);
    }
    Ok(match stats.at("flow").at(day) {
        v if filled(v) => v.clone(),
        _ => Value::Obj(Vec::new()),
    })
}

/// `fleet-bench flow`'s plan phases.
fn phase_flow(start: &str, end: &str) -> Result<Value, String> {
    let argv = seam(
        "DAYLOG_BENCH_CMD",
        &["flow", "--from", start, "--to", end, "--json"],
    )?;
    let flow = run_json(&argv, &[0])?;
    if !filled(&flow) {
        return Ok(Value::Null);
    }
    Ok(flow.fields(&["ticked", "added", "removed", "started"]))
}

/// `fleet-sessions stages`: time per delivery stage and reason, from the shepherd's watch.log.
fn stage_flow(start: &str, end: &str) -> Result<Value, String> {
    let argv = seam(
        "DAYLOG_FLEET_CMD",
        &["stages", "--from", start, "--to", end, "--json"],
    )?;
    run_json(&argv, &[0])
}

/// The day's merged PRs by repo and by area.
fn merges(record: &Value) -> Value {
    let by = |key: &str| {
        let mut out = Value::Obj(Vec::new());
        for pr in record.at("merged").items() {
            let k = pr.at(key).text();
            out.put(&k, Value::Num(out.at(&k).f() + 1.0));
        }
        out
    };
    Value::obj(vec![("by_repo", by("repo")), ("by_area", by("area"))])
}

/// `work`: the queue's flow, the merges, the board, the plan phases, the stage times, and who did what.
/// Credits the record's PRs and trainee rows on the way.
fn work(record: &mut Value, g: &mut Gather, w: &credits::Window) -> Value {
    let day = record.at("date").text();
    let (from, to) = (w.start.to_string(), w.end.to_string());
    let queue = g.read("agent-queue", ["work", "queue"], queue_flow(&day));
    let board = g.read(
        "notes board",
        ["work", "board"],
        board::flow(w.start, w.end),
    );
    let phases = phase_flow(&from, &to);
    let phases = g.read("fleet-bench flow", ["work", "phases"], phases);
    let stages = stage_flow(&from, &to);
    let stages = g.read("fleet-sessions stages", ["work", "stages"], stages);
    let tally = match credits::credit(record, g.prev, w) {
        Ok(tally) => tally,
        Err(e) => {
            // The same read as the ledger the entry named: only a fault of its own is added.
            if !g.bad.iter().any(|b| b.as_str() == Some("queue ledger")) {
                g.name(format!("queue credits: {e}"));
            }
            credits::keep(record, g.prev);
            match g.prev.dig(&["work", "by_agent"]) {
                Value::Null => Value::Null,
                _ => credits::by_agent(record),
            }
        }
    };
    Value::obj(vec![
        ("queue", queue),
        ("merges", merges(record)),
        ("board", board),
        ("phases", phases),
        ("stages", stages),
        ("by_agent", tally),
    ])
}

/// `agents`: the token usage, the outcomes, the open asks and the night's runner passes.
fn agents(record: &Value, g: &mut Gather, w: &credits::Window) -> Value {
    let day = record.at("date").text();
    // A missing snapshot is a day the nightly has not reached, so it is null and not a fault.
    let snap = if w.live {
        Value::Null
    } else {
        seam("DAYLOG_USAGE_CMD", &["tokens", "json", "--date", &day])
            .and_then(|argv| run_json(&argv, &[0]))
            .unwrap_or(Value::Null)
    };
    let mut out = agents::usage(&snap);
    // Today has no outcomes yet, and a past day has no live asks: it keeps its last gather's.
    let outcomes = if w.live {
        Value::Null
    } else {
        let got = agents::outcomes(w.start, w.end);
        g.read("outcomes", ["agents", "outcomes"], got)
    };
    out.put("outcomes", outcomes);
    let asks = if w.live && filled(record.at("waiting")) {
        let now = fleet_base::var("DAYLOG_NOW")
            .parse()
            .unwrap_or_else(|_| fleet_base::clock::now_f64());
        let got = agents::ask_ages(record.dig(&["waiting", "asks"]), now);
        g.read("asks", ["agents", "asks"], got)
    } else {
        g.prev.dig(&["agents", "asks"]).clone()
    };
    out.put("asks", asks);
    let runners = g.read("runners", ["agents", "runners"], agents::runners(&day));
    out.put("runners", runners);
    out
}

/// The record on stdin with its `work`, `agents` and `ci` sections added.
fn enrich(c: &Call) -> Result<i32, String> {
    let (start, end): (i64, i64) = (whole(c, "--start")?, whole(c, "--end")?);
    let prev = c.flag("--prev").map_or(Value::Null, load);
    let Some(mut record @ Value::Obj(_)) = json::parse(&c.stdin_text()?) else {
        eprintln!("{TOOL}: store: enrich: stdin is not a JSON object");
        return Ok(1);
    };
    let live = filled(record.at("live"));
    let window = credits::Window { start, end, live };
    let mut g = Gather {
        prev: &prev,
        bad: record.at("unreadable").items().to_vec(),
    };
    let work = work(&mut record, &mut g, &window);
    record.put("work", work);
    let agents = agents(&record, &mut g, &window);
    record.put("agents", agents);
    let ci = match c.flag("--ci-file") {
        Some(f) => load(f),
        None => prev.at("ci").clone(),
    };
    for name in ci.at("unreadable").items() {
        g.name(format!("ci {}", name.text()));
    }
    record.put("ci", ci);
    record.put("unreadable", Value::Arr(g.bad));
    emit(record.to_json());
    Ok(0)
}
