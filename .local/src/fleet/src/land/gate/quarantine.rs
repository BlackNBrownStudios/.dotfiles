//! A full landing whose head's quarantine list still names a row it closes stops, since a closed owner row trips
//! quarantine-expiry (5 trips; ucp-4132 closed on #3782 with 7 entries left for ucp-4542, ar-8975). The PR re-points each
//! line's owner to the open row that carries the work, or deletes the line (a lift), and re-runs. The repo's own reader
//! runs on HEAD's copy of its folder and the list's (git archive: the reader imports its siblings and reads config/ci),
//! report --json as schedules-sync reads it, so the line format has one parser and it is the head's. A --partial landing
//! or another PR of a done item closes no row, so is not checked, nor a repo without both files. A list it cannot read
//! stops too. Before the checks and on the head that merges.

use std::process::{Command, Stdio};

use super::ctx::{git, run, text, Ctx};
use super::{fail, item, Gate};
use crate::json::{self, Value};
use crate::land::plumb::lastline;

/// The repo's quarantine reader and list (unity-core-playground), as schedules-sync's QUARANTINE_FILES names them.
const READER: [&str; 2] = ["scripts/test", "quarantine.py"];
const LIST: [&str; 2] = ["config/ci", "quarantine.txt"];

/// The tests a row's refusal names before "...".
const NAMED: usize = 3; // mechanism: the width of one refusal line; the reader prints them all

// gate: al-quarantine-gate
pub fn gate(c: &Ctx) -> Gate {
    if c.partial || matches!(c.done_as.as_str(), "more" | "again") {
        return Ok(());
    }
    let (reader, list) = (READER.join("/"), LIST.join("/"));
    // From the repo root wherever agent-land runs.
    let args = [
        "ls-tree",
        "--full-tree",
        "--name-only",
        "HEAD",
        "--",
        &reader,
        &list,
    ];
    let Ok(have) = git(&args) else {
        // gate: al-quarantine-gate
        return fail(
            "quarantine",
            format!("git ls-tree HEAD could not list {list}. Nothing merged: re-run"),
        );
    };
    if have.lines().count() != 2 {
        return Ok(());
    }
    // A row another open item still works is left open by the board step and close_rows. A queue that cannot be read
    // leaves every row in, so the check is never skipped for it.
    let rows: Vec<String> = item::rows(c)
        .into_iter()
        .filter(|r| c.row_worker(r).is_none_or(|w| w.is_empty()))
        .filter_map(|r| r.split_once(':').map(|(_, id)| id.to_lowercase()))
        .collect();
    if rows.is_empty() {
        return Ok(());
    }
    let report = report(c, &reader, &list).or_else(|e| {
        // gate: al-quarantine-gate
        fail("quarantine", format!("could not read {list} at HEAD ({e}). Nothing merged: fix the list, push and re-run"))
    })?;
    let hits = owned(&report, &rows);
    if hits.is_empty() {
        return Ok(());
    }
    // gate: al-quarantine-gate
    fail("quarantine", format!("{list} still names row(s) this landing closes: {hits}closed, they trip quarantine-expiry. Nothing merged: in this PR re-point each line's owner to the open row that carries the work, or delete the line to lift it, then push and re-run"))
}

/// The reader's report on the list, both as HEAD holds them.
fn report(c: &Ctx, reader: &str, list: &str) -> Result<Value, String> {
    let dir = format!("{}/quarantine-{}", c.scratch, std::process::id());
    std::fs::create_dir_all(&dir).map_err(|e| format!("{dir}: {e}"))?;
    let tar = format!("{dir}.tar");
    let top = git(&["rev-parse", "--show-toplevel"])?;
    git(&[
        "-C", &top, "archive", "-o", &tar, "HEAD", READER[0], LIST[0],
    ])?;
    let (rc, _, err) = run(Command::new("tar").args(["-xf", &tar, "-C", &dir]));
    if rc != 0 {
        return Err(lastline(&err).to_string());
    }
    let mut py = Command::new("python3");
    py.args(["-E", "-s", reader, "report", "--json", "--file", list]);
    let (rc, out, err) = run(py.current_dir(&dir).stdin(Stdio::null()));
    json::parse(&out)
        .filter(|v| rc == 0 && matches!(v.at("tests"), Value::Arr(_)))
        .ok_or_else(|| {
            let said = [err.as_str(), "the reader printed no report"];
            lastline(said[usize::from(err.is_empty())]).to_string()
        })
}

/// `<row> owns <n> (<test>, ...); ` for each of ROWS the report's tests name.
fn owned(report: &Value, rows: &[String]) -> String {
    let mut by: Vec<(String, Vec<String>)> = Vec::new();
    for t in report.at("tests").items() {
        let (row, test) = (text(t, "row"), text(t, "test"));
        if !rows.contains(&row.to_lowercase()) {
            continue;
        }
        match by.iter_mut().find(|(r, _)| *r == row) {
            Some((_, tests)) => tests.push(test),
            None => by.push((row, vec![test])),
        }
    }
    by.iter()
        .map(|(row, tests)| {
            let shown = tests[..tests.len().min(NAMED)].join(", ");
            let more = ["", ", ..."][usize::from(tests.len() > NAMED)];
            format!("{row} owns {} ({shown}{more}); ", tests.len())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closing_rows_tests_are_counted_and_the_first_three_named() {
        let t = |row: &str, n: usize| format!(r#"{{"row":"{row}","test":"T{n}"}}"#);
        let all = [
            t("ucp-1", 1),
            t("UCP-1", 2),
            t("ucp-2", 3),
            t("ucp-1", 4),
            t("ucp-1", 5),
            t("ucp-1", 6),
        ];
        let v = json::parse(&format!(r#"{{"tests":[{}]}}"#, all.join(","))).unwrap();
        let rows = ["ucp-1".to_string()];
        assert_eq!(
            owned(&v, &rows),
            "ucp-1 owns 4 (T1, T4, T5, ...); UCP-1 owns 1 (T2); "
        );
        assert_eq!(owned(&v, &["ucp-9".to_string()]), "");
    }
}
