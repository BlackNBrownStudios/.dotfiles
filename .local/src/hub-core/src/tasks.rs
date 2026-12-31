//! The task board: every project's rows, open and closed, as `notes board --json` prints them,
//! for agent-web's Board tab and the hub TUI's. `notes` is the sheets' only writer, so this
//! module never opens a sheet: it reads the feed through a `Runner` and writes with
//! `notes ptask ... --exact`, which matches the row's raw line byte for byte and writes nothing
//! when the row changed since the read (design: notes-cli docs/feed.md).

use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::session_actions::Runner;
use crate::table::Val;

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
use agent_core::board_count::{
    unstarted, GROUPS, NEXT, OFF_BOARD, ON_HUMAN, PLANNED, SCHEDULED, STARTED, STUCK,
};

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

/// An open row under a split row: its id, its STATE word ([`Row::state_word`]) and, when it waits
/// on something, the group that says what.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Under {
    pub id: String,
    pub state: String,
    pub waits: Option<RowGroup>,
}

impl Under {
    /// `bk-315 waiting on your answer: wf0AXZ`, else `bk-316 started`.
    fn words(&self) -> String {
        let at = (self.waits.as_ref().map(RowGroup::words)).filter(|w| !w.is_empty());
        format!("{} {}", self.id, at.as_deref().unwrap_or(&self.state))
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
    /// [`GROUPS`], and why. None on any other row, and while dispatch's record is unread.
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

    /// Which of [`GROUPS`] an open agent row is in; None on any other row, and on one dispatch has
    /// not sorted.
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
        match (self.id.as_deref(), self.queue_item.as_deref()) {
            (Some(id), _) if !id.is_empty() => id.to_string(),
            (_, Some(item)) => item.to_string(),
            _ => format!(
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

/// The rows table on both surfaces: agent-web's Projects rows and the hub's. `profile` and `tag`
/// are query keys, not drawn; `tag:` takes any of a row's tags.
/// Log's Work table: the columns of `Row` a finished task is drawn with, and its phone card. Its outcome is its
/// state (every row's `state` is done), and a list across projects tells its rows apart by project and time.
pub const WORK: crate::table::PhoneTable = crate::table::PhoneTable {
    columns: &[
        "type", "title", "project", "pr", "status", "plan", "cost", "finished",
    ],
    lead: "title",
    glance: &["status", "project", "finished"],
    status: "status",
};

impl crate::table::Row for Row {
    const COLUMNS: &'static [&'static str] = &[
        "section", "type", "area", "title", "epic", "priority", "state", "when", "project",
        "owner", "id", "version", "size", "tier", "since", "text", "profile", "tag", "rows",
        "stage", "source", "worker", "account", "order", "in", "run", "hold", "pr", "ci", "stuck",
        "status", "start", "why", "blocked", "closed", "answer", "plan", "cost", "finished",
        "lands",
    ];
    // The human's open tasks (the view Board opens on); every open agent task, then the groups
    // that add up to it; the epics and each project's tree; what closed.
    const STATES: &'static [&'static str] = &[
        "mine", OPEN_ROWS, NEXT, PLANNED, SCHEDULED, ON_HUMAN, STUCK, STARTED, "epics", TREE,
        "done", OFF_BOARD,
    ];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        ("mine", "your open tasks"),
        (
            OPEN_ROWS,
            "every agent task nobody has started: the next five add up to it",
        ),
        (
            NEXT,
            "nothing is in its way: it starts when a machine has room",
        ),
        (
            PLANNED,
            "it is behind other agent work and starts when that clears",
        ),
        (SCHEDULED, "it starts by itself on that day"),
        (
            ON_HUMAN,
            "only you move it: your answer, a secret, a start, or a project not set up for agents",
        ),
        (STUCK, "nothing will move it until an agent repairs it"),
        (STARTED, "a session is on it, or its PR is open"),
        ("epics", "the open epics, each with its open and done tasks"),
        (
            TREE,
            "every open task, yours and the agents', under its epic",
        ),
        ("done", "closed tasks, newest first"),
        (
            OFF_BOARD,
            "its project is off or a draft: not on the board, back when the project is on",
        ),
    ];
    const FACETS: &'static [&'static str] = &[
        "section", "type", "area", "epic", "project", "owner", "priority", "state", "stage",
        "source",
    ];
    const CHIP_ORDER: &'static [(&'static str, &'static str)] = &[(TREE, "tree")];
    // A row link (`links::Kind::Row`, `id:=<id>`) opens the row on the default chip, open epic or not.
    const PIN: &'static str = "id";
    const LEAD: &'static str = "title";
    const GLANCE: &'static [&'static str] = &["epic", "priority", "state"];
    const STATUS: &'static str = "state";

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| Val::Text(s.to_string());
        let some = |s: Option<&str>| s.map_or(Val::None, text);
        match col {
            "section" => some(self.section_id.as_deref()),
            "priority" => text(&self.priority),
            "project" => some(self.project.as_deref()),
            "owner" => text(self.who()),
            "state" => text(self.state_word()),
            "id" => some(self.id.as_deref()),
            "version" => some(self.version.as_deref()),
            "size" => some(self.size.as_deref()),
            "tier" => self.tier.map_or(Val::None, |t| Val::Num(f64::from(t))),
            "since" => some(self.since.as_deref()),
            "when" => Val::word(&self.when()),
            "text" => text(&self.row_text),
            "title" => text(self.title.full()),
            "type" => some(self.r#type.as_deref()),
            "area" => some(self.area.as_deref()),
            "epic" => some(self.epic.as_deref()),
            "profile" => text(&self.profile),
            "tag" if self.tags.is_empty() => Val::None,
            "tag" => Val::Text(self.tags.join(" ")),
            "rows" => self.children.map_or(Val::None, |c| Val::Text(c.words())),
            "stage" if self.stage.is_empty() => Val::None,
            "stage" => text(&self.stage),
            "source" => some(self.source.as_deref()),
            "worker" => some(self.worker.as_deref()),
            "account" => some(self.account.as_deref()),
            "order" => self.order.map_or(Val::None, |n| Val::Num(n as f64)),
            "in" => self.r#in.map_or(Val::None, |m| Val::Num(m as f64)),
            "run" => self.run.map_or(Val::None, |m| Val::Num(m as f64)),
            "hold" => some(self.hold.as_ref().map(Shown::full)),
            "pr" => some(self.pr.as_deref()),
            "ci" => some(self.ci.as_deref()),
            "stuck" => some(self.stuck.as_deref()),
            "status" => some(self.status.as_deref()),
            "start" => some(self.start.as_ref().map(Shown::full)),
            "why" => some(self.why.as_ref().map(Shown::full)),
            "blocked" if self.blocked.is_empty() => Val::None,
            "blocked" => Val::Text(Shown::joined(&self.blocked, ", ")),
            "closed" => some(self.closed.as_deref()),
            "answer" => some(self.answer.as_ref().map(Shown::full)),
            "plan" => some(self.plan.as_deref()),
            "cost" => self.cost.map_or(Val::None, Val::Num),
            "finished" => some(self.done_at().or_else(|| self.pr_opened())),
            "lands" => some(self.lands.as_deref()),
            _ => Val::None,
        }
    }

    /// `mine`, the view Board opens on: the open tasks the human owns. Every chip but `epics` and
    /// `tree` lists tasks: an epic is a deliverable, listed on its own chip with what hangs under
    /// it. A held row is not work that can start, so it lists on `tree`. An `id:=` term still finds
    /// any row, epic, held or agent's, on this chip (`PIN`).
    fn in_default(&self) -> bool {
        // A row `join::all` built is on the Tasks tab, whose default is every task at every stage: only
        // an epic, a deliverable with its own chip, stays off it.
        if !self.stage.is_empty() {
            return !self.is_epic();
        }
        self.who() == OWNERS[0] && self.state != "done" && !self.is_epic() && !self.held()
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            OPEN_ROWS => self.unstarted(),
            "epics" => self.is_epic(),
            // Every open row, epics and held ones too, in `tree` order: epic, story, subtask.
            TREE => self.state != "done",
            // Every closed row, by day then project (`Feed::board_rows`), with its PR in WHEN.
            "done" => self.state == "done",
            group => self.in_group() == Some(group),
        }
    }

    /// The groups are dispatch's: with its record unread only a row its sheet marks `doing` has one,
    /// and a 0 on the others would say the board is clear.
    fn counted(rows: &[&Self], chip: &str) -> bool {
        // A queue item with no row, or an inbox line, is on no sheet and in no group.
        !GROUPS.contains(&chip)
            || !(rows.iter())
                .any(|r| !r.sheet.is_empty() && r.on_agent_board() && r.group.is_none())
    }

    /// A bare word searches where the row lives, its whole line, so `#tag` still finds it, its
    /// title and tags (a queue item's own, which no line holds), and the slug of the item working
    /// it, so a slug names its item at any stage.
    fn text(&self) -> String {
        let project = self.project.as_deref().unwrap_or_default();
        let line = if self.raw_line.is_empty() {
            &self.row_text
        } else {
            &self.raw_line
        };
        let slug = self.queue_item.as_deref().unwrap_or_default();
        let (title, tags) = (self.title.full(), self.tags.join(" "));
        format!(
            "{}/{project}\n{line}\n{title}\n{tags}\n{slug}",
            self.profile
        )
        .to_lowercase()
    }

    /// The epic cell opens the epic's row; an epic's rows cell opens the rows under it.
    fn link(&self, col: &str) -> Option<crate::links::Link> {
        use crate::links::{Kind, Link};
        match col {
            "epic" => self.parent.as_deref().map(|e| Link::to(Kind::Row, e)),
            "rows" => self
                .children
                .and(self.id.as_deref())
                .map(|id| Link::to(Kind::Children, id)),
            _ => None,
        }
    }

    fn vals(&self, col: &str) -> Vec<Val> {
        if col == "tag" {
            return self.tags.iter().cloned().map(Val::Text).collect();
        }
        vec![self.val(col)]
    }

    fn rank(&self, col: &str) -> Val {
        match col {
            // The sheet's order: the section, then the feed's rank within it.
            "section" => {
                let (section, rank) = self.sheet_key();
                Val::Num(section as f64 * 1e15 + rank as f64)
            }
            "when" => self
                .forecast
                .as_deref()
                .or(self.closed.as_deref())
                .map_or(Val::None, |d| Val::Text(d.to_string())),
            // Ascending sorts low first: the reverse of the priority rank, most urgent first. An
            // epic with no open row (`empty`) ranks as `low`, as the notes feed ranks it.
            "priority" => agent_core::priority::rank(&self.priority)
                .or((self.priority == "empty").then_some(agent_core::priority::words().len() - 1))
                .map_or(Val::None, |i| {
                    Val::Num((agent_core::priority::words().len() - 1 - i) as f64)
                }),
            // A sized row ranks by the weight the feed gives its size (notes-cli reads the tag),
            // so this keeps no size scale of its own; a row with no size ranks as none.
            "size" => self
                .size
                .as_ref()
                .map_or(Val::None, |_| Val::Num(f64::from(self.weight))),
            "version" => self
                .version
                .as_deref()
                .map_or(Val::None, |v| Val::Text(release_order(v))),
            // Most open rows first under a descending sort, not the words' alphabet.
            "rows" => self.children.map_or(Val::None, |c| Val::Num(c.open as f64)),
            // The first (descending) click reads what starts next: the lowest place first.
            "order" => self.order.map_or(Val::None, |n| Val::Num(-(n as f64))),
            "tree" => Val::Text(self.tree.clone()),
            _ => self.val(col),
        }
    }

    fn tone(&self, chip: &str) -> Option<crate::vocab::Level> {
        matches!(chip, ON_HUMAN | STUCK).then_some(crate::vocab::Level::Warn)
    }
}

/// `v0.10.0` as text that sorts after `v0.9.0`; text that is no version stays itself. All text,
/// so the two kinds still compare in one total order.
pub(crate) fn release_order(v: &str) -> String {
    let parts = v.strip_prefix('v').map(|n| {
        n.split('.')
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
    });
    match parts {
        Some(Ok(n)) => n
            .iter()
            .map(|x| format!("{x:010}"))
            .collect::<Vec<_>>()
            .join("."),
        _ => v.to_string(),
    }
}

/// A profile's open Focus rows, counted.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FocusOpen {
    pub profile: String,
    pub open: usize,
}

/// The release windows, the agent board's rows and the human sheet's feature epics: the
/// windows' Sprint, the board (Open), release epics (aimed at a release), and epics
/// aimed at none (notes-cli `epics::strip_counts`). `words` is the one form every surface
/// shows, `Sprint 12/71 | Open 75 | Release epics 4 | Epic backlog 12`, written by notes-cli's
/// one formatter (`board::tiers`) into the feed; `None` from a notes that predates it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tiers {
    pub sprint: Sprint,
    pub board: usize,
    pub epics: usize,
    pub epic_backlog: usize,
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub words: Option<Shown>,
}

impl Tiers {
    /// A project's window, agent board and feature epics, as the tiers line shows them.
    pub fn of(p: &Project) -> Tiers {
        Tiers {
            sprint: p.sprint.unwrap_or_default(),
            board: p.agent_open,
            epics: p.epic_open,
            epic_backlog: p.epic_backlog,
            words: p.tiers.as_deref().map(Shown::note),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Feed {
    /// The day the feed was read (`YYYY-MM-DD`, the CLI's clock), what `filed` compares to. Sent
    /// as `today`.
    #[serde(rename = "today")]
    pub day: String,
    /// `None` from a notes that predates `totals`: every Board number then reads `-`, never 0.
    pub totals: Option<Totals>,
    pub projects: Vec<Project>,
    /// Every project's open rows, those in Waiting too; never a `focus` row.
    pub rows: Vec<Row>,
    /// The `## Waiting` rows as notes sends them apart; [`feed`] moves them into `rows`.
    #[serde(rename = "waiting", skip_serializing)]
    pub in_waiting: Vec<Row>,
    /// Closed rows, newest first (the feed's `done`).
    pub done: Vec<Row>,
    /// Every closed row by the epic its `of/<id>` tag names (lower-cased id), counted over the
    /// sheets' Done and the rolled version notes: `done` is a window, so an epic's done count
    /// reads this. `None` from a notes that predates it: the count then reads the window.
    pub closed_of: Option<std::collections::HashMap<String, usize>>,
    /// Each profile with open Focus rows, in feed order.
    pub focus: Vec<FocusOpen>,
    /// What a board read could not join on (`sheet_view::feed`: the stats, the queue), so a
    /// row with no forecast or queue state says why.
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub errors: Vec<Shown>,
    /// One line per open release window and per sprint queued behind one (notes-cli
    /// `board::FeedSprint`), in the CLI's words:
    /// `<project> <version> <done>/<committed> cut <day time> build <state>`, so no surface
    /// formats one itself. Empty from a notes that predates it.
    pub sprints: Vec<SprintLine>,
    /// `totals` in the CLI's words (notes-cli `board::tiers`), the tiers line; `None` from a
    /// notes that predates it, so a view shows no line, never a 0.
    pub tiers: Option<String>,
    /// What waits on the human: the outbox plus every sheet's `## Inbox`, counted once by
    /// notes-cli (`waiting.rs`). `None` from a notes that predates it.
    #[serde(rename = "inbox")]
    pub waiting: Option<waiting::Waiting>,
}

/// Is `r` in `scope`, a (profile, project), or is there no scope?
fn in_scope(r: &Row, scope: Option<(&str, &str)>) -> bool {
    scope.is_none_or(|(profile, project)| {
        r.profile == profile && r.project.as_deref() == Some(project)
    })
}

impl Feed {
    /// The open rows of one project as (profile, project), or of every project: the rows table
    /// before any view, in the sheet's order: by section, then the feed's rank. Neither is
    /// derived here; notes-cli's sweep and rank own both.
    /// The row `project`'s `id` names, open or closed; the project matches without case.
    pub fn row(&self, project: &str, id: &str) -> Option<&Row> {
        self.rows.iter().chain(&self.done).find(|r| {
            r.id.as_deref() == Some(id)
                && r.project
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(project))
        })
    }

    /// The rows `totals.open` counts ([`Row::on_board`]), in `open_rows`' order: the Tasks card ranks these.
    pub fn counted_rows(&self) -> Vec<&Row> {
        let mut rows = self.open_rows(None);
        rows.retain(|r| r.on_board());
        rows
    }

    pub fn open_rows(&self, scope: Option<(&str, &str)>) -> Vec<&Row> {
        let mut rows: Vec<&Row> = self
            .rows
            .iter()
            .filter(|r| r.state != "done" && in_scope(r, scope))
            .collect();
        rows.sort_by_key(|r| r.sheet_key());
        rows
    }

    /// Lines still in the inboxes of `scope`'s project, or what waits fleet-wide with no scope:
    /// the feed's own total (the outbox included), and the project entries' sum from a notes
    /// that predates it.
    pub fn inbox(&self, scope: Option<(&str, &str)>) -> usize {
        if let (None, Some(w)) = (scope, &self.waiting) {
            return w.total;
        }
        self.projects
            .iter()
            .filter(|p| {
                scope.is_none_or(|(profile, project)| p.profile == profile && p.project == project)
            })
            .map(|p| p.inbox)
            .sum()
    }

    /// What this board could not read, as a view says it.
    pub fn unread(&self) -> Vec<Shown> {
        let feed =
            (self.errors.iter()).map(|e| Shown::note_led("no forecast or queue state", e.full()));
        feed.chain(self.uncounted()).collect()
    }

    /// Why the groups carry no count, so their missing chips are never read as a clear board.
    pub fn uncounted(&self) -> Option<Shown> {
        let board = self.totals.as_ref()?.board.as_ref()?;
        let why = board.why.as_deref();
        board.sorted.is_none().then(|| {
            Shown::note_led(
                "the groups are not counted",
                why.unwrap_or("dispatch has not sorted the rows"),
            )
        })
    }

    /// The tiers line in the CLI's words ([`Tiers`]), every project's from the feed's `tiers`, one
    /// project's from its `projects` entry, then how many tasks were filed today, open or closed.
    /// None when the feed carries neither (an older notes, or a project it does not list), so a view
    /// shows nothing rather than a 0: notes and the hub build from this one repo, so that skew lasts
    /// one rebuild.
    pub fn agent_tiers(&self, scope: Option<(&str, &str)>) -> Option<String> {
        let tiers = match scope {
            None => self.tiers.as_ref(),
            Some((profile, project)) => self
                .projects
                .iter()
                .find(|p| p.profile == profile && p.project == project)?
                .tiers
                .as_ref(),
        }?;
        let filed = (self.rows.iter().chain(&self.done))
            .filter(|r| in_scope(r, scope) && !r.is_epic())
            .filter(|r| r.filed.as_deref() == Some(self.day.as_str()))
            .count();
        Some(format!("{tiers} | Filed today {filed}"))
    }

    /// The release windows' lines ([`SprintLine`]): every project's, or one project's from its
    /// (profile, project). Empty when none is recorded, so a view shows no line, never a 0.
    pub fn sprint_lines(&self, scope: Option<(&str, &str)>) -> Vec<&str> {
        self.sprints_in(scope)
            .into_iter()
            .map(|s| s.line.as_str())
            .collect()
    }

    /// The board's rows: the open ones as `open_rows` orders them, then the closed ones newest
    /// first, each day's by project, so Done reads as the days' work.
    pub fn board_rows(&self, scope: Option<(&str, &str)>) -> Vec<&Row> {
        let mut done: Vec<&Row> = self.done.iter().filter(|r| in_scope(r, scope)).collect();
        done.sort_by(|a, b| {
            b.closed
                .cmp(&a.closed)
                .then_with(|| a.project.cmp(&b.project))
                .then_with(|| a.profile.cmp(&b.profile))
        });
        let mut rows = self.open_rows(scope);
        rows.extend(done);
        rows
    }

    /// Put each active queue item's state, and when it should land, on the rows its `row:`
    /// (`<project>:<id>`) names.
    pub fn queue_states(&mut self, items: &[crate::queue::Item]) {
        let now = chrono::Utc::now().timestamp();
        let mut by: std::collections::HashMap<(&str, &str), (&'static str, Option<String>)> =
            std::collections::HashMap::new();
        for i in items {
            let word = match i.state {
                crate::queue::State::Queued => "queued",
                crate::queue::State::Running => "running",
                crate::queue::State::Review => "review",
                crate::queue::State::Done => continue,
            };
            if let Some((p, id)) = i.board_row() {
                by.insert((p, id), (word, i.lands_word(now)));
            }
        }
        for r in &mut self.rows {
            if let (Some(p), Some(id)) = (r.project.as_deref(), r.id.as_deref()) {
                let got = by.get(&(p, id));
                r.queue = got.map(|(w, _)| (*w).to_string());
                r.lands = got.and_then(|(_, l)| l.clone());
            }
        }
    }

    /// The release windows: every project's, or one project's from its (profile, project).
    pub fn sprints_in(&self, scope: Option<(&str, &str)>) -> Vec<&SprintLine> {
        self.sprints
            .iter()
            .filter(|s| scope.is_none_or(|(p, n)| s.profile == p && s.project == n))
            .collect()
    }

    /// The Sprints table at `now`: one [`SprintRow`] per window in scope, soonest cut first, a
    /// window with no cut or due day last.
    pub fn sprint_rows(
        &self,
        scope: Option<(&str, &str)>,
        now: chrono::NaiveDateTime,
    ) -> Vec<SprintRow> {
        let mut ws = self.sprints_in(scope);
        ws.sort_by_key(|s| (s.end().is_none(), s.end()));
        ws.into_iter()
            .map(|s| SprintRow {
                profile: s.profile.clone(),
                project: s.project.clone(),
                version: s.version.clone(),
                times: s.times(now),
                done: crate::display::Shown::chip(&format!("{}/{}", s.done, s.committed)),
                build: s.build.clone(),
                queued: s.queued,
            })
            .collect()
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

pub fn feed(runner: &dyn Runner) -> Result<Feed, String> {
    let out = runner.run(&["notes", "board", "--json", "--waiting"].map(String::from))?;
    let mut f: Feed = serde_json::from_str(&out).map_err(|e| format!("notes board --json: {e}"))?;
    let (focus, rows): (Vec<Row>, Vec<Row>) = f.rows.drain(..).partition(|r| r.owner.is_none());
    f.rows = rows;
    f.rows.append(&mut f.in_waiting);
    groups::fill(
        &mut f,
        runner,
        crate::holder::broker,
        chrono::Utc::now().timestamp(),
    );
    f.titles(&crate::plans::home());
    f.split_waits();
    for r in focus {
        match f.focus.iter_mut().find(|c| c.profile == r.profile) {
            Some(c) => c.open += 1,
            None => f.focus.push(FocusOpen {
                profile: r.profile,
                open: 1,
            }),
        }
    }
    Ok(f)
}

/// What a write does to one row, or the row it adds.
#[derive(Clone, Debug, PartialEq)]
pub enum Verb {
    /// `to` aims it at a later release (`vX.Y.Z`).
    Add {
        text: String,
        priority: String,
        to: Option<String>,
    },
    /// Exactly one of `proof` and `unverified`; `notes` refuses a bare done.
    Done {
        raw: String,
        proof: Option<String>,
        unverified: Option<String>,
    },
    /// Queues the row: `fleet-dispatch promote` starts it and adds its queue item, the same
    /// path a fill takes. An open row only.
    Start { raw: String },
    /// Closes the row undelivered and keeps it: exactly one of `why` and `dup` (the id of the
    /// row it duplicates); `notes` refuses a drop with no reason.
    Drop {
        raw: String,
        why: Option<String>,
        dup: Option<String>,
    },
    /// Onto another project's sheet (aimed at release `to` if given), or with no project aimed
    /// at release `to` on its own sheet. At least one of the two. `children` (with a project
    /// only) is what happens to its open children, which stay behind: `drop` closes them, a row
    /// id moves them under that row; without it `notes` refuses a row that has open children.
    Move {
        raw: String,
        project: Option<String>,
        to: Option<String>,
        children: Option<String>,
    },
    /// One release sooner (clamped at the open version).
    Promote { raw: String },
    /// One release later (the next patch past the last).
    Demote { raw: String },
    /// New text, or words added to its end (not both), and detail lines added under it; at
    /// least one of the three. The checkbox, place and tags stay.
    Edit {
        raw: String,
        text: Option<String>,
        append: Option<String>,
        detail: Vec<String>,
    },
    /// A closed row back to todo, picked by its id (`notes ptask reopen`); `why` says what made
    /// the close false. `notes` refuses an id whose row is not closed, so a stale click writes
    /// nothing.
    Reopen { id: String, why: String },
    /// An open human-owned row handed to the agent, keeping its id (`notes ptask owner <id> agent`):
    /// the AI lane's backlog takes it, and nothing is queued (Start queues it as well). Picked by
    /// its id, as `notes` picks it; a row already on the agent board is refused here.
    Lane { id: String },
    /// Tags added and removed, at least one of either. A row has one size, so adding a
    /// `size/<s>` replaces its old one; a release tag is `Move`'s.
    Tag {
        raw: String,
        add: Vec<String>,
        remove: Vec<String>,
    },
}

impl Verb {
    /// A move with no word on open children: onto `project`, at release `to`, or both.
    pub fn moved(raw: &str, project: Option<String>, to: Option<String>) -> Verb {
        Verb::Move {
            raw: raw.into(),
            project,
            to,
            children: None,
        }
    }

    /// An edit to new text, and nothing else.
    pub fn new_text(raw: &str, text: &str) -> Verb {
        Verb::Edit {
            raw: raw.into(),
            text: Some(text.into()),
            append: None,
            detail: vec![],
        }
    }
}

/// The write that sets a row's one priority: a `Tag` add of the level, which `ptask tag` swaps
/// for the tag the row had. None when `level` is not a priority word.
pub fn set_priority(raw: &str, level: &str) -> Option<Verb> {
    let level = level.trim().trim_start_matches('#');
    agent_core::priority::is_word(level).then(|| Verb::Tag {
        raw: raw.into(),
        add: vec![level.into()],
        remove: vec![],
    })
}

/// The row a tag write left, as `notes board` lists it (`raw`), or None for another write or an
/// answer without it. `ptask tag` prints the rewritten line trimmed (`tagged <row>`, `unchanged
/// <row>`) and keeps its indent, so the sent row's indent goes back on. A row's raw carries its
/// tags, its priority's too: a page that acts on the row again before its re-read lands needs this.
pub fn tagged_row(w: &Write, out: &str) -> Option<String> {
    let Verb::Tag { raw, .. } = &w.verb else {
        return None;
    };
    let row = out.lines().find_map(|l| {
        l.strip_prefix("tagged ")
            .or_else(|| l.strip_prefix("unchanged "))
    })?;
    let indent = &raw[..raw.len() - raw.trim_start().len()];
    Some(format!("{indent}{}", row.trim()))
}

/// What a refused `set_priority` says.
pub const NOT_A_PRIORITY: &str = "priority is urgent, high, normal or low";

/// A tag as a row carries it, without the `#`: one word that cannot read as a flag.
fn is_tag(t: &str) -> bool {
    let t = t.strip_prefix('#').unwrap_or(t);
    !t.is_empty()
        && !t.starts_with('-')
        && !is_version(t)
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '/' | ':' | '.'))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub profile: String,
    pub project: String,
    /// `human` or `agent`: the owner of the row it writes, or of the row it adds.
    pub owner: String,
    pub verb: Verb,
}

fn one_line(s: &str) -> bool {
    !s.trim().is_empty() && !s.contains(['\n', '\r'])
}

pub(crate) fn is_version(s: &str) -> bool {
    let Some(v) = s.strip_prefix('v') else {
        return false;
    };
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

/// Something a row's own text would not say: a priority other than the default is the row's
/// `#urgent`, `#high` or `#low` tag, and normal is no tag at all, as `ptask add` reads it.
fn with_priority(text: &str, priority: &str) -> String {
    let text = text.trim();
    let tag = format!("#{priority}");
    if priority == agent_core::priority::row_default() || text.split_whitespace().any(|w| w == tag)
    {
        text.to_string()
    } else {
        format!("{text} {tag}")
    }
}

fn is_row(s: &str) -> bool {
    one_line(s) && s.starts_with("- [")
}

/// A row id as `notes` reads one: 2-4 lowercase letters, a hyphen, a number (`ar-142`).
pub fn is_row_id(s: &str) -> bool {
    crate::text::is_id(s)
        && s.split_once('-')
            .is_some_and(|(c, n)| c.len() >= 2 && c.len() <= 4 && !n.contains('-'))
}

/// A value a form left blank is no value.
pub fn given(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

/// A move's `--exact move` flags: onto a project, at a release, or both, and with a project
/// where its open children go.
fn move_flags(
    project: &Option<String>,
    to: &Option<String>,
    children: &Option<String>,
) -> Result<Vec<String>, String> {
    let (project, to, children) = (given(project), given(to), given(children));
    if project.is_none() && to.is_none() {
        return Err("move to a project, a version (vX.Y.Z), or both".into());
    }
    if children.is_some_and(|c| c != "drop" && !is_row_id(c)) {
        return Err("open children go: drop, or a row id (ar-142) to move under".into());
    }
    if children.is_some() && project.is_none() {
        return Err("open children stay behind only on a move to another project".into());
    }
    let mut a: Vec<String> = vec!["--exact".into(), "move".into()];
    if let Some(p) = project {
        if !crate::projects::safe_name(p) {
            return Err("that is not a project name".into());
        }
        a.extend(["--project".into(), p.into()]);
    }
    if let Some(v) = to {
        if !is_version(v) {
            return Err("a version is vX.Y.Z".into());
        }
        a.extend(["--to".into(), v.into()]);
    }
    if let Some(c) = children {
        a.extend(["--children".into(), c.into()]);
    }
    Ok(a)
}

/// An edit's `--exact edit` flags: new text or words to add (not both), and detail lines.
fn edit_flags(
    text: &Option<String>,
    append: &Option<String>,
    detail: &[String],
) -> Result<Vec<String>, String> {
    let detail: Vec<&String> = detail.iter().filter(|d| !d.trim().is_empty()).collect();
    let mut a: Vec<String> = vec!["--exact".into(), "edit".into()];
    match (given(text), given(append)) {
        (Some(_), Some(_)) => return Err("new text or words to add, not both".into()),
        (None, None) if detail.is_empty() => {
            return Err("type the new text, words to add, or a detail line".into())
        }
        (Some(t), None) if one_line(t) => a.push(format!("--text={t}")),
        (None, Some(w)) if one_line(w) => a.push(format!("--append={w}")),
        (None, None) => {}
        _ => return Err("type the new text, on one line".into()),
    }
    for d in detail {
        if !one_line(d) {
            return Err("a detail line is one line".into());
        }
        a.push(format!("--detail={}", d.trim()));
    }
    Ok(a)
}

/// `a` (the `notes ptask <project>` head) with the reopen of the closed row `id`.
fn reopen_argv(mut a: Vec<String>, id: &str, why: &str) -> Result<Vec<String>, String> {
    let id = id.trim();
    if !is_row_id(id) {
        return Err("reopen needs the row's id (ar-142)".into());
    }
    if !one_line(why) {
        return Err("say what made the close false, on one line".into());
    }
    a.extend([
        "reopen".into(),
        format!("--why={}", why.trim()),
        "--".into(),
        id.into(),
    ]);
    Ok(a)
}

/// The Start of a row: `fleet-dispatch promote`, which moves a human row to the agent lane and
/// queues it, not a `notes ptask` write.
fn start_argv(w: &Write, raw: &str) -> Result<Vec<String>, String> {
    if !is_row(raw) {
        return Err("that is not a row's line".into());
    }
    let mut a: Vec<String> = [
        "fleet-dispatch",
        "promote",
        "--project",
        &w.project,
        "--profile",
        &w.profile,
    ]
    .into_iter()
    .map(String::from)
    .collect();
    if w.owner == OWNERS[1] {
        a.push("--agent".into());
    }
    a.extend(["--raw".into(), raw.into()]);
    Ok(a)
}

/// `a` (the `notes ptask <project>` head) with the hand-over of the open human row `id` to the
/// agent (`ptask owner`, which retags it `#owner/agent` in place). It finds the row by its id
/// whoever owns it, so the head's `--owner agent` would say nothing; a row the page read as the
/// agent's already is refused instead.
fn lane_argv(mut a: Vec<String>, owner: &str, id: &str) -> Result<Vec<String>, String> {
    let id = id.trim();
    if owner != OWNERS[0] {
        return Err("that row is on the AI lane already".into());
    }
    if !is_row_id(id) {
        return Err("sending a row to the AI lane needs its id (ar-142)".into());
    }
    a.extend(["owner".into(), "--".into(), id.into(), "agent".into()]);
    Ok(a)
}

/// The argv for one write, or why it is refused. Every free-text value goes after `--`, so a
/// row's `- [ ]` and a text starting with `-` stay values; Start's is the value of `--raw`.
pub fn argv(w: &Write) -> Result<Vec<String>, String> {
    if !crate::projects::safe_name(&w.profile) || !crate::projects::safe_name(&w.project) {
        return Err("pick a project".into());
    }
    if !OWNERS.contains(&w.owner.as_str()) {
        return Err("the owner is human or agent".into());
    }
    let mut a: Vec<String> = ["notes", "ptask", &w.project, "--profile", &w.profile]
        .into_iter()
        .map(String::from)
        .collect();
    if w.owner == OWNERS[1] {
        a.extend(["--owner".into(), "agent".into()]);
    }
    let tail = match &w.verb {
        Verb::Add { text, priority, to } => {
            if !one_line(text) {
                return Err("type the task, on one line".into());
            }
            if !agent_core::priority::is_word(priority.as_str()) {
                return Err("priority is urgent, high, normal or low".into());
            }
            a.push("add".into());
            if let Some(v) = to.as_deref().filter(|v| !v.is_empty()) {
                if !is_version(v) {
                    return Err("a version is vX.Y.Z".into());
                }
                a.extend(["--to".into(), v.into()]);
            }
            with_priority(text, priority)
        }
        Verb::Done {
            raw,
            proof,
            unverified,
        } => {
            let (proof, why) = (given(proof), given(unverified));
            a.extend(["--exact".into(), "done".into()]);
            match (proof, why) {
                (Some(p), None) if one_line(p) => a.push(format!("--proof={p}")),
                (None, Some(u)) if one_line(u) => a.push(format!("--unverified={u}")),
                _ => return Err("done needs a proof (pr:N, a URL) or why it has none".into()),
            }
            raw.clone()
        }
        Verb::Start { raw } => return start_argv(w, raw),
        Verb::Drop { raw, why, dup } => {
            let (why, dup) = (given(why), given(dup));
            a.extend(["--exact".into(), "drop".into()]);
            match (why, dup) {
                (Some(y), None) if one_line(y) => a.push(format!("--why={y}")),
                (None, Some(d)) if one_line(d) => a.push(format!("--dup={d}")),
                _ => return Err("drop needs why, or the id of the row it duplicates".into()),
            }
            raw.clone()
        }
        Verb::Move {
            raw,
            project,
            to,
            children,
        } => {
            a.extend(move_flags(project, to, children)?);
            raw.clone()
        }
        Verb::Tag { raw, add, remove } => {
            if add.is_empty() && remove.is_empty() {
                return Err("type a tag to add or remove".into());
            }
            if !add.iter().chain(remove).all(|t| is_tag(t)) {
                return Err("a tag is one word (size/s, requested); a release is move".into());
            }
            a.extend(["--exact".into(), "tag".into()]);
            let flag = |f: &str, t: &String| format!("--{f}={}", t.trim_start_matches('#'));
            a.extend(add.iter().map(|t| flag("add", t)));
            a.extend(remove.iter().map(|t| flag("remove", t)));
            raw.clone()
        }
        Verb::Promote { raw } => {
            a.extend(["--exact".into(), "promote".into()]);
            raw.clone()
        }
        Verb::Demote { raw } => {
            a.extend(["--exact".into(), "demote".into()]);
            raw.clone()
        }
        Verb::Edit {
            raw,
            text,
            append,
            detail,
        } => {
            a.extend(edit_flags(text, append, detail)?);
            raw.clone()
        }
        Verb::Reopen { id, why } => return reopen_argv(a, id, why),
        Verb::Lane { id } => return lane_argv(a, &w.owner, id),
    };
    if !matches!(w.verb, Verb::Add { .. }) && !is_row(&tail) {
        return Err("that is not a row's line".into());
    }
    a.extend(["--".into(), tail]);
    Ok(a)
}

mod action;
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
mod parked_tests;
#[cfg(test)]
mod tagged_tests;
#[cfg(test)]
mod tests;
mod tree;
pub mod waiting;
