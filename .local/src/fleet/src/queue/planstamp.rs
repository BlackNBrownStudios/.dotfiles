//! Each open phase line of a plan ends in the id of the board row that stands for it (`plans::marked`),
//! so a reader finds the phase however its line is reworded, moved or renumbered. `add --plan` writes
//! the ids as it files the rows, and again when every phase is filed already, which puts back an id a
//! rewrite of the plan lost. `agent-queue phase-rows` writes them on plans filed before that and files
//! nothing.

use super::addops::die;
use super::owners::{self, Item};
use super::plan;
use super::planhold::{base, word_in};
use super::planrun::Run;
use super::planscan::{self, realpath_m, PhaseRow};
use super::{hold, planfile, setverbs, store, story};
use crate::plans::{self, Mark};
use fleet_base::json::Value;
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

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
        let items = owners::active_items(&self.s.dir);
        let mut out = Vec::new();
        for r in &self.rows {
            let Some(id) = self.phase_row(&r.slug) else {
                continue;
            };
            // The holder was found by the number its item was filed with, which its line may have left.
            let by = self.holder.get(&r.slug);
            let at = by
                .and_then(|by| items.iter().find(|it| &it.slug == by))
                .map(|it| item_at(&self.list, &self.planf, it));
            for n in r.phases.split_whitespace() {
                if at.as_ref().is_some_and(|at| !at.iter().any(|p| p == n)) {
                    continue;
                }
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

/// Puts `marks` on the lines of `plan` as they read now; whether any line changed. The file keeps its
/// time, which says when its author last wrote it (own_plan_pointer, archive-stale-plans.sh).
fn write(plan: &str, marks: &[Mark]) -> io::Result<bool> {
    planfile::rewrite(plan, true, |t| plans::marked(t, marks))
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
    let held: Vec<(String, Vec<String>)> = items
        .iter()
        .filter(|it| !it.replay() && it.names_plan(planf))
        .filter_map(|it| {
            let row = hold::item_row(&it.file);
            let id = row.rsplit(':').next().filter(|id| !id.is_empty())?;
            Some((id.to_string(), item_at(&list, planf, it)))
        })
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
        let of_items = held
            .iter()
            .filter(|(_, at)| at.contains(&n))
            .map(|(id, _)| id.clone());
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
/// the numbers it was filed with when its lines still read as those phases; none when neither holds. A
/// brief whose plan path is gone is read the same way: the plan moved, or another host's home is in it.
pub(super) fn row_at(list: &[plan::Phase], r: &PhaseRow) -> String {
    match r.titles.as_deref().or(r.moved.as_deref()) {
        Some(t) if !plan::stands(list, &r.phases, t) => {
            plan::titled_at(list, t).unwrap_or_default()
        }
        _ => r.phases.clone(),
    }
}

/// The phases an item holds as the plan is numbered now: where its `phase_keys:`, or the titles of its
/// brief, sit. A key or title the plan lost holds none; an item with neither holds the numbers it names,
/// and one of another plan file of the same name holds none.
fn item_at(list: &[plan::Phase], planf: &str, it: &Item) -> Vec<String> {
    let ours = |p: &str| base(p) == base(planf) && !planscan::other_plan(p, planf);
    let named = owners::task_plan_phases(&it.task);
    let (here, there): (Vec<_>, Vec<_>) = named
        .iter()
        .filter(|(p, _)| base(p) == base(planf))
        .partition(|(p, _)| ours(p));
    if !it.plan.is_empty() && !ours(&it.plan)
        || it.plan.is_empty() && here.is_empty() && !there.is_empty()
    {
        return Vec::new();
    }
    let placed = if it.plan.is_empty() {
        here.iter()
            .find_map(|(p, was)| planscan::titled_phases(&it.task, p, Some(list), was))
    } else {
        let keys = store::field(Path::new(&it.file), "phase_keys");
        planscan::keyed_phases(&keys, Some(list), &it.phases)
    };
    match placed {
        Some(ps) => ps
            .into_iter()
            .filter(|(_, kept)| !kept)
            .map(|(n, _)| n)
            .collect(),
        None => list
            .iter()
            .map(|p| p.n.text())
            .filter(|n| it.holds_phase(planf, n))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const PLAN: &str = "## Phases\n\n- [ ] P1 port the reader\n- [ ] P2 port the writer\n- [ ] P3 delete the old one\n- [x] P4 measure it\n";

    fn row(id: &str, phases: &str, titles: Option<&str>) -> PhaseRow {
        PhaseRow {
            id: id.into(),
            state: "open".into(),
            gated: false,
            phases: phases.into(),
            titles: titles.map(str::to_string),
            moved: None,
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
    fn filed_places_an_item_by_its_keys_or_its_briefs_titles_not_its_old_number() {
        let f = plan("item");
        let bare = "## Phases\n\n- [ ] port the reader\n- [ ] port the writer\n";
        fs::write(&f, bare).unwrap();
        let q = std::env::temp_dir().join(format!("planstamp-item-{}.q", std::process::id()));
        let got = |head: &str, task: &str| -> Vec<(String, String)> {
            let text = format!("slug: s\nrow: level:ab-2\n{head}---\n{task}\n");
            fs::write(&q, &text).unwrap();
            let mut it = Item::parse("running", &text).unwrap();
            it.file = q.display().to_string();
            let ms = filed(&f, &[], &[it]).unwrap();
            ms.into_iter().map(|m| (m.n, m.id)).collect()
        };
        let on = |n: &str| vec![(n.to_string(), "ab-2".to_string())];
        // filed as phase 1; the plan gained a line above it, so it is phase 2 now
        let head = format!("plan: {f}\nphases: 1\n");
        let keyed = |k: &str| format!("{head}phase_keys: [\"{k}\"]\n");
        assert_eq!(got(&keyed("port the writer"), "x"), on("2"));
        assert_eq!(got(&keyed("a line the plan lost"), "x"), []);
        let brief = |t: &str| {
            format!("Phase 1 of the plan {f}: {t}. Read the plan whole, then do ONLY this phase.")
        };
        assert_eq!(got("", &brief("port the writer")), on("2"));
        assert_eq!(got("", &brief("a line the plan lost")), []);
        // NEGATIVE CONTROL: with no keys, only its number says which phase it holds
        assert_eq!(got(&head, "x"), on("1"));
        fs::remove_file(&f).unwrap();
        fs::remove_file(&q).unwrap();
    }

    #[test]
    fn an_item_of_a_same_named_plan_elsewhere_stamps_nothing() {
        let s = fleet_base::test_util::Scratch::new("planstamp-twin");
        let [ours, theirs] = ["a", "b"].map(|d| {
            let f = s.0.join(d).join("next.md");
            fleet_base::test_util::write(&f, PLAN);
            f.display().to_string()
        });
        let q = s.0.join("item.q");
        let got = |head: &str, task: &str| -> Vec<(String, String)> {
            let text = format!("slug: s\nrow: level:ab-2\n{head}---\n{task}\n");
            fs::write(&q, &text).unwrap();
            let mut it = Item::parse("running", &text).unwrap();
            it.file = q.display().to_string();
            let ms = filed(&ours, &[], &[it]).unwrap();
            ms.into_iter().map(|m| (m.n, m.id)).collect()
        };
        let head = |f: &str| format!("plan: {f}\nphases: 1\n");
        let keys = "phase_keys: [\"P1 port the reader\"]\n";
        let brief = |f: &str| {
            format!("Phase 1 of the plan {f}: port the reader. Read the plan whole, then do ONLY this phase.")
        };
        let by_hand = |f: &str| format!("P1 of {f}");
        assert_eq!(got(&head(&theirs), "x"), []);
        assert_eq!(got(&(head(&theirs) + keys), "x"), []);
        assert_eq!(got("", &brief(&theirs)), []);
        assert_eq!(got("", &by_hand(&theirs)), []);
        // NEGATIVE CONTROL: this plan's own item, and one whose plan moved here since it was filed
        let gone = s.0.join("gone/next.md").display().to_string();
        let on = [("1".to_string(), "ab-2".to_string())];
        for f in [&ours, &gone] {
            assert_eq!(got(&head(f), "x"), on);
            assert_eq!(got(&(head(f) + keys), "x"), on);
            assert_eq!(got("", &brief(f)), on);
            assert_eq!(got("", &by_hand(f)), on);
        }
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
