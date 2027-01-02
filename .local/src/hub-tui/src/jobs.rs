//! The Jobs page: every job `hub_core::jobs::collect` finds (agentctl, timers, Unity gates,
//! local test runs, k8s; CI runs are one count line, their rows are Infra's Runs), as
//! `hub_core::jobs::page` describes them (the page agent-web draws too), on the shared data table
//! (`datatable`: `/` query, `f` state, `s`/`S` sort, `x` clear), with a log pane under the list.

use hub_core::jobs::{page, Job, Jobs};
use ratatui::crossterm::event::KeyCode;
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fmt::Palette;
use crate::pagedraw::{Draw, Drawn};

/// The log of one row, read in a worker. `back` counts lines up from the end: 0 follows the tail.
pub struct LogPane {
    pub title: String,
    pub text: Option<Result<String, String>>,
    pub back: usize,
    /// Which open this is, so a slow read for a row since closed is dropped.
    pub generation: u64,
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

impl JobsView {
    /// The rows the view keeps, in its sort or the collector's order.
    pub fn shown<'a>(&self, jobs: &'a Jobs) -> Vec<&'a Job> {
        self.table.view.apply(&jobs.jobs)
    }

    /// Move the selection to the row with this key (`page::key`) after a refresh, or keep the
    /// index in range.
    pub fn reselect(&mut self, jobs: &Jobs, id: Option<String>) {
        let rows = self.shown(jobs);
        self.table.reselect(&rows, id, |j, id| page::key(j) == *id);
    }

    /// The page in `w` columns: the head, what leads the list and the view's chips over it, and
    /// the list; `sel` marks the selected row.
    pub fn drawn(&self, jobs: &Jobs, p: Palette, w: usize, sel: bool) -> Drawn {
        let (rows, summary) = self.table.view.summary(&jobs.jobs);
        let shown = rows.len();
        let d = Draw::plain(p, w);
        let mut out = Drawn {
            top: vec![],
            list: vec![],
        };
        for sec in page::jobs_page(jobs, self.history.as_deref(), &rows, summary) {
            if let Some(t) = d.around(&sec, &mut out.top) {
                out.list = d.own_grid(t);
            }
        }
        out.top.push(Line::from(self.table.status(&jobs.jobs, p)));
        out.top.extend(DataTable::legend::<Job>(p, 0));
        // A view that hides every row says which keys bring them back.
        if let (0, false, Some(l)) = (shown, jobs.jobs.is_empty(), out.list.first_mut()) {
            l.spans
                .push(Span::styled("  (/ query, f state, x clears)", p.dim()));
        }
        if sel && shown > 0 {
            self.table.style(&mut out.list, p);
        }
        out
    }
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
    use hub_core::jobs::{Source, State};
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
        j.detail = hub_core::display::Shown::note("feat/x");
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
        v.drawn(j, Palette { no_color: true }, 120, false)
            .list
            .iter()
            .map(plain)
            .collect()
    }

    #[test]
    fn the_list_is_hub_cores_description() {
        let j = fixture();
        let rows: Vec<String> = lines(&JobsView::default(), &j)
            .iter()
            .map(|s| agent_core::lines::one_line(s))
            .collect();
        assert!(rows[0].starts_with("state source name"), "{rows:?}");
        assert!(
            rows.iter()
                .any(|r| r.starts_with("running unity playground / gate") && r.contains(" 5m ")),
            "{rows:?}"
        );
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
        assert_eq!(v.shown(&j)[0].job, "editmode");
        v.table.view.state.clear();
        v.table.view.q = "source:agentctl".into();
        assert_eq!(v.shown(&j).len(), 1);
        v.table.view.q = "nothing-like-it".into();
        let out = lines(&v, &j);
        assert!(out[0].contains("No job matches."), "{out:?}");
        assert!(out[0].contains("x clears"), "{out:?}");
        v.table.view.q.clear();
        v.table.view.sort = "name".into();
        v.table.view.dir = Dir::Asc;
        let out = lines(&v, &j);
        assert!(
            out[0].contains("name ^"),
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
        let out = v.drawn(&j, p, 120, true).list;
        assert_eq!(out[2].style, p.sel());
        let fail = out
            .iter()
            .flat_map(|l| &l.spans)
            .find(|s| s.content.trim() == "failure")
            .unwrap();
        assert_eq!(fail.style, p.bad());
    }

    #[test]
    fn a_refresh_keeps_the_same_job_selected() {
        let mut j = fixture();
        let mut v = JobsView::default();
        v.table.sel = 2;
        let id = Some(page::key(v.shown(&j)[v.table.sel]));
        j.jobs
            .insert(0, job(Source::Timer, "new-task", State::Running, None));
        v.reselect(&j, id);
        assert_eq!(v.shown(&j)[v.table.sel].job, "dream");
    }

    #[test]
    fn the_head_counts_and_source_errors_are_said_not_hidden() {
        let j = fixture();
        let v = JobsView {
            history: Some("dream".into()),
            ..JobsView::default()
        };
        let top: Vec<String> = v
            .drawn(&j, Palette::default(), 120, false)
            .top
            .iter()
            .map(plain)
            .collect();
        assert!(top[0].starts_with("JOBS (4)"), "{top:?}");
        assert!(
            top.iter().any(|l| l == "Every run of dream All jobs"),
            "{top:?}"
        );
        assert!(
            top.iter()
                .any(|l| l == "Read not read k8s: prometheus down"),
            "{top:?}"
        );
        assert!(
            top.iter()
                .any(|l| l.starts_with("Read ") && l.ends_with("over the last 1d0h.")),
            "{top:?}"
        );
        assert!(
            top.iter()
                .any(|l| l.starts_with("all 4  running 1  waiting 1  done 2  failed 1")),
            "{top:?}"
        );
        assert!(
            top.iter()
                .any(|l| l.starts_with("waiting: the job has not started")),
            "{top:?}"
        );
    }

    #[test]
    fn log_text_loses_escapes_and_control_characters() {
        assert_eq!(clean("\x1b[31mred\x1b[0m\tx\r"), vec!["red    x"]);
    }
}
