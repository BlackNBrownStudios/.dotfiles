//! The session registry (session_registry/file.rs, the newest row of each finished session)
//! as rows: `agent-usage rows` and `rollup`, and the rows `changelog` renders. No network and no
//! recompute, since the cockpit calls these on every keypress.

use std::cmp::Ordering;
use std::path::Path;

use crate::session_registry::file;
use fleet_base::ere::collate;
use fleet_base::json::{self, Value};

/// The columns of a row, in print order.
pub const ID: usize = 0; // mechanism: column index
pub const UPDATED: usize = 1; // mechanism: column index
pub const EDITS: usize = 2; // mechanism: column index
pub const COST: usize = 3; // mechanism: column index
/// `1` when the session has no telemetry, so a caller renders `-` and not a `$0.00` that reads as free.
pub const NOCOST: usize = 4; // mechanism: column index
pub const TOKENS: usize = 5; // mechanism: column index
pub const MODELS: usize = 6; // mechanism: column index
pub const LABEL: usize = 8; // mechanism: column index

/// One session's row as text cells. An empty field is `-`, never blank: TAB is IFS whitespace in
/// bash, so `read` collapses an empty middle field and every later one lands a column left.
#[derive(Debug, Clone, PartialEq)]
pub struct Row(pub Vec<String>);

impl Row {
    /// Cell `i` as a number, 0 for text.
    pub fn n(&self, i: usize) -> f64 {
        self.0[i].parse().unwrap_or(0.0)
    }

    pub fn nocost(&self) -> bool {
        self.0[NOCOST] == "1"
    }

    fn line(&self) -> String {
        self.0.join("\t")
    }
}

/// `rows` as TSV, a line each.
fn tsv(rows: &[Row]) -> String {
    rows.iter().map(|r| r.line() + "\n").collect()
}

/// A window of `updated` stamps, both ends included, read as jq reads the flag: a JSON number.
/// `None` for one that is not a number, which matches no row.
fn window(since: &str, until: &str) -> Option<(Value, Value)> {
    Some((json::number(since)?, json::number(until)?))
}

/// The one projection of a registry record, shared by `rows`, `rollup` and `changelog`; `None`
/// outside the window or with no session id. The label is the title, else the commit or prompt.
fn row(r: &Value, (since, until): &(Value, Value)) -> Option<Row> {
    let zero = Value::Num(0.0);
    let updated = r.or("updated", &zero);
    let inside = json::cmp(updated, since) != Ordering::Less
        && json::cmp(updated, until) != Ordering::Greater;
    if !r.at("session_id").truthy() || !inside {
        return None;
    }
    let title = Some(r.or("title", &Value::Null)).filter(|t| t.truthy() && !t.text().is_empty());
    let label = title.unwrap_or_else(|| r.or("head_commit", r.at("first_prompt")));
    let models: Vec<String> = r.at("models").items().iter().map(json::join_cell).collect();
    let cells = [
        r.at("session_id").text(),
        updated.text(),
        r.or("edits", &zero).text(),
        r.or("cost_usd", &zero).text(),
        if *r.at("cost_usd") == Value::Null {
            "1"
        } else {
            "0"
        }
        .into(),
        r.at("tokens").or("total", &zero).text(),
        models.join(","),
        r.or("duration_s", &zero).text(),
        json::or_dash(label),
    ];
    let cell = |c: String| match c.is_empty() {
        true => "-".into(),
        false => json::tsv_escape(&c),
    };
    Some(Row(cells.into_iter().map(cell).collect()))
}

/// `sort -t TAB -k<i+1>,<i+1>rn`: the largest `cell` first, equal ones by the whole line.
fn largest_first(rows: &mut [Row], i: usize) {
    rows.sort_by(|a, b| {
        b.n(i)
            .total_cmp(&a.n(i))
            .then_with(|| collate(&a.line(), &b.line()))
    });
}

/// The latest second a window runs to when no `--until` is given.
const UNTIL_MAX: &str = "99999999999"; // mechanism: past any epoch stamp

/// A project's sessions updated since `since`, newest first.
pub fn rows(root: &Path, project: &str, since: &str) -> Vec<Row> {
    let Some(w) = window(since, UNTIL_MAX) else {
        return Vec::new();
    };
    let mut out: Vec<Row> = file::read(root, project, "agent-usage")
        .iter()
        .flat_map(|(_, rows)| rows)
        .filter_map(|r| row(r, &w))
        .collect();
    largest_first(&mut out, UPDATED);
    out
}

/// `rows <project> [--since E] [--limit N]`.
pub fn rows_verb(argv: &[String]) -> i32 {
    let a = match super::args(argv, &["--since", "--limit"], &[]) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    if a.what.is_empty() {
        return super::usage("rows <project> [--since E]");
    }
    let limit = match a.value("--limit", "0").parse::<i64>() {
        Ok(n) if n > 0 => n as usize,
        _ => usize::MAX,
    };
    let mut rows = rows(
        &agent_core::store::path("sessions"),
        &a.what,
        a.value("--since", "0"),
    );
    rows.truncate(limit);
    super::put(&tsv(&rows))
}

/// The total of a column.
pub fn sum(rows: &[Row], i: usize) -> f64 {
    rows.iter().map(|r| r.n(i)).sum()
}

/// How many rows have no telemetry.
pub fn uncosted(rows: &[Row]) -> usize {
    rows.iter().filter(|r| r.nocost()).count()
}

/// The cost column of a fold.
const FOLD_COST: usize = 4; // mechanism: column index

/// A fold of rows: `name, sessions, edits, tokens, cost, nocost`. `nocost` counts the sessions with
/// no telemetry, so a caller can say how much of the cost was measured; a bare total reads as all.
fn fold(name: &str, rows: &[Row]) -> Row {
    let [edits, tokens, cost] = [EDITS, TOKENS, COST].map(|i| sum(rows, i));
    let nocost = uncosted(rows) as f64;
    totals(name, rows.len() as f64, [edits, tokens, cost, nocost])
}

fn totals(name: &str, n: f64, [edits, tokens, cost, nocost]: [f64; 4]) -> Row {
    let int = |x: f64| format!("{:.0}", x.trunc());
    Row(vec![
        name.into(),
        int(n),
        int(edits),
        int(tokens),
        format!("{cost:.2}"),
        int(nocost),
    ])
}

/// Each project's fold in the window, the dearest first, then a `TOTAL` of the figures shown;
/// nothing with no session.
fn rollup(root: &Path, project: &str, since: &str, until: &str) -> Vec<Row> {
    let Some(w) = window(since, until) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (f, rows) in file::read(root, project, "agent-usage") {
        let rows: Vec<Row> = rows.iter().filter_map(|r| row(r, &w)).collect();
        let name = f.parent().and_then(Path::file_name).unwrap_or_default();
        if !rows.is_empty() {
            out.push(fold(&name.to_string_lossy(), &rows));
        }
    }
    largest_first(&mut out, FOLD_COST);
    if !out.is_empty() {
        let [n, rest @ ..] = [1, 2, 3, FOLD_COST, 5].map(|i| sum(&out, i));
        out.push(totals("TOTAL", n, rest));
    }
    out
}

/// `rollup [--project P | P] [--since E] [--until E]`.
pub fn rollup_verb(argv: &[String]) -> i32 {
    let a = match super::args(argv, &["--project", "--since", "--until"], &[]) {
        Ok(a) => a,
        Err(rc) => return rc,
    };
    let project = a.value("--project", &a.what);
    let (since, until) = (a.value("--since", "0"), a.value("--until", UNTIL_MAX));
    super::put(&tsv(&rollup(
        &agent_core::store::path("sessions"),
        project,
        since,
        until,
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn store(name: &str, projects: &[(&str, &str)]) -> Scratch {
        let root = Scratch::new(name);
        for (p, text) in projects {
            write(&file::of(&root.0, p), text);
        }
        root
    }

    fn lines(rows: &[Row]) -> Vec<String> {
        rows.iter().map(Row::line).collect()
    }

    const DEMO: &str = r#"{"session_id":"s1","edits":5,"title":"has models","updated":2000,"cost_usd":1.5,"tokens":{"total":100},"models":["m1","m2"],"duration_s":60}
{"session_id":"s2","edits":6,"title":"","head_commit":"abc fix","updated":3000,"cost_usd":null,"tokens":{"total":200},"models":[],"duration_s":0}
not json
{"session_id":"s3","first_prompt":"a\tb","updated":2000}
{"title":"no id","updated":2000}
"#;

    #[test]
    fn rows_are_newest_first_with_no_blank_cell_and_ties_by_line() {
        let root = store("usage-rows", &[("demo", DEMO)]);
        assert_eq!(
            lines(&rows(&root.0, "demo", "0")),
            [
                "s2\t3000\t6\t0\t1\t200\t-\t0\tabc fix",
                "s1\t2000\t5\t1.5\t0\t100\tm1,m2\t60\thas models",
                "s3\t2000\t0\t0\t1\t0\t-\t0\ta\\tb",
            ]
        );
        assert_eq!(rows(&root.0, "demo", "2001").len(), 1);
        assert!(rows(&root.0, "demo", "soon").is_empty());
        assert!(rows(&root.0, "absent", "0").is_empty());
    }

    #[test]
    fn a_session_with_rows_in_several_segments_is_counted_once_by_its_newest() {
        let root = Scratch::new("usage-segments");
        for (name, updated, cost) in [
            ("0000000001-a", 1, 1),
            ("0000000002-b", 9, 3),
            ("live-a", 5, 2),
        ] {
            let row =
                format!("{{\"session_id\":\"s\",\"updated\":{updated},\"cost_usd\":{cost}}}\n");
            write(&root.0.join(format!("demo/sessions.d/{name}.jsonl")), &row);
        }
        assert_eq!(
            lines(&rows(&root.0, "demo", "0")),
            ["s\t9\t0\t3\t0\t0\t-\t0\t-"]
        );
        assert_eq!(
            lines(&rollup(&root.0, "", "0", UNTIL_MAX))[0],
            "demo\t1\t0\t0\t3.00\t0"
        );
        let last = crate::usage::burn_sources::registry_files(&root.0);
        assert_eq!((last.len(), last[0]["s"].at("cost_usd").f()), (1, 3.0));
    }

    #[test]
    fn rollup_sorts_by_cost_and_totals_the_figures_shown() {
        let two = "{\"session_id\":\"a\",\"updated\":5,\"cost_usd\":2.004,\"edits\":1,\"tokens\":{\"total\":7}}\n{\"session_id\":\"b\",\"updated\":9,\"cost_usd\":0.5}\n";
        let root = store(
            "usage-rollup",
            &[("demo", DEMO), ("two", two), ("empty", "")],
        );
        assert_eq!(
            lines(&rollup(&root.0, "", "0", UNTIL_MAX)),
            [
                "two\t2\t1\t7\t2.50\t0",
                "demo\t3\t11\t300\t1.50\t2",
                "TOTAL\t5\t12\t307\t4.00\t2",
            ]
        );
        assert_eq!(
            lines(&rollup(&root.0, "two", "0", "8")),
            ["two\t1\t1\t7\t2.00\t0", "TOTAL\t1\t1\t7\t2.00\t0"]
        );
        assert!(rollup(&root.0, "", "10000", UNTIL_MAX).is_empty());
    }
}
