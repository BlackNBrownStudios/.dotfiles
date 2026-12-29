//! Sessions' Lanes inner tab: each harness and model's canary grade beside its real work, from
//! hub-core's `agent_lanes` (the reader agent-web draws too). Every cell is `Lane::cell`, so the
//! two surfaces word each number the same; this file only lays the rows out.

use hub_core::agent_lanes::{Lane, Lanes};
use hub_core::table::Row;
use hub_core::vocab::Level;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::{cell, clip_line, Table};
use crate::fmt::{heading, Palette};

/// Every column, most important first, so the last drop first as the terminal narrows (a column
/// not listed never shows): the lane, its canary pass rate beside claude's, and its real work.
const KEEP: [&str; 13] = [
    "harness",
    "model",
    "pass",
    "claude",
    "vs_claude",
    "landed",
    "items",
    "per_pr",
    "effort",
    "context",
    "runs",
    "redo",
    "min_run",
];
const RIGHT: [&str; 5] = ["runs", "items", "redo", "per_pr", "min_run"];

fn cols(names: &[&str]) -> Vec<usize> {
    names
        .iter()
        .map(|c| {
            Lane::COLUMNS
                .iter()
                .position(|k| k == c)
                .unwrap_or_else(|| panic!("{c} is no Lane column"))
        })
        .collect()
}

/// The page: the head with the lane count and fleet-bench's real-work window, each source that
/// could not be read, the chips and the legend, then one row a lane the view keeps, a lane `below`
/// claude in the bad hue. Not read yet says so and draws no rows, so a missing read never reads as
/// no lanes.
pub fn page(l: Option<&Lanes>, t: &DataTable, p: Palette, w: usize) -> Vec<Line<'static>> {
    let Some(l) = l else {
        return vec![Line::styled(
            "LANES  reading fleet-bench canary list and models...",
            p.dim(),
        )];
    };
    let window = l
        .work_days
        .map_or_else(String::new, |d| format!(", real work over {d}d"));
    let mut out = vec![clip_line(
        heading("LANES", format!("  {} lanes{window}", l.rows.len()), p),
        w,
    )];
    for e in &l.errors {
        out.push(clip_line(Line::styled(e.full().to_string(), p.warn()), w));
    }
    let shown = t.view.apply(&l.rows);
    let mut chips = t.status(&l.rows, p);
    chips.push(Span::styled(
        format!("    {} of {}", shown.len(), l.rows.len()),
        p.dim(),
    ));
    out.push(clip_line(Line::from(chips), w));
    out.extend(DataTable::legend::<Lane>(p, w));
    if shown.is_empty() {
        let why = if l.rows.is_empty() {
            "no lanes in either read"
        } else {
            "no lane matches (/ query, f state, x clears)"
        };
        out.push(Line::styled(why, p.dim()));
        return out;
    }
    let rows = shown
        .iter()
        .map(|r| {
            let st = if r.in_state("below") {
                p.hue(Level::Bad)
            } else {
                Style::default()
            };
            Lane::COLUMNS.iter().map(|c| cell(r.cell(c), st)).collect()
        })
        .collect();
    out.extend(
        Table {
            header: Lane::COLUMNS.to_vec(),
            rows,
            keep: cols(&KEEP),
            right: cols(&RIGHT),
            mark: t.mark::<Lane>(),
            ..Default::default()
        }
        .fit(w, p.dim()),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::plain;

    fn lanes() -> Lanes {
        Lanes {
            at: 1,
            errors: vec![],
            work_days: Some(7),
            rows: vec![
                Lane {
                    harness: "codex".into(),
                    model: "sol".into(),
                    effort: "high".into(),
                    runs: Some(162),
                    pass: Some(0.691),
                    claude: Some(0.65),
                    vs_claude: "overlap".into(),
                    items: Some(4),
                    landed: Some(0.75),
                    redo: Some(1),
                    ..Lane::default()
                },
                Lane {
                    harness: "codex".into(),
                    model: "astra".into(),
                    items: Some(1),
                    landed: Some(1.0),
                    ..Lane::default()
                },
            ],
        }
    }

    #[test]
    fn each_lane_is_one_row_with_hub_cores_cells() {
        let l = lanes();
        let text: Vec<String> = page(Some(&l), &DataTable::default(), Palette::default(), 160)
            .iter()
            .map(plain)
            .collect();
        assert!(
            text[0].starts_with("LANES  2 lanes, real work over 7d"),
            "{text:?}"
        );
        let sol = text.iter().find(|t| t.contains("sol")).expect("a sol row");
        for want in ["codex", "high", "162", "69%", "65%", "overlap", "75%"] {
            assert!(sol.contains(want), "{want} in {sol}");
        }
        // A lane only real work knows: its canary columns are `-`, never 0.
        let astra = text
            .iter()
            .find(|t| t.contains("astra"))
            .expect("an astra row");
        assert!(astra.contains(" - ") && !astra.contains(" 0 "), "{astra}");
    }

    #[test]
    fn the_state_chip_keeps_only_its_lanes() {
        let l = lanes();
        let t = DataTable {
            view: hub_core::table::View::new::<Lane>("", "canary", "", ""),
            ..Default::default()
        };
        let text: Vec<String> = page(Some(&l), &t, Palette::default(), 160)
            .iter()
            .map(plain)
            .collect();
        assert!(text.iter().any(|t| t.contains("1 of 2")), "{text:?}");
        assert!(text.iter().any(|t| t.contains("sol")), "{text:?}");
        assert!(!text.iter().any(|t| t.contains("astra")), "{text:?}");
    }

    #[test]
    fn no_read_yet_says_so_and_draws_no_rows() {
        let text: Vec<String> = page(None, &DataTable::default(), Palette::default(), 80)
            .iter()
            .map(plain)
            .collect();
        assert_eq!(text.len(), 1);
        assert!(text[0].contains("reading"), "{text:?}");
        let mut failed = lanes();
        failed.errors = vec![hub_core::display::Shown::note("fleet-bench models: exit 1")];
        let text: Vec<String> = page(
            Some(&failed),
            &DataTable::default(),
            Palette::default(),
            160,
        )
        .iter()
        .map(plain)
        .collect();
        assert!(
            text.iter()
                .any(|t| t.contains("fleet-bench models: exit 1")),
            "{text:?}"
        );
    }
}
