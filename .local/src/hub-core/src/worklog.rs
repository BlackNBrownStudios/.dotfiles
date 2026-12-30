//! Log's Work table: the finished agent tasks on the one task list (`tasks::finished`, ar-8180),
//! narrowed by a day [`Window`], failed first and then the newest. A live task is Flow's, so none
//! is a row here. The terminal's list adds the PRs no task claims ([`prs`]). [`page`] describes the
//! section both hubs draw. This module stores nothing.

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::queue;
use crate::session_actions::Runner;
use crate::tasks::{self, Row};

pub mod page;
pub mod prs;

/// The finished tasks and what could not be read, the superset a surface narrows.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Gathered {
    pub rows: Vec<Row>,
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub errors: Vec<Shown>,
    /// How far back each source goes, when the read says ([`prs::read`]).
    #[serde(
        default,
        deserialize_with = "crate::display::read::note_kept_opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub reach: Option<Shown>,
}

/// Before the first queue item: `list_since` from here is every one.
const FIRST_DAY: &str = "2000-01-01";

/// A read that failed: no rows, and why.
fn unread(why: &str) -> Gathered {
    Gathered {
        errors: vec![Shown::note(why)],
        ..Gathered::default()
    }
}

/// The one superset read: every queue item, kept as the finished ones.
pub fn read(runner: &dyn Runner) -> Gathered {
    match queue::list_since(runner, "all", FIRST_DAY) {
        Ok(items) => Gathered {
            rows: tasks::finished(&items),
            ..Gathered::default()
        },
        Err(e) => unread(&e),
    }
}

/// When a row finished, or when an open PR was opened.
pub fn at(r: &Row) -> Option<&str> {
    r.done_at().or(r.since.as_deref())
}

/// The rows `window` keeps, failed first, then the open PRs, then the newest: the order a view
/// draws until a header says otherwise.
pub fn within<'a>(rows: &'a [Row], window: &Window) -> Vec<&'a Row> {
    let mut kept: Vec<&Row> = rows
        .iter()
        .filter(|r| window.keeps_at(r.stage == "done", at(r)))
        .collect();
    let attention = |r: &Row| match r.status.as_deref() {
        Some("failed") => 0,
        Some("open") => 1,
        _ => 2,
    };
    kept.sort_by(|a, b| {
        attention(a)
            .cmp(&attention(b))
            .then_with(|| at(b).cmp(&at(a)))
    });
    kept
}

/// How far back finished rows reach. Unfinished rows stay in every window but a past day:
/// something stuck for five days is still not done.
#[derive(Debug, Clone, PartialEq)]
pub enum Window {
    Since(String),
    Day(String),
    All,
}

impl Window {
    /// `today`, `7d`, `30d`, `all` or a `YYYY-MM-DD`; anything else is the default, 7d.
    pub fn parse(asked: &str, today: NaiveDate) -> Window {
        let since = |days: u64| {
            let d = today - chrono::Days::new(days - 1);
            Window::Since(d.format("%Y-%m-%d").to_string())
        };
        match asked {
            "today" => since(1),
            "30d" => since(30),
            "all" => Window::All,
            d => match NaiveDate::parse_from_str(d, "%Y-%m-%d") {
                Ok(day) if day == today => since(1),
                Ok(_) => Window::Day(d.to_string()),
                Err(_) => since(7),
            },
        }
    }

    /// The window over any row's finished flag and `YYYY-MM-DD[THH:MM]` stamp (a task row's
    /// [`crate::tasks::Row::done_at`]).
    pub fn keeps_at(&self, finished: bool, when: Option<&str>) -> bool {
        match self {
            Window::All => true,
            Window::Day(d) => finished && when.is_some_and(|w| w.starts_with(d.as_str())),
            // A row with no time cannot be placed outside a window, so it is not hidden by one.
            Window::Since(d) => !finished || when.is_none_or(|w| w >= d.as_str()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::{Item, State};

    pub(super) fn done(slug: &str, at: &str, status: &str) -> Item {
        Item {
            slug: slug.into(),
            state: State::Done,
            project: "p".into(),
            item_text: format!("fix(x): {slug}"),
            finished: Some(at.into()),
            status: Some(status.into()),
            ..Item::default()
        }
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()
    }

    #[test]
    fn the_window_narrows_finished_rows_and_a_past_day_is_only_that_day() {
        let (old, week) = (Some("2026-10-30T10:00"), Some("2026-11-03T00:00"));
        let w = Window::parse("", today());
        assert!(w.keeps_at(true, week) && w.keeps_at(false, old) && !w.keeps_at(true, old));
        assert_eq!(Window::parse("nonsense", today()), w);
        let t = Window::parse("today", today());
        assert_eq!(
            Window::parse("2026-11-09", today()),
            t,
            "today's date is today"
        );
        assert!(!t.keeps_at(true, week));
        let day = Window::parse("2026-11-03", today());
        assert!(day.keeps_at(true, week));
        assert!(
            !day.keeps_at(false, old),
            "a past day shows only what finished then"
        );
        assert!(Window::parse("30d", today()).keeps_at(true, old));
        assert!(Window::parse("all", today()).keeps_at(true, old));
        assert!(Window::Since("2026-11-02".into()).keeps_at(true, None));
        assert!(!Window::Day("2026-11-02".into()).keeps_at(true, None));
    }

    #[test]
    fn failed_work_leads_then_the_newest_and_a_live_item_is_no_row() {
        let mut live = done("live", "2026-11-09T12:00:00Z", "ok");
        live.state = State::Running;
        let rows = tasks::finished(&[
            done("old", "2026-11-07T11:00:00Z", "ok"),
            done("gone", "2026-10-01T11:00:00Z", "ok"),
            done("new", "2026-11-09T11:00:00Z", "ok"),
            done("bad", "2026-11-08T11:00:00Z", "failed"),
            live,
        ]);
        let kept = within(&rows, &Window::parse("", today()));
        let keys: Vec<String> = kept.iter().map(|r| r.key()).collect();
        assert_eq!(keys, ["bad", "new", "old"]);
    }

    #[test]
    fn a_failed_queue_read_says_so() {
        struct Down;
        impl Runner for Down {
            fn run(&self, _: &[String]) -> Result<String, String> {
                Err("queue down".into())
            }
        }
        let g = read(&Down);
        crate::assert_reads_back(&g);
        assert!(g.rows.is_empty());
        assert!(g.errors[0].full().contains("queue down"), "{:?}", g.errors);
    }
}
