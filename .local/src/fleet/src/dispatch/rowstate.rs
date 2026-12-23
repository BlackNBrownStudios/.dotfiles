//! `fleet-dispatch row-state` (P272 of the port plan): each open agent row with its Board contract
//! state and the owner that moves it (rowstate_contract.rs, over the reads of rowstate_facts.rs),
//! and the records a pass keeps of it. A report: `route` moves the rows. The exit is 1 above the
//! kpi-thresholds bar board_unowned_rows_max, 2 with an `unreadable:` line when a read fails.
//!
//! The records: ROW_STATE, the pass's report, which starved reads (stuck_rows) and route moves rows
//! from, with the one before as ROW_STATE_PREV; a skipped event for each row whose gate the two
//! differ on; and a line of UNOWNED_LOG, which gives the count a history and starved a streak
//! (mighty-dawn P16). The pass lock keeps a second writer out.
//!
//! Its `fleet-dispatch store` ops, each with stdin `gates GS GS idle`:
//! row-state -- --dry-run [--json]       the report as text, or as one JSON line
//! row-state-write [-- --no-record]      the report to ROW_STATE; exit 1 when it is unreadable or cannot be written, said and counted in ROW_STATE_FAIL, the records left as they were
//! routed-record                         the UNOWNED_LOG line of a pass that routed

use super::candidates::number;
use super::op::Ops;
use super::rowstate_facts::{bar, over, report, Report};
use super::stalled::answer;
use super::suggest::word;
use super::{status, sys, verbs};
use crate::call::{emit, say};
use crate::clock;
use crate::dispatch_constants::DISPATCH_STARVED_MIN;
use crate::json::{self, Value};
use crate::queue::itemevent::chain_event;
use crate::var;
use agent_core::files;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(super) const OPS: &Ops = &[
    ("row-state", &[], usize::MAX, |c| {
        let known = |w: &String| matches!(w.as_str(), "--dry-run" | "--json");
        if !c.words.iter().all(known) || !c.words.iter().any(|w| w == "--dry-run") {
            emit("usage: fleet-dispatch row-state --dry-run [--json] (a report: fleet-dispatch route moves the rows)");
            return Ok(2);
        }
        let json = c.words.iter().any(|w| w == "--json");
        answer(report(&c.stdin_text()?).map(|r| {
            emit(if json {
                r.value.to_json()
            } else {
                text(&r.value)
            });
            i32::from(r.over)
        }))
    }),
    ("row-state-write", &[], 1, |c| {
        let kpi = match c.words.first().map(String::as_str) {
            None => true,
            Some("--no-record") => false,
            Some(w) => return Err(format!("row-state-write: no word {w}")),
        };
        write(&c.stdin_text()?, kpi)
    }),
    ("routed-record", &[], 0, |c| routed_record(&c.stdin_text()?)),
];

fn text(report: &Value) -> String {
    let rows = report.at("rows").items();
    let unowned = report.at("board_unowned_rows").text();
    let mut out = vec![format!(
        "{unowned} of {} open agent row(s) have no live owner (QUEUE.md, Board contract); a report, nothing moved:",
        rows.len()
    )];
    out.extend(rows.iter().map(|r| {
        let f = |k| word(r, k);
        let (key, project, state, owner) = (f("key"), f("project"), f("state"), f("owner"));
        let why = match f("why") {
            "" => String::new(),
            why => format!(": {why}"),
        };
        let mark = if live(r) { "" } else { " [unowned]" };
        format!("  {key} ({project}): {state}, owner {owner}{why}{mark}")
    }));
    out.push("by state and owner:".into());
    out.extend(report.at("counts").items().iter().map(|c| {
        let unowned = match c.at("unowned").f() {
            n if n > 0.0 => format!(" ({n} unowned)"),
            _ => String::new(),
        };
        let (state, owner) = (word(c, "state"), word(c, "owner"));
        format!("  {state}, {owner}: {}{unowned}", c.at("rows").text())
    }));
    out.push(format!("board_unowned_rows={unowned}"));
    out.join("\n")
}

fn live(row: &Value) -> bool {
    row.at("live").truthy()
}

/// A path the bash entry exports.
fn path(name: &str) -> Result<PathBuf, String> {
    let p = sys::var(name).map(PathBuf::from);
    p.ok_or_else(|| format!("{name} is not set"))
}

fn write(input: &str, kpi: bool) -> Result<i32, String> {
    let (file, prev) = (path("ROW_STATE")?, path("ROW_STATE_PREV")?);
    let fail = path("ROW_STATE_FAIL")?;
    let wrote = report(input)
        .map_err(|why| format!("unreadable: {why}"))
        .and_then(|r| keep(&file, &prev, &r.value).map(|()| r));
    let r = match wrote {
        Ok(r) => r,
        Err(why) => {
            say(sys::TOOL, &format!("row-state: {why}"));
            // The count only pages (row_state_failing); the write that failed is said above.
            let _ = status::row_state_fail(&fail, DISPATCH_STARVED_MIN, &why);
            return Ok(1);
        }
    };
    let _ = std::fs::remove_file(&fail);
    skip_events(&record(&prev), &r.value);
    if kpi {
        unowned_record(&r);
    }
    Ok(0)
}

/// The report in `file`, the record before kept as `prev`. A link, not a move: the record stays in
/// place until the new one replaces it, so a failed rename keeps it.
fn keep(file: &Path, prev: &Path, report: &Value) -> Result<(), String> {
    let cannot = |_| format!("could not write {}", file.display());
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(cannot)?;
    }
    let tmp = files::temp_beside(file);
    let r = std::fs::write(&tmp, report.to_json() + "\n")
        .map_err(cannot)
        .and_then(|()| link(file, prev))
        .and_then(|()| std::fs::rename(&tmp, file).map_err(cannot));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

fn link(file: &Path, prev: &Path) -> Result<(), String> {
    if !file.is_file() {
        return Ok(());
    }
    let tmp = files::temp_beside(prev);
    let kept = std::fs::hard_link(file, &tmp).and_then(|()| std::fs::rename(&tmp, prev));
    // A rename onto a link of the same file leaves its source, so the temp name goes either way.
    let _ = std::fs::remove_file(&tmp);
    kept.map_err(|_| format!("could not keep {} as {}", file.display(), prev.display()))
}

/// A record; null for one that is missing or torn.
fn record(file: &Path) -> Value {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    json::parse(text.trim()).unwrap_or(Value::Null)
}

/// The KPI record of a pass that routed, read after route_rows: a fresh read when the record route
/// moved from has an unowned row with a move, since each row it moved, and each gated on one, now
/// reads its owner; else that record as it stands. Read before route, every row a pass moved counted
/// against it (ar-8999).
fn routed_record(input: &str) -> Result<i32, String> {
    let file = path("ROW_STATE")?;
    let was = record(&file);
    let moves = |r: &Value| !live(r) && r.at("move") != &Value::Null;
    let mut now = None;
    if was.at("rows").items().iter().any(moves) {
        match report(input) {
            Ok(r) => now = Some(r),
            Err(why) => say(
                sys::TOOL,
                &format!("row-state after route: unreadable: {why}, so the pass records the row-state route moved from"),
            ),
        }
    }
    match now.map_or_else(|| kept(&file, was), Ok) {
        Ok(r) => unowned_record(&r),
        Err(why) => {
            let why = format!("row-state: {why}, so this pass has no KPI record");
            say(sys::TOOL, &why);
        }
    }
    Ok(0)
}

/// The record route moved from, over the bar as it reads now.
fn kept(file: &Path, value: Value) -> Result<Report, String> {
    let shown = file.display();
    if value == Value::Null {
        return Err(format!("{shown} is unreadable"));
    }
    let bar = bar().map_err(|why| format!("unreadable: {why}"))?;
    if value.at("board_unowned_rows").as_f64().is_none() {
        return Err(format!("{shown} has no board_unowned_rows"));
    }
    let over = over(&value, bar);
    Ok(Report { value, over })
}

/// The gate id (DISPATCH_GATES) a row waits on by its state; None for a row that waits on none
/// (ready, started, a story row).
fn state_gate(state: &str) -> Option<&'static str> {
    Some(match state {
        "waits" => "waits",
        "human" => "human",
        "shaping" => "shaping",
        "parent" => "parent",
        "project off" => "project-off",
        "none" => "unlisted",
        "skipped" => "judge",
        _ => return None,
    })
}

/// A row the judge skipped waits on the judge, whatever state its rule moved it to.
fn skip_gate(row: &Value) -> Option<&'static str> {
    if row.at("judge_rule").truthy() {
        return state_gate("skipped");
    }
    state_gate(word(row, "state"))
}

/// The rows of `now` with a gate whose gate or judge rule `was` does not have: a row held pass after
/// pass writes one event.
fn skips<'a>(was: &Value, now: &'a Value) -> Vec<(&'a Value, &'static str)> {
    let id = |r: &Value| (r.at("project").text(), r.at("key").text());
    let before: HashMap<_, _> = was
        .at("rows")
        .items()
        .iter()
        .map(|r| (id(r), (skip_gate(r), r.at("judge_rule"))))
        .collect();
    let rows = now.at("rows").items().iter();
    rows.filter_map(|r| {
        let gate = skip_gate(r)?;
        let same = before.get(&id(r)) == Some(&(Some(gate), r.at("judge_rule")));
        (!same).then_some((r, gate))
    })
    .collect()
}

/// A judge skip links its verdict by its call, never its reason.
fn skip_events(was: &Value, now: &Value) {
    let file = var("DISPATCH_GATES");
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let known: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split('\t').next())
        .collect();
    for (r, gate) in skips(was, now) {
        let key = word(r, "key");
        if !known.contains(&gate) {
            let why = format!("skipped: gate {gate} is not in {file}, no event for {key}");
            say(sys::TOOL, &why);
            continue;
        }
        let why = match word(r, "judge_call") {
            "" => format!("gate={gate}"),
            call => format!("gate={gate} judge_call={call}"),
        };
        let text = match word(r, "text") {
            "" => key,
            text => text,
        };
        let flags = [("--id", key), ("--why", why.as_str()), ("--by", sys::TOOL)];
        chain_event("dispatch", "skipped", word(r, "project"), text, &flags);
    }
}

/// Append the pass's KPI line. A write that fails is said, never fails the pass.
fn unowned_record(r: &Report) {
    let file = PathBuf::from(var("UNOWNED_LOG"));
    let line = kpi_line(r, !verbs::held("promote"), clock::now());
    let wrote = number("DISPATCH_UNOWNED_KEEP")
        .and_then(|keep| append(&file, &line, keep).map_err(|e| e.to_string()));
    if let Err(why) = wrote {
        let shown = file.display();
        let why = format!("row-state: could not append the KPI record to {shown}: {why}");
        say(sys::TOOL, &why);
    }
}

/// `routed` is false on a pass whose promote hold kept route from moving rows; `nomove` names the
/// unowned rows no route moves.
fn kpi_line(r: &Report, routed: bool, now: i64) -> String {
    let rows = r.value.at("rows").items().iter();
    let unowned: Vec<&Value> = rows
        .filter(|r| r.at("live") == &Value::Bool(false))
        .collect();
    let keys = |rows: &mut dyn Iterator<Item = &&Value>| {
        Value::Arr(rows.map(|r| r.at("key").clone()).collect())
    };
    let stays = |r: &&&Value| r.at("move") == &Value::Null;
    Value::obj(vec![
        ("ts", Value::Str(clock::utc_z(now))),
        (
            "board_unowned_rows",
            r.value.at("board_unowned_rows").clone(),
        ),
        ("over", Value::Bool(r.over)),
        ("routed", Value::Bool(routed)),
        ("unowned", keys(&mut unowned.iter())),
        ("nomove", keys(&mut unowned.iter().filter(stays))),
    ])
    .to_json()
}

/// Past twice `keep` lines the log keeps its newest `keep`.
fn append(file: &Path, line: &str, keep: usize) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    files::append(file, &format!("{line}\n"))?;
    let text = std::fs::read_to_string(file)?;
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= keep * 2 {
        return Ok(());
    }
    files::replace(file, &(lines[lines.len() - keep..].join("\n") + "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn one(text: &str) -> Value {
        json::parse(text).unwrap()
    }

    #[test]
    fn a_new_record_replaces_the_old_one_and_keeps_it_as_the_one_before() {
        let s = Scratch::new("rowstate-keep");
        let (file, prev) = (s.0.join("d/now.json"), s.0.join("d/prev.json"));
        keep(&file, &prev, &one(r#"{"n":1}"#)).unwrap();
        assert!(!prev.exists());
        keep(&file, &prev, &one(r#"{"n":2}"#)).unwrap();
        keep(&file, &prev, &one(r#"{"n":3}"#)).unwrap();
        assert_eq!(record(&file).to_json(), r#"{"n":3}"#);
        assert_eq!(record(&prev).to_json(), r#"{"n":2}"#);
    }

    #[test]
    fn a_record_that_cannot_be_kept_or_written_leaves_the_old_one() {
        let s = Scratch::new("rowstate-fail");
        let (file, prev) = (s.0.join("now.json"), s.0.join("prev.json"));
        write(&file, "{\"n\":1}\n");
        std::fs::create_dir_all(prev.join("full")).unwrap();
        let why = keep(&file, &prev, &one(r#"{"n":2}"#)).unwrap_err();
        assert!(why.starts_with("could not keep "), "{why}");
        assert_eq!(record(&file).to_json(), r#"{"n":1}"#);
        let under = file.join("sub/now.json");
        let why = keep(&under, &prev, &one("{}")).unwrap_err();
        assert_eq!(why, format!("could not write {}", under.display()));
        // no temp file is left beside either record
        assert_eq!(std::fs::read_dir(&s.0).unwrap().count(), 2);
    }

    #[test]
    fn the_kpi_line_names_the_unowned_rows_and_those_no_route_moves() {
        let value = one(
            r#"{"board_unowned_rows":2,"rows":[{"key":"a","live":false},{"key":"b","live":false,"move":"shape"},{"key":"c","live":true}]}"#,
        );
        let r = Report { value, over: true };
        assert_eq!(
            kpi_line(&r, false, 0),
            r#"{"ts":"1970-01-01T00:00:00Z","board_unowned_rows":2,"over":true,"routed":false,"unowned":["a","b"],"nomove":["a"]}"#
        );
    }

    #[test]
    fn the_kpi_log_keeps_its_newest_lines_past_twice_the_bound() {
        let s = Scratch::new("rowstate-log");
        let file = s.0.join("d/unowned.jsonl");
        for n in 1..=4 {
            append(&file, &n.to_string(), 2).unwrap();
        }
        // NEGATIVE CONTROL: twice the bound is kept whole
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1\n2\n3\n4\n");
        append(&file, "5", 2).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "4\n5\n");
    }

    #[test]
    fn a_skip_is_named_once_until_its_gate_or_rule_changes() {
        let was = one(
            r#"{"rows":[{"project":"p","key":"a","state":"waits"},{"project":"p","key":"b","state":"waits"},{"project":"p","key":"c","state":"human","judge_rule":"auth"}]}"#,
        );
        let now = one(
            r#"{"rows":[{"project":"p","key":"a","state":"waits"},{"project":"p","key":"b","state":"human"},{"project":"p","key":"c","state":"human","judge_rule":"waits"},{"project":"p","key":"d","state":"none"},{"project":"p","key":"e","state":"ready"}]}"#,
        );
        let named = |was: &Value| -> Vec<(String, &str)> {
            let s = skips(was, &now);
            s.iter().map(|(r, g)| (r.at("key").text(), *g)).collect()
        };
        let row = |k: &str, g: &'static str| (k.to_string(), g);
        assert_eq!(
            named(&was),
            [row("b", "human"), row("c", "judge"), row("d", "unlisted")]
        );
        // NEGATIVE CONTROL: no record before names every row that waits, and only those
        assert_eq!(named(&Value::Null).len(), 4);
    }
}
