//! The agent board's one count: every open row, those held in a sheet's `## Waiting` included, split
//! into the six [`GROUPS`]. fleet-dispatch decides the group of a row and its reason (its
//! `rowstate_group.rs`) and writes both to `row-state.json` on every pass; [`Record::read`] reads that,
//! notes-cli joins it to the board feed's rows and counts them with [`count`], and every surface draws
//! the result. The words a reason is shown in are [`says`], here once.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// A record older than this is not the board as it is, so its groups are not shown.
/// measured: the gap between two dispatch passes over 12 days to 2026-12-29, 699 gaps: median 15
/// minutes, p99 47.8.
const STALE_SECS: i64 = 60 * 60; // mechanism: set by the measured pass gap, no operator choice

/// How many dated rows [`Sorted::dates`] names.
const DATES: usize = 5; // mechanism: the lines a dropdown has room for, no operator choice

/// The groups, each what happens next to a row in it. A session is on it, or its PR is open.
pub const WORKING: &str = "working";
/// Nothing is in its way: it starts when a machine has room.
pub const NEXT: &str = "next";
/// It waits on the human's answer, secret or start.
pub const ON_YOU: &str = "on you";
/// It waits on another row, PR, file or hold.
pub const ON_WORK: &str = "on other work";
/// It starts by itself on a day.
pub const ON_DATE: &str = "on a date";
/// Its gate can never clear, so it starts only when a person says so.
pub const STUCK: &str = "stuck";

/// Every group, in the order a surface lists them. An open row is in exactly one.
pub const GROUPS: [&str; 6] = [WORKING, NEXT, ON_YOU, ON_WORK, ON_DATE, STUCK];

/// The reason of a row the queue holds and no session has started.
pub const QUEUED: &str = "queued";
/// The reason of a row filed since the last pass, which the record does not hold yet.
const UNSORTED: &str = "unsorted";

/// One row's group as dispatch wrote it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RowGroup {
    pub group: String,
    /// The key [`says`] words; empty on a row worked now or that can start.
    pub reason: String,
    /// What it waits on: the rows, PRs, asks, holds or date the reason names.
    pub on: String,
}

impl RowGroup {
    /// `waiting on another row: ar-12, ar-14`, or nothing on a row that waits on nothing.
    pub fn words(&self) -> String {
        match (self.reason.as_str(), self.on.as_str()) {
            ("", _) => String::new(),
            ("date", on) => format!("starts {}", when(on)),
            (r, "") => says(r).to_string(),
            (r, on) => format!("{}: {on}", says(r)),
        }
    }
}

/// A reason key in plain words, as every surface shows it, on one row and after a number alike. A
/// key this build does not know is shown as it is, so a newer dispatch never hides a reason.
pub fn says(reason: &str) -> &str {
    match reason {
        "ask" => "waiting on your answer",
        "left" => "you answered leave",
        "secret" => "waiting on a secret from you",
        "hold" => "under a hold",
        "row" => "waiting on another row",
        "pr" => "waiting on a PR",
        "nightly" => "waiting for a nightly run",
        "outbox" => "waiting on an outbox line",
        "area" => "behind another row in the same area",
        "file" => "waiting on a file another item is changing",
        "plan" => "without a plan",
        "child" => "closing with child rows",
        "project" => "in a project that is off",
        "yours" => "for you to start",
        "failed" => "stopped after failed runs",
        "judge" => "skipped by the judge",
        "gate" => "on a gate that never clears",
        QUEUED => "queued to start",
        UNSORTED => "filed since dispatch last looked",
        "unlisted" => "not listed by dispatch",
        other => other,
    }
}

/// `12-31 09:00` of a date gate's `2026-12-31/0900`; anything else as it is.
fn when(at: &str) -> String {
    let parts = (at.split_once('/'))
        .and_then(|(day, hm)| Some((day.get(5..10)?, hm.get(..2)?, hm.get(2..4)?)));
    parts.map_or(at.into(), |(day, h, m)| format!("{day} {h}:{m}"))
}

/// `row-state.json` of the dispatch state folder (`FLEET_DISPATCH_STATE`).
pub fn record_file() -> PathBuf {
    crate::paths::home_state_dir("FLEET_DISPATCH_STATE", "agentctl/dispatch").join("row-state.json")
}

/// One row of the record: the board row it is, and its group.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub project: String,
    pub key: String,
    #[serde(flatten)]
    pub group: RowGroup,
}

/// Dispatch's last pass over the open agent rows, on the board and in Waiting, each with its group.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// When dispatch wrote it, in unix seconds.
    pub as_of: i64,
    pub rows: Vec<Entry>,
}

impl Record {
    /// The record at `path`, or why it cannot be shown: missing, unreadable, from a dispatch of
    /// another build, or past [`STALE_SECS`].
    pub fn read(path: &Path, now: i64) -> Result<Record, String> {
        #[derive(Deserialize)]
        struct File {
            rows: Vec<Entry>,
            waiting: Vec<Entry>,
        }
        let unread = |e: String| format!("dispatch's row record was not read: {e}");
        let meta = std::fs::metadata(path).map_err(|e| unread(e.to_string()))?;
        let written = meta.modified().map_err(|e| unread(e.to_string()))?;
        let text = std::fs::read_to_string(path).map_err(|e| unread(e.to_string()))?;
        let file: File = serde_json::from_str(&text).map_err(|e| unread(e.to_string()))?;
        Record {
            as_of: written
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64),
            rows: [file.rows, file.waiting].concat(),
        }
        .fresh(now)
    }

    /// The record itself while its groups are the board's as of now, else why not.
    pub fn fresh(self, now: i64) -> Result<Record, String> {
        let age = now - self.as_of;
        if age > STALE_SECS {
            return Err(format!(
                "dispatch's row record is {} old",
                crate::fmt::age(age)
            ));
        }
        let known = |r: &Entry| GROUPS.contains(&r.group.group.as_str());
        if !self.rows.iter().all(known) {
            return Err("dispatch's row record is from another build".into());
        }
        Ok(self)
    }

    /// The groups by board row, for [`place`].
    pub fn by_row(&self) -> ByRow<'_> {
        let rows = self.rows.iter();
        rows.map(|r| (row_key(&r.project, &r.key), &r.group))
            .collect()
    }
}

pub type ByRow<'a> = HashMap<(String, String), &'a RowGroup>;

/// A board row in [`ByRow`]; ids and projects match without case.
pub fn row_key(project: &str, id: &str) -> (String, String) {
    (project.to_lowercase(), id.to_lowercase())
}

/// The one group an open agent row is in: the record's, save that a row its sheet marks `doing` is
/// [`WORKING`], which a pass may not have seen yet, unless its item is only [`QUEUED`]. A row the
/// record does not hold is [`NEXT`]. None with no record to ask, save for a `doing` row.
pub fn place(doing: bool, project: &str, id: &str, record: Option<&ByRow>) -> Option<RowGroup> {
    let of = |group: &str, reason: &str| RowGroup {
        group: group.into(),
        reason: reason.into(),
        on: String::new(),
    };
    let said = record.map(|by| by.get(&row_key(project, id)).copied());
    match said {
        Some(Some(g)) if !doing || g.reason == QUEUED => Some(g.clone()),
        _ if doing => Some(of(WORKING, "")),
        Some(_) => Some(of(NEXT, UNSORTED)),
        None => None,
    }
}

/// An open agent row as [`count`] reads it, `group` as [`place`] gave it.
pub struct Counted<'a> {
    pub project: &'a str,
    pub id: &'a str,
    /// The row as its sheet has it; its title is what stands before the first tag.
    pub text: &'a str,
    pub group: Option<&'a RowGroup>,
}

/// The agent board's open rows, counted.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardCount {
    /// Every open agent row.
    pub open: usize,
    /// `open` split by group. `None` when dispatch's record cannot say, which a surface draws as
    /// `?`, never 0; `why` then says why.
    pub sorted: Option<Sorted>,
    pub why: Option<String>,
}

/// The rows of each group; the six add up to [`BoardCount::open`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sorted {
    /// When dispatch sorted them, in unix seconds.
    pub as_of: i64,
    pub working: usize,
    pub next: usize,
    pub on_you: usize,
    pub on_work: usize,
    pub on_date: usize,
    pub stuck: usize,
    /// How many of `on_work` wait, row behind row, on one that is `on_you`.
    pub ends_on_you: usize,
    /// Why the `on_you` and `on_work` rows wait, most common first; they add up to those two.
    pub reasons: Vec<Reason>,
    /// The `on_date` rows that start soonest.
    pub dates: Vec<Dated>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reason {
    pub reason: String,
    pub says: String,
    pub n: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dated {
    pub project: String,
    pub id: String,
    pub title: String,
    pub at: String,
}

impl Sorted {
    /// Each group with its rows, in [`GROUPS`]' order.
    pub fn groups(&self) -> [(&'static str, usize); 6] {
        let n = [
            self.working,
            self.next,
            self.on_you,
            self.on_work,
            self.on_date,
            self.stuck,
        ];
        std::array::from_fn(|i| (GROUPS[i], n[i]))
    }
}

impl BoardCount {
    /// `72 working, 16 next, 23 on you, 29 on other work, 14 on a date, 8 stuck`; None when the rows
    /// are not sorted.
    pub fn words(&self) -> Option<String> {
        let groups = self.sorted.as_ref()?.groups();
        let each = groups.map(|(group, n)| format!("{n} {group}"));
        Some(each.join(", "))
    }

    /// Why rows wait on the human or other work, `40 waiting on your answer, 26 waiting on another row`.
    pub fn reasons(&self) -> Option<String> {
        let s = self.sorted.as_ref().filter(|s| !s.reasons.is_empty())?;
        let each: Vec<String> = (s.reasons.iter())
            .map(|r| format!("{} {}", r.n, r.says))
            .collect();
        Some(each.join(", "))
    }
}

/// Whether the row `g` places waits, through the rows it names, on one that is [`ON_YOU`].
fn ends_on_you<'a>(g: &'a RowGroup, by_id: &HashMap<String, &'a RowGroup>) -> bool {
    let mut seen = HashSet::new();
    let mut left = vec![g];
    while let Some(g) = left.pop() {
        if g.group == ON_YOU {
            return true;
        }
        if matches!(g.reason.as_str(), "row" | "area") {
            let ids = g.on.split(", ").map(str::to_lowercase);
            let new = ids.filter(|id| seen.insert(id.clone()));
            left.extend(new.filter_map(|id| by_id.get(&id).copied()));
        }
    }
    false
}

/// Count `rows`, every open agent row, placed by the record written at `as_of` (or why none could be).
pub fn count<'a>(
    rows: impl IntoIterator<Item = Counted<'a>>,
    as_of: Result<i64, String>,
) -> BoardCount {
    let rows: Vec<Counted> = rows.into_iter().collect();
    let (sorted, why) = match as_of {
        Ok(as_of) => (Some(sort(&rows, as_of)), None),
        Err(why) => (None, Some(why)),
    };
    BoardCount {
        open: rows.len(),
        sorted,
        why,
    }
}

/// `rows` in their groups, with why the waiting ones wait and the next dates.
fn sort<'a>(rows: &[Counted<'a>], as_of: i64) -> Sorted {
    let placed = |r: &Counted<'a>| Some((r.id.to_lowercase(), r.group?));
    let by_id: HashMap<String, &RowGroup> = rows.iter().filter_map(placed).collect();
    let mut s = Sorted {
        as_of,
        ..Sorted::default()
    };
    let mut why: BTreeMap<&str, usize> = BTreeMap::new();
    let mut dates: Vec<(&str, Dated)> = Vec::new();
    for r in rows {
        let unplaced = RowGroup::default();
        let g = r.group.unwrap_or(&unplaced);
        match g.group.as_str() {
            WORKING => s.working += 1,
            ON_YOU => s.on_you += 1,
            ON_WORK => {
                s.on_work += 1;
                s.ends_on_you += usize::from(ends_on_you(g, &by_id));
            }
            ON_DATE => {
                s.on_date += 1;
                let on = r.group.map_or("", |g| g.on.as_str());
                dates.push((
                    on,
                    Dated {
                        project: r.project.into(),
                        id: r.id.into(),
                        title: r.text.split(" #").next().unwrap_or_default().into(),
                        at: when(on),
                    },
                ));
            }
            STUCK => s.stuck += 1,
            _ => s.next += 1,
        }
        if let (ON_YOU | ON_WORK, Some(g)) = (g.group.as_str(), r.group) {
            *why.entry(&g.reason).or_default() += 1;
        }
    }
    dates.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.id.cmp(&y.id)));
    s.dates = dates.into_iter().take(DATES).map(|(_, d)| d).collect();
    s.reasons = (why.into_iter())
        .map(|(reason, n)| Reason {
            reason: reason.into(),
            says: says(reason).into(),
            n,
        })
        .collect();
    s.reasons.sort_by_key(|r| std::cmp::Reverse(r.n));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(group: &str, reason: &str, on: &str) -> RowGroup {
        RowGroup {
            group: group.into(),
            reason: reason.into(),
            on: on.into(),
        }
    }

    fn counted(rows: &[(&str, Option<RowGroup>)], as_of: Result<i64, String>) -> BoardCount {
        let rows = rows.iter().map(|(id, group)| Counted {
            project: "demo",
            id,
            text: "a row #size/s",
            group: group.as_ref(),
        });
        count(rows, as_of)
    }

    #[test]
    fn every_open_row_is_in_one_group_and_the_groups_add_up_to_open() {
        let sorted = |id: &str, g: &str, reason: &str, on: &str| Entry {
            project: "Demo".into(),
            key: id.into(),
            group: group(g, reason, on),
        };
        let record = Record {
            as_of: 100,
            rows: vec![
                sorted("dm-1", NEXT, "", ""),
                sorted("dm-2", NEXT, "", ""),
                sorted("dm-3", NEXT, QUEUED, ""),
                sorted("dm-4", ON_YOU, "ask", "kX1"),
                sorted("dm-5", ON_YOU, "ask", "kX1"),
                sorted("dm-6", ON_YOU, "left", "kX2"),
                sorted("dm-7", ON_DATE, "date", "2027-01-02/0900"),
                sorted("dm-8", ON_DATE, "date", "2026-12-31/0900"),
                // behind dm-11, which is behind the question on DM-4
                sorted("dm-10", ON_WORK, "row", "dm-7, dm-11"),
                sorted("dm-11", ON_WORK, "area", "DM-4"),
                // a cycle, and a PR, end at no question
                sorted("dm-12", ON_WORK, "row", "dm-13"),
                sorted("dm-13", ON_WORK, "row", "dm-12"),
                sorted("dm-14", ON_WORK, "pr", "o/r/4"),
                sorted("dm-15", STUCK, "gate", "ask/kX9"),
            ],
        };
        let by = record.by_row();
        // dm-2 started since the pass, dm-3's item is only queued, and dm-9 was filed since the pass
        let ids: Vec<String> = (1..=15).map(|n| format!("dm-{n}")).collect();
        let rows: Vec<_> = (ids.iter())
            .map(|id| {
                let doing = id == "dm-2" || id == "dm-3";
                (id.as_str(), place(doing, "demo", id, Some(&by)))
            })
            .collect();
        let c = counted(&rows, Ok(record.as_of));
        assert_eq!(
            c.words().unwrap(),
            "1 working, 3 next, 3 on you, 5 on other work, 2 on a date, 1 stuck"
        );
        assert_eq!(
            c.reasons().unwrap(),
            "3 waiting on another row, 2 waiting on your answer, 1 behind another row in the same area, 1 you answered leave, 1 waiting on a PR",
            "an ask already answered is no new question"
        );
        let s = c.sorted.unwrap();
        assert_eq!(c.open, 15);
        assert_eq!(s.groups().iter().map(|(_, n)| n).sum::<usize>(), c.open);
        assert_eq!(s.ends_on_you, 2, "dm-10 and dm-11");
        let dates: Vec<_> = (s.dates.iter())
            .map(|d| (d.id.as_str(), d.at.as_str()))
            .collect();
        assert_eq!(dates, [("dm-8", "12-31 09:00"), ("dm-7", "01-02 09:00")]);
    }

    #[test]
    fn a_record_that_cannot_say_leaves_the_groups_out_never_zero() {
        let rows = ["dm-1", "dm-2"].map(|id| (id, place(id == "dm-2", "demo", id, None)));
        assert_eq!(rows[1].1, Some(group(WORKING, "", "")), "the sheet says");
        let c = counted(&rows, Err("dispatch's row record is 2h old".into()));
        assert_eq!(c.open, 2);
        assert_eq!(
            (c.words(), c.reasons(), c.sorted.is_none()),
            (None, None, true)
        );
        assert!(c.why.unwrap().contains("old"));
    }

    #[test]
    fn the_record_is_read_with_its_age_and_refused_when_stale_missing_or_of_another_build() {
        let dir = std::env::temp_dir().join(format!("board-count-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("row-state.json");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert!(Record::read(&file, now).is_err(), "missing");
        let with = |group: &str| {
            let row = format!(
                r#"{{"project":"Demo","key":"DM-1","state":"waits","group":"{group}","reason":"row","on":"dm-2"}}"#
            );
            let held =
                r#"{"project":"demo","key":"dm-2","group":"stuck","reason":"gate","on":"ask/k"}"#;
            let text = format!(r#"{{"counts":{{}},"rows":[{row}],"waiting":[{held}]}}"#);
            std::fs::write(&file, text).unwrap();
        };
        with(ON_WORK);
        let r = Record::read(&file, now).unwrap();
        let by = r.by_row();
        assert_eq!(
            by[&row_key("demo", "dm-1")].words(),
            "waiting on another row: dm-2"
        );
        assert_eq!(
            by[&row_key("demo", "dm-2")].words(),
            "on a gate that never clears: ask/k",
            "a row held in Waiting has its group too"
        );
        let old = Record::read(&file, now + STALE_SECS + 60).unwrap_err();
        assert!(old.contains("old"), "{old}");
        with("elsewhere");
        let other = Record::read(&file, now).unwrap_err();
        assert!(other.contains("another build"), "{other}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
