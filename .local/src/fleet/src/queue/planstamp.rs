//! Each open phase line of a plan ends in the id of the board row that stands for it (`plans::marked`),
//! so a reader finds the phase however its line is reworded, moved or renumbered. `add --plan` writes
//! the ids as it files the rows, and again when every phase is filed already, which puts back an id a
//! rewrite of the plan lost. `agent-queue phase-rows` writes them on plans filed before that and files
//! nothing.

use super::addops::die;
use super::owners::{self, Item};
use super::plan;
use super::planhold::word_in;
use super::planrun::Run;
use super::planscan::{self, realpath_m, PhaseRow};
use super::{hold, planfile, setverbs, story};
use crate::json::Value;
use crate::plans::{self, Mark};
use agent_core::files::{flock_within, Mode};
use std::collections::BTreeSet;
use std::fs;
use std::io;

/// The wait for the plan file's lock, the one plan_phase_append takes.
const LOCK_S: u64 = 10; // mechanism: as long as plan_phase_append's flock -w

const USAGE: &str = "usage: agent-queue phase-rows [--dry-run] <plan.md>...";

impl Run<'_> {
    /// The id of the board row that stands for the phases filed under `slug`: the one this add filed or
    /// kept, else its item's, else the open or started row the scan found.
    fn phase_row(&self, slug: &str) -> Option<String> {
        let held = || self.holder.get(slug).and_then(|by| self.item_row_id(by));
        let found = || {
            self.rowof
                .get(slug)
                .or_else(|| self.rowup.get(slug))
                .cloned()
        };
        let row = self.key.get(slug).cloned().or_else(held).or_else(found)?;
        row.rsplit(':').next().map(str::to_string)
    }

    /// Each open phase that has a board row, as this run read its line. Phases joined in one item share
    /// its row.
    fn marks(&self) -> Vec<Mark> {
        let mut out = Vec::new();
        for r in &self.rows {
            let Some(id) = self.phase_row(&r.slug) else {
                continue;
            };
            for n in r.phases.split_whitespace() {
                let line = self
                    .list
                    .iter()
                    .find(|p| p.state == "open" && p.n.text() == n);
                out.extend(line.map(|p| Mark {
                    n: n.to_string(),
                    name: p.name.clone(),
                    id: id.clone(),
                }));
            }
        }
        out
    }

    /// Write the ids on the plan's lines; nothing on a --dry-run. A plan that cannot be locked or
    /// written is a warning, never a failed add: the rows are filed, and the same add writes the ids.
    pub(super) fn stamp(&self) {
        if self.a.dry {
            return;
        }
        if let Err(e) = write(&self.planf, &self.marks()) {
            eprintln!(
                "agent-queue: could not write the board row ids on the phase lines of {}: {e}",
                self.planf
            );
        }
    }
}

/// Puts `marks` on the lines of `plan` as they read now, under its lock; whether any line changed.
fn write(plan: &str, marks: &[Mark]) -> io::Result<bool> {
    let Some(_held) = flock_within(fs::File::open(plan)?, Mode::Exclusive, LOCK_S)? else {
        return Err(io::Error::other("its lock is busy"));
    };
    let Some(new) = plans::marked(&fs::read_to_string(plan)?, marks) else {
        return Ok(false);
    };
    // The file's time says when its author last wrote it (own_plan_pointer, archive-stale-plans.sh),
    // which an id does not change.
    let was = fs::metadata(plan)?.modified()?;
    // Written in place: a renamed copy would leave the next writer's lock on the old inode.
    fs::write(plan, new)?;
    fs::File::options()
        .write(true)
        .open(plan)?
        .set_modified(was)?;
    Ok(true)
}

/// `agent-queue phase-rows [--dry-run] <plan>...`: the ids on plans whose phases were filed before
/// `add --plan` wrote them, one `<plan>\tP<n>\t<id>` line for each it writes (would write, on a
/// --dry-run). It files, drops and narrows nothing, and reads no wait marker, so a plan `add --plan`
/// refuses gets its ids too. Exit 1 when a plan could not be read or written.
pub fn phase_rows(args: &[String]) -> i32 {
    let dry = args.first().is_some_and(|a| a == "--dry-run");
    let files = &args[usize::from(dry)..];
    if files.is_empty() || files.iter().any(|f| f.starts_with('-')) {
        return die(USAGE);
    }
    setverbs::synced(|s| {
        let Some(board) = story::board_waiting(&story::Real) else {
            return die("phase-rows: the board could not be read (nothing was written)");
        };
        let items = owners::active_items(&s.dir);
        let mut rc = 0;
        for f in files {
            let planf = realpath_m(f);
            let epic = planfile::epic(&story::Real, &planf).unwrap_or_default();
            let done = filed(&planf, &planscan::phase_rows(&board, &planf, &epic), &items)
                .and_then(|marks| {
                    if !dry {
                        write(&planf, &marks).map_err(|e| e.to_string())?;
                    }
                    Ok(marks)
                });
            match done {
                Ok(marks) => marks
                    .iter()
                    .for_each(|m| println!("{f}\tP{}\t{}", m.n, m.id)),
                Err(e) => {
                    eprintln!("agent-queue: phase-rows: {f}: {e}");
                    rc = 1;
                }
            }
        }
        rc
    })
}

/// Each open phase of the plan that names no row and has one: the board row whose brief names it, by
/// its titles where they sit now, or the row of the item that works it. One with two is left, and said.
fn filed(planf: &str, rows: &[PhaseRow], items: &[Item]) -> Result<Vec<Mark>, String> {
    let lines = plans::phase_list(planf);
    if lines.is_empty() {
        return Err("no Phases checklist".into());
    }
    let list = plan::phases(&Value::Arr(lines.clone()).to_json())?;
    let on: Vec<(&str, String)> = rows
        .iter()
        .map(|r| (r.id.as_str(), row_at(&list, r)))
        .collect();
    let mut out = Vec::new();
    for (p, line) in list.iter().zip(&lines) {
        if p.state != "open" || line.at("row").truthy() {
            continue;
        }
        let n = p.n.text();
        let of_rows = on
            .iter()
            .filter(|(_, at)| word_in(at, &n))
            .map(|(id, _)| id.to_string());
        let of_items = items
            .iter()
            .filter(|it| !it.replay() && it.names_plan(planf) && it.holds_phase(planf, &n))
            .filter_map(|it| {
                hold::item_row(&it.file)
                    .rsplit(':')
                    .next()
                    .map(String::from)
            })
            .filter(|id| !id.is_empty());
        let ids: BTreeSet<String> = of_rows.chain(of_items).collect();
        match ids.len() {
            0 => {}
            1 => out.extend(ids.into_iter().map(|id| Mark {
                n: n.clone(),
                name: p.name.clone(),
                id,
            })),
            _ => eprintln!(
                "agent-queue: phase-rows: {planf}: phase {n} is on rows {}: left as it is",
                ids.into_iter().collect::<Vec<_>>().join(" ")
            ),
        }
    }
    Ok(out)
}

/// The phases a board row stands for as the plan is numbered now: where its brief's titles sit, else
/// the numbers it was filed with when its lines still read as those phases; none when neither holds.
fn row_at(list: &[plan::Phase], r: &PhaseRow) -> String {
    match r.titles.as_deref() {
        Some(t) if !plan::stands(list, &r.phases, t) => {
            plan::titled_at(list, t).unwrap_or_default()
        }
        _ => r.phases.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str = "## Phases\n\n- [ ] P1 port the reader\n- [ ] P2 port the writer\n- [ ] P3 delete the old one\n- [x] P4 measure it\n";

    fn row(id: &str, phases: &str, titles: Option<&str>) -> PhaseRow {
        PhaseRow {
            id: id.into(),
            state: "open".into(),
            gated: false,
            phases: phases.into(),
            titles: titles.map(str::to_string),
            project: "level".into(),
        }
    }

    fn plan(tag: &str) -> String {
        let f = std::env::temp_dir().join(format!("planstamp-{tag}-{}.md", std::process::id()));
        fs::write(&f, PLAN).unwrap();
        f.display().to_string()
    }

    #[test]
    fn filed_places_a_row_by_its_titles_then_by_its_number() {
        let f = plan("filed");
        let rows = [
            row("ab-1", "1", Some("port the writer")), // filed as P1, its line is P2 now
            row("ab-3", "3", None),
            row("ab-4", "4", Some("measure it")),
        ];
        let got: Vec<_> = filed(&f, &rows, &[])
            .unwrap()
            .into_iter()
            .map(|m| (m.n, m.id))
            .collect();
        let want = [("2", "ab-1"), ("3", "ab-3")];
        assert_eq!(got, want.map(|(n, id)| (n.to_string(), id.to_string())));
        // NEGATIVE CONTROL: two rows for one phase name neither
        let two = [row("ab-3", "3", None), row("ab-5", "3", None)];
        assert_eq!(filed(&f, &two, &[]).unwrap(), []);
        assert!(filed("/no/such/plan.md", &two, &[]).is_err());
        fs::remove_file(&f).unwrap();
    }

    #[test]
    fn write_keeps_the_files_time_and_says_when_nothing_changed() {
        let f = plan("write");
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        let file = fs::File::options().write(true).open(&f).unwrap();
        file.set_modified(old).unwrap();
        let ms = filed(&f, &[row("ab-3", "3", None)], &[]).unwrap();
        assert!(write(&f, &ms).unwrap());
        assert!(fs::read_to_string(&f)
            .unwrap()
            .contains("- [ ] P3 delete the old one <!-- row:ab-3 -->\n"));
        assert_eq!(fs::metadata(&f).unwrap().modified().unwrap(), old);
        assert!(!write(&f, &ms).unwrap());
        fs::remove_file(&f).unwrap();
    }
}
