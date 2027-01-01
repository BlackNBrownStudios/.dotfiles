//! The rows `needs` ranks, one reader per kind: the asks, sessions and sheet rows that wait on
//! the human, then the conditions. Each reads the `Ctx` `needs` builds once and
//! pushes in the order the stable sort relies on.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{
    ask_need, day_start, has_decision, held_item, item_row, machine_can_answer, needs_the_human,
    no_ask_of_its_own, pr_item_failed, short, str_of, tmux_name, worked_rows, Kind, Need, NeedKind,
    Score, NIGHT_WINDOW_SECS,
};
use crate::boards;
use crate::display::Shown;
use crate::fleet::ts;
use crate::infra::Infra;
use crate::queue::{Item, State};
use crate::tasks::Feed;

/// What `needs` reads once: the state's clock, its session rows, plan progress and live queue items.
pub(super) struct Ctx<'a> {
    now: Option<i64>,
    sessions: Vec<&'a Value>,
    phases: HashMap<String, boards::Phases>,
    items: Vec<&'a Item>,
    /// The agent board rows not started that wait on each ask, by ask id (`rows_by_ask`).
    ask_rows: HashMap<String, u64>,
}

/// How many agent board rows wait on each ask, by its id lowercased, since the feed lowercases a
/// row's tags and an ask id is mixed case (`fleet/src/ask/board.rs` `gates_of`). Dispatch puts a
/// row behind `#ask/<id>` in the human group with reason `ask` and the ask ids in `on`,
/// comma-joined; a started row has no such group, so these are the rows an answer would let start.
pub(super) fn rows_by_ask(board: Option<&Feed>) -> HashMap<String, u64> {
    let mut out = HashMap::new();
    let groups = board
        .map_or(&[][..], |f| f.rows.as_slice())
        .iter()
        .filter_map(|r| r.wire.group.as_ref());
    for g in groups.filter(|g| g.reason == "ask") {
        for id in g.on.split(", ").filter(|id| !id.is_empty()) {
            *out.entry(id.to_lowercase()).or_insert(0) += 1;
        }
    }
    out
}

/// What the rows read so far already stand for, so one decision is one row: the tmux names of the
/// sessions shown, the slugs of the queue items a pending ask stands for (by its live owner, its
/// `task` or its hold, `held_item`), and the board rows
/// (`<project>:<id>`) a live item works (`worked_rows`) plus an ask's own task.
pub(super) struct Claimed {
    shown: HashSet<String>,
    asked: HashSet<String>,
    worked: HashSet<String>,
}

impl Claimed {
    /// What nothing has read yet: the items' worked rows.
    pub(super) fn new(items: &[&Item]) -> Claimed {
        Claimed {
            shown: HashSet::new(),
            asked: HashSet::new(),
            worked: worked_rows(items),
        }
    }

    /// Marks the board row item `i` works as worked.
    fn work(&mut self, i: Option<&Item>) {
        self.worked.extend(i.and_then(item_row).map(String::from));
    }
}

impl<'a> Ctx<'a> {
    /// The state's clock and rows with the queue's items and the board's rows per ask.
    pub(super) fn new(state: &'a Value, items: Vec<&'a Item>, board: Option<&Feed>) -> Ctx<'a> {
        Ctx {
            now: state["generated_epoch"].as_i64(),
            sessions: state["sessions"]
                .as_array()
                .map(|a| a.iter().collect())
                .unwrap_or_default(),
            phases: boards::phases(state),
            items,
            ask_rows: rows_by_ask(board),
        }
    }

    /// The queue items, for the callers that claim one.
    pub(super) fn items(&self) -> &[&'a Item] {
        &self.items
    }

    /// Whole minutes from `since` to the state's clock, 0 when either is unknown.
    fn age_min(&self, since: Option<i64>) -> i64 {
        self.now.zip(since).map_or(0, |(n, s)| (n - s).max(0) / 60)
    }

    /// The unchecked phases of the session at `target`.
    fn left(&self, target: Option<&str>) -> u64 {
        target
            .and_then(|t| self.phases.get(t))
            .map_or(0, |p| p.total.saturating_sub(p.done))
    }

    /// The live queue item whose session is tmux session `name`.
    fn item_of(&self, name: &str) -> Option<&'a Item> {
        self.items.iter().copied().find(|i| {
            matches!(i.state, State::Running | State::Review)
                && i.session.as_deref().is_some_and(|s| tmux_name(s) == name)
        })
    }

    /// The item in review whose `merge_ask:` names ask `id`. It is the ask's item for the row's
    /// link and its security fix, never for what the ask holds, so it pages no more than before.
    fn merge_item(&self, id: &str) -> Option<&'a Item> {
        let names = |i: &&Item| i.state == State::Review && i.merge_ask() == Some(id);
        self.items
            .iter()
            .copied()
            .filter(|_| !id.is_empty())
            .find(names)
    }

    /// What ask `id` holds beside its session and item: the idle epic it blocks, the board rows
    /// waiting on it, and whether its item works a security row.
    fn hold_work(&self, state: &Value, id: &str, item: Option<&Item>, score: &mut Score) {
        let mut idle = state["epic_holds"].as_array().into_iter().flatten();
        if let Some(h) = idle.find(|h| str_of(h, "ask") == id) {
            score.holding_epic(str_of(h, "epic"), h["idle_h"].as_u64().unwrap_or(0));
        }
        score.rows = self.ask_rows.get(&id.to_lowercase()).copied().unwrap_or(0);
        score.security = item.is_some_and(Item::works_security_row);
    }

    /// Queued items whose `after:` names this one, whether or not another slug there holds them too:
    /// what this item holds up (`agent-queue dependents` lists only the ones its close releases).
    fn dependents(&self, slug: Option<&str>) -> u64 {
        slug.map_or(0, |slug| {
            self.items
                .iter()
                .filter(|i| i.state == State::Queued && i.after_slugs().any(|s| s == slug))
                .count() as u64
        })
    }
}

/// The Stopped rows of `state["stopped"]`: dispatch stopped, first of all.
pub(super) fn stopped_needs(state: &Value) -> Vec<Need> {
    let rows = state["stopped"].as_array().into_iter().flatten();
    rows.map(|st| Need {
        queue_item: None,
        kind: Kind::Stopped,
        need: NeedKind::Stopped,
        rank: 0,
        ask: None,
        project: String::new(),
        text: Shown::note(&short(str_of(st, "line"))),
        id: format!("stopped:{}", str_of(st, "runner")),
        target: None,
        since: st["since"].as_i64(),
        recommend: None,
        score: None,
    })
    .collect()
}

/// The rows of the pending asks: each one stands for its session and its queue item.
pub(super) fn ask_needs(ctx: &Ctx, state: &Value, claimed: &mut Claimed) -> Vec<Need> {
    let mut out = Vec::new();
    for a in state["asks"].as_array().into_iter().flatten() {
        // Only the asking session owns an ask: its row is the one whose session_id is the ask's
        // claude_session. The tmux name is no fallback, since a name outlives its session (a
        // reboot) and a later session reuses it; an ask with no live owner blocks no session.
        let owner = str_of(a, "claude_session");
        let row = ctx
            .sessions
            .iter()
            .find(|s| !owner.is_empty() && str_of(s, "session_id") == owner);
        let target = row.map(|s| str_of(s, "target").to_string());
        let session = row.map_or("", |s| tmux_name(str_of(s, "target")));
        // a machine's wait lists no row, so it never stands for a dialog open in its session
        let hides_dialog = a["machine_wait"] == true && row.is_some_and(|s| boards::at_dialog(s));
        if !session.is_empty() && !hides_dialog {
            claimed.shown.insert(session.to_string());
        }
        let since = a["created"].as_i64();
        // An ask's `task` is its queue item's slug, which for an item promoted from the board
        // is the row's id.
        let task = str_of(a, "task");
        if !task.is_empty() {
            claimed
                .worked
                .insert(format!("{}:{task}", str_of(a, "project")));
        }
        // Its queue item: the live owner's, else the one its `task` names, else the queued one it
        // holds (`held_item`), so an ask whose owner died still stands for it: one decision, one row.
        let by_task = ctx.items.iter().copied().find(|i| i.slug == task);
        claimed.work(by_task);
        let ask_id = str_of(a, "id");
        let item = ctx
            .item_of(session)
            .or(by_task)
            .or_else(|| held_item(&ctx.items, a, &claimed.asked));
        // Dispatch's merge approval has no owner or task: its item names it (`merge_item`).
        let merged = item.or_else(|| ctx.merge_item(ask_id));
        claimed.asked.extend(merged.map(|i| i.slug.clone()));
        let mut score = Score::new(
            !machine_can_answer(str_of(a, "kind"), str_of(a, "judge")),
            target.is_some(),
            ctx.left(target.as_deref()),
            ctx.dependents(item.map(|i| i.slug.as_str())),
            ctx.age_min(since),
        );
        ctx.hold_work(state, ask_id, merged, &mut score);
        out.extend(has_decision(a).then(|| ask_need(a, merged, target, since, score)));
    }
    out
}

/// The rows of the sessions that wait for the human and no ask shown already stands for.
pub(super) fn session_needs(ctx: &Ctx, claimed: &mut Claimed) -> Vec<Need> {
    let mut out = Vec::new();
    for s in &ctx.sessions {
        let target = str_of(s, "target");
        let name = tmux_name(target);
        if str_of(s, "bucket") != "NEEDS" || no_ask_of_its_own(s) || claimed.shown.contains(name) {
            continue;
        }
        claimed.shown.insert(name.to_string());
        let item = ctx.item_of(name);
        let since = ctx.now.zip(s["idle_min"].as_i64()).map(|(g, m)| g - m * 60);
        out.push(Need {
            queue_item: item.map(|i| i.slug.clone()),
            kind: Kind::Session,
            need: NeedKind::of_dialog(str_of(s, "dialog")),
            rank: 0,
            ask: None,
            project: item.map_or_else(|| str_of(s, "project").to_string(), |i| i.project.clone()),
            text: Shown::note(&short(
                &item.map_or_else(|| str_of(s, "reason").to_string(), |i| i.title()),
            )),
            id: target.into(),
            target: Some(target.into()),
            since,
            recommend: None,
            score: Some(Score::new(
                true,
                true,
                ctx.left(Some(target)),
                ctx.dependents(item.map(|i| i.slug.as_str())),
                ctx.age_min(since),
            )),
        });
    }
    out
}

/// The rows of the human-sheet to-dos no live item already works.
pub(super) fn sheet_needs(ctx: &Ctx, board: Option<&Feed>, claimed: &Claimed) -> Vec<Need> {
    let mut out = Vec::new();
    let rows = board.map_or(&[][..], |f| f.rows.as_slice());
    for r in rows.iter().filter(|r| needs_the_human(r)) {
        let project = r.wire.project.clone().unwrap_or_default();
        if r.wire
            .id
            .as_ref()
            .is_some_and(|id| claimed.worked.contains(&format!("{project}:{id}")))
        {
            continue;
        }
        let since = r.wire.since.as_deref().and_then(day_start);
        let mut score = Score::new(true, false, 0, 0, ctx.age_min(since));
        score.priority = Some(r.wire.priority.clone());
        out.push(Need {
            queue_item: None,
            kind: Kind::Sheet,
            need: NeedKind::Todo,
            rank: 0,
            ask: None,
            project,
            text: Shown::note(&short(&r.wire.text)),
            id: r.wire.id.clone().unwrap_or_else(|| short(&r.wire.text)),
            target: None,
            since,
            recommend: None,
            score: Some(score),
        });
    }
    out
}

/// A condition row of `kind`: no project, no score, `text` kept short.
fn condition(kind: Kind, id: String, text: String, since: Option<i64>) -> Need {
    Need {
        queue_item: None,
        kind,
        need: NeedKind::of_condition(kind),
        rank: 0,
        ask: None,
        project: String::new(),
        text: Shown::note(&short(&text)),
        id,
        target: None,
        since,
        recommend: None,
        score: None,
    }
}

/// The condition rows of the runners stopped at their daily budget.
pub(super) fn budget_needs(state: &Value) -> Vec<Need> {
    let rows = state["budget"].as_array().into_iter().flatten();
    rows.map(|b| {
        let runner = str_of(b, "runner");
        condition(
            Kind::Budget,
            format!("budget:{runner}"),
            format!(
                "{runner} stopped at its daily budget: {}. To go on today: Raise today on its card in Home (agent-web).",
                str_of(b, "detail").trim_end_matches('.')
            ),
            b["at"].as_i64(),
        )
    })
    .collect()
}

/// The condition rows of the tier-3 items that failed within the night window.
pub(super) fn night_needs(ctx: &Ctx) -> Vec<Need> {
    let recent = |i: &Item| {
        let done = i.finished.as_deref().and_then(ts);
        ctx.now
            .zip(done)
            .is_none_or(|(n, d)| n - d <= NIGHT_WINDOW_SECS)
    };
    let failed = ctx.items.iter().filter(|i| pr_item_failed(i) && recent(i));
    failed
        .map(|i| Need {
            queue_item: None,
            project: i.project.clone(),
            ..condition(
                Kind::Night,
                i.slug.clone(),
                format!(
                    "Tier-3 task {} failed: {}. Run agent-queue show {}.",
                    i.slug,
                    i.title(),
                    i.slug
                ),
                i.finished.as_deref().and_then(ts),
            )
        })
        .collect()
}

/// The condition rows of the janitor's lines about the Home cluster.
pub(super) fn janitor_needs(state: &Value) -> Vec<Need> {
    let rows = state["janitor"].as_array().into_iter().flatten();
    rows.map(|j| {
        let what = str_of(j, "what");
        condition(
            Kind::Janitor,
            format!("janitor:{}", j["key"].as_str().unwrap_or(what)),
            format!(
                "Home cluster needs you: {} ({}, {}).",
                what.trim_end_matches('.'),
                str_of(j, "who"),
                str_of(j, "when")
            ),
            None,
        )
    })
    .collect()
}

/// The rows of the repos whose nightly main is red.
pub(super) fn main_needs(state: &Value) -> Vec<Need> {
    let rows = state["main"].as_array().into_iter().flatten();
    rows.map(|m| Need {
        queue_item: None,
        kind: Kind::Nightly,
        need: NeedKind::Red,
        rank: 0,
        ask: None,
        project: str_of(m, "repo").into(),
        text: Shown::note(&short(str_of(m, "reason"))),
        id: str_of(m, "repo").into(),
        target: None,
        since: None,
        recommend: None,
        score: None,
    })
    .collect()
}

/// The rows of the items red now on infra, each name once, in name order.
pub(super) fn red_needs(infra: Option<&Infra>) -> Vec<Need> {
    let Some(inf) = infra.filter(|i| i.ok) else {
        return Vec::new();
    };
    let mut red: Vec<&str> = inf
        .get("red")
        .iter()
        .map(|s| s.label("item"))
        .filter(|i| !i.is_empty())
        .collect();
    red.sort();
    red.dedup();
    red.into_iter()
        .map(|r| Need {
            queue_item: None,
            kind: Kind::Red,
            need: NeedKind::Red,
            rank: 0,
            ask: None,
            project: String::new(),
            text: Shown::note(r),
            id: r.into(),
            target: None,
            since: None,
            recommend: None,
            score: None,
        })
        .collect()
}
