//! The rows under the Projects tab: every project's rows (human sheet and agent board, open
//! under their sheet sections then the closed ones, and each profile's Focus, read-only),
//! and add, start, done, drop, move, edit and tag on the open ones, and reopen on a closed one.
//!
//! `notes` is the sheets' only writer. The read and the writes go through `hub_core::tasks`,
//! which the hub TUI uses too; a write passes the row's raw line to `notes ptask --exact`, so a
//! row edited since the page read it matches nothing, nothing is written, and the page shows
//! notes' error and re-reads.
//!
//! The rows are `hub_core::table`'s: this applies the view keys to the kept joined feed and sends
//! the summary beside them. The feed is three kept reads, `notes board` (`KEPT`), `notes projects
//! --stats` (`STATS`, the forecast's input) and the queue (`queue::Cache`), joined once per set of
//! reads (`JOINED`), so a request runs no CLI: the two `notes` reads took 1.7 s of every board
//! request on razer (agent-web P7d). A write through this server clears both `notes` reads
//! (`wrote`, `clear`), and a notes write or a queue move anywhere outdates them (the outbox and
//! queue events, `outdate`).

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use hub_core::layout;
use hub_core::projects::{self, Stats};
use hub_core::session_actions::{Fail, Runner, System, Watched};
use hub_core::table::{self, View};
use hub_core::tasks::{self, Feed, Row, Verb, Write};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Arc;

use crate::cache::{off, ReadCache, Same, ViewCache, EVENT_FLOOR, KEPT_VIEW_SECS};
use crate::queue::{Reads, ReadsKey};
use crate::{bad, failed, ApiResult, Shared};

/// The board feed Home and the cards draw, kept this long: `notes board` pushes no event, so this
/// bounds how stale it reads, and a write through this server clears it (`wrote`). Home read it
/// again on every sessions, asks and watch event, and on the lease holder it took 1.3 s of
/// Home's 2.9 s average refresh (2553 slow ones in 7 days, agent-web-bug-bash-1207).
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

/// The feed with its rows narrowed to the scope and the view, one page of them (`layout`'s
/// `board` size), and the controls that drew them. Each row carries the hub's words for it:
/// `label`, its section cell (`NEXT UP (10)` over a section's first row, and over a page's first
/// row so a later page still names its section, or every row's own section where a sort or the
/// tree chip reorders them), `when`, its queue state and forecast or its close day and PRs, and
/// `owner`, who does it (`Row::who`: its tag, else its sheet); `depth` is its place in the tree
/// while the tree chip keeps its own order, else 0. `rows` is the page and nothing else, so a
/// write's row index is into it.
/// `tiers` is the scope's agent board and epic counts, the words the hub's Board heading shows.
/// The release windows are Projects' Sprints inner tab's (`crate::sprints`), not the board's.
fn shown(f: &Feed, q: &BoardQuery) -> Value {
    let rows = f.board_rows(q.scope.split_once('/'));
    let view = View::new::<Row>(&q.q, &q.s, &q.sort, &q.dir);
    let (mut kept, mut table) = view.summary(&rows);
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
            v["actions"] = json!(r.actions());
            v
        })
        .collect();
    let count = tasks::count::words(&q.s, &table.states, table.shown);
    json!({
        "today": f.day,
        "projects": f.projects,
        "count": count,
        "rows": rows,
        "focus": f.focus,
        "errors": f.errors,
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
    let f = joined(s.queue.reads().await).await;
    let f = f.map_err(|e| bad(StatusCode::BAD_GATEWAY, e))?;
    off(move || shown(&f, &q))
        .await
        .map(Json)
        .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e))
}

/// One write as the page sends it: `verb` names which of the other fields count.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteBody {
    verb: String,
    profile: String,
    project: String,
    /// human or agent: the owner of the row it writes, or of the row it adds.
    owner: String,
    #[serde(default)]
    raw: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    priority: String,
    #[serde(default)]
    to: String,
    #[serde(default)]
    proof: String,
    #[serde(default)]
    unverified: String,
    #[serde(default)]
    why: String,
    #[serde(default)]
    dup: String,
    /// A move's destination project; blank keeps the row on its own sheet.
    #[serde(default)]
    dest: String,
    /// A tag write's words, space separated, `#` optional.
    #[serde(default)]
    add: String,
    #[serde(default)]
    remove: String,
    /// A move's open children: `drop`, or the id of the row they go under.
    #[serde(default)]
    children: String,
    /// An edit's words to add to the end of the text, instead of `text`.
    #[serde(default)]
    append: String,
    /// An edit's detail lines to add under the row, one per line.
    #[serde(default)]
    detail: String,
    /// A reopen's or an owner move's row id: each picks its row by its id, not its line.
    #[serde(default)]
    id: String,
}

fn words(s: &str) -> Vec<String> {
    s.split_whitespace().map(str::to_string).collect()
}

fn some(s: String) -> Option<String> {
    Some(s).filter(|s| !s.trim().is_empty())
}

const UNKNOWN_VERB: &str =
    "the verb is add, done, start, drop, move, promote, demote, edit, priority, tag, reopen or lane";

fn to_write(b: WriteBody) -> Result<Write, &'static str> {
    let verb = match b.verb.as_str() {
        "add" => Verb::Add {
            text: b.text,
            priority: if b.priority.is_empty() {
                agent_core::priority::row_default().into()
            } else {
                b.priority
            },
            to: some(b.to),
        },
        "done" => Verb::Done {
            raw: b.raw,
            proof: some(b.proof),
            unverified: some(b.unverified),
        },
        "start" => Verb::Start { raw: b.raw },
        "drop" => Verb::Drop {
            raw: b.raw,
            why: some(b.why),
            dup: some(b.dup),
        },
        "move" => Verb::Move {
            raw: b.raw,
            project: some(b.dest),
            to: some(b.to),
            children: some(b.children),
        },
        "promote" => Verb::Promote { raw: b.raw },
        "demote" => Verb::Demote { raw: b.raw },
        "edit" => Verb::Edit {
            raw: b.raw,
            text: some(b.text),
            append: some(b.append),
            detail: b.detail.lines().map(str::to_string).collect(),
        },
        "reopen" => Verb::Reopen {
            id: b.id,
            why: b.why,
        },
        "lane" => Verb::Lane { id: b.id },
        "priority" => tasks::set_priority(&b.raw, &b.priority).ok_or(tasks::NOT_A_PRIORITY)?,
        "tag" => Verb::Tag {
            raw: b.raw,
            add: words(&b.add),
            remove: words(&b.remove),
        },
        _ => return Err(UNKNOWN_VERB),
    };
    Ok(Write {
        profile: b.profile,
        project: b.project,
        owner: b.owner,
        verb,
    })
}

/// The audit line a board write records: the same one the hub TUI writes for it
/// (`tasks::Write::audit_entry`). None when the body is not a write.
pub fn audit_entry(
    actor: &str,
    fields: &serde_json::Map<String, serde_json::Value>,
) -> Option<hub_core::audit::Entry> {
    let b: WriteBody = serde_json::from_value(fields.clone().into()).ok()?;
    Some(to_write(b).ok()?.audit_entry(actor, "web"))
}

/// One board verb through `notes ptask`, answered `{out, target, row}`: notes' words, the row as
/// the page sent it, and for a tag the row as it is now (`tasks::tagged_row`, else null).
pub async fn write(
    State(s): State<Shared>,
    Json(b): Json<WriteBody>,
) -> ApiResult<Json<serde_json::Value>> {
    // The row the write names, as the page sent it: `notes ptask` prints words, not the row, so
    // this is what the answer can say about the record without a re-read.
    let target = json!({
        "verb": b.verb,
        "profile": b.profile,
        "project": b.project,
        "owner": b.owner,
        "raw": b.raw,
        "id": b.id,
    });
    let w = to_write(b).map_err(|m| bad(StatusCode::BAD_REQUEST, m))?;
    // A malformed write is the page's fault (400); one the CLI refused is the sheet's answer
    // (409); a CLI that could not run or ran out of time is the server's (`crate::failed`).
    tasks::argv(&w).map_err(|m| bad(StatusCode::BAD_REQUEST, m))?;
    let sent = w.clone();
    let out = tokio::task::spawn_blocking(move || {
        let watched = Watched::new(&System);
        tasks::apply(&watched, &w).map_err(|e| watched.failure(e))
    })
    .await
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|f| match f.kind {
        Fail::Failed => bad(StatusCode::CONFLICT, f.words().to_string()),
        _ => failed(f),
    })?;
    // A start, done or drop moves the queue too, so the re-read shows its word at once.
    s.queue.clear();
    // A tag or priority rewrites the row's raw, the address the page's next write on it sends:
    // its kept rows hold the old one until their re-read lands (`tasks::tagged_row`).
    let row = tasks::tagged_row(&sent, &out);
    Ok(Json(
        json!({ "out": out.trim(), "target": target, "row": row }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(json: &str) -> WriteBody {
        serde_json::from_str(json).unwrap()
    }

    fn fixture() -> Feed {
        let row = |project: &str, priority: &str, text: &str| Row {
            section_id: Some(if priority == "low" { "board" } else { "next" }.into()),
            rank: text.len() as u64,
            profile: "bnb".into(),
            project: Some(project.into()),
            owner: Some("agent".into()),
            state: "open".into(),
            priority: priority.into(),
            row_text: text.into(),
            raw_line: format!("- [ ] {text}"),
            ..Default::default()
        };
        Feed {
            day: "2026-11-06".into(),
            rows: vec![
                row("demo", "low", "tidy"),
                row("demo", "urgent", "ship"),
                row("garden", "high", "water"),
            ],
            done: vec![Row {
                state: "done".into(),
                section_id: Some("done".into()),
                closed: Some("2026-11-05".into()),
                prs: vec!["63".into()],
                ..row("demo", "high", "lint")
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

    /// P7d found `/api/board` ran both `notes` reads on every request, 1.7 s each on razer.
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
            s: "all".into(),
            ..Default::default()
        };
        assert_eq!(texts(&shown(&again, &q)), ["ship"]);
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
    fn the_scope_narrows_before_the_view_and_the_rows_keep_the_tables_order() {
        let f = fixture();
        // Every owner's rows: Board opens on mine, the human's, and these are the agent's.
        let every = BoardQuery {
            s: "all".into(),
            ..Default::default()
        };
        let all = shown(&f, &every);
        // The agent sheet's order: Next up by rank, Board, then the closed rows.
        assert_eq!(texts(&all), ["ship", "water", "tidy", "lint"]);
        let labels: Vec<&str> = all["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["label"].as_str().unwrap())
            .collect();
        assert_eq!(labels, ["NEXT UP (2)", "", "BOARD (1)", "DONE 11-05 (1)"]);
        assert_eq!(all["rows"][3]["when"], "11-05  pr 63");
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
            tiers: Some("Today 3 | Release epics 0 | Epic backlog 0".into()),
            ..f.clone()
        };
        assert_eq!(
            shown(&tiered, &every)["tiers"],
            "Today 3 | Release epics 0 | Epic backlog 0",
            "the CLI's words, as the feed carries them"
        );
        assert!(all.get("sprints").is_none(), "Board shows rows only");

        let q = BoardQuery {
            scope: "bnb/demo".into(),
            q: "priority:low".into(),
            s: "all".into(),
            ..Default::default()
        };
        let one = shown(&f, &q);
        assert_eq!(texts(&one), ["tidy"]);
        assert_eq!(one["table"]["total"], 3, "the total is the scope's");
        assert_eq!(one["table"]["shown"], 1);
        assert_eq!(one["table"]["states"][8]["name"], "urgent");
        assert_eq!(
            one["table"]["states"][8]["n"], 0,
            "the query narrows the chips"
        );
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
        assert_eq!(depth(shown(&f, &q(""))).iter().sum::<u64>(), 1);
        // NEGATIVE CONTROL: a sort the human picks reorders the rows, so no title steps in.
        assert_eq!(depth(shown(&f, &q("text"))), [0, 0, 0]);
    }

    #[test]
    fn the_board_pages_at_its_layout_size_and_a_later_page_names_its_section() {
        let per = layout::page_rows("board");
        let mut f = fixture();
        f.done.clear();
        f.rows = (0..per + 5)
            .map(|i| Row {
                rank: i as u64,
                row_text: format!("row {i}"),
                raw_line: format!("- [ ] row {i}"),
                ..f.rows[1].clone()
            })
            .collect();
        let every = BoardQuery {
            s: "all".into(),
            ..Default::default()
        };
        let one = shown(&f, &every);
        assert_eq!(texts(&one).len(), per);
        assert_eq!(one["table"]["pager"]["page"], 1);
        assert_eq!(one["table"]["shown"], per + 5, "the count is every page's");

        let q = BoardQuery {
            pg: "2".into(),
            s: "all".into(),
            ..Default::default()
        };
        let two = shown(&f, &q);
        let rest: Vec<String> = (per..per + 5).map(|i| format!("row {i}")).collect();
        assert_eq!(texts(&two), rest);
        assert_eq!(two["table"]["pager"]["pages"], 2);
        let n = format!("NEXT UP ({})", per + 5);
        assert_eq!(two["rows"][0]["label"], n.as_str());
        assert_eq!(two["rows"][1]["label"], "");

        let small = shown(&fixture(), &q);
        assert!(small["table"].get("pager").is_none(), "one page is unpaged");
        assert_eq!(texts(&small).len(), 4);
    }

    #[test]
    fn an_add_defaults_to_normal_and_blank_fields_are_absent() {
        let w = to_write(body(
            r#"{"verb":"add","profile":"bnb","project":"demo","owner":"human","text":"x","to":" "}"#,
        ))
        .unwrap();
        assert_eq!(
            w.verb,
            Verb::Add {
                text: "x".into(),
                priority: "normal".into(),
                to: None,
            }
        );
    }

    #[test]
    fn a_done_carries_its_raw_line_and_an_unknown_verb_is_refused() {
        let w = to_write(body(
            r#"{"verb":"done","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","proof":"pr:3"}"#,
        ))
        .unwrap();
        assert_eq!(
            tasks::argv(&w).unwrap()[5..],
            [
                "--owner",
                "agent",
                "--exact",
                "done",
                "--proof=pr:3",
                "--",
                "- [ ] a"
            ]
        );
        assert!(to_write(body(
            r#"{"verb":"sweep","profile":"bnb","project":"demo","owner":"human"}"#
        ))
        .is_err());
        assert!(
            to_write(body(
                r#"{"verb":"rm","profile":"bnb","project":"demo","owner":"human","raw":"- [ ] a"}"#
            ))
            .is_err(),
            "rm is gone: a row is dropped with a reason"
        );
    }

    #[test]
    fn a_drop_carries_its_reason() {
        let w = to_write(body(
            r#"{"verb":"drop","profile":"bnb","project":"demo","owner":"human","raw":"- [ ] a","why":"stale","dup":" "}"#,
        ))
        .unwrap();
        assert_eq!(
            tasks::argv(&w).unwrap()[5..],
            ["--exact", "drop", "--why=stale", "--", "- [ ] a"]
        );
    }

    #[test]
    fn a_move_names_its_dest_apart_from_the_rows_own_project() {
        let w = to_write(body(
            r#"{"verb":"move","profile":"bnb","project":"demo","owner":"human","raw":"- [ ] a","dest":"other","to":""}"#,
        ))
        .unwrap();
        assert_eq!(
            tasks::argv(&w).unwrap()[2..],
            [
                "demo",
                "--profile",
                "bnb",
                "--exact",
                "move",
                "--project",
                "other",
                "--",
                "- [ ] a"
            ]
        );
        let w = to_write(body(
            r#"{"verb":"edit","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","text":"b"}"#,
        ))
        .unwrap();
        assert_eq!(
            tasks::argv(&w).unwrap()[5..],
            ["--owner", "agent", "--exact", "edit", "--text=b", "--", "- [ ] a"]
        );
    }

    #[test]
    fn children_append_detail_and_a_reopen_by_id_reach_the_notes_flags() {
        let argv = |json: &str| tasks::argv(&to_write(body(json)).unwrap());
        assert_eq!(
            argv(r#"{"verb":"move","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","dest":"other","children":"drop"}"#).unwrap()[5..],
            ["--owner", "agent", "--exact", "move", "--project", "other", "--children", "drop", "--", "- [ ] a"]
        );
        assert_eq!(
            argv(r#"{"verb":"edit","profile":"bnb","project":"demo","owner":"human","raw":"- [ ] a","append":"more","detail":"why: x\n\nsee pr:2"}"#).unwrap()[5..],
            ["--exact", "edit", "--append=more", "--detail=why: x", "--detail=see pr:2", "--", "- [ ] a"]
        );
        assert_eq!(
            argv(r#"{"verb":"reopen","profile":"bnb","project":"demo","owner":"agent","id":"ar-9","why":"reverted"}"#).unwrap()[5..],
            ["--owner", "agent", "reopen", "--why=reverted", "--", "ar-9"]
        );
        assert!(
            argv(r#"{"verb":"reopen","profile":"bnb","project":"demo","owner":"agent","raw":"- [x] a","why":"reverted"}"#).is_err(),
            "a reopen names the id, not the line"
        );
        assert_eq!(
            argv(r#"{"verb":"lane","profile":"bnb","project":"demo","owner":"human","raw":"- [ ] a","id":"dm-4"}"#).unwrap()[5..],
            ["owner", "--", "dm-4", "agent"]
        );
        assert!(
            argv(r#"{"verb":"lane","profile":"bnb","project":"demo","owner":"agent","id":"dm-4"}"#)
                .is_err(),
            "a row on the agent board is on the AI lane already"
        );
    }

    #[test]
    fn a_priority_is_one_level_and_runs_as_a_tag_add() {
        let w = to_write(body(
            r#"{"verb":"priority","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","priority":"high"}"#,
        ))
        .unwrap();
        assert_eq!(
            tasks::argv(&w).unwrap()[5..],
            [
                "--owner",
                "agent",
                "--exact",
                "tag",
                "--add=high",
                "--",
                "- [ ] a"
            ]
        );
        let refused = to_write(body(
            r#"{"verb":"priority","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","priority":"medium"}"#,
        ));
        assert!(refused.is_err(), "a retired word is refused");
    }

    #[test]
    fn a_tag_splits_its_words_and_one_that_is_not_a_tag_is_refused() {
        let w = to_write(body(
            r##"{"verb":"tag","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","add":"#size/s  requested","remove":"ai"}"##,
        ))
        .unwrap();
        assert_eq!(
            tasks::argv(&w).unwrap()[5..],
            [
                "--owner",
                "agent",
                "--exact",
                "tag",
                "--add=size/s",
                "--add=requested",
                "--remove=ai",
                "--",
                "- [ ] a"
            ]
        );
        let w = to_write(body(
            r#"{"verb":"tag","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","add":"v0.2.0"}"#,
        ))
        .unwrap();
        assert!(tasks::argv(&w).is_err(), "a release is move's");
    }
}
