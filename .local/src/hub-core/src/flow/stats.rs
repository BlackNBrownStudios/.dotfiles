//! Flow's Stats, described once for both hubs: the flow verdict's lines, each under the name of the
//! entry it is about with the page that shows its cause and its Run now, then the moves note; and
//! the stages table, one row per main state ([`super::stats`]). agent-web serves the lines with the
//! rail (`/api/flow`) and the table at `/api/flow/stats`, the hub TUI draws the lines under its
//! rail; each draws them with its page drawer.

use super::{Pick, Rail, Said, StageRow};
use crate::display::Shown;
use crate::table::Summary;
use crate::view::{Cell, Col, Ctl, Part, Row, Run, Section, Table, Tone};

/// The stages table: its URL prefix and its id.
pub const PRE: &str = "f";
pub const ID: &str = "flow-st";
/// The least room the reason column gets on a narrow terminal.
const REASON: usize = 20; // mechanism: the page's shape on every terminal, not a per-host choice

/// The verdict's lines: the ones about the verdict itself (it could not be read) first, then each
/// entry's under its label, in rail order; each line that names a runner is followed by its Run
/// now (a `runner` control, the web's), and the moves note closes them, muted.
pub fn verdict(r: &Rail) -> Vec<Part> {
    let named = r.walk().into_iter().flat_map(|e| {
        let (label, said) = match e {
            Pick::Node(n) => (n.label.full(), &n.said),
            Pick::Link(l) => (l.label.full(), &l.said),
        };
        said.iter().map(move |s| (Some(label), s))
    });
    let mut out: Vec<Part> = r
        .unplaced
        .iter()
        .map(|s| (None, s))
        .chain(named)
        .flat_map(|(who, s)| said(who, s))
        .collect();
    if let Some(n) = &r.moves_note {
        out.push(Part::line(n.full(), Tone::Dim));
    }
    out
}

/// One verdict line: `who:` as a label, the sentence in its tone (a link to the page that shows
/// its cause when it has one), and the runner's Run now under it.
fn said(who: Option<&str>, s: &Said) -> Vec<Part> {
    let line = Run {
        href: (!s.to.is_empty()).then(|| s.to.clone()),
        ..Run::new(s.line.full(), Tone::level(s.tone))
    };
    let runs = who
        .map(|w| Run::new(&format!("{w}:"), Tone::Head))
        .into_iter()
        .chain([line])
        .collect();
    let mut out = vec![Part::Line { runs }];
    if !s.run.is_empty() {
        out.push(Part::Ctl(Ctl::new("runner", s.run)));
    }
    out
}

/// The stages table in its own section, so the web finds it by its prefix. `rows` are the rows
/// the view keeps; `view` is its search, sort and pager.
pub fn stages(rows: &[StageRow], view: Option<Summary>) -> Section {
    Section {
        id: "stages",
        head: None,
        parts: vec![Part::table(stages_table(rows, view))],
    }
}

fn stages_table(rows: &[StageRow], view: Option<Summary>) -> Table {
    Table {
        pre: PRE,
        id: ID,
        hint: "search a stage or a reason",
        head: None,
        view,
        cols: vec![
            Col::new("stage", "stage", false, 0),
            Col::new("in", "in 24h", true, 3),
            Col::new("out", "out 24h", true, 3),
            Col::new("p50", "wait p50", true, 2),
            Col::new("p90", "wait p90", true, 4),
            Col::new("work", "work held", true, 5),
            Col::new("share", "share", true, 6),
            Col::new("reason", "top reason", false, 1).flex(REASON),
        ],
        rows: rows.iter().map(|r| Row::of(stage_cells(r))).collect(),
        empty: Some(Shown::note_kept("No stage in the snapshot.")),
        more: None,
    }
}

/// A state's cells: a figure the snapshot lacks is blank, never a 0.
fn stage_cells(r: &StageRow) -> Vec<Cell> {
    let count = |v: Option<u64>| Cell::new(&v.map_or(String::new(), |n| n.to_string()));
    let mins = |v: Option<f64>| {
        Cell::new(&v.map_or(String::new(), |m| {
            agent_core::fmt::dur_min(Some(m.round() as i64))
        }))
    };
    let reason = match (&r.reason, r.reason_n) {
        (Some(w), Some(n)) => format!("{} {n}", w.full()),
        (Some(w), None) => w.full().to_string(),
        _ => String::new(),
    };
    vec![
        Cell::new(r.label.full()),
        count(r.in_24h),
        count(r.out_24h),
        mins(r.wait_p50_min),
        mins(r.wait_p90_min),
        mins(r.work_min),
        Cell::new(&r.work_pct.map_or(String::new(), |p| format!("{p:.0}%"))),
        Cell::tone(&reason, Tone::Dim),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::Row as _;
    use crate::vocab::Level;

    /// The table's columns are the stage rows' own, so the web's search and sort keys name them.
    #[test]
    fn each_column_is_a_stage_rows_column() {
        for c in stages_table(&[], None).cols {
            assert!(StageRow::COLUMNS.contains(&c.key), "{}", c.key);
        }
    }

    #[test]
    fn a_figure_the_snapshot_lacks_is_blank_and_minutes_read_as_durations() {
        let r = StageRow {
            label: Shown::name("running"),
            in_24h: Some(4),
            wait_p50_min: Some(90.4),
            work_pct: Some(62.0),
            reason: Some(Shown::note("slots")),
            reason_n: Some(3),
            ..StageRow::default()
        };
        let v: Vec<String> = stage_cells(&r).into_iter().map(|c| c.value).collect();
        assert_eq!(v, ["running", "4", "", "1h30m", "", "", "62%", "slots 3"]);
    }

    #[test]
    fn a_verdict_line_names_its_entry_links_its_cause_and_carries_its_run_now() {
        let s = Said {
            line: Shown::note("Dispatch slow 2h00m."),
            tone: Level::Warn,
            to: "#flow".into(),
            run: "dispatch",
        };
        let parts = said(Some("dispatch"), &s);
        let Part::Line { runs } = &parts[0] else {
            panic!("{parts:?}")
        };
        let texts: Vec<&str> = runs.iter().map(|r| r.text.full()).collect();
        assert_eq!(texts, ["dispatch:", "Dispatch slow 2h00m."]);
        assert_eq!((runs[1].tone, runs[1].href.as_deref()), (Tone::Warn, Some("#flow")));
        assert!(matches!(&parts[1], Part::Ctl(c) if c.ctl == "runner" && c.target == "dispatch"));
        // NEGATIVE CONTROL: a line about the verdict itself has no label, no link and no Run now.
        let bare = Said {
            to: String::new(),
            run: "",
            ..s
        };
        let parts = said(None, &bare);
        assert_eq!(parts.len(), 1);
        let Part::Line { runs } = &parts[0] else {
            panic!("{parts:?}")
        };
        assert_eq!((runs.len(), runs[0].href.is_none()), (1, true));
    }
}
