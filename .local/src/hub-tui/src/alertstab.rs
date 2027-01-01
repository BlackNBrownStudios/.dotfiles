//! The Alerts page: `hub_core::alerts::page`, the description agent-web's Alerts tab draws too,
//! drawn by `pagedraw`. The inner tabs' strip (`hub_core::layout`: Firing, Fixes, Watches,
//! History, each with its count) and the tab's own head line, then the inner tab shown: Health
//! and what is firing on the shared data table (`datatable`: `/` query, `f` state, `s`/`S` sort,
//! `x` clear) with the selected row opened under it, the fixes, every watch, or the alert pages
//! of the week. A source that could not be read is an error line, never an empty (green) section.

use hub_core::alerts::page::{self, Opts};
use hub_core::alerts::{Alert, Alerts};
use hub_core::home::Level;
use hub_core::layout;
use ratatui::text::{Line, Span};

use crate::datatable::{DataTable, ROW};
use crate::fit::clip_line;
use crate::fmt::{clock, Palette};
use crate::{innertabs, pagedraw};

#[derive(Default)]
pub struct AlertsView {
    /// The query, state chip and sort over the firing rows, applied by `hub_core::table::View`.
    pub table: DataTable,
    /// Whether the selected row is opened under the table.
    pub open: bool,
    /// The inner tab shown (a `layout::Inner` id of Alerts); "" is the first, Firing.
    pub inner: &'static str,
    /// Every inner tab one after another: a printed `hub --tab alerts` that names none.
    pub all: bool,
    /// The selection moved since the last draw, so the draw keeps it in view.
    pub follow: bool,
}

/// The row a selection stands for (`page::key`), so a re-read keeps the same alert selected.
pub type RowId = String;

pub fn row_id(a: &Alert) -> RowId {
    page::key(a)
}

fn status(l: Level) -> Option<f64> {
    match l {
        Level::Ok => Some(0.0),
        Level::Warn => Some(1.0),
        Level::Red => Some(2.0),
        Level::Nodata => None,
    }
}

impl AlertsView {
    /// The firing rows the view keeps, in its sort or the reader's order.
    pub fn shown<'a>(&self, a: &'a Alerts) -> Vec<&'a Alert> {
        self.table.view.apply(&a.firing)
    }

    pub fn selected<'a>(&self, a: &'a Alerts) -> Option<&'a Alert> {
        self.shown(a).get(self.table.sel).copied()
    }

    /// Move the selection to the row with this id after a re-read, or keep the index in range.
    pub fn reselect(&mut self, a: &Alerts, id: Option<RowId>) {
        let rows = self.shown(a);
        self.table.reselect(&rows, id, |r, id| row_id(r) == *id);
    }

    /// The inner tab shown.
    pub fn on(&self) -> &'static str {
        layout::inner_tab(innertabs::of("alerts"), Some(self.inner)).map_or("", |i| i.id)
    }

    /// The page as lines, and where each section starts: the strip and head line, then the inner
    /// tab's sections (every inner tab's with `all`) in `hub_core::layout`'s Alerts order, with
    /// `ROW` for the selected firing row.
    pub fn page(
        &self,
        a: &Alerts,
        p: Palette,
        now: i64,
        w: usize,
    ) -> (Vec<Line<'static>>, Vec<(&'static str, usize)>) {
        let strip = |i: &layout::Inner| a.strip.get(i.id).copied().unwrap_or(0);
        let t = innertabs::of("alerts");
        let mut l = vec![innertabs::strip_of(t.inner, self.on(), strip, p, w)];
        l.extend(head(a, p, now, w));
        let inner = layout::inner_tab(t, Some(self.on())).map_or(&[][..], |i| i.sections);
        let ids: Vec<&'static str> = t
            .sections
            .iter()
            .copied()
            .filter(|s| self.all || inner.contains(s))
            .collect();
        let o = Opts {
            firing: self.table.view.clone(),
            sel: self.open.then(|| self.selected(a).map(row_id)).flatten(),
            now,
            ..Default::default()
        };
        let secs = page::page_of(a, &o, &ids);
        let draw = pagedraw::Draw {
            p,
            w,
            open: &|_| true,
            typing: self.table.typing.as_deref(),
            fold: usize::MAX,
            cursor: Some(("al", self.table.sel)),
            keyed: None,
            at: Default::default(),
        };
        let mut at = vec![];
        for sec in &secs {
            at.push((sec.id, l.len()));
            draw.section(sec, &mut l);
        }
        if let Some(r) = draw.at.get() {
            at.push((ROW, r));
        }
        (l, at)
    }
}

/// The head line (the level word, the read time, open fixes and watches), each source that could
/// not be read, then a blank line.
fn head(a: &Alerts, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let c = &a.counts;
    let mut l = vec![clip_line(
        Line::from(vec![
            Span::styled("ALERTS  ", p.head()),
            Span::styled(
                format!(" {} ", hub_core::alerts::head_word(a.level)),
                p.status(status(a.level)).0,
            ),
            Span::styled(
                format!(
                    "  read {}   {} open fixes, {} watches",
                    clock(a.at, now),
                    c.fixes_open,
                    c.watches
                ),
                p.dim(),
            ),
        ]),
        w,
    )];
    for e in &a.errors {
        l.push(clip_line(Line::styled(format!("  {e}"), p.bad()), w));
    }
    l.push(Line::raw(""));
    l
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use hub_core::display::Shown;
    use hub_core::fleet::runner::Watch;
    use hub_core::reds::Reds;

    const NOW: i64 = 1_762_200_000;

    fn watch(name: &str, state: &str) -> Watch {
        Watch {
            watch: name.into(),
            state: state.into(),
            severity: "high".into(),
            since: Some(NOW - 3 * 3600),
            place: Shown::sub("GitHub, unity"),
            what: Shown::note("the nightly on main"),
            action: Shown::next("read the run"),
            probe_output: if state == "TRIP" {
                "PlayMode 2 failed".into()
            } else {
                String::new()
            },
            ..Default::default()
        }
    }

    fn reds(rows: &[&str]) -> Reds {
        hub_core::reds::split(
            rows.iter()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect(),
        )
    }

    /// The board fixture (one `cc:red_now` watch, an offline runner, a stuck run) joined with
    /// a tripped watch whose fix is open, an error watch and an ok one.
    pub(crate) fn sample() -> Alerts {
        let fix = reds(&[
            r#"{"slug":"ar-9","red":"watch playground-nightly","queued":"2025-11-03T10:00:00Z","outcome":"fixing","pr":"Kblack0610-lab/.dotfiles#1170","pr_url":"https://github.com/Kblack0610-lab/.dotfiles/pull/1170"}"#,
        ]);
        hub_core::alerts::join(
            &crate::board::tests::fixture(),
            Ok(vec![
                watch("playground-nightly", "TRIP"),
                watch("dream", "ERROR"),
                watch("disk", "OK"),
            ]),
            Ok(fix),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        )
    }

    use crate::fit::plain_text as text;

    /// A view drawing every inner tab, as a printed `hub --tab alerts` does.
    fn every() -> AlertsView {
        AlertsView {
            all: true,
            ..Default::default()
        }
    }

    fn page(v: &AlertsView, a: &Alerts, w: usize) -> (String, Vec<(&'static str, usize)>) {
        let (l, at) = v.page(a, Palette { no_color: true }, NOW, w);
        (text(&l), at)
    }

    #[test]
    fn nothing_firing_reads_none_firing() {
        let mut a = sample();
        a.level = Level::Ok;
        let (s, _) = page(&every(), &a, 160);
        assert!(
            s.lines()
                .nth(1)
                .unwrap()
                .starts_with("ALERTS   NONE FIRING"),
            "{s}"
        );
        assert!(!s.contains("ALL CLEAR"), "{s}");
    }

    #[test]
    fn the_sections_come_in_the_layouts_order_each_at_its_heading() {
        let a = sample();
        let (s, at) = page(&every(), &a, 160);
        let lines: Vec<&str> = s.lines().collect();
        let want = hub_core::layout::resolve("alerts").unwrap().sections;
        let names: Vec<&str> = at.iter().map(|x| x.0).filter(|n| *n != ROW).collect();
        assert_eq!(names, want);
        for (name, i) in at.iter().filter(|x| x.0 != ROW) {
            assert!(
                lines[*i].starts_with(&name.to_uppercase()),
                "{name} at {i}: {s}"
            );
        }
        assert!(lines[1].starts_with("ALERTS   FIRING"), "{s}");
        // Each heading once, so a section is never drawn twice.
        for name in want {
            let head = name.to_uppercase();
            let n = lines.iter().filter(|l| l.starts_with(&head)).count();
            assert_eq!(n, 1, "{head}: {s}");
        }
    }

    #[test]
    fn the_strip_leads_with_each_inner_tabs_count_and_shows_health_then_the_one_open() {
        let a = sample();
        let mut v = AlertsView::default();
        let (s, at) = page(&v, &a, 160);
        let first = s.lines().next().unwrap();
        let n = |id: &str| a.strip[id];
        assert!(
            first.starts_with(&format!(
                "[Firing {}] Fixes {}  Watches {}  History",
                n("firing"),
                n("fixes"),
                n("watches")
            )),
            "{first}"
        );
        let names: Vec<&str> = at.iter().map(|x| x.0).filter(|n| *n != ROW).collect();
        assert_eq!(names, ["health", "firing"]);
        v.inner = "history";
        let (s, at) = page(&v, &a, 160);
        let names: Vec<&str> = at.iter().map(|x| x.0).collect();
        assert_eq!(
            names,
            ["history"],
            "no Health and no selected row off Firing"
        );
        assert!(s.lines().next().unwrap().contains("[History]"), "{s}");
        assert!(!s.contains("source"), "{s}");
    }

    #[test]
    fn the_selected_row_is_marked_and_the_app_is_told_where_it_is() {
        let a = sample();
        let mut v = AlertsView::default();
        let (s, secs) = page(&v, &a, 160);
        let row = s.lines().position(|l| l.contains("playground-nightly"));
        assert_eq!(secs.iter().find(|x| x.0 == ROW).map(|x| x.1), row, "{s}");
        // Every row is drawn, since j/k reaches each, and the anchor follows the selection.
        v.table.sel = v.shown(&a).len() - 1;
        let (s, secs) = page(&v, &a, 160);
        let last = v.selected(&a).unwrap().what.full().to_string();
        let row = s.lines().position(|l| l.contains(&last));
        assert_eq!(secs.iter().find(|x| x.0 == ROW).map(|x| x.1), row, "{s}");
    }

    #[test]
    fn enter_opens_what_the_watch_says_under_the_table_and_a_bare_red_says_there_is_no_more() {
        let a = sample();
        let mut v = AlertsView {
            open: true,
            ..Default::default()
        };
        let (s, _) = page(&v, &a, 120);
        assert!(s.contains("What it checks: the nightly on main"), "{s}");
        assert!(s.contains("pull/1170"), "{s}");
        assert!(s.contains("PlayMode 2 failed"), "{s}");
        assert!(
            s.contains("o its fix PR, i its queue item"),
            "the keys that reach the web's links: {s}"
        );
        assert!(s.lines().all(|l| l.chars().count() <= 120), "{s}");
        let red = v
            .shown(&a)
            .iter()
            .position(|r| r.source == "red_now")
            .unwrap();
        v.table.sel = red;
        let (s, _) = page(&v, &a, 120);
        assert!(
            s.contains("No watch file says more: red_now reports only that it is red."),
            "{s}"
        );
        // Shut, no detail line is drawn.
        v.open = false;
        assert!(!page(&v, &a, 120).0.contains("No watch file says more"));
    }

    #[test]
    fn a_reselect_follows_the_row_after_a_reread() {
        let a = sample();
        let mut v = AlertsView::default();
        let dream = a.firing.iter().find(|r| r.what == "dream").map(row_id);
        v.reselect(&a, dream);
        assert_eq!(v.selected(&a).map(|r| r.what.text()), Some("dream"));
        v.table.sel = 99;
        v.reselect(&a, Some("sentinel|gone|".into()));
        assert_eq!(v.table.sel, v.shown(&a).len() - 1);
    }

    #[test]
    fn a_source_that_failed_is_an_error_line_never_an_empty_green() {
        let a = hub_core::alerts::join(
            &crate::board::tests::fixture(),
            Err("no such dir".into()),
            Err("fleet-bench reds: exit 1".into()),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        let (s, _) = page(&every(), &a, 160);
        assert!(s.contains("  watches: no such dir"), "{s}");
        assert!(
            s.contains("FIXES  read failed\nFixes Read failed fleet-bench reds: exit 1"),
            "{s}"
        );
        assert!(!s.contains("No red was queued"), "{s}");
        // Negative control: read, the same section is the list.
        let (s, _) = page(&every(), &sample(), 160);
        assert!(!s.contains("read failed"), "{s}");
    }

    #[test]
    fn a_narrow_page_fits() {
        let a = sample();
        let v = AlertsView {
            open: true,
            all: true,
            ..Default::default()
        };
        let (s, _) = page(&v, &a, 60);
        for l in s.lines() {
            assert!(l.chars().count() <= 60, "{l:?}");
        }
    }

    /// One name wider than the screen is clipped and hides no other: names of 44 columns still
    /// show whole.
    #[test]
    fn a_long_name_never_hides_the_names() {
        let long = "a-watch-with-a-long-name-".repeat(8);
        let whole = "a-watch-whose-name-takes-forty-four-columns-";
        assert_eq!(whole.len(), 44);
        let fix = |red: &str| {
            format!(
                r#"{{"slug":"ar-9","red":"{red}","queued":"2025-11-03T10:00:00Z","outcome":"fixing"}}"#
            )
        };
        let a = hub_core::alerts::join(
            &crate::board::tests::fixture(),
            Ok(vec![watch(whole, "TRIP"), watch(&long, "TRIP")]),
            Ok(reds(&[&fix(whole), &fix(&format!("watch {long}"))])),
            Ok(String::new()),
            Ok(vec![]),
            NOW,
        );
        for (inner, w) in [
            ("firing", 80),
            ("firing", 120),
            ("fixes", 80),
            ("fixes", 120),
        ] {
            let v = AlertsView {
                inner,
                ..Default::default()
            };
            let (s, at) = page(&v, &a, w);
            let from = at.iter().find(|x| x.0 == inner).unwrap().1;
            let s: String = s.lines().skip(from).map(|l| format!("{l}\n")).collect();
            for n in [whole, "a-watch-with-a-long"] {
                assert!(s.contains(n), "{inner} at {w} hides {n}: {s}");
            }
        }
    }
}
