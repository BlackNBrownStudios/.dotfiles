//! The Schedules page: `hub_core::schedules::page`, the description agent-web draws too, on the
//! shared data table (`datatable`: `/` query, `f` state, `s`/`S` sort, `x` clear), with the
//! selected row's detail (its purpose, insides, what reads its result and its runs) in a pane
//! under the list.

use hub_core::schedules::{page, Schedule, Schedules};
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fmt::Palette;
use crate::pagedraw::Draw;

#[derive(Default)]
pub struct SchedulesView {
    /// The query, state chip and sort, applied by `hub_core::table::View` as agent-web does.
    pub table: DataTable,
    /// Whether the pane is open, and how far it is scrolled.
    pub open: bool,
    pub down: usize,
}

/// The row a selection stands for, so a refresh keeps the same schedule selected.
pub type RowId = (String, String);

pub fn row_id(r: &Schedule) -> RowId {
    (r.kind.clone(), r.id.clone())
}

/// The page drawn for the terminal: the lines over the list (the reader's summary, what it could
/// not read, the view's chips and count), the list (its header, then a line per row), and the
/// open row's detail for the pane.
pub struct Drawn {
    pub top: Vec<Line<'static>>,
    pub list: Vec<Line<'static>>,
    pub detail: Vec<Line<'static>>,
}

impl SchedulesView {
    /// The rows the view keeps, in its sort or the reader's order.
    pub fn shown<'a>(&self, s: &'a Schedules) -> Vec<&'a Schedule> {
        self.table.view.apply(&s.rows)
    }

    /// Move the selection to the row with this id after a refresh, or keep the index in range.
    pub fn reselect(&mut self, s: &Schedules, id: Option<RowId>) {
        let rows = self.shown(s);
        self.table.reselect(&rows, id, |r, id| row_id(r) == *id);
    }

    /// The page in `w` columns; `sel` marks the selected row.
    pub fn drawn(&self, s: &Schedules, p: Palette, w: usize, sel: bool) -> Drawn {
        let (rows, summary) = self.table.view.summary(&s.rows);
        let open = match rows.get(self.table.sel) {
            Some(r) if self.open => page::key(r),
            _ => String::new(),
        };
        let shown = rows.len();
        let d = Draw {
            p,
            w,
            open: &|_| true,
            typing: None,
            fold: hub_core::layout::FOLD_ROWS,
            cursor: None,
            keyed: None,
            at: Default::default(),
        };
        let mut out = Drawn {
            top: vec![],
            list: vec![],
            detail: vec![],
        };
        for sec in page::page(s, &rows, summary, &open) {
            if sec.id == "detail" {
                d.section(&sec, &mut out.detail);
            } else if let Some(t) = d.around(&sec, &mut out.top) {
                out.list = d.own_grid(t);
            }
        }
        let mut chips = self.table.status(&s.rows, p);
        chips.push(Span::styled(
            format!("    {shown} of {}", s.rows.len()),
            p.dim(),
        ));
        out.top.insert(1.min(out.top.len()), Line::from(chips));
        // A view that hides every row says which keys bring them back.
        if let (0, false, Some(l)) = (shown, s.rows.is_empty(), out.list.first_mut()) {
            l.spans
                .push(Span::styled("  (/ query, f state, x clears)", p.dim()));
        }
        if sel && shown > 0 {
            self.table.style(&mut out.list, p);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hub_core::display::Shown;
    use hub_core::reading::JobState;
    use hub_core::schedules::Run;

    use crate::fit::plain as text;

    fn sample() -> Schedules {
        let blank = Schedule::default();
        let row = |kind: &str, name: &str, streak: i32, purpose: &str| {
            let mut r = blank.clone();
            r.kind = kind.into();
            r.id = name.into();
            r.schedule = "02:00 daily".into();
            r.streak = streak;
            r.state = if streak > 0 {
                JobState::Ok
            } else {
                JobState::Failing
            };
            r.state_level = r.state.level();
            r.ok = Some(streak > 0);
            r.result = if streak > 0 { "success" } else { "failure" }.into();
            r.purpose = Shown::note(purpose);
            r.triage = Shown::note_kept("-");
            r
        };
        Schedules {
            at: 1_794_002_400,
            summary: Shown::sub("2 scheduled, 1 red, 1 no purpose"),
            rows: vec![
                row("ci", "app / Tests", -3, "the one full run"),
                row("timer", "journal", 9, ""),
            ],
            errors: vec![Shown::note("k8s: prometheus down")],
        }
    }

    fn drawn(v: &SchedulesView, s: &Schedules, w: usize) -> Drawn {
        v.drawn(s, Palette::default(), w, false)
    }

    #[test]
    fn the_top_says_the_summary_the_view_and_what_was_not_read() {
        let top = drawn(&SchedulesView::default(), &sample(), 80).top;
        assert_eq!(text(&top[0]), "2 scheduled, 1 red, 1 no purpose");
        assert!(text(&top[1]).ends_with("2 of 2"), "{:?}", text(&top[1]));
        assert_eq!(text(&top[2]), "unread: k8s: prometheus down");
    }

    #[test]
    fn the_list_fits_eighty_columns_and_keeps_the_exception_columns() {
        let mut s = sample();
        s.rows[0].id = "unity-core-playground / Perf round".into();
        s.rows[0].schedule = "02:20, 08:20, 14:20, 20:20 daily".into();
        s.rows[0].triage = Shown::note_kept("no fix ar-485");
        let t = drawn(&SchedulesView::default(), &s, 80).list;
        let head = text(&t[0]);
        for col in ["name", "state", "streak", "triage"] {
            assert!(head.contains(col), "{head}");
        }
        assert!(t.iter().all(|l| text(l).chars().count() <= 80));
        let first = text(&t[1]);
        for want in ["~ / Perf round", "no fix ar-485", "red 3", "failing"] {
            assert!(first.contains(want), "{first}");
        }
    }

    #[test]
    fn next_is_drawn_when_it_fits_with_its_time() {
        let mut s = sample();
        s.at = 1_800_000_000;
        s.rows[0].next = Some(s.at + 600);
        let t = drawn(&SchedulesView::default(), &s, 120).list;
        assert!(text(&t[0]).contains("next"), "{}", text(&t[0]));
        let at = hub_core::view::clock(s.at + 600, s.at);
        assert!(text(&t[1]).contains(&at), "{}", text(&t[1]));
    }

    #[test]
    fn a_sort_on_a_column_with_no_header_still_draws() {
        let mut v = SchedulesView::default();
        v.table.view.sort = "repo".into();
        assert_eq!(drawn(&v, &sample(), 80).list.len(), 3);
    }

    #[test]
    fn a_view_that_keeps_nothing_says_so() {
        let mut v = SchedulesView::default();
        v.table.view.q = "nothing-matches-this".into();
        let list = drawn(&v, &sample(), 80).list;
        assert_eq!(
            text(&list[0]),
            "No schedule matches.  (/ query, f state, x clears)"
        );
    }

    #[test]
    fn a_reselect_follows_the_row_and_keeps_the_index_in_range() {
        let s = sample();
        let mut v = SchedulesView::default();
        v.reselect(&s, Some(("timer".into(), "journal".into())));
        assert_eq!(v.table.sel, 1);
        v.table.sel = 9;
        v.reselect(&s, Some(("ci".into(), "gone".into())));
        assert_eq!(v.table.sel, 1);
    }

    #[test]
    fn the_pane_wraps_its_parts_and_says_a_purpose_is_missing() {
        let mut s = sample();
        s.rows[0].status = "red since 11-01, next 02:00".into();
        s.rows[0].purpose = Shown::note(&"word ".repeat(40));
        s.rows[0].after = vec![Shown::note_kept("Sentinel n (pages urgent)")];
        s.rows[0].runs = vec![Run {
            at: Some(s.at),
            result: "failure".into(),
            ok: Some(false),
            failed: vec!["PlayMode 2".into()],
            url: String::new(),
            took: Some(84),
        }];
        let mut v = SchedulesView {
            open: true,
            ..SchedulesView::default()
        };
        assert!(drawn(&SchedulesView::default(), &s, 60).detail.is_empty());
        let lines: Vec<String> = drawn(&v, &s, 60).detail.iter().map(text).collect();
        assert!(lines[0].starts_with("APP / TESTS"), "{lines:?}");
        assert!(lines[0].contains("red since 11-01"), "{lines:?}");
        let why: Vec<&String> = lines.iter().filter(|l| l.contains("word")).collect();
        assert!(why.len() > 1 && why[0].contains("Why it exists"), "{why:?}");
        assert!(lines.iter().all(|l| l.chars().count() <= 60), "{lines:?}");
        assert!(
            lines
                .iter()
                .any(|l| l.contains("failure in 1m: PlayMode 2")),
            "{lines:?}"
        );

        v.table.sel = 1;
        let none: Vec<String> = drawn(&v, &s, 60).detail.iter().map(text).collect();
        assert!(none[1].contains("no purpose written"), "{none:?}");
    }
}
