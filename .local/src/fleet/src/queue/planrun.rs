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
use super::planepic;
use super::planfile;
use super::plantakes::{self, Rank, Waits};
use super::story::Notes;
use super::{addcheck, additem, addops, addsteps, gate, hold, takes, writers};
use crate::ask::relay::Caller;
use crate::json::Value;
use crate::plans;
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
    /// The phases each row (by id) holds.
    pub rowph: HashMap<String, String>,
    /// Started rows, `<project>:<id>`, by item slug.
    pub rowup: HashMap<String, String>,
    pub landed: HashMap<String, String>,
    pub holder: HashMap<String, String>,
    pub unpicked: HashMap<String, String>,
    pub narrow: Vec<(String, String)>,
    pub nbrief: HashMap<String, String>,
    pub key: HashMap<String, String>,
    pub landed_as: HashMap<String, String>,
    pub item_key: HashSet<String>,
    pub fresh: Vec<String>,
    pub filed: Vec<String>,
    pub added: Vec<String>,
    pub pend: Vec<String>,
}

/// plan_groups: the plan's open phases as one list and the groups the items are cut from.
pub(super) fn groups(planf: &str) -> R<(Vec<plan::Phase>, Vec<Group>)> {
    let text = Value::Arr(plans::phase_list(planf)).to_json();
    let list = plan::phases(&text).map_err(|e| {
        addops::die(format!(
            "--plan {planf}: could not read its Phases checklist: {e}"
        ))
    })?;
    let gs = plan::groups(&list).map_err(|e| {
        addops::die(format!(
            "--plan {planf}: could not read its Phases checklist: {e}"
        ))
    })?;
    Ok((list, gs))
}

fn base(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl<'a> Run<'a> {
    pub(super) fn new(
        s: &'a add::Setting,
        caller: &'a Caller,
        a: &'a Args,
        aq_by: &'a str,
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
            landed: HashMap::new(),
            holder: HashMap::new(),
            unpicked: HashMap::new(),
            narrow: Vec::new(),
            nbrief: HashMap::new(),
            key: HashMap::new(),
            landed_as: HashMap::new(),
            item_key: HashSet::new(),
            fresh: Vec::new(),
            filed: Vec::new(),
            added: Vec::new(),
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
        };
        owners::owners(&items, &q)
            .map(|v| v.iter().map(|i| i.slug.clone()).collect())
            .map_err(addops::die)
    }

    /// phases_landed_by: the item every one of `phases` landed on (the last of them), none unless all did.
    pub(super) fn phases_landed_by(&self, phases: &str) -> Option<String> {
        let mut by = None;
        for p in phases.split_whitespace() {
            by = Some(self.landed.get(p).filter(|b| !b.is_empty())?.clone());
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
        let (list, gs) = groups(&planf)?;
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
        let asks = agent_core::asks::root();
        planepic::gate(
            self.n,
            &planepic::Gate {
                asks: &asks,
                map: &self.s.map,
                project: &self.project,
                dry: self.a.dry,
            },
            &planf,
        )?;
        self.taken = self.live_owner("plan", &planf, &add::env("AGENT_QUEUE_ITEM").unwrap_or_default())?;
        let subs: Vec<String> = list
            .iter()
            .filter(|p| p.state == "open" && matches!(p.n, Value::Str(_)))
            .map(|p| plan::n_text(&p.n))
            .collect();
        if !subs.is_empty() {
            eprintln!(
                "agent-queue: skipped open sub-phase(s) {} of {planf}: queue each as an item of its own",
                subs.join(" ")
            );
        }
        if gs.is_empty() {
            let sup = if plans::superseded(&planf) {
                " (the plan is superseded: its phases are another plan's)"
            } else {
                ""
            };
            return Err(addops::die(format!(
                "--plan {planf}: no unchecked phase in its ## Phases checklist{sup}"
            )));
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
        let gv = Value::Arr(gs.iter().map(Group::to_value).collect());
        let lines = plan::item_rows(&self.prefix, &planf, &gv).map_err(|e| {
            addops::die(format!("--plan {planf}: its item rows: {e}"))
        })?;
        self.rows = lines
            .iter()
            .map(|l| {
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
                }
            })
            .collect();
        self.list = list;
        let items: Vec<(String, String)> = self
            .rows
            .iter()
            .map(|r| (r.slug.clone(), r.names.clone()))
            .collect();
        self.ranked = plantakes::rank(self.n, &items, &self.a.priority, &planf)?;
        let keep = &self.a.keep;
        if !keep.is_empty() {
            let first = &self.rows[0];
            if !format!(" {} ", first.phases).contains(&format!(" {keep} ")) {
                return Err(addops::die(format!("--keep {keep}: it is not the first open phase of {planf}, so it waits on an earlier one (nothing was added)")));
            }
            if !first.at.is_empty() {
                return Err(addops::die(format!(
                    "--keep {keep}: that phase is held to a time (nothing was added)"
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
            eprintln!(
                "agent-queue: every phase of {} already landed; tick its boxes (nothing was added)",
                self.planf
            );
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

    /// plan_row_key: the board row an item of this slug filed (kept for the later phases' gates).
    pub(super) fn row_key(&mut self, slug: &str, item: &str) {
        let Ok(Some(f)) = gate::find_item(&self.s.dir, item) else {
            return;
        };
        let row = hold::item_row(&f.to_string_lossy());
        let id = row.rsplit(':').next().unwrap_or("");
        if !id.is_empty() {
            self.key.insert(slug.to_string(), id.to_string());
            self.item_key.insert(slug.to_string());
        }
    }

    fn kept_queued(&self, slug: &str) -> bool {
        matches!(gate::find_item(&self.s.dir, slug), Ok(Some(p)) if p.to_string_lossy().contains("/queued/"))
    }

    /// plan_kept_holder: say which item keeps a phase, and that it is no row to gate later ones on.
    fn kept_holder(&mut self, s: &str, by: &str, ph: &str) {
        self.row_key(s, by);
        let me = add::env("AGENT_QUEUE_ITEM").unwrap_or_default();
        if by == me {
            eprintln!("agent-queue: kept {by}, this session's own item");
        } else if by == s {
            eprintln!("agent-queue: kept {s}, queued by an earlier add of {}", self.planf);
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
        let proj = if proj.is_empty() { "?".to_string() } else { proj };
        let lane = if lane.is_empty() { "agent".to_string() } else { lane };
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
            ("AQ_ITEM_PHASE_KEYS", &ph.keys),
            ("AQ_ROWS_FILED", &ph.rows),
            ("AQ_ITEM_TAKES", &ph.takes),
        ];
        for (k, v) in vars {
            // SAFETY: the plan add is single-threaded; the children read these after the call starts.
            unsafe { std::env::set_var(k, v) };
        }
    }

    pub(super) fn clear_phase_env() {
        for k in add::PHASE_ENV {
            // SAFETY: as set_phase_env.
            unsafe { std::env::remove_var(k) };
        }
    }

    fn rows_filed(&self) -> String {
        let mut v: Vec<&String> = self.key.values().collect();
        v.sort();
        v.into_iter().cloned().collect::<Vec<_>>().join(" ")
    }

    /// The args of one phase's add, as add_plan_queue wrote them.
    fn phase_args(&self, r: &Row, pprio: &str, ptags: &str, ttl: &str, pepic: &str, wait: &str) -> Vec<String> {
        let a = self.a;
        let mut v: Vec<String> = Vec::new();
        let mut put = |k: &str, val: &str| {
            if !val.is_empty() {
                v.push(k.to_string());
                v.push(val.to_string());
            }
        };
        put("--project", &self.project);
        let running = !a.keep.is_empty() && format!(" {} ", r.phases).contains(&format!(" {} ", a.keep));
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
        v.push(r.text.clone());
        v
    }

    /// add_plan_queue: each phase item added, in order, to the chain; Err is the exit.
    pub(super) fn queue(&mut self) -> R<()> {
        let (mut n, mut skipped, mut held) = (0usize, 0usize, 0usize);
        self.pend.clear();
        self.filed.clear();
        self.key.clear();
        self.item_key.clear();
        self.landed_as.clear();
        let total = self.rows.len();
        let planf = self.planf.clone();
        let pepic = planfile::epic(self.n, &planf).unwrap_or_default();
        let ptext = plans::read(&planf).unwrap_or_default();
        let heading = plans::heading(&ptext);
        let rows = self.rows.clone();
        for r in &rows {
            let s = r.slug.as_str();
            let ph = r.phases.as_str();
            let mut ptags: Vec<String> = takes::word_list(&self.a.tags);
            if let Some(k) = plantakes::of(&self.ranked, s) {
                for t in k.needs.split_whitespace() {
                    if !ptags.iter().any(|x| x == t) {
                        ptags.push(t.to_string());
                    }
                }
            }
            let (pprio, ptags) = plantakes::phase_hold(
                &plantakes::prio(&self.ranked, s, &self.a.priority),
                &ptags.join(" "),
                &r.at,
            );
            let tk = plantakes::ids(&self.ranked, s).to_string();
            let (wait, pend) = Waits {
                prefix: &self.prefix,
                after: &self.a.after,
                key: &self.key,
                item_key: &self.item_key,
                holder: &self.holder,
                landed_as: &self.landed_as,
                filed: &self.filed,
            }
            .of(&r.dep, &tk);
            self.pend = pend;
            if let Some(by) = self.holder.get(s).cloned().filter(|b| !b.is_empty()) {
                self.kept_holder(s, &by, ph);
                n += 1;
                continue;
            }
            let mut why = String::new();
            if !self.a.repeat {
                why = self.finished_ok(s, "", "");
                if why.is_empty() {
                    if let Some(by) = self.phases_landed_by(ph) {
                        why = format!("phase {ph} of {} already landed on item {by}", base(&planf));
                        self.landed_as.insert(s.to_string(), by);
                    }
                }
            }
            if !why.is_empty() {
                eprintln!("agent-queue: skipped {why}; tick its box in {planf}");
                skipped += 1;
                continue;
            }
            if let Some(id) = self.rowof.get(s).cloned() {
                eprintln!("agent-queue: kept {s} on its board row {id}, filed by an earlier add of {planf}");
                self.key.insert(s.to_string(), id.clone());
                let pend = self.pend.clone();
                self.gate_kept(s, &id, &pend)?;
                n += 1;
                continue;
            }
            if self.unpicked.contains_key(s) {
                n += 1;
                continue;
            }
            let tsuffix = plantakes::suffix(&self.ranked, s, &self.a.priority);
            if self.a.dry {
                let at = if r.at.is_empty() {
                    String::new()
                } else {
                    format!("\t{} {pprio}", r.at)
                };
                println!(
                    "would queue {s}\tphases {ph}\tafter {}{tsuffix}{at}\n  {}",
                    if wait.is_empty() { "-" } else { &wait },
                    r.text
                );
                self.filed.push(s.to_string());
                n += 1;
                continue;
            }
            let ttl = plans::phase_title(heading.as_deref(), ph, &r.title);
            let args = self.phase_args(r, &pprio, &ptags, &ttl, &pepic, &wait);
            let keys = plan::keys_of(&self.list, ph)
                .map(|k| Value::Arr(k.into_iter().map(Value::Str).collect()).to_json())
                .unwrap_or_default();
            let phase = Phase {
                plan: planf.clone(),
                phases: ph.to_string(),
                keys,
                rows: self.rows_filed(),
                takes: tk,
            };
            Self::set_phase_env(&phase);
            let _ = addrun::take_held();
            let rc = add::add_with(&args, self.s, phase, self.aq_by.to_string());
            Self::clear_phase_env();
            let said = addrun::take_held().unwrap_or_default();
            let ok = format!(" {ph} ").contains(&format!(
                " {} ",
                if self.a.keep.is_empty() { "x" } else { &self.a.keep }
            ));
            if rc == 0 {
                if !ok {
                    self.added.push(s.to_string());
                }
                self.filed.push(s.to_string());
                self.row_key(s, s);
            } else if rc == admit::EX_HELD && held_id(&said, s, "held").is_some() {
                self.key.insert(s.to_string(), held_id(&said, s, "held").unwrap_or_default());
                held += 1;
                self.filed.push(s.to_string());
            } else if rc == admit::EX_HELD && said.starts_with(&format!("inboxed {s} -> ")) {
                return Err(addops::die(format!("queued {n} of {total} items from {planf}; {s} waits on a board row and went to the outbox, so the phases after it have no row id to wait on: once inbox-triage files it, add each with a plain add --after that row id")));
            } else if rc == crate::call::EX_TEMPFAIL && held == 0 {
                eprintln!(
                    "agent-queue: the queue stayed locked; queued {n} of {total} items from {planf}"
                );
                return Err(rc);
            } else {
                let head = format!("queued {n} of {total} items from {planf}");
                if rc == addcheck::EX_OWNED {
                    return Err(addops::die(format!("{head}; {s} and the rest are not queued: its story row is one already started (above); reword the phase line or finish that work first")));
                }
                if held != 0 {
                    return Err(addops::die(format!("{head} ({held} of them wait on their board rows); {s} and the rest are not queued: add each with a plain add --after the phase before it (its slug or row id)")));
                }
                return Err(addops::die(format!(
                    "{head}; {s} and the rest are not queued: run the same add again to queue them"
                )));
            }
            n += 1;
        }
        if skipped >= total {
            return Err(addrun::EX_FINISHED);
        }
        Ok(())
    }

    /// add_plan_start: the whole chain is written, each phase whose wait is met starts now.
    pub(super) fn start(&self) -> R<()> {
        if self.a.dry {
            return Ok(());
        }
        let on = add::env("AGENT_QUEUE_START").unwrap_or_else(|| "1".into()) == "1";
        if !on || self.added.is_empty() || !self.caller.at_hand(&self.from) {
            return Ok(());
        }
        let prio = &self.a.priority;
        if !(plantakes::raised(&self.ranked, prio)
            || writers::waits_turn(&base(&self.planf), prio).is_none())
        {
            return Ok(());
        }
        let c = add::call("add-run", &add::world_args(self.s), vec![]).map_err(addops::die)?;
        let w = cli::hold_world(&c).map_err(addops::die)?;
        if let Some(m) = writers::dispatch_held(&w, &self.added.join(" ")) {
            println!("{m}");
            return Ok(());
        }
        for s in &self.added {
            if let Ok(Some(f)) = gate::find_item(&self.s.dir, s) {
                writers::start_at_add(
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
        self.narrow_rows()?;
        self.landed()?;
        self.queue()?;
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

    #[test]
    fn held_line_gives_the_row_id() {
        assert_eq!(
            held_id("held p-p1 -> agent-runtime:ar-12 (waits)", "p-p1", "held"),
            Some("ar-12".to_string())
        );
        assert_eq!(held_id("inboxed p-p1 -> inbox", "p-p1", "held"), None);
        assert_eq!(held_id("held other -> a:ar-1", "p-p1", "held"), None);
    }
}
