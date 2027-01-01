//! The rows under the Projects tab: every project's rows (human sheet and agent board, open
//! under their sheet sections then the closed ones, and each profile's Focus, read-only),
//! and add, start, done, drop, move, edit and tag on the open ones, and reopen on a closed one.
//!
//! `notes` is the sheets' only writer. The read and the writes go through `hub_core::tasks`,
//! which the hub TUI uses too. Writes use the `board-write` action row, which passes the row's raw line to `notes ptask --exact`, so a
//! row edited since the page read it matches nothing, nothing is written, and the page shows
//! notes' error and re-reads.
//!
//! The rows are `hub_core::table`'s: this applies the view keys to the kept joined feed and sends
//! the summary beside them. The feed is three kept reads, `notes board` (`KEPT`), `notes projects
//! --stats` (`STATS`, the forecast's input) and the queue (`queue::Cache`), joined once per set of
//! reads (`JOINED`), so a request runs no CLI: the two `notes` reads took 1.7 s of every board
//! request on razer. A write through this server clears both `notes` reads
//! (`wrote`, `clear`), and a notes write or a queue move anywhere outdates them (the outbox and
//! queue events, `outdate`).

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use hub_core::display::Shown;
use hub_core::home::Home;
use hub_core::layout;
use hub_core::projects::{self, Stats};
use hub_core::session_actions::{Runner, System};
use hub_core::table::{self, View};
use hub_core::tasks::needs::Listed;
use hub_core::tasks::{self, Feed, Row};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::cache::{off, ReadCache, Same, ViewCache, EVENT_FLOOR, KEPT_VIEW_SECS};
use crate::queue::{Reads, ReadsKey};
use crate::{bad, ApiResult, Shared};

/// The board feed Home and the cards draw, kept this long: `notes board` pushes no event, so this
/// bounds how stale it reads, and a write through this server clears it (`wrote`). Home read it
/// again on every sessions, asks and watch event, and on the lease holder it took 1.3 s of
/// Home's 2.9 s average refresh (2553 slow ones in 7 days).
// mechanism: the staleness bound Home already had for the board, no operator choice
const KEPT_SECS: u64 = 30;
type FeedRead = Result<Feed, String>;
type StatsRead = Result<Vec<Stats>, String>;
type Kept<T> = ReadCache<T, KEPT_SECS>;
pub static KEPT: Kept<FeedRead> = ReadCache::new("board").at_most_every(EVENT_FLOOR);
/// `notes projects --stats`, the forecast days the joined feed carries, kept as the feed is.
pub static STATS: Kept<StatsRead> = ReadCache::new("board-stats").at_most_every(EVENT_FLOOR);

/// The feed joined with the stats and the queue (`sheet_view::join`), kept while each read under
/// it is the same one (`ViewCache`): a queue move joins again, and runs no `notes`.
type JoinedKey = (Same<FeedRead>, Result<Same<StatsRead>, String>, ReadsKey);
type Joined = ViewCache<Feed, KEPT_VIEW_SECS, JoinedKey>;
static JOINED: Joined = ViewCache::new("board-view");

/// The caches the joined feed reads through; a test hands its own, with a runner that counts.
struct Caches<'a> {
    feed: &'a Kept<FeedRead>,
    stats: &'a Kept<StatsRead>,
    view: &'a Joined,
}

fn caches() -> Caches<'static> {
    Caches {
        feed: &KEPT,
        stats: &STATS,
        view: &JOINED,
    }
}

type Run = Arc<dyn Runner + Send + Sync>;

/// One kept `notes` read; a failed read is answered and read again on the next request.
async fn kept_in<T: Send + Sync + 'static>(
    cache: &Kept<Result<T, String>>,
    run: Run,
    read: fn(&dyn Runner) -> Result<T, String>,
) -> Result<Arc<Result<T, String>>, String> {
    cache
        .get_if((), off(move || read(&*run)), Result::is_ok)
        .await
}

/// The kept board feed, which Home, the cards and the Projects gather read too.
pub async fn kept() -> Result<Arc<FeedRead>, String> {
    kept_in(&KEPT, Arc::new(System), tasks::feed).await
}

/// The kept joined feed the Board and Sprints tabs draw from; Err when `notes board` failed.
pub async fn joined(reads: Reads) -> Result<Arc<Feed>, String> {
    joined_in(&caches(), Arc::new(System), reads).await
}

async fn joined_in(c: &Caches<'_>, run: Run, reads: Reads) -> Result<Arc<Feed>, String> {
    let (feed, stats) = tokio::join!(
        kept_in(c.feed, run.clone(), tasks::feed),
        kept_in(c.stats, run, projects::stats)
    );
    let feed = feed?;
    if let Err(e) = &*feed {
        return Err(e.clone());
    }
    // A failed stats read is keyed by its text, so its retry behind each request joins nothing new.
    let stats_key = match &stats {
        Ok(read) => match &**read {
            Ok(_) => Ok(Same::of(read)),
            Err(e) => Err(e.clone()),
        },
        Err(e) => Err(e.clone()),
    };
    let key = (Same::of(&feed), stats_key, reads.key());
    c.view
        .get(key, move || {
            let feed = feed.as_ref().clone().unwrap_or_default();
            let stats = match stats.as_deref() {
                Ok(Ok(s)) => Ok(s.as_slice()),
                Ok(Err(e)) | Err(e) => Err(e.as_str()),
            };
            hub_core::sheet_view::join(feed, stats, &reads.queue())
        })
        .await
}

/// A write this server made: the next request is answered from the kept reads at once and both
/// refresh behind it (`cache::ReadCache::clear`); their `ready` redraws the page with the write.
pub fn clear() {
    crate::task_page::PAGE.clear();
    KEPT.clear();
    STATS.clear();
}

/// A notes write (the outbox event, which `notes` logs each row move to) or a queue item move
/// (which `agent-land` closes a row with): both reads refresh behind the next request, at most
/// once an `EVENT_FLOOR`.
pub fn outdate() {
    KEPT.outdate();
    STATS.outdate();
}

/// Whose rows (`scope=<profile>/<project>`, blank for every project) and the table view over
/// them (`q`, `s`, `sort`, `dir`, `pg`, as hub_core::table reads them).
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct BoardQuery {
    scope: String,
    q: String,
    s: String,
    sort: String,
    dir: String,
    pg: String,
}

/// Home's Needs you as rows of this board, from Home as its own page reads it.
pub(crate) fn needs_of(home: &Result<Arc<Home>, String>, f: &Feed) -> Listed {
    Listed::of(home.as_deref().map_err(String::as_str), f)
}

/// The feed with its rows narrowed to the scope and the view, one page of them (`layout`'s
/// `board` size), and the controls that drew them. Each row carries the hub's words for it:
/// `label`, its section cell (`NEXT UP (10)` over a section's first row, and over a page's first
/// row so a later page still names its section, or every row's own section where a sort or the
/// tree chip reorders them), `when`, its queue state and forecast or its close day and PRs, and
/// `owner`, who does it (`Row::who`: its tag, else its sheet); `depth` is its place in the tree
/// while the tree chip keeps its own order, else 0. `rows` is the page and nothing else, so a
/// write's row index is into it.
/// `tiers` is the scope's agent board and epic counts, the words the hub's Board heading shows.
/// `needs` is Home's Needs you, the `human` chip's rows, and what it could not read joins `errors`.
/// The release windows are Projects' Sprints inner tab's (`crate::sprints`), not the board's.
fn shown(f: &Feed, needs: &Listed, q: &BoardQuery) -> Value {
    let rows = f.board_with(&needs.rows, q.scope.split_once('/'));
    let view = View::new::<Row>(&q.q, &q.s, &q.sort, &q.dir);
    let (mut kept, mut table) = view.summary(&rows);
    table.states = needs.chips(table.states);
    let all: Vec<&Row> = kept.iter().map(|r| **r).collect();
    let mut labels = tasks::section_labels(&all, view.sorted::<Row>());
    let page = q.pg.parse().unwrap_or(1);
    table::page(&mut kept, &mut table, page, layout::page_rows("board"));
    if let Some(p) = table.pager {
        let from = (p.page - 1) * p.per;
        let head = labels[..=from]
            .iter()
            .rev()
            .find(|l| !l.is_empty())
            .cloned();
        labels.drain(..from);
        if let (Some(first), Some(head)) = (labels.first_mut(), head) {
            *first = head;
        }
    }
    let kept: Vec<&Row> = kept.into_iter().copied().collect();
    let tree = view.chip_order::<Row>().is_some();
    let rows: Vec<Value> = kept
        .iter()
        .zip(labels)
        .map(|(r, label)| {
            let mut v = json!(r);
            v["label"] = json!(label);
            v["owner"] = json!(r.who());
            v["depth"] = json!(if tree { r.depth } else { 0 });
            v["when"] = json!(r.when());
            v["state_word"] = json!(r.state_word());
            v["actions"] = json!(r.actions());
            v
        })
        .collect();
    let errors: Vec<Shown> = f.unread().into_iter().chain(needs.unread.clone()).collect();
    json!({
        "today": f.day,
        "projects": f.projects,
        "rows": rows,
        "focus": f.focus,
        "errors": errors,
        "totals": f.totals,
        "tiers": f.agent_tiers(q.scope.split_once('/')),
        "inbox": f.inbox(q.scope.split_once('/')),
        "table": table,
    })
}

fn scope_ok(q: &BoardQuery) -> ApiResult<()> {
    if !q.scope.is_empty() && !q.scope.contains('/') {
        let why = format!("scope is <profile>/<project>, not {}", q.scope);
        return Err(bad(StatusCode::BAD_REQUEST, why));
    }
    Ok(())
}

pub async fn feed(State(s): State<Shared>, Query(q): Query<BoardQuery>) -> ApiResult<Json<Value>> {
    scope_ok(&q)?;
    let (f, home) = tokio::join!(
        async { joined(s.queue.reads().await).await },
        crate::home::home_read(&s)
    );
    let f = f.map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    off(move || shown(&f, &needs_of(&home, &f), &q))
        .await
        .map(Json)
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::board_feed;

    fn fixture() -> Feed {
        let row = |project: &str, priority: &str, text: &str| {
            Row::from(board_feed::Row {
                section: Some(if priority == "low" { "board" } else { "next" }.into()),
                rank: text.len() as u64,
                profile: "bnb".into(),
                project: Some(project.into()),
                owner: Some("agent".into()),
                state: "open".into(),
                priority: priority.into(),
                text: text.into(),
                raw: format!("- [ ] {text}"),
                ..Default::default()
            })
        };
        Feed {
            day: "2026-11-06".into(),
            rows: vec![
                row("demo", "low", "tidy"),
                row("demo", "urgent", "ship"),
                row("garden", "high", "water"),
            ],
            done: vec![{
                let mut r = row("demo", "high", "lint");
                r.wire.state = "done".into();
                r.wire.section = Some("done".into());
                r.wire.closed = Some("2026-11-05".into());
                r.wire.prs = vec!["63".into()];
                r
            }],
            ..Default::default()
        }
    }

    /// A runner that answers `notes board` and `notes projects --stats`, and counts each run.
    #[derive(Default)]
    struct Counted(std::sync::Mutex<Vec<String>>);

    impl Runner for Counted {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.lock().unwrap().push(argv[..2].join(" "));
            match argv[1].as_str() {
                "board" => Ok(serde_json::to_string(&fixture()).unwrap()),
                "projects" => Ok("[]".into()),
                _ => Err(format!("not a notes read: {argv:?}")),
            }
        }
    }

    /// Uncached, each `/api/board` request runs both `notes` reads, 1.7 s each on razer.
    #[tokio::test]
    async fn a_second_board_request_runs_no_notes_and_a_queue_move_joins_without_it() {
        let (feed, stats) = (ReadCache::new("t-board"), ReadCache::new("t-stats"));
        let view = ViewCache::new("t-view");
        let c = Caches {
            feed: &feed,
            stats: &stats,
            view: &view,
        };
        let counted = Arc::new(Counted::default());
        let reads = |e: &str| Reads::of(Err(e.into()), Err(e.into()));
        let first = joined_in(&c, counted.clone(), reads("a")).await.unwrap();
        // The two reads run side by side, so their order is not part of the claim.
        let mut ran = counted.0.lock().unwrap().clone();
        ran.sort();
        assert_eq!(ran, ["notes board", "notes projects"]);
        let again = joined_in(&c, counted.clone(), reads("a")).await.unwrap();
        assert!(Arc::ptr_eq(&first, &again), "the kept join, not a new one");
        // Every view is cut from the kept join per request, so a narrower query is still right.
        let q = BoardQuery {
            q: "priority:urgent".into(),
            s: tasks::OPEN_ROWS.into(),
            ..Default::default()
        };
        assert_eq!(texts(&shown(&again, &Listed::default(), &q)), ["ship"]);
        let moved = joined_in(&c, counted.clone(), reads("b")).await.unwrap();
        assert!(!Arc::ptr_eq(&first, &moved), "a queue move joins again");
        assert_eq!(counted.0.lock().unwrap().len(), 2, "and runs no notes");
        // NEGATIVE CONTROL: a write clears the kept feed; the next request is answered at once and
        // reads `notes board` again behind it.
        let mut rx = crate::cache::tests::announced();
        feed.clear();
        let stale = joined_in(&c, counted.clone(), reads("b")).await.unwrap();
        assert!(
            Arc::ptr_eq(&stale, &moved),
            "a cleared read answers at once"
        );
        crate::cache::tests::landed(&mut rx, "t-board").await;
        assert_eq!(counted.0.lock().unwrap()[2..], ["notes board"]);
    }

    fn texts(v: &Value) -> Vec<&str> {
        v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["text"].as_str().unwrap())
            .collect()
    }

    #[test]
    fn a_scope_with_no_profile_is_refused_not_widened_to_every_project() {
        let q = |scope: &str| BoardQuery {
            scope: scope.into(),
            ..Default::default()
        };
        assert!(scope_ok(&q("garden")).is_err());
        assert!(scope_ok(&q("bnb/demo")).is_ok() && scope_ok(&q("")).is_ok());
    }

    #[test]
    fn the_rows_keep_the_tables_order_under_the_clis_tiers_line() {
        let f = fixture();
        // Every owner's rows: Board opens on mine, the human's, and these are the agent's.
        let every = BoardQuery {
            s: tasks::OPEN_ROWS.into(),
            ..Default::default()
        };
        let all = shown(&f, &Listed::default(), &every);
        // The agent sheet's order: Next up by rank, then Board. A closed row is on its own chip.
        assert_eq!(texts(&all), ["ship", "water", "tidy"]);
        let labels: Vec<&str> = all["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["label"].as_str().unwrap())
            .collect();
        assert_eq!(labels, ["NEXT UP (2)", "", "BOARD (1)"]);
        let done = shown(
            &f,
            &Listed::default(),
            &BoardQuery {
                s: "done".into(),
                ..Default::default()
            },
        );
        assert_eq!(done["rows"][0]["label"], "DONE 11-05 (1)");
        assert_eq!(done["rows"][0]["when"], "11-05  pr 63");
        assert_eq!(
            all["rows"][0]["owner"], "agent",
            "who does it, the sheet with no tag"
        );
        assert_eq!(all["today"], "2026-11-06");
        assert_eq!(all["table"]["total"], 4);
        assert!(
            all["tiers"].is_null(),
            "no tiers from notes, no line, never a 0"
        );
        let tiered = Feed {
            tiers: Some("Open 3 | Release epics 0 | Epic backlog 0".into()),
            ..f.clone()
        };
        assert_eq!(
            shown(&tiered, &Listed::default(), &every)["tiers"],
            "Open 3 | Release epics 0 | Epic backlog 0 | Filed today 0",
            "the CLI's words, as the feed carries them, and the day's filing"
        );
        assert!(all.get("sprints").is_none(), "Board shows rows only");
    }

    #[test]
    fn the_scope_narrows_before_the_view_and_a_query_narrows_the_chips() {
        let f = fixture();
        let q = BoardQuery {
            scope: "bnb/demo".into(),
            q: "priority:low".into(),
            s: tasks::OPEN_ROWS.into(),
            ..Default::default()
        };
        let one = shown(&f, &Listed::default(), &q);
        assert_eq!(texts(&one), ["tidy"]);
        assert_eq!(one["table"]["total"], 3, "the total is the scope's");
        assert_eq!(one["table"]["shown"], 1);
        let states = one["table"]["states"].as_array().unwrap();
        let done = states.iter().find(|c| c["name"] == "done").unwrap();
        assert_eq!(done["n"], 0, "the query narrows the chips");
    }

    #[test]
    fn the_tree_chip_sends_each_rows_depth_and_a_picked_sort_sends_none() {
        let mut f = fixture();
        f.rows[1].depth = 1;
        let q = |sort: &str| BoardQuery {
            s: tasks::TREE.into(),
            sort: sort.into(),
            ..Default::default()
        };
        let depth = |v: Value| -> Vec<u64> {
            let rows = v["rows"].as_array().unwrap().clone();
            rows.iter().map(|r| r["depth"].as_u64().unwrap()).collect()
        };
        assert_eq!(
            depth(shown(&f, &Listed::default(), &q("")))
                .iter()
                .sum::<u64>(),
            1
        );
        // NEGATIVE CONTROL: a sort the human picks reorders the rows, so no title steps in.
        assert_eq!(depth(shown(&f, &Listed::default(), &q("text"))), [0, 0, 0]);
    }

    #[test]
    fn the_board_pages_at_its_layout_size_and_a_later_page_names_its_section() {
        let per = layout::page_rows("board");
        let mut f = fixture();
        f.done.clear();
        f.rows = (0..per + 5)
            .map(|i| Row {
                wire: board_feed::Row {
                    rank: i as u64,
                    text: format!("row {i}"),
                    raw: format!("- [ ] row {i}"),
                    ..f.rows[1].wire.clone()
                },
                ..f.rows[1].clone()
            })
            .collect();
        let every = BoardQuery {
            s: tasks::OPEN_ROWS.into(),
            ..Default::default()
        };
        let one = shown(&f, &Listed::default(), &every);
        assert_eq!(texts(&one).len(), per);
        assert_eq!(one["table"]["pager"]["page"], 1);
        assert_eq!(one["table"]["shown"], per + 5, "the count is every page's");

        let q = BoardQuery {
            pg: "2".into(),
            s: tasks::OPEN_ROWS.into(),
            ..Default::default()
        };
        let two = shown(&f, &Listed::default(), &q);
        let rest: Vec<String> = (per..per + 5).map(|i| format!("row {i}")).collect();
        assert_eq!(texts(&two), rest);
        assert_eq!(two["table"]["pager"]["pages"], 2);
        let n = format!("NEXT UP ({})", per + 5);
        assert_eq!(two["rows"][0]["label"], n.as_str());
        assert_eq!(two["rows"][1]["label"], "");

        let small = shown(&fixture(), &Listed::default(), &q);
        assert!(small["table"].get("pager").is_none(), "one page is unpaged");
        assert_eq!(texts(&small).len(), 3);
    }

    /// The Board's Human number is Home's Needs you number: both come from one `Home`.
    #[test]
    fn the_human_chip_is_homes_needs_you_and_a_home_not_read_says_so() {
        let state = json!({
            "generated_epoch": 1_793_900_000,
            "sessions": [{"target": "lab/demo-agent-1:1", "bucket": "NEEDS", "asks": 0, "idle_min": 3,
                          "cwd": "/w/demo", "project": "demo",
                          "reason": "waiting on a prompt or permission"}],
        });
        let home = hub_core::home::build(Some(&state), None, None, None, 1_793_900_000);
        let waiting = home.waiting().count;
        assert!(waiting > 0);
        let f = fixture();
        let q = BoardQuery {
            s: hub_core::tasks::needs::ON_YOU.into(),
            ..Default::default()
        };
        let v = shown(&f, &needs_of(&Ok(Arc::new(home)), &f), &q);
        let chips = v["table"]["states"].as_array().unwrap();
        let human = chips.iter().find(|c| c["name"] == "human").unwrap();
        assert_eq!(human["n"], waiting);
        assert_eq!(v["rows"].as_array().unwrap().len(), waiting);
        let v = shown(&f, &needs_of(&Err("timed out".into()), &f), &q);
        assert!(v["rows"].as_array().unwrap().is_empty());
        assert!(
            v["errors"].to_string().contains("Needs you was not read"),
            "{v}"
        );
    }
}
