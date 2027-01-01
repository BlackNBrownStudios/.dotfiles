//! The Board contract (QUEUE.md "Board contract"; plan mighty-dawn P1, ar-7751) as a pure function:
//! each open agent row's state, the owner that moves it, whether that owner is live, and why, over
//! the board and the facts rowstate_facts.rs reads. The first fit wins, in the order of `state`.
//!
//! A row route moves carries `move` (shape, sheet, gate, ungate, link or settle) and reads
//! not live until it has moved. A row a triage pass filed by key, and check(epics), is its own
//! writer's: no move (ar-6265).

use super::candidates::Gates;
use super::locks::file_changer;
use super::picks::unsigned_rule;
use super::rowstate_group::{self as group, Group};
use super::stalled::Id;
use super::suggest::Keys;
use crate::links_rules::{started_owner, Started};
use agent_core::board_count::DEAD_GATE;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A row's latest in-force verdict, when it holds the row.
pub(super) struct Judged {
    /// The row line and details it covers; "*" is any.
    pub(super) line: String,
    pub(super) dsig: String,
    /// The judge's skip; None is a hold by failed runs.
    pub(super) skip: Option<Skip>,
}

/// The judge's skip, a raw fact: `skip_move` maps its rule.
pub(super) struct Skip {
    pub(super) rule: String,
    /// The capability it names, empty on an agent-only verdict.
    pub(super) capability: String,
    pub(super) agent_only: bool,
    /// The rest of it reads as one the judge would start: S or M, clear, agent-only, one area.
    pub(super) fits: bool,
    pub(super) reason: Option<String>,
    pub(super) call: String,
}

impl Skip {
    fn why(&self) -> String {
        let reason = self.reason.as_deref().unwrap_or("no reason");
        format!("judge: {}: {reason}", self.rule)
    }
}

/// What the contract reads besides the board.
#[derive(Default)]
pub(super) struct Facts {
    /// The rows a live queue item names in `row:` or `takes:`.
    pub(super) linked: HashSet<Id>,
    /// Those of them no item has started, or put on a PR, yet.
    pub(super) queued: HashSet<Id>,
    /// The queue's items, and the gated phase rows of plans as items.
    pub(super) items: Vec<Value>,
    pub(super) gated: Vec<Value>,
    /// The live items with no row: a story row names one.
    pub(super) story: HashSet<String>,
    /// Why dispatch is off a project, or does not list it.
    pub(super) off: HashMap<String, String>,
    pub(super) unlisted: HashMap<String, String>,
    /// The draft projects among them, and their rows dispatch may start: a stage rollup and the rows under it.
    pub(super) drafts: HashSet<String>,
    pub(super) rollup: HashSet<Id>,
    /// Every row suggest lists, verdicts aside.
    pub(super) candidates: HashMap<Id, Value>,
    /// The row that ranks ahead of this one in its free area, and that area.
    pub(super) ahead: HashMap<Id, (String, String)>,
    pub(super) judged: HashMap<Id, Judged>,
    pub(super) gates: Gates,
    /// The words of the open asks.
    pub(super) asked: HashSet<String>,
    /// The pending machine waits by ask id, and whether each is late (`Ask::check_late`).
    pub(super) machine_waits: HashMap<String, bool>,
    /// Why a #plan row waits.
    pub(super) plan_wait: String,
    pub(super) profiles: Vec<String>,
    pub(super) plan_rules: Vec<String>,
    pub(super) human_rules: Vec<String>,
    /// The human-only keys of capabilities.md.
    pub(super) capabilities: Vec<String>,
}

/// A row's place in the contract.
struct State {
    state: &'static str,
    owner: &'static str,
    live: bool,
    why: String,
    /// `move` and what goes with it, in the order they print.
    more: Vec<(&'static str, String)>,
    /// The rows its #after/ gates name: chain reads the row unowned once one of them is.
    after: Vec<String>,
    /// The gated phase rows that own a started row: unowned once no one of them is live (ar-9104).
    after_any: Option<Vec<String>>,
    /// How the board counts it, read once the state is decided.
    group: Option<Group>,
}

fn st(state: &'static str, owner: &'static str, live: bool, why: impl Into<String>) -> State {
    State {
        state,
        owner,
        live,
        why: why.into(),
        more: Vec::new(),
        after: Vec::new(),
        after_any: None,
        group: None,
    }
}

impl State {
    fn with(mut self, key: &'static str, v: impl Into<String>) -> State {
        self.more.push((key, v.into()));
        self
    }

    fn after(mut self, ids: Vec<String>) -> State {
        self.after = ids;
        self
    }

    fn with_group(mut self, group: Group) -> State {
        self.group = Some(group);
        self
    }

    fn said(&self, key: &str) -> Option<&str> {
        let m = self.more.iter().find(|(k, _)| *k == key);
        m.map(|(_, v)| v.as_str())
    }

    fn moves(&self) -> Option<&str> {
        self.said("move")
    }
}

/// Who ends the hold of a project that is off or not started.
const STARTS_PROJECT: &str = "the human, by starting its project";

fn human(live: bool, why: impl Into<String>) -> State {
    st("human", "the human, by one ask", live, why)
}

/// A line on the decision sheet recommends the human sheet only when the act names a capabilities.md
/// key (ar-7830): `board owner` refuses that move without one (ar-12185), so a line with no key
/// recommends start, the move that is allowed (ar-12265).
fn sheet(why: impl Into<String>, rule: &str, capability: &str) -> State {
    let rec = match capability {
        "" => "start".to_string(),
        c => format!("sheet, capability: {c}"),
    };
    st("human", "the decision sheet, by route", false, why)
        .with("move", "sheet")
        .with("rule", rule)
        .with("cap", capability)
        .with("rec", rec)
}

fn shape(why: impl Into<String>) -> State {
    st("shaping", "a shaping item, by route", false, why).with("move", "shape")
}

/// `#a, #b`
fn hashed<'a>(tags: impl IntoIterator<Item = &'a str>) -> String {
    let tags: Vec<String> = tags.into_iter().map(|t| format!("#{t}")).collect();
    tags.join(", ")
}

/// A gate of a row that is not clear.
struct Open<'a> {
    tag: &'a str,
    dead: bool,
    why: &'a str,
}

impl Open<'_> {
    /// A dead gate route takes off: an #after/ on a row dropped or never filed (ar-7842), an #outbox/
    /// line that is gone (ar-8441), or a PR closed unmerged (ar-8776).
    fn lifts(&self) -> bool {
        self.dead
            && (self.tag.starts_with("outbox/")
                || (self.tag.starts_with("pr/") && self.why.contains(" closed unmerged, "))
                || (self.tag.starts_with("after/")
                    && (self.why.contains(": that row was dropped, ")
                        || self.why.ends_with(": no board row has that id"))))
    }

    fn after(&self) -> Option<String> {
        self.tag.strip_prefix("after/").map(str::to_string)
    }
}

/// The board under the contract, with what every row's read shares.
pub(super) struct Contract<'a> {
    facts: &'a Facts,
    board: &'a Value,
    ids: HashSet<&'a str>,
    keys: Keys,
    links: Ere,
    pr: Ere,
    id: Ere,
}

impl<'a> Contract<'a> {
    pub(super) fn new(facts: &'a Facts, board: &'a Value) -> Contract<'a> {
        let rows = board.at("rows").items().iter();
        Contract {
            facts,
            board,
            ids: rows.filter_map(|r| r.at("id").as_str()).collect(),
            keys: Keys::new(),
            links: Ere::new(r"(^|[[:space:]])#(of|after)/[^[:space:]]*"),
            pr: Ere::new(r"\b[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+#[0-9]+\b"),
            id: Ere::new(r"\b[a-z]{2,4}-[0-9]+\b"),
        }
    }

    /// `{board_unowned_rows, counts, rows, waiting}`: how many rows have no live owner, the count per
    /// state and owner, every row, those with no live owner first, and the group of each row its
    /// sheet holds in `## Waiting`, which the first three leave out, since dispatch takes none.
    pub(super) fn report(&self) -> Value {
        let rows = self.board.at("rows").items().iter();
        let rows = rows.filter(|r| self.reads(r)).map(|r| {
            let row = Row::new(self, r);
            let state = row.placed();
            let group = row.group(&state);
            (r, state.with_group(group))
        });
        let mut rows: Vec<(&Value, State)> = rows.collect();
        chain(&mut rows);
        let unowned = rows.iter().filter(|(_, s)| !s.live).count();
        let counts = counts(&rows);
        rows.sort_by_key(|(r, s)| {
            (
                s.live,
                s.state,
                json::field(r, "project"),
                json::field(r, "id"),
            )
        });
        Value::obj(vec![
            ("board_unowned_rows", json::count(unowned)),
            ("counts", counts),
            (
                "rows",
                Value::Arr(rows.iter().map(|(r, s)| shown(r, s)).collect()),
            ),
            ("waiting", self.waiting()),
        ])
    }

    /// Its gates are all that hold a row in Waiting. With none open it is next: release-waiting puts
    /// it back on its Tasks.
    fn waiting(&self) -> Value {
        let rows = self.board.at("waiting").items().iter();
        let held = rows.filter(|r| self.reads(r)).map(|r| {
            let id = json::field(r, "id");
            let open = open_gates(&self.facts.gates, &tags_of(r), id);
            let gates = open.iter().map(|g| (g.tag, g.dead)).collect();
            let mut out = vec![
                ("project", r.at("project").clone()),
                ("key", r.at("id").clone()),
            ];
            let row = (json::field(r, "project").to_string(), id.to_string());
            let group = group::held(gates, self.project_off(&row), &self.facts.machine_waits);
            out.extend(grouped(&group));
            if group.reason == DEAD_GATE {
                out.extend(stuck_move(r, &open));
            }
            Value::obj(out)
        });
        Value::Arr(held.collect())
    }

    /// Whether no agent may start `id` until its project is on: switched off, or a draft, whose rollup rows
    /// still start. One left out by a fault (no stage, repo or checkout) stays in view as the human's.
    fn project_off(&self, id: &Id) -> bool {
        let f = self.facts;
        f.off.contains_key(&id.0) || (f.drafts.contains(&id.0) && !f.rollup.contains(id))
    }

    fn reads(&self, row: &Value) -> bool {
        json::field(row, "owner") == "agent"
            && matches!(json::field(row, "state"), "open" | "doing")
            && row.at("id") != &Value::Null
            && self
                .facts
                .profiles
                .iter()
                .any(|p| p == json::field(row, "profile"))
    }

    /// The gate a waits skip names: `pr/<owner>/<repo>/<N>` for the first `<owner>/<repo>#<N>`, else
    /// `after/<id>` for the first row id not `own`, in each text in turn with its links cut.
    fn named_gate(&self, own: &str, texts: [&str; 2]) -> Option<String> {
        texts.iter().find_map(|text| {
            let text = self.links.replace(text, "", true);
            if let Some(pr) = self.pr.each(&text).first() {
                return Some(format!("pr/{}", pr.replacen('#', "/", 1)));
            }
            let mut ids = self.id.each(&text).into_iter();
            ids.find(|id| id != own).map(|id| format!("after/{id}"))
        })
    }
}

/// A board row and what its facts say of it.
struct Row<'a> {
    on: &'a Contract<'a>,
    row: &'a Value,
    id: Id,
    /// Its candidate, when suggest lists it.
    listed: Option<&'a Value>,
    off: &'a str,
    nobody: &'a str,
    open: Vec<Open<'a>>,
    /// The human answered an ask on the row.
    asked: bool,
    /// Its secrets no open ask names.
    unasked: Vec<&'a str>,
    /// Why each gate no live owner clears stays shut.
    bad: Vec<String>,
    /// What it needs before a worker can take it.
    shape: Vec<String>,
    keyed: bool,
    movable: bool,
    failed: bool,
    skip: Option<&'a Skip>,
}

/// Those of `tags` that are gates not clear for the row `id`.
fn open_gates<'a>(gates: &'a Gates, tags: &[&'a str], id: &str) -> Vec<Open<'a>> {
    let open = tags.iter().filter_map(|&tag| {
        let (state, why) = gates.of(tag, id).filter(|(state, _)| *state != "clear")?;
        let dead = state == "dead";
        Some(Open { tag, dead, why })
    });
    open.collect()
}

fn tags_of(row: &Value) -> Vec<&str> {
    let tags = row.or("tags_cased", row.at("tags"));
    tags.items().iter().filter_map(Value::as_str).collect()
}

impl<'a> Row<'a> {
    fn new(on: &'a Contract<'a>, row: &'a Value) -> Row<'a> {
        let f = on.facts;
        let id: Id = (
            json::field(row, "project").into(),
            json::field(row, "id").into(),
        );
        let listed = f.candidates.get(&id);
        let field = |k: &str| listed.map_or("", |r| json::field(r, k));
        let tags = tags_of(row);
        let gate = |t: &str| f.gates.of(t, &id.1);
        let open = open_gates(&f.gates, &tags, &id.1);
        let bare = |t: &&&str| t.strip_prefix("ask/").is_some_and(|id| !id.contains('/'));
        let mut asks = tags.iter().filter(bare);
        let asked = asks.any(|t| gate(t).is_some_and(|g| g.0 == "clear"));
        let area = format!("{}({})", json::field(row, "type"), row.at("area").text());
        let raw = row.or("raw", row.at("text")).as_str().unwrap_or("");
        let keyed = on.keys.keyed(raw);
        let mut out = Row {
            open,
            movable: !agent_core::rows::is_epic(Some(json::field(row, "type")))
                && !keyed
                && area != "check(epics)",
            shape: shape_needs(row, listed, &tags),
            off: field("off"),
            nobody: field("nobody"),
            unasked: Vec::new(),
            bad: Vec::new(),
            failed: false,
            skip: None,
            on,
            row,
            id,
            listed,
            asked,
            keyed,
        };
        out.judge();
        out.shut();
        out
    }

    /// The verdict in force on it. A gated row is committed work, so its skip is dropped, save a
    /// compliance skip, of any text since, no sign-off lifts (ar-10537).
    fn judge(&mut self) {
        let Some(r) = self.listed else { return };
        let Some(j) = self.on.facts.judged.get(&self.id) else {
            return;
        };
        let covers = |said: &str, k: &str| said == "*" || said == json::field(r, k);
        let in_force = covers(&j.line, "line") && covers(&j.dsig, "dsig");
        self.failed = in_force && j.skip.is_none();
        self.skip = j.skip.as_ref().filter(|s| {
            if r.at("gated") == &Value::Bool(true) {
                unsigned_rule(r, &s.rule)
            } else {
                in_force
            }
        });
    }

    /// Read which open gates nothing clears. A secret is asked for when an open ask names its entry
    /// as a whole word, or the human answered an ask on the row.
    fn shut(&mut self) {
        let named = |tag: &str| {
            let entry = tag.rsplit('/').next().unwrap_or("");
            self.on.facts.asked.contains(entry)
        };
        let secrets = self
            .open
            .iter()
            .filter(|g| g.tag.starts_with("rbw/") && !g.dead && !self.asked && !named(g.tag));
        let unasked: Vec<&str> = secrets.map(|g| g.tag).collect();
        let shut = self.open.iter().filter_map(|g| {
            let t = g.tag;
            if g.dead {
                Some(format!("#{t} never clears: {}", g.why))
            } else if t.starts_with("hold/row-") {
                let why = "holds this one row, and no ask puts it to the human";
                Some(format!("#{t} {why}"))
            } else if unasked.contains(&t) {
                Some(format!("#{t} has no open ask for the human to add it"))
            } else {
                None
            }
        });
        self.bad = shut.collect();
        self.unasked = unasked;
    }

    fn after(&self) -> Vec<String> {
        self.open.iter().filter_map(Open::after).collect()
    }

    fn needs_shaping(&self) -> String {
        format!("needs shaping ({})", self.shape.join(", "))
    }

    fn only_plan(&self) -> bool {
        self.shape == ["#plan"]
    }

    /// The first state that fits.
    fn state(&self) -> State {
        self.started()
            .or_else(|| self.not_listed())
            .or_else(|| self.waiting())
            .or_else(|| self.unread())
            .or_else(|| self.shaping())
            .or_else(|| self.held())
            .or_else(|| self.skipped())
            .unwrap_or_else(|| self.ready())
    }

    /// Work under way. A started row no live item names takes move settle: its item ended during the
    /// pass, and route runs reap's settle on it (ar-8999). One an item or a plan's gated row owns is
    /// theirs, since the orphan pass never settles it (ar-9104).
    fn started(&self) -> Option<State> {
        let f = self.on.facts;
        if f.linked.contains(&self.id) {
            return Some(st("started", "its queue item", true, ""));
        }
        let children = self.on.board.at("open_of").at(&self.id.1);
        if children.as_f64().is_some_and(|n| n > 0.0) {
            let why = format!("{} open child row(s)", children.text());
            return Some(st("parent", "its child rows", true, why));
        }
        if json::field(self.row, "state") != "doing" {
            return None;
        }
        Some(match started_owner(self.row, &f.items, &f.gated) {
            Some(Started::Item) => {
                let owner = "the queue item that holds it or its plan";
                st("started", owner, true, "")
            }
            Some(Started::Gated(rows)) => {
                let mut s = st("started", "the gated phase row of its plan", true, "");
                s.after_any = Some(rows);
                s
            }
            None => {
                let why = "started with no live queue item";
                st("started", "reap, by route", false, why).with("move", "settle")
            }
        })
    }

    fn not_listed(&self) -> Option<State> {
        let (f, project) = (self.on.facts, &self.id.0);
        if let Some(off) = f.off.get(project) {
            return Some(self.held_by("project off", STARTS_PROJECT, off));
        }
        if self.listed.is_some() {
            return None;
        }
        Some(match f.unlisted.get(project) {
            Some(why) => {
                let why = format!("dispatch does not list project {project}: {why}");
                self.held_by("human", STARTS_PROJECT, &why)
            }
            None => {
                let why = "dispatch does not list it, though it lists its project";
                st("none", "none", false, why)
            }
        })
    }

    /// A gate route takes off, an open ask that decides a row to shape, and an #after/ that can still
    /// clear, ahead of shaping: bk-315 read shaping while promote waited on bk-308.
    fn waiting(&self) -> Option<State> {
        let dead: Vec<&str> = self
            .open
            .iter()
            .filter(|g| g.lifts())
            .map(|g| g.tag)
            .collect();
        if !dead.is_empty() {
            return Some(ungate(&dead));
        }
        let asks = self.open.iter().any(|g| g.tag.starts_with("ask/"));
        if !self.shape.is_empty() && asks {
            let why = if self.bad.is_empty() {
                let gates = hashed(self.open.iter().map(|g| g.tag));
                let needs = self.needs_shaping();
                format!("{needs}, which its open ask decides: {gates}")
            } else {
                self.bad.join("; ")
            };
            return Some(human(self.bad.is_empty(), why).after(self.after()));
        }
        let after = |g: &Open| g.tag.starts_with("after/") && !g.dead;
        self.open.iter().any(after).then(|| self.gated())
    }

    /// A row no worker or judge reads on its lane, and the judge's skip where it names the sheet or
    /// a gate. A `why` names a tag without its #, since a sheet line drops #words.
    fn unread(&self) -> Option<State> {
        if let Some(m) = self.nobody.strip_prefix("tier3 skip: ") {
            let named = match m.strip_prefix('#') {
                Some(tag) => format!("its row is tagged {tag}"),
                None => format!("its row is kind {}", m.trim_start_matches("kind/")),
            };
            let why = format!("{named}, on the human-merge list (DISPATCH_T3_SKIP)");
            return Some(self.held_by(
                "human",
                "the human, by clearing its human-merge requirement",
                &why,
            ));
        }
        let named = self
            .skip_moved()
            .filter(|s| self.open.is_empty() && matches!(s.moves(), Some("sheet" | "gate")));
        if named.is_some() {
            return named;
        }
        self.off.starts_with("kind ").then(|| {
            let why = format!("{}, so no worker or judge reads it on the lane", self.off);
            self.held_by("human", "the human, by turning its kind on", &why)
        })
    }

    /// A row behind a gate of its own reads that gate, since promote refuses it until it clears.
    fn shaping(&self) -> Option<State> {
        let plan = &self.on.facts.plan_wait;
        if self.shape.is_empty() {
            return None;
        }
        Some(if self.planner_has_it() {
            st("shaping", "the planner", true, plan)
        } else if !self.open.is_empty() {
            self.gated()
        } else if !self.movable {
            let why = format!("{}, and no route moves this row", self.needs_shaping());
            st("shaping", "the planner", false, why)
        } else if self.only_plan() {
            shape(plan)
        } else {
            shape(self.needs_shaping())
        })
    }

    fn held(&self) -> Option<State> {
        if !self.off.is_empty() && !self.off.starts_with("held by the ") {
            Some(st("none", "none", false, self.off))
        } else if !self.nobody.is_empty() && !self.nobody.starts_with("tier3 only:") {
            let why = format!("no worker takes it: {}", self.nobody);
            Some(self.held_by("human", "the human, by giving it a worker", &why))
        } else if !self.open.is_empty() {
            Some(self.gated())
        } else if !self.off.is_empty() {
            Some(st("waits", "the clearer of its gate", true, self.off))
        } else {
            None
        }
    }

    fn skipped(&self) -> Option<State> {
        if self.failed {
            let held = "held by its failed runs (DISPATCH_FIX_TRIES, or one marked hold)";
            let why = format!("{held}, and no ask puts it to the human");
            return Some(human(false, why));
        }
        let skip = self.skip?;
        let s = if self.movable {
            return self.skip_moved();
        } else if self.keyed {
            st(
                "skipped",
                "fleet-triage triage, its route",
                true,
                skip.why(),
            )
        } else {
            let why = format!("{}, and no route moves an epic", skip.why());
            st("skipped", "none", false, why)
        };
        Some(judged_by(s, skip))
    }

    fn ready(&self) -> State {
        // promote refuses the row while another item changes its file (past_files)
        let wait = self.listed.map_or("", |r| json::field(r, "gate_wait"));
        if let Some(by) = file_changer(wait) {
            return st("waits", "the item that changes its file", true, wait).with("file", by);
        }
        match self.on.facts.ahead.get(&self.id) {
            Some((ahead, area)) => {
                let project = self.id.0.to_ascii_lowercase();
                let why = format!("{ahead} ranks ahead of it in area {project}/{area}, and fill starts one row an area");
                st("waits", "the row ahead in its area", true, why).with("ahead", ahead)
            }
            None => st("ready", "dispatch", true, ""),
        }
    }

    /// The state the judge's skip gives a row route can move, by its rule (policy.md "Always skip").
    fn skip_moved(&self) -> Option<State> {
        let skip = self.skip.filter(|_| self.movable)?;
        let (f, why) = (self.on.facts, skip.why());
        let has = |rules: &[String], r: &str| rules.iter().any(|x| x == r);
        let s = if skip.rule == "waits" {
            match self.waits_gate(skip) {
                Some(gate) => {
                    let why = format!("{why}, to be gated #{gate}");
                    st("waits", "the clearer of its gate, by route", false, why)
                        .with("move", "gate")
                        .with("gate", gate)
                }
                None => shape(format!("{why}, and it names no gate it can wait on")),
            }
        } else if has(&f.plan_rules, &skip.rule) {
            shape(why)
        } else if has(&f.human_rules, &skip.rule) {
            let cap = skip.capability.as_str();
            if has(&f.capabilities, cap) {
                sheet(format!("{why} ({cap})"), &skip.rule, cap)
            } else if !cap.is_empty() {
                // a decision class is a choice: an ask its brief posts, never a sheet row
                let ask = format!("a {cap} decision, which is an ask, not a sheet line");
                shape(format!("{why}, and its human step is {ask}"))
                    .with("rec", "ask")
                    .with("cap", cap)
            } else if skip.rule == "compliance" && !skip.agent_only {
                sheet(why, &skip.rule, "")
            } else {
                shape(format!("{why}, and it names no person"))
            }
        } else {
            st(
                "skipped",
                "none",
                false,
                format!("{why}: a rule no route maps"),
            )
        };
        Some(judged_by(s, skip))
    }

    /// The gate a waits skip puts on the row, when the judge read the rest as one it would start and
    /// an #after/ names a row on the board.
    fn waits_gate(&self, skip: &Skip) -> Option<String> {
        let raw = self.row.or("raw", self.row.at("text"));
        let body = super::board::strip_box(raw.as_str().unwrap_or(""));
        let body = body.split("<!--").next().unwrap_or("");
        let reason = skip.reason.as_deref().unwrap_or("");
        let gate = self.on.named_gate(&self.id.1, [reason, body])?;
        let there = gate
            .strip_prefix("after/")
            .is_none_or(|id| self.on.ids.contains(id));
        (skip.fits && there).then_some(gate)
    }

    fn gated(&self) -> State {
        let secret = !self.unasked.is_empty() && self.bad.len() == self.unasked.len();
        if secret && self.movable {
            return self.secret_sheet().after(self.after());
        }
        let theirs = |g: &Open| {
            let kinds = ["ask", "rbw", "hold/row-", "hold/human-"];
            kinds.iter().any(|k| g.tag.starts_with(k))
        };
        let live = self.bad.is_empty();
        let why = if live {
            hashed(self.open.iter().map(|g| g.tag))
        } else {
            self.bad.join("; ")
        };
        let s = if self.open.iter().any(theirs) {
            human(live, why)
        } else {
            st("waits", "the clearer of its gate", live, why)
        };
        s.after(self.after())
    }

    /// A row whose only fault is a secret nobody asked for joins the decision sheet, its line naming
    /// the secret (mighty-dawn P12).
    fn secret_sheet(&self) -> State {
        let entry = |t: &&str| t["rbw/".len()..].trim_start_matches('/').to_string();
        let entries: Vec<String> = self.unasked.iter().map(entry).collect();
        let entries = entries.join(", ");
        let mut why = format!("no ask puts its secret to the human: {entries} not in rbw yet");
        if !self.shape.is_empty() {
            why += &format!("; it also {}", self.needs_shaping());
        }
        if self.off.starts_with("kind ") {
            why += &format!("; {}", self.off);
        }
        sheet(why, "rbw", "")
    }

    /// A row its project, its kind or the worker list holds: it waits on nothing but that, or on a gate
    /// of its own, and no answer on a decision sheet starts it, so it joins none (ar-12140).
    fn held_by(&self, state: &'static str, owner: &'static str, why: &str) -> State {
        if self.open.is_empty() {
            st(state, owner, true, why)
        } else {
            self.gated()
        }
    }

    /// Its state, with the link of an open item's unlinked story row (its last `item: <slug>` detail),
    /// since until then that line is the only link and a rebrief loses it (ar-7563, ar-6518). The row
    /// keeps its state and why, so a link that fails never takes a live row off dispatch; a shape or
    /// sheet row reads story instead, and any other move runs first.
    fn placed(&self) -> State {
        let s = self.state();
        let f = self.on.facts;
        let details = self.row.at("details").items().iter().rev();
        let mut named = details.filter_map(|d| d.as_str()?.strip_prefix("item: "));
        let item = named.next().filter(|i| f.story.contains(*i));
        let (Some(item), "open", false) = (
            item,
            json::field(self.row, "state"),
            f.linked.contains(&self.id),
        ) else {
            return s;
        };
        let s = match s.moves() {
            None => s,
            Some("shape" | "sheet") => {
                let why = format!("the story row of open item {item}, which has no row");
                st("story", "its queue item, by a link", false, why)
            }
            Some(_) => return s,
        };
        s.with("move", "link").with("item", item)
    }

    fn group(&self, s: &State) -> Group {
        group::of(&group::Facts {
            state: s.state,
            off: self.on.project_off(&self.id),
            queued: self.on.facts.queued.contains(&self.id),
            open: (self.open.iter())
                .map(|g| (g.tag, g.dead && !g.lifts()))
                .collect(),
            coming: s.said("gate"),
            ahead: s.said("ahead"),
            file: s.said("file"),
            besides: self.besides(s),
            machine_waits: Some(&self.on.facts.machine_waits),
        })
    }

    /// The judge's skip outlives its gates: only a person's word lifts it.
    fn unsigned(&self) -> bool {
        let rule = self.skip.map(|s| s.rule.as_str());
        self.listed
            .zip(rule)
            .is_some_and(|(r, rule)| unsigned_rule(r, rule))
    }

    /// Why a row that needs a plan or a smaller size has not got it: the planner has yet to write it,
    /// only the human moves the row, or no route shapes it.
    fn unshaped(&self, s: &State) -> &'static str {
        if s.state == "human" {
            "yours"
        } else if self.movable || self.planner_has_it() {
            "plan"
        } else {
            "unplanned"
        }
    }

    /// The planner writes the row's plan by itself; its line says why ("..., but <why>") once it is off.
    fn planner_has_it(&self) -> bool {
        self.only_plan() && !self.on.facts.plan_wait.contains(", but")
    }

    /// What would still keep the row from starting with its gates clear, for its group's reason.
    fn besides(&self, s: &State) -> Option<(&'static str, &'a str)> {
        let f = self.on.facts;
        if self.listed.is_none() && f.unlisted.contains_key(&self.id.0) {
            Some(("project", ""))
        } else if self.listed.is_none() {
            Some(("unlisted", ""))
        } else if s.moves() == Some("sheet") {
            Some(("ask", ""))
        } else if !self.shape.is_empty() || s.state == "shaping" {
            Some((self.unshaped(s), ""))
        } else if self.failed {
            Some(("failed", ""))
        } else if let Some(hold) = self.off.strip_prefix("held by the ") {
            Some(("hold", hold.split(' ').next().unwrap_or("")))
        } else if self.unsigned() {
            Some(("signoff", ""))
        } else if s.state == "skipped" {
            Some(("judge", ""))
        } else if s.state == "human"
            || self.off.starts_with("kind ")
            || !(self.nobody.is_empty() || self.nobody.starts_with("tier3 only:"))
        {
            Some(("yours", ""))
        } else {
            None
        }
    }
}

fn judged_by(s: State, skip: &Skip) -> State {
    s.with("judge_rule", &skip.rule)
        .with("judge_call", &skip.call)
}

fn shape_needs(row: &Value, listed: Option<&Value>, tags: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let planned = listed.is_some_and(|r| r.at("plan") == &Value::Bool(true));
    if planned || tags.contains(&"plan") {
        out.push("#plan".to_string());
    }
    if agent_core::rows::is_epic(Some(json::field(row, "type"))) {
        return out;
    }
    let size = json::field(row, "size").to_ascii_uppercase();
    if matches!(size.as_str(), "L" | "XL") {
        out.push(format!("size {size}"));
    }
    if row.at("unbriefed") == &Value::Bool(true) {
        out.push("no brief".to_string());
    }
    out
}

/// Route takes the gates off and the judge reads the row again.
fn ungate(dead: &[&str]) -> State {
    let of = |kind: &'static str| dead.iter().copied().filter(move |t| t.starts_with(kind));
    let after = hashed(of("after/"));
    let mut why = Vec::new();
    if !after.is_empty() {
        why.push(format!("{after} waits on a row dropped or never filed"));
    }
    why.extend(of("outbox/").map(|t| {
        let gone = "triage filed it and the rewrite missed, or it was dropped";
        format!("#{t} waits on an outbox line no longer there ({gone})")
    }));
    why.extend(of("pr/").map(|t| format!("#{t} waits on a PR closed unmerged")));
    let then = "route takes the gate off, and the judge reads the row again (or gates it on the open rows that took over that work)";
    let why = format!("{}: {then}", why.join("; "));
    st("waits", "the judge, by route", false, why)
        .with("move", "ungate")
        .with("gate", dead.join(" "))
}

/// The least fixpoint over #after/ links between agent rows: a row waiting on one whose owner is not
/// live is not live either, a cycle included. An id outside these rows counts as live.
fn chain(rows: &mut [(&Value, State)]) {
    let by: HashMap<&str, usize> = rows
        .iter()
        .enumerate()
        .map(|(n, (r, _))| (json::field(r, "id"), n))
        .collect();
    let mut ok: HashSet<&str> = HashSet::new();
    let here = |ids: &[String]| -> Vec<String> {
        let ids = ids.iter().filter(|i| by.contains_key(i.as_str()));
        ids.cloned().collect()
    };
    loop {
        let holds = |id: &String| ok.contains(id.as_str());
        let grown: Vec<&str> = by
            .iter()
            .filter(|(id, _)| !ok.contains(*id))
            .filter(|(_, n)| {
                let s = &rows[**n].1;
                let any = s.after_any.as_ref().is_none_or(|ids| {
                    let known = here(ids);
                    known.len() < ids.len() || known.iter().any(holds)
                });
                s.live && any && here(&s.after).iter().all(holds)
            })
            .map(|(id, _)| *id)
            .collect();
        if grown.is_empty() {
            break;
        }
        ok.extend(grown);
    }
    for (row, s) in rows.iter_mut() {
        if !s.live || ok.contains(json::field(row, "id")) {
            continue;
        }
        let any = s.after_any.as_deref().unwrap_or_default();
        let deps = [here(&s.after), here(any)].concat();
        let shut = deps.iter().filter(|d| !ok.contains(d.as_str()));
        let shut: Vec<String> = shut.map(|d| format!("#after/{d}")).collect();
        s.live = false;
        s.why = format!("{}, whose owner is not live", shut.join(", "));
    }
}

fn counts(rows: &[(&Value, State)]) -> Value {
    let mut by: BTreeMap<(&str, &str), (usize, usize)> = BTreeMap::new();
    for (_, s) in rows {
        let n = by.entry((s.state, s.owner)).or_default();
        n.0 += 1;
        n.1 += usize::from(!s.live);
    }
    let count = |((state, owner), (rows, unowned)): ((&str, &str), (usize, usize))| {
        Value::obj(vec![
            ("state", Value::Str(state.into())),
            ("owner", Value::Str(owner.into())),
            ("rows", json::count(rows)),
            ("unowned", json::count(unowned)),
        ])
    };
    Value::Arr(by.into_iter().map(count).collect())
}

/// The move of a row in `## Waiting` whose gate can never clear: onto its project's decision sheet,
/// recommended `sheet` since the question that gate guarded may still matter, with its dead gates
/// to come off in the same write. route (routerows.rs) takes it; nothing else moves a Waiting row.
fn stuck_move(row: &Value, open: &[Open<'_>]) -> [(&'static str, Value); 6] {
    let str = |t: &str| Value::Str(t.to_string());
    let dead: Vec<&str> = open.iter().filter(|g| g.dead).map(|g| g.tag).collect();
    let why = format!(
        "its gate {} can never clear, and holds the row in Waiting",
        hashed(dead.iter().copied())
    );
    [
        ("move", str("sheet")),
        ("rec", str("sheet")),
        ("gate", str(&dead.join(" "))),
        ("why", str(&why)),
        ("profile", row.at("profile").clone()),
        ("raw", row.at("raw").clone()),
    ]
}

/// A group as the record holds it.
fn grouped(g: &Group) -> [(&'static str, Value); 3] {
    let said = [("group", g.group), ("reason", g.reason), ("on", &g.on)];
    said.map(|(k, v)| (k, Value::Str(v.to_string())))
}

/// The row as the record holds it.
fn shown(row: &Value, s: &State) -> Value {
    let text = row.or("text", row.at("raw")).as_str().unwrap_or("");
    let text = super::board::strip_box(text);
    let text = text.split_once("<!--").map_or(text, |(t, _)| t.trim_end());
    let str = |t: &str| Value::Str(t.to_string());
    let mut out = vec![
        ("project", row.at("project").clone()),
        ("key", row.at("id").clone()),
        ("profile", str(json::field(row, "profile"))),
        ("text", str(text)),
        ("state", str(s.state)),
        ("owner", str(s.owner)),
        ("live", Value::Bool(s.live)),
        ("why", str(&s.why)),
    ];
    if let Some(g) = &s.group {
        out.extend(grouped(g));
    }
    out.extend(s.more.iter().map(|(k, v)| (*k, str(v))));
    Value::obj(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json::field;

    /// `key state live move` of each row, in the report's order.
    fn read(facts: &Facts, rows: &str) -> Vec<String> {
        let board = json::parse(&format!(r#"{{"rows":[{rows}],"open_of":{{"gm-9":2}}}}"#)).unwrap();
        let report = Contract::new(facts, &board).report();
        let rows = report.at("rows").items().iter();
        rows.map(|r| {
            let of = |k| json::field(r, k);
            let (key, state, live) = (of("key"), of("state"), r.at("live").truthy());
            format!("{key} {state} {live} {}", of("move"))
        })
        .collect()
    }

    fn row(id: &str, more: &str) -> String {
        format!(
            r#"{{"owner":"agent","state":"open","profile":"bnb","project":"game","id":"{id}","type":"fix","raw":"- [ ] fix(game): x <!-- id:{id} -->"{more}}}"#
        )
    }

    /// Facts under which dispatch lists each of `ids` and `gates` are the gates of the pass.
    fn facts(ids: &[&str], gates: &[[&str; 3]]) -> Facts {
        let line = |g: &[&str; 3]| format!("{}\x1f\x1f\n", g.join("\x1f"));
        let gates: String = gates.iter().map(line).collect();
        let listed = |id: &&str| (("game".to_string(), id.to_string()), Value::obj(vec![]));
        Facts {
            candidates: ids.iter().map(listed).collect(),
            gates: Gates::parse(&format!("\x1e{gates}")),
            profiles: vec!["bnb".into()],
            plan_rules: vec!["split".into()],
            human_rules: vec!["auth".into(), "compliance".into()],
            capabilities: vec!["physical".into()],
            ..Facts::default()
        }
    }

    #[test]
    fn a_row_reads_the_first_state_that_fits() {
        let mut f = facts(&["gm-1", "gm-2", "gm-5", "gm-9"], &[]);
        f.linked.insert(("game".into(), "gm-2".into()));
        f.off.insert("off".into(), "switched off".into());
        let rows = [
            row("gm-1", ""),
            row("gm-2", r#","size":"L""#),
            row("gm-3", ""),
            row("gm-4", "").replace(r#""open""#, r#""done""#),
            row("gm-5", r#","size":"L""#),
            row("gm-9", r#","size":"L""#),
            row("of-1", "").replace(r#""game""#, r#""off""#),
        ];
        let mut read = read(&f, &rows.join(","));
        read.sort();
        assert_eq!(
            read,
            [
                "gm-1 ready true ",
                "gm-2 started true ",
                "gm-3 none false ",
                "gm-5 shaping false shape",
                "gm-9 parent true ",
                "of-1 project off true ",
            ]
        );
    }

    #[test]
    fn each_row_carries_its_group_and_a_date_is_it_only_when_nothing_else_is_left() {
        let at = ["at/2026-12-31/0900", "pending", "waits"];
        let mut f = facts(&["gm-1", "gm-2", "gm-3", "gm-4", "gm-5", "gm-7"], &[at]);
        f.linked.insert(("game".into(), "gm-2".into()));
        // a skip only a person lifts outlives the date (ar-10537)
        let skip = Skip {
            rule: "compliance".into(),
            capability: String::new(),
            agent_only: false,
            fits: true,
            reason: None,
            call: "c1".into(),
        };
        let judged = Judged {
            line: "*".into(),
            dsig: "*".into(),
            skip: Some(skip),
        };
        f.judged.insert(("game".into(), "gm-7".into()), judged);
        f.ahead.insert(
            ("game".into(), "gm-5".into()),
            ("gm-1".into(), "jump".into()),
        );
        f.off.insert("off".into(), "switched off".into());
        let dated = r#","tags":["at/2026-12-31/0900"]"#;
        let rows = [
            row("gm-1", ""),
            row("gm-2", dated),
            row("gm-3", dated),
            row("gm-4", &format!(r#"{dated},"size":"L""#)),
            row("gm-5", ""),
            // dispatch lists its project and not the row
            row("gm-6", dated),
            row("gm-7", dated),
            row("of-1", dated).replace(r#""game""#, r#""off""#),
        ];
        let board = json::parse(&format!(r#"{{"rows":[{}]}}"#, rows.join(","))).unwrap();
        let report = Contract::new(&f, &board).report();
        let said = |r: &Value| ["key", "group", "reason", "on"].map(|k| field(r, k).to_string());
        let mut read: Vec<String> = report
            .at("rows")
            .items()
            .iter()
            .map(|r| said(r).join(" "))
            .collect();
        read.sort();
        assert_eq!(
            read,
            [
                "gm-1 next  ",
                "gm-2 started  ",
                "gm-3 scheduled date 2026-12-31/0900",
                "gm-4 planned plan ",
                "gm-5 planned area gm-1",
                "gm-6 stuck unlisted ",
                "gm-7 human signoff ",
                "of-1 off off ",
            ]
        );
    }

    /// No route moves a check(epics) row, so one too big to start is a fault, not planned work.
    #[test]
    fn a_row_no_route_will_split_is_stuck_and_one_the_planner_takes_is_planned() {
        let f = facts(&["gm-1", "gm-2"], &[]);
        let big = r#","size":"L""#;
        let epics = row("gm-1", big).replace(r#""type":"fix""#, r#""type":"check","area":"epics""#);
        let rows = format!(r#"{{"rows":[{epics},{}]}}"#, row("gm-2", big));
        let report = Contract::new(&f, &json::parse(&rows).unwrap()).report();
        let said = |r: &Value| ["key", "group", "reason"].map(|k| field(r, k)).join(" ");
        let mut read: Vec<String> = report.at("rows").items().iter().map(said).collect();
        read.sort();
        assert_eq!(read, ["gm-1 stuck unplanned", "gm-2 planned plan"]);
    }

    /// promote refuses it, so counted ready it sat there pass after pass (ar-12138).
    #[test]
    fn a_row_whose_file_another_item_changes_waits_on_that_item_and_is_not_next() {
        let mut f = facts(&["gm-1", "gm-2"], &[]);
        let wait = "waits on file a/b.rs, which gm-9 changes";
        let listed = Value::obj(vec![("gate_wait", Value::Str(wait.into()))]);
        f.candidates.insert(("game".into(), "gm-1".into()), listed);
        let rows = [row("gm-1", ""), row("gm-2", "")].join(",");
        let board = json::parse(&format!(r#"{{"rows":[{rows}]}}"#)).unwrap();
        let report = Contract::new(&f, &board).report();
        let said =
            |r: &Value| ["key", "state", "group", "reason", "on"].map(|k| field(r, k).to_string());
        let mut read: Vec<String> = (report.at("rows").items().iter())
            .map(|r| said(r).join(" "))
            .collect();
        read.sort();
        assert_eq!(read, ["gm-1 waits planned file gm-9", "gm-2 ready next  "]);
    }

    /// Uncounted, 127 rows sat in Waiting that no surface showed, 23 of them never to start.
    #[test]
    fn a_row_held_in_waiting_has_its_group_and_is_in_no_other_part_of_the_report() {
        let f = facts(
            &["gm-1"],
            &[
                ["ask/k1", "dead", "that ask was cancelled"],
                ["ask/k2", "pending", "waits"],
                ["ask/k3", "clear", ""],
                ["after/gm-8", "dead", "after gm-8: no board row has that id"],
            ],
        );
        let held = |id: &str, tag: &str| row(id, &format!(r#","tags":["{tag}"]"#));
        let waiting = [
            held("gm-2", "ask/k1"),
            held("gm-3", "ask/k2"),
            held("gm-4", "ask/k3"),
            // on the board route takes this gate off; nothing does in Waiting
            held("gm-5", "after/gm-8"),
            held("gm-6", "ask/k2").replace(r#""agent""#, r#""me""#),
        ];
        let board = json::parse(&format!(
            r#"{{"rows":[{}],"waiting":[{}]}}"#,
            row("gm-1", ""),
            waiting.join(",")
        ));
        let report = Contract::new(&f, &board.unwrap()).report();
        let said = |r: &Value| ["key", "group", "on"].map(|k| field(r, k)).join(" ");
        let read: Vec<String> = report.at("waiting").items().iter().map(said).collect();
        assert_eq!(
            read,
            [
                "gm-2 stuck ask/k1",
                "gm-3 human k2",
                "gm-4 next ",
                "gm-5 stuck after/gm-8",
            ]
        );
        assert_eq!(report.at("rows").items().len(), 1);
        assert_eq!(report.at("board_unowned_rows").f(), 0.0);
    }

    /// They read planned and waiting on the human, so the board held 9 rows no agent could start (2026-12-30).
    #[test]
    fn a_row_of_an_off_or_draft_project_is_off_on_the_board_and_in_waiting_until_its_project_is_on()
    {
        let gates = [["after/gm-8", "pending", "waits"]];
        let mut f = facts(&["gm-1"], &gates);
        let on = |id: &str, project: &str| {
            row(id, r#","tags":["after/gm-8"]"#).replace(r#""game""#, &format!(r#""{project}""#))
        };
        let (rows, waiting) = (
            [
                row("gm-1", ""),
                on("of-1", "off"),
                on("dr-1", "draft"),
                row("ba-1", "").replace(r#""game""#, r#""bare""#),
            ]
            .join(","),
            [
                on("of-2", "off"),
                on("dr-2", "draft"),
                on("dr-3", "draft"),
                on("gm-2", "game"),
            ]
            .join(","),
        );
        let board = json::parse(&format!(r#"{{"rows":[{rows}],"waiting":[{waiting}]}}"#)).unwrap();
        let read = |f: &Facts| -> Vec<String> {
            let report = Contract::new(f, &board).report();
            let said = |r: &Value| ["key", "group"].map(|k| field(r, k)).join(" ");
            let mut read: Vec<String> = ["rows", "waiting"]
                .iter()
                .flat_map(|part| report.at(part).items().iter().map(said).collect::<Vec<_>>())
                .collect();
            read.sort();
            read
        };
        f.off.insert("off".into(), "switched off".into());
        f.unlisted.insert("draft".into(), "it is a draft".into());
        f.unlisted.insert("bare".into(), "no checkout".into());
        f.drafts.insert("draft".into());
        f.rollup.insert(("draft".into(), "dr-3".into()));
        assert_eq!(
            read(&f),
            [
                "ba-1 human",
                "dr-1 off",
                "dr-2 off",
                "dr-3 planned",
                "gm-1 next",
                "gm-2 planned",
                "of-1 off",
                "of-2 off"
            ]
        );
        f.off.clear();
        f.drafts.clear();
        assert!(
            read(&f).iter().all(|r| !r.ends_with(" off")),
            "back once on"
        );
    }

    /// A stuck row stayed in Waiting unseen: only the human can say what its dead question guarded.
    #[test]
    fn a_stuck_waiting_row_moves_to_the_sheet_with_its_dead_gates_and_no_other_row_moves() {
        let f = facts(
            &["gm-1"],
            &[
                ["ask/k1", "dead", "that ask was cancelled"],
                ["ask/k2", "pending", "waits"],
                ["after/gm-8", "dead", "after gm-8: no board row has that id"],
            ],
        );
        let held = |id: &str, tags: &str| row(id, &format!(r#","tags":[{tags}]"#));
        let waiting = [
            held("gm-2", r#""ask/k2","ask/k1","after/gm-8""#),
            held("gm-3", r#""ask/k2""#),
        ];
        let board = json::parse(&format!(
            r#"{{"rows":[{}],"waiting":[{}]}}"#,
            row("gm-1", ""),
            waiting.join(",")
        ));
        let report = Contract::new(&f, &board.unwrap()).report();
        let read = |r: &Value| {
            ["key", "move", "rec", "gate"]
                .map(|k| field(r, k))
                .join(" ")
        };
        let read: Vec<String> = report.at("waiting").items().iter().map(read).collect();
        assert_eq!(read, ["gm-2 sheet sheet ask/k1 after/gm-8", "gm-3   "]);
    }

    #[test]
    fn a_row_gated_on_one_with_no_live_owner_is_unowned_and_a_cycle_too() {
        let pending = |id: &'static str| [id, "pending", "waits"];
        let gates = ["after/gm-1", "after/gm-2", "after/gm-3", "after/gm-5"].map(pending);
        let f = facts(&["gm-1", "gm-2", "gm-4", "gm-5", "gm-6"], &gates);
        let after = |id: &str, on: &str| row(id, &format!(r#","tags":["after/{on}"]"#));
        let rows = [
            row("gm-1", ""),
            after("gm-2", "gm-1"),
            row("gm-3", ""),
            after("gm-4", "gm-3"),
            after("gm-5", "gm-5"),
            after("gm-6", "gm-2"),
        ];
        // gm-3 is listed nowhere, so gm-4 waits on nobody; gm-2 and gm-6 wait on a ready row
        let mut read = read(&f, &rows.join(","));
        read.sort();
        assert_eq!(
            read,
            [
                "gm-1 ready true ",
                "gm-2 waits true ",
                "gm-3 none false ",
                "gm-4 waits false ",
                "gm-5 waits false ",
                "gm-6 waits true ",
            ]
        );
    }

    #[test]
    fn a_gate_on_a_dropped_row_comes_off_and_one_with_a_fix_of_its_own_stays() {
        let gates = [
            ["after/gm-8", "dead", "after/gm-8: no board row has that id"],
            ["after/2026-13-01", "dead", "no such date"],
        ];
        let f = facts(&["gm-1", "gm-2"], &gates);
        let rows = [
            row("gm-1", r#","tags":["after/gm-8"],"size":"L""#),
            row("gm-2", r#","tags":["after/2026-13-01"]"#),
        ];
        let read = read(&f, &rows.join(","));
        assert_eq!(read, ["gm-1 waits false ungate", "gm-2 waits false "]);
    }

    /// `key state owner live: why` of each row, sorted; a row with a move has it in brackets.
    fn said(facts: &Facts, rows: &[String]) -> Vec<String> {
        let board = json::parse(&format!(r#"{{"rows":[{}]}}"#, rows.join(","))).unwrap();
        let report = Contract::new(facts, &board).report();
        let line = |r: &Value| {
            let of = |k| field(r, k);
            let live = if r.at("live").truthy() {
                "live"
            } else {
                "unowned"
            };
            let moves = match of("move") {
                "" => String::new(),
                m => format!(" [{m}]"),
            };
            format!(
                "{} {}, {}, {live}: {}{moves}",
                of("key"),
                of("state"),
                of("owner"),
                of("why")
            )
        };
        let mut lines: Vec<String> = report.at("rows").items().iter().map(line).collect();
        lines.sort();
        lines
    }

    /// Facts that list `gm-1` and on, each with its candidate fields, under `gates`.
    fn listed(fields: &[&str], gates: &[[&str; 3]]) -> Facts {
        let mut f = facts(&[], gates);
        for (i, more) in fields.iter().enumerate() {
            let id = ("game".to_string(), format!("gm-{}", i + 1));
            f.candidates.insert(id, json::parse(more).unwrap());
        }
        f
    }

    const DATE: [&str; 3] = ["at/2099-01-01/0000", "pending", "waits"];
    const DATED: &str = r#","tags":["at/2099-01-01/0000"]"#;

    /// No sheet answer changes the worker list, so the row has an owner and no move (ar-7864, ar-12140).
    #[test]
    fn a_row_no_worker_takes_is_held_by_the_worker_list_and_moves_nowhere() {
        let none = r#"{"nobody":"no worker reads the agent lane"}"#;
        let tier3 = r#"{"nobody":"tier3 only: no day worker reads the agent lane"}"#;
        let f = listed(&[none, none, tier3], &[DATE]);
        let rows = [row("gm-1", ""), row("gm-2", DATED), row("gm-3", "")];
        assert_eq!(
            said(&f, &rows),
            [
                "gm-1 human, the human, by giving it a worker, live: no worker takes it: no worker reads the agent lane",
                "gm-2 waits, the clearer of its gate, live: #at/2099-01-01/0000",
                "gm-3 ready, dispatch, live: ",
            ]
        );
    }

    #[test]
    fn route_shapes_a_row_too_big_or_unbriefed_or_past_a_switched_off_planner() {
        let kind = r#"{"off":"kind epic is off"}"#;
        let mut f = listed(&["{}", "{}", "{}", "{}", kind, "{}"], &[DATE]);
        f.plan_wait = "#plan, waits on inbox-plan, but inbox-plan is off".into();
        let big = r#","size":"l""#;
        let rows = [
            row("gm-1", big),
            row("gm-2", r#","size":"S","unbriefed":true"#),
            row("gm-3", r#","size":"M","tags":["plan"]"#),
            row("gm-4", r#","size":"M""#),
            row("gm-5", big).replace(r#""fix""#, r#""epic""#),
            // promote refuses it until the gate clears, so it reads the gate
            row("gm-6", &format!("{big}{DATED}")),
        ];
        let shape = "shaping, a shaping item, by route, unowned";
        assert_eq!(
            said(&f, &rows),
            [
                format!("gm-1 {shape}: needs shaping (size L) [shape]"),
                format!("gm-2 {shape}: needs shaping (no brief) [shape]"),
                format!("gm-3 {shape}: {} [shape]", f.plan_wait),
                "gm-4 ready, dispatch, live: ".into(),
                "gm-5 human, the human, by turning its kind on, live: kind epic is off, so no worker or judge reads it on the lane".into(),
                "gm-6 waits, the clearer of its gate, live: #at/2099-01-01/0000".into(),
            ]
        );
        // NEGATIVE CONTROL: with the planner on, the #plan row is its work
        f.plan_wait = "#plan, waits on inbox-plan".into();
        assert_eq!(
            said(&f, &rows)[2],
            "gm-3 shaping, the planner, live: #plan, waits on inbox-plan"
        );
    }

    #[test]
    fn a_gate_has_an_owner_until_its_ask_dies_and_a_row_after_it_loses_its_owner_too() {
        let rows = [
            row("gm-1", r#","tags":["ask/a1"]"#),
            row("gm-2", r#","tags":["after/gm-1"]"#),
        ];
        let after = ["after/gm-1", "pending", "waits"];
        let of = |ask| listed(&["{}", "{}"], &[ask, after]);
        assert_eq!(
            said(&of(["ask/a1", "pending", "waits"]), &rows),
            [
                "gm-1 human, the human, by one ask, live: #ask/a1",
                "gm-2 waits, the clearer of its gate, live: #after/gm-1",
            ]
        );
        assert_eq!(
            said(&of(["ask/a1", "dead", "that ask was cancelled"]), &rows),
            [
                "gm-1 human, the human, by one ask, unowned: #ask/a1 never clears: that ask was cancelled",
                "gm-2 waits, the clearer of its gate, unowned: #after/gm-1, whose owner is not live",
            ]
        );
    }

    /// Route never moves a row fleet-triage filed by key: triage owns its text.
    #[test]
    fn a_keyed_row_and_a_rule_no_route_maps_carry_no_move() {
        let mut f = facts(&["gm-1", "gm-2"], &[]);
        for (id, rule) in [("gm-1", "auth"), ("gm-2", "fits")] {
            let skip = Skip {
                rule: rule.into(),
                capability: String::new(),
                agent_only: false,
                fits: true,
                reason: None,
                call: "c1".into(),
            };
            let judged = Judged {
                line: "*".into(),
                dsig: "*".into(),
                skip: Some(skip),
            };
            f.judged.insert(("game".into(), id.into()), judged);
        }
        let keyed = "check(watch): board-chain tripped since 2026-11-05, expected: x #high";
        let rows = [
            row("gm-1", "").replace("fix(game): x", keyed),
            row("gm-2", ""),
        ];
        let read: Vec<String> = said(&f, &rows)
            .iter()
            .map(|l| l.split(':').next().unwrap_or_default().to_string())
            .collect();
        assert_eq!(
            read,
            [
                "gm-1 skipped, fleet-triage triage, its route, live",
                "gm-2 skipped, none, unowned",
            ]
        );
    }

    #[test]
    fn a_skip_moves_its_row_by_rule_and_only_a_person_s_act_is_a_sheet_row() {
        let judged = |rule: &str, capability: &str| Judged {
            line: "*".into(),
            dsig: "*".into(),
            skip: Some(Skip {
                rule: rule.into(),
                capability: capability.into(),
                agent_only: false,
                fits: true,
                reason: Some("after gm-1".into()),
                call: "c1".into(),
            }),
        };
        let mut f = facts(
            &["gm-1", "gm-2", "gm-3", "gm-4", "gm-5", "gm-6", "gm-7"],
            &[],
        );
        for (id, rule, cap) in [
            ("gm-2", "waits", ""),
            ("gm-3", "split", ""),
            ("gm-4", "auth", "physical"),
            ("gm-5", "auth", "taste"),
            ("gm-6", "gone", ""),
            ("gm-7", "compliance", ""),
        ] {
            f.judged
                .insert(("game".into(), id.into()), judged(rule, cap));
        }
        let rows = ["gm-1", "gm-2", "gm-3", "gm-4", "gm-5", "gm-6", "gm-7"].map(|id| row(id, ""));
        let mut read = read(&f, &rows.join(","));
        read.sort();
        assert_eq!(
            read,
            [
                "gm-1 ready true ",
                "gm-2 waits false gate",
                "gm-3 shaping false shape",
                "gm-4 human false sheet",
                "gm-5 shaping false shape",
                "gm-6 skipped false ",
                "gm-7 human false sheet",
            ]
        );
    }

    #[test]
    fn a_sheet_line_recommends_the_human_sheet_only_with_a_capability_key() {
        assert_eq!(sheet("w", "auth", "").said("rec"), Some("start"));
        let keyed = sheet("w", "auth", "physical");
        assert_eq!(keyed.said("rec"), Some("sheet, capability: physical"));
    }
}
