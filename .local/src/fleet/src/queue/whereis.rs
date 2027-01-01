//! `agent-queue where` (`kblab item where`): where each filed task is and what is wrong with how it was
//! filed. A task is a plan's open phase, a board row, a queue item or a capture still in the inbox; its line
//! says its place (in the inbox, on the board, in the queue, running, in review, done), its row id, its
//! title, what it waits for or who has it, and its item file. Under it go the faults: an open phase with no
//! row, a row mark naming no row, a goal, size or epic the plan line no longer says, an `(after N)` the row
//! has no gate for, a gate on a row that does not exist, and a row the board's own ready check refuses
//! (the feed's `unready`, notes' `project_tasks::unready`). Any fault exits 1.
//!
//! With no argument it reports what this session filed, from the chain event log. `add --plan` prints it
//! for the plan it added, and the plan-approval hook prints it in place of a sentence of its own. The Stop
//! step `placed` reads the same faults through [`check_filed`].

use super::add::Setting;
use super::addops::die;
use super::gate::{self, State};
use super::items;
use super::owners;
use super::plan;
use super::planrefresh;
use super::planrun::{self, Row};
use super::planscan;
use super::reads;
use super::store;
use super::story::{self, Notes, Real};
use crate::plans;
use fleet_base::json::{self, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: agent-queue where [<plan.md>|<row id>|<slug>]...";

/// The state and why of each gate tag, by tag: the gate engine in the verb, a table in tests.
pub(super) type Gates<'a> = &'a dyn Fn(Vec<String>) -> Vec<(String, (State, String))>;

/// One task's line and what is wrong with it.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Task {
    pub place: String,
    pub id: String,
    pub title: String,
    pub note: String,
    pub file: String,
    pub wrong: Vec<String>,
    /// The gate tags of its open row, read once every task is known (one board read for their states).
    gates: Vec<String>,
    /// The plan whose line its row's goal no longer says, which `plan-refresh` mends.
    stale_in: Option<String>,
}

/// Every task asked about, and the faults that belong to no one task (an unreadable board, a name
/// that is nothing).
#[derive(Debug, Default, PartialEq)]
pub(super) struct Report {
    pub tasks: Vec<Task>,
    pub wrong: Vec<String>,
}

impl Report {
    /// Whether anything is wrong.
    pub fn bad(&self) -> bool {
        !self.wrong.is_empty() || self.tasks.iter().any(|t| !t.wrong.is_empty())
    }

    /// Its lines: one per task, each fault indented under its task.
    pub fn text(&self) -> String {
        let mut o = String::new();
        for t in &self.tasks {
            let cells = [&t.place, &t.id, &t.title, &t.note, &t.file];
            let line: Vec<&str> = cells
                .iter()
                .map(|c| c.as_str())
                .filter(|c| !c.is_empty())
                .collect();
            o.push_str(&line.join("  "));
            o.push('\n');
            for w in &t.wrong {
                o.push_str(&format!("  wrong: {w}\n"));
            }
        }
        for w in &self.wrong {
            o.push_str(&format!("wrong: {w}\n"));
        }
        o
    }
}

/// An active queue item, as far as where reads it.
#[derive(Debug, Clone, Default)]
struct Item {
    slug: String,
    state: String,
    row: String,
    plan: String,
    phases: String,
    title: String,
    note: String,
    file: String,
}

fn item_of(dir: &Path, f: &Path) -> Option<Item> {
    let file = f.display().to_string();
    let h = items::header_last(&file)?;
    let get = |k: &str| h.get(k).cloned().unwrap_or_default();
    let state = store::state_of(dir, &file);
    let row = super::hold::item_row(&file);
    let title = match get("title") {
        t if !t.is_empty() => t,
        _ => std::fs::read_to_string(f)
            .ok()
            .and_then(|t| {
                t.split_once("\n---\n")
                    .and_then(|(_, b)| b.lines().next().map(str::to_string))
            })
            .unwrap_or_default(),
    };
    let note = match state.as_str() {
        "running" => {
            let who = [get("session"), get("host")]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" on ");
            if who.is_empty() {
                String::new()
            } else {
                format!("has it: {who}")
            }
        }
        "review" => match get("pr") {
            p if p.is_empty() => String::new(),
            p => format!("PR {p}"),
        },
        "queued" => match get("after") {
            a if a.is_empty() => "dispatch takes it next".into(),
            a => format!("after {a}"),
        },
        _ => String::new(),
    };
    Some(Item {
        slug: get("slug"),
        row: row.rsplit(':').next().unwrap_or_default().to_string(),
        plan: get("plan"),
        phases: get("phases"),
        title,
        note,
        file,
        state,
    })
}

fn place_word(item_state: &str) -> &'static str {
    match item_state {
        "queued" => "in the queue",
        "running" => "running",
        "review" => "in review",
        _ => "done",
    }
}

/// What a report reads: the board feed (none when it could not be read), the active items, the queue dir.
pub(super) struct World<'a> {
    rows: HashMap<String, &'a Value>,
    board: Option<&'a Value>,
    items: Vec<Item>,
    dir: &'a Path,
}

impl<'a> World<'a> {
    pub fn new(board: Option<&'a Value>, dir: &'a Path) -> Self {
        let mut rows = HashMap::new();
        for r in board
            .into_iter()
            .flat_map(|b| b.at("rows").items().iter().chain(b.at("done").items()))
        {
            rows.entry(r.str_at("id").to_string()).or_insert(r);
        }
        let items = store::ACTIVE
            .iter()
            .flat_map(|st| store::items_in(&dir.join(st)))
            .filter_map(|f| item_of(dir, &f))
            .collect();
        World {
            rows,
            board,
            items,
            dir,
        }
    }

    fn item_of_row(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| !id.is_empty() && i.row == id)
    }

    /// The task of a board row `id` and the item that works it, if any.
    fn row_task(&self, id: &str, item: Option<&Item>) -> Task {
        let Some(r) = self.rows.get(id) else {
            let mut t = item.map(|i| self.item_task(i)).unwrap_or_default();
            if t.place.is_empty() {
                t.place = "nowhere".into();
                t.id = id.into();
            }
            if self.board.is_some() {
                t.wrong.push(format!("no board holds row {id}"));
            }
            return t;
        };
        let mut t = match item {
            Some(i) => self.item_task(i),
            None => Task {
                place: match r.str_at("state") {
                    "done" => "done",
                    "doing" => "running",
                    _ => "on the board",
                }
                .into(),
                ..Task::default()
            },
        };
        t.id = id.into();
        if t.title.is_empty() {
            t.title = r.str_at("text").to_string();
        }
        if item.is_none() && r.str_at("state") == "open" {
            for why in r.at("unready").items() {
                t.wrong.push(format!(
                    "the board's ready check refuses it: {}",
                    why.text()
                ));
            }
            t.gates = r
                .at("tags")
                .items()
                .iter()
                .map(Value::text)
                .filter(|g| planscan::is_gate(g))
                .collect();
        }
        t
    }

    fn item_task(&self, i: &Item) -> Task {
        Task {
            place: place_word(&i.state).into(),
            id: if i.row.is_empty() {
                i.slug.clone()
            } else {
                i.row.clone()
            },
            title: i.title.clone(),
            note: i.note.clone(),
            file: agent_core::paths::tilde(Path::new(&i.file)),
            ..Task::default()
        }
    }

    /// The task a slug names: its item, active or the latest done, and the row it works.
    fn slug_task(&self, slug: &str) -> Option<Task> {
        let f = gate::find_any(self.dir, slug).ok()??;
        let i = item_of(self.dir, &f)?;
        if i.row.is_empty() {
            return Some(self.item_task(&i));
        }
        Some(self.row_task(&i.row, Some(&i)))
    }

    /// The plans the row or item `name` runs a phase of, each by its realpath.
    fn plans_of(&self, name: &str) -> Vec<String> {
        let plans: Vec<String> = match self.rows.get(name) {
            Some(r) => {
                let brief = planscan::detail_lines(r.at("details")).join("\n");
                owners::task_plan_phases(&brief)
                    .into_iter()
                    .map(|(p, _)| p)
                    .collect()
            }
            None => gate::find_any(self.dir, name)
                .ok()
                .flatten()
                .and_then(|f| item_of(self.dir, &f))
                .map(|i| i.plan)
                .filter(|p| !p.is_empty())
                .into_iter()
                .collect(),
        };
        plans
            .iter()
            .map(|p| planscan::realpath_m(&planscan::expand_home(p)))
            .collect()
    }

    /// One task per open item of plan `planf`, each checked against its plan line.
    fn plan_tasks(&self, planf: &str, out: &mut Report) {
        let Some(v) = PlanView::read(planf, self.board) else {
            out.wrong
                .push(format!("{planf}: its phases could not be read"));
            return;
        };
        let ids: HashMap<String, Option<String>> = v
            .groups
            .iter()
            .map(|it| (first_phase(it), v.row_of(self, it).0))
            .collect();
        for it in &v.groups {
            out.tasks.push(self.phase_task(&v, it, &ids));
        }
        for (ph, k) in &v.aside {
            out.wrong.push(format!(
                "phase {ph} of {planf} waits on phase {k}, which is deferred or waits on one, so add --plan refuses the plan: undefer {k} or drop the marker"
            ));
        }
    }

    /// The task of one phase group `it` of plan `v`, with what is wrong with it.
    fn phase_task(&self, v: &PlanView, it: &Row, ids: &HashMap<String, Option<String>>) -> Task {
        let (id, mark_fault) = v.row_of(self, it);
        let item = self.items.iter().find(|i| {
            (!i.plan.is_empty() && planscan::same_plan(&i.plan, v.planf) && i.phases == it.phases)
                || id.as_deref().is_some_and(|id| i.row == id)
        });
        let mut t = match (&id, item) {
            (Some(id), _) => self.row_task(id, item),
            (None, Some(i)) => self.item_task(i),
            (None, None) => Task {
                place: "not filed".into(),
                title: it.title.clone(),
                ..Task::default()
            },
        };
        if let Some(f) = mark_fault {
            t.wrong.push(f);
        } else if id.is_none() && item.is_none() && self.board.is_some() {
            t.wrong.push(format!(
                "phase {} has no row and no item: agent-queue add --plan {} files it",
                it.phases, v.planf
            ));
        }
        let row = id.as_deref().and_then(|id| self.rows.get(id));
        if let Some(r) = row.filter(|r| item.is_none() && r.str_at("state") == "open") {
            if planrefresh::stale_goal(r.at("details"), it).is_some() {
                t.stale_in = Some(v.planf.to_string());
            }
            t.wrong.extend(line_faults(r, it, v.epic.as_deref()));
            t.wrong.extend(after_faults(r, it, ids));
        }
        t
    }

    /// The task one argument names: a plan file, a row id or an item slug.
    fn target(&self, a: &str, out: &mut Report) {
        let path = planscan::expand_home(a);
        if a.ends_with(".md") || Path::new(&path).is_file() {
            if !Path::new(&path).is_file() {
                out.wrong.push(format!("no plan file {a}"));
                return;
            }
            return self.plan_tasks(&planscan::realpath_m(&path), out);
        }
        if self.rows.contains_key(a) {
            let t = self.row_task(a, self.item_of_row(a));
            return out.tasks.push(t);
        }
        match self.slug_task(a) {
            Some(t) => out.tasks.push(t),
            None => out
                .wrong
                .push(format!("{a} is no plan, board row or queue item")),
        }
    }
}

/// One plan file read once: its phase groups, the rows its lines name, the rows the board
/// files under it, and its epic.
struct PlanView<'p> {
    planf: &'p str,
    groups: Vec<Row>,
    /// Each open phase that waits on a deferred one ([`planrun::items`]), which no group holds.
    aside: Vec<planrun::Aside>,
    marks: Vec<(String, String)>,
    found: Vec<planscan::PhaseRow>,
    epic: Option<String>,
}

impl<'p> PlanView<'p> {
    fn read(planf: &'p str, board: Option<&Value>) -> Option<Self> {
        let (groups, aside) = planrun::items(planf).ok()?;
        let marks = plan::of_file(planf)
            .into_iter()
            .filter_map(|p| Some((plan::n_text(&p.n), p.row?)))
            .collect();
        let found = board
            .map(|b| planscan::phase_rows(b, planf, ""))
            .unwrap_or_default();
        let epic = std::fs::read_to_string(planf)
            .ok()
            .and_then(|t| plans::epic_id(&t));
        Some(Self {
            planf,
            groups,
            aside,
            marks,
            found,
            epic,
        })
    }

    /// The row id of group `it`, and the fault of a plan line naming a row no board holds.
    fn row_of(&self, w: &World, it: &Row) -> (Option<String>, Option<String>) {
        let nums: Vec<&str> = it.phases.split_whitespace().collect();
        if let Some((n, id)) = self.marks.iter().find(|(n, _)| nums.contains(&n.as_str())) {
            if w.board.is_some() && !w.rows.contains_key(id) {
                let fault = format!("phase {n}'s line names row {id}, which no board holds");
                return (None, Some(fault));
            }
            return (Some(id.clone()), None);
        }
        let id = self.found.iter().find(|p| p.phases == it.phases);
        (id.map(|p| p.id.clone()), None)
    }
}

/// The first phase label of group `it`, the label a later line's `(after N)` names.
fn first_phase(it: &Row) -> String {
    it.phases
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_string()
}

/// Each phase open row `r`'s plan line waits on whose row it carries no `#after/` gate for.
fn after_faults(r: &Value, it: &Row, ids: &HashMap<String, Option<String>>) -> Vec<String> {
    let tags = r.at("tags").items();
    it.dep
        .split(',')
        .filter(|d| *d != "base" && !d.is_empty())
        .filter_map(|dep| {
            let tag = format!("after/{}", ids.get(dep)?.as_ref()?);
            (!tags.iter().any(|g| g.text() == tag))
                .then(|| format!("its plan line waits on phase {dep}, but the row has no #{tag}"))
        })
        .collect()
}

/// What the row of plan item `it` says that its plan line does not: the goal, the size, the epic.
fn line_faults(r: &Value, it: &Row, epic: Option<&str>) -> Vec<String> {
    let mut w = Vec::new();
    if let Some((was, want)) = planrefresh::stale_goal(r.at("details"), it) {
        w.push(format!(
            "its goal is an old plan line: the row says \"{was}\", the plan says \"{want}\" (agent-queue plan-refresh rewrites it)"
        ));
    }
    let want = it.size.strip_prefix("size/").unwrap_or(&it.size);
    let got = r.str_at("size");
    if !want.is_empty() && got != want {
        let got = if got.is_empty() { "none" } else { got };
        w.push(format!("its size is {got}, the plan line says {want}"));
    }
    // A row with no epic is no fault: the add leaves #of/ off when the epic is not on its board
    // (storyfile::epic_tag), and nothing can put it there.
    let got = r.str_at("parent");
    if let Some(e) = epic.filter(|e| !got.is_empty() && got != *e) {
        w.push(format!("its epic is {got}, the plan names {e}"));
    }
    w
}

/// The things this session filed, in the order it filed them, from the chain event log `log`: the items it
/// added, the rows it added, and its outbox lines (a row once triage filed it, else the inbox capture).
fn session_targets(log: &str, sid: &str) -> (Vec<String>, Vec<Task>) {
    // The log is every session's: only the lines that can match are parsed, as a Stop reads this each turn.
    let events = |word: &str| -> Vec<Value> {
        log.lines()
            .filter(|l| l.contains(word))
            .filter_map(json::parse)
            .collect()
    };
    let mine = events(sid);
    let rows = match mine.iter().any(|e| e.str_at("stage") == "intake") {
        true => events("\"backlog\""),
        false => Vec::new(),
    };
    let row_of_key = |key: &str| {
        rows.iter()
            .find(|e| {
                e.str_at("stage") == "backlog"
                    && e.str_at("action") == "added"
                    && e.str_at("key") == key
                    && !e.str_at("id").is_empty()
            })
            .map(|e| e.str_at("id").to_string())
    };
    let (mut names, mut inbox, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
    for e in mine.iter().filter(|e| e.str_at("session_id") == sid) {
        let name = match (e.str_at("stage"), e.str_at("action")) {
            ("queue", "item-added") => Some(e.str_at("item").to_string()),
            ("backlog", "added") => Some(e.str_at("id").to_string()),
            ("intake", "added") if e.str_at("from") == "outbox" => {
                match row_of_key(e.str_at("key")) {
                    Some(id) => Some(id),
                    None => {
                        if seen.insert(e.str_at("key").to_string()) {
                            inbox.push(Task {
                                place: "in the inbox".into(),
                                title: e.str_at("text").to_string(),
                                ..Task::default()
                            });
                        }
                        None
                    }
                }
            }
            _ => None,
        };
        if let Some(n) = name.filter(|n| !n.is_empty() && seen.insert(n.clone())) {
            names.push(n);
        }
    }
    (names, inbox)
}

/// The report on `targets`, its gates read through `gates`; an unreadable board is a fault of its own.
pub(super) fn report(w: &World, targets: &[String], inbox: Vec<Task>, gates: Gates) -> Report {
    let mut out = Report::default();
    if w.board.is_none() {
        out.wrong
            .push("the board could not be read (notes board --json): rows go unchecked".into());
    }
    for a in targets {
        w.target(a, &mut out);
    }
    out.tasks.extend(inbox);
    let tags: Vec<String> = out
        .tasks
        .iter()
        .flat_map(|t| t.gates.iter().cloned())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let states: HashMap<String, (State, String)> = if tags.is_empty() {
        HashMap::new()
    } else {
        gates(tags).into_iter().collect()
    };
    for t in &mut out.tasks {
        let mut waits = Vec::new();
        for g in std::mem::take(&mut t.gates) {
            let (st, why) = states
                .get(&g)
                .cloned()
                .unwrap_or((State::Pending, String::new()));
            match gate::wait_clause(&g, st.word(), &why) {
                Some(c) if st == State::Dead => t.wrong.push(c),
                Some(c) => waits.push(c),
                None => {}
            }
        }
        if t.place == "on the board" {
            t.note = if waits.is_empty() {
                "dispatch takes it next".into()
            } else {
                waits.join("; ")
            };
        }
    }
    out
}

/// The report on plan `planf` as the queue and board hold it now: what `add --plan` and the
/// plan-approval hook print.
pub(super) fn of_plan(n: &dyn Notes, s: &Setting, planf: &str) -> Report {
    live(n, s, &[planf.to_string()], Vec::new())
}

fn live(n: &dyn Notes, s: &Setting, targets: &[String], inbox: Vec<Task>) -> Report {
    in_world(n, s, |w, gates| report(w, targets, inbox, gates))
}

/// `read` over the board, the queue and the gate engine as they are now.
fn in_world<T>(n: &dyn Notes, s: &Setting, read: impl FnOnce(&World, Gates) -> T) -> T {
    let board = story::board_of_where(n);
    let w = World::new(board.as_ref(), &s.dir);
    let world = super::add::call("add-run", &super::add::world_args(s), vec![])
        .and_then(|c| super::cli::hold_world(&c));
    let gates = |tags: Vec<String>| match &world {
        Ok(gw) => {
            let mut e = gate::Engine::new(gw);
            e.prepare(&tags);
            tags.into_iter()
                .filter_map(|t| e.line(&t).map(|l| (t, (l.state, l.why))))
                .collect()
        }
        Err(err) => tags
            .into_iter()
            .map(|t| {
                (
                    t,
                    (State::Pending, format!("its gate could not be read: {err}")),
                )
            })
            .collect(),
    };
    read(&w, &gates)
}

/// The chain event log, which names the session that filed each task.
pub(crate) fn events_log() -> PathBuf {
    agent_core::paths::home_state("notes/ingest.jsonl")
}

/// The items and rows session `sid` filed, from the event log's text. A capture triage has made no row of
/// yet is left out: nothing about it can be wrong.
pub(crate) fn filed_by(log: &str, sid: &str) -> Vec<String> {
    session_targets(log, sid).0
}

/// A digest of what the [`Check`] reads of plan `planf`: its phases, whether they are a sequence, and its
/// epic. A Results line or any other prose leaves it as it was. `gone` when the plan cannot be read.
pub(crate) fn plan_digest(planf: &str) -> String {
    let Ok(text) = std::fs::read_to_string(planf) else {
        return "gone".into();
    };
    let read = format!(
        "{}\n{:?}\n{:?}",
        Value::Arr(plans::phase_list_text(&text)).to_json(),
        super::planseq::declares_sequence(&text),
        plans::epic_id(&text)
    );
    fleet_base::sha256::hex(read.as_bytes())
}

/// What is wrong with the tasks a session filed, for its Stop.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Check {
    /// The plans behind them, by realpath.
    pub(crate) plans: Vec<String>,
    /// The plans among them with a row whose goal its line no longer says, which `plan-refresh` rewrites.
    pub(crate) stale: Vec<String>,
    /// One line per fault: `<id> <title>: <fault>`.
    pub(crate) wrong: Vec<String>,
}

/// The [`Check`] of the tasks `names`, or why it could not be read.
pub(crate) fn check_filed(names: &[String]) -> Result<Check, String> {
    let s = super::add::settings()?;
    in_world(&Real, &s, |w, gates| match w.board {
        Some(_) => Ok(check(w, names, gates)),
        None => Err("the board could not be read (notes board --json)".into()),
    })
}

/// The faults of `names` and of every open phase of the plans behind them. A name nothing holds any more
/// was dropped or merged since, and a done task is past mending: neither is a fault here.
fn check(w: &World, names: &[String], gates: Gates) -> Check {
    let mut plans: Vec<String> = Vec::new();
    for p in names.iter().flat_map(|n| w.plans_of(n)) {
        if Path::new(&p).is_file() && !plans.contains(&p) {
            plans.push(p);
        }
    }
    let held = |n: &&String| w.rows.contains_key(n.as_str()) || w.slug_task(n).is_some();
    let targets: Vec<String> = plans
        .iter()
        .chain(names.iter().filter(held))
        .cloned()
        .collect();
    let r = report(w, &targets, Vec::new(), gates);
    let open = || r.tasks.iter().filter(|t| t.place != "done");
    let of_task = |t: &Task| -> Vec<String> {
        let head = format!("{} {}", t.id, t.title);
        t.wrong
            .iter()
            .map(|f| format!("{}: {f}", head.trim()))
            .collect()
    };
    let mut wrong: Vec<String> = Vec::new();
    for f in open().flat_map(of_task).chain(r.wrong.iter().cloned()) {
        let f = f.replace('\n', " ");
        // A row is read both as itself and as its plan's phase.
        if !wrong.contains(&f) {
            wrong.push(f);
        }
    }
    let is_stale = |p: &&String| open().any(|t| t.stale_in.as_ref() == Some(*p));
    Check {
        stale: plans.iter().filter(is_stale).cloned().collect(),
        plans,
        wrong,
    }
}

pub fn verb(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{USAGE}");
        return 0;
    }
    if let Some(a) = args.iter().find(|a| a.starts_with('-')) {
        return die(format!("where: unknown flag {a}\n{USAGE}"));
    }
    let s = match reads::setting() {
        Ok(s) => s,
        Err(rc) => return rc,
    };
    let (targets, inbox) = if args.is_empty() {
        let sid = std::env::var("CLAUDE_CODE_SESSION_ID").unwrap_or_default();
        if sid.is_empty() {
            return die(format!(
                "where: no session id to read what it filed; name a plan, row or slug\n{USAGE}"
            ));
        }
        session_targets(
            &std::fs::read_to_string(events_log()).unwrap_or_default(),
            &sid,
        )
    } else {
        (args.to_vec(), Vec::new())
    };
    if targets.is_empty() && inbox.is_empty() {
        println!("this session filed nothing");
        return 0;
    }
    let r = live(&Real, &s, &targets, inbox);
    print!("{}", r.text());
    i32::from(r.bad())
}

#[cfg(test)]
#[path = "whereis_tests.rs"]
mod tests;
