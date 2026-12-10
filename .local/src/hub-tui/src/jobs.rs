//! The Jobs page: every job `hub_core::jobs::collect` finds (agentctl, timers, Unity gates,
//! local test runs, k8s; CI runs are one count line, their rows are the Releases page's Builds section) on the shared data table (`datatable`: `/` query, `f` state, `s`/`S` sort, `x`
//! clear), with a log pane under the list.

use hub_core::jobs::{Job, Jobs, Source, State};
use ratatui::crossterm::event::KeyCode;
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::{cell, Cell, Table};
use crate::fmt::{clock, Palette};
use agent_core::fmt::dur_secs;

/// `Job::COLUMNS` in capitals, in its order: the sort mark is placed by that index.
const HEADER: [&str; 9] = [
    "STATE", "SOURCE", "NAME", "RUNS", "STARTED", "TOOK", "RESULT", "HOST", "DETAIL",
];

/// The log of one row, read in a worker. `back` counts lines up from the end: 0 follows the tail.
pub struct LogPane {
    pub title: String,
    pub text: Option<Result<String, String>>,
    pub back: usize,
    /// Which open this is, so a slow read for a row since closed is dropped.
    pub gen: u64,
}

impl LogPane {
    /// `PageDown`/`PageUp` move a page, `J`/`K` a line; `back` counts lines up from the tail.
    /// False when the key is not a scroll key.
    pub fn scroll(&mut self, k: KeyCode, page: usize) -> bool {
        match k {
            KeyCode::PageDown | KeyCode::Char('J') => {
                self.back =
                    self.back
                        .saturating_sub(if k == KeyCode::Char('J') { 1 } else { page });
            }
            KeyCode::PageUp | KeyCode::Char('K') => {
                self.back += if k == KeyCode::Char('K') { 1 } else { page };
            }
            _ => return false,
        }
        true
    }
}

#[derive(Default)]
pub struct JobsView {
    /// The query, state chip and sort, applied by `hub_core::table::View` as agent-web does.
    pub table: DataTable,
    pub log: Option<LogPane>,
    /// Every run of this one job (h), none folded.
    pub history: Option<String>,
}

/// The row a selection stands for, so a refresh keeps the same job selected.
pub type RowId = (Source, String, Option<i64>);

pub fn row_id(j: &Job) -> RowId {
    (j.source, j.name.clone(), j.started.or(j.finished))
}

impl JobsView {
    /// The rows the view keeps, in its sort or the collector's order.
    pub fn shown<'a>(&self, jobs: &'a Jobs) -> Vec<&'a Job> {
        self.table.view.apply(&jobs.jobs)
    }

    /// Move the selection to the row with this id after a refresh, or keep the index in range.
    pub fn reselect(&mut self, jobs: &Jobs, id: Option<RowId>) {
        let rows = self.shown(jobs);
        self.table.reselect(&rows, id, |j, id| row_id(j) == *id);
    }

    /// One status line: the view on the left, how many it keeps of the window on the right.
    pub fn status(&self, jobs: &Jobs, p: Palette) -> Vec<Line<'static>> {
        let mut spans = self.table.status(&jobs.jobs, p);
        if let Some(h) = &self.history {
            spans.push(Span::styled(
                format!(" | history of {h} (h back)"),
                p.head(),
            ));
        }
        spans.push(Span::styled(
            format!(
                "    {} of {} (last {})",
                self.shown(jobs).len(),
                jobs.jobs.len(),
                dur_secs(jobs.window_secs as f64)
            ),
            p.dim(),
        ));
        let mut out = vec![Line::from(spans)];
        out.extend(DataTable::legend::<Job>(p, 0));
        if !jobs.errors.is_empty() {
            out.push(Line::styled(
                format!(
                    "unread: {}",
                    hub_core::display::Shown::joined(&jobs.errors, "; ")
                ),
                p.warn(),
            ));
        }
        out
    }

    /// The table: a header line, then one line per shown row. `sel` marks the selected row.
    pub fn table(&self, jobs: &Jobs, p: Palette, w: usize, sel: bool) -> Vec<Line<'static>> {
        let now = jobs.at;
        let rows = self.shown(jobs);
        if rows.is_empty() {
            return vec![Line::styled(
                if jobs.jobs.is_empty() {
                    "no jobs in the window"
                } else {
                    "no job matches (/ query, f state, x clears)"
                },
                p.dim(),
            )];
        }
        let cells: Vec<Vec<Cell>> = rows.iter().map(|j| job_row(j, p, now)).collect();
        let mut out = Table {
            header: HEADER.to_vec(),
            rows: cells,
            keep: vec![0, 2, 4, 5, 6, 1, 3, 7],
            flex: Some(8),
            flexmin: 10,
            right: vec![3, 5],
            cap: vec![(2, 40), (6, 12), (7, 16)],
            mark: self.table.mark::<Job>(),
            ..Default::default()
        }
        .fit(w, p.head());
        if sel {
            self.table.style(&mut out, p);
        }
        out
    }
}

fn job_row(j: &Job, p: Palette, now: i64) -> Vec<Cell> {
    let state = match j.state {
        State::Running => cell("run", p.good()),
        State::Queued => cell("waiting", p.warn()),
        State::Done => "done".into(),
    };
    let took = match j.state {
        State::Queued => j
            .secs
            .map_or("-".into(), |s| format!("wait {}", dur_secs(s as f64))),
        State::Running => j
            .started
            .map(|s| now - s)
            .or(j.secs)
            .map_or("-".into(), |s| dur_secs(s as f64)),
        State::Done => j.secs.map_or("-".into(), |s| dur_secs(s as f64)),
    };
    let result = match j.ok {
        Some(false) => cell(j.result.clone(), p.bad()),
        _ if j.result.is_empty() => "-".into(),
        _ => j.result.clone().into(),
    };
    vec![
        state,
        j.source.name().into(),
        j.name.clone().into(),
        j.runs.to_string().into(),
        j.started.map_or("-".into(), |t| clock(t, now)).into(),
        took.into(),
        result,
        if j.host.is_empty() {
            "-".into()
        } else {
            j.host.clone().into()
        },
        if j.detail.is_empty() {
            "-".into()
        } else {
            j.detail.clone().into()
        },
    ]
}

/// A log pane: a rule titled `title`, then the tail of the log that fits `h` lines, `back` lines
/// up from the end. A read still going or failed says so in the one line it has.
pub fn log_lines(l: &mut LogPane, w: usize, h: usize, p: Palette) -> Vec<Line<'static>> {
    let h = h.saturating_sub(1);
    let mut lines = vec![Line::styled(
        format!("--- log: {} {}", l.title, "-".repeat(w)),
        p.dim(),
    )];
    match &l.text {
        None => lines.push(Line::styled("reading...", p.dim())),
        Some(Err(e)) => lines.push(Line::styled(e.clone(), p.warn())),
        Some(Ok(t)) => {
            let all = clean(t);
            l.back = l.back.min(all.len().saturating_sub(h));
            let end = all.len() - l.back;
            let start = end.saturating_sub(h);
            lines.extend(all[start..end].iter().map(|s| Line::raw(s.clone())));
        }
    }
    lines
}

/// Log text as plain lines: escape sequences and other control characters go, tabs become
/// spaces, so a CI log cannot move the cursor or recolour the board.
pub fn clean(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| {
            let mut out = String::with_capacity(l.len());
            let mut it = l.chars().peekable();
            while let Some(c) = it.next() {
                match c {
                    '\x1b' => {
                        if it.peek() == Some(&'[') {
                            it.next();
                            for d in it.by_ref() {
                                if d.is_ascii_alphabetic() {
                                    break;
                                }
                            }
                        }
                    }
                    '\t' => out.push_str("    "),
                    c if c.is_control() => {}
                    c => out.push(c),
                }
            }
            out
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fit::plain;
    use hub_core::table::Dir;

    fn job(src: Source, name: &str, state: State, ok: Option<bool>) -> Job {
        let mut j = Job::new(src, name, state);
        j.ok = ok;
        j.started = Some(1000);
        j.secs = Some(90);
        j.result = match ok {
            Some(true) => "success".into(),
            Some(false) => "failure".into(),
            None => String::new(),
        };
        j.detail = "feat/x".into();
        j
    }

    fn fixture() -> Jobs {
        let mut dream = job(Source::Agentctl, "dream", State::Done, Some(true));
        dream.runs = 3;
        Jobs {
            at: 1300,
            window_secs: 86400,
            jobs: vec![
                job(Source::Unity, "playground / gate", State::Running, None),
                job(Source::Unity, "platform / e2e", State::Queued, None),
                dream,
                job(Source::Unity, "editmode", State::Done, Some(false)),
            ],
            errors: vec![hub_core::display::Shown::note("k8s: prometheus down")],
            ci: None,
        }
    }

    fn lines(v: &JobsView, j: &Jobs) -> Vec<String> {
        v.table(j, Palette { no_color: true }, 120, false)
            .iter()
            .map(plain)
            .collect()
    }

    #[test]
    fn a_row_shows_state_source_name_runs_duration_and_result() {
        let j = fixture();
        let out = lines(&JobsView::default(), &j);
        assert!(out[0].starts_with("STATE"));
        let sq = |s: &String| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let rows: Vec<String> = out.iter().map(sq).collect();
        // Running counts from its start to the collection time, not the collector's secs.
        assert!(
            rows.iter()
                .any(|r| r.starts_with("run unity playground / gate") && r.contains(" 5m ")),
            "{rows:?}"
        );
        assert!(rows
            .iter()
            .any(|r| r.contains("waiting unity platform / e2e") && r.contains("wait 1m")));
        assert!(rows
            .iter()
            .any(|r| r.contains("agentctl dream 3 ") && r.contains("1m success")));
    }

    #[test]
    fn the_shared_view_narrows_and_sorts_the_rows() {
        let j = fixture();
        let mut v = JobsView::default();
        v.table.view.state = "running".into();
        assert_eq!(v.shown(&j).len(), 1);
        v.table.view.state = "failed".into();
        assert_eq!(v.shown(&j)[0].name, "editmode");
        v.table.view.state.clear();
        v.table.view.q = "source:agentctl".into();
        assert_eq!(v.shown(&j).len(), 1);
        v.table.view.q = "E2E".into();
        assert_eq!(v.shown(&j)[0].name, "platform / e2e");
        v.table.view.q = "nothing-like-it".into();
        assert!(lines(&v, &j)[0].contains("no job matches"));
        v.table.view.q.clear();
        v.table.view.sort = "name".into();
        v.table.view.dir = Dir::Asc;
        let out = lines(&v, &j);
        assert!(
            out[0].contains("NAME ^"),
            "the sorted header carries its mark: {}",
            out[0]
        );
        assert!(out[1].contains("dream"), "{out:?}");
    }

    #[test]
    fn a_failed_run_is_red_and_the_selection_is_reversed() {
        let j = fixture();
        let p = Palette::default();
        let mut v = JobsView::default();
        v.table.sel = 1;
        let out = v.table(&j, p, 120, true);
        assert_eq!(out[2].style, p.sel());
        let fail = out
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.content == "failure")
            .unwrap();
        assert_eq!(fail.style, p.bad());
    }

    #[test]
    fn a_refresh_keeps_the_same_job_selected() {
        let mut j = fixture();
        let mut v = JobsView::default();
        v.table.sel = 2;
        let id = Some(row_id(v.shown(&j)[v.table.sel]));
        j.jobs
            .insert(0, job(Source::Timer, "new-task", State::Running, None));
        v.reselect(&j, id);
        assert_eq!(v.shown(&j)[v.table.sel].name, "dream");
    }

    #[test]
    fn source_errors_are_said_not_hidden() {
        let j = fixture();
        let st: Vec<String> = JobsView::default()
            .status(&j, Palette::default())
            .iter()
            .map(plain)
            .collect();
        assert!(
            st[0].starts_with("all 4  running 1  waiting 1  done 2  failed 1"),
            "{st:?}"
        );
        assert!(st[0].ends_with("4 of 4 (last 1d0h)"), "{st:?}");
        assert!(
            st[1].starts_with("waiting: the job has not started"),
            "{st:?}"
        );
        assert_eq!(st[2], "unread: k8s: prometheus down");
    }

    #[test]
    fn the_header_is_hub_cores_columns() {
        use hub_core::table::Row;
        let lower: Vec<String> = HEADER.iter().map(|h| h.to_lowercase()).collect();
        assert_eq!(lower, Job::COLUMNS);
    }

    #[test]
    fn log_text_loses_escapes_and_control_characters() {
        assert_eq!(clean("\x1b[31mred\x1b[0m\tx\r"), vec!["red    x"]);
    }
}
