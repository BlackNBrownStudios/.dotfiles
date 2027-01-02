//! `agent-queue add --plan`, one run of it: the state add_plan's steps share (what the plan gives, what the
//! board and the queue already hold of it), then load, queue and start. The scan, the holders and the
//! narrowing of a row are planhold.rs; the entry, the flags and the retry are planadd.rs.
//!
//! Each phase is one add of this process's own verb (`add::add_with`), its plan context passed in
//! `add::Phase` and set in the environment around the call for the children it spawns (the notes
//! filer reads `AQ_ITEM_PLAN`).

use super::add::{self, Args, Phase};
use super::addrun;
use super::admit;
use super::cli;
use super::owners::{self, Ask};
use super::plan::{self, Group};
use super::plandrop::Closed;
use super::planepic;
use super::planfile;
use super::planheld;
use super::planhold::{base, word_in};
use super::planseq;
use super::plantakes::{self, Rank, Waits};
use super::plantick;
use super::story::Notes;
use super::{addcheck, additem, addops, addsteps, gate, hold, planscan, store, takes, writers};
use crate::plans;
use crate::queue_item::Label;
use crate::store::caller::Caller;
use fleet_base::json::Value;
use project_map::Registry;
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// A step's result: Err is the exit, its why already said.
pub(super) type R<T> = Result<T, i32>;

/// One item the plan gives: its slug, the phases it waits on, the phases it holds, its text and name.
#[derive(Debug, Clone, Default)]
pub(super) struct Row {
    pub slug: String,
    pub dep: String,
    pub phases: String,
    pub text: String,
    pub title: String,
    pub names: String,
    pub at: String,
    /// A line of it carries `(urgent)`.
    pub urgent: bool,
    /// The `needs:` tags of its lines, space-separated.
    pub needs: String,
    /// The `size/<x>` of its lines, empty with none: the row it files carries it (ar-11986).
    pub size: String,
}

impl Row {
    /// One tab-separated line of plan::item_rows.
    fn from_line(l: &str) -> Row {
        let mut c = l.split('\t').map(str::to_string);
        let mut next = || c.next().unwrap_or_default();
        Row {
            slug: next(),
            dep: next(),
            phases: next(),
            text: next(),
            title: next(),
            names: next(),
            at: next(),
            urgent: next() == "urgent",
            needs: next(),
            size: next(),
        }
    }

    /// The task its add carries: the phase brief line, then its goal: and check: lines.
    pub fn task(&self) -> String {
        format!(
            "{}\n{}",
            self.text,
            plan::goal_check(&self.phases, &self.title)
        )
    }
}

/// Counts of one queue pass: items done so far, phases skipped, held on a board row, and the total.
#[derive(Default)]
struct Tally {
    n: usize,
    skipped: usize,
    held: usize,
    total: usize,
}

pub(super) struct Run<'a> {
    pub s: &'a add::Setting,
    pub caller: &'a Caller,
    pub a: &'a Args,
    pub aq_by: &'a str,
    pub n: &'a dyn Notes,
    pub planf: String,
    pub plan_row: String,
    pub from: String,
    pub picked: Vec<String>,
    pub project: String,
    pub prefix: String,
    pub list: Vec<plan::Phase>,
    pub rows: Vec<Row>,
    pub ranked: Vec<Rank>,
    pub taken: Vec<String>,
    pub board: Option<Value>,
    /// Board row ids by the item slug their phases stand for (open rows).
    pub rowof: HashMap<String, String>,
    /// The phases each row (by id) holds: the lines that carry its id.
    pub rowph: HashMap<String, String>,
    /// The phases each row's brief or label names (by id), where that differs from its lines: the row was
    /// filed before the plan renumbered or moved them, and `narrow_rows` re-briefs it.
    pub rowfiled: HashMap<String, String>,
    /// Started rows, `<project>:<id>`, by item slug.
    pub rowup: HashMap<String, String>,
    /// What landed each phase, by its number.
    pub landed: HashMap<String, By>,
    pub holder: HashMap<String, String>,
    /// The live items that work some, not all, of the rows a fresh phase takes, by its slug: it waits
    /// after them, so it never runs beside one (ar-11954).
    pub taken_by: HashMap<String, Vec<String>>,
    pub unpicked: HashMap<String, String>,
    pub narrow: Vec<(String, String)>,
    pub nbrief: HashMap<String, String>,
    pub key: HashMap<String, String>,
    /// What landed each skipped chain item, by its slug.
    pub landed_as: HashMap<String, By>,
    pub item_key: HashSet<String>,
    pub fresh: Vec<String>,
    pub filed: Vec<String>,
    pub added: Vec<String>,
    pub pend: Vec<String>,
    /// The epic gate held the chain (exit 5) while --keep names the phase the caller builds: only that
    /// phase is filed, so the add after the verdict finds it held and never queues it a second time (ar-12624).
    pub epic_held: bool,
}

/// What landed a phase: a done item, or a done board row whose item here says otherwise or is gone.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum By {
    Item(String),
    Row(String),
}

impl std::fmt::Display for By {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            By::Item(slug) => write!(f, "item {slug}"),
            By::Row(id) => write!(f, "row {id}"),
        }
    }
}

/// plan_groups: the plan's open phases as one list and the groups the items are cut from.
pub(super) fn groups(planf: &str) -> R<(Vec<plan::Phase>, Vec<Group>)> {
    groups_of(planf, plans::phase_list(planf))
}

/// [`groups`] over the plan's phases as `vals` lists them.
fn groups_of(planf: &str, vals: Vec<Value>) -> R<(Vec<plan::Phase>, Vec<Group>)> {
    checklist(&vals, sequential(planf)?).map_err(|e| unreadable(planf, &e))
}

/// Whether `planf` declares its phases a sequence, or the refusal.
fn sequential(planf: &str) -> R<bool> {
    std::fs::read_to_string(planf)
        .map_err(|e| e.to_string())
        .and_then(|t| planseq::declares_sequence(&t))
        .map_err(|e| addops::die(format!("--plan {planf}: {e}")))
}

/// The refusal for a Phases checklist that does not read.
fn unreadable(planf: &str, e: &str) -> i32 {
    addops::die(format!(
        "--plan {planf}: could not read its Phases checklist: {e}"
    ))
}

/// The phases `vals` lists and their groups, or why add --plan refuses the checklist (a marker,
/// two phases with one number); plan-standard holds a plan to it before the human approves it.
pub fn checklist(
    vals: &[Value],
    sequential: bool,
) -> Result<(Vec<plan::Phase>, Vec<Group>), String> {
    let list = phases_of(vals, sequential)?;
    let gs = plan::groups(&list)?;
    Ok((list, gs))
}

/// The phases `vals` lists, read and chained as [`checklist`] reads them before it cuts their groups.
fn phases_of(vals: &[Value], sequential: bool) -> Result<Vec<plan::Phase>, String> {
    let mut list = plan::phases(&Value::Arr(vals.to_vec()).to_json())?;
    // A line kept on its board row leaves its gate tags to the row (ar-11450).
    let refused = list
        .iter()
        .zip(vals)
        .find_map(|(p, v)| plan::tag_refusal(p, v.at("row").truthy()));
    if let Some(e) = refused {
        return Err(e);
    }
    if sequential {
        planseq::sequence(&mut list);
    }
    Ok(list)
}

/// An open phase set aside by [`items`], and the deferred (or set-aside) phase it waits on.
pub(super) type Aside = (Label, Label);

/// The items `planf` gives as it reads now, for a caller that needs their words: their slugs carry no prefix.
/// An open phase that waits on a deferred one, which `add --plan` refuses the whole plan for, is set aside
/// here instead, so the rest still read; each one comes back with the phase it waits on (ar-12980).
pub(super) fn items(planf: &str) -> R<(Vec<Row>, Vec<Aside>)> {
    let mut list = phases_of(&plans::phase_list(planf), sequential(planf)?)
        .map_err(|e| unreadable(planf, &e))?;
    let aside = plan::deferred_waits(&list).map_err(|e| unreadable(planf, &e))?;
    for p in &mut list {
        if plan::n_label(&p.n).is_some_and(|n| aside.iter().any(|(a, _)| *a == n)) {
            p.state = "deferred".into();
        }
    }
    let gs = plan::groups(&list).map_err(|e| unreadable(planf, &e))?;
    Ok((item_lines("", planf, &gs)?, aside))
}

fn item_lines(prefix: &str, planf: &str, gs: &[Group]) -> R<Vec<Row>> {
    let gv = Value::Arr(gs.iter().map(Group::to_value).collect());
    let lines = plan::item_rows(prefix, planf, &gv)
        .map_err(|e| addops::die(format!("--plan {planf}: its item rows: {e}")))?;
    Ok(lines.iter().map(|l| Row::from_line(l)).collect())
}

impl<'a> Run<'a> {
    pub(super) fn new(
        (s, caller, a, aq_by): (&'a add::Setting, &'a Caller, &'a Args, &'a str),
        n: &'a dyn Notes,
        planf: &str,
        plan_row: &str,
        from: &str,
        picked: &[String],
    ) -> Self {
        Run {
            s,
            caller,
            a,
            aq_by,
            n,
            planf: planf.to_string(),
            plan_row: plan_row.to_string(),
            from: from.to_string(),
            picked: picked.to_vec(),
            project: a.project.clone(),
            prefix: String::new(),
            list: Vec::new(),
            rows: Vec::new(),
            ranked: Vec::new(),
            taken: Vec::new(),
            board: None,
            rowof: HashMap::new(),
            rowph: HashMap::new(),
            rowup: HashMap::new(),
            rowfiled: HashMap::new(),
            landed: HashMap::new(),
            holder: HashMap::new(),
            taken_by: HashMap::new(),
            unpicked: HashMap::new(),
            narrow: Vec::new(),
            nbrief: HashMap::new(),
            key: HashMap::new(),
            landed_as: HashMap::new(),
            item_key: HashSet::new(),
            fresh: Vec::new(),
            filed: Vec::new(),
            added: Vec::new(),
            epic_held: false,
            pend: Vec::new(),
        }
    }

    /// finished_ok: why an item of this slug and text is already finished (empty when none is).
    pub(super) fn finished_ok(&self, slug: &str, text: &str, from: &str) -> String {
        addcheck::finished(&self.s.dir, slug, text, from, addops::reopened).unwrap_or_default()
    }

    /// live_owner: the slugs of the active items that own `value` (the session's own item not counted
    /// when `me` is its slug).
    pub(super) fn live_owner(&self, kind: &str, value: &str, me: &str) -> R<Vec<String>> {
        let items = owners::active_items(&self.s.dir);
        let q = Ask {
            kind,
            value,
            me,
            own_plan: "",
            ..Ask::default()
        };
        owners::owners(&items, &q)
            .map(|v| v.iter().map(|i| i.slug.clone()).collect())
            .map_err(addops::die)
    }

    /// phases_landed_by: what every one of `phases` landed on (that of the last of them), none unless all did.
    pub(super) fn phases_landed_by(&self, phases: &str) -> Option<By> {
        let mut by = None;
        for p in phases.split_whitespace() {
            by = Some(self.landed.get(p)?.clone());
        }
        by
    }

    /// add_plan_load: the plan read, its project and epic settled, the items it gives and their ranks.
    pub(super) fn load(&mut self) -> R<()> {
        let planf = self.planf.clone();
        if !Path::new(&planf).is_file() {
            return Err(addops::die(format!("--plan {planf}: no such file")));
        }
        self.planf = super::planscan::realpath_m(&planf);
        let planf = self.planf.clone();
        let (list, gs) = groups_of(&planf, self.settle_closed(&planf))?;
        self.settle_project()?;
        self.settle_epic_home()?;
        let asks = agent_core::asks::root();
        let gated = planepic::gate(
            self.n,
            &planepic::Gate {
                asks: &asks,
                map: &self.s.map,
                project: &self.project,
                dry: self.a.dry,
            },
            &planf,
        );
        // a board row's own add is not kept: dispatch promotes the row again
        if gated == Err(admit::EX_HELD) && !self.a.dry && self.plan_row.is_empty() {
            planheld::hold(self.a, &planf, &self.project);
        }
        self.epic_held = match gated {
            Ok(()) => false,
            Err(admit::EX_HELD) if !self.a.keep.is_empty() && !self.a.dry => true,
            Err(rc) => return Err(rc),
        };
        if gs.is_empty() {
            return Err(Self::no_phases(&list, &planf));
        }
        let name = if self.a.slug.is_empty() {
            base(&planf).trim_end_matches(".md").to_string()
        } else {
            self.a.slug.clone()
        };
        self.prefix = takes::slugify(&name, 32);
        if self.prefix.is_empty() {
            return Err(addops::die("could not derive a slug prefix; pass --slug"));
        }
        self.rows = item_lines(&self.prefix, &planf, &gs)?;
        self.list = list;
        self.unclash();
        let items: Vec<(String, String)> = self
            .rows
            .iter()
            .map(|r| (r.slug.clone(), r.names.clone()))
            .collect();
        self.ranked = plantakes::rank(self.n, &items, &self.a.priority, &planf)?;
        self.mark_urgent();
        self.check_keep()
    }

    /// The plan's phases once each line whose board row closed is settled (plantick::settled): written to
    /// the file, or on --dry-run only read so, so neither queues a phase its row already closed (ar-11961).
    /// The phases as they read when the board cannot be read.
    fn settle_closed(&self, planf: &str) -> Vec<Value> {
        let board = |words: &[String]| {
            let mut ask = vec!["board", "--json"];
            ask.extend(words.iter().map(String::as_str));
            let (rc, out) = super::story::call(self.n, "", &ask);
            (rc == 0).then_some(out)
        };
        let now = plans::read(planf).unwrap_or_default();
        let Some(closed) = Closed::read(std::iter::once((planf, now.as_str())), &board) else {
            eprintln!("agent-queue: could not read the board rows of {planf}'s phases, so a phase whose row closed is not settled first");
            return plans::phase_list(planf);
        };
        if closed.is_empty() {
            return plans::phase_list(planf);
        }
        let dry = self.a.dry;
        let mut text = None;
        let said = planfile::rewrite_bytes(planf, false, |b| {
            let (said, new) = plantick::settled(b, planf, &closed, dry);
            text = Some(String::from_utf8_lossy(new.as_deref().unwrap_or(b)).into_owned());
            Ok((said, new.filter(|_| !dry)))
        });
        match said {
            Ok(said) => said.iter().for_each(|l| println!("{l}")),
            Err(e) => eprintln!("agent-queue: could not settle the closed phases of {planf}: {e}"),
        }
        text.map_or_else(|| plans::phase_list(planf), |t| plans::phase_list_text(&t))
    }

    /// Each `(urgent)` item at urgent, or at high for a filer that may not say urgent.
    fn mark_urgent(&mut self) {
        let marked: Vec<&Row> = self.rows.iter().filter(|r| r.urgent).collect();
        if marked.is_empty() {
            return;
        }
        let in_session = self.caller.in_session();
        let to = if additem::may_mark_urgent(&self.from, &self.a.tags, in_session) {
            "urgent"
        } else {
            eprintln!("agent-queue: a plan's (urgent) phase files at urgent only from an approved plan (--from auto:plans), an add by hand or a red; it files at high");
            "high"
        };
        for r in marked {
            plantakes::mark(&mut self.ranked, &r.slug, to, &self.a.priority);
        }
    }

    /// The item a phase starting at `first` is filed under: its row's slug, else `<prefix>-p<first>`.
    pub(super) fn chain_slug(&self, first: &str) -> String {
        self.rows
            .iter()
            .find(|r| r.phases.split_whitespace().next() == Some(first))
            .map_or_else(|| format!("{}-p{first}", self.prefix), |r| r.slug.clone())
    }

    /// A chain slug `<prefix>-p<N>` names the line that sat at N when it was filed. A line inserted
    /// above moves that phase down while its done item keeps the slug, so the new line at N would read
    /// as finished and be skipped: it takes the first `<prefix>-p<N>-<k>` whose done item, if any,
    /// holds this line (ar-10705).
    fn unclash(&mut self) {
        for i in 0..self.rows.len() {
            let (stem, ph) = (self.rows[i].slug.clone(), self.rows[i].phases.clone());
            let (mut slug, mut k) = (stem.clone(), 1);
            while self.done_holds_other(&slug, &ph) {
                k += 1;
                slug = format!("{stem}-{k}");
            }
            if k > 1 {
                eprintln!(
                    "agent-queue: phase {ph} of {} is filed as {slug}: {stem} is a done item of another line of it",
                    base(&self.planf)
                );
                self.rows[i].slug = slug;
            }
        }
    }

    /// Whether the newest done item of `slug` was filed from this plan for lines none of `phases` is:
    /// the lines that carry its row sit at other numbers. An item with no row, from another plan, or whose
    /// row no line carries, is no clash, so finished_ok still reads it.
    fn done_holds_other(&self, slug: &str, phases: &str) -> bool {
        let Some(f) = store::latest_done(&self.s.dir, slug) else {
            return false;
        };
        let plan = store::field(&f, "plan");
        if plan.is_empty() || planscan::realpath_m(&planscan::expand_home(&plan)) != self.planf {
            return false;
        }
        let row = hold::item_row(&f.to_string_lossy());
        let id = row.rsplit(':').next().unwrap_or_default();
        // Disjoint, not unequal: a row that joins the item's own line with another (`(with N)`)
        // is still that item's work, which finished_ok reads.
        match plan::at_row(&self.list, id).filter(|_| !id.is_empty()) {
            Some(now) => now.split_whitespace().all(|n| !word_in(phases, n)),
            None => false,
        }
    }

    /// The exit for a plan with no unchecked phase. A checklist with every box settled is finished work
    /// (EX_FINISHED): on a plain 1 dispatch would put the plan's row back and promote it every pass (ar-10505).
    fn no_phases(list: &[plan::Phase], planf: &str) -> i32 {
        let sup = plans::superseded(planf);
        if !sup && !list.is_empty() && list.iter().all(|p| p.state != "open") {
            eprintln!(
                "agent-queue: every phase of {planf} already landed or is deferred (nothing was added)"
            );
            return addrun::EX_FINISHED;
        }
        let sup = if sup {
            " (the plan is superseded: its phases are another plan's)"
        } else {
            ""
        };
        addops::die(format!(
            "--plan {planf}: no unchecked phase in its ## Phases checklist{sup}"
        ))
    }

    /// The project moves to the one the plan's `epic:` id names, or the add is refused (planepic::epic_home).
    fn settle_epic_home(&mut self) -> R<()> {
        let Some(epic) = plans::read(&self.planf).and_then(|t| plans::epic_id(&t)) else {
            return Ok(());
        };
        let reg = Registry::from_path(&self.s.map);
        let (map, flag, cur) = (&self.s.map, &self.a.project, &self.project);
        self.project =
            planepic::epic_home(map, reg.as_ref(), flag, cur, &epic).map_err(addops::die)?;
        Ok(())
    }

    /// The project: --project or the one this directory is, resolved to a checkout.
    fn settle_project(&mut self) -> R<()> {
        let reg = Registry::from_path(&self.s.map);
        if self.project.is_empty() {
            self.project = additem::cwd_project(reg.as_ref(), &addops::sh);
        }
        if self.project.is_empty() {
            return Err(addops::die(
                "no --project, and this directory is not a repo project-map knows",
            ));
        }
        self.project = addsteps::project_resolve(&self.s.map, reg.as_ref(), &self.project)
            .ok_or_else(|| {
                addops::die(format!(
                    "unknown project: {} (no checkout for it in {})",
                    self.project,
                    self.s.map.display()
                ))
            })?;
        Ok(())
    }

    /// --keep must name the first open phase, and that phase must not be held to a time.
    fn check_keep(&self) -> R<()> {
        let (keep, planf) = (&self.a.keep, &self.planf);
        if !keep.is_empty() {
            let first = &self.rows[0];
            if !format!(" {} ", first.phases).contains(&format!(" {keep} ")) {
                // rows run in wait order (plan::groups), so rows[0] is the first open line that waits on no
                // other open phase; a line above it that waits on one lower down is not keepable (ar-10699).
                let at = first.phases.split_whitespace().next().unwrap_or_default();
                return Err(addops::die(format!("--keep {keep}: it is not the first phase the chain of {planf} starts (phase {at} is), so it waits on another one (nothing was added)")));
            }
            if !first.at.is_empty() {
                return Err(addops::die(format!(
                    "--keep {keep}: that phase is held to a time (nothing was added)"
                )));
            }
            let held = plantakes::held(&self.ranked, &first.slug);
            if !held.is_empty() {
                return Err(addops::die(format!(
                    "--keep {keep}: that phase takes a row held in Waiting on {held} (nothing was added)"
                )));
            }
        }
        Ok(())
    }

    /// add_plan_landed: every phase landed (finished 4), or the plan's row put on its `rows:` line.
    pub(super) fn landed(&self) -> R<()> {
        if self.plan_row.is_empty() {
            return Ok(());
        }
        let open = self.rows.iter().any(|r| {
            self.a.repeat
                || (self.finished_ok(&r.slug, "", "").is_empty()
                    && self.phases_landed_by(&r.phases).is_none())
        });
        if !open {
            let bare: Vec<&str> = self
                .rows
                .iter()
                .filter(|r| self.phases_landed_by(&r.phases).is_none())
                .map(|r| r.phases.as_str())
                .collect();
            if bare.is_empty() {
                eprintln!(
                    "agent-queue: every phase of {} already landed; tick its boxes (nothing was added)",
                    self.planf
                );
            } else {
                eprintln!(
                    "agent-queue: every phase of {} already finished ok, but phases {} closed with no landing: pass --repeat to queue them again (nothing was added)",
                    self.planf,
                    bare.join(" ")
                );
            }
            return Err(addrun::EX_FINISHED);
        }
        if self.a.dry {
            println!(
                "would put row {} on the rows: line of {}",
                self.plan_row, self.planf
            );
        } else if !planfile::rows_add(&self.planf, &self.plan_row) {
            return Err(addops::die(format!(
                "could not put row {} on the rows: line of {} (nothing was added)",
                self.plan_row, self.planf
            )));
        }
        Ok(())
    }

    /// The id of the board row the item `item` works, none for no item or one with no row.
    pub(super) fn item_row_id(&self, item: &str) -> Option<String> {
        let f = gate::find_item(&self.s.dir, item).ok()??;
        let row = hold::item_row(&f.to_string_lossy());
        let id = row.rsplit(':').next()?;
        (!id.is_empty()).then(|| id.to_string())
    }

    /// plan_row_key: the board row an item of this slug filed (kept for the later phases' gates).
    pub(super) fn row_key(&mut self, slug: &str, item: &str) {
        if let Some(id) = self.item_row_id(item) {
            self.key.insert(slug.to_string(), id);
            self.item_key.insert(slug.to_string());
        }
    }

    fn kept_queued(&self, slug: &str) -> bool {
        matches!(gate::find_item(&self.s.dir, slug), Ok(Some(p)) if p.to_string_lossy().contains("/queued/"))
    }

    /// plan_kept_holder: say which item keeps a phase, and that it is no row to gate later ones on.
    fn kept_holder(&mut self, s: &str, by: &str, ph: &str) {
        self.row_key(s, by);
        let me = crate::env_set("AGENT_QUEUE_ITEM").unwrap_or_default();
        if by == me {
            eprintln!("agent-queue: kept {by}, this session's own item");
        } else if by == s {
            eprintln!(
                "agent-queue: kept {s}, queued by an earlier add of {}",
                self.planf
            );
            if self.kept_queued(s) {
                self.added.push(s.to_string());
            }
        } else if ph.contains(' ') {
            eprintln!(
                "agent-queue: kept {by}, which holds phases {} of {} under its own slug",
                ph.replace(' ', " and "),
                self.planf
            );
        } else {
            eprintln!(
                "agent-queue: kept {by}, which holds phase {ph} of {} under its own slug",
                self.planf
            );
        }
        if !self.pend.is_empty() {
            eprintln!("agent-queue: {by} is an item, not a row, so it is not gated on {}: set its after: by hand if it must wait", self.pend.join(" "));
        }
    }

    /// plan_gate_kept: a kept row waits on each phase this add filed before it.
    fn gate_kept(&self, slug: &str, id: &str, pend: &[String]) -> R<()> {
        let mut tags = Vec::new();
        for k in pend {
            let mut r = self.key.get(k).cloned().unwrap_or_default();
            if r.is_empty() {
                if let Ok(Some(f)) = gate::find_item(&self.s.dir, k) {
                    let row = hold::item_row(&f.to_string_lossy());
                    r = row.rsplit(':').next().unwrap_or("").to_string();
                }
            }
            if r.is_empty() && self.a.dry {
                r = format!("<row of {k}>");
            }
            if r.is_empty() {
                eprintln!("agent-queue: {slug} on row {id} is not gated on {k}, which has no board row: gate it by hand");
            } else {
                tags.push(format!("after/{r}"));
            }
        }
        if tags.is_empty() {
            return Ok(());
        }
        if self.a.dry {
            println!("would gate row {id} ({slug}) on {}", tags.join(" "));
            return Ok(());
        }
        let (proj, prof, lane) = self.row_where(id);
        let proj = if proj.is_empty() {
            "?".to_string()
        } else {
            proj
        };
        let lane = if lane.is_empty() {
            "agent".to_string()
        } else {
            lane
        };
        let (hint, ok) = self.n.gate(&format!("{proj}:{id}"), &prof, &lane, &tags);
        if !ok {
            return Err(addops::die(format!(
                "the phases above {slug} are filed, but its row {id} is not gated on them: {hint}"
            )));
        }
        println!("gated row {id} ({slug}) on {}", tags.join(" "));
        Ok(())
    }

    /// The env a phase add's children read, set around the call and cleared after.
    fn set_phase_env(ph: &Phase) {
        let vars = [
            ("AQ_ITEM_PLAN", &ph.plan),
            ("AQ_ITEM_PHASES", &ph.phases),
            ("AQ_ROWS_FILED", &ph.rows),
            ("AQ_ITEM_TAKES", &ph.takes),
        ];
        for (k, v) in vars {
            fleet_base::exported::set(k, v);
        }
    }

    pub(super) fn clear_phase_env() {
        for k in add::PHASE_ENV {
            fleet_base::exported::unset(k);
        }
    }

    fn rows_filed(&self) -> String {
        let mut v: Vec<&String> = self.key.values().collect();
        v.sort();
        v.into_iter().cloned().collect::<Vec<_>>().join(" ")
    }

    /// Whether `r` holds the phase --keep names: filed running under the caller, never started.
    fn kept(&self, r: &Row) -> bool {
        !self.a.keep.is_empty() && word_in(&r.phases, &self.a.keep)
    }

    /// The args of one phase's add, as add_plan_queue wrote them.
    fn phase_args(
        &self,
        r: &Row,
        pprio: &str,
        ptags: &str,
        ttl: &str,
        pepic: &str,
        wait: &str,
    ) -> Vec<String> {
        let a = self.a;
        let mut v: Vec<String> = Vec::new();
        let mut put = |k: &str, val: &str| {
            if !val.is_empty() {
                v.push(k.to_string());
                v.push(val.to_string());
            }
        };
        put("--project", &self.project);
        let running = self.kept(r);
        let pwhy = plantakes::phase_why(pprio, &a.priority, &a.why);
        put("--priority", pprio);
        put("--why", &pwhy);
        put("--tags", ptags);
        put("--weight", &a.weight);
        put("--from", &self.from);
        put("--agent", &a.agent);
        put("--slug", &r.slug);
        put("--title", ttl);
        put("--epic", pepic);
        put("--after", wait);
        if running {
            v.push("--running".into());
        }
        if a.repeat {
            v.push("--repeat".into());
        }
        v.push("--".into());
        v.push(r.task());
        v
    }

    /// add_plan_queue: each phase item added, in order, to the chain; Err is the exit.
    pub(super) fn queue(&mut self) -> R<()> {
        self.pend.clear();
        self.filed.clear();
        self.key.clear();
        self.item_key.clear();
        self.landed_as.clear();
        let mut t = Tally {
            total: self.rows.len(),
            ..Tally::default()
        };
        let pepic = planfile::epic(self.n, &self.planf).unwrap_or_default();
        let heading = plans::heading(&plans::read(&self.planf).unwrap_or_default());
        let rows: Vec<Row> = self
            .rows
            .iter()
            .filter(|r| !self.epic_held || self.kept(r))
            .cloned()
            .collect();
        for r in &rows {
            self.queue_row(r, &mut t, &pepic, heading.as_deref())?;
        }
        if self.epic_held {
            eprintln!(
                "agent-queue: phase {} is kept on this session; the rest of {} waits on its epic: new verdict",
                self.a.keep, self.planf
            );
            return Err(admit::EX_HELD);
        }
        self.raise_rows();
        if t.skipped >= t.total {
            return Err(addrun::EX_FINISHED);
        }
        Ok(())
    }

    /// Each `(urgent)` phase's row at #urgent #interrupt, which a patch cut reads: a row the phase takes,
    /// or one filed before the mark, does not carry them. notes refuses a session on a locked sprint's row.
    pub(super) fn raise_rows(&self) {
        let prio = &self.a.priority;
        for r in self.rows.iter().filter(|r| r.urgent) {
            let slug = r.slug.as_str();
            if plantakes::prio(&self.ranked, slug, prio) != "urgent" {
                continue;
            }
            let Some((row, prof, lane)) = self.row_of_phase(slug) else {
                continue;
            };
            if self.a.dry {
                println!("would raise row {row} ({slug}) to #urgent #interrupt");
                continue;
            }
            let tags = ["urgent".to_string(), "interrupt".to_string()];
            let (hint, ok) = self.n.gate(&row, &prof, &lane, &tags);
            if ok {
                println!(
                    "raised row {row} ({slug}) to #urgent #interrupt, as its (urgent) phase says"
                );
            } else {
                eprintln!("agent-queue: row {row} ({slug}) is not raised to #urgent, so a patch cut skips it; a locked sprint's row is only the human's to reprioritize, from their own terminal: {hint}");
            }
        }
    }

    /// `(<board>:<id>, profile, lane)` of the open row a phase already has: its kept board row, else the
    /// row of the item that works it, else the taken row this add left it on, held (ar-11151).
    fn row_of_phase(&self, slug: &str) -> Option<(String, String, String)> {
        let on = |id: &String| {
            let (proj, prof, lane) = self.row_where(id);
            (!proj.is_empty()).then(|| (format!("{proj}:{id}"), prof, lane))
        };
        if let Some(id) = self.rowof.get(slug) {
            return on(id);
        }
        let item = self.holder.get(slug).map_or(slug, String::as_str);
        let Some(f) = gate::find_item(&self.s.dir, item).ok()? else {
            return self.key.get(slug).and_then(on);
        };
        let f = f.to_string_lossy();
        let row = hold::item_row(&f);
        (!row.is_empty()).then(|| (row, hold::head(&f, "profile"), hold::head(&f, "owner")))
    }

    /// The row's priority and tags: the plan's own, the needs of its taken rows and of its lines, its lines' size, and a time hold.
    fn phase_tags(&self, r: &Row) -> (String, String) {
        let s = r.slug.as_str();
        let mut ptags: Vec<String> = takes::word_list(&self.a.tags);
        let taken = plantakes::of(&self.ranked, s).map_or("", |k| k.needs.as_str());
        for t in taken.split_whitespace().chain(r.needs.split_whitespace()) {
            if !ptags.iter().any(|x| x == t) {
                ptags.push(t.to_string());
            }
        }
        // A size the add's own --tags gives wins: a row carries one.
        if !r.size.is_empty() && !ptags.iter().any(|x| x.starts_with("size/")) {
            ptags.push(r.size.clone());
        }
        plantakes::phase_hold(
            &plantakes::prio(&self.ranked, s, &self.a.priority),
            &ptags.join(" "),
            &r.at,
        )
    }

    /// Why a phase needs no item: it finished ok, or another item or a done row landed it. Empty when it does.
    fn skip_why(&mut self, s: &str, ph: &str) -> String {
        if self.a.repeat {
            return String::new();
        }
        let mut why = self.finished_ok(s, "", "");
        if why.is_empty() {
            if let Some(by) = self.phases_landed_by(ph) {
                why = format!("phase {ph} of {} already landed on {by}", base(&self.planf));
                self.landed_as.insert(s.to_string(), by);
            }
        }
        why
    }

    /// One phase of the chain: kept, skipped, shown (--dry-run) or added.
    fn queue_row(&mut self, r: &Row, t: &mut Tally, pepic: &str, heading: Option<&str>) -> R<()> {
        let (s, ph) = (r.slug.as_str(), r.phases.as_str());
        let (pprio, ptags) = self.phase_tags(r);
        let tk = plantakes::ids(&self.ranked, s).to_string();
        let (wait, pend) = Waits {
            chain: &|d: &str| self.chain_slug(d),
            after: &self.a.after,
            key: &self.key,
            item_key: &self.item_key,
            holder: &self.holder,
            landed_as: &self.landed_as,
            filed: &self.filed,
        }
        .of(&r.dep, &tk);
        let wait = plantakes::wait_also(&wait, self.taken_by.get(s));
        self.pend = pend;
        if let Some(by) = self.holder.get(s).cloned().filter(|b| !b.is_empty()) {
            self.kept_holder(s, &by, ph);
            t.n += 1;
            return Ok(());
        }
        let why = self.skip_why(s, ph);
        if !why.is_empty() {
            // Only a landed phase has a box to tick: a no-PR ok close did no phase work (ar-10505).
            let tick = if self.phases_landed_by(ph).is_some() {
                format!("; tick its box in {}", self.planf)
            } else {
                String::new()
            };
            eprintln!("agent-queue: skipped {why}{tick}");
            t.skipped += 1;
            return Ok(());
        }
        if let Some(id) = self.rowof.get(s).cloned() {
            eprintln!(
                "agent-queue: kept {s} on its board row {id}, filed by an earlier add of {}",
                self.planf
            );
            self.key.insert(s.to_string(), id.clone());
            let pend = self.pend.clone();
            self.gate_kept(s, &id, &pend)?;
            t.n += 1;
            return Ok(());
        }
        if self.unpicked.contains_key(s) {
            t.n += 1;
            return Ok(());
        }
        if self.a.dry {
            self.show_phase(r, &pprio, &wait);
            t.n += 1;
            return Ok(());
        }
        let ttl = plans::phase_title(heading, ph, &r.title);
        let args = self.phase_args(r, &pprio, &ptags, &ttl, pepic, &wait);
        self.file_phase(r, &args, tk, t)?;
        t.n += 1;
        Ok(())
    }

    /// The `would queue` lines of a --dry-run.
    fn show_phase(&mut self, r: &Row, pprio: &str, wait: &str) {
        let s = r.slug.as_str();
        let tsuffix = plantakes::suffix(&self.ranked, s, &self.a.priority);
        let at = if r.at.is_empty() {
            String::new()
        } else {
            format!("\t{} {pprio}", r.at)
        };
        let needs = if r.needs.is_empty() {
            String::new()
        } else {
            format!("\t{}", r.needs)
        };
        println!(
            "would queue {s}\tphases {}\tafter {}{tsuffix}{at}{needs}\n  {}",
            r.phases,
            if wait.is_empty() { "-" } else { wait },
            r.text
        );
        self.filed.push(s.to_string());
    }

    /// Add the phase's item in-process, its plan vouched in the env, and read how it came out.
    fn file_phase(&mut self, r: &Row, args: &[String], tk: String, t: &mut Tally) -> R<()> {
        let (s, ph, planf) = (r.slug.as_str(), r.phases.as_str(), self.planf.clone());
        let phase = Phase {
            plan: planf.clone(),
            phases: ph.to_string(),
            rows: self.rows_filed(),
            takes: tk,
            held: plantakes::held(&self.ranked, s).to_string(),
        };
        Self::set_phase_env(&phase);
        let _ = addrun::take_held();
        let rc = add::add_with(args, self.s, phase, self.aq_by.to_string());
        Self::clear_phase_env();
        let said = addrun::take_held().unwrap_or_default();
        let ok = self.kept(r);
        let head = format!("queued {} of {} items from {planf}", t.n, t.total);
        if rc == 0 {
            if !ok {
                self.added.push(s.to_string());
            }
            self.filed.push(s.to_string());
            self.row_key(s, s);
        } else if rc == admit::EX_HELD && held_id(&said, s, "held").is_some() {
            self.key
                .insert(s.to_string(), held_id(&said, s, "held").unwrap_or_default());
            t.held += 1;
            self.filed.push(s.to_string());
        } else if rc == admit::EX_HELD && said.starts_with(&format!("inboxed {s} -> ")) {
            return Err(addops::die(format!("{head}; {s} waits on a board row and went to the outbox, so the phases after it have no row id to wait on: once inbox-triage files it, add each with a plain add --after that row id")));
        } else if rc == fleet_base::call::EX_TEMPFAIL && t.held == 0 {
            eprintln!("agent-queue: the queue stayed locked; {head}");
            return Err(rc);
        } else {
            if rc == addcheck::EX_OWNED {
                return Err(addops::die(format!("{head}; {s} and the rest are not queued: its story row is one already started (above); reword the phase line or finish that work first")));
            }
            if t.held != 0 {
                return Err(addops::die(format!("{head} ({} of them wait on their board rows); {s} and the rest are not queued: add each with a plain add --after the phase before it (its slug or row id)", t.held)));
            }
            return Err(addops::die(format!(
                "{head}; {s} and the rest are not queued: run the same add again to queue them"
            )));
        }
        Ok(())
    }

    /// add_plan_start: the whole chain is written, each phase whose wait is met starts now.
    pub(super) fn start(&self) -> R<()> {
        if self.a.dry {
            return Ok(());
        }
        let on = crate::env_set("AGENT_QUEUE_START").unwrap_or_else(|| "1".into()) == "1";
        if !on || self.added.is_empty() || !self.caller.at_hand(&self.from) {
            return Ok(());
        }
        let prio = &self.a.priority;
        if !plantakes::raised(&self.ranked, prio) {
            if let Some(m) = writers::waits_turn(&base(&self.planf), prio) {
                println!("{m}");
                return Ok(());
            }
        }
        let c = add::call("add-run", &add::world_args(self.s), vec![]).map_err(addops::die)?;
        let w = cli::hold_world(&c).map_err(addops::die)?;
        if let Some(m) = writers::dispatch_held(&w, &self.added.join(" "), false) {
            println!("{m}");
            return Ok(());
        }
        for s in &self.added {
            if let Ok(Some(f)) = gate::find_item(&self.s.dir, s) {
                writers::start_at_add(
                    self.s,
                    &w,
                    &f.to_string_lossy(),
                    s,
                    &plantakes::prio(&self.ranked, s, prio),
                );
            }
        }
        Ok(())
    }

    /// The steps of one try, in order.
    pub(super) fn run(&mut self) -> R<()> {
        self.load()?;
        self.scan()?;
        self.narrow_rows();
        let mut queued = self.landed();
        if queued.is_ok() {
            // An add that stops part way has filed the phases before it: their lines name their rows too.
            queued = self.queue();
            self.stamp();
        }
        // A split row's brief is rewritten last, so a waiter its gates missed is seen by the next add (ar-12634).
        let keep = self.gate_split_waiters();
        let narrowed = self.write_narrows(&keep);
        self.refresh_rows();
        queued?;
        narrowed?;
        self.start()
    }
}

/// The row id of a `held <slug> -> <board>:<id> (...)` line.
fn held_id(said: &str, slug: &str, word: &str) -> Option<String> {
    let rest = said.strip_prefix(&format!("{word} {slug} -> "))?;
    let target = rest.split_whitespace().next()?;
    let id = target.rsplit(':').next()?;
    writers::row_shaped(id).then(|| id.to_string())
}

/// A story fake-free check of what a held line yields.
#[cfg(test)]
mod tests {
    use super::*;

    /// The item plan::item_rows gives for the first open phase of `lines` (`(state, name, n)`).
    fn first_row(lines: &[(&str, &str, f64)]) -> Row {
        let list: Vec<plan::Phase> = lines
            .iter()
            .map(|(st, name, n)| plan::Phase::new(st.to_string(), name.to_string(), Value::Num(*n)))
            .collect();
        let gs = plan::groups(&list).unwrap();
        let v = Value::Arr(gs.iter().map(plan::Group::to_value).collect());
        Row::from_line(&plan::item_rows("ar", "/p/plan.md", &v).unwrap()[0])
    }

    /// The notes calls the held row of phase item `r` is filed with: its tags as phase_tags makes them, its
    /// gate as writers::tag_gates makes it, its title as queue_row does.
    fn filed_calls(r: &Row, title: &str) -> Vec<String> {
        use super::super::storyfile::{file_story, Filing};
        use super::super::storytest::{reg, Fake};
        fn free(_: &str) -> Result<bool, ()> {
            Ok(false)
        }
        let (prio, tags) = plantakes::phase_hold("normal", &r.size, &r.at);
        let gate = super::super::tags::board_tag(&r.at, None).unwrap_or_default();
        let n = Fake::new(&[
            ("propose", 0, title),
            ("--owner agent add", 0, "<!-- id:ar-9 -->"),
        ]);
        let task = r.task();
        let f = Filing {
            project: "dotfiles",
            title,
            priority: &prio,
            body: &task,
            item: &r.slug,
            gates: &gate,
            tags: &tags,
            keep: "keep",
            ..Filing::default()
        };
        file_story(&n, &reg(), &free, &f);
        n.calls.into_inner()
    }

    #[test]
    fn a_phase_lines_size_and_at_tags_reach_the_header_of_the_row_it_files() {
        // ar-11986: P5 was filed with `size/s` among its words and no #at/ on its header, so it
        // started on its after-gate, 8 days before its time.
        let p5 = "P5 Keep or delete the hint, decided on 7 days of the KPI #size/s #at/2027-01-06/0900 (after 4; needs 7 days of sessions with the hint live)";
        let r = first_row(&[("done", "P4 the hint", 4.0), ("open", p5, 5.0)]);
        assert_eq!(
            (r.at.as_str(), r.size.as_str()),
            ("at:2027-01-06T09:00", "size/s")
        );
        let title = plans::phase_title(None, &r.phases, &r.title);
        assert_eq!(
            title,
            "Keep or delete the hint, decided on 7 days of the KPI (P5)"
        );
        let calls = filed_calls(&r, &title);
        let header = format!("-- {title} #normal #at/2027-01-06/0900 #size/s");
        assert!(calls.iter().any(|c| c.contains(&header)), "{calls:?}");
        // NEGATIVE CONTROL: a line with no size files no #size/.
        let r = first_row(&[("open", "P1 one", 1.0)]);
        assert_eq!(r.size, "");
        let calls = filed_calls(&r, "one (P1)");
        assert!(
            calls.iter().any(|c| c.contains("-- one (P1) #normal")),
            "{calls:?}"
        );
        assert!(!calls.iter().any(|c| c.contains("#size/")), "{calls:?}");
    }

    #[test]
    fn a_prose_wait_reaches_the_filed_rows_header() {
        let r = first_row(&[(
            "open",
            "P7c judge the snapshots: waits on 2027-01-06 09:00",
            7.0,
        )]);
        assert_eq!(r.at, "at:2027-01-06T09:00");
        let calls = filed_calls(&r, "judge the snapshots (P7c)");
        assert!(
            calls
                .iter()
                .any(|c| c.contains("-- judge the snapshots (P7c) #normal #at/2027-01-06/0900")),
            "{calls:?}"
        );
    }

    #[test]
    fn held_line_gives_the_row_id() {
        assert_eq!(
            held_id("held p-p1 -> agent-runtime:ar-12 (waits)", "p-p1", "held"),
            Some("ar-12".to_string())
        );
        assert_eq!(held_id("inboxed p-p1 -> inbox", "p-p1", "held"), None);
        assert_eq!(held_id("held other -> a:ar-1", "p-p1", "held"), None);
    }

    #[test]
    fn a_phases_run_sequential_plan_queues_phases_two_and_three_gated_ar_12691() {
        let plan = |approach: &str| {
            format!("# P\n## Approach\n{approach}\n## Phases\n- [ ] P1 one\n- [ ] P2 two\n- [ ] P3 three\n")
        };
        let deps = |text: &str| -> Vec<String> {
            let (_, gs) = checklist(
                &plans::phase_list_text(text),
                planseq::declares_sequence(text).unwrap(),
            )
            .unwrap();
            gs.into_iter().map(|g| g.dep).collect()
        };
        assert_eq!(
            deps(&plan("Easiest first.\nPhases run: sequential")),
            ["base", "1", "2"]
        );
        // A plan that says nothing of order keeps its unmarked phases parallel.
        assert_eq!(deps(&plan("Easiest first.")), ["base", "base", "base"]);
    }

    #[test]
    fn a_sequential_plan_keeps_each_phase_name_so_every_line_takes_its_row_id_ar_12691() {
        let text = "# P\n## Approach\nPhases run: sequential\n## Phases\n- [ ] P1 one\n- [ ] P2 two\n- [ ] P3 three\n";
        let (list, _) = checklist(&plans::phase_list_text(text), true).unwrap();
        let marks: Vec<plans::Mark> = list
            .iter()
            .map(|p| plans::Mark {
                n: p.n.text(),
                name: p.name.clone(),
                id: format!("ar-{}", p.n.text()),
            })
            .collect();
        let out = plans::marked(text, &marks).expect("every line takes its row id");
        for id in ["ar-1", "ar-2", "ar-3"] {
            assert!(out.contains(&format!("<!-- row:{id} -->")), "{out}");
        }
    }

    /// A [`Run`] over an empty queue in `s`, handed to `f`.
    fn with_run<T>(s: &fleet_base::test_util::Scratch, f: impl FnOnce(&mut Run) -> T) -> T {
        let set = add::Setting::with_tools(s.0.join("q"), s.0.join("bin"));
        std::fs::create_dir_all(s.0.join("q/queued")).unwrap();
        let (caller, args) = (Caller::parse(""), Args::default());
        let n = super::super::storytest::Fake::new(&[]);
        f(&mut Run::new(
            (&set, &caller, &args, ""),
            &n,
            "/p/plan.md",
            "",
            "",
            &[],
        ))
    }

    fn queued(s: &fleet_base::test_util::Scratch, slug: &str, head: &str) {
        fleet_base::test_util::write(
            &s.0.join(format!("q/queued/1-{slug}.md")),
            &format!("slug: {slug}\n{head}---\nbrief\n"),
        );
    }

    #[test]
    fn a_plan_with_every_box_settled_is_finished_and_one_with_no_phases_is_an_error() {
        let phase = |st: &str| plan::Phase::new(st.into(), "P1 one".into(), Value::Num(1.0));
        assert_eq!(
            Run::no_phases(&[phase("done")], "/none/plan.md"),
            addrun::EX_FINISHED
        );
        assert_ne!(Run::no_phases(&[], "/none/plan.md"), addrun::EX_FINISHED);
        assert_ne!(
            Run::no_phases(&[phase("open")], "/none/plan.md"),
            addrun::EX_FINISHED
        );
    }

    #[test]
    fn a_kept_phase_starts_with_the_plan_only_under_its_own_slug() {
        let s = fleet_base::test_util::Scratch::new("planrun-kept");
        with_run(&s, |r| {
            queued(&s, "pl-p1", "");
            r.kept_holder("pl-p1", "other", "1");
            assert!(r.added.is_empty(), "another item holds it");
            r.kept_holder("pl-p2", "pl-p2", "2");
            assert!(r.added.is_empty(), "it is not queued");
            r.kept_holder("pl-p1", "pl-p1", "1");
            assert_eq!(r.added, ["pl-p1"]);
        });
    }

    #[test]
    fn a_phases_row_is_the_one_filed_for_it_else_its_items_own() {
        let s = fleet_base::test_util::Scratch::new("planrun-row-of");
        let row = |id: &str, prof: &str, lane: &str| {
            Some((id.to_string(), prof.to_string(), lane.to_string()))
        };
        with_run(&s, |r| {
            assert_eq!(r.row_of_phase("pl-p1"), None);
            queued(&s, "pl-p2", "row: ar:ar-2\nprofile: home\nowner: agent\n");
            assert_eq!(r.row_of_phase("pl-p2"), row("ar:ar-2", "home", "agent"));
            r.board = fleet_base::json::parse(
                r#"{"rows":[{"id":"ar-1","project":"ar","profile":"work","owner":"me"}]}"#,
            );
            r.rowof.insert("pl-p1".into(), "ar-1".into());
            assert_eq!(r.row_of_phase("pl-p1"), row("ar:ar-1", "work", "me"));
            assert_eq!(r.row_where("ar-7"), Default::default(), "no such row");
        });
    }

    #[test]
    fn a_phase_another_item_holds_counts_and_is_not_filed_again() {
        let s = fleet_base::test_util::Scratch::new("planrun-held-phase");
        with_run(&s, |r| {
            r.holder.insert("pl-p1".into(), "other".into());
            let row = Row {
                slug: "pl-p1".into(),
                phases: "1".into(),
                ..Row::default()
            };
            let mut t = Tally {
                n: 0,
                skipped: 0,
                held: 0,
                total: 1,
            };
            assert_eq!(r.queue_row(&row, &mut t, "", None), Ok(()));
            assert_eq!((t.n, t.skipped), (1, 0));
            assert!(r.added.is_empty() && r.filed.is_empty());
        });
    }

    #[test]
    fn a_phase_an_earlier_add_filed_or_a_pick_left_out_counts_and_files_nothing() {
        let s = fleet_base::test_util::Scratch::new("planrun-rowof");
        with_run(&s, |r| {
            r.rowof.insert("pl-p1".into(), "ar-7".into());
            let row = Row {
                slug: "pl-p1".into(),
                phases: "1".into(),
                ..Row::default()
            };
            let mut t = Tally::default();
            assert_eq!(r.queue_row(&row, &mut t, "", None), Ok(()));
            assert_eq!((t.n, t.skipped), (1, 0));
            assert_eq!(r.key.get("pl-p1").map(String::as_str), Some("ar-7"));
            // A phase --pick left out counts too, and is not filed.
            r.unpicked.insert("pl-p2".into(), String::new());
            let row = Row {
                slug: "pl-p2".into(),
                phases: "2".into(),
                ..Row::default()
            };
            assert_eq!(r.queue_row(&row, &mut t, "", None), Ok(()));
            assert_eq!((t.n, t.skipped), (2, 0));
            assert!(r.added.is_empty() && r.filed.is_empty());
        });
    }

    #[test]
    fn a_plan_that_added_nothing_starts_nothing() {
        let _no_program_runs = fleet_base::test_util::calls::Script::new();
        let s = fleet_base::test_util::Scratch::new("planrun-start-none");
        assert_eq!(with_run(&s, |r| r.start()), Ok(()));
    }
}
