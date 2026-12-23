//! `agent-queue add --plan`, the phases a re-cut plan lost: a live item or board row an earlier add filed
//! for a line the checklist no longer has under those words. Matched by number alone it would stand for
//! whatever line sits at that number now, or for none, while its own phase was filed again under another
//! number and ran twice (ar-11080 and ar-11089 both ran one phase, ar-11114). So the add drops a queued
//! item with its row, and an open row, with the reason on each, and files the plan's phases as they read
//! now; an open row whose words only sit on another line takes that line's brief (`place_moved`). A started
//! one refuses the add, since only a person or its session can say which phase it works.
//!
//! Only a brief the add wrote is read so (plan::brief_titles): a row or item worded by hand has no words
//! to compare and keeps standing for the phase it numbers, as does one whose line was only reworded
//! (plan::stands). A lost row the human owns is left on the board and said, and one that was on the board
//! before a phase took it is given back, open and with its own words, as that work is still to do (ar-11151).

use super::add;
use super::addops;
use super::cancelverbs;
use super::gate;
use super::hold;
use super::owners::{self, Item};
use super::phaseresolve;
use super::plan;
use super::planhold::{base, no_item_works, word_in};
use super::planrun::{Run, R};
use super::planscan::{self, PhaseRow};
use super::setlink;
use super::setrows;
use super::store;
use super::story;
use fleet_base::json::{self, Value};
use std::path::Path;

/// A queued item (by slug) or an open board row (by id) whose phase the plan lost.
#[derive(Debug, Clone)]
pub(super) struct Lost {
    pub key: String,
    pub item: bool,
    pub why: String,
    /// The phases it was filed for.
    was: String,
    /// The phases its words sit at now.
    now: Option<String>,
    /// The row that has those words already.
    dup: Option<String>,
}

impl Run<'_> {
    /// Whether the words of a lost row or item sit on phase `n` now.
    pub(super) fn moved_onto(&self, n: &str) -> bool {
        let now = |l: &Lost| l.now.as_deref().is_some_and(|ph| word_in(ph, n));
        self.lost.iter().any(now)
    }

    /// Whether this add drops the item `slug`.
    pub(super) fn drops_item(&self, slug: &str) -> bool {
        self.lost.iter().any(|l| l.item && l.key == slug)
    }

    /// Whether the item `slug` holds none of the plan's phases: this add drops it, or leaves it alone.
    pub(super) fn holds_none(&self, slug: &str) -> bool {
        self.drops_item(slug) || self.left.iter().any(|l| l == slug)
    }

    /// Whether this add leaves a lost phase alone: --phase names other phases than the ones it held and
    /// the one its words sit at now (`at`). A picked one refuses, as the drop leaves the plan's other
    /// phases to file again.
    fn unpicked_loss(&self, what: &str, phases: &str, at: Option<&str>) -> R<bool> {
        if self.picked.is_empty() {
            return Ok(false);
        }
        if !self.phase_picked(phases) && !at.is_some_and(|n| self.phase_picked(n)) {
            return Ok(true);
        }
        Err(addops::die(format!(
            "{what} was filed for phase {phases} of {}, which no longer has it under those words: run the add without --phase, which drops it and files every phase as the plan reads now (nothing was added)",
            self.planf
        )))
    }

    fn why(&self, phases: &str, at: Option<&str>) -> String {
        let now = at.map_or(String::new(), |n| {
            format!("; that work is its phase {n} now")
        });
        format!(
            "{} was re-cut and no longer has phase {} under these words{now}",
            base(&self.planf),
            phases.replace(' ', " and ")
        )
    }

    /// The phases `it` was filed for and the number its words sit at now, when the plan lost them. None for
    /// an item that holds its phases still, that was worded by hand, or that an add filed after this host's
    /// copy of the plan was written. A promoted row's item says when it was promoted, not when it was filed.
    fn item_loss(&self, it: &Item) -> Option<(String, Option<String>)> {
        let f = Path::new(&it.file);
        if it.plan.is_empty() {
            let (phases, titles) = planscan::task_brief(&it.task, &self.planf)?;
            return (!plan::stands(&self.list, &phases, &titles))
                .then(|| (phases, plan::titled_at(&self.list, &titles)));
        }
        if !planscan::same_plan(&it.plan, &self.planf) {
            return None;
        }
        let keys = json::parse(&store::field(f, "phase_keys"))?;
        (plan::key_gone(&self.list, &keys, &it.phases)
            && phaseresolve::behind(f, &self.planf, &self.list, &[]).is_none())
        .then(|| (it.phases.clone(), None))
    }

    /// The live items whose phase the plan lost: a queued one is dropped by this add, a started one
    /// refuses it. The caller's own item is the phase it re-cut the plan from, so it keeps its number
    /// unless its words sit at another line.
    pub(super) fn lost_items(&mut self) -> R<()> {
        let planf = self.planf.clone();
        let me = add::env("AGENT_QUEUE_ITEM").unwrap_or_default();
        for it in owners::active_items(&self.s.dir) {
            if it.replay() || !it.names_plan(&planf) {
                continue;
            }
            let Some((phases, at)) = self.item_loss(&it) else {
                continue;
            };
            let (slug, at) = (&it.slug, at.as_deref());
            if *slug == me && at.is_none() {
                continue;
            }
            if self.unpicked_loss(slug, &phases, at)? {
                self.left.push(slug.clone());
                continue;
            }
            let why = self.why(&phases, at);
            if it.state != "queued" || *slug == me {
                return Err(addops::die(format!(
                    "{slug} is {} and {why}: agent-queue set {slug} plan={planf} phases='{}' if it works that phase, else agent-queue drop {slug} --as moot --why \"<why>\", then run the same add again (nothing was added)",
                    it.state,
                    at.unwrap_or("<N>")
                )));
            }
            self.lost.push(Lost {
                key: slug.clone(),
                item: true,
                why,
                now: at.map(str::to_string),
                was: phases,
                dup: None,
            });
        }
        Ok(())
    }

    /// Whether board row `r` stands for none of the plan's phases, since the plan lost its phase or this add
    /// drops the item that works it. An open one the plan lost is dropped by this add; one a live item works
    /// is left to the item, which says its own phases; a started one no item here works may run on another
    /// host, so it refuses.
    pub(super) fn lost_row(&mut self, r: &PhaseRow) -> R<bool> {
        let lost = r
            .titles
            .as_deref()
            .filter(|t| !plan::stands(&self.list, &r.phases, t));
        if lost.is_none() && self.lost.is_empty() {
            return Ok(false);
        }
        let row = format!("{}:{}", r.project, r.id);
        let by = self.live_owner("row", &row, "")?.into_iter().next();
        if by.as_deref().is_some_and(|b| self.drops_item(b)) {
            return Ok(true);
        }
        let Some(titles) = lost else {
            return Ok(false);
        };
        let at = plan::titled_at(&self.list, titles);
        if by.is_some() || self.unpicked_loss(&format!("row {}", r.id), &r.phases, at.as_deref())? {
            return Ok(true);
        }
        let why = self.why(&r.phases, at.as_deref());
        if r.state == "open" && self.row_where(&r.id).2 == "human" {
            eprintln!(
                "agent-queue: left row {} on the board, as it is the human's: {why}",
                r.id
            );
        } else if r.state == "open" {
            self.lost.push(Lost {
                key: r.id.clone(),
                item: false,
                why,
                was: r.phases.clone(),
                now: at,
                dup: None,
            });
        } else if owners::row_last_done(&self.s.dir, &row).is_none() {
            return Err(addops::die(format!(
                "row {} is started and {why}, {}",
                r.id,
                no_item_works(&r.project, &r.id)
            )));
        }
        Ok(true)
    }

    /// Each lost open row whose words sit on an open line no row, item or landing has yet takes that line's
    /// brief (`narrow_rows` writes it), so its holds, its priority and the rows that wait on it stay. One
    /// whose line has a row already is dropped as that row's duplicate, which its waiters then follow.
    pub(super) fn place_moved(&mut self) -> R<()> {
        for mut l in std::mem::take(&mut self.lost) {
            let line = self
                .rows
                .iter()
                .find(|r| Some(&r.phases) == l.now.as_ref())
                .cloned();
            if let Some(r) = line {
                l.dup = self
                    .rowof
                    .get(&r.slug)
                    .or_else(|| self.rowup.get(&r.slug))
                    .map(|id| id.rsplit(':').next().unwrap_or(id).to_string());
                if !l.item && l.dup.is_none() && self.unheld(&r.phases)? {
                    if let Some(brief) = self.narrowed_brief(&l.key, &r.task()) {
                        self.rowof.insert(r.slug.clone(), l.key.clone());
                        self.rowph.insert(l.key, l.was);
                        self.nbrief.insert(r.slug.clone(), brief);
                        self.narrow.push((r.slug, r.phases));
                        continue;
                    }
                }
            }
            self.lost.push(l);
        }
        Ok(())
    }

    /// Whether no live item holds any of `phases` and none landed them all.
    fn unheld(&self, phases: &str) -> R<bool> {
        for p in phases.split_whitespace() {
            let held = self.live_owner("plan", &format!("{}#{p}", self.planf), "")?;
            if !held.is_empty() {
                return Ok(false);
            }
        }
        Ok(self.phases_landed_by(phases).is_none())
    }

    /// Each lost item and row dropped with its reason, the items first, as one may refuse. notes takes the
    /// `#after/` gate of a dropped row off the rows that waited on it.
    pub(super) fn drop_lost(&self) -> R<()> {
        let mut gone: Vec<&str> = Vec::new();
        for l in &self.lost {
            let what = if l.item { "item" } else { "row" };
            let (would, done) = if !l.item && self.own_words(&l.key).is_some() {
                ("give back", "gave back")
            } else {
                ("drop", "dropped")
            };
            if self.a.dry {
                println!("would {would} {what} {}: {}", l.key, l.why);
                continue;
            }
            let did = if l.item {
                self.drop_item(l)
            } else {
                self.drop_row(&l.key, l)
            };
            if let Err(rc) = did {
                if !gone.is_empty() {
                    eprintln!("agent-queue: dropped before this stopped: {}; the same add run again files what the plan has for them", gone.join(" "));
                }
                return Err(rc);
            }
            gone.push(&l.key);
            eprintln!("agent-queue: {done} {what} {}: {}", l.key, l.why);
        }
        Ok(())
    }

    /// The item dropped, then its board row: reap would drop the row later, but a new item of the same slug
    /// filed before that would start the old row again (storyfile's prior_story). A row given back stays open, so
    /// the dropped item lets go of it for the same reason.
    fn drop_item(&self, l: &Lost) -> R<()> {
        let (key, why) = (&l.key, &l.why);
        let f = gate::find_item(&self.s.dir, key).ok().flatten();
        let f = f.map_or(String::new(), |f| f.to_string_lossy().into_owned());
        let (row, from) = (hold::item_row(&f), hold::head(&f, "from"));
        let args = [key, "--as", "moot", "--why", why].map(str::to_string);
        match cancelverbs::drop(&args) {
            0 => {}
            fleet_base::call::EX_TEMPFAIL => return Err(fleet_base::call::EX_TEMPFAIL),
            _ => {
                return Err(addops::die(format!(
                    "{key} was not dropped (above), and {why} (nothing was added)"
                )))
            }
        }
        let id = row.rsplit(':').next().unwrap_or_default();
        if self.row_where(id).0.is_empty() {
            return Ok(());
        }
        if self.own_words(id).is_some() {
            let mut let_go = vec![key.clone(), "row=".to_string()];
            let_go.extend(from.starts_with("board:").then(|| "from=".to_string()));
            if setlink::set(&let_go) != 0 {
                return Err(addops::die(format!(
                    "{key} was dropped and still records row {id} (above), and {why}: agent-queue set {} (nothing was added)",
                    let_go.join(" ")
                )));
            }
        }
        self.drop_row(id, l)
    }

    /// The board row `id` as this add read it.
    fn board_row(&self, id: &str) -> Option<&Value> {
        let rows = self.board.as_ref()?.at("rows").items();
        rows.iter().find(|r| r.at("id").text() == id)
    }

    /// The words of row `id` that are its own, none for a row the add filed for the phase itself.
    fn own_words(&self, id: &str) -> Option<Vec<String>> {
        planscan::own_words(self.board_row(id)?.at("details"), &self.planf)
    }

    /// One `notes ptask` on row `id`, or the add stops with what notes said.
    fn row_do(&self, id: &str, why: &str, how: &[&str]) -> R<()> {
        let (proj, prof, lane) = self.row_where(id);
        let args = setrows::ptask(&proj, lane == "agent", how);
        let (rc, out) = story::merged(self.n, &prof, &args);
        if rc != 0 {
            return Err(addops::die(format!(
                "row {id} did not take ptask {}, and {why}: {} (nothing was added)",
                how[0],
                story::last_line(&out)
            )));
        }
        Ok(())
    }

    /// The row dropped, or given back when it was on the board before the phase took it.
    fn drop_row(&self, id: &str, l: &Lost) -> R<()> {
        match (self.own_words(id), &l.dup) {
            (Some(own), _) => self.give_back(id, l, &own),
            (None, Some(onto)) if onto != id => {
                self.row_do(id, &l.why, &["drop", "--dup", onto, id])
            }
            (None, _) => self.row_do(id, &l.why, &["drop", "--why", &l.why, id]),
        }
    }

    /// Row `id` open again with its own words, and the plan's rows that waited on it for the lost phase wait on
    /// the row that has the phase now, or no more, as a dropped row's do. Its tags stay, said here: which ones
    /// the phase put there is not on record.
    fn give_back(&self, id: &str, l: &Lost, own: &[String]) -> R<()> {
        let Some(row) = self.board_row(id) else {
            return Ok(());
        };
        if planscan::detail_lines(row.at("details")) != own {
            let brief = format!("--brief={}", own.join("\n"));
            self.row_do(id, &l.why, &["edit", id, "--allow-unbriefed", &brief])?;
        }
        self.row_do(id, &l.why, &["unstart", id])?;
        let gate = format!("after/{id}");
        let onto = l.dup.as_ref().map(|d| format!("after/{d}"));
        let (phases, others) = self.waiters(id, &gate);
        for w in phases {
            let mut how = vec!["tag", "--remove", &gate];
            if let Some(t) = &onto {
                how.extend(["--add", t]);
            }
            how.push(&w);
            self.row_do(&w, &l.why, &how)?;
        }
        for w in others {
            eprintln!(
                "agent-queue: row {w} still waits on row {id}; if only the phase made it wait: {}",
                self.untag(&gate, &w)
            );
        }
        let tags: Vec<String> = row.at("tags").items().iter().map(Value::text).collect();
        if !tags.is_empty() {
            eprintln!(
                "agent-queue: row {id} is open for its own work and keeps its tags (#{}); take off one the phase put there: {}",
                tags.join(" #"),
                self.untag("<tag>", id)
            );
        }
        Ok(())
    }

    /// The command that takes `tag` off row `id`.
    fn untag(&self, tag: &str, id: &str) -> String {
        let (proj, prof, lane) = self.row_where(id);
        let head = setrows::hint_head(&prof, &proj, lane == "agent");
        format!("{head} tag --remove {tag} {id}")
    }

    /// The rows that carry `gate`, on row `id`, less those this add drops: the ones an add filed or briefed for a
    /// phase the plan has, then the rest, which may wait on it of their own accord, as rows the lost phase took
    /// beside it, or as rows given back too.
    fn waiters(&self, id: &str, gate: &str) -> (Vec<String>, Vec<String>) {
        let lost = |w: &str| self.lost.iter().any(|l| l.key == w);
        let rows = self.board.iter().flat_map(|b| b.at("rows").items());
        let (phases, others): (Vec<&Value>, Vec<&Value>) = rows
            .filter(|r| r.at("tags").items().iter().any(|t| t.text() == gate))
            .filter(|r| {
                let w = r.at("id").text();
                w != id && !(lost(&w) && self.own_words(&w).is_none())
            })
            .partition(|r| {
                let d = planscan::detail_lines(r.at("details")).join("\n");
                !lost(&r.at("id").text()) && planscan::task_brief(&d, &self.planf).is_some()
            });
        let ids = |rs: Vec<&Value>| rs.iter().map(|r| r.at("id").text()).collect();
        (ids(phases), ids(others))
    }
}
