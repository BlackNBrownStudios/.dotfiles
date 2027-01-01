//! Log's Work section described once (`view`): what could not be read, then the finished tasks in
//! the `work` table. hub-tui draws it with `pagedraw.rs`, agent-web with `page.js`.

use crate::display::Shown;
use crate::table::Summary;
use crate::tasks::Row;
use crate::view::{Cell, Col, Part, Row as ViewRow, Section, Table, Tone};

/// The search box's hint.
pub const HINT: &str = "search, or project:notes status:failed type:fix";

/// The columns, each with when it gives way on a narrow terminal: the plan first, then the type,
/// the cost and the PR; the title takes the room left.
pub fn cols() -> Vec<Col> {
    vec![
        Col::new("type", "kind", false, 4),
        Col::new("title", "what", false, 0).flex(20),
        Col::new("project", "project", false, 1).capped(22),
        Col::new("pr", "pr", false, 2).capped(24),
        Col::new("status", "state", false, 0),
        Col::new("plan", "plan", false, 5).capped(20),
        Col::new("cost", "cost", true, 3),
        Col::new("finished", "when", true, 1),
    ]
}

/// The section: `rows` are the page the window and the view keep, `table` its summary, `today`
/// the `YYYY-MM-DD` the window was cut on.
pub fn section(errors: &[Shown], rows: &[&Row], table: Summary, today: &str) -> Section {
    let mut parts: Vec<Part> = errors
        .iter()
        .map(|e| Part::line(&format!("unread: {}", e.full()), Tone::Warn))
        .collect();
    parts.push(Part::table(Table {
        id: "work",
        hint: HINT,
        empty: Some(Shown::note_kept(if table.total == 0 {
            "Nothing in this window."
        } else {
            "No work matches."
        })),
        cols: cols(),
        rows: rows.iter().map(|r| row(r, today)).collect(),
        view: Some(table),
        ..Table::default()
    }));
    Section {
        id: "work",
        head: None,
        parts,
    }
}

fn row(r: &Row, today: &str) -> ViewRow {
    let at = super::at(r).unwrap_or("");
    ViewRow::of(vec![
        Cell::tone(r.wire.r#type.as_deref().unwrap_or(""), Tone::Dim),
        Cell {
            href: r
                .task_key()
                .map(|k| crate::links::Link::to(crate::links::Kind::Row, k).href()),
            ..Cell::new(&r.title.full().replace(['\t', '\n'], " "))
        },
        Cell::new(r.wire.project.as_deref().unwrap_or("")),
        pr(r),
        state(r),
        Cell::tone(r.plan.as_deref().unwrap_or(""), Tone::Dim),
        Cell::new(&r.cost.map_or(String::new(), agent_core::fmt::usd)),
        Cell {
            tip: (!at.is_empty()).then(|| Shown::note_kept(at)),
            ..Cell::tone(&when(at, today), Tone::Dim)
        },
    ])
}

/// The PR it landed, opening it; a task that finished ok with neither a PR nor a report says so.
fn pr(r: &Row) -> Cell {
    if r.unproven {
        return Cell {
            tip: Some(Shown::note_kept("finished ok with no PR and no report")),
            ..Cell::tone("no proof", Tone::Warn)
        };
    }
    Cell {
        href: r.pr_url.clone(),
        ..Cell::new(r.pr_ref.as_deref().unwrap_or(""))
    }
}

/// A finished task's status is ok, failed or cancelled; ok reads as done. An open PR says its CI.
fn state(r: &Row) -> Cell {
    match r.status.as_deref().unwrap_or("ok") {
        "ok" => Cell::tone("done", Tone::Ok),
        "failed" => Cell::tone("failed", Tone::Bad),
        "open" => Cell::tone(
            &r.ci
                .as_ref()
                .map_or("open".into(), |ci| format!("open, {ci}")),
            Tone::Warn,
        ),
        s => Cell::tone(s, Tone::Dim),
    }
}

/// A time today reads as its clock; an older one keeps its month and day.
fn when(at: &str, today: &str) -> String {
    match (at.get(5..10), at.get(11..)) {
        (Some(_), Some(t)) if at.starts_with(today) => t.to_string(),
        (Some(d), Some(t)) => format!("{d} {t}"),
        _ => at.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::{Row as _, View};
    use crate::worklog::tests::done;

    fn sec(items: &[crate::queue::Item], q: &str) -> Section {
        let rows = crate::tasks::finished(items);
        let inside = crate::worklog::within(&rows, &crate::worklog::Window::All);
        let (kept, table) = View::new::<Row>(q, "", "", "").summary(&inside);
        let kept: Vec<&Row> = kept.into_iter().copied().collect();
        section(&[Shown::note("queue: down")], &kept, table, "2026-11-09")
    }

    #[test]
    fn its_columns_are_the_phone_cards_columns_in_order() {
        let keys: Vec<String> = cols().into_iter().map(|c| c.key.to_string()).collect();
        assert_eq!(keys, crate::tasks::WORK.columns);
    }

    fn table(s: &Section) -> &Table {
        s.parts
            .iter()
            .find_map(|p| match p {
                Part::Table(t) => Some(&**t),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn the_columns_are_the_task_rows_and_the_title_wraps() {
        let keys: Vec<&str> = cols().iter().map(|c| c.key).collect();
        assert!(keys.iter().all(|k| Row::COLUMNS.contains(k)), "{keys:?}");
        let v = serde_json::to_value(cols()).unwrap();
        assert_eq!(v[1]["flex"], 20);
        assert!(v[0].get("flex").is_none());
    }

    #[test]
    fn a_row_reads_its_state_its_clock_today_and_its_day_before() {
        let mut bad = done("bad", "2026-11-08T11:00:00Z", "failed");
        bad.pr = Some("Kb/.dotfiles#7".into());
        let s = sec(&[done("a", "2026-11-09T11:00:00Z", "ok"), bad], "");
        let t = table(&s);
        let cell = |n: usize, c: usize| t.rows[n].cells[c].value.as_str();
        assert_eq!((cell(0, 4), cell(1, 4)), ("failed", "done"), "failed leads");
        assert_eq!(t.rows[0].cells[4].tone, Tone::Bad);
        assert!(cell(0, 3).ends_with("#7"), "{}", cell(0, 3));
        assert_eq!(
            t.rows[0].cells[1].href.as_deref(),
            Some("#projects/rows/bad"),
            "the title opens the task's page, by its item's slug when it works no row"
        );
        assert!(cell(0, 7).starts_with("11-08 "), "{}", cell(0, 7));
        assert!(
            !cell(1, 7).contains('-'),
            "today reads as its clock: {}",
            cell(1, 7)
        );
        assert!(
            matches!(&s.parts[0], Part::Line { .. }),
            "the unread line leads"
        );
    }

    #[test]
    fn an_empty_window_and_a_view_that_hides_every_row_say_which() {
        let none = sec(&[], "");
        assert_eq!(
            table(&none).empty.as_ref().unwrap().full(),
            "Nothing in this window."
        );
        let hid = sec(&[done("a", "2026-11-09T11:00:00Z", "ok")], "project:nope");
        assert_eq!(
            table(&hid).empty.as_ref().unwrap().full(),
            "No work matches."
        );
    }
}
