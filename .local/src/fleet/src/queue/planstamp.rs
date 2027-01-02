//! Each open phase line of a plan ends in the id of the board row that stands for it (`plans::marked`),
//! so a reader finds the phase however its line is reworded, moved or renumbered. `add --plan` writes
//! the ids as it files the rows, and again when every phase is filed already.

use super::owners;
use super::plan;
use super::planhold::base;
use super::planrun::Run;
use super::planscan;
use super::{hold, planfile};
use crate::plans::{self, Mark};
use crate::queue_item::Item;
use std::io;

impl Run<'_> {
    /// The id of the board row that stands for the phases filed under `slug`: the one this add filed or
    /// kept, else its item's, else the open or started row the scan found.
    pub(super) fn phase_row(&self, slug: &str) -> Option<String> {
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
            // The holder was found by its `phases:` numbers; the lines that carry its row are its phases.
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
/// time, which says when its author last wrote it (own_plan_pointer, agent-core plans archive).
fn write(plan: &str, marks: &[Mark]) -> io::Result<bool> {
    planfile::rewrite(plan, true, |t| plans::marked(t, marks))
}

/// The phases an item holds as the plan is numbered now: the lines that carry its row, else the numbers
/// it names. One of another plan file of the same name holds none.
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
    let row = hold::item_row(&it.file);
    let id = row.rsplit(':').next().unwrap_or_default();
    match plan::at_row(list, id).filter(|_| !id.is_empty()) {
        Some(ns) => ns.split(' ').map(str::to_string).collect(),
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

    fn plan(tag: &str) -> String {
        let f = std::env::temp_dir().join(format!("planstamp-{tag}-{}.md", std::process::id()));
        fs::write(&f, PLAN).unwrap();
        f.display().to_string()
    }

    fn list(f: &str) -> Vec<plan::Phase> {
        plan::of_file(f)
    }

    #[test]
    fn an_item_holds_the_lines_that_carry_its_row_not_its_old_number() {
        let s = fleet_base::test_util::Scratch::new("planstamp-item");
        let f = s.0.join("p.md").display().to_string();
        // filed as phase 1; the plan gained a line above it, so it is phase 2 now
        let bare = "## Phases\n\n- [ ] port the reader\n- [ ] port the writer, reworded <!-- row:ab-2 -->\n";
        fs::write(&f, bare).unwrap();
        let q = s.0.join("item.q");
        let got = |head: &str, task: &str| -> Vec<String> {
            let text =
                crate::queue::fixture::text(&format!("slug: s\n{head}"), &format!("{task}\n"));
            fs::write(&q, &text).unwrap();
            let mut it = Item::parse("running", &text).unwrap();
            it.file = q.display().to_string();
            item_at(&list(&f), &f, &it)
        };
        let head = format!("plan: {f}\nphases: 1\n");
        assert_eq!(got(&format!("{head}row: level:ab-2\n"), "x"), ["2"]);
        assert_eq!(got(&format!("{head}from: board:level:ab-2\n"), "x"), ["2"]);
        // NEGATIVE CONTROL: with no row, or a row no line carries, only its number says which phase it holds
        assert_eq!(got(&head, "x"), ["1"]);
        assert_eq!(got(&format!("{head}row: level:ab-9\n"), "x"), ["1"]);
    }

    #[test]
    fn an_item_of_a_same_named_plan_elsewhere_holds_nothing() {
        let s = fleet_base::test_util::Scratch::new("planstamp-twin");
        let [ours, theirs] = ["a", "b"].map(|d| {
            let f = s.0.join(d).join("next.md");
            fleet_base::test_util::write(&f, PLAN);
            f.display().to_string()
        });
        let q = s.0.join("item.q");
        let got = |head: &str, task: &str| -> Vec<String> {
            let text = crate::queue::fixture::text(
                &format!("slug: s\nrow: level:ab-2\n{head}"),
                &format!("{task}\n"),
            );
            fs::write(&q, &text).unwrap();
            let mut it = Item::parse("running", &text).unwrap();
            it.file = q.display().to_string();
            item_at(&list(&ours), &ours, &it)
        };
        let head = |f: &str| format!("plan: {f}\nphases: 1\n");
        let by_hand = |f: &str| format!("P1 of {f}");
        assert_eq!(got(&head(&theirs), "x"), Vec::<String>::new());
        assert_eq!(got("", &by_hand(&theirs)), Vec::<String>::new());
        // NEGATIVE CONTROL: this plan's own item, and one whose plan moved here since it was filed
        let gone = s.0.join("gone/next.md").display().to_string();
        for f in [&ours, &gone] {
            assert_eq!(got(&head(f), "x"), ["1"]);
            assert_eq!(got("", &by_hand(f)), ["1"]);
        }
    }

    #[test]
    fn write_keeps_the_files_time_and_says_when_nothing_changed() {
        let f = plan("write");
        let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000);
        let file = fs::File::options().write(true).open(&f).unwrap();
        file.set_modified(old).unwrap();
        let ms = [Mark {
            n: "3".into(),
            name: "P3 delete the old one".into(),
            id: "ab-3".into(),
        }];
        assert!(write(&f, &ms).unwrap());
        assert!(fs::read_to_string(&f)
            .unwrap()
            .contains("- [ ] P3 delete the old one <!-- row:ab-3 -->\n"));
        assert_eq!(fs::metadata(&f).unwrap().modified().unwrap(), old);
        assert!(!write(&f, &ms).unwrap());
        fs::remove_file(&f).unwrap();
    }
}
