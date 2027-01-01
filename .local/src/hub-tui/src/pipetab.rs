//! Pipelines selection and keys over hub-core's shared page description.

use crate::datatable::DataTable;
use crate::fmt::Palette;
use crate::pagedraw::{Draw, Keyed};
use hub_core::pipelines::{page, Detail, Pipeline, Pipelines};
use ratatui::text::Line;

#[derive(Default)]
pub struct PipelinesView {
    pub table: DataTable,
    pub open: Option<Detail>,
}

pub type RowId = (String, String);
pub fn row_id(r: &Pipeline) -> RowId {
    (r.repo.clone(), r.file.clone())
}

impl PipelinesView {
    pub fn shown<'a>(&self, p: &'a Pipelines) -> Vec<&'a Pipeline> {
        self.table.view.apply(&p.rows)
    }

    pub fn selected<'a>(&self, p: &'a Pipelines) -> Option<&'a Pipeline> {
        self.shown(p).get(self.table.sel).copied()
    }

    pub fn reselect(&mut self, p: &Pipelines, id: Option<RowId>) {
        self.table
            .reselect(&self.shown(p), id, |r, id| row_id(r) == *id);
    }

    pub fn lines(&self, p: Option<&Pipelines>, pal: Palette, w: usize) -> Vec<Line<'static>> {
        let Some(p) = p else {
            return vec![
                Line::styled("PIPELINES", pal.head()),
                Line::styled("Reading pipelines...", pal.dim()),
            ];
        };
        let mut draw = Draw::plain(pal, w);
        draw.cursor = Some((page::LIST_ID, self.table.sel));
        draw.keyed = Some(Keyed {
            id: page::LIST_ID,
            typing: self.table.typing.as_deref(),
            keys: "/ query  f state  s/S sort  x clear",
        });
        let mut out = vec![];
        draw.section(&page::list(p, &self.table.view), &mut out);
        if let Some(d) = &self.open {
            // Last runs has no cursor; it is the ten newest records, not another active table.
            draw.fold = usize::MAX;
            draw.section(&page::detail(d, &Default::default(), 1, p.at), &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;

    fn text(l: &Line) -> String {
        l.spans.iter().map(|s| s.content.as_ref()).collect()
    }

    fn pipe(state: &str, project: &str, name: &str, pass: Option<u32>) -> Pipeline {
        // A private field (the Schedules row) leaves only a default to build from.
        let mut r = Pipeline::default();
        r.state = state.into();
        r.why = Shown::note(&format!("{name} is {state}"));
        r.repo = format!("o/{project}");
        r.project = project.into();
        r.pipeline = Shown::name(name);
        r.file = format!(".github/workflows/{}.yml", name.to_lowercase());
        r.on = "dispatch, cron".into();
        r.nightly = "on".into();
        r.schedule = "02:00 daily".into();
        r.pass = pass;
        r.runs = 12;
        r.usual = Some(1500);
        r.p90 = Some(2400);
        r
    }

    fn sample() -> Pipelines {
        Pipelines {
            at: 1_800_000_000,
            summary: Shown::sub("2 pipelines in 2 repos, 1 red"),
            red: 1,
            rows: vec![
                pipe("red", "unity-core-playground", "Tests", Some(40)),
                pipe("ok", "binks", "CI", Some(100)),
            ],
            errors: vec![],
        }
    }

    #[test]
    fn the_table_fits_eighty_and_keeps_state_pipeline_and_pass() {
        for w in [80, 120] {
            let mut p = sample();
            p.rows[0].pipeline = Shown::name(&"A pipeline with a long name ".repeat(8));
            let l = PipelinesView::default().lines(Some(&p), Palette::default(), w);
            let all: Vec<String> = l.iter().map(text).collect();
            assert!(all[0].starts_with("PIPELINES"));
            assert!(all.iter().all(|l| l.chars().count() <= w), "{all:?}");
            let head = all.iter().find(|l| l.starts_with("STATE")).expect("header");
            for col in ["STATE", "PIPELINE", "NEXT", "PASS"] {
                assert!(head.contains(col), "{head}");
            }
            assert!(all.iter().any(|l| l.contains("red") && l.contains("40%")));
            assert!(all.iter().any(|l| l.contains("A pipeline")));
        }
    }

    #[test]
    fn the_wide_table_draws_every_column() {
        let l = PipelinesView::default().lines(Some(&sample()), Palette::default(), 200);
        let head = l.iter().map(text).find(|l| l.starts_with("STATE")).unwrap();
        for h in [
            "STATE", "REPO", "PIPELINE", "TRIGGER", "NIGHTLY", "SCHEDULE", "NEXT", "LAST RUN",
            "PASS", "RUNS", "USUAL", "P90",
        ] {
            assert!(head.contains(h), "{head}");
        }
    }

    #[test]
    fn a_chip_narrows_and_a_reselect_follows_the_row() {
        let p = sample();
        let mut v = PipelinesView::default();
        v.reselect(&p, Some(row_id(&p.rows[1])));
        assert_eq!(v.selected(&p).map(|r| r.pipeline.full()), Some("CI"));
        v.table.view.state = "red".into();
        assert_eq!(v.shown(&p).len(), 1);
        v.reselect(&p, Some(row_id(&p.rows[1])));
        assert_eq!(v.selected(&p).map(|r| r.pipeline.full()), Some("Tests"));
    }

    #[test]
    fn the_detail_says_why_its_file_and_its_runs() {
        let p = sample();
        let d = Detail {
            row: p.rows[0].clone(),
            purpose: Some(Shown::note("the one full run")),
            crons: vec![Shown::note("0 2 * * * (02:00 daily)")],
            jobs: Shown::note("EditMode, PlayMode"),
            night_title: None,
            runs: vec![],
        };
        let v = PipelinesView {
            open: Some(d),
            ..Default::default()
        };
        let all: Vec<String> = v
            .lines(Some(&p), Palette::default(), 80)
            .iter()
            .map(text)
            .collect();
        assert!(all
            .iter()
            .any(|l| l.starts_with("UNITY-CORE-PLAYGROUND / TESTS")));
        assert!(all
            .iter()
            .any(|l| l.contains("Pipeline state red Tests is red")));
        assert!(all
            .iter()
            .any(|l| l.contains("File") && l.contains("tests.yml")));
        assert!(all
            .iter()
            .any(|l| l.contains("Cron") && l.contains("02:00 daily")));
        assert!(all.iter().any(|l| l.contains("No runs in the ledger")));
    }

    #[test]
    fn nothing_read_says_so() {
        let l = PipelinesView::default().lines(None, Palette::default(), 80);
        assert_eq!(text(&l[1]), "Reading pipelines...");
    }
}
