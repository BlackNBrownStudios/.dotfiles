//! The agent board's one count: every open row, those held in a sheet's `## Waiting` included, split
//! into the [`GROUPS`]. fleet-dispatch decides the group of a row and its reason (its
//! `rowstate_group.rs`) and writes both to `row-state.json` on every pass, on the fleet lease holder
//! alone; notes-cli reads the holder's copy ([`Record::read`] there, [`Record::parse`] elsewhere), joins it to the board feed's rows and counts them with [`count`], and every surface draws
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

/// The counts of rows not started, the words the human chose for the bar and the Board (2026-12-30): each
/// says who or what moves the row, so none is only "blocked".
/// Nothing is in its way: it starts when a machine has room.
pub const NEXT: &str = "next";
/// Behind something its reason names, and it starts when that clears: another row, a PR, a file, a hold, or
/// what the human gives ([`on_you`]), whose own count is Home's Needs you and no group here.
pub const PLANNED: &str = "planned";
/// It starts by itself on a day.
pub const SCHEDULED: &str = "scheduled";
/// Nothing will move it until an agent repairs it, so a healthy board has none.
pub const STUCK: &str = "stuck";
/// A session is on it, or its PR is open. It is not open work, so no open total holds it.
pub const STARTED: &str = "started";
/// A row dispatch has not sorted yet.
pub const UNSORTED: &str = "unsorted";

/// Its project is switched off or still a draft, so no agent may start it. It is not open work, so no open
/// total holds it, and it is back by itself on the pass after its project is on (the human, 2026-12-30).
pub const OFF_BOARD: &str = "off";

/// Every group, in the order a surface lists them: the open ones, the rows worked on now, the rows off the board.
pub const GROUPS: [&str; 7] = [
    NEXT, PLANNED, SCHEDULED, STUCK, UNSORTED, STARTED, OFF_BOARD,
];

/// The group a row waiting for `reason` is in, the one map from reason to group. A reason it does not
/// name is [`STUCK`], so a new one shows up as a fault and never hides in a healthy group.
pub fn group_of(reason: &str) -> &'static str {
    match reason {
        _ if on_you(reason) => PLANNED,
        "" | QUEUED => NEXT,
        UNSORTED => UNSORTED,
        "row" | "pr" | "file" | "area" | "child" | "plan" | "hold" | "nightly" | "ci"
        | "outbox" | MACHINE => PLANNED,
        "date" => SCHEDULED,
        "off" => OFF_BOARD,
        _ => STUCK,
    }
}

/// The reason of a row behind an ask only a person answers.
pub const ASK: &str = "ask";

/// Whether only the human clears `reason`: an answer, a secret, a start, a project that is not set up for
/// agents.
pub fn on_you(reason: &str) -> bool {
    matches!(
        reason,
        ASK | "secret" | "held" | "signoff" | "yours" | "project"
    )
}

/// Whether an agent row still waits to be started, what every open total counts: not [`STARTED`] nor [`OFF_BOARD`],
/// and before dispatch has placed it, not `doing` on its sheet.
pub fn unstarted(state: &str, group: Option<&RowGroup>) -> bool {
    group.map_or(state != "doing", |g| g.group != STARTED && !g.is_off())
}

/// The reason of a [`STUCK`] row whose gate can never clear.
pub const DEAD_GATE: &str = "gate";
/// The reason of a row the queue holds and no session has started.
pub const QUEUED: &str = "queued";
/// The reason of a row behind an ask its check answers (`asks::Ask::machine_wait`).
pub const MACHINE: &str = "machine";
/// The reason of one whose check is late (`asks::Ask::check_late`).
pub const MACHINE_STUCK: &str = "machine-stuck";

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
    /// Whether the row is [`OFF_BOARD`] the board.
    pub fn is_off(&self) -> bool {
        self.group == OFF_BOARD
    }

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
        ASK => "waiting on your answer",
        MACHINE => "waiting for its check to pass",
        MACHINE_STUCK => "its check has waited past completed waits' p99",
        "secret" => "waiting on a secret from you",
        "hold" => "under a hold",
        "held" => "held until you release it",
        "signoff" => "waiting on your sign-off",
        "row" => "waiting on another row",
        "pr" => "waiting on a PR",
        "nightly" => "waiting for a nightly run",
        "ci" => "waiting for a green build",
        "outbox" => "waiting on an outbox line",
        "area" => "behind another row in the same area",
        "file" => "waiting on a file another item is changing",
        "plan" => "without a plan",
        "unplanned" => "without a plan, and nothing will write one",
        "child" => "closing with child rows",
        "project" => "in a project not set up for agents",
        "off" => "in a project that is off or a draft",
        "yours" => "for you to start",
        "failed" => "stopped after failed runs",
        "judge" => "skipped by the judge",
        DEAD_GATE => "on a gate that never clears",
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

fn unread(e: String) -> String {
    format!("dispatch's row record was not read: {e}")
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
        let meta = std::fs::metadata(path).map_err(|e| unread(e.to_string()))?;
        let written = meta.modified().map_err(|e| unread(e.to_string()))?;
        let text = std::fs::read_to_string(path).map_err(|e| unread(e.to_string()))?;
        let written =
            (written.duration_since(std::time::UNIX_EPOCH)).map_or(0, |d| d.as_secs() as i64);
        Record::parse(&text, written, now)
    }

    /// The record in `text`, a `row-state.json` written at `written` (unix seconds), wherever it was
    /// read: this machine's file, or the fleet lease holder's.
    pub fn parse(text: &str, written: i64, now: i64) -> Result<Record, String> {
        #[derive(Deserialize)]
        struct File {
            rows: Vec<Entry>,
            waiting: Vec<Entry>,
        }
        let file: File = serde_json::from_str(text).map_err(|e| unread(e.to_string()))?;
        Record {
            as_of: written,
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
/// [`STARTED`], which a pass may not have seen yet, unless its item is only [`QUEUED`] or behind a
/// machine's check. A row the record does not hold is [`UNSORTED`]. None with no record to ask, save for a `doing` row.
pub fn place(doing: bool, project: &str, id: &str, record: Option<&ByRow>) -> Option<RowGroup> {
    let of = |group: &str, reason: &str| RowGroup {
        group: group.into(),
        reason: reason.into(),
        on: String::new(),
    };
    let said = record.map(|by| by.get(&row_key(project, id)).copied());
    match said {
        Some(Some(g))
            if !doing || matches!(g.reason.as_str(), QUEUED | MACHINE | MACHINE_STUCK) =>
        {
            Some(g.clone())
        }
        _ if doing => Some(of(STARTED, "")),
        Some(_) => Some(of(UNSORTED, UNSORTED)),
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
    /// The agent rows nobody has started ([`unstarted`]).
    pub open: usize,
    /// `open` split into its groups, and the rows started beside it. `None` when dispatch's record cannot say, which a surface draws as
    /// `?`, never 0; `why` then says why.
    #[serde(deserialize_with = "known_groups")]
    pub sorted: Option<Sorted>,
    pub why: Option<String>,
}

/// A split written by another build, without these groups, is unread: its counts would all read 0.
fn known_groups<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Sorted>, D::Error> {
    let v = Option::<serde_json::Value>::deserialize(d)?;
    Ok(v.and_then(|v| serde_json::from_value(v).ok()))
}

/// The rows of each group; all but `started` and `off` add up to [`BoardCount::open`]. The counts are
/// required and no other is taken, so a reader never takes another build's groups for zeros, nor drops the
/// rows of a group this build does not have.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sorted {
    /// When dispatch sorted them, in unix seconds.
    #[serde(default)]
    pub as_of: i64,
    pub next: usize,
    pub planned: usize,
    pub scheduled: usize,
    pub stuck: usize,
    pub started: usize,
    #[serde(default)]
    pub unsorted: usize,
    pub off: usize,
    /// The waiting rows that end, row behind row, at one only the human moves ([`on_you`]) or one that is `off`.
    #[serde(default)]
    pub ends_on_you: usize,
    /// Why the `planned` and `stuck` rows wait, most common first; each group's add up to it.
    #[serde(default)]
    pub reasons: Vec<Reason>,
    /// The `scheduled` rows that start soonest.
    #[serde(default)]
    pub dates: Vec<Dated>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reason {
    /// The group it puts a row in ([`group_of`]).
    pub group: String,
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
    pub fn groups(&self) -> [(&'static str, usize); GROUPS.len()] {
        let n = [
            self.next,
            self.planned,
            self.scheduled,
            self.stuck,
            self.unsorted,
            self.started,
            self.off,
        ];
        std::array::from_fn(|i| (GROUPS[i], n[i]))
    }
}

impl BoardCount {
    /// `16 next, 60 planned, 14 scheduled, 72 started`, [`STUCK`] named only when a row is
    /// and [`OFF_BOARD`] never, since its rows are not on the board; None when the rows are not sorted.
    pub fn words(&self) -> Option<String> {
        let groups = self.sorted.as_ref()?.groups();
        let each: Vec<String> = (groups.iter())
            .filter(|(group, n)| {
                *group != OFF_BOARD && (!matches!(*group, STUCK | UNSORTED) || *n > 0)
            })
            .map(|(group, n)| format!("{n} {group}"))
            .collect();
        Some(each.join(", "))
    }

    /// Why the waiting rows wait, `40 waiting on your answer, 26 waiting on another row`.
    pub fn reasons(&self) -> Option<String> {
        let s = self.sorted.as_ref().filter(|s| !s.reasons.is_empty())?;
        let each: Vec<String> = (s.reasons.iter())
            .map(|r| format!("{} {}", r.n, r.says))
            .collect();
        Some(each.join(", "))
    }
}

/// Whether the row `g` places waits, through the rows it names, on the human: an answer, or a project only
/// they turn on.
fn ends_on_you<'a>(g: &'a RowGroup, by_id: &HashMap<String, &'a RowGroup>) -> bool {
    let mut seen = HashSet::new();
    let mut left = vec![g];
    while let Some(g) = left.pop() {
        if on_you(&g.reason) || g.is_off() {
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
        open: rows.iter().filter(|r| unstarted("", r.group)).count(),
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
            STARTED => s.started += 1,
            OFF_BOARD => s.off += 1,
            PLANNED => s.planned += 1,
            STUCK => s.stuck += 1,
            SCHEDULED => {
                s.scheduled += 1;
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
            NEXT => s.next += 1,
            _ => s.unsorted += 1,
        }
        if let (PLANNED | STUCK, Some(g)) = (g.group.as_str(), r.group) {
            *why.entry(&g.reason).or_default() += 1;
            s.ends_on_you += usize::from(ends_on_you(g, &by_id));
        }
    }
    dates.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.id.cmp(&y.id)));
    s.dates = dates.into_iter().take(DATES).map(|(_, d)| d).collect();
    s.reasons = (why.into_iter())
        .map(|(reason, n)| Reason {
            group: group_of(reason).into(),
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

    /// Dispatch's record of a board with a row in every group.
    fn a_record() -> Record {
        let sorted = |id: &str, g: &str, reason: &str, on: &str| Entry {
            project: "Demo".into(),
            key: id.into(),
            group: group(g, reason, on),
        };
        Record {
            as_of: 100,
            rows: vec![
                sorted("dm-1", NEXT, "", ""),
                sorted("dm-2", NEXT, "", ""),
                sorted("dm-3", NEXT, QUEUED, ""),
                sorted("dm-4", PLANNED, "ask", "kX1"),
                sorted("dm-5", PLANNED, "ask", "kX1"),
                sorted("dm-6", PLANNED, "secret", "kX2"),
                sorted("dm-7", SCHEDULED, "date", "2027-01-02/0900"),
                sorted("dm-8", SCHEDULED, "date", "2026-12-31/0900"),
                // behind dm-11, which is behind the question on DM-4
                sorted("dm-10", PLANNED, "row", "dm-7, dm-11"),
                sorted("dm-11", PLANNED, "area", "DM-4"),
                // a cycle, and a PR, end at no question
                sorted("dm-12", PLANNED, "row", "dm-13"),
                sorted("dm-13", PLANNED, "row", "dm-12"),
                sorted("dm-14", PLANNED, "pr", "o/r/4"),
                sorted("dm-15", STUCK, "gate", "ask/kX9"),
                // its project is off, and a live row waits on it
                sorted("dm-16", OFF_BOARD, "off", ""),
                sorted("dm-17", PLANNED, "row", "dm-16"),
            ],
        }
    }

    /// Rows `dm-1` to `dm-17` by [`a_record`], counted.
    fn a_count() -> BoardCount {
        let record = a_record();
        let by = record.by_row();
        // dm-2 started since the pass, dm-3's item is only queued, and dm-9 was filed since the pass
        let ids: Vec<String> = (1..=17).map(|n| format!("dm-{n}")).collect();
        let rows: Vec<_> = (ids.iter())
            .map(|id| {
                let doing = id == "dm-2" || id == "dm-3";
                (id.as_str(), place(doing, "demo", id, Some(&by)))
            })
            .collect();
        counted(&rows, Ok(record.as_of))
    }

    #[test]
    fn a_doing_row_whose_item_is_behind_a_check_is_not_started() {
        for (reason, group) in [(MACHINE, PLANNED), (MACHINE_STUCK, STUCK), ("row", STARTED)] {
            let said = RowGroup {
                group: group_of(reason).into(),
                reason: reason.into(),
                on: "x".into(),
            };
            let by = HashMap::from([(row_key("demo", "dm-1"), &said)]);
            assert_eq!(place(true, "demo", "dm-1", Some(&by)).unwrap().group, group);
        }
    }

    #[test]
    fn every_row_is_in_one_group_and_the_open_ones_add_up_to_open() {
        let c = a_count();
        assert_eq!(
            c.words().unwrap(),
            "2 next, 9 planned, 2 scheduled, 1 stuck, 1 unsorted, 1 started"
        );
        assert_eq!(c.open, 15, "dm-2 is started and dm-16 off the board");
        let groups = c.sorted.unwrap().groups();
        let open: usize = (groups
            .iter()
            .filter(|g| ![STARTED, OFF_BOARD].contains(&g.0)))
        .map(|g| g.1)
        .sum();
        assert_eq!(open, c.open);
        assert_eq!(groups.iter().map(|g| g.1).sum::<usize>(), 17);
    }

    #[test]
    fn a_row_missing_from_dispatch_is_unsorted_and_cannot_inflate_next() {
        let record = a_record();
        let by = record.by_row();
        let rows = [
            ("dm-1", place(false, "demo", "dm-1", Some(&by))),
            ("dm-new", place(false, "demo", "dm-new", Some(&by))),
        ];
        assert_eq!(rows[1].1, Some(group(UNSORTED, UNSORTED, "")));
        let c = counted(&rows, Ok(record.as_of));
        let s = c.sorted.as_ref().unwrap();
        assert_eq!((c.open, s.next, s.unsorted), (2, 1, 1));
        assert!(c.words().unwrap().contains("1 unsorted"));
    }

    #[test]
    fn the_waiting_groups_say_why_and_their_reasons_add_up_to_each() {
        let c = a_count();
        assert_eq!(
            c.reasons().unwrap(),
            "4 waiting on another row, 2 waiting on your answer, 1 behind another row in the same area, 1 on a gate that never clears, 1 waiting on a PR, 1 waiting on a secret from you",
            "an ask already answered is no new question"
        );
        let s = c.sorted.unwrap();
        for (group, n) in [(PLANNED, s.planned), (STUCK, s.stuck)] {
            let of = s.reasons.iter().filter(|r| r.group == group).map(|r| r.n);
            assert_eq!(of.sum::<usize>(), n, "{group}");
        }
        assert_eq!(
            s.ends_on_you, 6,
            "dm-4 to dm-6, dm-10 and dm-11 behind them, and dm-17 behind a project that is off"
        );
        let dates: Vec<_> = (s.dates.iter())
            .map(|d| (d.id.as_str(), d.at.as_str()))
            .collect();
        assert_eq!(dates, [("dm-8", "12-31 09:00"), ("dm-7", "01-02 09:00")]);
    }

    #[test]
    fn every_reason_with_words_has_a_group_and_an_unknown_one_is_stuck() {
        let of = [
            (NEXT, &[QUEUED][..]),
            (UNSORTED, &[UNSORTED]),
            (
                PLANNED,
                &[
                    "row", "pr", "file", "area", "child", "plan", "hold", "nightly", "ci", "outbox",
                ],
            ),
            (
                PLANNED,
                &[ASK, "secret", "held", "signoff", "yours", "project"],
            ),
            (SCHEDULED, &["date"]),
            (OFF_BOARD, &["off"]),
            (
                STUCK,
                &[
                    DEAD_GATE,
                    "failed",
                    "judge",
                    "unplanned",
                    "unlisted",
                    "a new one",
                ],
            ),
        ];
        for (group, reasons) in of {
            for r in reasons {
                assert_eq!(group_of(r), group, "{r}");
            }
        }
    }

    #[test]
    fn a_record_that_cannot_say_leaves_the_groups_out_never_zero() {
        let rows = ["dm-1", "dm-2"].map(|id| (id, place(id == "dm-2", "demo", id, None)));
        assert_eq!(rows[1].1, Some(group(STARTED, "", "")), "the sheet says");
        let c = counted(&rows, Err("dispatch's row record is 2h old".into()));
        assert_eq!(c.open, 1, "a row its sheet marks doing is started");
        assert_eq!(
            (c.words(), c.reasons(), c.sorted.is_none()),
            (None, None, true)
        );
        assert!(c.why.unwrap().contains("old"));
    }

    #[test]
    fn a_split_from_another_build_is_unread_never_zeros() {
        let read = |sorted: &str| -> BoardCount {
            serde_json::from_str(&format!(r#"{{"open": 182, "sorted": {sorted}}}"#)).unwrap()
        };
        for old in [
            r#"{"as_of": 1, "working": 83, "next": 2, "on_you": 53}"#,
            r#"{"as_of": 1, "ready": 2, "blocked": 79, "scheduled": 18, "started": 83}"#,
            r#"{"next": 2, "planned": 50, "scheduled": 18, "human": 29, "stuck": 0, "started": 83}"#,
            // its 29 rows would be in no group here
            r#"{"next": 2, "planned": 50, "scheduled": 18, "human": 29, "stuck": 0, "started": 83, "off": 9}"#,
        ] {
            let old = read(old);
            assert_eq!((old.open, old.sorted), (182, None));
        }
        assert_eq!(read("null").sorted, None);
        let ours = read(
            r#"{"next": 2, "planned": 50, "scheduled": 18, "stuck": 0, "started": 83, "off": 9}"#,
        );
        assert_eq!(ours.sorted.unwrap().planned, 50);
        let without: BoardCount = serde_json::from_str(r#"{"open": 1}"#).unwrap();
        assert_eq!(without.sorted, None);
    }

    #[test]
    fn the_record_is_read_with_its_age_and_refused_when_stale_missing_or_of_another_build() {
        let dir = std::env::temp_dir().join(format!("board-count-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("row-state.json");
        let now = crate::now();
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
        with(PLANNED);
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
