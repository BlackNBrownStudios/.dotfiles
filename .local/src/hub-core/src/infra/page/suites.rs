//! Infra's Tests section described once (`view`): one table a lane (a declared test workflow),
//! its head naming the workflow with its count and verdict, its rows the suites of the run it
//! shows. agent-web's `page.js` draws it under the tab's own bar, run picker and opened suite
//! (ci.js), which stay that tab's wiring; the terminal does not read the suites.

use agent_core::fmt::dur_secs;

use crate::display::Shown;
use crate::junit::{Suite, Totals};
use crate::table::Summary;
use crate::view::{Cell, Col, Head, Kind, Row, Table, Tone};

/// The suites' view-key prefix in the URL (`tq`, `ts`, `tsort`, `tdir`, `tpg`); ci.js `TESTS_PRE`
/// is written from it (agent-web assets.rs `generated`).
pub const PRE: &str = "t";

/// A lane's workflow as its head names it: the file without `.github/workflows/` or `.yml`.
pub fn lane_name(workflow: &str) -> &str {
    let file = workflow.rsplit('/').next().unwrap_or(workflow);
    file.strip_suffix(".yml")
        .or_else(|| file.strip_suffix(".yaml"))
        .unwrap_or(file)
}

/// The key an opened suite is found by: its run, tier and file, since two lanes can run a file of
/// the same name. ci.js reads the tier and file back from it.
pub fn suite_key(run: u64, s: &Suite) -> String {
    format!("{run}|{}|{}", s.tier, s.suite)
}

/// A suite's time: minutes and up as a duration, under a minute in seconds, none as `-`.
fn test_time(s: f64) -> String {
    match s {
        s if s >= 60.0 => dur_secs(s),
        s if s >= 10.0 => format!("{s:.0}s"),
        s if s > 0.0 => format!("{s:.2}s"),
        _ => "-".into(),
    }
}

/// A count that colours when it is not zero, muted when it is.
fn count(n: usize, on: Tone) -> Cell {
    Cell::tone(&n.to_string(), if n > 0 { on } else { Tone::Dim })
}

fn suite_row(run: u64, s: &Suite) -> Row {
    Row {
        key: Some(suite_key(run, s)),
        opens: Some(false),
        kind: Kind::Plain,
        ..Row::of(vec![
            Cell::tone(&s.state, Tone::level(s.level)),
            Cell::new(&s.tier),
            Cell::new(&s.suite),
            Cell::new(&s.tests.to_string()),
            count(s.failed, Tone::Bad),
            count(s.quarantined, Tone::Warn),
            Cell::tone(&s.skipped.to_string(), Tone::Dim),
            Cell::new(&test_time(s.time)),
        ])
    }
}

/// One lane's table: `run` the run it shows (none with no finished run, so no rows), `rows` the
/// suites the view keeps with `t` their summary, `totals` what the run counted. Its head says the
/// totals only when `among` other lanes, since a lone lane's are the section's tile. The suite
/// column takes the room left: a dotted class name has no space to wrap at.
pub fn lane_table(
    workflow: &str,
    run: Option<u64>,
    rows: &[&Suite],
    t: Summary,
    totals: &Totals,
    among: bool,
) -> Table {
    let tone = if totals.failed_suites > 0 {
        Tone::Bad
    } else {
        Tone::Plain
    };
    let count = run.map(|_| {
        if t.shown == t.total {
            t.total.to_string()
        } else {
            format!("{} of {}", t.shown, t.total)
        }
    });
    let says = (run.is_some() && among).then(|| Shown::note_kept(&totals.says()));
    let empty = match run {
        None => format!("{workflow}: no finished run in the ledger"),
        Some(_) if t.total > 0 => "No suites match.".into(),
        Some(_) => "No suites in this run.".into(),
    };
    Table {
        pre: PRE,
        id: "tst",
        head: Some(Head {
            name: Shown::title(lane_name(workflow)),
            count,
            tone,
            says,
            fold: None,
        }),
        cols: vec![
            Col::new("state", "state", false, 1),
            Col::new("tier", "tier", false, 4),
            Col::new("suite", "suite", false, 0).flex(16),
            Col::new("tests", "tests", true, 3),
            Col::new("failed", "failed", true, 2),
            Col::new("quarantined", "quarantined", true, 5),
            Col::new("skipped", "skipped", true, 6),
            Col::new("time", "time", true, 7),
        ],
        rows: run.map_or_else(Vec::new, |r| rows.iter().map(|s| suite_row(r, s)).collect()),
        empty: Some(Shown::note_kept(&empty)),
        view: Some(t),
        ..Table::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::View;

    fn suite(name: &str, failed: usize, time: f64) -> Suite {
        let cases = (0..4)
            .map(|i| crate::junit::Case {
                test: format!("t{i}"),
                result: if i < failed { "failed" } else { "passed" }.into(),
                ..Default::default()
            })
            .collect();
        let mut s = Suite::new("unit", name, cases);
        s.time = time;
        s
    }

    #[test]
    fn a_lane_heads_its_suites_with_its_workflow_and_marks_each_count() {
        let all = [suite("a.bats", 1, 75.0), suite("b.bats", 0, 3.5)];
        let (rows, t) = View::default().summary(&all);
        let totals = crate::junit::totals(&all);
        let tb = lane_table(
            ".github/workflows/tests.yml",
            Some(9),
            &rows,
            t,
            &totals,
            true,
        );
        let h = tb.head.as_ref().unwrap();
        assert_eq!(h.name.full(), "tests");
        assert_eq!((h.count.as_deref(), h.tone), (Some("2"), Tone::Bad));
        assert!(h.says.as_ref().unwrap().full().contains("1 failed"));
        assert_eq!(tb.rows[0].key.as_deref(), Some("9|unit|a.bats"));
        assert_eq!(tb.rows[0].opens, Some(false));
        let cells = |r: &Row| r.cells.iter().map(|c| c.value.clone()).collect::<Vec<_>>();
        assert_eq!(cells(&tb.rows[0])[7], "1m");
        assert_eq!(tb.rows[0].cells[4].tone, Tone::Bad);
        assert_eq!(tb.rows[1].cells[4].tone, Tone::Dim);
        assert_eq!(cells(&tb.rows[1])[7], "3.50s");
        let suite_col = tb.cols.iter().find(|c| c.key == "suite").unwrap();
        assert_eq!((suite_col.drop, suite_col.flex > 0), (0, true));
    }

    #[test]
    fn a_lane_with_no_run_says_so_and_lists_nothing() {
        let (rows, t) = View::default().summary::<Suite>(&[]);
        let tb = lane_table("ci/nightly.yaml", None, &rows, t, &Totals::default(), false);
        assert_eq!(tb.head.as_ref().unwrap().name.full(), "nightly");
        assert_eq!(tb.head.as_ref().unwrap().count, None);
        assert!(tb.rows.is_empty());
        assert_eq!(
            tb.empty.as_ref().unwrap().full(),
            "ci/nightly.yaml: no finished run in the ledger"
        );
    }
}
