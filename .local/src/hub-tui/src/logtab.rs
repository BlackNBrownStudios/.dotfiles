//! Log's Work table (`hub_core::worklog`, what agent-web's Log leads with) and the machinery's
//! actions (`hub_core::actions::page`, the section agent-web's Actions draws too). Each list stops
//! at its cap and says how many it left out.

use hub_core::actions::{page, Gathered};
use hub_core::layout::FOLD_ROWS;
use hub_core::worklog::{self, Window, Work};
use ratatui::text::{Line, Span};

use crate::datatable::DataTable;
use crate::fit::{cell, clip_line, Cell, Table};
use crate::fmt::{older, Palette};
use crate::pagedraw::Draw;

/// What `d` steps Work's window through, the values `worklog::Window::parse` takes.
pub const WORK_WINDOWS: [&str; 4] = ["", "today", "30d", "all"];
/// `Work::COLUMNS` in capitals, in its order: the sort mark is placed by that index.
const WORK_HEADER: [&str; 9] = [
    "STATE", "WHEN", "PROJECT", "WHAT", "PLAN", "KIND", "CI", "PR", "COST",
];

/// A time today reads as its clock; an older one keeps its month and day.
fn work_when(when: &str, today: &str) -> String {
    match (when.get(5..10), when.get(11..)) {
        (Some(_), Some(t)) if when.starts_with(today) => t.to_string(),
        (Some(d), Some(t)) => format!("{d} {t}"),
        _ => when.to_string(),
    }
}

fn work_row(r: &Work, today: &str, p: Palette) -> Vec<Cell> {
    let st = match &*r.state {
        "failed" => p.bad(),
        "done" => p.good(),
        _ => p.dim(),
    };
    let pr = match &r.pr {
        Some(pr) => pr.as_str().into(),
        None if r.unproven => cell("no proof", p.warn()),
        None => "".into(),
    };
    vec![
        cell(&*r.state, st),
        cell(work_when(r.when.as_deref().unwrap_or(""), today), p.dim()),
        r.project.as_str().into(),
        r.what.text().replace(['\t', '\n'], " ").into(),
        cell(r.plan.as_deref().unwrap_or(""), p.dim()),
        cell(r.kind.as_deref().unwrap_or(""), p.dim()),
        cell(r.ci.as_deref().unwrap_or(""), p.dim()),
        pr,
        r.cost.map_or(String::new(), agent_core::fmt::usd).into(),
    ]
}

/// The Work table on the shared table: what `window` keeps, attention first until a sort is asked
/// for, stopping at `cap`, then how far back each source goes.
pub fn work(
    g: &worklog::Gathered,
    window: &Window,
    t: &DataTable,
    cap: usize,
    today: &str,
    p: Palette,
    w: usize,
) -> Vec<Line<'static>> {
    let mut out: Vec<Line<'static>> = g
        .errors
        .iter()
        .map(|e| clip_line(Line::styled(format!("  unread: {e}"), p.warn()), w))
        .collect();
    let inside: Vec<&Work> = g.rows.iter().filter(|r| window.keeps(r)).collect();
    if inside.is_empty() {
        out.push(Line::styled(
            "  nothing in this window (d steps it)",
            p.dim(),
        ));
        return out;
    }
    out.push(clip_line(Line::from(t.status(&inside, p)), w));
    let rows = t.view.apply(&inside);
    if rows.is_empty() {
        out.push(Line::styled(
            "  no work matches (/ query, f state, x clears)",
            p.dim(),
        ));
        return out;
    }
    out.extend(
        Table {
            header: WORK_HEADER.to_vec(),
            rows: rows
                .iter()
                .take(cap)
                .map(|r| work_row(r, today, p))
                .collect(),
            // PLAN gives way first, then KIND, then CI; STATE, PROJECT, WHEN, PR and COST stay.
            keep: vec![0, 2, 1, 7, 8, 6, 5, 4],
            flex: Some(3),
            flexmin: 20,
            flexkeep: true,
            mark: t.mark::<Work>(),
            cap: vec![(2, 22), (4, 20), (7, 24)],
            ..Default::default()
        }
        .fit(w, p.head()),
    );
    out.extend(older(rows.len(), cap, p));
    let from = [
        g.items_from
            .as_ref()
            .map(|d| format!("queue items from {d}")),
        g.prs_from.as_ref().map(|d| format!("merged PRs from {d}")),
    ];
    let from: Vec<String> = from.into_iter().flatten().collect();
    if !from.is_empty() {
        out.push(clip_line(
            Line::styled(format!("  {}", from.join(", ")), p.dim()),
            w,
        ));
    }
    out
}

/// How far back the Actions section reads, as agent-web's default window.
pub const ACTIONS_HOURS: i64 = 24;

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
    let d = Draw {
        p,
        w,
        open: &|_| true,
        typing: None,
        fold: FOLD_ROWS,
        cursor: None,
        keyed: None,
        at: Default::default(),
    };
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
    use hub_core::actions::Action;

    use crate::fit::plain_text as text;

    fn act(at: i64, verb: &str) -> Action {
        Action::new(at, "shepherd", verb, "agent-3\tstalled", "shepherd")
    }

    fn work_row_of(state: &'static str, when: &str, what: &str) -> Work {
        Work {
            state: state.into(),
            when: Some(when.into()),
            project: "notes".into(),
            what: hub_core::display::Shown::name(what),
            plan: None,
            ci: None,
            kind: Some("fix".into()),
            pr: Some("notes#7".into()),
            url: None,
            cost: Some(1.5),
            slug: None,
            unproven: false,
        }
    }

    #[test]
    fn work_narrows_to_the_window_reads_todays_clock_and_stops_at_its_cap() {
        let g = worklog::Gathered {
            rows: vec![
                work_row_of("failed", "2026-11-09T08:05", "broke"),
                work_row_of("done", "2026-11-08T09:30", "shipped"),
                work_row_of("done", "2026-01-02T09:30", "ancient"),
            ],
            items_from: Some("2026-11-04".into()),
            ..Default::default()
        };
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
        let p = Palette { no_color: true };
        let text = |window: &str, cap| {
            work(
                &g,
                &Window::parse(window, today),
                &DataTable::default(),
                cap,
                "2026-11-09",
                p,
                120,
            )
            .iter()
            .map(|l| {
                l.spans
                    .iter()
                    .map(|s| s.content.as_ref())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
        };
        let week = text("", 10);
        assert!(
            week.contains("08:05") && week.contains("11-08 09:30"),
            "{week}"
        );
        assert!(!week.contains("ancient"), "{week}");
        assert!(text("all", 10).contains("ancient"));
        assert!(!text("2026-11-08", 10).contains("ancient"));
        assert!(
            week.find("broke").unwrap() < week.find("shipped").unwrap(),
            "attention first"
        );
        assert!(week.contains("queue items from 2026-11-04"), "{week}");
        assert!(text("", 1).contains("+1 older"));
    }

    #[test]
    fn a_narrow_work_table_drops_plan_first_and_keeps_pr_and_cost() {
        let mut r = work_row_of("done", "2026-11-09T08:05", "shipped");
        (r.plan, r.ci) = (Some("clean-titles P1".into()), Some("CI failure".into()));
        let g = worklog::Gathered {
            rows: vec![r],
            ..Default::default()
        };
        let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
        let head = |w| {
            let lines = work(
                &g,
                &Window::parse("", today),
                &DataTable::default(),
                10,
                "2026-11-09",
                Palette { no_color: true },
                w,
            );
            let all: Vec<String> = lines
                .iter()
                .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
                .collect();
            all.into_iter()
                .find(|l| l.contains("STATE"))
                .unwrap_or_default()
        };
        let wide = head(160);
        assert!(
            ["PLAN", "KIND", "CI", "PR", "COST"]
                .iter()
                .all(|h| wide.contains(h)),
            "{wide}"
        );
        let narrow = head(70);
        assert!(
            narrow.contains("PR") && narrow.contains("COST") && !narrow.contains("PLAN"),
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
        assert!(t.contains("unread: dispatch.log: denied"), "{t}");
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
