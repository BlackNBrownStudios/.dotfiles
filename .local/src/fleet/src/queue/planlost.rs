//! `agent-queue add --plan`, the phases a re-cut plan lost: a live item or board row an earlier add filed
//! for a line the checklist no longer has under those words. Matched by number alone it would stand for
//! whatever line sits at that number now, or for none, while its own phase was filed again under another
//! number and ran twice (ar-11080 and ar-11089 both ran one phase, ar-11114). So the add drops a queued
//! item and an open row, with the reason on each, and files the plan's phases as they read now; a started
//! one refuses the add, since only a person or its session can say which phase it works.
//!
//! Only a brief the add wrote is read so (plan::brief_titles): a row or item worded by hand has no words
//! to compare and keeps standing for the phase it numbers, as does one whose line was only reworded
//! (plan::stands). A lost row the human owns is left on the board and said.

use super::add;
use super::addops;
use super::cancelverbs;
use super::owners::{self, Item};
use super::phaseresolve;
use super::plan;
use super::planhold::base;
use super::planrun::{Run, R};
use super::planscan::{self, PhaseRow};
use super::store;
use super::story;
use crate::json;
use std::path::Path;

/// A queued item (by slug) or an open board row (by id) whose phase the plan lost.
#[derive(Debug, Clone)]
pub(super) struct Lost {
    pub key: String,
    pub item: bool,
    pub why: String,
}

impl Run<'_> {
    /// Whether this add drops the item `slug`.
    pub(super) fn drops_item(&self, slug: &str) -> bool {
        self.lost.iter().any(|l| l.item && l.key == slug)
    }

    /// Whether the plan lost the phases `phases` titled `titles` (plan::stands).
    fn retitled(&self, phases: &str, titles: &str) -> bool {
        let ns: Vec<&str> = phases.split_whitespace().collect();
        !plan::stands(&self.list, &ns, titles)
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
    /// an item that holds its phases still, that was worded by hand, or that is newer than this host's copy
    /// of the plan.
    fn item_loss(&self, it: &Item) -> Option<(String, Option<String>)> {
        let f = Path::new(&it.file);
        let lost = if it.plan.is_empty() {
            let line = it.task.lines().find(|l| l.starts_with("Phase"))?;
            let (phases, rest) = planscan::brief_at(line)?;
            let titles = plan::brief_titles(rest, &self.planf)?;
            self.retitled(&phases, &titles)
                .then(|| (phases, plan::titled_at(&self.list, &titles)))
        } else {
            let keys = json::parse(&store::field(f, "phase_keys"))?;
            plan::key_gone(&self.list, &keys, &it.phases).then(|| (it.phases.clone(), None))
        }?;
        phaseresolve::behind(f, &self.planf, &self.list, &[])
            .is_none()
            .then_some(lost)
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
            if (*slug == me && at.is_none()) || self.unpicked_loss(slug, &phases, at)? {
                continue;
            }
            let why = self.why(&phases, at);
            if it.state != "queued" || *slug == me {
                return Err(addops::die(format!(
                    "{slug} is {} and {why}: agent-queue set {slug} plan={planf} phases={} if it works that phase, else agent-queue drop {slug} --as moot --why \"<why>\", then run the same add again (nothing was added)",
                    it.state,
                    at.unwrap_or("<N>")
                )));
            }
            self.lost.push(Lost {
                key: slug.clone(),
                item: true,
                why,
            });
        }
        self.taken = std::mem::take(&mut self.taken)
            .into_iter()
            .filter(|s| !self.drops_item(s))
            .collect();
        Ok(())
    }

    /// Whether the plan lost the phase of board row `r`, so it stands for none of the plan's phases now. An
    /// open one is dropped by this add. One a live item works goes the item's way: with the item when this
    /// add drops it, else as the item's phase. A started one no item here works may run on another host.
    pub(super) fn lost_row(&mut self, r: &PhaseRow) -> R<bool> {
        let Some(titles) = r.titles.as_deref() else {
            return Ok(false);
        };
        if !self.retitled(&r.phases, titles) {
            return Ok(false);
        }
        let row = format!("{}:{}", r.project, r.id);
        if let Some(by) = self.live_owner("row", &row, "")?.first() {
            return Ok(self.drops_item(by));
        }
        let at = plan::titled_at(&self.list, titles);
        if self.unpicked_loss(&format!("row {}", r.id), &r.phases, at.as_deref())? {
            return Ok(false);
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
            });
        } else if owners::row_last_done(&self.s.dir, &row).is_none() {
            return Err(addops::die(format!(
                "row {} is started and {why}, but no item in this queue works it: an item promoted on another host is here once store-sync pulls it, so run the same add again then; if no host works it, notes ptask {} unstart {} and run it again (nothing was added)",
                r.id, r.project, r.id
            )));
        }
        Ok(true)
    }

    /// Each lost item and row dropped with its reason, the items first, as one may refuse. notes takes the
    /// `#after/` gate of a dropped row off the rows that waited on it, and reap drops a dropped item's row.
    pub(super) fn drop_lost(&self) -> R<()> {
        for Lost { key, item, why } in &self.lost {
            let what = if *item { "item" } else { "row" };
            if self.a.dry {
                println!("would drop {what} {key}: {why}");
                continue;
            }
            if *item {
                let args = [key, "--as", "moot", "--why", why].map(str::to_string);
                match cancelverbs::drop(&args) {
                    0 => {}
                    crate::call::EX_TEMPFAIL => return Err(crate::call::EX_TEMPFAIL),
                    _ => {
                        return Err(addops::die(format!(
                            "{key} was not dropped (above), and {why} (nothing was added)"
                        )))
                    }
                }
            } else {
                self.drop_row(key, why)?;
            }
            eprintln!("agent-queue: dropped {what} {key}: {why}");
        }
        Ok(())
    }

    fn drop_row(&self, id: &str, why: &str) -> R<()> {
        let (proj, prof, lane) = self.row_where(id);
        let mut args = vec!["ptask", proj.as_str()];
        if lane == "agent" {
            args.extend(["--owner", "agent"]);
        }
        args.extend(["drop", "--why", why, id]);
        let (rc, out) = story::merged(self.n, &prof, &args);
        if rc == 0 {
            return Ok(());
        }
        Err(addops::die(format!(
            "row {id} was not dropped, and {why}: {} (nothing was added)",
            story::last_line(&out)
        )))
    }
}
