//! The task board: every project's rows, open and closed, as `notes board --json` prints them,
//! for agent-web's Board tab and the hub TUI's. `notes` is the sheets' only writer, so this
//! module never opens a sheet: it reads the feed through a `Runner` and writes with
//! `notes ptask ... --exact`, which matches the row's raw line byte for byte and writes nothing
//! when the row changed since the read (design: notes-cli docs/feed.md).

use serde::{Deserialize, Serialize};

use crate::display::Shown;

// A board row's priorities are `priority::words()`, whose default is `priority::row_default()`:
// notes-cli `md::PRIORITIES` is its twin, and a test there pins the two to the one table.

/// The owners a board row can have, which a write names. The feed's focus rows (no owner) are
/// counted into `Feed::focus` and left out of `rows`: a profile's Focus is the Daily tab's
/// (`crate::focus`), and a board shows only how many are open, linking there.
pub const OWNERS: [&str; 2] = ["human", "agent"];

/// The chip that lists each project's open rows as a tree, epic, story, subtask.
pub const TREE: &str = "tree";

/// The chip that lists every agent row nobody has started, what `Totals::board` counts and the bar shows.
pub const OPEN_ROWS: &str = "open";

/// The feed's wire types, defined once in agent-core: notes-cli writes them, this module reads them.
use agent_core::board_count::unstarted;

pub use agent_core::board_count::RowGroup;
pub use agent_core::board_feed::{ProfileTotal, Project, Sprint, Totals};

/// The rows under an epic: open ones and closed ones, counted over the whole feed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Children {
    pub open: usize,
    pub done: usize,
}

impl Children {
    /// The ROWS cell: `12 open / 4 done`.
    pub fn words(&self) -> String {
        format!("{} open / {} done", self.open, self.done)
    }
}

/// One open row. `raw` is the line as it stands, what a write passes back.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Row {
    pub profile: String,
    /// None on a focus row.
    pub project: Option<String>,
    /// Who does it: `human` or `agent` (its `#owner/` tag, else the human's), which a write
    /// names; None on a focus row.
    pub owner: Option<String>,
    pub version: Option<String>,
    /// The row's `type(area):` type (`feat`, `run`, ...), when its title has a well-formed one.
    pub r#type: Option<String>,
    /// That prefix's area (`ci`, `gameplay`, ...).
    pub area: Option<String>,
    pub state: String,
    /// `YYYY-MM-DDTHH:MM` while an open row's `#at/` gate is ahead: dispatch will not start it
    /// before then (notes-cli `at_gate::held_until`, read off the tag on each feed).
    pub held_until: Option<String>,
    /// An open row nothing is working and dispatch will not take: parked by the human's
    /// `#hold/row-<id>` (notes-cli `dispatch_hold`).
    pub parked: bool,
    /// An open agent row's place in the board's one count (`Totals::board`): its group, one of
    /// [`GROUPS`](agent_core::board_count::GROUPS), and why. None on any other row, and while
    /// dispatch's record is unread.
    pub group: Option<RowGroup>,
    pub priority: String,
    pub tier: Option<u8>,
    pub worker: Option<String>,
    /// The row's `#size/<s|m|l>`, without the prefix.
    pub size: Option<String>,
    pub requested: bool,
    /// The row's `<code>-<n>` id, when its project has a code.
    pub id: Option<String>,
    /// The row's words as typed, tags and all: its title and summary are read from them. Sent as
    /// `text`.
    #[serde(rename = "text")]
    pub row_text: String,
    pub tags: Vec<String>,
    pub marker: Option<String>,
    pub since: Option<String>,
    /// `YYYY-MM-DD` the triager filed it from an inbox (its `filed:` marker token).
    pub filed: Option<String>,
    pub sheet: String,
    pub line: usize,
    #[serde(rename = "raw")]
    pub raw_line: String,
    /// The sheet section it is in (`epics`, `now`, `next`, `backlog`, `waiting`, `done`);
    /// None on a row no sheet section holds. With `rank` it is the one order a view draws (notes-cli rank.rs).
    /// Sent as `section`.
    #[serde(rename = "section")]
    pub section_id: Option<String>,
    /// Smaller is sooner; comparable across sheets.
    pub rank: u64,
    /// `#dueMMDD` as `YYYY-MM-DD`.
    pub due: Option<String>,
    /// The id its `#of/<id>` names.
    pub parent: Option<String>,
    /// What a board leads the row with, a few words (`row_title`); set by [`feed`].
    #[serde(deserialize_with = "crate::display::read::name")]
    pub title: Shown,
    /// What the title leaves out of the text (`row_title`); set by [`feed`].
    #[serde(deserialize_with = "crate::display::read::sub")]
    pub summary: Shown,
    /// The title of the epic `parent` names, when that row is on the board; set by [`feed`].
    pub epic: Option<String>,
    /// What hangs under an epic row, from the rows' `parent` links; set by [`Feed::titles`].
    /// None on a row that is not an epic.
    pub children: Option<Children>,
    /// On a split row (dispatch's reason `child`), the open rows under it by `of/<id>`, which
    /// [`Row::when`] words; set by [`Feed::split_waits`].
    pub under: Vec<Under>,
    /// How many rows it hangs under by `parent` links (0 at a root), and its place in the
    /// project's tree (`tree_order`); set by [`Feed::titles`].
    pub depth: usize,
    pub tree: String,
    /// The `#size/` weight, 1 unsized.
    pub weight: u32,
    /// The day a closed row closed.
    pub closed: Option<String>,
    /// The PRs its marker names.
    pub prs: Vec<String>,
    /// The id of the row a dup close folded it into, which owns the work now (`notes board
    /// --json --id` and the feed send it on a closed row).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dup: Option<String>,
    /// Its detail lines as written (`was: <words>`), which only a row's page reads.
    #[serde(
        default,
        skip_serializing,
        deserialize_with = "crate::display::read::notes_kept"
    )]
    pub details: Vec<Shown>,
    /// `YYYY-MM-DD` the row should close at the project's net weight rate, after every row
    /// ranked ahead of it (`sheet_view::forecast`, over fleet-bench's `throughput::row_days`). Never in the sheet.
    pub forecast: Option<String>,
    /// The state of the queue item whose `row:` names it (`queued`, `running`, `waiting`,
    /// `review`), set by `queue_states`.
    pub queue: Option<String>,
    /// When its open queue item should land, worded at the read (`queue::Item::lands_word`):
    /// `lands ~14:20`, `late`, `no estimate`. `when` draws it over `forecast` (`lands_or`).
    pub lands: Option<String>,
    /// Where the task sits in the flow: a pipeline state id (`inbox`, `backlog`, `queued`,
    /// `running`, `waiting`, `review`, `done`). Set by [`all`], empty on a row read straight from
    /// the feed.
    pub stage: String,
    /// Who put it there: a queue item's `from:` word (`human`, `board`, `shepherd`), or an inbox
    /// line's source (`red`, `follow-up`, `capture`, `human`); set by [`all`].
    pub source: Option<String>,
    /// The account the item ran on; set by [`all`].
    pub account: Option<String>,
    /// The slug of the queue item that works the task; set by [`all`]. Sent as `item`.
    #[serde(rename = "item")]
    pub queue_item: Option<String>,
    /// That item's session, PR and start stamp; set by [`all`].
    pub session: Option<String>,
    pub pr: Option<String>,
    pub started: Option<String>,
    /// A finished item's facts, the Log > Work table's: when it finished (local
    /// `YYYY-MM-DDTHH:MM`), its plan and phase (`Item::plan_label`), its cost in dollars, its first
    /// PR's page and label, and whether it finished ok with no PR and no report; set by [`all`].
    #[serde(skip_deserializing)]
    pub finished: Option<String>,
    #[serde(skip_deserializing)]
    pub plan: Option<String>,
    #[serde(skip_deserializing)]
    pub cost: Option<f64>,
    #[serde(skip_deserializing)]
    pub pr_url: Option<String>,
    /// `repo#N` of its first PR, then `+N` for each other one. Sent as `pr_label`.
    #[serde(rename = "pr_label", skip_deserializing)]
    pub pr_ref: Option<String>,
    #[serde(skip_deserializing)]
    pub unproven: bool,
    /// A board row's candidate facts (fleet-dispatch's ranking): why it ranks where it does, the
    /// judge's verdict, and each reason no worker would start it; set by [`all`].
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub why: Option<Shown>,
    pub verdict: Option<String>,
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub blocked: Vec<Shown>,
    /// The cells Flow's stage tables sort and filter on, set by [`with_queue`] from the item's
    /// queue row and by [`all`] from a candidate or an inbox line: the start order (a queued item's
    /// place, a board row's rank), the minutes in its state and running, what it waits on (an
    /// item's hold, an inbox line's reason), its PR's CI word, the stuck word on a stuck item and
    /// why it is stuck (`QueueRow::state_why`), a done item's close status, how a board row would start, and a line's kept answer.
    #[serde(skip_deserializing)]
    pub order: Option<u64>,
    #[serde(skip_deserializing)]
    pub r#in: Option<i64>,
    #[serde(skip_deserializing)]
    pub run: Option<i64>,
    #[serde(skip_deserializing)]
    pub hold: Option<Shown>,
    #[serde(skip_deserializing)]
    pub ci: Option<String>,
    #[serde(skip_deserializing)]
    pub stuck: Option<String>,
    #[serde(skip)]
    pub stuck_why: Option<Shown>,
    #[serde(skip_deserializing)]
    pub status: Option<String>,
    #[serde(skip_deserializing)]
    pub start: Option<Shown>,
    #[serde(skip_deserializing)]
    pub answer: Option<Shown>,
}

/// The sections in sheet order, then a row in none. `board` is the agent
/// board's rows inside its budget; the human sheet has none.
pub const SECTIONS: [&str; 7] = ["epics", "now", "next", "board", "backlog", WAITING, "done"];

/// The section of a sheet's `## Waiting` rows, which its lists leave out until their gate clears.
const WAITING: &str = "waiting";

/// A section's place in [`SECTIONS`]; past the end for a row in none.
pub fn section_order(section: Option<&str>) -> usize {
    section
        .and_then(|s| SECTIONS.iter().position(|x| *x == s))
        .unwrap_or(SECTIONS.len())
}

/// The heading a surface draws over a section, the sheet's own words.
pub fn section_title(section: Option<&str>) -> &'static str {
    match section {
        Some("epics") => "EPICS",
        Some("now") => "NOW",
        Some("next") => "NEXT UP",
        Some("board") => "BOARD",
        Some("backlog") => "BACKLOG",
        Some(WAITING) => "WAITING",
        Some("done") => "DONE",
        _ => "OTHER",
    }
}

/// Each row's section cell on a board: `NEXT UP (10)` over the first row of a section and blank
/// under it, the way the sheet reads, while the rows are in the sheet's order; under any other
/// sort each row names its own. Closed rows run by the day they closed (`DONE 11-07 (12)`, or
/// `DONE no day` for a row ticked with no `done:` marker), so the Done chip reads as a day log;
/// under another sort a closed row still names its day. The hub and agent-web both draw these.
pub fn section_labels(rows: &[&Row], sorted: bool) -> Vec<String> {
    /// A row's run: its section and, on a closed row, the day it closed (None: no marker).
    fn of(r: &Row) -> (Option<&str>, Option<Option<&str>>) {
        let day = (r.state == "done").then_some(r.closed.as_deref());
        (r.section_id.as_deref(), day)
    }
    rows.iter()
        .enumerate()
        .map(|(i, r)| {
            let title = match of(r).1 {
                Some(Some(d)) => format!(
                    "{} {}",
                    section_title(r.section_id.as_deref()),
                    crate::text::short_day(d)
                ),
                Some(None) => format!("{} no day", section_title(r.section_id.as_deref())),
                None => section_title(r.section_id.as_deref()).to_string(),
            };
            if sorted {
                return title;
            }
            if i > 0 && of(rows[i - 1]) == of(r) {
                return String::new();
            }
            let n = rows[i..].iter().take_while(|x| of(x) == of(r)).count();
            format!("{title} ({n})")
        })
        .collect()
}

/// The write actions a row's opened view offers, by the verb a surface sends back.
pub const ACTION_DONE: &str = "done";
pub const ACTION_DROP: &str = "drop";
pub const ACTION_REOPEN: &str = "reopen";
pub const ACTION_LANE: &str = "lane";

impl Row {
    /// The actions a row takes. A closed row is the record: it takes only a reopen, by its id,
    /// and a row with no id takes none. An open row takes done and drop, and can also be started
    /// (when `open`, not yet doing, and not [`Row::held`]), moved a release, edited,
    /// re-prioritised and re-tagged. An open human row with an id can be sent to the AI lane.
    pub fn actions(&self) -> Vec<&'static str> {
        if self.state == "done" {
            return if self.id.as_deref().is_some_and(is_row_id) {
                vec![ACTION_REOPEN]
            } else {
                Vec::new()
            };
        }
        let mut a = Vec::new();
        if self.state == "open" && !self.held() {
            a.push("start");
        }
        a.push(ACTION_DONE);
        a.extend(["promote", "demote", "move", "edit", "prio", "tag"]);
        if self.who() == OWNERS[0] && self.id.as_deref().is_some_and(is_row_id) {
            a.push(ACTION_LANE);
        }
        a.push(ACTION_DROP);
        a
    }

    /// What a board draws beside the row, the same words on every surface: a closed row's day
    /// and PRs (`11-07 pr 63`), else what it waits on (`waiting on another row: ar-12`), its queue
    /// item's state and when it should land, else its forecast day (`queued  lands ~14:20`,
    /// `queued ~11-12`).
    pub fn when(&self) -> String {
        self.when_with(self.forecast.as_deref())
    }

    /// [`Row::when`] with `forecast` in place of the row's own, for a view that draws the day
    /// on fewer rows than the board does.
    pub fn when_with(&self, forecast: Option<&str>) -> String {
        use crate::text::short_day;
        let words: Vec<String> = if self.state == "done" {
            let prs = (!self.prs.is_empty()).then(|| format!("pr {}", self.prs.join(" ")));
            self.closed
                .as_deref()
                .map(|d| short_day(d).to_string())
                .into_iter()
                .chain(prs)
                .collect()
        } else {
            let why = self.waits_on().or_else(|| self.held_words());
            let at = forecast.map(|f| format!("~{}", short_day(f)));
            why.into_iter()
                .chain(self.queue.clone())
                .chain(self.lands_or(at))
                .collect()
        };
        words.join("  ")
    }

    /// What WHEN says of when it closes: its item's landing time (or `late`) over the forecast
    /// day, the forecast over its item's `no estimate`, which shows only with no forecast.
    fn lands_or(&self, forecast: Option<String>) -> Option<String> {
        let no = fleet_tools::queue::landing::NO_ESTIMATE;
        let lands = self.lands.clone();
        match lands.as_deref() {
            Some(l) if l != no => lands,
            _ => forecast.or(lands),
        }
    }

    /// Its place on the sheet: the section, then the feed's rank within it.
    pub fn sheet_key(&self) -> (usize, u64) {
        (section_order(self.section_id.as_deref()), self.rank)
    }

    /// Who does the row: its `#owner/` tag, else the human (notes-cli docs/board.md, "The task row",
    /// owner). The `mine` and `open` chips and the OWNER column read this.
    pub fn who(&self) -> &str {
        self.owner.as_deref().unwrap_or_default()
    }

    /// The key the task's page (`links::Kind::Row`, `task_page::read`) opens it by: the row's
    /// id, else the slug of the queue item that works it; an empty value counts as none. None for
    /// a row with neither.
    pub fn task_key(&self) -> Option<&str> {
        fn set(v: &Option<String>) -> Option<&str> {
            v.as_deref().filter(|s| !s.is_empty())
        }
        set(&self.id).or_else(|| set(&self.queue_item))
    }

    /// Counted in the feed's `totals.open` (notes-cli `FeedRow::on_board`): a human row open or
    /// started, never an epic nor held, or an agent row on the agent board, one that cannot start
    /// yet included, unless its project is off.
    /// The Tasks card ranks its late and requested rows over these, so its parts sum to `open`.
    pub fn on_board(&self) -> bool {
        match self.who() {
            "human" => self.state != "done" && !self.is_epic() && !self.held(),
            "agent" => self.on_agent_board() && !self.group.as_ref().is_some_and(RowGroup::is_off),
            _ => false,
        }
    }

    /// An open row an agent owns: what `Totals::board` counts and the `open` chip lists
    /// (notes-cli `FeedRow::on_agent_board`).
    pub fn on_agent_board(&self) -> bool {
        self.who() == OWNERS[1] && self.state != "done" && !self.is_epic()
    }

    /// An agent-board row nobody has started: the one open count ([`agent_core::board_count::unstarted`]).
    pub fn unstarted(&self) -> bool {
        self.on_agent_board() && unstarted(&self.state, self.group.as_ref())
    }

    /// An epic: a row the sweep lays out in the `epics` section. It lists on its own chip, never
    /// among the tasks, unless an `id:=` term names it (`PIN`).
    pub fn is_epic(&self) -> bool {
        self.section_id.as_deref() == Some("epics")
    }

    /// Open, and out of its owner's list for now: its `#at/` gate is still ahead, or it is a human
    /// row its sheet keeps in Waiting.
    pub fn held(&self) -> bool {
        let waiting = self.who() == OWNERS[0] && self.in_waiting();
        self.state == "open" && (self.held_until.is_some() || waiting)
    }

    /// In its sheet's `## Waiting`: open work, and off the sheet's own lists until its gate clears.
    pub fn in_waiting(&self) -> bool {
        self.section_id.as_deref() == Some(WAITING)
    }

    /// Which of [`GROUPS`](agent_core::board_count::GROUPS) an open agent row is in; None on any
    /// other row, and on one dispatch has not sorted.
    pub fn in_group(&self) -> Option<&str> {
        let g = self.group.as_ref().map(|g| g.group.as_str());
        g.filter(|_| self.on_agent_board())
    }

    /// Why an agent row has not started, None on one that is worked or waits on nothing; a split
    /// row goes on with where its open rows are.
    pub fn waits_on(&self) -> Option<String> {
        self.in_group()?;
        let words = (self.group.as_ref().map(RowGroup::words)).filter(|w| !w.is_empty())?;
        if self.under.is_empty() {
            return Some(words);
        }
        let under: Vec<String> = self.under.iter().map(Under::words).collect();
        Some(format!("{words}: {}", under.join("; ")))
    }

    /// The STATE cell: an agent row's group, `held` or `parked` for an open row in none, else the
    /// sheet's state.
    pub fn state_word(&self) -> &str {
        match self.in_group() {
            Some(group) => group,
            None if self.held() => "held",
            None if self.parked && self.state == "open" => "parked",
            None => &self.state,
        }
    }

    /// `held to 12-01 02:00`: what a board draws for a held row, None for any other.
    pub fn held_words(&self) -> Option<String> {
        let at = self.held_until.as_deref().filter(|_| self.held())?;
        let (day, time) = at.split_once('T').unwrap_or((at, ""));
        Some(
            format!("held to {} {time}", crate::text::short_day(day))
                .trim_end()
                .to_string(),
        )
    }

    /// The task's key, the one every view and its page open it by: the board row's id, else its
    /// queue item's slug, else an inbox line's own (`<project or outbox>:<raw line>`, so one line
    /// waiting in two inboxes is two tasks).
    pub fn key(&self) -> String {
        match self.task_key() {
            Some(key) => key.to_string(),
            None => format!(
                "{}:{}",
                self.project.as_deref().unwrap_or("outbox"),
                self.raw_line
            ),
        }
    }

    /// When a closed task finished: its item's local minute, else the day its row closed. None
    /// for a task that is not done, or one no day is known for.
    pub fn done_at(&self) -> Option<&str> {
        (self.stage == "done" || self.state == "done")
            .then(|| self.finished.as_deref().or(self.closed.as_deref()))
            .flatten()
    }

    /// When a PR no task claims was opened, what Work's `when` shows for it while it is open.
    fn pr_opened(&self) -> Option<&str> {
        let open = self.status.as_deref() == Some("open");
        self.since.as_deref().filter(|_| open)
    }

    /// Started (`[/]`).
    pub fn doing(&self) -> bool {
        self.state == "doing"
    }

    /// Tagged `#urgent` or `#high`. Never an epic: its priority is its most urgent open row's
    /// (notes-cli `epics::Index::epic_priority`), so counting it would count that row twice.
    pub fn hot(&self) -> bool {
        !self.is_epic() && matches!(self.priority.as_str(), "urgent" | "high")
    }
}

/// A board line's (title, summary). A plan phase (`<plan-file> P2: <words>`, its plan file under
/// `home`) is titled by its words over its plan and phase ([`crate::plans::split_title`]), so a
/// row reads as the Queue tab's item does; any other line by [`crate::text::title`], the whole
/// line when that is empty, as is a phase whose words are all tags. The ids either one takes out
/// stay readable in the summary. The phase shape is read before [`crate::text::clean`], which
/// would take a plan named like an id (`ucp-145 P2: `) out as one.
fn row_title(home: &str, text: &str) -> (String, String) {
    let line = crate::text::unlabelled(text);
    let phase = crate::plans::split_title(home, line, None).filter(|(_, w)| !w.is_empty());
    if let Some((label, words)) = phase {
        let ids =
            crate::plans::legacy(line).map_or_else(Vec::new, |(.., w)| crate::text::clean(w).ids);
        let summary = match ids.is_empty() {
            true => label,
            // After a comma, not in brackets: the sub this goes into drops a bracket of ids.
            false => format!("{label}, {}", ids.join(", ")),
        };
        return (words, summary);
    }
    let (head, rest) = crate::text::title(text).split();
    let title = match head.is_empty() {
        true => text.trim().to_string(),
        false => head,
    };
    (title, rest)
}

mod action;
mod columns;
pub(crate) use columns::release_order;
pub use columns::WORK;
mod feed;
pub use feed::{feed, Feed, FocusOpen, Tiers};
mod write;
pub(crate) use write::is_version;
pub use write::{argv, given, is_row_id, set_priority, tagged_row, Verb, Write, NOT_A_PRIORITY};
mod by_id;
pub use by_id::{row_by_id, rows_by_id};
pub mod count;
mod groups;
pub use groups::entries;
mod join;
#[cfg(test)]
mod one_type;
pub use join::{
    all, candidate_row, finished, preset, queue_counts, queue_row, stage_counts, stage_of,
    with_queue, Sources, ACTIVE, LABELS, PRESET_STAGES, SOURCED,
};
mod sprints;
pub use sprints::*;
#[cfg(test)]
mod active_tests;
#[cfg(test)]
mod board_tests;
#[cfg(test)]
mod lane_tests;
#[cfg(test)]
mod link_tests;
#[cfg(test)]
mod parked_tests;
#[cfg(test)]
mod tagged_tests;
#[cfg(test)]
mod tests;
mod tree;
mod under;
pub use under::Under;
pub mod waiting;
