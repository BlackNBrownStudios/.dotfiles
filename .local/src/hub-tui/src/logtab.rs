//! Log's Work table (`hub_core::worklog::page`) and the machinery's actions
//! (`hub_core::actions::page`), the sections agent-web's Log draws too. Each list stops at its cap
//! and says how many it left out.

use chrono::{Local, TimeZone};
use hub_core::actions::{page, Gathered};
use hub_core::boards::Watch;
use hub_core::layout::FOLD_ROWS;
use hub_core::tasks::Row;
use hub_core::vocab::Vocab;
use hub_core::worklog::{self, Window};
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::clip_line;
use crate::fmt::{older, Palette};
use crate::pagedraw::Draw;

/// What `d` steps Work's window through, the values `worklog::Window::parse` takes.
pub const WORK_WINDOWS: [&str; 4] = ["", "today", "30d", "all"];

/// The Work table on the shared table: what `window` keeps, attention first until a sort is asked
/// for (`worklog::page`, as the web draws it), stopping at `cap`.
pub fn work(
    g: &worklog::Gathered,
    window: &Window,
    t: &DataTable,
    cap: usize,
    today: &str,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let inside = worklog::within(&g.rows, window);
    let (rows, summary) = t.view.summary(&inside);
    let rows: Vec<&Row> = rows.into_iter().copied().collect();
    let sec = worklog::page::section(&g.errors, &rows[..rows.len().min(cap)], summary, today);
    let d = Draw::plain(p, w);
    let mut out = vec![];
    let own = d.around(&sec, &mut out);
    let mut grid = own.map_or(vec![], |o| d.own_grid(o));
    // An empty table says which keys bring rows back: `d` for the window, the view's for the rest.
    let keys = if inside.is_empty() {
        "  (d steps it)"
    } else {
        "  (/ query, x clears)"
    };
    if let (true, Some(l)) = (rows.is_empty(), grid.first_mut()) {
        l.spans.push(Span::styled(keys, p.dim()));
    }
    out.extend(grid);
    out.extend(older(rows.len(), cap, p));
    if let Some(reach) = &g.reach {
        let l = Line::styled(format!("  {}", reach.full()), p.dim());
        out.push(clip_line(l, w));
    }
    out
}

/// How far back the Actions section reads, as agent-web's default window.
pub const ACTIONS_HOURS: i64 = 24;

fn local(now: i64) -> chrono::DateTime<Local> {
    Local.timestamp_opt(now, 0).single().unwrap_or_default()
}

/// How many lines Changes lists, for its heading.
pub fn changes_count(watch: &Watch, noisy: bool, now: i64) -> usize {
    hub_core::changes::kept(&watch.transitions, noisy, local(now).naive_local()).len()
}

/// Log's Changes section: `hub_core::changes` keeps the last day and describes it, toned by the
/// state document's vocab.
pub fn changes(watch: &Watch, noisy: bool, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let at = local(now);
    let kept = hub_core::changes::kept(&watch.transitions, noisy, at.naive_local());
    let today = at.format("%Y-%m-%d").to_string();
    let sec = hub_core::changes::feed(&kept, noisy, &today, &Vocab::from_state(&watch.state));
    let d = Draw::plain(p, w);
    let mut out = vec![];
    let own = d.around(&sec, &mut out);
    out.extend(own.map_or(vec![], |o| d.own_grid(o)));
    out
}

/// The actions on the shared table, newest first until a sort is asked for: what could not be
/// read, the view's chips, then the rows it keeps (`actions::page`, as the web draws it), stopping
/// at `FOLD_ROWS`.
pub fn actions(g: &Gathered, t: &DataTable, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let (rows, summary) = t.view.summary(&g.actions);
    let sec = page::page(
        g,
        &rows[..rows.len().min(FOLD_ROWS)],
        summary,
        ACTIONS_HOURS,
        now,
    );
    let d = Draw::plain(p, w);
    let mut out = vec![];
    let own = d.around(&sec, &mut out);
    if !g.actions.is_empty() {
        out.push(clip_line(Line::from(t.status(&g.actions, p)), w));
    }
    let mut grid = own.map_or(vec![], |o| d.own_grid(o));
    // A view that hides every row says which keys bring them back.
    if let (true, false, Some(l)) = (rows.is_empty(), g.actions.is_empty(), grid.first_mut()) {
        l.spans
            .push(Span::styled("  (/ query, f state, x clears)", p.dim()));
    }
    out.extend(grid);
    out.extend(older(rows.len(), FOLD_ROWS, p));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::board_feed;
    use hub_core::actions::Action;

    use crate::fit::plain_text as text;

    #[test]
    fn changes_keep_session_and_what_at_80_columns_and_s_shows_the_sync_lines() {
        let p = Palette { no_color: true };
        let transitions: Vec<hub_core::boards::Transition> = [
            "2026-11-03 11:50  hub/dotfiles:1  new: NEEDS (1 pending ask(s))",
            "2026-11-03 12:00  hub/dotfiles:1  sync 0 -> 1",
            "2026-11-03 12:06  lab/unity-core-playground-agent-10-with-a-long-name:1  stage NEEDS -> WORKING (busy, a long reason that runs past the pane)",
        ]
        .iter()
        .filter_map(|l| hub_core::boards::parse_transition(l))
        .collect();
        let now = chrono::NaiveDateTime::parse_from_str("2026-11-03 12:30", "%Y-%m-%d %H:%M")
            .unwrap()
            .and_local_timezone(Local)
            .unwrap()
            .timestamp();
        let watch = Watch {
            state: serde_json::Value::Null,
            transitions,
            lanes: Default::default(),
        };
        let quiet = text(&changes(&watch, false, p, now, 80));
        assert!(
            quiet.contains("session") && quiet.contains("what"),
            "{quiet}"
        );
        assert!(
            quiet.contains("NEEDS -> WORKING") && !quiet.contains("sync 0 -> 1"),
            "{quiet}"
        );
        let a = quiet.find("NEEDS -> WORKING").unwrap();
        assert!(a < quiet.find("new NEEDS").unwrap(), "{quiet}");
        assert!(text(&changes(&watch, true, p, now, 80)).contains("sync 0 -> 1"));
    }

    fn act(at: i64, verb: &str) -> Action {
        Action::new(at, "shepherd", verb, "agent-3\tstalled", "shepherd")
    }

    fn work_row_of(status: &str, when: &str, what: &str) -> Row {
        Row {
            wire: board_feed::Row {
                state: "done".into(),
                project: Some("notes".into()),
                r#type: Some("fix".into()),
                ..Default::default()
            },
            stage: "done".into(),
            status: Some(status.into()),
            finished: Some(when.into()),
            title: hub_core::display::Shown::name(what),
            pr_ref: Some("notes#7".into()),
            cost: Some(1.5),
            ..Row::default()
        }
    }

    fn work_text(g: &worklog::Gathered, window: &str, cap: usize, w: usize) -> String {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
        let t = DataTable::default();
        let p = Palette { no_color: true };
        text(&work(
            g,
            &Window::parse(window, today),
            &t,
            cap,
            "2026-11-09",
            p,
            w,
        ))
    }

    #[test]
    fn work_narrows_to_the_window_reads_todays_clock_and_stops_at_its_cap() {
        let g = worklog::Gathered {
            rows: vec![
                work_row_of("ok", "2026-11-08T09:30", "shipped"),
                work_row_of("failed", "2026-11-09T08:05", "broke"),
                work_row_of("ok", "2026-01-02T09:30", "ancient"),
            ],
            ..Default::default()
        };
        let week = work_text(&g, "", 10, 120);
        assert!(
            week.contains("08:05") && week.contains("11-08 09:30"),
            "{week}"
        );
        assert!(!week.contains("ancient"), "{week}");
        assert!(work_text(&g, "all", 10, 120).contains("ancient"));
        assert!(!work_text(&g, "2026-11-08", 10, 120).contains("ancient"));
        assert!(
            week.find("broke").unwrap() < week.find("shipped").unwrap(),
            "attention first"
        );
        assert!(work_text(&g, "", 1, 120).contains("+1 older"));
        let g = worklog::Gathered {
            reach: Some(hub_core::display::Shown::note("merged PRs from 2026-10-01")),
            ..g
        };
        assert!(work_text(&g, "", 1, 120).ends_with("  merged PRs from 2026-10-01"));
        let none = work_text(&worklog::Gathered::default(), "", 10, 120);
        assert!(
            none.contains("Nothing in this window.  (d steps it)"),
            "{none}"
        );
    }

    #[test]
    fn a_narrow_work_table_drops_plan_first_and_keeps_pr_and_cost() {
        let mut r = work_row_of("ok", "2026-11-09T08:05", "shipped");
        r.plan = Some("clean-titles P1".into());
        let g = worklog::Gathered {
            rows: vec![r],
            ..Default::default()
        };
        let head = |w| {
            let t = work_text(&g, "", 10, w);
            t.lines()
                .find(|l| l.contains("state"))
                .unwrap_or_default()
                .to_string()
        };
        let wide = head(160);
        assert!(
            ["plan", "kind", "pr", "cost"]
                .iter()
                .all(|h| wide.contains(h)),
            "{wide}"
        );
        let narrow = head(60);
        assert!(
            narrow.contains("pr") && narrow.contains("cost") && !narrow.contains("plan"),
            "{narrow}"
        );
    }

    #[test]
    fn actions_stop_at_the_fold_cap_and_count_the_rest() {
        let p = Palette { no_color: true };
        let g = Gathered {
            actions: (0..FOLD_ROWS as i64 + 3)
                .map(|i| act(1000 - i, "nudge"))
                .collect(),
            errors: vec![hub_core::display::Shown::note("dispatch.log: denied")],
            ..Gathered::default()
        };
        let t = text(&actions(&g, &DataTable::default(), p, 1000, 120));
        assert!(t.contains("Read not read dispatch.log: denied"), "{t}");
        assert!(
            t.contains(" when  actor") && t.contains("agent-3 stalled"),
            "{t}"
        );
        assert_eq!(t.matches("nudge").count(), FOLD_ROWS);
        assert!(t.ends_with("+3 older"), "{t}");
        let none = text(&actions(
            &Gathered::default(),
            &DataTable::default(),
            p,
            1000,
            120,
        ));
        assert!(none.contains("Nothing recorded in the last 24h."), "{none}");
    }
}
