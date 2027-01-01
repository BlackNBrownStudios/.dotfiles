//! The Tasks tab: every task at every stage as one list (`hub_core::tasks::all`),
//! filtered and sorted here by `hub_core::table` so the page only draws. The three
//! stores keep their writers; this reads each through the cache that already holds it (the board
//! feed, the queue, the inbox review, fleet-dispatch's candidates), so it adds no read of its own.
//!
//! Each row carries `actions`: the names the pipeline gives its stage, the same ones the rail
//! serves, so a row shows what its stage allows wherever it is drawn.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use hub_core::flow::{backlog, items};
use hub_core::intake_review::{Line, Review};
use hub_core::layout;
use hub_core::queue::{self as hub_queue, pr_live, Candidate, Candidates, Item, QueueRow};

use crate::cache::ReadCache;
use hub_core::table::{self, View};
use hub_core::tasks::needs::Listed;
use hub_core::tasks::{self, Feed, Row, Sources};
use hub_core::view::{Part, Section};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{bad, ApiResult, Shared};

/// The table view, the keys the page keeps in its URL (`hub_core::table`).
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct TasksQuery {
    q: String,
    s: String,
    sort: String,
    dir: String,
    pg: String,
}

/// What the answer reads, each as its cache gave it.
struct Read<'a> {
    feed: &'a Feed,
    items: &'a [Item],
    inbox: &'a [Line],
    candidates: &'a [Candidate],
    /// The registry's actions by state id, none when it could not be read (`errors` says why).
    actions: &'a BTreeMap<String, Vec<String>>,
    /// Home's Needs you, the `human` chip's rows on the Tasks tab; Flow lists stages and has none.
    needs: &'a Listed,
    /// Why a part could not be read; the rest still shows.
    errors: Vec<String>,
    /// Epoch seconds of the local midnight: the done items shown are today's.
    midnight: i64,
}

/// The first chip of a table is the view it opens on. Here that keeps every task, not the Board's
/// human rows (`Row::in_default`, which a row with a stage widens), so it says so; the chip is
/// told apart by position, never by its name, so the page's reads do not change.
const FIRST_CHIP: &str = "every task";

/// What the first chip's hover says, in place of the Board's words for the human's own rows.
const FIRST_MEANS: &str = "every task at every stage, yours and the agents'";

/// A row as both lists send it: the task, its key, its WHEN words, its owner and its stage's
/// actions.
fn row_json(r: &Read, t: &Row) -> Value {
    let mut v = json!(t);
    v["key"] = json!(t.key());
    v["when"] = json!(t.when());
    v["state_word"] = json!(t.state_word());
    v["owner"] = json!(t.who());
    v["actions"] = json!(r.actions.get(&t.stage).cloned().unwrap_or_default());
    v
}

fn shown(r: &Read, q: &TasksQuery) -> Value {
    let mut rows = rows_of(r);
    rows.extend(r.needs.rows.iter().cloned());
    let view = View::new::<Row>(&q.q, &q.s, &q.sort, &q.dir);
    let (kept, mut table) =
        view.shown_page(&rows, q.pg.parse().unwrap_or(1), layout::page_rows("tasks"));
    table.states = r.needs.chips(table.states);
    if let Some(first) = table.states.first_mut() {
        first.state = FIRST_CHIP.into();
        first.means = Some(hub_core::display::Shown::note(FIRST_MEANS));
    }
    let uncounted = r.feed.uncounted().map(|e| e.full().to_string());
    let short = (r.needs.unread.as_ref()).map(|e| e.full().to_string());
    let errors: Vec<String> = (r.errors.iter().cloned())
        .chain(uncounted)
        .chain(short)
        .collect();
    let tree = view.chip_order::<Row>().is_some();
    let rows: Vec<Value> = kept
        .iter()
        .map(|t| {
            let mut v = row_json(r, t);
            v["depth"] = json!(if tree { t.depth } else { 0 });
            v
        })
        .collect();
    json!({
        "today": r.feed.day,
        "rows": rows,
        "errors": errors,
        "table": table,
    })
}

/// The three stores, each through the cache that already holds it, and the registry's actions.
/// A board that cannot be read is an error the Tasks tab refuses on, and Flow serves the other
/// sources' rows over `blank`, today's empty feed.
struct Got {
    feed: std::sync::Arc<Result<Feed, String>>,
    blank: Feed,
    items: Vec<Item>,
    inbox: std::sync::Arc<Review>,
    cands: Result<std::sync::Arc<Candidates>, String>,
    actions: BTreeMap<String, Vec<String>>,
    needs: Listed,
    errors: Vec<String>,
}

/// The registry's actions by state id. The registry is read from disk on each call, so off the
/// runtime's threads.
async fn actions() -> Result<BTreeMap<String, Vec<String>>, String> {
    let reg = tokio::task::spawn_blocking(hub_core::stage_switch::registry)
        .await
        .unwrap_or_else(|e| Err(e.to_string()))?;
    Ok((reg.states.into_iter())
        .filter(|st| !st.actions.is_empty())
        .map(|st| (st.id, st.actions))
        .collect())
}

impl Got {
    async fn read(s: &Shared) -> Got {
        let (feed, (items, items_err), inbox, cands) = tokio::join!(
            crate::board::kept(),
            s.queue.items(),
            s.inbox.gathered(),
            crate::queue::read_candidates()
        );
        let feed = feed.unwrap_or_else(|e| std::sync::Arc::new(Err(e)));
        let inbox_errors = inbox.errors.iter().map(|e| e.full().to_string());
        let mut errors: Vec<String> = items_err.into_iter().chain(inbox_errors).collect();
        if let Err(e) = feed.as_ref() {
            errors.push(format!("board: {e}"));
        }
        let cands = cands.map_err(|(_, e)| {
            errors.push(format!("candidates: {e}"));
            e
        });
        let actions = actions().await.unwrap_or_else(|e| {
            errors.push(e);
            Default::default()
        });
        Got {
            feed,
            blank: Feed {
                day: chrono::Local::now().format("%Y-%m-%d").to_string(),
                ..Feed::default()
            },
            items,
            inbox,
            cands,
            actions,
            needs: Listed::default(),
            errors,
        }
    }

    fn of(&self) -> Read<'_> {
        Read {
            feed: self.feed.as_ref().as_ref().unwrap_or(&self.blank),
            items: &self.items,
            inbox: &self.inbox.lines,
            candidates: self.cands.as_ref().map_or(&[], |c| c.rows.as_slice()),
            actions: &self.actions,
            needs: &self.needs,
            errors: self.errors.clone(),
            midnight: hub_core::text::local_day_start(chrono::Utc::now().timestamp()),
        }
    }
}

fn rows_of(r: &Read) -> Vec<Row> {
    tasks::all(&Sources {
        feed: r.feed,
        items: r.items,
        inbox: r.inbox,
        candidates: r.candidates,
        done_since: r.midnight,
    })
}

pub async fn get(State(s): State<Shared>, Query(q): Query<TasksQuery>) -> ApiResult<Json<Value>> {
    let (mut got, home) = tokio::join!(Got::read(&s), crate::home::home_read(&s));
    match got.feed.as_ref() {
        Ok(f) => got.needs = crate::board::needs_of(&home, f),
        Err(e) => return Err(bad(StatusCode::BAD_GATEWAY, e.clone())),
    }
    Ok(Json(shown(&got.of(), &q)))
}

/// The flow rail (hub_core::flow::Rail) over the live queue, fleet-bench's snapshot and the stage
/// registry with its holds (the inbox and backlog nodes read the kept board feed's two counts,
/// done the shipped count).
pub async fn rail(State(s): State<Shared>) -> ApiResult<Json<serde_json::Value>> {
    // The flow verdict's lines are drawn under the node each names, so the line reads it with the queue.
    // A queue node's count is its stage list's total (`tasks::queue_counts`, in the Rail), the
    // rows its table lists; done's, the inbox's and the backlog's are the bar's figures.
    let (mut queue, verdict, feed) = tokio::join!(
        s.queue.queue(),
        crate::queue::verdict(),
        crate::board::kept()
    );
    queue.verdict = Some(verdict);
    tokio::task::spawn_blocking(move || {
        let read = hub_core::pipeline::read();
        let stages = hub_core::stage_switch::Stages::read();
        let now = chrono::Utc::now().timestamp();
        // A queue stage with no count reads `-`, never another source's; done counts from the
        // queue, the inbox and the backlog from the board feed (`-` when it failed).
        let board = hub_core::flow::Board::of(feed.as_deref().ok().and_then(|f| f.as_ref().ok()));
        let merges = hub_core::flow::merge_queue::Queues::read();
        let line = hub_core::flow::Rail::build(Some(&queue), Some(&read), board, &stages, now)
            .with_merge_queue(merges, now);
        // The picked entry's figures, described once in hub-core (`flow::figures`) and drawn here by page.js.
        let figures: serde_json::Map<String, serde_json::Value> = line
            .walk()
            .iter()
            .map(|e| {
                let parts: Vec<_> = hub_core::flow::figures::head(&line, *e)
                    .into_iter()
                    .chain(hub_core::flow::figures::figures(*e, None))
                    .collect();
                (e.key().to_string(), serde_json::json!(parts))
            })
            .collect();
        // What Work lists under a state's panel, by state (`flow::figures::under`): the merge queue.
        let under: serde_json::Map<String, serde_json::Value> = (line.nodes.iter())
            .map(|n| (n.key.clone(), hub_core::flow::figures::under(n)))
            .filter(|(_, parts)| !parts.is_empty())
            .map(|(k, parts)| (k, serde_json::json!(parts)))
            .collect();
        // Stats' verdict lines with their Run now, described once (`flow::stats::verdict`).
        let said = hub_core::flow::stats::verdict(&line);
        serde_json::json!({ "line": line, "said": said, "figures": figures, "under": under, "grafana": hub_core::infra::grafana() })
    })
    .await
    .map(Json)
    .map_err(|e| bad(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))
}

/// Flow's view keys for a stage's table: the inbox's and the backlog's sit under their own URL
/// prefix (table.js `pre`), as the page draws them beside the state table.
fn prefix(stage: &str) -> &'static str {
    match stage {
        "inbox" => "i",
        "backlog" => "c",
        _ => "",
    }
}

/// One stage's table on Flow: the list under that stage's preset (`tasks::preset`) and the
/// search typed over it, sorted in the stage's own order (`in_order`) unless a column is picked,
/// narrowed by `only` (`narrow`) and paged (`paged`). `sel` is an item a link opens: its stage is
/// served. `all` and `stuck` count the tiles under the search; `needs_you` counts every queued item
/// an ask holds (`QueueRow::needs`), for the tab's badge. The backlog is sent as the page
/// `flow::backlog` describes over its rows and `cands`, the snapshot's head facts.
fn staged(
    r: &Read,
    queue: &[QueueRow],
    asked: &str,
    q: &HashMap<String, String>,
    cands: Result<&Candidates, &str>,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<Value> {
    let arg = |k: &str| q.get(k).map_or("", String::as_str);
    let by_slug: Slugs = (queue.iter().enumerate())
        .map(|(n, x)| (x.item.slug.as_str(), (n, x)))
        .collect();
    let sel_row = Some(arg("sel"))
        .filter(|s| !s.is_empty())
        .and_then(|s| by_slug.get(s))
        .map(|&(_, x)| x);
    let (stage, only) = match sel_row.map_or(asked, |x| tasks::stage_of(x.item)) {
        s if sel_row.is_some() => (s, ""),
        s => (s, arg("only")),
    };
    let today = r.feed.day.as_str();
    let base = tasks::preset(stage, today)?;
    let keys = table::Keys::of(q, prefix(stage));
    let mut rows = rows_of(r);
    tasks::with_queue(&mut rows, queue);
    in_order(&mut rows, stage, &by_slug);
    let typed = |p: &str| format!("{p} {}", keys.q);
    let view = View::new::<Row>(&typed(&base), "", keys.sort, keys.dir);
    let (mut kept, mut table) = view.summary(&rows);
    let all = kept.len();
    let stuck = kept.iter().filter(|t| t.stuck.is_some()).count();
    let only = narrow(&mut kept, stage, only);
    let sel = sel_row.map(|x| x.item.slug.as_str()).unwrap_or_default();
    paged(&mut kept, &mut table, &keys, stage, sel);
    let needs_you = queue.iter().filter(|x| x.needs()).count();
    let mut v = json!({
        "stage": stage,
        "preset": base,
        "today": today,
        "errors": r.errors,
        "all": all,
        "stuck": stuck,
        "only": only,
        "needs_you": needs_you,
        "sel": sel_row.map(|x| detail(r, x, now)),
    });
    if stage == "inbox" {
        v["page"] = json!([inbox_section(r, &kept, table, now.timestamp())]);
    } else if !put_table(&mut v, stage, &kept, table, only, cands, now) {
        return Some(v);
    }
    v["rows"] = json!(rows_out(r, &kept, &by_slug, now));
    Some(v)
}

/// Puts the backlog or a queue state's shared description on its answer. Queue states also
/// carry each item's view for the opened row and its actions.
fn put_table(
    v: &mut Value,
    stage: &str,
    kept: &[&Row],
    table: table::Summary,
    only: &str,
    cands: Result<&Candidates, &str>,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    match stage {
        "backlog" => {
            let local = now.with_timezone(&chrono::Local);
            v["page"] = json!([backlog::section(kept, Some(table), cands, local)]);
            false
        }
        _ => {
            let parts = vec![Part::table(items::table(kept, stage, Some(table), only))];
            v["page"] = json!([Section {
                id: "state",
                head: None,
                parts
            }]);
            true
        }
    }
}

fn inbox_section(r: &Read, kept: &[&Row], view: table::Summary, now: i64) -> Section {
    let lines = inbox_rows(r, kept);
    Section {
        id: "inbox",
        head: None,
        parts: vec![Part::table(hub_core::flow::inbox::table(
            &lines,
            Some(view),
            &Default::default(),
            now,
        ))],
    }
}

type InboxAt<'a> = (&'a str, &'a str, Option<&'a str>, &'a str);

fn inbox_index<'a>(r: &'a Read) -> HashMap<InboxAt<'a>, &'a Line> {
    r.inbox
        .iter()
        .map(|l| {
            (
                (
                    l.profile.as_str(),
                    l.from.as_str(),
                    l.owner.as_deref(),
                    l.raw_line.as_str(),
                ),
                l,
            )
        })
        .collect()
}

/// The waiting lines in the filtered task view, including their profile and sheet owner.
fn inbox_rows<'a>(r: &'a Read, kept: &[&Row]) -> Vec<&'a Line> {
    let lines = inbox_index(r);
    kept.iter()
        .filter_map(|t| {
            lines
                .get(&(
                    t.wire.profile.as_str(),
                    t.wire.project.as_deref().unwrap_or("outbox"),
                    t.wire.owner.as_deref(),
                    t.wire.raw.as_str(),
                ))
                .copied()
        })
        .collect()
}

/// The queue's rows by item slug, with each one's place in the queue.
type Slugs<'a> = HashMap<&'a str, (usize, &'a QueueRow<'a>)>;

/// A stage's own order: the rank for the backlog, else the queue's.
fn in_order(rows: &mut [Row], stage: &str, by_slug: &Slugs) {
    rows.sort_by_cached_key(|t| match stage {
        "backlog" => t.order.map_or(usize::MAX, |n| n as usize),
        _ => (t.queue_item.as_deref())
            .and_then(|s| by_slug.get(s))
            .map_or(usize::MAX, |&(n, _)| n),
    });
}

/// Narrows a stage's rows by `only`: running, on a PR, done and active to their stuck rows. Answers
/// the narrowing it applied.
fn narrow(kept: &mut Vec<&Row>, stage: &str, only: &str) -> &'static str {
    match only {
        "stuck" if matches!(stage, "running" | "review" | "done" | "active") => {
            kept.retain(|t| t.stuck.is_some());
            "stuck"
        }
        _ => "",
    }
}

/// Lays out a stage's summary as Flow draws it (the typed query only, no state chips) and keeps
/// the page asked for, at the size `layout` gives the stage: with no `pg`, the one holding `sel`.
fn paged(
    kept: &mut Vec<&Row>,
    table: &mut table::Summary,
    keys: &table::Keys<'_>,
    stage: &str,
    sel: &str,
) {
    table.q = keys.q.to_string();
    table.shown = kept.len();
    table.states.clear();
    table.legend = None;
    table.links = table::links(kept);
    let per = match stage {
        "inbox" => layout::page_rows("flow/inbox"),
        "backlog" => layout::page_rows("candidates"),
        _ => layout::page_rows(&format!("flow/{}", hub_core::flow::STATE_TABLE)),
    };
    let page = keys.pg.parse().unwrap_or_else(|_| {
        let pos =
            (kept.iter()).position(|t| !sel.is_empty() && t.queue_item.as_deref() == Some(sel));
        pos.map_or(1, |n| n / per + 1)
    });
    table::page(kept, table, page, per);
}

/// An item's opened view: its queue view and the rows it offers (`flow::items::actions`), which
/// `queue.js` draws as they come.
fn detail(r: &Read, x: &QueueRow, now: chrono::DateTime<chrono::Utc>) -> Value {
    let mut v = crate::queue::row_view(x, now);
    v["actions"] = json!(items::actions(r.actions, x.item));
    v
}

/// Each shown row as Flow draws it: the list's json plus `held` and `detail`, the record its opened
/// view draws (the item's queue view, or the inbox line with its kept answer).
fn rows_out(
    r: &Read,
    kept: &[&Row],
    by_slug: &Slugs,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<Value> {
    let lines = inbox_index(r);
    (kept.iter())
        .map(|t| {
            let mut v = row_json(r, t);
            v["held"] = json!(t.held());
            let item = t.queue_item.as_deref().and_then(|s| by_slug.get(s));
            if let Some(&(_, x)) = item {
                v["detail"] = detail(r, x, now);
            } else if t.stage == "inbox" {
                let from = t.wire.project.as_deref().unwrap_or("outbox");
                if let Some(l) = lines.get(&(
                    t.wire.profile.as_str(),
                    from,
                    t.wire.owner.as_deref(),
                    t.wire.raw.as_str(),
                )) {
                    v["detail"] = json!(l);
                    // The line as written, tags kept: what the File prompt starts from.
                    v["detail"]["written"] = json!(l.written());
                }
            }
            v
        })
        .collect()
}

/// The PR store's answer, kept a minute: a stale one is answered at once and read again behind
/// the request, a failed one is shown and read again, so a stage never waits on the store's
/// seconds-long read once it has been read (the `agent-web-seat` trip).
static PRS: ReadCache<Result<Arc<pr_live::Prs>, String>, 60> = ReadCache::new("pr-store");

/// The review items' PRs as the PR store has them now, off the async workers: None when no review
/// item names a PR.
async fn review_prs(items: &[Item]) -> Result<Option<Arc<pr_live::Prs>>, String> {
    if !pr_live::wanted(items) {
        return Ok(None);
    }
    kept_prs().await.map(Some)
}

/// The kept PR store answer, read whether or not a review item names a PR yet, so the warm fills
/// it at start and the first item to reach review is not the request that waits on it.
pub(crate) async fn kept_prs() -> Result<Arc<pr_live::Prs>, String> {
    let read = async {
        let r = crate::cache::off(|| pr_live::read_store(&hub_core::session_actions::System));
        let r = r.await.map_err(|e| format!("the read died: {e}"))?;
        Ok::<_, String>(r.map(Arc::new))
    };
    let kept = PRS.get_if((), read, Result::is_ok).await?;
    kept.as_ref().clone()
}

/// Whether a stage's table reads the PR store: an on-a-PR row's `ci` cell is its PR, and `active`
/// lists those rows too; another stage never waits on the store.
fn reads_prs(asked: &str) -> bool {
    ["review", "active"].contains(&asked)
}

/// One stage's table for Flow (`staged`), at its own path so the page keeps each stage's read
/// apart from the Tasks tab's (query.js keys a read by its path). The backlog adds the snapshot's
/// rows ranked, the inbox the triage panel's: its runner switch, the projects a line moves to, each
/// project inbox's switch and the kept answers still live.
pub async fn stage(
    State(s): State<Shared>,
    Path(asked): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult<Json<Value>> {
    let now = chrono::Utc::now();
    // The sessions are read from the fleet state on disk, so off the runtime's threads.
    let sessions = tokio::task::spawn_blocking(move || {
        hub_queue::sessions(&hub_core::boards::fleet_state(), now.timestamp())
    });
    let (got, recent, sessions) = tokio::join!(Got::read(&s), s.queue.recent(), sessions);
    // The rows list today's items; a link may name one finished on an earlier day, which `sel`
    // still opens, so the queue's rows are every item the kept list holds. Its failure is
    // `got.errors`' already (the same read).
    let items = recent.unwrap_or_default();
    let sel = q.get("sel").map(String::as_str);
    let review =
        (items.iter()).any(|i| i.state == hub_queue::State::Review && Some(i.slug.as_str()) == sel);
    let prs = if review || reads_prs(&asked) {
        review_prs(&items).await
    } else {
        Ok(None)
    };
    let queue = hub_queue::Queue {
        items,
        sessions: sessions.unwrap_or_default(),
        prs: prs.clone().ok().flatten(),
        ..Default::default()
    };
    let qrows = queue.rows(now);
    let mut r = got.of();
    if let Err(e) = prs {
        r.errors.push(format!("PR store: {e}"));
    }
    let cands = got.cands.as_deref().map_err(String::as_str);
    let mut v = staged(&r, &qrows, &asked, &q, cands, now)
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, format!("no stage {asked}")))?;
    if v["stage"] == "inbox" {
        let i = &got.inbox;
        let live: Vec<&str> = (i.lines.iter().filter(|l| !l.off))
            .filter_map(|l| l.hash.as_deref())
            .collect();
        let mut lead = json!(hub_core::flow::inbox::lead(i));
        let parts = v["page"][0]["parts"].as_array_mut().expect("inbox page");
        lead.as_array_mut().expect("parts").append(parts);
        v["page"][0]["parts"] = lead;
        v["live"] = json!(live);
        v["runner_on"] = json!(i.runner_on);
        v["projects"] = json!(i.projects);
        v["inboxes"] = json!(i.inboxes);
    }
    Ok(Json(v))
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_core::board_feed;
    use hub_core::queue::State;
    use std::collections::BTreeMap;

    fn query(q: &str, pg: &str) -> TasksQuery {
        TasksQuery {
            q: q.into(),
            pg: pg.into(),
            ..TasksQuery::default()
        }
    }

    fn answer(q: &TasksQuery) -> Value {
        answer_with(q, None)
    }

    /// The agent's row and the human's.
    fn two_rows() -> Vec<Row> {
        vec![
            Row::from(board_feed::Row {
                project: Some("dotfiles".into()),
                owner: Some("agent".into()),
                state: "open".into(),
                id: Some("ar-1".into()),
                text: "fix(x): one".into(),
                raw: "- [ ] one".into(),
                ..Default::default()
            }),
            Row::from(board_feed::Row {
                project: Some("dotfiles".into()),
                owner: Some("human".into()),
                state: "open".into(),
                id: Some("ar-2".into()),
                text: "fix(x): two".into(),
                raw: "- [ ] two".into(),
                ..Default::default()
            }),
        ]
    }

    fn answer_with(q: &TasksQuery, totals: Option<Value>) -> Value {
        let feed = Feed {
            totals: totals.map(|t| serde_json::from_value(t).unwrap()),
            rows: two_rows(),
            day: "2026-12-07".into(),
            ..Feed::default()
        };
        let items = [Item {
            slug: "s1".into(),
            state: State::Running,
            project: "dotfiles".into(),
            row_id: Some("dotfiles:ar-1".into()),
            ..Item::default()
        }];
        let inbox = [Line {
            profile: "home".into(),
            from: "outbox".into(),
            owner: None,
            raw_line: "a thought".into(),
            text: hub_core::display::Shown::note("a thought"),
            source: "capture".into(),
            since: None,
            held: None,
            hash: None,
            says: None,
            off: false,
            writer: None,
            trace: None,
            row: None,
        }];
        let actions: BTreeMap<String, Vec<String>> =
            BTreeMap::from([("running".to_string(), vec!["interrupt".to_string()])]);
        shown(
            &Read {
                feed: &feed,
                items: &items,
                inbox: &inbox,
                candidates: &[],
                actions: &actions,
                needs: &Listed::default(),
                errors: vec![],
                midnight: 0,
            },
            q,
        )
    }

    fn stages(v: &Value) -> Vec<String> {
        v["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["stage"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn the_first_chip_lists_every_task_at_every_stage_once() {
        let v = answer(&query("", ""));
        let mut got = stages(&v);
        got.sort();
        assert_eq!(got, ["backlog", "inbox", "running"], "{v}");
        assert_eq!(v["table"]["states"][0]["name"], FIRST_CHIP);
        assert!(
            v.get("count").is_none(),
            "the row count is the lit tile's, no sentence beside it: {v}"
        );
        assert_eq!(v["table"]["state"], "");
    }

    #[test]
    fn a_saved_view_on_a_chip_that_is_gone_opens_on_every_task() {
        let on = |state: &str| {
            answer(&TasksQuery {
                s: state.into(),
                ..TasksQuery::default()
            })
        };
        assert_eq!(on("all")["rows"], on("")["rows"]);
        // NEGATIVE CONTROL: a chip that stands does narrow.
        assert_ne!(on("done")["rows"], on("")["rows"]);
    }

    #[test]
    fn groups_no_record_counts_are_said_on_the_tab() {
        let errors = |board: Value| {
            let v = answer_with(&query("", ""), Some(json!({ "board": board })));
            v["errors"].clone()
        };
        assert_eq!(
            errors(json!({"why": "the record is 70 minutes old"})),
            json!(["the groups are not counted: the record is 70 minutes old"])
        );
        let sorted =
            json!({"next": 1, "planned": 0, "scheduled": 0, "stuck": 0, "started": 0, "off": 0});
        assert_eq!(errors(json!({ "sorted": sorted })), json!([]));
        assert_eq!(
            errors(json!({"sorted": {"working": 1}}))
                .as_array()
                .map(Vec::len),
            Some(1),
            "another build's groups are not counted"
        );
    }

    #[test]
    fn a_stage_term_keeps_that_stage_and_its_rows_carry_its_actions() {
        let v = answer(&query("stage:running", ""));
        assert_eq!(stages(&v), ["running"]);
        assert_eq!(v["rows"][0]["actions"], json!(["interrupt"]));
        assert_eq!(v["rows"][0]["key"], "ar-1");
        let none = answer(&query("stage:backlog", ""));
        assert_eq!(
            none["rows"][0]["actions"],
            json!([]),
            "no actions in the map"
        );
    }

    #[test]
    fn the_stage_and_source_are_facets() {
        let v = answer(&query("", ""));
        let facets: Vec<&str> = v["table"]["facets"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["key"].as_str())
            .collect();
        assert!(
            facets.contains(&"stage") && facets.contains(&"source"),
            "{facets:?}"
        );
    }

    fn at(t: &str) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::parse_from_rfc3339(t)
            .unwrap()
            .with_timezone(&chrono::Utc)
    }

    /// The queue `staged_answer` serves: one item in each state and an old done one.
    const STAGED_QUEUE: &str = concat!(
        r#"{"slug":"q1","state":"queued","project":"dotfiles","queued":"2026-12-07T09:00:00Z","task":"feat(b): up"}"#,
        "\n",
        r#"{"slug":"r1","state":"running","project":"dotfiles","started":"2026-12-07T10:00:00Z","task":"fix(d): run"}"#,
        "\n",
        r#"{"slug":"w1","state":"queued","tags":"ask:a1","hold":"ask:a1 (pending)","project":"playground","queued":"2026-12-07T11:00:00Z","task":"fix(c): ask"}"#,
        "\n",
        r#"{"slug":"p1","state":"review","project":"dotfiles","started":"2026-12-07T08:30:00Z","pr":"o/r#4","task":"fix(e): pr"}"#,
        "\n",
        r#"{"slug":"d1","state":"done","status":"ok","outcome":"landed","project":"dotfiles","finished":"2026-12-07T10:00:00Z","task":"fix(a): done"}"#,
        "\n",
        r#"{"slug":"old","state":"done","status":"ok","project":"dotfiles","finished":"2026-12-01T10:00:00Z","task":"fix(a): old"}"#,
    );

    /// An outbox line with a kept answer.
    fn thought() -> Line {
        Line {
            profile: "home".into(),
            from: "outbox".into(),
            owner: None,
            raw_line: "- a thought".into(),
            text: hub_core::display::Shown::note("a thought"),
            source: "capture".into(),
            since: None,
            held: None,
            hash: Some("h1".into()),
            says: Some(hub_core::display::Shown::note("file it")),
            off: false,
            writer: None,
            trace: None,
            row: None,
        }
    }

    #[test]
    fn inbox_details_keep_identical_words_in_their_profile_and_owner() {
        let scopes = [
            ("home", None),
            ("home", Some("human")),
            ("work", Some("human")),
            ("work", Some("agent")),
        ];
        let inbox: Vec<Line> = scopes
            .iter()
            .map(|(profile, owner)| Line {
                profile: (*profile).into(),
                owner: owner.map(str::to_string),
                ..thought()
            })
            .collect();
        let feed = Feed::default();
        let actions = BTreeMap::new();
        let r = Read {
            feed: &feed,
            items: &[],
            inbox: &inbox,
            candidates: &[],
            actions: &actions,
            needs: &Listed::default(),
            errors: vec![],
            midnight: 0,
        };
        let rows = rows_of(&r);
        let kept: Vec<&Row> = rows.iter().collect();
        let shown = rows_out(&r, &kept, &HashMap::new(), at("2026-12-07T12:00:00Z"));
        assert_eq!(shown.len(), scopes.len());
        for (shown, (profile, owner)) in shown.iter().zip(scopes) {
            assert_eq!(shown["detail"]["profile"], profile);
            assert_eq!(shown["detail"]["owner"], json!(owner));
            assert_eq!(shown["project"], json!(owner.map(|_| "outbox")));
        }
    }

    /// One item in each queue state (r1 running two hours with no session: stuck), an old done
    /// item a link may name, an agent and a human board row and an inbox line, served as `asked`.
    fn staged_answer(asked: &str, query: &[(&str, &str)]) -> Value {
        staged_over(STAGED_QUEUE, asked, query)
    }

    /// [`staged_answer`] over the queue `queue`.
    fn staged_over(queue: &str, asked: &str, query: &[(&str, &str)]) -> Value {
        let now = at("2026-12-07T12:00:00Z");
        let row = |id: &str, owner: &str| {
            Row::from(board_feed::Row {
                project: Some("dotfiles".into()),
                owner: Some(owner.into()),
                state: "open".into(),
                id: Some(id.into()),
                text: format!("fix(x): {id}"),
                raw: format!("- [ ] {id}"),
                ..Default::default()
            })
        };
        let feed = Feed {
            rows: vec![row("ar-1", "agent"), row("ar-2", "human")],
            day: "2026-12-07".into(),
            ..Feed::default()
        };
        let all = hub_queue::parse(queue);
        let today: Vec<Item> = all.iter().filter(|i| i.slug != "old").cloned().collect();
        let queue = hub_queue::Queue {
            items: all,
            sessions: Some(Default::default()),
            ..Default::default()
        };
        let qrows = queue.rows(now);
        let inbox = [thought()];
        let names = |n: &[&str]| n.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let actions = BTreeMap::from([("done".into(), names(&["item-reopen", "item-link"]))]);
        let r = Read {
            feed: &feed,
            items: &today,
            inbox: &inbox,
            candidates: &[],
            actions: &actions,
            needs: &Listed::default(),
            errors: vec![],
            midnight: hub_core::text::local_day_start(now.timestamp()),
        };
        let q: HashMap<String, String> = (query.iter())
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        staged(&r, &qrows, asked, &q, Err("unread"), now).expect("a stage")
    }

    fn items(v: &Value) -> Vec<&str> {
        (v["rows"].as_array().unwrap().iter())
            .filter_map(|r| r["item"].as_str())
            .collect()
    }

    #[test]
    fn each_stage_serves_its_presets_rows_with_the_queue_detail() {
        let v = staged_answer("queued", &[]);
        assert_eq!(
            (v["stage"].as_str(), v["preset"].as_str()),
            (Some("queued"), Some("stage:queued"))
        );
        assert_eq!(items(&v), ["q1"], "only what can start is up next");
        let held = staged_answer("held", &[]);
        assert_eq!(items(&held), ["w1"], "the row an ask holds is held");
        assert_eq!(
            v["rows"][0]["detail"]["slug"], "q1",
            "the item's queue view"
        );
        assert_eq!(v["needs_you"], 1, "w1 is held on ask a1");
        // NEGATIVE CONTROL: once the ask is answered its tag stays and its hold goes, so w1 is
        // plain up next and the badge counts nothing.
        let bare = STAGED_QUEUE.replace(r#""hold":"ask:a1 (pending)","#, "");
        let bare = staged_over(&bare, "queued", &[]);
        assert_eq!(bare["needs_you"], 0);
        assert_eq!(items(&bare), ["q1", "w1"]);
        assert_eq!(items(&staged_answer("review", &[])), ["p1"]);
        let done = staged_answer("done", &[]);
        assert_eq!(done["preset"], "stage:done closed:2026-12-07");
        assert_eq!(items(&done), ["d1"], "done lists what closed today");
        assert_eq!(
            done["rows"][0]["detail"]["actions"],
            json!(["item-link"]),
            "the opened item offers what flow::items::actions keeps: no reopen on an ok close"
        );
    }

    #[test]
    fn a_queue_state_sends_its_table_described_once_with_each_rows_item() {
        // flow::items describes it: up next leads with its start order and its rows drag; the
        // rows still carry each item's view for the opened row's detail.
        let qt = |v: &Value| v["page"][0]["parts"][0].clone();
        let up = staged_answer("queued", &[]);
        let t = qt(&up);
        assert_eq!(
            (t["kind"].as_str(), t["id"].as_str()),
            (Some("table"), Some("qt")),
            "{up}"
        );
        assert_eq!(t["cols"][0]["key"], "order");
        assert_eq!(t["rows"][0]["key"], "q1");
        assert_eq!(t["rows"][0]["drag"], true, "{t}");
        assert_eq!(
            (&t["view"]["total"], &t["view"]["shown"]),
            (&json!(8), &json!(1)),
            "the table's view is the bar's: every task row, one shown under up next"
        );
        assert!(
            up.get("table").is_none(),
            "the view is the table's, not a second copy"
        );
        assert_eq!(up["rows"][0]["detail"]["slug"], "q1");
        let run = qt(&staged_answer("running", &[]));
        assert!(
            run["rows"][0].get("drag").is_none(),
            "only up next drags: {run}"
        );
        let inbox = staged_answer("inbox", &[]);
        assert_eq!(inbox["page"][0]["parts"][0]["id"], "qi");
        assert!(
            inbox.get("table").is_none(),
            "the description owns the table"
        );
    }

    #[test]
    fn the_done_table_lists_every_close_and_its_rail_node_the_shipped_ones() {
        // A landed item, a close with no merge, a retried item with two runs and an old close: the
        // table lists every close today with its total on the `all` tile; the rail's done node is the shipped count the bar reads,
        // whatever the list's count (hub-core flow `a_queue_rail_count_is_its_stage_lists_total_and_the_snapshot_states_one_figure`).
        let queue = concat!(
            r#"{"slug":"d1","state":"done","status":"ok","outcome":"landed","project":"dotfiles","finished":"2026-12-07T10:00:00Z","task":"fix(a): landed"}"#,
            "\n",
            r#"{"slug":"d2","state":"done","status":"ok","outcome":"no-pr","project":"dotfiles","finished":"2026-12-07T10:30:00Z","task":"fix(a): no merge"}"#,
            "\n",
            r#"{"slug":"d3","state":"done","status":"fail","project":"dotfiles","finished":"2026-12-07T09:00:00Z","task":"fix(a): retried"}"#,
            "\n",
            r#"{"slug":"d3","state":"done","status":"ok","outcome":"landed","project":"dotfiles","finished":"2026-12-07T11:00:00Z","task":"fix(a): retried"}"#,
            "\n",
            r#"{"slug":"old","state":"done","status":"ok","project":"dotfiles","finished":"2026-12-01T10:00:00Z","task":"fix(a): old"}"#,
        );
        let done = staged_over(queue, "done", &[]);
        let listed = done["rows"].as_array().unwrap().len() as u64;
        assert_eq!(listed, 4, "d1, d2 and both runs of d3, not old: {done}");
        assert!(!items(&done).contains(&"old"), "{done}");
        assert_eq!(done["all"], listed, "the table's total is its rows");
    }

    #[test]
    fn active_lists_every_in_progress_row_and_its_total_is_the_stages_sum() {
        // Flow's active chip: one preset over the list, so its total is up next plus held
        // plus running plus on a PR, and the backlog, inbox and done stay out.
        let all = |v: &Value| v["all"].as_u64().unwrap();
        let active = staged_answer("active", &[]);
        let sum = all(&staged_answer("queued", &[]))
            + all(&staged_answer("held", &[]))
            + all(&staged_answer("running", &[]))
            + all(&staged_answer("review", &[]));
        assert_eq!((all(&active), sum), (4, 4), "{active}");
        let mut got = items(&active);
        got.sort_unstable();
        assert_eq!(got, ["p1", "q1", "r1", "w1"]);
        // The stuck tile narrows it as it does running's: r1 runs two hours with no session.
        assert_eq!(
            items(&staged_answer("active", &[("only", "stuck")])),
            ["r1"]
        );
    }

    #[test]
    fn an_unknown_stage_is_none() {
        let now = at("2026-12-07T12:00:00Z");
        let feed = Feed::default();
        let actions = BTreeMap::new();
        let r = Read {
            feed: &feed,
            items: &[],
            inbox: &[],
            candidates: &[],
            actions: &actions,
            needs: &Listed::default(),
            errors: vec![],
            midnight: 0,
        };
        assert!(staged(&r, &[], "nope", &HashMap::new(), Err("unread"), now).is_none());
    }

    #[test]
    fn running_counts_its_stuck_rows_and_only_narrows_to_them() {
        let v = staged_answer("running", &[]);
        assert_eq!(
            items(&v),
            ["r1"],
            "the running rows, the rail's running count"
        );
        assert_eq!((v["all"].as_u64(), v["stuck"].as_u64()), (Some(1), Some(1)));
        let stuck = staged_answer("running", &[("only", "stuck")]);
        assert_eq!(
            (items(&stuck), stuck["only"].as_str()),
            (vec!["r1"], Some("stuck"))
        );
        let queued = staged_answer("queued", &[("only", "stuck")]);
        assert_eq!(
            queued["only"].as_str(),
            Some(""),
            "no stuck tile on up next"
        );
    }

    #[test]
    fn a_linked_item_picks_its_stage_from_any_day() {
        let v = staged_answer("running", &[("sel", "w1")]);
        assert_eq!(
            (v["stage"].as_str(), v["only"].as_str()),
            (Some("held"), Some(""))
        );
        assert_eq!(v["sel"]["slug"], "w1");
        let old = staged_answer("queued", &[("sel", "old")]);
        assert_eq!(
            (old["stage"].as_str(), old["sel"]["slug"].as_str()),
            (Some("done"), Some("old"))
        );
        assert!(!items(&old).contains(&"old"), "done lists only today's");
    }

    #[test]
    fn the_backlog_and_inbox_read_their_own_keys_and_rows() {
        // The backlog is the page flow::backlog describes: its table's rows, each start cell
        // carrying the board row its verbs write.
        let table = |v: &Value| {
            let parts = v["page"][0]["parts"].as_array().unwrap().clone();
            parts.into_iter().find(|p| p["kind"] == "table").unwrap()
        };
        let b = staged_answer("backlog", &[("cq", "ar-2")]);
        assert_eq!(
            b["preset"],
            "stage:backlog owner:agent -state:started -state:off"
        );
        assert!(
            table(&b)["rows"].as_array().unwrap().is_empty(),
            "the human row is not the agent board"
        );
        let b = staged_answer("backlog", &[("q", "ar-2")]);
        let rows = table(&b)["rows"].as_array().unwrap().clone();
        assert_eq!(rows.len(), 1, "a plain q is the state table's");
        assert_eq!(rows[0]["cells"][2]["v"], "ar-1");
        assert_eq!(rows[0]["cells"][4]["ctl"]["board"]["raw"], "- [ ] ar-1");
        let i = staged_answer("inbox", &[("iq", "thought")]);
        assert_eq!(i["page"][0]["parts"][0]["view"]["q"], "thought");
        assert_eq!(
            i["rows"][0]["detail"]["hash"], "h1",
            "the line, its kept answer with it"
        );
        assert_eq!(i["rows"][0]["answer"]["text"], "file it");
    }
}
