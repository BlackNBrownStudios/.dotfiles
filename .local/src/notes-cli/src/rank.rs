//! The one order open rows are worked in: what the sheet's sections are cut from, and what
//! every reader of `notes board --json` sorts by instead of deriving its own.
//!
//! Smaller is sooner: a row due soon, then the priority tag, then a fault (a `fix(area):` row, or one tagged with a
//! [`FAULT_WHYS`] reason) before any other row of its priority, then a row the human asked for (`#requested`), then
//! the oldest `#cMMDD`. Ties keep file order (callers sort stably).
//! Counted from the row's own tags, so the order explains itself and no model scores it.
//! One input is not the row's own: a row aimed at the project's targeted version ([`Aim`])
//! takes the target day as its due date when that is sooner. It ranks; it never pins.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use chrono::NaiveDate;

use crate::sheet::V;
use crate::{epics, md, project_tasks, projects, sheet};

/// The project's targeted version (`Target: vX.Y.Z YYYY-MM-DD` in the human sheet's head) and
/// the rows aimed at it: a row tagged with that version, or an untagged row under one (`#of/`,
/// at any depth). Such a row ranks as if due on the target day, through the same due bucket a
/// `#due` tag uses, so it only moves once the day is within [`DUE_SOON_DAYS`]. A row's own tag
/// wins over its parent's: a row aimed at another release does not inherit. Parents are read
/// from the project's own sheet only, so a child whose `#of/` names another project's
/// row does not inherit. A target day already past ranks the aimed rows overdue, as a past
/// `#due` would: the release is late, and P3's `release-late` watch pages for a new date.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Aim {
    pub version: V,
    pub on: NaiveDate,
    /// Ids of the rows aimed at `version`: the parents an untagged child inherits from.
    ids: HashSet<String>,
}

/// The task sheet text under `dir`, empty when it has none.
fn sheet_text(dir: &Path) -> String {
    project_tasks::task_sheet(dir)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default()
}

impl Aim {
    /// The aim of the project whose sheet sits in `dir`, read from disk; `None` when the head
    /// carries no target.
    pub(crate) fn of(dir: &Path) -> Option<Aim> {
        Aim::of_sheet(&sheet_text(dir))
    }

    /// The aim the sheet text `content` sets over its own rows (an editor buffer being swept,
    /// read in hand); `None` with no target.
    pub(crate) fn of_sheet(content: &str) -> Option<Aim> {
        let target = projects::target_of(content)?;
        Some(Aim::from_sheets(target, &[content]))
    }

    /// The aim at `target` over the rows of `sheets`: the ids grow from the rows tagged with
    /// the version through each untagged child, until a pass adds none.
    pub(crate) fn from_sheets(target: projects::Target, sheets: &[&str]) -> Aim {
        let rows: Vec<(Option<V>, Option<String>, String)> = sheets
            .iter()
            .flat_map(|s| s.lines())
            .filter(|l| l.trim_start().starts_with("- ["))
            .filter_map(|l| Some((sheet::target(l), epics::parent_of(l), md::row_id(l)?)))
            .collect();
        let mut aim = Aim {
            version: target.0,
            on: target.1,
            ids: HashSet::new(),
        };
        loop {
            let before = aim.ids.len();
            for (tag, parent, id) in &rows {
                if aim.aims(*tag, parent.as_deref()) {
                    aim.ids.insert(id.clone());
                }
            }
            if aim.ids.len() == before {
                return aim;
            }
        }
    }

    fn aims(&self, tag: Option<V>, parent: Option<&str>) -> bool {
        match tag {
            Some(v) => v == self.version,
            None => parent.is_some_and(|p| self.ids.contains(p)),
        }
    }

    /// The target day when `line` is aimed at the targeted version, else `None`.
    pub(crate) fn due_of(&self, line: &str) -> Option<NaiveDate> {
        self.aims(sheet::target(line), epics::parent_of(line).as_deref())
            .then_some(self.on)
    }
}

/// A row other open rows of its sheet wait on through `#after/<id>`, ranked at the most urgent of
/// them, through any depth of the chain ([`Lifts`]): the priority the feed prints and the queue
/// orders by. `by` is the waiting row that set it, so the lift explains itself.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Lift {
    /// Index into [`md::PRIORITIES`], more urgent than the row's own.
    pub prio: u8,
    pub by: String,
}

/// The [`Lift`] of each open row of one sheet that a more urgent open row waits on. A blocker ranked
/// below the work it holds starts last and holds that work: on 2026-12-17 ar-8625 (normal, size L)
/// sat 168th of 202 queued while every phase of epic ar-8003 behind it waited (ar-10390 P1). It
/// only lifts, never lowers, and never rewrites the row's own tag; a row that leaves the sheet's
/// open rows (done, dropped) holds nothing, so its blocker falls back to its own priority.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Lifts(HashMap<String, Lift>);

impl Lifts {
    /// The lifts over `open`, the sheet's open and started task lines.
    pub(crate) fn of<'a>(open: impl IntoIterator<Item = &'a str>) -> Lifts {
        let rows: Vec<(String, u8, Vec<String>)> = open
            .into_iter()
            .filter_map(|l| {
                let id = md::row_id(l)?;
                let head = l.split("<!--").next().unwrap_or(l);
                let after = head
                    .split_whitespace()
                    .filter_map(|w| w.strip_prefix("#after/"))
                    .map(str::to_ascii_lowercase)
                    .collect();
                let prio = md::priority_index(l).unwrap_or(md::DEFAULT_PRIORITY) as u8;
                Some((id, prio, after))
            })
            .collect();
        let own: HashMap<&str, u8> = rows.iter().map(|(id, p, _)| (id.as_str(), *p)).collect();
        let mut lifts: HashMap<String, Lift> = HashMap::new();
        // Each pass carries a lift one more step down a chain; every change makes a value more
        // urgent, and there are four, so it ends, cycles included.
        loop {
            let mut changed = false;
            for (id, _, after) in &rows {
                let p = lifts.get(id).map_or(own[id.as_str()], |l| l.prio);
                for a in after {
                    let Some(&base) = own.get(a.as_str()) else {
                        continue;
                    };
                    if p < lifts.get(a).map_or(base, |l| l.prio) {
                        lifts.insert(
                            a.clone(),
                            Lift {
                                prio: p,
                                by: id.clone(),
                            },
                        );
                        changed = true;
                    }
                }
            }
            if !changed {
                return Lifts(lifts);
            }
        }
    }

    /// The lift of row `id`, `None` when nothing more urgent waits on it.
    pub(crate) fn get(&self, id: &str) -> Option<&Lift> {
        self.0.get(id)
    }
}

/// The tag the human's own asks carry (`ptask add --want`).
const REQUESTED: &str = "#requested";

/// The row type of a fault: a `fix(area):` row ranks before every other row of its priority
/// (the hc-1341 rule "faults first"; dotfiles `.config/fleet-dispatch/kinds.json` ranks the same
/// kind first).
const FAULT_TYPE: &str = "fix";

/// The `#why/` reasons that make a row a fault whatever its type (hc-1840): a `chore(...)` row
/// tagged one ranks as a `fix(area):` row does, and [`Rank::called_for`] commits it to a window
/// with the asks. Every fault slug of `priority-reasons.tsv` at every level (hc-2036: a
/// `feat(...)` tagged access-hole and `check(...)` rows tagged red-main or firing-alert ranked
/// below plain rows); the rest of its slugs (release-needs, requested, feature, epic-turn, sot,
/// upkeep) name no fault.
const FAULT_WHYS: [&str; 10] = [
    "#why/outage",
    "#why/live-exposure",
    "#why/quick-fault",
    "#why/red-main",
    "#why/blocks-work",
    "#why/access-hole",
    "#why/runtime-fault",
    "#why/firing-alert",
    "#why/fault",
    "#why/minor-fault",
];

/// Days ahead a due date pulls a row up: the same window `fleet-dispatch` RANK_JQ uses.
pub(crate) const DUE_SOON_DAYS: i64 = 3;

/// [`Rank::due`] of a row due later than [`DUE_SOON_DAYS`] or not at all: below it, the row is
/// due soon.
pub(crate) const DUE_LATER: u8 = 3;

/// One row's place in the rank. Field order is the sort order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Rank {
    /// 0 overdue, 1 due today, 2 due within [`DUE_SOON_DAYS`], [`DUE_LATER`] later or no due date.
    pub due: u8,
    /// Index into [`md::PRIORITIES`]: 0 `#urgent`, 1 `#high`, 2 `#normal`, 3 `#low`; untagged is
    /// [`md::DEFAULT_PRIORITY`].
    pub prio: u8,
    /// 0 when the row is a fault ([`FAULT_TYPE`] or a [`FAULT_WHYS`] tag).
    pub fault: u8,
    /// 0 when the human asked for it.
    pub req: u8,
    /// The created day; an undated row sorts as made today, after every dated one.
    pub created: NaiveDate,
}

impl Rank {
    /// The rank as one number, smaller sooner, in the same order as the struct: what
    /// `notes board --json` prints in `rank`, so a reader sorts rows from different sheets
    /// (one project's two lanes, the queue's candidates) by one integer and derives nothing.
    pub(crate) fn key(&self) -> u64 {
        // Days since 1970 fit in six digits until the year 4707.
        let day = (self.created - NaiveDate::default())
            .num_days()
            .clamp(0, 999_999) as u64;
        let head = ((u64::from(self.due) * md::PRIORITIES.len() as u64 + u64::from(self.prio)) * 2
            + u64::from(self.fault))
            * 2
            + u64::from(self.req);
        head * 1_000_000 + day
    }

    /// Whether a window commits the row before the rest of its class: the human asked for it
    /// or it is a fault. `project_sweep::fit` and the sprint lock (`window`) both read this,
    /// so a fault is never left out of a window a same-priority `#requested` row takes.
    pub(crate) fn called_for(&self) -> bool {
        self.req == 0 || self.fault == 0
    }
}

/// The rank of `line` on `today` from its own tags alone: what pinning reads, since only a
/// row's own `#due` pins it.
pub(crate) fn of(line: &str, today: NaiveDate) -> Rank {
    aimed(line, today, None)
}

/// The rank of `line` on `today`, its due date the sooner of its own `#due` and, when `aim`
/// covers it, the target day: the order the sweep lays rows out in and the feed prints.
pub(crate) fn aimed(line: &str, today: NaiveDate, aim: Option<&Aim>) -> Rank {
    let due = match md::find_due(line, today)
        .into_iter()
        .chain(aim.and_then(|a| a.due_of(line)))
        .min()
        .map(|d| (d - today).num_days())
    {
        Some(n) if n < 0 => 0,
        Some(0) => 1,
        Some(n) if n <= DUE_SOON_DAYS => 2,
        _ => DUE_LATER,
    };
    let prio = md::priority_index(line).unwrap_or(md::DEFAULT_PRIORITY) as u8;
    let head = line.split("<!--").next().unwrap_or(line);
    let is_fault = projects::row_type_area(line).is_some_and(|(ty, _)| ty == FAULT_TYPE)
        || head.split_whitespace().any(|t| FAULT_WHYS.contains(&t));
    let fault = u8::from(!is_fault);
    let req = u8::from(!head.split_whitespace().any(|t| t == REQUESTED));
    let created = md::find_created(line, today).unwrap_or(today);
    Rank {
        due,
        prio,
        fault,
        req,
        created,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::md::date as d;

    const TODAY: &str = "2026-11-09";

    #[test]
    fn a_blocker_ranks_at_the_most_urgent_open_row_waiting_on_it() {
        // 2026-12-17: ar-8625 (normal) headed a chain whose later phases were high.
        let rows = [
            "- [/] feat(a): head #size/l #normal <!-- id:ar-1 -->",
            "- [ ] feat(a): next #normal #after/ar-1 <!-- id:ar-2 -->",
            "- [ ] feat(a): third #high #after/ar-2 <!-- id:ar-3 -->",
            "- [ ] feat(b): other #low <!-- id:ar-4 -->",
            "- [ ] feat(b): waits on low #normal #after/AR-4 <!-- id:ar-5 -->",
        ];
        let l = Lifts::of(rows);
        let lift = |id| l.get(id).map(|l| (l.prio, l.by.as_str()));
        assert_eq!(lift("ar-2"), Some((1, "ar-3")));
        assert_eq!(lift("ar-1"), Some((1, "ar-2")), "through the chain");
        assert_eq!(
            lift("ar-4"),
            Some((2, "ar-5")),
            "a tag's case does not hide it"
        );
        // NEGATIVE CONTROLS: nothing waits on ar-3 or ar-5, a lift never lowers, and a row
        // that waits on a row off the open rows (done, dropped) lifts nothing.
        assert_eq!(lift("ar-3"), None);
        assert_eq!(lift("ar-5"), None);
        let l = Lifts::of([
            "- [ ] feat(a): x #urgent <!-- id:ar-1 -->",
            "- [ ] feat(a): y #low #after/ar-1 <!-- id:ar-2 -->",
        ]);
        assert_eq!(l.get("ar-1"), None);
        let l = Lifts::of(["- [ ] feat(a): y #high #after/ar-9 <!-- id:ar-2 -->"]);
        assert_eq!(l, Lifts::default());
        // A cycle ends.
        let l = Lifts::of([
            "- [ ] feat(a): x #high #after/ar-2 <!-- id:ar-1 -->",
            "- [ ] feat(a): y #low #after/ar-1 <!-- id:ar-2 -->",
        ]);
        assert_eq!(l.get("ar-2").map(|l| l.prio), Some(1));
        assert_eq!(l.get("ar-1"), None);
    }

    fn sorted(rows: &[&str]) -> Vec<String> {
        let mut v: Vec<&str> = rows.to_vec();
        v.sort_by_key(|l| of(l, d(TODAY)));
        v.iter()
            .map(|l| md::task_text(l).replace(" #requested", ""))
            .collect()
    }

    #[test]
    fn due_beats_priority_and_priority_beats_requested_and_age() {
        let out = sorted(&[
            "- [ ] old low #low #c0901",
            "- [ ] asked high #high #requested #c1105",
            "- [ ] plain high #high #c1001",
            "- [ ] fire #urgent #c1108",
            "- [ ] overdue low #low #due1101",
            "- [ ] due today #low #due1109",
            "- [ ] due far #low #due1230",
        ]);
        assert_eq!(
            out,
            [
                "overdue low",
                "due today",
                "fire",
                "asked high",
                "plain high",
                "old low",
                "due far"
            ]
        );
    }

    #[test]
    fn an_untagged_row_ranks_as_the_default_priority() {
        assert_eq!(
            of("- [ ] bare", d(TODAY)).prio,
            of("- [ ] tagged #normal", d(TODAY)).prio
        );
    }

    #[test]
    fn an_untagged_row_ranks_after_high_and_before_low() {
        // Negative control: on the three-level table (bare row ranked as #high) the first
        // assertion fails.
        let out = sorted(&[
            "- [ ] low #low #c1001",
            "- [ ] bare #c1001",
            "- [ ] high #high #c1001",
            "- [ ] normal #normal #c1002",
            "- [ ] fire #urgent #c1001",
        ]);
        assert_eq!(out, ["fire", "high", "bare", "normal", "low"]);
    }

    #[test]
    fn the_key_sorts_exactly_as_the_rank_does() {
        let rows = [
            "- [ ] old low #low #c0901",
            "- [ ] asked high #high #requested #c1105",
            "- [ ] plain high #high #c1001",
            "- [ ] fire #urgent #c1108",
            "- [ ] overdue low #low #due1101",
            "- [ ] due today #low #due1109",
            "- [ ] due far #low #due1230",
            "- [ ] bare",
            "- [ ] fix(ci): fault high #high #c1001",
            "- [ ] feat(ci): asked high #high #requested #c0901",
        ];
        let mut by_rank: Vec<&str> = rows.to_vec();
        by_rank.sort_by_key(|l| of(l, d(TODAY)));
        let mut by_key: Vec<&str> = rows.to_vec();
        by_key.sort_by_key(|l| of(l, d(TODAY)).key());
        assert_eq!(by_rank, by_key);
        assert!(of(rows[4], d(TODAY)).key() < of(rows[3], d(TODAY)).key());
    }

    #[test]
    fn a_row_aimed_at_the_target_takes_its_day_and_others_do_not() {
        let human = "# d\nVersion: v1.0.0\nTarget: v1.1.0 2026-11-10\n\n## Tasks\n\
- [ ] epic(app): ship it #v1.1.0 <!-- id:dm-1 -->\n\
- [ ] feature(app): part #of/dm-1 <!-- id:dm-2 -->\n";
        let agent = "## Tasks\n- [ ] story #of/dm-2\n- [ ] later story #of/dm-1 #v1.2.0\n";
        let aim = Aim::from_sheets(((1, 1, 0), d("2026-11-10")), &[human, agent]);
        let today = d(TODAY);
        let due = |l: &str| aimed(l, today, Some(&aim)).due;
        // Tagged, under the epic at depth two: due tomorrow, bucket 2.
        assert_eq!(due("- [ ] tagged #v1.1.0"), 2);
        assert_eq!(due("- [ ] story #of/dm-2"), 2);
        // Its own tag names another release, or it is not under the aim at all: no inherit.
        assert_eq!(due("- [ ] later story #of/dm-1 #v1.2.0"), DUE_LATER);
        assert_eq!(due("- [ ] plain"), DUE_LATER);
        // Its own sooner #due wins; the aim never pushes a row later.
        assert_eq!(due("- [ ] story #of/dm-2 #due1108"), 0);
        // Pinning reads the own rank, which the aim does not touch.
        assert_eq!(of("- [ ] story #of/dm-2", today).due, DUE_LATER);
    }

    #[test]
    fn a_far_target_moves_nothing() {
        let aim = Aim::from_sheets(((1, 1, 0), d("2026-12-15")), &[]);
        let l = "- [ ] tagged #v1.1.0";
        assert_eq!(aim.due_of(l), Some(d("2026-12-15")));
        assert_eq!(aimed(l, d(TODAY), Some(&aim)), of(l, d(TODAY)));
    }

    #[test]
    fn a_fault_ranks_above_its_priority_and_below_a_higher_one() {
        // hc-1703: fix rows sat under a same-priority #requested feat (hc-1474 under hc-1637).
        let out = sorted(&[
            "- [ ] feat(fleet): asked normal #normal #requested #c1101",
            "- [ ] chore(printer): old normal #normal #c0901",
            "- [ ] fix(ci): fault normal #normal #c1105",
            "- [ ] feat(app): high #high #c1108",
            "- [ ] fix(net): fault low #low #c0901",
        ]);
        assert_eq!(
            out,
            [
                "feat(app): high",
                "fix(ci): fault normal",
                "feat(fleet): asked normal",
                "chore(printer): old normal",
                "fix(net): fault low",
            ]
        );
        // Negative control: a row that only says fix, with no well-formed fix(area): type, is no fault.
        assert_eq!(of("- [ ] fix the thing #normal", d(TODAY)).fault, 1);
        assert_eq!(of("- [ ] fix(ci): x #normal", d(TODAY)).fault, 0);
    }

    #[test]
    fn a_fault_tag_makes_a_row_of_any_type_a_fault() {
        // hc-1840: hc-1674 (a chore tagged #why/runtime-fault) sat under hc-1589, a plain row of its priority.
        // hc-2036: hc-1853 (a feat tagged #why/access-hole) ranked below plain #high rows.
        for why in [
            "fault",
            "runtime-fault",
            "blocks-work",
            "access-hole",
            "red-main",
            "firing-alert",
            "outage",
            "live-exposure",
            "quick-fault",
            "minor-fault",
        ] {
            let l = format!("- [ ] chore(deploy): x #high #why/{why} #c1105");
            assert_eq!(of(&l, d(TODAY)).fault, 0, "{why}");
        }
        let out = sorted(&[
            "- [ ] feat(app): plain #high #requested #c1101",
            "- [ ] chore(deploy): tagged #high #why/runtime-fault #c1105",
            "- [ ] feat(forgejo): hole #high #why/access-hole #c1106",
        ]);
        assert_eq!(
            out,
            [
                "chore(deploy): tagged #why/runtime-fault",
                "feat(forgejo): hole #why/access-hole",
                "feat(app): plain"
            ]
        );
        // Negative controls: every other reason, and the tag inside the id marker, are no fault.
        for why in [
            "release-needs",
            "requested",
            "feature",
            "epic-turn",
            "sot",
            "upkeep",
        ] {
            let l = format!("- [ ] chore(a): x #high #why/{why}");
            assert_eq!(of(&l, d(TODAY)).fault, 1, "{why}");
        }
        assert_eq!(
            of("- [ ] chore(a): x #high <!-- #why/fault -->", d(TODAY)).fault,
            1
        );
    }

    #[test]
    fn requested_inside_the_marker_does_not_count() {
        assert_eq!(of("- [ ] x #high <!-- #requested -->", d(TODAY)).req, 1);
    }
}
