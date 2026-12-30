//! The `retro` verb: a verdict on each live improvement claim whose subject closed (a regression
//! files one #high find-the-cause row), and exactly one open agent-board row per lesson that keeps
//! recurring (`check(lesson): guard <hash>:`), closing the rest. A KPI past its threshold gets no row
//! here: `fleet-triage improve` names one at a time, and its row carries the check.

use super::retro::{self, Effect, Guard};
use super::{add, claim_write, closes, ledger, notes, run, WRITER};
use crate::bench::native::{self, conf};
use crate::bench::sources_read;
use crate::json::{self, Value};
use std::io::Write;
use std::process::{Command, Stdio};

fn effect() -> Result<Effect, String> {
    let flat = conf::get("BENCH_EFFECT_FLAT");
    Ok(Effect {
        now: native::now(),
        days: conf::whole("BENCH_EFFECT_DAYS")?,
        flat: flat
            .trim()
            .parse()
            .map_err(|_| format!("BENCH_EFFECT_FLAT is {flat:?}, not a number"))?,
    })
}

/// The queue's done items from `from`, one value each; none after saying so when they do not read.
fn done_items(from: i64) -> Vec<Value> {
    let mut argv = native::words(&conf::get("BENCH_DONE_ITEMS_CMD"));
    argv.extend(["--since".into(), crate::clock::local_day(from)]);
    let (rc, text) = sources_read::read_cached(None, &argv);
    match (rc == 0).then(|| json::slurp(&text, "the done items")) {
        Some(Ok(vs)) => vs
            .into_iter()
            .flat_map(|v| match v {
                Value::Arr(a) => a,
                v => vec![v],
            })
            .collect(),
        _ => {
            crate::call::say(WRITER, "retro: the queue's done items are unreadable, so a row close's PR keeps its bare number");
            Vec::new()
        }
    }
}

/// improve_check: each due verdict appended to the effect ledger, a regressed one after its
/// find-the-cause row is filed and claimed. Ok(Ok(line)) when it checked any, Ok(Err(why)) when
/// nothing was, Err(why the pass fails).
fn check(e: &Effect) -> Result<Result<String, String>, String> {
    let claims = ledger::live(&ledger::read().map_err(|_| "effect ledger unreadable")?);
    if claims.is_empty() {
        return Ok(Err("no live improvement claim".into()));
    }
    let log = closes(&claims).map_err(|why| {
        crate::call::say(WRITER, &format!("retro: {why}"));
        "notes log unreadable"
    })?;
    let k = native::kpi_now(e.now).ok_or("kpi unreadable")?;
    let items = done_items(retro::items_from(&claims, e.now));
    let days = conf::get("BENCH_EFFECT_DAYS");
    let verdicts = retro::verdicts(&claims, &log, &items, &k, e).map_err(|why| {
        crate::call::say(WRITER, &format!("retro: {why}"));
        "notes log unreadable"
    })?;
    for v in &verdicts {
        let mut id = None;
        if v.str_at("verdict") == "regressed" {
            let (text, detail) = retro::cause_row(v, &days);
            match add(
                &text,
                &detail,
                "runtime-fault",
                &format!("kpi:{}", v.at("kpi").text()),
            ) {
                Ok(i) => id = Some(i),
                // A twin open, or the row waiting in the outbox, prints no id: the verdict still ends
                // this claim, or each pass files the row again (ar-10995).
                Err(3 | 4) => {}
                Err(_) => {
                    return Err(format!(
                        "the find-the-cause row for {} failed",
                        v.at("subject").text()
                    ))
                }
            }
        }
        ledger::append(v)?;
        if let Some(id) = id {
            if let Err(why) = claim_write(&id, &retro::cause_claim(v)) {
                crate::call::say(WRITER, &format!("retro: {why}"));
            }
        }
    }
    if verdicts.is_empty() {
        return Ok(Err(format!(
            "{} improvement claims not yet due",
            claims.len()
        )));
    }
    Ok(Ok(retro::tally(&verdicts)))
}

/// The guard rows and whether a lesson file did not read; Err(why) when the floors or lessons do not
/// read.
fn guards() -> Result<(Vec<Guard>, bool), String> {
    let (seen, recur) = (
        conf::whole("BENCH_GUARD_SEEN")?,
        conf::whole("BENCH_GUARD_RECUR")?,
    );
    let unreadable = || "lesson sigs or seen markers unreadable".to_string();
    let mut argv = native::words(&conf::get("BENCH_LESSONS_CMD"));
    argv.push("--seen".into());
    let (rc, text) = sources_read::read_cached(None, &argv);
    let doc = (rc == 0)
        .then(|| json::parse(&text))
        .flatten()
        .ok_or_else(unreadable)?;
    let outcomes = json::values(&native::outcomes_newest());
    retro::guard_rows(&doc, &outcomes, seen, recur).map_err(|()| unreadable())
}

/// `notes ptask <KPI_BOARD> retire` of fleet-bench's rows of causes in `within`, all but `keep`.
fn retire_within(within: &str, keep: &[String]) -> bool {
    let board = conf::get("KPI_BOARD");
    let mut args = vec![
        "ptask", &board, "--owner", "agent", "retire", "--origin", WRITER, "--within", within,
        "--keep",
    ];
    args.extend(keep.iter().map(String::as_str));
    run(&notes(&args), Some(WRITER), false).0 == 0
}

/// retro_retire: closes each open lesson row whose lesson left the guard rows, unless a lesson file
/// did not read (`part`: its lesson is not known to have left), and each find-the-cause row whose
/// KPI is back to the from of its newest regressed verdict. An unreadable kpi or ledger closes no
/// kpi row.
fn retire(guards: &[Guard], part: bool, e: &Effect) {
    if !part {
        let keep: Vec<String> = guards
            .iter()
            .filter_map(|g| crate::board_keys::key_cause(&g.key))
            .collect();
        if !retire_within("check.lesson:", &keep) {
            crate::call::say(
                WRITER,
                "retro: the cleared lesson rows were not all retired",
            );
        }
    }
    let (Some(k), Ok(lines)) = (native::kpi_now(e.now), ledger::read()) else {
        crate::call::say(
            WRITER,
            "retro: kpi or the effect ledger unreadable, so no kpi row retires",
        );
        return;
    };
    let regressed: Vec<Value> = lines
        .into_iter()
        .filter(|v| v.str_at("type") == "verdict" && v.str_at("verdict") == "regressed")
        .collect();
    if !retire_within("kpi:", &retro::kpi_keep(&regressed, &k, e.flat)) {
        crate::call::say(WRITER, "retro: the cleared kpi rows were not all retired");
    }
}

/// What board_upsert exits through the bash entry's `retro-rows` when its own write failed, as
/// against upsert_report's 1 for a row's.
const UPSERT_FAILED: i32 = 3; // mechanism: lib/core.sh retro_rows

/// The guard rows through board_upsert and upsert_report, which stay the bash entry's until P297
/// ports them: `retro-rows <line> <part>`, the rows on stdin. Its status; UPSERT_FAILED when
/// board_upsert failed.
fn upsert(guards: &[Guard], line: &str, part: &str) -> i32 {
    let rows: String = guards.iter().map(|g| g.line() + "\n").collect();
    let spawned = crate::front::own_exe().and_then(|exe| {
        crate::spawn(
            Command::new(exe)
                .args(["retro-rows", line, part])
                .stdin(Stdio::piped()),
        )
    });
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            crate::call::say(
                WRITER,
                &format!("retro: the board upsert did not start: {e}"),
            );
            return UPSERT_FAILED;
        }
    };
    if let Some(mut w) = child.stdin.take() {
        let _ = w.write_all(rows.as_bytes());
    }
    child.wait().ok().and_then(|s| s.code()).unwrap_or(1)
}

/// The `retro` verb.
pub fn verb(_args: &[String]) -> i32 {
    let e = match effect() {
        Ok(e) => e,
        Err(why) => {
            crate::call::say(WRITER, &format!("retro: {why}"));
            native::outcome("FAILED", &why);
            return 1;
        }
    };
    let (line, mut why) = match check(&e) {
        Ok(Ok(line)) => {
            crate::call::say(WRITER, &line);
            (line, Vec::new())
        }
        Ok(Err(why)) => (String::new(), vec![why]),
        Err(fail) => {
            native::outcome("FAILED", &fail);
            return 1;
        }
    };
    let (guards, unread) = match guards() {
        Ok(g) => g,
        Err(why) => {
            native::outcome("FAILED", &why);
            return 1;
        }
    };
    let part = if unread {
        "a lesson file did not read, so no lesson row retires"
    } else {
        ""
    };
    if guards.is_empty() {
        why.push("no lesson recurred".into());
        if unread {
            why.push(part.into());
        }
        retire(&[], unread, &e);
        if !line.is_empty() {
            let words = if unread {
                format!("{line}; {part}")
            } else {
                line
            };
            native::outcome("WORKED", &words);
            return 0;
        }
        crate::call::say(WRITER, &why.join(" "));
        native::outcome("NOOP", &why.join(";"));
        return 0;
    }
    match upsert(&guards, &line, part) {
        UPSERT_FAILED => 1,
        rc => {
            retire(&guards, unread, &e);
            rc
        }
    }
}
