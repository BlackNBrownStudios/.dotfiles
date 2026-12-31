//! The board feed's wire types, defined once: notes-cli writes them (`notes board --json`,
//! `notes projects --sprints --json`) and hub-core reads them, so writer and reader never drift
//! field by field. Each side keeps its own behaviour on them (notes-cli counts, hub-core draws);
//! a side with fields of its own wraps a type here with `#[serde(flatten)]`.

use crate::board_count::{BoardCount, RowGroup};
use serde::{Deserialize, Serialize};

/// A release window's rows still open of the rows it holds (its snapshot plus the interrupts that
/// entered it): the tiers line's `Sprint O/C` and waybar's `S`. `committed` is the snapshot plus
/// every interrupt, so `open` goes down as a row closes and both go up only when an interrupt
/// enters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sprint {
    pub open: usize,
    pub committed: usize,
}

impl std::ops::AddAssign for Sprint {
    fn add_assign(&mut self, o: Sprint) {
        self.open += o.open;
        self.committed += o.committed;
    }
}

/// One task row of `notes board --json` (its `rows` and `done`), the fields notes-cli writes and
/// hub-core reads. Each side wraps it with `#[serde(flatten)]` and keeps a field only it uses in
/// its wrapper; fields are in the order the CLI writes them. A view over the sheets: `raw` is the
/// line as it stands, which a write hands back to `notes ptask --exact`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    pub profile: String,
    /// None on a Focus row, which belongs to the profile's day, not a project.
    pub project: Option<String>,
    /// Who does it, `human` or `agent`: its `#owner/` tag, else the human (notes-cli
    /// docs/board.md, "The task row"). None on a Focus row.
    pub owner: Option<String>,
    /// The sheet's open version; None on a Focus row.
    pub version: Option<String>,
    pub state: String,
    /// The row's priority tag as its word; an epic's is its most urgent open row's.
    pub priority: String,
    /// `#tier/N`: how hard the row is, which fleet-dispatch matches against a worker's max.
    pub tier: Option<u8>,
    /// `#requested`: the human asked for it; never dispatched at night.
    pub requested: bool,
    /// `YYYY-MM-DDTHH:MM` (local) while an open row's `#at/` gate is ahead: dispatch will not
    /// start it before then. Read off the tag on each feed, never written.
    pub held_until: Option<String>,
    /// An open row nobody is working and dispatch will not take: the human's `#hold/row-<id>`.
    pub parked: bool,
    /// An open agent row's place in the board's one count ([`Totals::board`]) and why; None on a
    /// row off that board, and while dispatch's record cannot be read.
    pub group: Option<RowGroup>,
    /// The row's stable `<code>-<n>` id, which every `ptask` verb takes as a query.
    pub id: Option<String>,
    /// The `type(area):` prefix split out; None on a row without a well-formed one.
    pub r#type: Option<String>,
    pub area: Option<String>,
    /// `#size/<s|m|l>`, without the prefix.
    pub size: Option<String>,
    /// The row's words as typed, tags and all.
    pub text: String,
    /// Its tags, lower-cased.
    pub tags: Vec<String>,
    pub marker: Option<String>,
    pub since: Option<String>,
    /// `filed:YYYY-MM-DD` in the marker: the day the triager filed it from an inbox.
    pub filed: Option<String>,
    pub sheet: String,
    pub line: usize,
    pub raw: String,
    /// The sheet section it is in (`epics`, `now`, `next`, `board`, `backlog`, `done`); None on a
    /// Focus row, which no section holds. With `rank` the one order a view draws.
    pub section: Option<String>,
    /// notes-cli's rank as one number, smaller sooner, comparable across sheets.
    pub rank: u64,
    /// `#dueMMDD` as `YYYY-MM-DD`.
    pub due: Option<String>,
    /// The id its `#of/<id>` names: its epic or story.
    pub parent: Option<String>,
    /// The `#size/` weight, 1 unsized: what a forecast sums.
    pub weight: u32,
    /// `done:YYYY-MM-DD`: the day a closed row closed; None on an open row.
    pub closed: Option<String>,
    /// The PRs its marker names (`pr:<n>`).
    pub prs: Vec<String>,
    /// `dup:<id>`: the row a dup close folded this one into, which owns its work from then on.
    pub dup: Option<String>,
}

/// One project, listed even with no open rows so a board can offer `add` on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub profile: String,
    pub project: String,
    pub dir: String,
    pub version: Option<String>,
    /// Its maturity stage, the sheet's `Version:` tag (notes-cli `projects::stage_of`); `None`
    /// with no stage tag, or from a notes that predates it. A picker that files work leaves a
    /// `draft` out, whose rows dispatch never starts (stages.md).
    pub stage: Option<String>,
    pub open: usize,
    /// The agent rows nobody has started ([`crate::board_count::unstarted`]): the OPEN tile's
    /// count, the tiers line's Open.
    pub agent_open: usize,
    /// Open feature epics on the human sheet aimed at a release (`#vX.Y.Z`), and the untagged
    /// ones aimed at none (notes-cli `epics::strip_counts`); standing `<system> to standard`
    /// epics are in neither.
    pub epic_open: usize,
    pub epic_backlog: usize,
    /// Lines waiting in the project's `## Inbox` sections, both lanes, for the triager.
    pub inbox: usize,
    /// Its window, agent board and feature epics in the CLI's words ([`tiers`]),
    /// so no surface formats them. `None` from a notes that predates it: then no line.
    pub tiers: Option<String>,
    /// The open version's release window counted (notes-cli `window::sprint_of`), `None` with
    /// no window recorded: then its agent board is the tiers line's Open alone.
    pub sprint: Option<Sprint>,
}

/// The board's one count, the feed's `totals`: every open row, open or doing, on the human and
/// agent sheets of every profile, never a Focus or closed row, an epic, nor a human row held to a
/// later date or in Waiting. `agent` holds the agent rows nobody has started, so `open` is `agent + human` and the
/// agent rows started. An agent row that cannot start yet is counted,
/// one held in its sheet's `## Waiting` too, and `board` says why it cannot.
/// The Overview's Tasks card and the waybar hover's `all lanes` line show `open`; the tiers line's Open,
/// the bar and the hub and agent-web Projects strip show `agent`, the agent board dispatch
/// pulls from (the OPEN tile's count), so no reader counts for itself.
/// `sprint` is the windows of the projects that run sprints summed (the tiers line's Sprint and
/// waybar's `S`), and `epic_open` and `epic_backlog` every project's feature epics.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Totals {
    pub open: usize,
    pub doing: usize,
    /// `doing` split by `run:` in the row's marker (notes-cli `board/running.rs`):
    /// `running + queued == doing`; `queued` is a `doing` row without `run:`, on any lane.
    /// Absent from a notes that predates the split, so 0.
    pub running: usize,
    pub queued: usize,
    pub human: usize,
    pub agent: usize,
    /// `agent` split into the groups of [`crate::board_count::count`]: `board.open == agent`.
    /// The Flow rail's Board node and the bar draw it.
    /// None from a notes that predates it, which a reader draws as unread, never 0.
    pub board: Option<BoardCount>,
    pub epic_open: usize,
    pub epic_backlog: usize,
    pub sprint: Sprint,
    /// `agent` and `human` per profile (org), by the same rules, in feed order: the Projects
    /// dropdown's per-org split. Empty from a notes that predates it.
    pub profiles: Vec<ProfileTotal>,
}

/// `Sprint O/C | Open N | Release epics E | Epic backlog B`, as every surface shows it: the
/// release windows' rows still open of the rows they hold ([`Sprint`], left out when none counts: no window
/// recorded, or in the totals no project that runs sprints), the agent rows nobody has started, and the human
/// sheet's feature epics aimed at a release and not. The one formatter: notes-cli writes its words into the feed.
pub fn tiers(sprint: Sprint, open: usize, (epics, epic_backlog): (usize, usize)) -> String {
    let head = if sprint.committed > 0 {
        format!("Sprint {}/{} | ", sprint.open, sprint.committed)
    } else {
        String::new()
    };
    format!("{head}Open {open} | Release epics {epics} | Epic backlog {epic_backlog}")
}

/// One profile's share of [`Totals`]' `agent` and `human`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileTotal {
    pub profile: String,
    pub agent: usize,
    pub human: usize,
}

/// One focus window as the feed carries it: its counts and cut for a reader that sorts or
/// colours, and `line`, the words notes-cli's one formatter (`window::sprint_line`) wrote and
/// every surface shows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SprintLine {
    pub profile: String,
    pub project: String,
    pub version: String,
    pub done: usize,
    pub committed: usize,
    /// The window's due day, `YYYY-MM-DD`.
    pub due: Option<String>,
    /// The cut moment, `YYYY-MM-DDTHH:MM`: the cut row naming the project, else the sprint lock's cut.
    pub cut: Option<String>,
    /// `none`, `held`, `queued`, `building` or `built` (notes-cli `window::Build`).
    pub build: String,
    /// What the last cut carried into the window, `None` before any cut was scored.
    pub carried: Option<usize>,
    pub line: String,
    /// The day the window opened, `YYYY-MM-DD`.
    pub opened: String,
    /// When a sprint lock was taken, `YYYY-MM-DDTHH:MM`; `None` for a window recorded at a cut.
    pub locked: Option<String>,
    /// A sprint locked behind the open one, at any depth in the chain: it has not started.
    pub queued: bool,
    /// When a queued sprint starts, `YYYY-MM-DDTHH:MM`: the cut of the window before it.
    pub start: Option<String>,
    /// The weight of the tasks still open or in progress.
    pub remaining_weight: u32,
    /// The project's shipped agent weight per hour over the last 7 days; 0.0 with no history.
    pub rate_per_hour: f64,
}

/// One scored window, as `notes projects --sprints <p> --json` lists it: the numbers its
/// `## Score` line holds, and the line itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Past {
    pub version: String,
    /// The day the window opened, `YYYY-MM-DD`.
    pub opened: Option<String>,
    /// The day the cut ran, `YYYY-MM-DD`.
    pub cut: Option<String>,
    pub committed: usize,
    pub delivered: usize,
    pub carried: usize,
    pub dropped: usize,
    pub interrupted: usize,
    /// `on time` or `late by N days` against the window's due day; `None` for a window with none.
    pub timing: Option<String>,
    /// The whole `## Score` line.
    pub line: String,
}

/// The work standing before a targeted version ships: the open version and every later one up
/// to and including the target, both lanes, as weights. What hub-core's net-rate ETA divides
/// (`projects::on_time`): open weight over closes minus filings per 28 days.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TargetWork {
    pub open_weight: u32,
    pub closed_weight_28d: u32,
    pub filed_weight_28d: u32,
}

/// The last cut's window score, the `## Score` line of its `sprints/` file. `line` is the words
/// as written; a reader that draws them wraps them in its own display type at the edge.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LastWindow {
    pub version: String,
    pub line: String,
}

/// `notes board --json --id <ID>...`: the rows with these ids wherever they sit, with the day
/// they were read. `R` is the row type of each side (notes-cli's `FeedRow`, hub-core's `Row`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IdFeed<R> {
    #[serde(default)]
    pub today: String,
    #[serde(default = "Vec::new")]
    pub rows: Vec<R>,
>>>>>>> origin/main
}

/// Rows of a real `notes board --json` (an open agent row, a closed one, a Focus row; names and paths replaced), every key the
/// CLI writes kept, for a test on either side of the feed: `agent-core/board-feed-rows.json`.
#[cfg(any(test, feature = "fixtures"))]
pub fn row_fixture() -> Vec<serde_json::Value> {
    serde_json::from_str(include_str!("../board-feed-rows.json")).expect("the row fixture is JSON")
}

/// The keys [`Row`] reads that `row` (one feed row as JSON) does not carry: a key the reader
/// would silently default. Empty when the writer sends every wire field.
#[cfg(any(test, feature = "fixtures"))]
pub fn missing_row_keys(row: &serde_json::Value) -> Vec<String> {
    let wire = serde_json::to_value(Row::default()).expect("a Row serializes");
    let wire = wire.as_object().expect("a Row is an object");
    let sent = row.as_object();
    wire.keys()
        .filter(|k| !sent.is_some_and(|o| o.contains_key(k.as_str())))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_the_row_reads_is_one_the_feed_writes() {
        for row in row_fixture() {
            assert_eq!(missing_row_keys(&row), Vec::<String>::new(), "{row}");
        }
    }

    #[test]
    fn a_key_the_feed_drops_is_named() {
        let mut row = row_fixture().remove(0);
        row.as_object_mut().unwrap().remove("rank");
        assert_eq!(missing_row_keys(&row), vec!["rank".to_string()]);
    }

    #[test]
    fn each_feed_row_reads_with_its_values_kept() {
        for sent in row_fixture() {
            let row: Row = serde_json::from_value(sent.clone()).expect("the row reads");
            let back = serde_json::to_value(&row).unwrap();
            for (k, v) in back.as_object().unwrap() {
                assert_eq!(Some(v), sent.get(k), "{k} in {sent}");
            }
        }
    }
}
