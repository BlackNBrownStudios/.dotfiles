//! The rows `needs` ranks, one reader per kind: the asks, sessions, queue items and sheet rows
//! that wait on the human, then the conditions. Each reads the `Ctx` `needs` builds once and
//! pushes in the order the stable sort relies on.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use super::{
    ask_need, day_start, decided, has_decision, held_item, item_row, machine_can_answer,
    needs_the_human, pr_item_failed, short, str_of, target_in, tmux_name, waits_alone,
    waits_on_parked, worked_rows, Kind, Need, NeedKind, Score, NIGHT_WINDOW_SECS,
};
use crate::boards;
use crate::display::Shown;
use crate::fleet::ts;
use crate::infra::Infra;
use crate::queue::{Item, State, Wait};
use crate::tasks::Feed;

/// What `needs` reads once: the state's clock, its session rows (and whether it had any to read),
/// plan progress and live queue items.
pub(super) struct Ctx<'a> {
    now: Option<i64>,
    sessions: Vec<&'a Value>,
    sessions_read: bool,
    phases: HashMap<String, boards::Phases>,
    items: Vec<&'a Item>,
}

/// What the rows read so far already stand for, so one decision is one row: the tmux names of the
/// sessions shown, the slugs of the queue items an ask stands for (an answered one (`decided`), or
/// a pending one by its live owner, its `task` or its hold (`held_item`)), and the board rows
/// (`<project>:<id>`) a live item works (`worked_rows`) plus an ask's own task.
pub(super) struct Claimed {
    shown: HashSet<String>,
    asked: HashSet<String>,
    worked: HashSet<String>,
}

impl Claimed {
    /// What nothing has read yet: the items' answered asks and worked rows.
    pub(super) fn new(state: &Value, items: &[&Item]) -> Claimed {
        Claimed {
            shown: HashSet::new(),
            asked: decided(state, items),
            worked: worked_rows(items),
        }
    }

    /// Marks the board row item `i` works as worked.
    fn work(&mut self, i: Option<&Item>) {
        self.worked.extend(i.and_then(item_row).map(String::from));
    }
}

impl<'a> Ctx<'a> {
    /// The state's clock and rows with the queue's items.
    pub(super) fn new(state: &'a Value, items: Vec<&'a Item>) -> Ctx<'a> {
        Ctx {
            now: state["generated_epoch"].as_i64(),
            sessions: state["sessions"]
                .as_array()
                .map(|a| a.iter().collect())
                .unwrap_or_default(),
            sessions_read: state["sessions"].is_array(),
            phases: boards::phases(state),
            items,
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
            matches!(i.state, State::Waiting | State::Running | State::Review)
                && i.session.as_deref().is_some_and(|s| tmux_name(s) == name)
        })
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

    /// Whether waiting item `i` waits on an `after:` item that has not finished: agent-queue's
    /// `hold_for` holds while an after: slug is a live item, and every live item is in `items`.
    fn after_held(&self, i: &Item) -> bool {
        i.after_slugs().any(|a| {
            self.items
                .iter()
                .any(|o| o.slug == a && o.state != State::Done)
        })
    }

    /// Whether waiting item `i` is stranded: its session is no live row and it has no report for
    /// the human to read. Called once no ask stands for it, so nothing the human does moves it;
    /// fleet-dispatch's `settle_waiting_noask` requeues or parks such an item (waiting/ is the
    /// human's only through a pending ask). Never when the state had no session rows to read.
    fn stranded(&self, i: &Item) -> bool {
        let live = |s: &str| {
            self.sessions
                .iter()
                .any(|r| tmux_name(str_of(r, "target")) == tmux_name(s))
        };
        self.sessions_read
            && i.waits_on() != Some(Wait::Report)
            && !i
                .session
                .as_deref()
                .filter(|s| !s.is_empty())
                .is_some_and(live)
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
        if !session.is_empty() {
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
        // Its queue item: the live owner's, else the one its `task` names, else the waiting one it
        // holds (`held_item`), so an ask whose owner died still stands for it: one decision, one row.
        let by_task = ctx.items.iter().copied().find(|i| i.slug == task);
        claimed.work(by_task);
        let item = ctx
            .item_of(session)
            .or(by_task)
            .or_else(|| held_item(&ctx.items, a, &claimed.asked));
        claimed.asked.extend(item.map(|i| i.slug.clone()));
        let score = Score::new(
            !machine_can_answer(str_of(a, "kind"), str_of(a, "judge")),
            target.is_some(),
            ctx.left(target.as_deref()),
            ctx.dependents(item.map(|i| i.slug.as_str())),
            ctx.age_min(since),
        );
        out.extend(has_decision(a).then(|| ask_need(a, item, target, since, score)));
    }
    out
}

/// The rows of the sessions that wait for the human and no ask shown already stands for.
pub(super) fn session_needs(ctx: &Ctx, claimed: &mut Claimed) -> Vec<Need> {
    let mut out = Vec::new();
    for s in &ctx.sessions {
        let target = str_of(s, "target");
        let name = tmux_name(target);
        if str_of(s, "bucket") != "NEEDS" || waits_on_parked(s) || claimed.shown.contains(name) {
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

/// The rows of the waiting queue items nothing shown stands for and that wait on the human: not on
/// an unfinished `after:` item (`after_held`), and not stranded with nothing to move them (`stranded`).
pub(super) fn queue_needs(ctx: &Ctx, claimed: &Claimed) -> Vec<Need> {
    let waits = ctx.items.iter().filter(|i| {
        waits_alone(i, &claimed.asked, &claimed.shown) && !ctx.after_held(i) && !ctx.stranded(i)
    });
    waits
        .map(|i| {
            let target = i
                .session
                .as_deref()
                .and_then(|s| target_in(&ctx.sessions, tmux_name(s)));
            let since = i.waiting.as_deref().or(i.started.as_deref()).and_then(ts);
            Need {
                queue_item: Some(i.slug.clone()),
                kind: Kind::Queue,
                need: NeedKind::Blocked,
                rank: 0,
                ask: None,
                project: i.project.clone(),
                text: Shown::note(&short(&i.title())),
                id: i.slug.clone(),
                score: Some(Score::new(
                    true,
                    target.is_some(),
                    ctx.left(target.as_deref()),
                    ctx.dependents(Some(&i.slug)),
                    ctx.age_min(since),
                )),
                target,
                since,
                recommend: None,
            }
        })
        .collect()
}

/// The rows of the human-sheet to-dos no live item already works.
pub(super) fn sheet_needs(ctx: &Ctx, board: Option<&Feed>, claimed: &Claimed) -> Vec<Need> {
    let mut out = Vec::new();
    let rows = board.map_or(&[][..], |f| f.rows.as_slice());
    for r in rows.iter().filter(|r| needs_the_human(r)) {
        let project = r.project.clone().unwrap_or_default();
        if r.id
            .as_ref()
            .is_some_and(|id| claimed.worked.contains(&format!("{project}:{id}")))
        {
            continue;
        }
        let since = r.since.as_deref().and_then(day_start);
        let mut score = Score::new(true, false, 0, 0, ctx.age_min(since));
        score.priority = Some(r.priority.clone());
        out.push(Need {
            queue_item: None,
            kind: Kind::Sheet,
            need: NeedKind::Todo,
            rank: 0,
            ask: None,
            project,
            text: Shown::note(&short(&r.row_text)),
            id: r.id.clone().unwrap_or_else(|| short(&r.row_text)),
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
