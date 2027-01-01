//! One task row across the whole flow: [`all`] reads the
//! three stores, each through the reader that owns it, and emits one [`Row`] per piece of work, so
//! a view is a filter of this one list. It is a read projection: the inbox, the sheets and the
//! queue keep their stores and writers.
//!
//! - an inbox line (`intake_review::Line`): stage `inbox`, keyed by its raw line
//! - a board row (`Feed::rows`, `Feed::done`): stage `backlog`, or `done` once closed
//! - a queue item: its state is the stage (`queued`, `running`, `waiting`, `review`, `done`), joined
//!   onto the board row its `Item::board_row` names, else a row of its own keyed by its slug
//!
//! The stage ids are the pipeline's state ids (a test reads the fixture); a board row with a live
//! item takes the item's stage, so it is drawn once. The task key is [`Row::key`].
//! A done item with no board row and no `finished:` stamp has no day to say it finished today, so it
//! is left out.

use agent_core::board_feed;
use std::collections::HashMap;

use super::{Feed, Row};
use crate::display::Shown;
use crate::intake_review::Line;
use crate::queue::{Candidate, Item, State};
use agent_core::board_count::{row_key, OFF_BOARD, STARTED};

/// The label vocabulary of a task, one name each, as a query key (`stage:running`): the columns
/// `tasks::Row` answers that name a label. Any other tag stays `tag:<x>`.
pub const LABELS: [&str; 12] = [
    "project", "owner", "stage", "type", "area", "priority", "tier", "size", "epic", "source",
    "worker", "account",
];

/// What [`all`] reads, each as its own reader gave it.
#[derive(Clone, Copy, Debug)]
pub struct Sources<'a> {
    /// The board: open rows in `rows`, closed ones in `done`.
    pub feed: &'a Feed,
    /// Every queue item, any state.
    pub items: &'a [Item],
    /// The waiting inbox lines.
    pub inbox: &'a [Line],
    /// The ranked candidates, which give a board row its why, verdict and blocks.
    pub candidates: &'a [Candidate],
    /// Epoch seconds: a done item with no board row older than this is left out (the Flow tab's
    /// `done today`); a done item that has a closed row in the feed always joins it.
    pub done_since: i64,
}

/// The stage of a task a queue item works: up next is the items that can start now, and one
/// something keeps from starting is held (`Item::held_by`).
pub fn stage_of(i: &Item) -> &'static str {
    match i.state {
        State::Queued if i.held_by().is_some() => HELD,
        State::Queued => "queued",
        State::Running => "running",
        State::Review => "review",
        State::Done => "done",
    }
}

/// The row-state word an item's stage gives a row that has no board line.
fn state_of(state: State) -> &'static str {
    match state {
        State::Running => "doing",
        State::Done => "done",
        _ => "open",
    }
}

/// Each row's item: its live one when it has one (the earliest state in the store's order), else
/// a done one that finished last.
fn by_row(items: &[Item]) -> HashMap<(String, String), &Item> {
    let mut by: HashMap<(String, String), &Item> = HashMap::new();
    for i in items {
        let Some((p, id)) = i.board_row() else {
            continue;
        };
        let k = row_key(p, id);
        let better = match by.get(&k) {
            None => true,
            Some(cur) => match (cur.state == State::Done, i.state == State::Done) {
                (true, false) => true,
                (false, true) => false,
                (true, true) => i.finished > cur.finished,
                (false, false) => i.state < cur.state,
            },
        };
        if better {
            by.insert(k, i);
        }
    }
    by
}

fn put_item(r: &mut Row, i: &Item) {
    r.queue_item = Some(i.slug.clone());
    if r.wire.tags.is_empty() {
        // An item with no board row keeps its tags on the item (`tags:night`), not on a line.
        r.wire.tags = i.tag_list().map(str::to_string).collect();
    }
    r.session = i.session.clone().filter(|s| !s.is_empty());
    r.pr = i.pr.clone().filter(|s| !s.is_empty());
    r.started = i.started.clone().filter(|s| !s.is_empty());
    r.account = i.account.clone().filter(|s| !s.is_empty());
    r.source = i.source().map(str::to_string);
    r.plan = i.plan_label.as_ref().map(|p| p.full().to_string());
    r.cost = i.cost();
    r.unproven = i.unproven();
    r.lands = i.lands_word(chrono::Utc::now().timestamp());
    if let Some((label, url)) = i.pr_link() {
        r.pr_ref = Some(label);
        r.pr_url = url;
    }
    if i.state == State::Done {
        r.finished = i.finished_at().map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%dT%H:%M")
                .to_string()
        });
        r.status = Some(
            i.status
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or("ok".into()),
        );
    }
}

/// A closed row's item is attached for its facts only; a live item also sets the stage.
fn join_row(mut r: Row, by: &HashMap<(String, String), &Item>) -> Row {
    let done = r.wire.state == "done";
    r.stage = if done { "done" } else { "backlog" }.into();
    let key = match (r.wire.project.as_deref(), r.wire.id.as_deref()) {
        (Some(p), Some(id)) => row_key(p, id),
        _ => return r,
    };
    if let Some(i) = by.get(&key) {
        let live = i.state != State::Done;
        if live || done {
            put_item(&mut r, i);
        }
        if live {
            r.stage = stage_of(i).into();
        }
    }
    r
}

/// A board row's candidate facts, joined on (project, key) without case; a row a live item
/// works is no candidate any more, so its stage's facts are the item's.
fn put_candidate(r: &mut Row, cands: &HashMap<(String, String), &Candidate>) {
    if r.stage != "backlog" {
        return;
    }
    let (Some(p), Some(id)) = (r.wire.project.as_deref(), r.wire.id.as_deref()) else {
        return;
    };
    if let Some(c) = cands.get(&row_key(p, id)) {
        ranked(r, c);
    }
}

/// A candidate as the board row it ranks, for a reader that has the snapshot and no feed (the hub
/// TUI's backlog fold).
pub fn candidate_row(c: &Candidate) -> Row {
    let mut r = Row {
        wire: board_feed::Row {
            profile: c.profile.clone(),
            project: Some(c.project.clone()).filter(|p| !p.is_empty()),
            owner: Some(c.owner.clone()).filter(|o| !o.is_empty()),
            id: Some(c.key.clone()).filter(|k| !k.is_empty()),
            priority: c.priority.clone(),
            raw: c.raw_line.clone(),
            state: "open".into(),
            ..Default::default()
        },
        title: Shown::title(&c.title()),
        stage: "backlog".into(),
        ..Row::default()
    };
    ranked(&mut r, c);
    r
}

/// What a candidate adds to its row: why it ranks there, the verdict, its blocks, its rank and how
/// it would start.
fn ranked(r: &mut Row, c: &Candidate) {
    r.why = (!c.why.is_empty()).then(|| c.why.clone());
    r.verdict = Some(c.verdict.clone()).filter(|s| !s.is_empty());
    r.blocked = c.blocked.clone();
    r.order = Some(c.rank as u64);
    r.start = Some(c.start_label())
        .filter(|s| !s.is_empty())
        .map(|s| Shown::chip(&s));
}

/// A queue item with no line on the board, as a row of its own. A row id it names (`row:`) is kept
/// as the row's `id` when the feed does not list that row, so its key stays the row's.
fn item_row(i: &Item, profiles: &HashMap<String, String>) -> Row {
    let mut r = Row {
        wire: board_feed::Row {
            profile: profiles
                .get(&i.project.to_lowercase())
                .cloned()
                .unwrap_or_default(),
            project: Some(i.project.clone()).filter(|p| !p.is_empty()),
            owner: Some("agent".into()),
            // The item's own type, else the one its task led with (`fix(hub): ...`).
            r#type: i
                .kind
                .clone()
                .filter(|k| !k.is_empty())
                .or_else(|| crate::text::clean(&i.item_text).kind),
            area: i.area.clone(),
            state: state_of(i.state).into(),
            priority: i.priority.clone(),
            size: i.size.clone(),
            id: i.board_row().map(|(_, id)| id.to_string()),
            text: i.item_text.clone(),
            // The day it finished, local as the feed's `today`: what `done`'s preset matches.
            closed: i.finished_at().filter(|_| i.state == State::Done).map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d")
                    .to_string()
            }),
            ..Default::default()
        },
        stage: stage_of(i).into(),
        title: Shown::name(&i.title()),
        ..Row::default()
    };
    put_item(&mut r, i);
    r
}

fn line_row(l: &Line) -> Row {
    let day = l
        .since
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|t| t.format("%Y-%m-%d").to_string());
    Row {
        wire: board_feed::Row {
            profile: l.profile.clone(),
            project: l.owner.as_ref().map(|_| l.from.clone()),
            owner: l.owner.clone(),
            state: "open".into(),
            text: l.text.full().to_string(),
            raw: l.raw_line.clone(),
            since: day,
            ..Default::default()
        },
        stage: "inbox".into(),
        source: Some(l.source.to_string()),
        hold: l.held.clone(),
        answer: l.says.clone(),
        title: Shown::title(l.text.full()),
        ..Row::default()
    }
}

/// Every task at every stage as one [`Row`]: the inbox lines, then the board's open rows, then its
/// closed rows, then the items no board row holds. A board row and the item that works it are one
/// row, drawn once.
pub fn all(src: &Sources) -> Vec<Row> {
    let by = by_row(src.items);
    let profiles: HashMap<String, String> = src
        .feed
        .projects
        .iter()
        .map(|p| (p.project.to_lowercase(), p.profile.clone()))
        .collect();
    let cands: HashMap<(String, String), &Candidate> = src
        .candidates
        .iter()
        .map(|c| (row_key(&c.project, &c.key), c))
        .collect();
    let mut rows: Vec<Row> = src.inbox.iter().map(line_row).collect();
    let mut held: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
    for r in src.feed.rows.iter().chain(&src.feed.done) {
        if let (Some(p), Some(id)) = (r.wire.project.as_deref(), r.wire.id.as_deref()) {
            held.insert(row_key(p, id));
        }
        let mut row = join_row(r.clone(), &by);
        put_candidate(&mut row, &cands);
        rows.push(row);
    }
    for i in src.items {
        // An item of a board row is that row's: drawn on its line when the feed has it, else once,
        // by the item `by_row` keeps (the row's live item, else its last done one).
        if let Some((p, id)) = i.board_row() {
            let k = row_key(p, id);
            if held.contains(&k) || by.get(&k).is_some_and(|b| b.slug != i.slug) {
                continue;
            }
        }
        if i.state == State::Done
            && i.finished_at()
                .is_none_or(|t| t.timestamp() < src.done_since)
        {
            continue;
        }
        rows.push(item_row(i, &profiles));
    }
    rows
}

/// Every finished item as a row of its own, one per run: a failed attempt and its retry, a phase
/// of a plan and an item whose board row is still open each list, and one with no finish stamp
/// too. [`all`] draws a board row and its item once, so it cannot list the attempts Log > Work
/// does.
pub fn finished(items: &[Item]) -> Vec<Row> {
    let profiles = HashMap::new();
    items
        .iter()
        .filter(|i| i.state == State::Done)
        .map(|i| item_row(i, &profiles))
        .collect()
}

/// The pipeline states that list tasks, each with a [`preset`], plus `active`, the work in
/// progress across them ([`ACTIVE`]): Flow's chip for it is no pipeline state, so no rail node
/// reads its count.
pub const PRESET_STAGES: [&str; 8] = [
    "inbox", "backlog", "queued", HELD, "running", "review", "done", "active",
];

/// The queued items that cannot start yet, a stage of their own beside `queued`.
const HELD: &str = "held";

/// The stages that are work in progress: up next, held, running and on a PR. The `active`
/// preset lists them together, a repeated key being an OR (`table`).
pub const ACTIVE: [&str; 4] = ["queued", HELD, "running", "review"];

/// The states whose rail count is one figure every surface reads, never their table's total: done
/// (`Queue::done_today`) and the inbox and the agent board (the board feed's two counts,
/// `flow::Board`), so [`stage_counts`] leaves them out (`flow::Ctx::sourced`).
pub const SOURCED: [&str; 3] = ["inbox", "backlog", "done"];

/// The query a stage's list is: Flow's table for that state reads `/api/tasks/<stage>`, the rail
/// counts it ([`stage_counts`], the [`SOURCED`] states aside), and the same words typed on the Tasks tab list the same rows.
/// The backlog is the agent board's (dispatch's candidates); done is what closed on `today`, the
/// feed's local day. None for an id that is no stage.
pub fn preset(stage: &str, today: &str) -> Option<String> {
    Some(match stage {
        // The agent rows with no queue item, one that cannot start yet included; never one its
        // sheet marks as worked with no live item behind it.
        "backlog" => format!("stage:backlog owner:agent -state:{STARTED} -state:{OFF_BOARD}"),
        "done" => format!("stage:done closed:{today}"),
        "active" => ACTIVE.map(|s| format!("stage:{s}")).join(" "),
        s if PRESET_STAGES.contains(&s) => format!("stage:{s}"),
        _ => return None,
    })
}

/// Each queue stage's count, its [`preset`]'s rows on the list's first chip: the rail's numbers,
/// so a count and the list it opens never disagree. Done, the inbox and the backlog read the one
/// figure every surface shows (`flow::Ctx::sourced`), while their lists move after it, so they
/// have none here.
pub fn stage_counts(rows: &[Row], today: &str) -> std::collections::BTreeMap<String, u64> {
    use crate::table::View;
    PRESET_STAGES
        .iter()
        .filter(|s| !SOURCED.contains(s))
        .filter_map(|s| {
            let q = preset(s, today)?;
            let n = View::new::<Row>(&q, "", "", "").apply(rows).len();
            Some((s.to_string(), n as u64))
        })
        .collect()
}

/// The rail's queue-state counts ([`stage_counts`]) over the queue's items alone: a queue stage's
/// rows are its live items, one per board row (`by_row`), whether or not the feed carries the row,
/// and an inbox line, a candidate or a done item moves none of them. So every surface that holds
/// the queue (the bar's chain, the hub, agent-web) counts the list agent-web's Flow table shows
/// (ar-12766).
pub fn queue_counts(items: &[Item]) -> std::collections::BTreeMap<String, u64> {
    let rows = all(&Sources {
        feed: &Feed::default(),
        items,
        inbox: &[],
        candidates: &[],
        done_since: i64::MAX,
    });
    stage_counts(&rows, "")
}

/// An item row's queue facts, joined on the item's slug: its start place, its minutes in state
/// and running, what it waits on, its own session's CI word, and the stuck word when it is stuck.
/// The words are `QueueRow`'s own, so the two never say it differently.
pub fn with_queue(rows: &mut [Row], queue: &[crate::queue::QueueRow]) {
    let by: HashMap<&str, &crate::queue::QueueRow> =
        queue.iter().map(|q| (q.item.slug.as_str(), q)).collect();
    for r in rows {
        if let Some(q) = r.queue_item.as_deref().and_then(|s| by.get(s)) {
            put_queue(r, q);
        }
    }
}

/// A queue row as its task row, for a reader that has the queue and no board feed (the hub TUI's
/// items table, `flow::items`).
pub fn queue_row(q: &crate::queue::QueueRow) -> Row {
    let mut r = item_row(q.item, &HashMap::new());
    put_queue(&mut r, q);
    r
}

fn put_queue(r: &mut Row, q: &crate::queue::QueueRow) {
    r.order = q.start.map(|n| n as u64);
    r.r#in = q.timing.in_state;
    r.run = q.timing.run;
    r.hold = q.hold().map(|h| Shown::note(&h));
    r.ci = q.ci();
    r.stuck = q.stuck().then(|| q.state_word().to_string());
    r.stuck_why = q
        .stuck()
        .then(|| q.state_why())
        .flatten()
        .map(|w| Shown::note(&w));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::fixture::item;
    use crate::table::{Row as _, View};

    const MIDNIGHT: &str = "2026-12-07T00:00:00Z";

    fn midnight() -> i64 {
        chrono::DateTime::parse_from_rfc3339(MIDNIGHT)
            .unwrap()
            .timestamp()
    }

    fn board(id: &str, state: &str) -> Row {
        Row::from(board_feed::Row {
            profile: "bnb".into(),
            project: Some("dotfiles".into()),
            owner: Some("agent".into()),
            state: state.into(),
            id: Some(id.into()),
            text: format!("fix(x): {id}"),
            raw: format!("- [ ] {id}"),
            ..Default::default()
        })
    }

    fn line(raw: &str) -> Line {
        Line {
            profile: "home".into(),
            from: "outbox".into(),
            owner: None,
            raw_line: raw.into(),
            text: Shown::note(raw),
            source: "capture".into(),
            since: Some(midnight()),
            held: None,
            hash: None,
            says: None,
            off: false,
            writer: None,
            trace: None,
            row: None,
        }
    }

    fn feed(rows: Vec<Row>, done: Vec<Row>) -> Feed {
        Feed {
            rows,
            done,
            projects: vec![super::super::Project {
                profile: "bnb".into(),
                project: "dotfiles".into(),
                ..Default::default()
            }],
            ..Feed::default()
        }
    }

    fn run(feed: &Feed, items: &[Item], inbox: &[Line], cands: &[Candidate]) -> Vec<Row> {
        all(&Sources {
            feed,
            items,
            inbox,
            candidates: cands,
            done_since: midnight(),
        })
    }

    fn stage<'a>(rows: &'a [Row], key: &str) -> &'a Row {
        let mut hit = rows.iter().filter(|r| r.key() == key);
        let r = hit.next().unwrap_or_else(|| panic!("no row {key}"));
        assert!(hit.next().is_none(), "{key} is drawn twice");
        r
    }

    #[test]
    fn a_board_row_with_a_live_item_is_one_row_at_the_items_stage() {
        let f = feed(vec![board("ar-1", "open")], vec![]);
        let mut i = item("s1", State::Running)
            .project("dotfiles")
            .row("dotfiles:ar-1")
            .text("task s1");
        i.session = Some("lab:s1".into());
        i.pr = Some("12".into());
        i.account = Some("bnb".into());
        i.from = Some("board:dotfiles:ar-1".into());
        let rows = run(&f, &[i], &[], &[]);
        assert_eq!(rows.len(), 1, "the row and its item are one task");
        let r = &rows[0];
        assert_eq!((r.stage.as_str(), r.key().as_str()), ("running", "ar-1"));
        assert_eq!(r.queue_item.as_deref(), Some("s1"));
        assert_eq!(r.session.as_deref(), Some("lab:s1"));
        assert_eq!(r.pr.as_deref(), Some("12"));
        assert_eq!(r.account.as_deref(), Some("bnb"));
        assert_eq!(r.source.as_deref(), Some("board"));
        assert_eq!(r.who(), "agent", "the board's labels stay");
    }

    #[test]
    fn each_queue_state_is_its_stage_and_started_rows_without_an_item_stay_backlog() {
        let f = feed(
            vec![
                board("ar-1", "open"),
                board("ar-2", "doing"),
                board("ar-3", "open"),
                board("ar-4", "open"),
                board("ar-5", "open"),
            ],
            vec![],
        );
        let items = [
            item("a", State::Queued)
                .project("dotfiles")
                .row("dotfiles:ar-3")
                .text("task a"),
            item("b", State::Running)
                .project("dotfiles")
                .row("dotfiles:ar-4")
                .text("task b"),
            item("c", State::Review)
                .project("dotfiles")
                .row("dotfiles:ar-5")
                .text("task c"),
        ];
        let rows = run(&f, &items, &[], &[]);
        let at = |k| stage(&rows, k).stage.as_str();
        assert_eq!(at("ar-1"), "backlog");
        assert_eq!(at("ar-2"), "backlog", "started by hand, no item");
        assert_eq!(at("ar-3"), "queued");
        assert_eq!(at("ar-4"), "running");
        assert_eq!(at("ar-5"), "review");
    }

    #[test]
    fn a_closed_row_is_done_and_takes_its_done_items_facts() {
        let mut closed = board("ar-9", "done");
        closed.wire.closed = Some("2026-12-06".into());
        let f = feed(vec![], vec![closed]);
        let mut d = item("old", State::Done)
            .project("dotfiles")
            .row("dotfiles:ar-9")
            .text("task old");
        d.pr = Some("77".into());
        d.finished = Some("2026-12-06T10:00:00Z".into());
        let rows = run(&f, &[d], &[], &[]);
        assert_eq!(rows.len(), 1, "a finished item is its row's history");
        assert_eq!(stage(&rows, "ar-9").stage, "done");
        assert_eq!(stage(&rows, "ar-9").pr.as_deref(), Some("77"));
    }

    #[test]
    fn an_open_row_whose_item_finished_is_backlog_again_with_no_item() {
        let f = feed(vec![board("ar-1", "open")], vec![]);
        let mut d = item("failed", State::Done)
            .project("dotfiles")
            .row("dotfiles:ar-1")
            .text("task failed");
        d.finished = Some("2026-12-07T09:00:00Z".into());
        let rows = run(&f, &[d], &[], &[]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].stage, "backlog");
        assert_eq!(rows[0].queue_item, None);
    }

    /// nc-160, read back: the item's `row:` (what `agent-queue link` writes) draws it on its task,
    /// and a human row handed to the agent (`notes ptask owner <id> agent`) is in the AI backlog.
    #[test]
    fn an_item_wired_to_its_task_and_a_task_sent_to_the_ai_lane_read_back() {
        let mut human = board("hm-1", "open");
        human.wire.owner = Some("human".into());

        let backlog = |rows: &[Row]| -> Vec<String> {
            let q = preset("backlog", "2026-12-07").unwrap();
            View::new::<Row>(&q, "", "", "")
                .apply(rows)
                .iter()
                .map(|r| r.key())
                .collect()
        };
        let solo = item("solo", State::Running)
            .project("dotfiles")
            .text("task solo");
        let before = run(
            &feed(vec![human.clone(), board("ar-2", "open")], vec![]),
            std::slice::from_ref(&solo),
            &[],
            &[],
        );
        assert_eq!(
            stage(&before, "solo").stage,
            "running",
            "no row: its own task"
        );
        assert_eq!(stage(&before, "ar-2").queue_item, None);
        assert_eq!(backlog(&before), ["ar-2"], "a human row is not the AI's");

        let wired = Item {
            row_id: Some("dotfiles:ar-2".into()),
            ..solo
        };
        let sent = Row {
            wire: board_feed::Row {
                owner: Some("agent".into()),
                ..human.wire
            },
            ..human
        };
        let after = run(
            &feed(vec![sent, board("ar-2", "open")], vec![]),
            &[wired],
            &[],
            &[],
        );
        assert!(
            after.iter().all(|r| r.key() != "solo"),
            "drawn once, on its task"
        );
        let task = stage(&after, "ar-2");
        assert_eq!(
            (task.queue_item.as_deref(), task.stage.as_str()),
            (Some("solo"), "running")
        );
        assert_eq!(stage(&after, "hm-1").who(), "agent");
        assert_eq!(
            backlog(&after),
            ["hm-1"],
            "the moved row waits in the AI backlog"
        );
    }

    #[test]
    fn an_item_with_no_row_is_a_row_of_its_own_keyed_by_its_slug() {
        let f = feed(vec![], vec![]);
        let mut running = item("solo", State::Running)
            .project("dotfiles")
            .text("task solo");
        running.kind = Some("fix".into());
        running.area = Some("ci".into());
        running.priority = "high".into();
        let rows = run(&f, &[running], &[], &[]);
        let r = stage(&rows, "solo");
        assert_eq!(r.stage, "running");
        assert_eq!((r.wire.state.as_str(), r.who()), ("doing", "agent"));
        assert_eq!(
            r.wire.profile, "bnb",
            "the profile its project is listed under"
        );
        assert_eq!(
            (
                r.wire.r#type.as_deref(),
                r.wire.area.as_deref(),
                r.wire.priority.as_str()
            ),
            (Some("fix"), Some("ci"), "high")
        );
        assert_eq!(r.wire.id, None);
    }

    #[test]
    fn a_done_item_with_no_row_is_listed_only_when_it_finished_today() {
        let f = feed(vec![], vec![]);
        let mut today = item("today", State::Done)
            .project("dotfiles")
            .text("task today");
        today.finished = Some("2026-12-07T08:00:00Z".into());
        let mut old = item("old", State::Done)
            .project("dotfiles")
            .text("task old");
        old.finished = Some("2026-12-05T08:00:00Z".into());
        let rows = run(&f, &[today, old], &[], &[]);
        assert_eq!(rows.len(), 1);
        assert_eq!(stage(&rows, "today").stage, "done");
    }

    #[test]
    fn a_done_item_carries_the_facts_log_work_draws_and_its_window_keeps_it() {
        use crate::worklog::Window;
        let f = feed(vec![], vec![]);
        let mut i = item("shipped", State::Done)
            .project("dotfiles")
            .text("task shipped");
        i.item_text = "fix(hub): the jump arc".into();
        i.finished = Some("2026-12-03T08:30:00Z".into());
        i.status = Some("failed".into());
        i.plan_label = Some(crate::display::Shown::sub("a-plan P2"));
        i.cost_usd = Some(1.5);
        i.pr = Some("Kblack0610-lab/.dotfiles#12, #13".into());
        let all_done = all(&Sources {
            feed: &f,
            items: &[i],
            inbox: &[],
            candidates: &[],
            done_since: 0,
        });
        let r = stage(&all_done, "shipped");
        assert_eq!(
            r.wire.r#type.as_deref(),
            Some("fix"),
            "the type its task led with"
        );
        assert_eq!(r.status.as_deref(), Some("failed"));
        assert_eq!(r.plan.as_deref(), Some("a-plan P2"));
        assert_eq!(r.cost, Some(1.5));
        assert_eq!(r.pr_ref.as_deref(), Some(".dotfiles#12 +1"));
        assert_eq!(
            r.pr_url.as_deref(),
            Some("https://github.com/Kblack0610-lab/.dotfiles/pull/12")
        );
        let day = r.done_at().expect("a finished item says when");
        assert_eq!(day.len(), "2026-12-03T08:30".len());
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
        assert!(Window::parse("", today).keeps_at(true, Some("2026-12-04T00:00")));
        assert!(!Window::parse("", today).keeps_at(true, Some("2026-12-01T00:00")));
        assert!(Window::parse("30d", today).keeps_at(true, Some("2026-12-01T00:00")));
        let view = View::new::<Row>("stage:done owner:agent status:failed", "", "", "");
        assert_eq!(view.apply(&all_done).len(), 1);
    }

    #[test]
    fn finished_lists_every_run_of_a_row_even_an_open_one_and_one_with_no_stamp() {
        let mut bad = item("bad", State::Done)
            .project("dotfiles")
            .row("dotfiles:ar-7")
            .text("task bad");
        bad.status = Some("failed".into());
        bad.finished = Some("2026-12-07T01:00:00Z".into());
        let mut retry = item("retry", State::Done)
            .project("dotfiles")
            .row("dotfiles:ar-7")
            .text("task retry");
        retry.finished = Some("2026-12-07T05:00:00Z".into());
        let timeless = item("timeless", State::Done)
            .project("dotfiles")
            .text("task timeless");
        let live = item("live", State::Running)
            .project("dotfiles")
            .row("dotfiles:ar-7")
            .text("task live");
        let rows = finished(&[bad, retry, timeless, live]);
        let ids: Vec<_> = rows
            .iter()
            .filter_map(|r| r.queue_item.as_deref())
            .collect();
        assert_eq!(ids, ["bad", "retry", "timeless"], "no live item, no merge");
        assert!(rows.iter().all(|r| r.stage == "done"));
        assert_eq!(rows[2].done_at(), None);
    }

    #[test]
    fn an_item_whose_row_left_the_feed_keeps_the_rows_id_once() {
        let f = feed(vec![], vec![]);
        let mut a = item("a", State::Done)
            .project("dotfiles")
            .row("dotfiles:ar-7")
            .text("task a");
        a.finished = Some("2026-12-07T01:00:00Z".into());
        let mut b = item("b", State::Done)
            .project("dotfiles")
            .row("dotfiles:ar-7")
            .text("task b");
        b.finished = Some("2026-12-07T05:00:00Z".into());
        let rows = run(&f, &[a, b], &[], &[]);
        assert_eq!(rows.len(), 1, "one task, not one per run");
        assert_eq!(
            stage(&rows, "ar-7").queue_item.as_deref(),
            Some("b"),
            "the last run"
        );
    }

    #[test]
    fn an_inbox_line_is_a_row_keyed_by_its_raw_line() {
        let f = feed(vec![], vec![]);
        let mut l = line("- fix the thing");
        l.from = "dotfiles".into();
        l.owner = Some("human".into());
        let rows = run(&f, &[], &[l, line("- from the outbox")], &[]);
        let a = stage(&rows, "dotfiles:- fix the thing");
        assert_eq!(a.stage, "inbox");
        assert_eq!(a.wire.profile, "home");
        assert_eq!(a.wire.project.as_deref(), Some("dotfiles"));
        assert_eq!(a.who(), "human");
        assert_eq!(a.source.as_deref(), Some("capture"));
        assert_eq!(a.wire.since.as_deref(), Some("2026-12-07"));
        assert_eq!(stage(&rows, "outbox:- from the outbox").wire.project, None);
    }

    #[test]
    fn one_line_waiting_in_two_inboxes_is_two_tasks() {
        let f = feed(vec![], vec![]);
        let mut a = line("- check CI");
        a.from = "dotfiles".into();
        a.owner = Some("human".into());
        let mut b = line("- check CI");
        b.from = "game".into();
        b.owner = Some("human".into());
        let rows = run(&f, &[], &[a, b], &[]);
        let keys: std::collections::BTreeSet<String> = rows.iter().map(Row::key).collect();
        assert_eq!(keys.len(), 2);
    }

    #[test]
    fn only_a_backlog_row_carries_candidate_facts() {
        let f = feed(vec![board("ar-1", "open")], vec![]);
        let c = Candidate {
            project: "dotfiles".into(),
            key: "ar-1".into(),
            why: crate::display::Shown::note("stale"),
            ..Candidate::default()
        };
        let running = [item("a", State::Running)
            .project("dotfiles")
            .row("dotfiles:ar-1")
            .text("task a")];
        let rows = run(&f, &running, &[], std::slice::from_ref(&c));
        assert_eq!(rows[0].why, None, "a candidate snapshot may lag the queue");
    }

    #[test]
    fn a_backlog_row_carries_its_candidates_why_verdict_and_blocks() {
        let f = feed(vec![board("ar-1", "open"), board("ar-2", "open")], vec![]);
        let c = Candidate {
            project: "Dotfiles".into(),
            key: "ar-1".into(),
            why: crate::display::Shown::note("due today"),
            verdict: "pick".into(),
            blocked: vec![crate::display::Shown::note("no worker covers trader")],
            ..Candidate::default()
        };
        let rows = run(&f, &[], &[], &[c]);
        let r = stage(&rows, "ar-1");
        assert_eq!(r.why.as_ref().map(Shown::text), Some("due today"));
        assert_eq!(r.verdict.as_deref(), Some("pick"));
        assert_eq!(r.blocked, [Shown::note("no worker covers trader")]);
        assert_eq!(stage(&rows, "ar-2").why, None);
    }

    #[test]
    fn a_stage_query_on_the_one_list_keeps_that_stages_rows() {
        let f = feed(vec![board("ar-1", "open"), board("ar-2", "open")], vec![]);
        let items = [item("a", State::Running)
            .project("dotfiles")
            .row("dotfiles:ar-2")
            .text("task a")];
        let rows = run(&f, &items, &[line("- x")], &[]);
        let v = View::new::<Row>("stage:running", "", "", "");
        let keys: Vec<String> = v.apply(&rows).iter().map(|r| r.key()).collect();
        assert_eq!(keys, ["ar-2"]);
        let v = View::new::<Row>("stage:inbox", "", "", "");
        assert_eq!(v.apply(&rows).len(), 1);
    }

    #[test]
    fn every_stage_is_a_flow_state_and_every_label_a_query_key() {
        let reg = agent_core::stages::fixture();
        let ids: Vec<&str> = reg.states.iter().map(|s| s.id.as_str()).collect();
        let f = feed(
            vec![board("ar-1", "open"), board("ar-2", "open")],
            vec![board("ar-3", "done")],
        );
        let items = [
            item("q", State::Queued).project("dotfiles").text("task q"),
            item("r", State::Running)
                .project("dotfiles")
                .row("dotfiles:ar-2")
                .text("task r"),
            item("v", State::Review).project("dotfiles").text("task v"),
            {
                let mut d = item("d", State::Done).project("dotfiles").text("task d");
                d.finished = Some("2026-12-07T08:00:00Z".into());
                d
            },
        ];
        let rows = run(&f, &items, &[line("- x")], &[]);
        for r in &rows {
            assert!(
                ids.contains(&r.stage.as_str()),
                "{} is no flow state",
                r.stage
            );
        }
        let seen: std::collections::BTreeSet<&str> =
            rows.iter().map(|r| r.stage.as_str()).collect();
        assert_eq!(
            seen.len(),
            ids.len(),
            "{seen:?} against {ids:?}: a state has no row"
        );
        for l in LABELS {
            assert!(Row::COLUMNS.contains(&l), "{l} is no query key");
        }
    }

    #[test]
    fn a_stage_count_is_the_queues_count_of_that_state() {
        let f = feed(vec![board("ar-1", "open")], vec![]);
        let items = [
            item("a", State::Running)
                .project("dotfiles")
                .row("dotfiles:ar-1")
                .text("task a"),
            item("b", State::Running).project("dotfiles").text("task b"),
            item("c", State::Queued).project("dotfiles").text("task c"),
        ];
        let rows = run(&f, &items, &[], &[]);
        for (state, stage) in [(State::Running, "running"), (State::Queued, "queued")] {
            let in_queue = items.iter().filter(|i| i.state == state).count();
            let in_list = rows.iter().filter(|r| r.stage == stage).count();
            assert_eq!(in_list, in_queue, "{stage}");
        }
    }
}
