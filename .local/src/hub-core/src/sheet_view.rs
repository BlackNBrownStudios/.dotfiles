//! `hub board --json`: the task feed joined with what only the hub knows, for a view that draws a
//! sheet as it stands (nvim's virtual text) and writes nothing into it. Per project, one head line
//! (stage, version, done share, version ETA); per row, the words beside it (its
//! queue state, its forecast day, an epic's leaf rollup). Every number comes from `notes`
//! (`board --json`, `projects --stats --json`) or fleet-bench's row throughput (`throughput::row_days`,
//! which [`forecast`] feeds the sheet's open leaf rows); this module only says
//! them, so the sheet and the hub print the same words. Each line is a [`Shown`] sub, the muted
//! line beside a record, so `hub ui-text` grades it as the other pages' texts.

use serde::Serialize;
use serde_json::{json, Value};

use crate::display::{Notes, Shown};
use crate::projects::{self, throughput, Card, Stats};
use crate::tasks::{self, Feed, Row};

/// One project's head line, for the sheets under `dir`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Head {
    pub profile: String,
    pub project: String,
    pub dir: String,
    pub text: Shown,
}

/// The words beside one row of a sheet (`line` is 1-based).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hint {
    pub sheet: String,
    pub line: usize,
    pub text: Shown,
}

/// `v2.1.0, stage alpha, window 21/84 due 11-22`: the mockup's head, minus the project name a
/// sheet already shows. The stage is named in words, not as a `#tag`: the renderer takes tags out.
pub fn head_line(c: &Card) -> Shown {
    let version = c.version.as_deref().unwrap_or("no version");
    let window = match &c.window {
        Some(_) => format!("window {}", projects::window_short(c)),
        None => projects::NO_WINDOW.to_string(),
    };
    let mut parts = vec![version.to_string()];
    if !c.stage.is_empty() {
        parts.push(format!("stage {}", c.stage));
    }
    parts.push(window);
    Shown::sub(&parts.join(", "))
}

/// The epic's words: `40% leaves, 3 open, next db-12 <title>`, the next child named by its
/// [`Shown::title`], the few words every table names a row by.
fn epic_text(e: &projects::EpicRollup, rows: &[&Row]) -> String {
    let total = e.open_weight + e.done_weight;
    let mut s = match total {
        0 => "no leaves".to_string(),
        t => format!("{}% leaves", e.done_weight * 100 / t),
    };
    let kids: Vec<&&Row> = rows
        .iter()
        .filter(|r| r.wire.parent.as_deref() == Some(e.id.as_str()))
        .collect();
    s += &format!(", {} open", kids.len());
    if let Some(k) = kids.first() {
        let title = Shown::title(&k.wire.text);
        s += &format!(", next {} {title}", k.wire.id.as_deref().unwrap_or(""));
    }
    s
}

/// Each row's words, in the feed's sheet order: a row a queue item works its item's state; a
/// Next up row its forecast day; an epic its rollup, last, so a line past the cap loses the next
/// child's title, never the state.
pub fn hints(feed: &Feed, stats: &[Stats]) -> Vec<Hint> {
    let rows = feed.open_rows(None);
    let mut out = Vec::new();
    for r in &rows {
        let mut words: Vec<String> = Vec::new();
        // A forecast is drawn on Next up only: Now is under way, and Board's and Backlog's
        // are far guesses.
        let next = r.wire.section.as_deref() == Some("next");
        let when = r.when_with(r.forecast.as_deref().filter(|_| next));
        if !when.is_empty() {
            words.push(when);
        }
        if r.wire.section.as_deref() == Some("epics") {
            let e = stats
                .iter()
                .filter(|s| {
                    s.profile == r.wire.profile
                        && Some(s.project.as_str()) == r.wire.project.as_deref()
                })
                .flat_map(|s| &s.epics)
                .find(|e| Some(e.id.as_str()) == r.wire.id.as_deref());
            if let Some(e) = e {
                words.push(epic_text(e, &rows));
            }
        }
        if !words.is_empty() {
            out.push(Hint {
                sheet: r.wire.sheet.clone(),
                line: r.wire.line,
                text: Shown::sub(&words.join(", ")),
            });
        }
    }
    out
}

/// The heads of every project with a card.
pub fn heads(feed: &Feed, cards: &[Card]) -> Vec<Head> {
    feed.projects
        .iter()
        .filter_map(|p| {
            let c = cards
                .iter()
                .find(|c| c.project == p.project && c.profile == p.profile)?;
            Some(Head {
                profile: p.profile.clone(),
                project: p.project.clone(),
                dir: p.dir.clone(),
                text: head_line(c),
            })
        })
        .collect()
}

/// The day a feed was read, what its forecasts count from.
pub(crate) fn today_of(feed: &Feed) -> chrono::NaiveDate {
    chrono::NaiveDate::parse_from_str(&feed.day, "%Y-%m-%d")
        .unwrap_or_else(|_| chrono::Local::now().date_naive())
}

/// The feed with each open row's `forecast` and `queue` filled in, and the stats and queue it
/// read them from; a source that failed is named in `feed.errors`, its words left off.
fn read(
    runner: &dyn crate::session_actions::Runner,
) -> Result<(Feed, Vec<Stats>, crate::queue::Queue), String> {
    let queue = crate::queue::Queue::read(runner);
    joined(runner, &queue).map(|(f, stats)| (f, stats, queue))
}

/// The feed and stats `notes` gives, joined with a queue read made elsewhere.
fn joined(
    runner: &dyn crate::session_actions::Runner,
    queue: &crate::queue::Queue,
) -> Result<(Feed, Vec<Stats>), String> {
    let feed = tasks::feed(runner)?;
    let stats = projects::stats(runner);
    let feed = join(feed, stats.as_deref().map_err(String::as_str), queue);
    Ok((feed, stats.unwrap_or_default()))
}

/// `feed` with each open row's `forecast` from `stats` and `queue` word from `queue`, reads made
/// elsewhere (agent-web keeps each one): a failed stats read and the queue's errors are named in
/// `feed.errors`, their words left off.
pub fn join(mut feed: Feed, stats: Result<&[Stats], &str>, queue: &crate::queue::Queue) -> Feed {
    feed.errors.extend(queue.errors.iter().cloned());
    let stats = stats.unwrap_or_else(|e| {
        feed.errors.note(e);
        &[]
    });
    let today = today_of(&feed);
    forecast(&mut feed, stats, today);
    feed.queue_states(&queue.items);
    feed
}

/// Put a forecast day on each open leaf row of the projects `stats` covers: fleet-bench's
/// [`throughput::row_days`] over the rows in the sheet's order (section, then rank) at each
/// project's net rate, as days from `today`. A leaf is a row in an open section that no row
/// names in `#of/`: an epic or parent weighs what its children weigh, so it adds nothing and
/// gets no day. A project with no net rate gets no day, never a guess.
fn forecast(feed: &mut Feed, stats: &[Stats], today: chrono::NaiveDate) {
    let parents: std::collections::HashSet<String> = feed
        .rows
        .iter()
        .filter_map(|r| r.wire.parent.clone())
        .collect();
    let mut order: Vec<usize> = (0..feed.rows.len()).collect();
    order.sort_by_key(|&i| {
        let r = &feed.rows[i];
        (tasks::section_order(r.wire.section.as_deref()), r.wire.rank)
    });
    let mut leaves = Vec::new();
    let mut input = Vec::new();
    for i in order {
        let r = &mut feed.rows[i];
        r.forecast = None;
        let leaf = matches!(
            r.wire.section.as_deref(),
            Some("now" | "next" | "board" | "backlog")
        ) && r.wire.id.as_ref().is_none_or(|id| !parents.contains(id));
        let Some(project) = r.wire.project.clone().filter(|_| leaf) else {
            continue;
        };
        let rate = stats
            .iter()
            .find(|s| s.project == project && s.profile == r.wire.profile)
            .and_then(|s| {
                throughput::net_rate(s.progress.closed_weight_28d, s.progress.filed_weight_28d)
            });
        leaves.push(i);
        input.push(((r.wire.profile.clone(), project), r.wire.weight, rate));
    }
    for (i, days) in leaves.into_iter().zip(throughput::row_days(input)) {
        feed.rows[i].forecast = days.map(|d| (today + chrono::Days::new(u64::from(d))).to_string());
    }
}

/// What the hub's board reads: the task feed with its forecasts and queue states, so it draws
/// the words `hub board --json` gives nvim.
pub fn feed(runner: &dyn crate::session_actions::Runner) -> Result<Feed, String> {
    read(runner).map(|(f, _, _)| f)
}

/// `feed` over a queue the caller already keeps (the hub's `--tab projects`), so only `notes` is
/// asked: `agent-queue list` and `stats` take seconds apiece on a loaded machine.
pub fn feed_with(
    runner: &dyn crate::session_actions::Runner,
    queue: &crate::queue::Queue,
) -> Result<Feed, String> {
    joined(runner, queue).map(|(f, _)| f)
}

/// `hub board --json`: `{today, heads, hints, errors}`, what a sheet draws beside itself. The
/// rows stay with `notes board --json` and the boards that read them through `feed`, so a
/// README opened in nvim decodes a few KB, not every row.
pub fn gather() -> Value {
    let runner = crate::session_actions::System;
    let (feed, stats, queue) = match read(&runner) {
        Ok(r) => r,
        Err(e) => return json!({"errors": [e]}),
    };
    let cards = projects::build(
        &stats,
        Some(&feed),
        &projects::fleet_state(),
        Some(&queue),
        chrono::Utc::now(),
    )
    .cards;
    json!({
        "today": feed.day,
        "heads": heads(&feed, &cards),
        "hints": hints(&feed, &stats),
        "errors": feed.errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::{EpicRollup, Progress};
    use crate::tasks::Project;
    use agent_core::board_feed;

    /// Answers `notes board` and `notes projects --stats` and records every argv, so a test can
    /// say which CLIs a read ran.
    struct Calls(std::cell::RefCell<Vec<String>>);

    impl crate::session_actions::Runner for Calls {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.borrow_mut().push(argv.join(" "));
            match argv.get(1).map(String::as_str) {
                Some("board") => Ok(r#"{"today":"2026-11-09","rows":[{"profile":"personal","project":"db","owner":"agent","id":"db-2","text":"t","sheet":"/s","line":1,"raw":"- t"}]}"#.into()),
                Some("projects") => Ok("[]".into()),
                _ => Err("not answered".into()),
            }
        }
    }

    #[test]
    fn feed_with_asks_only_notes_and_takes_the_queue_words_from_the_queue_given() {
        let calls = Calls(Default::default());
        let queue = crate::queue::Queue {
            items: vec![crate::queue::Item {
                slug: "a".into(),
                state: crate::queue::State::Running,
                row_id: Some("db:db-2".into()),
                ..Default::default()
            }],
            ..Default::default()
        };
        let f = feed_with(&calls, &queue).unwrap();
        assert_eq!(f.rows[0].queue.as_deref(), Some("running"));
        let ran = calls.0.borrow();
        assert!(ran.iter().all(|c| c.starts_with("notes ")), "{ran:?}");
        // Negative control: `feed` reads the queue itself, so it does run agent-queue.
        let calls = Calls(Default::default());
        let _ = feed(&calls);
        assert!(calls
            .0
            .borrow()
            .iter()
            .any(|c| c.starts_with("agent-queue")));
    }

    #[test]
    fn join_takes_the_queue_words_from_the_queue_given_and_names_a_failed_stats_read() {
        let calls = Calls(Default::default());
        let queue = crate::queue::Queue {
            items: vec![crate::queue::Item {
                slug: "a".into(),
                state: crate::queue::State::Running,
                row_id: Some("db:db-2".into()),
                ..Default::default()
            }],
            errors: vec![crate::display::Shown::note("queue: stale")],
            ..Default::default()
        };
        let feed = tasks::feed(&calls).unwrap();
        let f = join(feed.clone(), Ok(&[]), &queue);
        assert_eq!(f.rows[0].queue.as_deref(), Some("running"));
        assert_eq!(f.errors, ["queue: stale"]);
        let f = join(feed, Err("notes projects: down"), &queue);
        assert_eq!(f.errors, ["queue: stale", "notes projects: down"]);
    }

    fn day(s: &str) -> chrono::NaiveDate {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn row(id: &str, section: &str, rank: u64, weight: u32) -> Row {
        Row {
            wire: board_feed::Row {
                profile: "personal".into(),
                project: Some("db".into()),
                owner: Some("agent".into()),
                id: Some(id.into()),
                text: format!("row {id} #size/s"),
                section: Some(section.into()),
                rank,
                weight,
                sheet: "/n/db/README.md".into(),
                line: rank as usize,
                ..Default::default()
            },
            ..Row::default()
        }
    }

    fn stats(closed_weight_28d: u32, filed_weight_28d: u32) -> Stats {
        Stats {
            profile: "personal".into(),
            project: "db".into(),
            stage: "alpha".into(),
            progress: Progress {
                closed_weight_28d,
                filed_weight_28d,
                ..Progress::default()
            },
            epics: vec![EpicRollup {
                id: "db-1".into(),
                open_weight: 6,
                done_weight: 4,
                ..EpicRollup::default()
            }],
            ..Stats::default()
        }
    }

    // A row's forecast sums the weight ranked ahead of it in sheet order, at the net 28-day rate:
    // 28 weight closed in 28 days is one a day, so the third unit of work lands on day three.
    #[test]
    fn the_forecast_walks_the_sheet_order_at_the_close_rate() {
        let mut feed = Feed {
            rows: vec![
                row("db-5", "backlog", 1, 1),
                row("db-3", "next", 9, 1),
                row("db-2", "now", 50, 1),
                row("db-1", "epics", 1, 8),
                row("db-4", "next", 10, 3),
            ],
            ..Feed::default()
        };
        forecast_of(&mut feed, 28);
        let got: Vec<(&str, Option<&str>)> = feed
            .rows
            .iter()
            .map(|r| (r.wire.id.as_deref().unwrap(), r.forecast.as_deref()))
            .collect();
        assert_eq!(
            got,
            [
                ("db-5", Some("2026-11-15")),
                ("db-3", Some("2026-11-11")),
                ("db-2", Some("2026-11-10")),
                ("db-1", None),
                ("db-4", Some("2026-11-14")),
            ],
            "now first, then next by rank, then backlog; the epic adds nothing"
        );
        // Filings net out of the rate, as the version ETA nets them: 42 closed less 14 filed is
        // the same one a day.
        forecast(&mut feed, &[stats(42, 14)], day("2026-11-09"));
        assert_eq!(feed.rows[0].forecast.as_deref(), Some("2026-11-15"));
        // 28 closed less 14 filed is one every two days: db-5, sixth unit of work, on day 12.
        forecast(&mut feed, &[stats(28, 14)], day("2026-11-09"));
        assert_eq!(feed.rows[0].forecast.as_deref(), Some("2026-11-21"));
        // Negative control: no closes in 28 days, or filing as fast as closing, is no forecast,
        // never a guess.
        forecast_of(&mut feed, 0);
        assert!(feed.rows.iter().all(|r| r.forecast.is_none()));
        forecast(&mut feed, &[stats(28, 28)], day("2026-11-09"));
        assert!(feed.rows.iter().all(|r| r.forecast.is_none()));
    }

    fn forecast_of(feed: &mut Feed, closed: u32) {
        forecast(feed, &[stats(closed, 0)], day("2026-11-09"));
    }

    #[test]
    fn a_parent_row_weighs_nothing_and_gets_no_day() {
        let mut kid = row("db-8", "next", 2, 1);
        kid.wire.parent = Some("db-7".into());
        let mut feed = Feed {
            rows: vec![row("db-7", "next", 1, 8), kid],
            ..Feed::default()
        };
        forecast_of(&mut feed, 28);
        assert_eq!(feed.rows[0].forecast, None);
        assert_eq!(feed.rows[1].forecast.as_deref(), Some("2026-11-10"));
    }

    #[test]
    fn hints_say_the_queue_state_the_forecast_and_the_epic_rollup() {
        let mut kid = row("db-3", "next", 9, 1);
        kid.wire.parent = Some("db-1".into());
        kid.queue = Some("queued".into());
        let mut running = row("db-2", "now", 5, 1);
        running.queue = Some("running".into());
        let mut feed = Feed {
            rows: vec![
                row("db-1", "epics", 1, 1),
                running,
                kid,
                row("db-9", "backlog", 1, 1),
            ],
            ..Feed::default()
        };
        forecast_of(&mut feed, 28);
        let got: Vec<(usize, String)> = hints(&feed, &[stats(28, 0)])
            .into_iter()
            .map(|h| {
                assert_eq!(h.text.role(), crate::display::Role::Sub);
                (h.line, h.text.to_string())
            })
            .collect();
        assert_eq!(
            got,
            [
                (1, "40% leaves, 1 open, next db-3 row db-3".to_string()),
                (5, "running".to_string()),
                (9, "queued ~11-11".to_string()),
            ],
            "a board row with no item gets no words"
        );
        // `hub ui-text` grades every hint: the page walk reads each Shown by its own role.
        let page = json!({"hints": hints(&feed, &[stats(28, 0)])});
        let graded = crate::display::walk("board", &page);
        assert_eq!(graded.len(), 3, "{graded:?}");
        assert!(graded.iter().all(|t| t.path.starts_with("board.hints[")));
    }

    #[test]
    fn the_head_line_reads_like_the_mockup() {
        let c = Card {
            version: Some("v2.1.0".into()),
            stage: "alpha".into(),
            window: Some(crate::projects::Window {
                due: Some("2026-11-22".into()),
                committed: 84,
                delivered: 21,
                ..Default::default()
            }),
            ..Card::default()
        };
        assert_eq!(head_line(&c), "v2.1.0, stage alpha, window 21/84 due 11-22");
        assert_eq!(head_line(&c).role(), crate::display::Role::Sub);
        let none = Card {
            window: None,
            ..c.clone()
        };
        assert_eq!(head_line(&none), "v2.1.0, stage alpha, no window");
        // Negative control: no version and no stage still says so, with no empty part.
        let bare = Card {
            version: None,
            stage: String::new(),
            ..none.clone()
        };
        assert_eq!(head_line(&bare), "no version, no window");
        let feed = Feed {
            projects: vec![Project {
                profile: "personal".into(),
                project: "db".into(),
                dir: "/n/db".into(),
                ..Project::default()
            }],
            ..Feed::default()
        };
        let named = Card {
            profile: "personal".into(),
            project: "db".into(),
            ..c
        };
        assert_eq!(heads(&feed, &[named])[0].dir, "/n/db");
    }
}
