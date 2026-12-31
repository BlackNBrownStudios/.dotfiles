//! `agent-queue add --plan`, the scan: what the board and the queue already hold of the plan (add_plan_scan),
//! the holder of a phase, and the narrowing of a board row the plan split (add_plan_narrow). Runs on the
//! state planrun.rs's `Run` keeps.

use super::addops;
use super::cli;
use super::gate;
use super::hold;
use super::owners;
use super::plan;
use super::planfile;
use super::planrefresh;
use super::planrun::{By, Run, R};
use super::planscan;
use super::plantakes::{self, Worked};
use super::store;
use super::story::{self, Notes};
use super::writers;
use crate::plans;
use fleet_base::ere::Ere;
use fleet_base::json::Value;
use std::collections::HashSet;
use std::path::Path;

pub(super) fn base(p: &str) -> String {
    Path::new(p)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub(super) fn word_in(list: &str, word: &str) -> bool {
    list.split_whitespace().any(|w| w == word)
}

/// Why an add refuses a started row no item here works, and the ways out.
pub(super) fn no_item_works(proj: &str, id: &str) -> String {
    format!("but no item in this queue works it: an item promoted on another host is here once store-sync pulls it, so run the same add again then; if no host works it, notes ptask {proj} unstart {id} and run it again (nothing was added)")
}

/// `s` as a literal in an ERE.
fn quote(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if "[]\\.*^$/+?(){}|".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// The phase numbers `body` names of the plan file `b`: "Phase 4 of the plan <file>", "P4 of <file>",
/// "<file> phase p4".
pub(super) fn named_phases(body: &str, b: &str) -> Vec<String> {
    let q = quote(b);
    let one = Ere::icase(&format!(
        "(phases? [0-9]+( and [0-9]+)*|(^|[^[:alnum:]])p[0-9]+) of (the plan )?[^:]*{q}"
    ));
    let two = Ere::icase(&format!("[^[:space:]]*{q} phase p?[0-9]+"));
    let digits = Ere::new("[0-9]+");
    let mut out = Vec::new();
    for line in body.lines() {
        for m in one.each(line) {
            let head = m.split(" of ").next().unwrap_or("");
            out.extend(digits.each(head));
        }
        for m in two.each(line) {
            let tail = m.rsplit("hase ").next().unwrap_or("");
            out.extend(digits.each(tail));
        }
    }
    out
}

/// The live item of `items` that holds phase `n` of `planf`, one of the group `phases`, by the board row its
/// line carries (`<!-- row:<id> -->`): the row marks exactly the group's lines, so no sibling phase shares
/// it, and the item works that row, is no ask's resume item, and claims no other plan or group size. None
/// when the line carries no row or no such item works it.
fn marked_holder(
    list: &[plan::Phase],
    items: &[owners::Item],
    planf: &str,
    phases: &str,
    n: &str,
) -> Option<String> {
    let set = |s: &str| {
        let mut v: Vec<String> = s.split_whitespace().map(str::to_string).collect();
        v.sort();
        v
    };
    let line = list.iter().find(|p| plan::n_text(&p.n) == n)?;
    let id = line.row.as_deref().filter(|r| !r.is_empty())?;
    if set(&plan::at_row(list, id)?) != set(phases) {
        return None;
    }
    let size = phases.split_whitespace().count();
    items
        .iter()
        .find(|it| {
            it.works(id)
                && !it.from.starts_with("ask:")
                && (it.plan.is_empty()
                    || (it.names_plan(planf) && it.phases.split_whitespace().count() == size))
        })
        .map(|it| it.slug.clone())
}

/// Where a board row sits: (project, profile, lane).
pub(super) type Place = (String, String, String);

/// The [`Place`] of board row `r`.
pub(super) fn place_of(r: &Value) -> Place {
    // jq's `// ""`: a null or missing field is empty, not the word.
    let get = |k: &str| match r.at(k).text().as_str() {
        "null" => String::new(),
        t => t.to_string(),
    };
    let lane = match get("owner") {
        l if l.is_empty() => "agent".into(),
        l => l,
    };
    (r.at("project").text(), get("profile"), lane)
}

/// Row `id`'s details made `brief`: the exit of the notes call and what it said.
pub(super) fn brief_row(
    n: &dyn Notes,
    (proj, prof, lane): &Place,
    id: &str,
    brief: &str,
) -> (i32, String) {
    let brief = format!("--brief={brief}");
    let mut args: Vec<&str> = vec!["ptask", proj];
    if lane == "agent" {
        args.extend(["--owner", "agent"]);
    }
    args.extend(["edit", id, "--allow-unbriefed", &brief]);
    story::merged(n, prof, &args)
}

impl Run<'_> {
    /// plan_row_where: (project, profile, lane) of a row on the board this add read.
    pub(super) fn row_where(&self, id: &str) -> (String, String, String) {
        let Some(b) = &self.board else {
            return Default::default();
        };
        b.at("rows")
            .items()
            .iter()
            .find(|r| r.at("id").text() == id)
            .map(place_of)
            .unwrap_or_default()
    }

    /// phase_picked: the group is queued, as no --phase was given or it names one of `phases`.
    pub(super) fn phase_picked(&self, phases: &str) -> bool {
        self.picked.is_empty()
            || phases
                .split_whitespace()
                .any(|p| self.picked.iter().any(|k| k == p))
    }

    /// phases_holder: the live item that holds every one of `phases`, none when no item does. A phase no
    /// item holds by its number is held by the item that works the row its line carries, so a line
    /// renumbered while its item runs is the same phase (ar-11994).
    fn phases_holder(&self, phases: &str) -> R<String> {
        let mut by = String::new();
        let mut first = true;
        let mut marked = 0;
        let items = owners::active_items(&self.s.dir);
        for p in phases.split_whitespace() {
            let mut own = self
                .live_owner("plan", &format!("{}#{p}", self.planf), "")?
                .into_iter()
                .next()
                .unwrap_or_default();
            if own.is_empty() {
                if let Some(o) = marked_holder(&self.list, &items, &self.planf, phases, p) {
                    own = o;
                    marked += 1;
                }
            }
            if first {
                by = own;
                first = false;
            } else if own != by {
                let head = phases.split_whitespace().next().unwrap_or("");
                let none = |s: &str| {
                    if s.is_empty() {
                        "no item".to_string()
                    } else {
                        s.to_string()
                    }
                };
                return Err(addops::die(format!(
                    "phases {phases} of {} are one item now, but phase {head} is held by {} and phase {p} by {} (nothing was added)",
                    self.planf,
                    none(&by),
                    none(&own)
                )));
            }
        }
        // Every phase held by its row mark: the item's phases: may name the old numbers; the row is the identity.
        if !by.is_empty() && marked < phases.split_whitespace().count() {
            if let Ok(Some(f)) = gate::find_item(&self.s.dir, &by) {
                let held = store::field(&f, "phases");
                if !store::field(&f, "plan").is_empty() && held != phases {
                    return Err(addops::die(format!(
                        "{by} is queued with other phases than {} gives it now: {held}, not {phases} (nothing was added)",
                        self.planf
                    )));
                }
            }
        }
        Ok(by)
    }

    /// promoted_holder: the item that works the started board row `proj:id` for `phases`.
    fn promoted_holder(&self, row: &str, phases: &str) -> R<String> {
        let (proj, id) = match row.split_once(':') {
            Some((p, _)) => (p, row.rsplit(':').next().unwrap_or("")),
            None => ("", row),
        };
        let mut own = self
            .live_owner("row", row, "")?
            .into_iter()
            .next()
            .unwrap_or_default();
        if own.is_empty() && !self.finished_ok(id, "", &format!("board:{row}")).is_empty() {
            own = id.to_string();
        }
        if !own.is_empty() {
            return Ok(own);
        }
        if matches!(gate::find_any(&self.s.dir, id), Ok(Some(_))) {
            eprintln!(
                "agent-queue: row {id} stands for phases {phases} of {} and is started, but its item {id} closed not ok: queued the phase afresh (notes ptask {proj} unstart {id} returns the row)",
                self.planf
            );
            return Ok(String::new());
        }
        Err(addops::die(format!(
            "row {id} stands for phases {phases} of {} and is started, {}",
            self.planf,
            no_item_works(proj, id)
        )))
    }

    /// phase_row_holder: the item that works the started row an earlier add filed for `slug`.
    fn phase_row_holder(&self, slug: &str, phases: &str) -> R<String> {
        let Some(r) = self.rowup.get(slug) else {
            return Ok(String::new());
        };
        let id = r.rsplit(':').next().unwrap_or("");
        let held = self.rowph.get(id).map(String::as_str).unwrap_or("");
        if held != phases {
            return Err(addops::die(format!(
                "row {r} holds phases {held} of {}, which gives {slug} phases {phases} now (nothing was added; keep each filed phase's P<N> label)",
                self.planf
            )));
        }
        self.promoted_holder(r, phases)
    }

    /// The live item that works every row a fresh phase takes holds it, since filed beside it the phase
    /// ran a second session on the same work (ar-11954); one with some rows worked waits after their
    /// items (`taken_by`). Empty when the phase is the plan's to file.
    fn taken_holder(&mut self, slug: &str, phases: &str) -> String {
        let rows = plantakes::rows(&self.ranked, slug).to_vec();
        if rows.is_empty() {
            return String::new();
        }
        let items = owners::active_items(&self.s.dir);
        match plantakes::worked(&rows, &items, slug, &self.planf) {
            Worked::Free => String::new(),
            Worked::Held(o) => {
                eprintln!(
                    "agent-queue: phase {phases} of {} takes {}, which {o} already works: no second item",
                    self.planf,
                    rows.join(" ")
                );
                o
            }
            Worked::Wait(by) => {
                eprintln!(
                    "agent-queue: phase {phases} of {} takes rows that {} already work: it waits after them",
                    self.planf,
                    by.join(" ")
                );
                self.taken_by.insert(slug.to_string(), by);
                String::new()
            }
        }
    }

    /// plan_claimless_holder: the live item `slug` holds the one phase its slug stands for, though it claims
    /// none: no phases: field, and its task names no other phase of the plan.
    fn claimless_holder(&self, slug: &str, phases: &str) -> bool {
        if phases.contains(' ') {
            return false;
        }
        let Ok(Some(f)) = gate::find_item(&self.s.dir, slug) else {
            return false;
        };
        if !store::field(&f, "phases").is_empty() {
            return false;
        }
        let body = hold::body(&f);
        named_phases(&body, &base(&self.planf))
            .iter()
            .all(|n| n == phases)
    }

    /// plan_row_split: a filed row holds other phases than the plan gives `slug` now. Narrowed when the plan
    /// only split it; a refusal otherwise.
    fn row_split(&mut self, slug: &str, id: &str, phases: &str, brief: &str) -> R<()> {
        let was = self.rowph.get(id).cloned().unwrap_or_default();
        let extra: String = phases
            .split_whitespace()
            .filter(|d| !word_in(&was, d))
            .map(|d| format!(" {d}"))
            .collect();
        let mut loose = String::new();
        if extra.is_empty() {
            let ticked: Vec<String> = plans::phase_list(&self.planf)
                .iter()
                .filter(|p| p.at("state").text() == "done")
                .map(|p| p.at("n").text())
                .collect();
            for d in was.split_whitespace() {
                if word_in(phases, d)
                    || self.landed.contains_key(d)
                    || ticked.iter().any(|t| t == d)
                    || self.rowph.iter().any(|(r, ph)| r != id && word_in(ph, d))
                {
                    continue;
                }
                if self
                    .live_owner("plan", &format!("{}#{d}", self.planf), "")?
                    .is_empty()
                {
                    loose.push_str(&format!(" {d}"));
                }
            }
            if loose.is_empty() {
                if let Some(nb) = self.narrowed_brief(id, brief) {
                    self.nbrief.insert(slug.to_string(), nb);
                    self.narrow.push((slug.to_string(), phases.to_string()));
                    return Ok(());
                }
            }
        }
        let why = if !extra.is_empty() {
            format!("and phase(s){extra} are not on that row")
        } else if !loose.is_empty() {
            format!("and phase(s){loose} it would drop are on no other row or item")
        } else {
            NO_BRIEF_LINE.to_string()
        };
        Err(self.split_refusal(slug, id, &was, phases, &why))
    }

    /// The refusal for row `id`, filed for phases `was`, that the plan now gives `slug` as `phases`.
    fn split_refusal(&self, slug: &str, id: &str, was: &str, phases: &str, why: &str) -> i32 {
        addops::die(format!(
            "row {id} holds phases {was} of {}, which gives {slug} phases {phases} now, {why} (nothing was added; keep each filed phase's P<N> label, or, if the plan split the row, narrow it: notes {}edit {id} --allow-unbriefed --brief '<the brief for phases {phases}>')",
            self.planf,
            self.edit_prefix(id)
        ))
    }

    /// The `[--profile P ]ptask <project> [--owner agent ]` words of the command that edits row `id`.
    fn edit_prefix(&self, id: &str) -> String {
        let (proj, prof, lane) = self.row_where(id);
        let prof = if prof.is_empty() {
            String::new()
        } else {
            format!("--profile {prof} ")
        };
        let proj = if proj.is_empty() {
            "<project>".to_string()
        } else {
            proj
        };
        let owner = if lane.is_empty() || lane == "agent" {
            "--owner agent "
        } else {
            ""
        };
        format!("{prof}ptask {proj} {owner}")
    }

    /// The row's details with its joined brief line (the one the scan read) swapped for `brief`.
    pub(super) fn narrowed_brief(&self, id: &str, brief: &str) -> Option<String> {
        let b = self.board.as_ref()?;
        let row = b
            .at("rows")
            .items()
            .iter()
            .find(|r| r.at("id").text() == id)?;
        narrowed(row.at("details"), &base(&self.planf), brief)
    }

    /// add_plan_scan: read the board and the queue for what the plan already has, and settle which phases are
    /// fresh. Refuses before anything is written.
    pub(super) fn scan(&mut self) -> R<()> {
        let planf = self.planf.clone();
        self.taken = self.live_owner(
            "plan",
            &planf,
            &crate::env_set("AGENT_QUEUE_ITEM").unwrap_or_default(),
        )?;
        let pepic = planfile::epic(self.n, &planf).unwrap_or_default();
        self.scan_board(&pepic)?;
        if !self.a.repeat {
            for (n, slug) in planscan::plan_landed(&self.s.dir, &planf) {
                self.landed.entry(n.to_string()).or_insert(By::Item(slug));
            }
            self.landed_rows(&pepic);
        }
        for p in self.picked.clone() {
            if !self.rows.iter().any(|r| word_in(&r.phases, &p)) {
                return Err(addops::die(format!(
                    "--phase {p}: {planf} has no open phase {p} (nothing was added)"
                )));
            }
        }
        let rows = self.rows.clone();
        for r in &rows {
            self.settle_row(r)?;
        }
        self.after_gate()?;
        if self.fresh.is_empty() && self.narrow.is_empty() {
            self.raise_rows(); // a mark added to a filed plan is the whole point of this re-add
            self.stamp();
            self.refresh_rows(); // so is an edited line
            return Err(addops::die(self.nothing_fresh()));
        }
        for s in &self.fresh {
            if matches!(gate::find_item(&self.s.dir, s), Ok(Some(_))) {
                return Err(addops::die(format!(
                    "already in the queue: {s} (nothing was added)"
                )));
            }
        }
        Ok(())
    }

    /// The phases a done board row landed. One an open or started row holds is left to that row, since it was
    /// filed again on purpose (--repeat).
    fn landed_rows(&mut self, pepic: &str) {
        let Some(b) = &self.board else { return };
        for (n, id) in planscan::rows_landed(b, &self.planf, pepic, &self.list) {
            if !self.rowph.values().any(|ph| word_in(ph, &n)) {
                self.landed.entry(n).or_insert(By::Row(id));
            }
        }
    }

    /// The board rows that stand for this plan's phases, sorted into open (`rowof`) and started
    /// (`rowup`), each at the lines that carry its id. One whose id no line carries stands at the phases it was filed for.
    fn scan_board(&mut self, pepic: &str) -> R<()> {
        let planf = self.planf.clone();
        self.board = story::board_of_plans(self.n);
        let mut plain: Vec<String> = Vec::new();
        let found = self
            .board
            .as_ref()
            .map(|b| planscan::phase_rows(b, &planf, pepic))
            .unwrap_or_default();
        for r in found {
            if r.id.is_empty() {
                continue;
            }
            if r.filed != r.phases && !r.filed.is_empty() {
                self.rowfiled.insert(r.id.clone(), r.filed.clone());
            }
            if r.phases.is_empty() {
                if r.gated && r.state == "open" {
                    plain.push(r.id);
                }
                continue;
            }
            let first = r.phases.split_whitespace().next().unwrap_or("");
            let key = self.chain_slug(first);
            if r.state == "open" {
                self.rowof.insert(key, r.id.clone());
            } else {
                self.rowup.insert(key, format!("{}:{}", r.project, r.id));
            }
            self.rowph.insert(r.id, r.phases);
        }
        if !plain.is_empty() {
            return Err(addops::die(format!(
                "phases of {planf} already wait on the board: rows {} (nothing was added; queue a phase that is not on one with a plain add)",
                plain.join(" ")
            )));
        }
        Ok(())
    }

    /// One phase row of the plan: held by an item, split by a board row, queued already, fresh, or not picked.
    fn settle_row(&mut self, r: &super::planrun::Row) -> R<()> {
        let planf = self.planf.clone();
        let (s, ph) = (&r.slug, &r.phases);
        let mut by = self.phases_holder(ph)?;
        if by.is_empty() {
            by = self.phase_row_holder(s, ph)?;
        }
        if !by.is_empty() {
            self.holder.insert(s.clone(), by);
        } else if let Some(id) = self.rowof.get(s).cloned() {
            if self.rowph.get(&id) != Some(ph) {
                self.row_split(s, &id, ph, &r.task())?;
            } else if self.rowfiled.contains_key(&id) {
                // Its lines moved since it was filed: its brief names them as they are numbered now.
                let Some(nb) = self.narrowed_brief(&id, &r.task()) else {
                    let was = self.rowfiled[&id].clone();
                    return Err(self.split_refusal(s, &id, &was, ph, NO_BRIEF_LINE));
                };
                self.nbrief.insert(s.clone(), nb);
                self.narrow.push((s.clone(), ph.clone()));
            }
        } else if word_in(&self.taken.join(" "), s) {
            if !self.claimless_holder(s, ph) {
                return Err(addops::die(format!(
                    "{s} is queued with other phases than {planf} gives it now (nothing was added)"
                )));
            }
            self.holder.insert(s.clone(), s.clone());
        } else if self.phase_picked(ph) {
            let by = self.taken_holder(s, ph);
            if !by.is_empty() {
                self.holder.insert(s.clone(), by);
                return Ok(());
            }
            self.fresh.push(s.clone());
            self.check_deps(r)?;
        } else {
            self.unpicked.insert(s.clone(), ph.clone());
        }
        Ok(())
    }

    /// A fresh phase must not wait on an open phase no item holds and --phase does not name.
    fn check_deps(&self, r: &super::planrun::Row) -> R<()> {
        if r.dep == "base" {
            return Ok(());
        }
        for d in r.dep.split(',').filter(|d| !d.is_empty()) {
            let d = self.chain_slug(d);
            let Some(up) = self.unpicked.get(&d) else {
                continue;
            };
            if self.finished_ok(&d, "", "").is_empty() && self.phases_landed_by(up).is_none() {
                return Err(addops::die(format!(
                    "phase {} of {} waits on {d}, the item of an open phase no item holds and --phase does not name: name that phase too, or mark the line (independent) or (after N; needs <result>) (nothing was added)",
                    r.phases, self.planf
                )));
            }
        }
        Ok(())
    }

    /// --after names items the first fresh phase must be able to wait on.
    fn after_gate(&self) -> R<()> {
        let after = &self.a.after;
        if after.is_empty() {
            return Ok(());
        }
        let first = self
            .fresh
            .first()
            .cloned()
            .unwrap_or_else(|| self.prefix.clone());
        let w = super::add::call("add-run", &super::add::world_args(self.s), vec![])
            .and_then(|c| cli::hold_world(&c));
        let gated = w.and_then(|w| writers::add_gates(&w, &first, after, "", "", "").map(|_| ()));
        gated.map_err(addops::die)
    }

    /// The refusal for a plan whose every phase is queued or filed already.
    fn nothing_fresh(&self) -> String {
        let mut hs: Vec<&String> = self.holder.values().collect();
        hs.sort();
        hs.dedup();
        let held: String = hs.iter().map(|h| format!(" {h}")).collect();
        let mut ids: Vec<&String> = self.rowof.values().collect();
        ids.sort_by(|a, b| fleet_base::ere::collate(a, b));
        ids.dedup();
        let rows = if ids.is_empty() {
            String::new()
        } else {
            let sep = if self.holder.is_empty() { "" } else { "," };
            format!(
                "{sep} rows {}",
                ids.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" ")
            )
        };
        let named = if self.picked.is_empty() {
            ""
        } else {
            " named by --phase"
        };
        format!(
            "the phases of {}{named} are already queued or filed:{held}{rows} (nothing was added)",
            self.planf
        )
    }

    /// A narrowed row's text names its phases as `(P<a>+<b>,` or `(P..)`: rewrite that label to the new phases.
    fn retag_row(&self, id: &str, was: &str, ph: &str, (proj, prof, lane): (&str, &str, &str)) {
        let text = self
            .board
            .as_ref()
            .and_then(|b| {
                b.at("rows")
                    .items()
                    .iter()
                    .find(|r| r.at("id").text() == id)
                    .map(|r| r.at("text").text())
            })
            .unwrap_or_default();
        let (wp, np) = (was.replace(' ', "+"), ph.replace(' ', "+"));
        for suf in [",", ")"] {
            let old = format!("(P{wp}{suf}");
            if !text.contains(&old) {
                continue;
            }
            let new = text.replacen(&old, &format!("(P{np}{suf}"), 1);
            let t = format!("--text={new}");
            let mut a2: Vec<&str> = vec!["ptask", proj];
            if lane == "agent" {
                a2.extend(["--owner", "agent"]);
            }
            a2.extend(["edit", id, &t]);
            let (rc, _) = story::call(self.n, prof, &a2);
            if rc != 0 {
                let pf = if prof.is_empty() {
                    String::new()
                } else {
                    format!("--profile {prof} ")
                };
                let fl = if lane == "agent" {
                    "--owner agent "
                } else {
                    ""
                };
                eprintln!(
                    "agent-queue: row {id} still reads (P{wp}: notes {pf}ptask {proj} {fl}edit {id} --text '<its text with (P{np}>'"
                );
            }
            break;
        }
    }

    /// add_plan_narrow: each row row_split found split by the plan, or whose lines moved since it was filed,
    /// holds the phases they give it from here on; `rowfiled` keeps what it held before, which
    /// [`Self::write_narrows`] and the split waiters read.
    pub(super) fn narrow_rows(&mut self) {
        for (s, ph) in self.narrow.clone() {
            let Some(id) = self.rowof.get(&s).cloned() else {
                continue;
            };
            let was = self
                .rowfiled
                .get(&id)
                .or_else(|| self.rowph.get(&id))
                .cloned()
                .unwrap_or_default();
            self.rowfiled.insert(id.clone(), was);
            self.rowph.insert(id, ph);
        }
    }

    /// The open rows whose plan line was edited since they were filed, briefed again (planrefresh.rs). Not
    /// one the narrowing briefs.
    pub(super) fn refresh_rows(&self) {
        let Some(b) = &self.board else { return };
        let skip = self
            .narrow
            .iter()
            .filter_map(|(s, _)| self.rowof.get(s).cloned())
            .collect();
        planrefresh::refresh(self.n, b, &self.planf, &self.rows, &skip, self.a.dry);
    }

    /// Each row [`Self::narrow_rows`] narrowed or moved gets the brief its lines built and its P label, once
    /// the phases are filed and its waiters gated: the brief is what tells a later add the row was split.
    /// A row in `keep` keeps its brief, so the next add sees the split again (ar-12634).
    pub(super) fn write_narrows(&self, keep: &HashSet<String>) -> R<()> {
        let planf = &self.planf;
        for (s, ph) in &self.narrow {
            let Some(id) = self.rowof.get(s) else {
                continue;
            };
            let was = self.rowfiled.get(id).cloned().unwrap_or_default();
            let (was_and, ph_and) = (was.replace(' ', " and "), ph.replace(' ', " and "));
            let (verb, past, why) = if ph.split_whitespace().all(|p| word_in(&was, p)) {
                ("narrow", "narrowed", "as the plan split them")
            } else {
                ("move", "moved", "where the lines that carry its id sit now")
            };
            if self.a.dry {
                println!(
                    "would {verb} row {id} ({s}) from phases {was_and} to {ph_and} of {planf}"
                );
                continue;
            }
            if keep.contains(id) {
                eprintln!("agent-queue: kept row {id} ({s}) at phases {was_and} of {planf}, whose rows outside the plan are not all gated on its parts: add the plan again to gate them and narrow it");
                continue;
            }
            let (proj, prof, lane) = self.row_where(id);
            let proj = if proj.is_empty() {
                "?".to_string()
            } else {
                proj
            };
            let at = (proj, prof, lane);
            let brief = self.nbrief.get(s).cloned().unwrap_or_default();
            let (rc, out) = brief_row(self.n, &at, id, &brief);
            let (proj, prof, lane) = at;
            if rc != 0 {
                return Err(addops::die(format!(
                    "row {id} holds phases {was} of {planf}, which gives {s} phases {ph} now, and its brief was not {past}: {} (its phases are filed; add the plan again to {verb} it)",
                    story::last_line(&out)
                )));
            }
            self.retag_row(id, &was, ph, (&proj, &prof, &lane));
            eprintln!("agent-queue: {past} row {id} ({s}) from phases {was_and} to {ph_and} of {planf}, {why}");
        }
        Ok(())
    }
}

/// A row's `details` with its brief line (one naming phases of plan file `p`) swapped for `brief`;
/// none when no line names them. The row's goal: and check: lines that plan::goal_check wrote go
/// with it, so a narrowed row's goal names its phases now; a goal or check written by hand stays,
/// and then the brief's line of that key is left out. A taken row's own words, above its mark line, stay as
/// they are (ar-12351: a rewrite dropped the goal it had before the plan took it).
pub(super) fn narrowed(d: &Value, p: &str, brief: &str) -> Option<String> {
    let all = planscan::detail_lines(d);
    let (own, lines) = planscan::split_taken(&all);
    let hand = |k: &str| {
        lines
            .iter()
            .any(|l| l.starts_with(k) && !plan::goal_check_line(l))
    };
    let kept: Vec<&str> = brief
        .lines()
        .filter(|l| {
            !["goal: ", "check: "]
                .iter()
                .any(|k| l.starts_with(k) && hand(k))
        })
        .collect();
    let re = Ere::new(&format!(
        "(^|[[:space:]]){}",
        crate::planlinks::PHASE_SENTENCE
    ));
    let mut hit = false;
    let mut out = own.to_vec();
    for l in lines {
        if !hit && re.is_match(l) && l.contains(p) {
            out.push(kept.join("\n"));
            hit = true;
        } else if !plan::goal_check_line(l) {
            out.push(l.clone());
        }
    }
    hit.then(|| out.join("\n"))
}

/// Why a row whose phases moved cannot be rebriefed: its brief is not on one detail line.
const NO_BRIEF_LINE: &str =
    "and no one detail line of the row names those phases and the plan's file, so it cannot be narrowed here";

#[cfg(test)]
mod tests {
    use super::*;

    fn line(n: f64, row: &str) -> plan::Phase {
        plan::Phase {
            row: (!row.is_empty()).then(|| row.to_string()),
            ..plan::Phase::new(
                "open".into(),
                format!("P{n} test(sessions): waits"),
                Value::Num(n),
            )
        }
    }

    fn item(slug: &str, row: &str, plan: &str, phases: &str) -> owners::Item {
        owners::Item {
            slug: slug.into(),
            row: format!("agent-runtime:{row}"),
            plan: plan.into(),
            phases: phases.into(),
            ..owners::Item::default()
        }
    }

    fn held(list: &[plan::Phase], items: &[owners::Item], group: &str, n: &str) -> Option<String> {
        marked_holder(list, items, "/p/plan.md", group, n)
    }

    #[test]
    fn a_renumbered_line_is_held_by_the_item_that_works_its_row_mark() {
        // P4 relabelled P9 while ar-11840, promoted from its row, runs: no item holds plan#9.
        let list = [line(9.0, "ar-11840"), line(6.0, "")];
        let items = [item("ar-11840", "ar-11840", "", "")];
        assert_eq!(held(&list, &items, "9", "9").as_deref(), Some("ar-11840"));
        assert_eq!(held(&list, &items, "6", "6"), None, "a line with no mark");
        assert_eq!(
            held(&list, &items, "4", "4"),
            None,
            "no line has that label"
        );
        assert_eq!(held(&list, &[], "9", "9"), None, "no item works the row");
        let resume = owners::Item {
            from: "ask:ar-11840".into(),
            ..item("resume", "ar-11840", "", "")
        };
        assert_eq!(
            held(&list, &[resume], "9", "9"),
            None,
            "an ask's resume item"
        );
    }

    #[test]
    fn a_row_two_phases_share_holds_only_their_whole_group() {
        let shared = [line(4.0, "ar-1"), line(5.0, "ar-1")];
        let p4 = [item("pl-p4", "ar-1", "/p/plan.md", "4")];
        assert_eq!(
            held(&shared, &p4, "5", "5"),
            None,
            "a sibling on the same row"
        );
        assert_eq!(
            held(&shared, &p4, "4 5", "5"),
            None,
            "a group the row widened"
        );
        let both = [item("pl-p4", "ar-1", "/p/plan.md", "1 2")];
        assert_eq!(held(&shared, &both, "4 5", "4").as_deref(), Some("pl-p4"));
        assert_eq!(held(&shared, &both, "4 5", "5").as_deref(), Some("pl-p4"));
        let other = [item("pl-p4", "ar-1", "/p/other.md", "1 2")];
        assert_eq!(
            held(&shared, &other, "4 5", "4"),
            None,
            "another plan's item"
        );
    }

    #[test]
    fn a_task_names_the_phases_of_its_plan() {
        let b = "plan.md";
        assert_eq!(
            named_phases("Phase 4 of the plan /x/plan.md: do it", b),
            ["4"]
        );
        assert_eq!(named_phases("P7 of plan.md", b), ["7"]);
        assert_eq!(named_phases("see /x/plan.md phase p9", b), ["9"]);
        assert!(named_phases("Phase 4 of the plan /x/other.md", b).is_empty());
    }

    #[test]
    fn a_narrowed_row_swaps_its_brief_line_and_the_goal_and_check_add_wrote() {
        let goal3 = "goal: two; three, merged as the plan lays out";
        let check3 = "check: the plan's Phases checklist ticks phases 2 and 3 with the PR that landed them, and its checks ran green";
        let d = Value::Arr(
            [
                "why: split",
                "Phases 2 and 3 of the plan /x/plan.md: two; three.",
                goal3,
                check3,
                "item: a-p2",
            ]
            .map(|l| Value::Str(l.into()))
            .to_vec(),
        );
        let brief = format!(
            "Phase 2 of the plan /x/plan.md: two.\n{}",
            plan::goal_check("2", "two")
        );
        assert_eq!(
            narrowed(&d, "plan.md", &brief).unwrap(),
            format!("why: split\n{brief}\nitem: a-p2")
        );
        assert_eq!(narrowed(&d, "other.md", &brief), None);
        // A check written by hand stays, and the brief's own check: is left out; its goal: still swaps.
        let mut v = d.items().to_vec();
        v[3] = Value::Str("check: the dashboard shows X live".into());
        let got = narrowed(&Value::Arr(v), "plan.md", &brief).unwrap();
        assert!(got.contains("check: the dashboard shows X live"), "{got}");
        assert!(
            !got.contains("ticks phase 2") && !got.contains(goal3),
            "{got}"
        );
        assert!(
            got.contains("goal: two, merged as the plan lays out"),
            "{got}"
        );
    }

    #[test]
    fn a_file_name_is_quoted_for_a_pattern() {
        assert_eq!(quote("a.b"), "a\\.b");
    }
}
