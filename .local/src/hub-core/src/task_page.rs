//! One task's page (`#projects/rows/<id>`, `links::Kind::Row`): a board row, task or epic, and
//! every record of its life read in one call. Where it came from (its `was:` words, the day it
//! was filed, the 7-day intake trace), the row itself, each queue item that worked it with its
//! sessions, what that cost, its PRs and their CI, and how it closed.
//!
//! The records already join: a row to its items by `Item::board_row` and `takes:`, an item to
//! its sessions by `Item::session_ids`, to its PRs by `Item::pr_refs`, a row to its trace by
//! `intake_trace::Line::id`. The row comes from `tasks::row_by_id`, so a row rolled into a
//! version note still has a page. Transcripts, screens and job logs are not read here: a surface
//! loads them when the reader opens one (docs/dashboards.md rule 10).
//!
//! Nothing here reads but [`read`]. agent-web serves it at `/api/task/page` and its task.js
//! draws it; the hub TUI opens the Tasks table searched to the row's id instead.

use serde::Serialize;

use crate::display::Shown;
use crate::intake_trace;
use crate::links::{Kind, Link};
use crate::queue::{self, Item, State};
use crate::session_actions::Runner;
use crate::session_page::Part;
use crate::tasks::{self, Row};

/// How far back the item list reaches for an old row; an older row's page says where it cut.
pub const ITEMS_DAYS_MAX: i64 = 90; // limit(load): one `agent-queue list` read per page open

/// The page: line one (what the task is, its state and since when, what it needs, its ETA,
/// docs/dashboards.md rule 7), then its sections in the order of a task's life.
#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct TaskPage {
    /// The row's id, or the item's slug when no row has the key: a surface that asked by an
    /// item's slug and got a row id back shows the row's address.
    pub id: String,
    /// Where the task lives: the row's page, or the item's when it has no row. None for a key
    /// that names neither.
    pub link: Option<Link>,
    pub title: Shown,
    /// The row's state word (`Row::state_word`), else the item's.
    pub state: String,
    /// The day it closed, else the day it was filed or opened.
    pub since: Option<String>,
    /// What it waits on in words, `nothing` when it waits on nothing.
    pub needs: Shown,
    /// When the item working it should land (`Item::lands_word`).
    pub eta: Option<Shown>,
    /// The exact row for writes; absent on an item without a row or a failed row read.
    pub row: Option<Row>,
    /// Allowed verbs from the same row policy the Board uses.
    pub actions: Vec<&'static str>,
    pub sections: Vec<Section>,
    /// Each record that could not be read, in words; the rest of the page still draws.
    pub errors: Vec<Shown>,
}

#[derive(Serialize, Debug, Default, Clone, PartialEq)]
pub struct Section {
    pub title: &'static str,
    pub parts: Vec<Part>,
}

/// The page `key` names: a row id (`ar-1494`), or a queue item's slug, which opens its row's
/// page when it works one. `now` is epoch seconds, for the ETA's words.
pub fn read(runner: &dyn Runner, key: &str, now: i64) -> TaskPage {
    let key = key.trim();
    let mut errors = vec![];
    if tasks::is_row_id(key) {
        return row_page(runner, None, key, now, errors);
    }
    match queue::show(runner, key) {
        Ok(item) => match item.board_row() {
            Some((project, id)) => {
                let (project, id) = (project.to_string(), id.to_string());
                row_page(runner, Some(&project), &id, now, errors)
            }
            None => item_page(item, now),
        },
        Err(why) => {
            errors.push(Shown::note(&format!("agent-queue show {key}: {why}")));
            missing(key, errors)
        }
    }
}

/// The page of a key no record has.
fn missing(key: &str, errors: Vec<Shown>) -> TaskPage {
    TaskPage {
        id: key.to_string(),
        title: Shown::name(&format!("no row or item {key}")),
        needs: Shown::name("nothing"),
        errors,
        ..TaskPage::default()
    }
}

/// Row `id`'s page, with every item that worked it.
fn row_page(
    runner: &dyn Runner,
    project: Option<&str>,
    id: &str,
    now: i64,
    mut errors: Vec<Shown>,
) -> TaskPage {
    let mut title = format!("no row {id}");
    let row = match tasks::row_by_id(runner, project, id) {
        Ok(r) => r,
        Err(why) => {
            errors.push(Shown::note(&why));
            title = format!("row {id} could not be read");
            None
        }
    };
    let project = row
        .as_ref()
        .and_then(|r| r.wire.project.clone())
        .or(project.map(str::to_string));
    let since = items_since(row.as_ref());
    let items = items_of(runner, project.as_deref(), id, &since, &mut errors);
    let Some(row) = row else {
        // With no row, the item working it now speaks for it, else the first one listed.
        let mut items = items;
        let at = items
            .iter()
            .position(|i| i.state != State::Done)
            .unwrap_or(0);
        let mut page = if at < items.len() {
            item_page(items.swap_remove(at), now)
        } else {
            missing(id, vec![])
        };
        page.title = Shown::name(&title);
        page.errors.splice(0..0, errors);
        return page;
    };
    let trace = intake_trace::read(runner, intake_trace::DAYS_MAX);
    errors.extend(trace.errors.iter().cloned());
    let steps = trace
        .lines
        .iter()
        .filter(|l| l.id == id)
        .flat_map(|l| l.steps.iter());
    let sections = vec![
        section("Origin", origin(&row, steps)),
        section("Row", row_parts(&row)),
        section("Work", work(&items, &since)),
        section("Cost", vec![cost(&items)]),
        section(
            "PRs, CI",
            prs(row.wire.prs.iter().map(String::as_str), &items),
        ),
        section("Close", close(Some(&row), &items)),
    ];
    TaskPage {
        sections,
        errors,
        ..row_head(&row, id, &items, now)
    }
}

/// The items that worked row `id`, read since `since`; a list that fails is an error and none.
fn items_of(
    runner: &dyn Runner,
    project: Option<&str>,
    id: &str,
    since: &Since,
    errors: &mut Vec<Shown>,
) -> Vec<Item> {
    match queue::list_since(runner, "all", &since.day) {
        Ok(all) => all.into_iter().filter(|i| works(i, project, id)).collect(),
        Err(why) => {
            errors.push(Shown::note(&format!("agent-queue list: {why}")));
            vec![]
        }
    }
}

/// A row page's line one: its words and state, the day it closed (else was filed or opened),
/// what holds it or the item working it, and when that item should land.
fn row_head(row: &Row, id: &str, items: &[Item], now: i64) -> TaskPage {
    let live = items.iter().find(|i| i.state != State::Done);
    TaskPage {
        id: id.to_string(),
        link: Some(Link::to(Kind::Row, id)),
        row: Some(row.clone()),
        actions: row.actions(),
        title: row.title.clone(),
        state: row.state_word().to_string(),
        since: row
            .wire
            .closed
            .clone()
            .or_else(|| row.wire.filed.clone())
            .or_else(|| row.wire.since.clone()),
        needs: row
            .held_words()
            .or_else(|| row.waits_on())
            .or_else(|| live.and_then(Item::waits_for))
            .map_or_else(|| Shown::name("nothing"), |w| Shown::name(&w)),
        eta: live
            .and_then(|i| i.lands_word(now))
            .map(|w| Shown::name(&w)),
        ..TaskPage::default()
    }
}

fn section(title: &'static str, parts: Vec<Part>) -> Section {
    Section { title, parts }
}

/// The page of an item that works no row.
fn item_page(item: Item, now: i64) -> TaskPage {
    let from = item.from.clone().unwrap_or_else(|| "no source".into());
    let items = [item];
    let item = &items[0];
    TaskPage {
        id: item.slug.clone(),
        link: Some(Link::to(Kind::Queue, &item.slug)),
        title: Shown::name(&item.title()),
        state: state_word(item.state).to_string(),
        since: item.finished.clone().or_else(|| item.filed.clone()),
        needs: Shown::name(&item.waits_for().unwrap_or_else(|| "nothing".into())),
        eta: item.lands_word(now).map(|w| Shown::name(&w)),
        row: None,
        actions: vec![],
        sections: vec![
            section(
                "Origin",
                vec![Part::new(
                    "Queued",
                    format!("with no board row, from {from}"),
                )],
            ),
            section("Work", work(&items, &Since::default())),
            section("Cost", vec![cost(&items)]),
            section("PRs, CI", prs(std::iter::empty(), &items)),
            section("Close", close(None, &items)),
        ],
        errors: vec![],
    }
}

/// The first day the item list is read from, and whether that cut a row older than it.
#[derive(Default)]
struct Since {
    day: String,
    cut: bool,
}

/// The queue's done window (`queue::DONE_DAYS`), reaching back to the row's filing or opening
/// day when it is older, at most [`ITEMS_DAYS_MAX`] days. A row with neither day (a closed one
/// often) or no row reads the whole [`ITEMS_DAYS_MAX`] and says where it cut.
fn items_since(row: Option<&Row>) -> Since {
    let window = queue::days_ago(queue::DONE_DAYS);
    let floor = queue::days_ago(ITEMS_DAYS_MAX);
    let opened = row.and_then(|r| r.wire.filed.as_deref().or(r.wire.since.as_deref()));
    match opened.map(|d| d.get(..10).unwrap_or(d)) {
        None => Since {
            day: floor,
            cut: true,
        },
        Some(d) if d < floor.as_str() => Since {
            day: floor,
            cut: true,
        },
        Some(d) if d < window.as_str() => Since {
            day: d.to_string(),
            cut: false,
        },
        _ => Since {
            day: window,
            cut: false,
        },
    }
}

/// Whether `item` works row `id` of `project` (any project when none is known): its row, or a
/// row its `takes:` names.
fn works(item: &Item, project: Option<&str>, id: &str) -> bool {
    let is = |p: &str, i: &str| i == id && project.is_none_or(|q| q.eq_ignore_ascii_case(p));
    item.board_row().is_some_and(|(p, i)| is(p, i))
        || item
            .takes_list()
            .filter_map(|t| t.split_once(':'))
            .any(|(p, i)| is(p, i))
}

/// The human's words before triage reworded them, the day it was filed, and its intake trace.
fn origin<'a>(row: &Row, steps: impl Iterator<Item = &'a intake_trace::Step>) -> Vec<Part> {
    let mut parts = vec![];
    for was in row
        .details
        .iter()
        .filter_map(|d| d.full().strip_prefix("was:"))
    {
        parts.push(Part::new("Was", was.trim()));
    }
    if let Some(day) = &row.wire.filed {
        parts.push(Part::new("Filed", day));
    }
    let mut traced = false;
    for s in steps {
        traced = true;
        let why = s
            .why
            .as_ref()
            .map(|w| format!(" ({})", w.full()))
            .unwrap_or_default();
        let text = format!("{}: {}{why}, by {}", s.phase, s.word.full(), s.by);
        let part = Part::new("Trace", text).warn(matches!(s.tone, Some("warn" | "bad")));
        parts.push(match &s.link {
            Some(l) => part.link(l.clone()),
            None => part,
        });
    }
    if !traced {
        let days = intake_trace::DAYS_MAX;
        parts.push(Part::new(
            "Trace",
            format!("not in the {days}-day intake record"),
        ));
    }
    parts
}

/// The row as the sheet holds it.
fn row_parts(row: &Row) -> Vec<Part> {
    let id = row.wire.id.as_deref().unwrap_or_default();
    let mut parts = vec![Part::new("State", row.state_word())];
    if let Some(p) = &row.wire.project {
        parts.push(Part::new("Project", p).link(Link::to(Kind::Project, p)));
    }
    let said = |s: &str| !s.is_empty();
    for (label, v) in [
        ("Priority", Some(row.wire.priority.as_str())),
        ("Owner", row.wire.owner.as_deref()),
        ("Size", row.wire.size.as_deref()),
    ] {
        if let Some(v) = v.filter(|v| said(v)) {
            parts.push(Part::new(label, v));
        }
    }
    if !row.wire.tags.is_empty() {
        parts.push(Part::new("Tags", row.wire.tags.join(" ")));
    }
    if let Some(e) = &row.wire.parent {
        parts.push(Part::new("Epic", e).link(Link::to(Kind::Row, e)));
    }
    if row.is_epic() {
        parts.push(Part::new("Rows under it", id).link(Link::to(Kind::Children, id)));
    }
    if let Some(d) = &row.wire.dup {
        parts.push(Part::new("Folded into", d).link(Link::to(Kind::Row, d)));
    }
    let rolled = row.wire.sheet.contains("versions/");
    let sheet = format!("{}:{}", row.wire.sheet, row.wire.line);
    parts.push(Part::new(
        "Sheet",
        if rolled {
            format!("{sheet} (rolled into a version note)")
        } else {
            sheet
        },
    ));
    let details: Vec<&str> = row
        .details
        .iter()
        .map(Shown::full)
        .filter(|d| !d.starts_with("was:"))
        .collect();
    if !details.is_empty() {
        parts.push(Part::new("Details", details.join("\n")));
    }
    parts
}

/// Each item that worked it, then each of its sessions.
fn work(items: &[Item], since: &Since) -> Vec<Part> {
    let mut parts = vec![];
    for i in items {
        let mut text = format!("{} ({}", i.slug, state_word(i.state));
        if let Some(o) = i.result.as_deref().filter(|o| !o.is_empty()) {
            text.push_str(&format!(", {o}"));
        }
        text.push(')');
        if let Some(s) = &i.started {
            text.push_str(&format!("  started {s}"));
        }
        if let Some(m) = i.work_min {
            text.push_str(&format!("  {m:.0} min"));
        }
        text.push_str(&format!("  {}", i.harness_label()));
        if let Some(a) = i.account.as_deref().filter(|a| !a.is_empty()) {
            text.push_str(&format!("  {a}"));
        }
        parts.push(Part::new("Item", text.trim_end()).link(Link::to(Kind::Queue, &i.slug)));
        for sid in i.session_ids() {
            parts.push(Part::new("Session", sid).link(Link::to(Kind::Session, sid)));
        }
    }
    if parts.is_empty() {
        let text = if since.cut {
            format!(
                "no queue item worked it since {} (read no further back)",
                since.day
            )
        } else {
            "no queue item has worked it".into()
        };
        parts.push(Part::new("Work", text));
    } else if since.cut {
        parts.push(Part::new("Read since", &since.day));
    }
    parts
}

/// What its items cost: the nightly outcomes pass prices each item from its sessions
/// (`Item::cost`).
fn cost(items: &[Item]) -> Part {
    let priced: Vec<f64> = items.iter().filter_map(Item::cost).collect();
    if priced.is_empty() {
        return Part::new("Cost", "not priced yet");
    }
    let sessions: usize = items.iter().map(|i| i.session_ids().count()).sum();
    let mins: f64 = items.iter().filter_map(|i| i.work_min).sum();
    let mut text = format!(
        "${:.2} over {} items, {sessions} sessions",
        priced.iter().sum::<f64>(),
        items.len()
    );
    if mins > 0.0 {
        text.push_str(&format!(", {mins:.0} min of work"));
    }
    if priced.len() < items.len() {
        text.push_str(&format!(" ({} not priced yet)", items.len() - priced.len()));
    }
    // A batch item's cost is its whole cost, on each row it takes: say so, never split a guess.
    let shared = items.iter().filter(|i| i.takes_list().count() > 1).count();
    if shared > 0 {
        text.push_str(&format!(", {shared} shared with other rows"));
    }
    Part::new("Cost", text)
}

/// Each PR the row's marker or an item names, once, and that PR's CI runs.
fn prs<'a>(row: impl Iterator<Item = &'a str>, items: &'a [Item]) -> Vec<Part> {
    let mut seen: Vec<&str> = vec![];
    for pr in row.chain(items.iter().flat_map(Item::pr_refs)) {
        if !seen.contains(&pr) {
            seen.push(pr);
        }
    }
    let parts: Vec<Part> = queue::pr_links(seen.into_iter())
        .into_iter()
        .map(|l| Part::new(if l.what == "ci" { "CI" } else { "PR" }, l.text.full()).link(l.link))
        .collect();
    if parts.is_empty() {
        return vec![Part::new("PR", "none")];
    }
    parts
}

/// The day it closed and the marker that closed it, then each item's outcome.
fn close(row: Option<&Row>, items: &[Item]) -> Vec<Part> {
    let mut parts = vec![];
    if let Some(r) = row {
        parts.push(match &r.wire.closed {
            Some(day) => {
                let marker = r
                    .wire
                    .marker
                    .as_deref()
                    .map(|m| format!("  {m}"))
                    .unwrap_or_default();
                Part::new("Closed", format!("{day}{marker}"))
            }
            None => Part::new("Closed", "open"),
        });
    }
    for i in items.iter().filter(|i| i.state == State::Done) {
        let outcome = i
            .result
            .as_deref()
            .or(i.status.as_deref())
            .unwrap_or("done");
        parts.push(Part::new("Outcome", format!("{}: {outcome}", i.slug)));
    }
    parts
}

/// An item's state as the queue's tables word it (`queue::rows::QueueRow::state_word`).
fn state_word(s: State) -> &'static str {
    match s {
        State::Queued => "queued",
        State::Running => "running",
        State::Review => "on a PR",
        State::Done => "done",
    }
}

#[cfg(test)]
mod tests;
