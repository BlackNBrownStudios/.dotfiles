//! `work.board`: the day's agent board from the notes history, rows and points opened, done
//! (closed delivered), dropped (closed undelivered, or gone from every sheet while is_open) and open at
//! the end, in total and by project. Done is the burn; a cleanup lands in dropped, so it never reads
//! as work done.
//!
//! The chain record carries project, size tags and added, done and dropped events since 2026-11-25
//! but is not the board: on 2026-11-28 it held 105 added, 323 unique done ids (done recurs on a
//! reopened row) and 20 dropped against the sheets' 130 opened, 289 done and 18 dropped, and it has
//! no open_end. A reader moves only when the record opens every row.

use super::{run, seam, settings};
use fleet_base::json::{self, count, Value};
use std::collections::{BTreeMap, BTreeSet};

/// A project's sheet and the version notes a release cut rolls its closed rows into, each at its
/// own depth (glob magic: `*` stops at `/`, so a project's docs/README.md is no sheet). `notes board
/// --weigh` keeps the rows the agent owns: its #owner/ tag, else agent on agent/README.md, which
/// notes commits from before the one-sheet move (plan ar-7683-p4) still hold, else human.
const SHEETS: [&str; 4] = [
    ":(glob)**/projects/current/*/README.md",
    ":(glob)**/projects/current/*/versions/*.md",
    ":(glob)**/projects/current/*/agent/README.md",
    ":(glob)**/projects/current/*/agent/versions/*.md",
];

/// Row id to `{project, id, state, weight}`.
pub(super) type Rows = BTreeMap<String, Value>;

fn is_open(r: &Value) -> bool {
    r.at("state").as_str() == Some("open")
}

fn git(args: &[&str]) -> Result<super::Ran, String> {
    let dir = settings::get("DAYLOG_NOTES_DIR");
    if dir.is_empty() {
        return Err("DAYLOG_NOTES_DIR is not set".into());
    }
    let mut argv = fleet_base::call::strs(&["git", "-C", &dir]);
    argv.extend(fleet_base::call::strs(args));
    run(&argv, b"")
}

/// The agent board at `epoch`, weighed by notes (`notes board --weigh`), so the points rule and the
/// done or dropped split have one home. Every sheet at once, so a row moved between sheets counts as
/// neither opened nor closed. A row with no id is not counted.
fn rows_at(epoch: i64) -> Result<Rows, String> {
    let before = format!("--before={}", fleet_base::clock::utc_iso(epoch));
    let commit = git(&["rev-list", "-1", &before, "HEAD"])?;
    if commit.code != 0 {
        return Err(match commit.err.trim() {
            "" => "no notes history".into(),
            e => e.into(),
        });
    }
    let head = commit.text().trim().to_string();
    if head.is_empty() {
        return Ok(Rows::new());
    }
    let mut grep = vec!["grep", "-e", "<!-- id:", &head, "--"];
    grep.extend(SHEETS);
    let found = git(&grep)?;
    if found.code > 1 {
        return Err(found.err.trim().into());
    }
    let weighed = run(
        &seam("DAYLOG_NOTES_CMD", &["board", "--weigh"])?,
        &found.out,
    )?;
    if weighed.code != 0 {
        return Err(match weighed.err.trim() {
            "" => format!("notes board --weigh: {}", weighed.why()),
            _ => weighed.why(),
        });
    }
    let rows = json::slurp(&weighed.text(), "notes board --weigh")
        .map_err(|_| "notes board --weigh: not JSON lines")?;
    by_id(rows)
}

/// The rows by id. One id on a sheet and a version note at once (mid-roll): the closed record wins,
/// whatever the grep order.
pub(super) fn by_id(rows: Vec<Value>) -> Result<Rows, String> {
    let mut out = Rows::new();
    for r in rows {
        let id = match r.at("id") {
            Value::Null => return Err("notes board --weigh: a row with no id".into()),
            id => id.text(),
        };
        if out.get(&id).is_none_or(is_open) {
            out.insert(id, r);
        }
    }
    Ok(out)
}

/// The board fields of one scope. closed is done plus dropped, the sum the week line and older
/// records read.
fn fields(
    opened: &[&Value],
    left: &[(&Value, bool)],
    now: &[&Value],
) -> Vec<(&'static str, Value)> {
    let pts = |rows: &[&Value]| Value::Num(rows.iter().map(|r| r.at("weight").f()).sum());
    let of = |delivered: bool| -> Vec<&Value> {
        left.iter()
            .filter(|(_, d)| *d == delivered)
            .map(|(r, _)| *r)
            .collect()
    };
    let (done, dropped) = (of(true), of(false));
    let still: Vec<&Value> = now.iter().copied().filter(|r| is_open(r)).collect();
    vec![
        ("opened", count(opened.len())),
        ("closed", count(left.len())),
        ("done", count(done.len())),
        ("dropped", count(dropped.len())),
        ("open_end", count(still.len())),
        ("opened_pts", pts(opened)),
        ("done_pts", pts(&done)),
        ("dropped_pts", pts(&dropped)),
        ("open_pts", pts(&still)),
    ]
}

/// The board section of a day whose start has no rows: rows have had ids since 2026-11-04, and before
/// that there is nothing to join on, so only what is open at the end is known.
fn unjoined(now: &Rows) -> Value {
    let unknown = [
        "opened",
        "closed",
        "done",
        "dropped",
        "opened_pts",
        "done_pts",
        "dropped_pts",
    ];
    let mut out: Vec<_> = unknown.iter().map(|k| (*k, Value::Null)).collect();
    let still: Vec<&Value> = now.values().filter(|r| is_open(r)).collect();
    let known = |v: Value| if now.is_empty() { Value::Null } else { v };
    let pts = still.iter().map(|r| r.at("weight").f()).sum();
    out.push(("open_end", known(count(still.len()))));
    out.push(("open_pts", known(Value::Num(pts))));
    Value::obj(out)
}

/// The same fields for each project with a row open, opened or closed, the most open points first.
fn by_project(opened: &[&Value], left: &[(&Value, bool)], now: &[&Value]) -> Vec<Value> {
    let project = |r: &Value| r.at("project").text();
    let names: BTreeSet<String> = opened
        .iter()
        .chain(left.iter().map(|(r, _)| r))
        .chain(now)
        .map(|r| project(r))
        .collect();
    let mut by = Vec::new();
    for n in names {
        let mine = |r: &&Value| project(r) == n;
        let of_project = fields(
            &opened.iter().copied().filter(mine).collect::<Vec<_>>(),
            &left
                .iter()
                .copied()
                .filter(|(r, _)| mine(r))
                .collect::<Vec<_>>(),
            &now.iter().copied().filter(mine).collect::<Vec<_>>(),
        );
        let mut row = vec![("project", Value::Str(n.clone()))];
        row.extend(of_project);
        let row = Value::obj(row);
        if ["open_end", "opened", "closed"]
            .iter()
            .any(|k| row.at(k).f() > 0.0)
        {
            by.push(row);
        }
    }
    // The names are in order, and the sort is stable.
    by.sort_by(|a, b| b.at("open_pts").f().total_cmp(&a.at("open_pts").f()));
    by
}

/// The board section of the day `was` opened and `now` closed.
pub(super) fn between(was: &Rows, now: &Rows) -> Value {
    if was.is_empty() {
        return unjoined(now);
    }
    let opened: Vec<&Value> = now
        .iter()
        .filter(|(id, _)| !was.contains_key(*id))
        .map(|(_, r)| r)
        .collect();
    // A row leaves the open board by closing today (open at the start, or opened today) or by
    // leaving every sheet while open, which is a drop whatever it weighed.
    let closed = now
        .iter()
        .filter(|(id, r)| !is_open(r) && was.get(*id).is_none_or(is_open))
        .map(|(_, r)| (r, r.at("state").as_str() == Some("done")));
    let gone = was
        .iter()
        .filter(|(id, r)| is_open(r) && !now.contains_key(*id))
        .map(|(_, r)| (r, false));
    let left: Vec<(&Value, bool)> = closed.chain(gone).collect();
    let all: Vec<&Value> = now.values().collect();
    let mut out = fields(&opened, &left, &all);
    out.push(("by_project", Value::Arr(by_project(&opened, &left, &all))));
    Value::obj(out)
}

/// The day's board section, `[start, end)`.
pub(super) fn flow(start: i64, end: i64) -> Result<Value, String> {
    let was = rows_at(start)?;
    Ok(between(&was, &rows_at(end)?))
}
