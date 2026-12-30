//! The agent board's one count: its open rows split into started, ready, blocked and scheduled, each
//! blocked row with its reason. fleet-dispatch decides the group of a row (its `rowstate_group.rs`)
//! and writes it to `row-state.json` on every pass; [`Record::read`] reads that, notes-cli joins it to
//! the board feed's rows and counts them with [`count`], and every surface draws the result. The
//! words a reason is shown in are [`says`], here once.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

/// A record older than this is not the board as it is, so its groups are not shown.
/// measured: the gap between two dispatch passes over 12 days to 2026-12-29, 699 gaps: median 15
/// minutes, p99 47.8.
const STALE_SECS: i64 = 60 * 60; // mechanism: set by the measured pass gap, no operator choice

/// How many scheduled rows [`Sorted::next`] names.
const NEXT: usize = 5; // mechanism: the lines a dropdown has room for, no operator choice

/// The groups a count tells apart, as the record and a row's `group` name them.
pub const STARTED: &str = "started";
pub const READY: &str = "ready";
pub const BLOCKED: &str = "blocked";
pub const SCHEDULED: &str = "scheduled";
/// A row filed since the last pass, which the record does not hold yet.
pub const UNSORTED: &str = "unsorted";

/// One row's group as dispatch wrote it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RowGroup {
    pub group: String,
    /// The key [`says`] words; empty on a started or ready row.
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

/// Dispatch's last pass over the open agent rows, each with its group.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    /// When dispatch wrote it, in unix seconds.
    pub as_of: i64,
    pub rows: Vec<Entry>,
}

impl Record {
    /// The record at `path`, or why it cannot be shown: missing, unreadable, from a dispatch that
    /// names no group, or past [`STALE_SECS`].
    pub fn read(path: &Path, now: i64) -> Result<Record, String> {
        #[derive(Deserialize)]
        struct File {
            rows: Vec<Entry>,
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
            rows: file.rows,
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
        if self.rows.iter().any(|r| r.group.group.is_empty()) {
            return Err("dispatch's row record names no groups yet".into());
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

/// The one group an open agent row is in: started when its sheet marks it `doing`, which a pass may
/// not have seen yet, else the record's, else [`UNSORTED`]. None with no record to ask.
pub fn place(doing: bool, project: &str, id: &str, record: Option<&ByRow>) -> Option<RowGroup> {
    let plain = |group: &str| RowGroup {
        group: group.into(),
        ..RowGroup::default()
    };
    if doing {
        return Some(plain(STARTED));
    }
    let of = record?.get(&row_key(project, id));
    Some(of.map_or_else(|| plain(UNSORTED), |g| (*g).clone()))
}

/// An open agent row as [`count`] reads it, `group` as [`place`] gave it.
pub struct Counted<'a> {
    pub project: &'a str,
    pub id: &'a str,
    /// The row as its sheet has it; its title is what stands before the first tag.
    pub text: &'a str,
    pub group: Option<&'a RowGroup>,
}

/// The agent board's open rows, counted. `started + not_started` is every one of them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardCount {
    pub started: usize,
    pub not_started: usize,
    /// `not_started` split by group. `None` when dispatch's record cannot say, which a surface
    /// draws as `?`, never 0; `why` then says why.
    pub sorted: Option<Sorted>,
    pub why: Option<String>,
}

/// `ready + blocked + scheduled + unsorted` is the rows not started.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sorted {
    /// When dispatch sorted them, in unix seconds.
    pub as_of: i64,
    pub ready: usize,
    pub blocked: usize,
    pub scheduled: usize,
    /// Filed since that pass.
    pub unsorted: usize,
    /// Why the blocked rows are, most common first; they add up to `blocked`.
    pub reasons: Vec<Reason>,
    /// The scheduled rows that start soonest.
    pub next: Vec<Next>,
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
pub struct Next {
    pub project: String,
    pub id: String,
    pub title: String,
    pub at: String,
}

impl BoardCount {
    /// Every open agent row.
    pub fn open(&self) -> usize {
        self.started + self.not_started
    }

    /// `0 ready, 79 blocked, 18 scheduled`, and `, 2 not sorted yet` while a row is; None when
    /// the rows are not sorted.
    pub fn words(&self) -> Option<String> {
        let s = self.sorted.as_ref()?;
        let mut w = format!(
            "{} ready, {} blocked, {} scheduled",
            s.ready, s.blocked, s.scheduled
        );
        if s.unsorted > 0 {
            w += &format!(", {} not sorted yet", s.unsorted);
        }
        Some(w)
    }

    /// Why the blocked rows are, `40 waiting on your answer, 26 waiting on another row`.
    pub fn reasons(&self) -> Option<String> {
        let s = self.sorted.as_ref().filter(|s| !s.reasons.is_empty())?;
        let each: Vec<String> = (s.reasons.iter())
            .map(|r| format!("{} {}", r.n, r.says))
            .collect();
        Some(each.join(", "))
    }
}

/// Count `rows`, every open agent row, placed by the record written at `as_of` (or why none could be).
pub fn count<'a>(
    rows: impl IntoIterator<Item = Counted<'a>>,
    as_of: Result<i64, String>,
) -> BoardCount {
    let mut started = 0;
    let mut s = Sorted::default();
    let mut why: BTreeMap<&str, usize> = BTreeMap::new();
    let mut next: Vec<(&str, Next)> = Vec::new();
    for r in rows {
        match r.group.map_or(UNSORTED, |g| g.group.as_str()) {
            STARTED => started += 1,
            READY => s.ready += 1,
            SCHEDULED => {
                s.scheduled += 1;
                let on = r.group.map_or("", |g| g.on.as_str());
                next.push((
                    on,
                    Next {
                        project: r.project.into(),
                        id: r.id.into(),
                        title: r.text.split(" #").next().unwrap_or_default().into(),
                        at: when(on),
                    },
                ));
            }
            BLOCKED => {
                s.blocked += 1;
                *why.entry(r.group.map_or("", |g| g.reason.as_str()))
                    .or_default() += 1;
            }
            _ => s.unsorted += 1,
        }
    }
    next.sort_by(|(a, x), (b, y)| a.cmp(b).then_with(|| x.id.cmp(&y.id)));
    s.next = next.into_iter().take(NEXT).map(|(_, n)| n).collect();
    s.reasons = (why.into_iter())
        .map(|(reason, n)| Reason {
            reason: reason.into(),
            says: says(reason).into(),
            n,
        })
        .collect();
    s.reasons.sort_by_key(|r| std::cmp::Reverse(r.n));
    let not_started = s.ready + s.blocked + s.scheduled + s.unsorted;
    let (sorted, why) = match as_of {
        Ok(as_of) => (Some(Sorted { as_of, ..s }), None),
        Err(e) => (None, Some(e)),
    };
    BoardCount {
        started,
        not_started,
        sorted,
        why,
    }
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
    fn every_open_row_is_in_one_group_and_the_groups_add_up() {
        let sorted = |id: &str, g: &str, reason: &str, on: &str| Entry {
            project: "Demo".into(),
            key: id.into(),
            group: group(g, reason, on),
        };
        let record = Record {
            as_of: 100,
            rows: vec![
                sorted("dm-1", READY, "", ""),
                sorted("dm-2", READY, "", ""),
                sorted("dm-3", STARTED, "", ""),
                sorted("dm-4", BLOCKED, "ask", "kX1"),
                sorted("dm-5", BLOCKED, "ask", "kX1"),
                sorted("dm-6", BLOCKED, "left", "kX2"),
                sorted("dm-7", SCHEDULED, "date", "2027-01-02/0900"),
                sorted("dm-8", SCHEDULED, "date", "2026-12-31/0900"),
            ],
        };
        let by = record.by_row();
        // dm-2 started since the pass and dm-9 was filed since it
        let ids = [
            "dm-1", "dm-2", "DM-3", "dm-4", "dm-5", "dm-6", "dm-7", "dm-8", "dm-9",
        ];
        let rows = ids.map(|id| (id, place(id == "dm-2", "demo", id, Some(&by))));
        let c = counted(&rows, Ok(record.as_of));
        assert_eq!((c.started, c.not_started), (2, 7));
        assert_eq!(
            c.words().unwrap(),
            "1 ready, 3 blocked, 2 scheduled, 1 not sorted yet"
        );
        assert_eq!(
            c.reasons().unwrap(),
            "2 waiting on your answer, 1 you answered leave",
            "an ask already answered is no new question"
        );
        let s = c.sorted.unwrap();
        let next: Vec<_> = s
            .next
            .iter()
            .map(|n| (n.id.as_str(), n.at.as_str()))
            .collect();
        assert_eq!(next, [("dm-8", "12-31 09:00"), ("dm-7", "01-02 09:00")]);
    }

    #[test]
    fn a_record_that_cannot_say_leaves_the_groups_out_never_zero() {
        let rows = ["dm-1", "dm-2"].map(|id| (id, place(id == "dm-2", "demo", id, None)));
        let c = counted(&rows, Err("dispatch's row record is 2h old".into()));
        assert_eq!((c.started, c.not_started), (1, 1), "the sheet still says");
        assert_eq!(
            (c.words(), c.reasons(), c.sorted.is_none()),
            (None, None, true)
        );
        assert!(c.why.unwrap().contains("old"));
    }

    #[test]
    fn the_record_is_read_with_its_age_and_refused_when_stale_missing_or_without_groups() {
        let dir = std::env::temp_dir().join(format!("board-count-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("row-state.json");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert!(Record::read(&file, now).is_err(), "missing");
        std::fs::write(
            &file,
            r#"{"counts":{},"rows":[{"project":"Demo","key":"DM-1","state":"waits","group":"blocked","reason":"row","on":"dm-2"}]}"#,
        )
        .unwrap();
        let r = Record::read(&file, now).unwrap();
        assert_eq!(
            r.by_row()[&row_key("demo", "dm-1")].words(),
            "waiting on another row: dm-2"
        );
        let old = Record::read(&file, now + STALE_SECS + 60).unwrap_err();
        assert!(old.contains("old"), "{old}");
        std::fs::write(&file, r#"{"rows":[{"project":"demo","key":"dm-1"}]}"#).unwrap();
        assert!(Record::read(&file, now).unwrap_err().contains("no groups"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
