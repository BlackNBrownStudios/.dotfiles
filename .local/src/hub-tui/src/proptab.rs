//! Home's Proposals table: `hub_core::proposals` on the shared data table (`datatable`: `/`
//! query, `f` state, `s`/`S` sort, `x` clear), with the selected record under it. `a` accepts
//! and `d` rejects, through the CLI that runs the verb.

use hub_core::proposals::Proposal;
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::{clip_line, Cell, Table};
use crate::fmt::Palette;

/// `Proposal::COLUMNS` in capitals, in its order: the sort mark is placed by that index.
const HEADER: [&str; 5] = ["STREAM", "PROJECT", "PROPOSAL", "AGE", "VERB"];

#[derive(Default)]
pub struct ProposalsView {
    /// The query, state chip and sort, applied by `hub_core::table::View` as agent-web does.
    pub table: DataTable,
    /// Home's section opened as the whole table.
    pub open: bool,
    /// The selected record's lines show under the table.
    pub detail: bool,
    /// What the last accept or reject answered.
    pub said: Option<Result<String, String>>,
}

impl ProposalsView {
    pub fn shown<'a>(&self, rows: &'a [Proposal]) -> Vec<&'a Proposal> {
        self.table.view.apply(rows)
    }

    pub fn selected<'a>(&self, rows: &'a [Proposal]) -> Option<&'a Proposal> {
        self.shown(rows).get(self.table.sel).copied()
    }

    /// The view on the left, how many it keeps on the right, and the last decision's answer.
    pub fn status(&self, rows: &[Proposal], p: Palette) -> Vec<Line<'static>> {
        let mut spans = self.table.status(rows, p);
        spans.push(Span::styled(
            format!("    {} of {}", self.shown(rows).len(), rows.len()),
            p.dim(),
        ));
        let mut out = vec![Line::from(spans)];
        match &self.said {
            Some(Ok(s)) => out.push(Line::styled(s.clone(), p.dim())),
            Some(Err(e)) => out.push(Line::styled(e.clone(), p.warn())),
            None => {}
        }
        out
    }

    /// A header line, then one line per shown row, the selected one marked.
    pub fn lines(&self, rows: &[Proposal], p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
        let shown = self.shown(rows);
        if shown.is_empty() {
            let why = if rows.is_empty() {
                "nothing proposed"
            } else {
                "no proposal matches (/ query, f state, x clears)"
            };
            return vec![Line::styled(why, p.dim())];
        }
        let cells: Vec<Vec<Cell>> = shown
            .iter()
            .map(|r| {
                vec![
                    r.stream.clone().into(),
                    r.project.clone().into(),
                    r.title.text().into(),
                    agent_core::fmt::dur_since(r.at(), now).into(),
                    r.verb.clone().into(),
                ]
            })
            .collect();
        let mut out = Table {
            header: HEADER.to_vec(),
            rows: cells,
            keep: vec![2, 3, 0, 1, 4],
            flex: Some(2),
            flexmin: 20,
            flexkeep: true,
            right: vec![3],
            cap: vec![(0, 18), (1, 18)],
            mark: self.table.mark::<Proposal>(),
        }
        .fit(w, p.head());
        self.table.style(&mut out, p);
        out
    }

    /// The selected record: why, the evidence and exactly what an accept runs.
    pub fn record(&self, rows: &[Proposal], p: Palette, w: usize) -> Vec<Line<'static>> {
        let Some(r) = self.selected(rows) else {
            return vec![];
        };
        let field = |k: &str, v: &str| {
            clip_line(
                Line::from(vec![
                    Span::styled(format!("{k:<12}"), p.head()),
                    Span::raw(v.to_string()),
                ]),
                w,
            )
        };
        let mut out = vec![
            field("proposal", r.title.full()),
            field("why", r.why.full()),
        ];
        if !r.evidence_ref.is_empty() {
            out.push(field("evidence", &r.evidence_ref));
        }
        out.push(field("accept runs", &r.command));
        if let Some(e) = &r.error {
            out.push(field("last failed", e.full()));
        }
        out.push(field("expires", &r.expires));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proposals() -> Vec<Proposal> {
        ["other", "dotfiles", "other", "dotfiles"]
            .into_iter()
            .enumerate()
            .map(|(i, project)| Proposal {
                id: i.to_string(),
                project: project.into(),
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn selection_indexes_only_the_rows_the_query_keeps() {
        let rows = proposals();
        let mut view = ProposalsView::default();
        view.table.view.q = "project:dotfiles".into();

        assert_eq!(view.shown(&rows), vec![&rows[1], &rows[3]]);
        assert_eq!(view.selected(&rows), Some(&rows[1]));
        view.table.sel = 1;
        assert_eq!(view.selected(&rows), Some(&rows[3]));
        view.table.sel = 2;
        assert_eq!(view.selected(&rows), None);
    }

    #[test]
    fn a_query_with_no_matches_has_no_selection() {
        let rows = proposals();
        let mut view = ProposalsView::default();
        view.table.view.q = "project:missing".into();

        assert!(view.shown(&rows).is_empty());
        assert_eq!(view.selected(&rows), None);
        assert_eq!(view.selected(&[]), None);
    }
    #[test]
    fn proposal_lines_fit_40_and_120_columns() {
        let rows: Vec<Proposal> = ["first", "second"]
            .into_iter()
            .map(|title| Proposal {
                stream: "long-proposal-stream".into(),
                project: "long-project-name".into(),
                title: hub_core::display::Shown::name(&format!(
                    "{title} {}",
                    "proposal text ".repeat(20)
                )),
                verb: "queue".into(),
                ..Default::default()
            })
            .collect();
        let view = ProposalsView::default();
        let palette = Palette { no_color: true };
        for width in [40, 120] {
            let lines = view.lines(&rows, palette, 0, width);
            assert_eq!(lines.len(), rows.len() + 1);
            assert!(lines[0].to_string().contains("PROPOSAL"));
            for (line, title) in lines[1..].iter().zip(["first", "second"]) {
                assert!(line.to_string().contains(title), "{line:?}");
            }
            for line in lines {
                assert!(line.width() <= width, "{width} columns: {line:?}");
            }
        }
    }

    #[test]
    fn an_empty_proposal_table_renders_its_message() {
        let view = ProposalsView::default();
        for width in [40, 120] {
            let lines = view.lines(&[], Palette { no_color: true }, 0, width);
            assert_eq!(lines.len(), 1);
            assert_eq!(lines[0].to_string(), "nothing proposed");
            assert!(lines[0].width() <= width);
        }
    }
}
