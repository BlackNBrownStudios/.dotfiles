//! The task board: every project's rows, open and closed, as `notes board --json` prints them,
//! for agent-web's Board tab and the hub TUI's. `notes` is the sheets' only writer, so this
//! module never opens a sheet: it reads the feed through a `Runner` and writes with
//! `notes ptask ... --exact`, which matches the row's raw line byte for byte and writes nothing
//! when the row changed since the read (design: notes-cli README, "The task feed").

use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::session_actions::Runner;
use crate::table::Val;

// A board row's priorities are `priority::words()`, whose default is `priority::row_default()`:
// notes-cli `md::PRIORITIES` is its twin, and a test there pins the two to the one table.

/// The lanes a board can write. The feed's `focus` rows are counted into `Feed::focus` and
/// left out of `rows`: a profile's Focus is the Daily tab's (`crate::focus`), and a board shows
/// only how many are open, linking there.
pub const LANES: [&str; 2] = ["human", "agent"];

/// The chip that lists each project's open rows as a tree, epic, story, subtask.
pub const TREE: &str = "tree";

/// How many `parent` links a row's place in the tree follows: the tree is three levels deep
/// (notes doctor checks it), so this only ends a cycle of `#of/` links.
// mechanism: a cycle guard past the tree's depth, no operator choice
const TREE_LINKS: usize = 8;

/// One project, listed even with no open rows so a board can offer `add` on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub profile: String,
    pub project: String,
    pub dir: String,
    pub version: Option<String>,
    /// Its maturity stage (notes-cli `projects::stage_of`); `None` with no stage tag, or from a
    /// notes that predates it. A picker that files work leaves a `draft` out (stages.md).
    pub stage: Option<String>,
    pub open: usize,
    /// The agent sheet's rows on its board, the AGENTS chip's (notes-cli
    /// `board::FeedRow::on_agent_board`): the tiers line's Today.
    pub agent_open: usize,
    /// The human sheet's open feature epics aimed at a release (`#vX.Y.Z`), and the untagged
    /// ones aimed at none; standing `<system> to standard` epics are in neither.
    pub epic_open: usize,
    pub epic_backlog: usize,
    /// Lines waiting in the sheet's `## Inbox` for the triager.
    pub inbox: usize,
    /// The open version's release window (notes-cli `window::Sprint`), `None` with no window
    /// recorded: then its agent board is the rolling Today tier alone.
    pub sprint: Option<Sprint>,
    /// Its window, agent board and feature epics in the CLI's words (notes-cli `board::tiers`),
    /// so no surface formats them. `None` from a notes that predates it: then no line.
    pub tiers: Option<String>,
}

/// A release window's rows still open of the rows it holds (its snapshot plus the interrupts
/// that entered it): the tiers line's `Sprint O/C` and waybar's `S`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sprint {
    pub open: usize,
    pub committed: usize,
}

impl Project {
    /// Its window, agent board and feature epics, as the tiers line shows them.
    pub fn agent_tiers(&self) -> Tiers {
        Tiers {
            sprint: self.sprint.unwrap_or_default(),
            board: self.agent_open,
            epics: self.epic_open,
            epic_backlog: self.epic_backlog,
            words: self.tiers.clone(),
        }
    }
}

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
    /// The sheet it sits on (`human`, `agent`, `focus`), which a write names.
    pub lane: String,
    /// Its `#owner/<human|agent>` tag, None with none: who does it is [`Row::who`].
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
    /// `#hold/row-<id>` (notes-cli `dispatch_hold`). The AGENTS chip leaves it out.
    pub parked: bool,
    pub priority: String,
    pub tier: Option<u8>,
    pub worker: Option<String>,
    /// The row's `#size/<s|m|l>`, without the prefix.
    pub size: Option<String>,
    /// The row's `#pts/<n>` estimate, None when unscored.
    pub points: Option<u32>,
    pub requested: bool,
    /// The row's `<code>-<n>` id, when its project has a code.
    pub id: Option<String>,
    pub text: String,
    pub tags: Vec<String>,
    pub marker: Option<String>,
    pub since: Option<String>,
    /// `YYYY-MM-DD` the triager filed it from an inbox (its `filed:` marker token).
    pub filed: Option<String>,
    /// `filed` is the feed's `today`, which `feed` works out: a row alone cannot know the day.
    pub filed_today: bool,
    pub sheet: String,
    pub line: usize,
    pub raw: String,
    /// The sheet section the sweep lays it out in (`epics`, `now`, `next`, `backlog`, `done`);
    /// None on a row no sheet section holds. With `rank` it is the one order a view draws (notes-cli rank.rs).
    pub section: Option<String>,
    /// Smaller is sooner; comparable across sheets.
    pub rank: u64,
    /// `#dueMMDD` as `YYYY-MM-DD`.
    pub due: Option<String>,
    /// The id its `#of/<id>` names.
    pub parent: Option<String>,
    /// What a board leads the row with, a few words (`row_title`); set by [`feed`].
    #[serde(skip_deserializing)]
    pub title: Shown,
    /// What the title leaves out of the text (`row_title`); set by [`feed`].
    #[serde(skip_deserializing)]
    pub summary: Shown,
    /// The title of the epic `parent` names, when that row is on the board; set by [`feed`].
    pub epic: Option<String>,
    /// What hangs under an epic row, from the rows' `parent` links; set by [`Feed::titles`].
    /// None on a row that is not an epic.
    pub children: Option<Children>,
    /// How many rows it hangs under by `parent` links (0 at a root), and its place in the
    /// project's tree (`tree_order`); set by [`Feed::titles`].
    #[serde(skip_deserializing)]
    pub depth: usize,
    #[serde(skip_deserializing)]
    pub tree: String,
    /// The `#size/` weight, 1 unsized.
    pub weight: u32,
    /// The day a closed row closed.
    pub closed: Option<String>,
    /// The PRs its marker names.
    pub prs: Vec<String>,
    /// `YYYY-MM-DD` the row should close at the project's net weight rate, after every row
    /// ranked ahead of it (`projects::forecast`). Never in the sheet.
    pub forecast: Option<String>,
    /// The state of the queue item whose `row:` names it (`queued`, `running`, `waiting`,
    /// `review`), set by `queue_states`.
    pub queue: Option<String>,
}

/// The sections in sheet order, then a row in none. `board` is the agent
/// board's rows inside its budget; the human sheet has none.
pub const SECTIONS: [&str; 6] = ["epics", "now", "next", "board", "backlog", "done"];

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
        (r.section.as_deref(), day)
    }
    rows.iter()
        .enumerate()
        .map(|(i, r)| {
            let title = match of(r).1 {
                Some(Some(d)) => format!(
                    "{} {}",
                    section_title(r.section.as_deref()),
                    crate::text::short_day(d)
                ),
                Some(None) => format!("{} no day", section_title(r.section.as_deref())),
                None => section_title(r.section.as_deref()).to_string(),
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

impl Row {
    /// The actions a row takes. A closed row is the record: it takes only a reopen, by its id,
    /// and a row with no id takes none. An open row takes done and drop, and can also be started
    /// (when `open`, not yet doing, and not [`Row::held`]), moved a release, edited,
    /// re-prioritised and re-tagged.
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
        a.push(ACTION_DROP);
        a
    }

    /// What a board draws beside the row, the same words on every surface: a closed row's day
    /// and PRs (`11-07 pr 63`), else its queue item's state and its forecast day (`queued
    /// ~11-12`).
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
            let held = self.held_words();
            let at = forecast.map(|f| format!("~{}", short_day(f)));
            held.into_iter()
                .chain(self.queue.clone())
                .chain(at)
                .collect()
        };
        words.join("  ")
    }

    /// Who does the row: its `#owner/` tag, else the sheet it sits on (notes-cli README, "The
    /// task row", owner). The `mine` and `agents` chips and the OWNER column read this.
    pub fn who(&self) -> &str {
        self.owner.as_deref().unwrap_or(&self.lane)
    }

    /// Counted in the feed's `totals.open` (notes-cli `FeedRow::on_board`): a human row open or
    /// started, never an epic nor held, or an agent row on the agent board. By the sheet, as
    /// notes counts it, not by [`Row::who`].
    /// The Board card ranks its late and requested rows over these, so its parts sum to `open`.
    pub fn on_board(&self) -> bool {
        match self.lane.as_str() {
            "human" => self.state != "done" && !self.is_epic() && !self.held(),
            "agent" => self.state != "done" && !self.is_epic() && !self.held() && !self.parked,
            _ => false,
        }
    }

    /// An epic: a row the sweep lays out in the `epics` section. It lists on its own chip, never
    /// among the tasks, unless an `id:=` term names it (`PIN`).
    pub fn is_epic(&self) -> bool {
        self.section.as_deref() == Some("epics")
    }

    /// Open, and its `#at/` gate is still ahead: dispatch holds it until `held_until`.
    pub fn held(&self) -> bool {
        self.state == "open" && self.held_until.is_some()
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
impl crate::table::Row for Row {
    const COLUMNS: &'static [&'static str] = &[
        "section", "type", "area", "title", "epic", "priority", "state", "when", "project",
        "owner", "id", "version", "size", "pts", "tier", "since", "text", "profile", "tag", "rows",
        "tree",
    ];
    // Three boards first: the human's open tasks (the view Board opens on), the agent's, and the
    // epics; then each project's tree; then every owner's tasks, open and closed, and the slices.
    const STATES: &'static [&'static str] = &[
        "mine",
        "agents",
        "epics",
        TREE,
        "all",
        "in progress",
        "held",
        "filed today",
        "urgent",
        "requested",
        "done",
    ];
    const FACETS: &'static [&'static str] = &[
        "section", "type", "area", "epic", "project", "owner", "priority", "state",
    ];
    const CHIP_ORDER: &'static [(&'static str, &'static str)] = &[(TREE, "tree")];
    // A row link (`links::Kind::Row`, `id:=<id>`) opens the row on the default chip, open epic or not.
    const PIN: &'static str = "id";
    const LEAD: &'static str = "title";
    const GLANCE: &'static [&'static str] = &["epic", "priority", "state"];

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| Val::Text(s.to_string());
        let some = |s: Option<&str>| s.map_or(Val::None, text);
        match col {
            "section" => some(self.section.as_deref()),
            "priority" => text(&self.priority),
            "project" => some(self.project.as_deref()),
            "owner" => text(self.who()),
            "state" if self.held() => text("held"),
            "state" => text(&self.state),
            "id" => some(self.id.as_deref()),
            "version" => some(self.version.as_deref()),
            "size" => some(self.size.as_deref()),
            "pts" => self.points.map_or(Val::None, |n| Val::Num(f64::from(n))),
            "tier" => self.tier.map_or(Val::None, |t| Val::Num(f64::from(t))),
            "since" => some(self.since.as_deref()),
            "when" => Val::word(&self.when()),
            "text" => text(&self.text),
            "title" => text(self.title.full()),
            "type" => some(self.r#type.as_deref()),
            "area" => some(self.area.as_deref()),
            "epic" => some(self.epic.as_deref()),
            "profile" => text(&self.profile),
            "tag" if self.tags.is_empty() => Val::None,
            "tag" => Val::Text(self.tags.join(" ")),
            "rows" => self.children.map_or(Val::None, |c| Val::Text(c.words())),
            _ => Val::None,
        }
    }

    /// `mine`, the view Board opens on: the open tasks the human owns. Every chip but `epics` and
    /// `tree` lists tasks: an epic is a deliverable, listed on its own chip with what hangs under
    /// it. A held row is not work that can start, so it lists on `held`. An `id:=` term still finds
    /// any row, epic, held or agent's, on this chip (`PIN`).
    fn in_default(&self) -> bool {
        self.who() == LANES[0] && self.state != "done" && !self.is_epic() && !self.held()
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            // The open tasks an agent owns, open or started.
            "agents" => {
                self.who() == LANES[1]
                    && self.state != "done"
                    && !self.is_epic()
                    && !self.held()
                    && !self.parked
            }
            "epics" => self.is_epic(),
            // Every open row, epics and held ones too, in `tree` order: epic, story, subtask.
            TREE => self.state != "done",
            "all" => !self.is_epic() && !self.held(),
            "in progress" => self.doing() && !self.is_epic(),
            // Open rows dispatch holds until their `#at/` date: off the default chip, here.
            "held" => self.held() && !self.is_epic(),
            "filed today" => self.filed_today && !self.is_epic(),
            // Asks of work still open: a closed row is Done's, not the chip's.
            "urgent" => self.state != "done" && self.priority == "urgent" && !self.is_epic(),
            "requested" => self.state != "done" && self.requested && !self.is_epic(),
            // Every closed row, by day then project (`Feed::board_rows`), with its PR in WHEN.
            "done" => self.state == "done",
            _ => false,
        }
    }

    /// A bare word searches where the row lives and its whole line, so `#tag` still finds it.
    fn text(&self) -> String {
        let project = self.project.as_deref().unwrap_or_default();
        format!("{}/{project}\n{}", self.profile, self.raw).to_lowercase()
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
                Val::Num(section_order(self.section.as_deref()) as f64 * 1e15 + self.rank as f64)
            }
            "when" => self
                .forecast
                .as_deref()
                .or(self.closed.as_deref())
                .map_or(Val::None, |d| Val::Text(d.to_string())),
            // Ascending sorts low first: the reverse of the priority rank, most urgent first. An
            // epic with no open row (`empty`) ranks as `low`, as the notes feed ranks it.
            "priority" => crate::priority::rank(&self.priority)
                .or((self.priority == "empty").then_some(crate::priority::words().len() - 1))
                .map_or(Val::None, |i| {
                    Val::Num((crate::priority::words().len() - 1 - i) as f64)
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
            "tree" => Val::Text(self.tree.clone()),
            _ => self.val(col),
        }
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

/// The board's one count, the feed's `totals` (notes-cli `board::Totals`): every open row, open
/// or doing, on the human and agent sheets, never a Focus, closed or held row, an epic, nor a parked agent row (an open
/// row whose `#at/` date is ahead counts from that date): `open == agent + human`. Home's Board
/// card and the waybar hover's `all lanes` line show `open`; the Projects strip and waybar's `T`
/// show `agent`, the Today of the tiers line: the AGENTS chip's rows, never a held one.
/// `sprint` is every release window summed, the tiers line's Sprint and waybar's `S`. No reader
/// counts for itself. `epic_open` and `epic_backlog` are every project's.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Totals {
    pub open: usize,
    pub doing: usize,
    /// `doing` split by whether its marker carries `run:` (notes-cli `board/running.rs`):
    /// `running + queued == doing`. Absent from a notes that predates the split, so 0.
    pub running: usize,
    pub queued: usize,
    /// The same split over the agent board (`agent`); its rest is open rows waiting.
    pub agent_running: usize,
    pub agent_queued: usize,
    pub human: usize,
    pub agent: usize,
    /// Agent rows no item has picked up (the Flow rail's backlog, via fleet-bench's snapshot).
    pub backlog: usize,
    pub epic_open: usize,
    pub epic_backlog: usize,
    pub sprint: Sprint,
    /// `agent` and `human` per profile (org), in feed order. Empty from a notes that predates it.
    pub profiles: Vec<ProfileTotal>,
}

/// One profile's share of [`Totals`]' `agent` and `human` (notes-cli `board::ProfileTotal`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileTotal {
    pub profile: String,
    pub agent: usize,
    pub human: usize,
}

/// The release windows, the agent board's rows and the human sheet's feature epics: the
/// windows' Sprint, the board (Today), release epics (aimed at a release), and epics
/// aimed at none (notes-cli `epics::strip_counts`). `words` is the one form every surface
/// shows, `Sprint 12/71 | Today 75 | Release epics 4 | Epic backlog 12`, written by notes-cli's
/// one formatter (`board::tiers`) into the feed; `None` from a notes that predates it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Tiers {
    pub sprint: Sprint,
    pub board: usize,
    pub epics: usize,
    pub epic_backlog: usize,
    pub words: Option<String>,
}

/// One focus window as the feed carries it: its counts and cut for a reader that sorts or
/// colours, and `line`, the words notes-cli's one formatter wrote and every surface shows.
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
    /// `none`, `held`, `queued`, `building` or `built`.
    pub build: String,
    /// What the last cut carried into the window.
    pub carried: Option<usize>,
    pub line: String,
    /// The day the window opened, `YYYY-MM-DD`.
    pub opened: String,
    /// When a sprint lock was taken, `YYYY-MM-DDTHH:MM`; absent for a window recorded at a cut.
    pub locked: Option<String>,
    /// The next version's sprint, locked while the open one runs: it has not started.
    pub queued: bool,
    /// When a queued sprint starts, `YYYY-MM-DDTHH:MM`: the cut of the window before it.
    pub start: Option<String>,
    /// The weight of the tasks still open or in progress.
    pub remaining_weight: u32,
    /// The project's shipped weight per hour over the last 7 days; 0.0 with no history.
    pub rate_per_hour: f64,
}

/// A sprint row's times, in the words every surface shows ([`SprintLine::times`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SprintTimes {
    /// A queued sprint's start `MM-DD HH:MM`, else the lock moment, else the day it opened `MM-DD`.
    pub started: String,
    /// The cut `MM-DD HH:MM`, else the due day `MM-DD`, else `-`.
    pub cut: String,
    /// Until the cut: `49m`, `3h 20m`, `2d`, `over` once it passed, `-` with no cut; `queued`
    /// for a sprint that has not started.
    pub left: String,
    /// When the open weight lands at the 7-day rate, from now or a queued sprint's start when
    /// later: `~15:40` today, `~11-20 09:00` later, `done` with nothing open,
    /// [`crate::reading::NO_DATA`] with no rate.
    pub finish: String,
    /// The projected finish falls after the cut.
    pub late: bool,
}

/// One row of the Sprints table: a release window with its times worked out at one moment, its
/// version linking to the window's page. Built by [`Feed::sprint_rows`]; both surfaces draw it as it is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SprintRow {
    pub profile: String,
    pub project: String,
    pub version: String,
    #[serde(flatten)]
    pub times: SprintTimes,
    /// `<done>/<committed>`.
    pub done: String,
    /// `none`, `held`, `queued`, `building` or `built`.
    pub build: String,
    /// The next version's sprint, locked while the open one runs: it has not started.
    pub queued: bool,
}

impl crate::table::Row for SprintRow {
    const COLUMNS: &'static [&'static str] = &[
        "project", "version", "started", "cut", "left", "done", "finish", "build",
    ];
    const STATES: &'static [&'static str] = &["all", "late"];
    const FACETS: &'static [&'static str] = &[];
    const LEAD: &'static str = "project";
    const GLANCE: &'static [&'static str] = &["left", "done", "finish"];

    fn val(&self, col: &str) -> crate::table::Val {
        use crate::table::Val;
        match col {
            "project" => Val::Text(self.project.clone()),
            "version" => Val::Text(self.version.clone()),
            "started" => Val::Text(self.times.started.clone()),
            "cut" => Val::Text(self.times.cut.clone()),
            "left" => Val::Text(self.times.left.clone()),
            "done" => Val::Text(self.done.clone()),
            "finish" => Val::Text(self.times.finish.clone()),
            "build" => Val::Text(self.build.clone()),
            _ => Val::None,
        }
    }
    fn in_state(&self, s: &str) -> bool {
        s == "late" && self.times.late
    }
    /// The window opens on its own page, from either surface.
    fn link(&self, col: &str) -> Option<crate::links::Link> {
        use crate::links::{Kind, Link};
        let key = format!("{}/{}", self.profile, self.project);
        match col {
            "version" => Some(Link::to(Kind::Sprint, format!("{key}/{}", self.version))),
            "project" => Some(Link::to(Kind::Project, key)),
            _ => None,
        }
    }
}

/// The Sprints table's column heads, the same words on both surfaces: FINISH names the rate it
/// projects from (dashboards.md: an ETA names its window). The window is notes-cli
/// `project_tasks::BUDGET_WINDOW_DAYS`; change this head with it.
pub const SPRINT_HEADS: [(&str, &str); 8] = [
    ("project", "PROJECT"),
    ("version", "VERSION"),
    ("started", "STARTED"),
    ("cut", "CUT"),
    ("left", "LEFT"),
    ("done", "DONE"),
    ("finish", "FINISH (7d rate)"),
    ("build", "BUILD"),
];

/// `MM-DD HH:MM` of a `YYYY-MM-DDTHH:MM`.
fn short_moment(m: &chrono::NaiveDateTime) -> String {
    m.format("%m-%d %H:%M").to_string()
}

fn parse_moment(s: Option<&str>) -> Option<chrono::NaiveDateTime> {
    chrono::NaiveDateTime::parse_from_str(s?, "%Y-%m-%dT%H:%M").ok()
}

impl SprintLine {
    /// The moment the sprint ends: its cut, else the end of its due day.
    fn end(&self) -> Option<chrono::NaiveDateTime> {
        parse_moment(self.cut.as_deref()).or_else(|| {
            let due = chrono::NaiveDate::parse_from_str(self.due.as_deref()?, "%Y-%m-%d").ok()?;
            (due + chrono::Duration::days(1)).and_hms_opt(0, 0, 0)
        })
    }

    /// Its start, cut, time left and projected finish at `now`: the one place either surface
    /// reads them. The finish is an estimate: the open weight over the project's 7-day shipped
    /// rate, and no estimate at all when that rate is 0.
    pub fn times(&self, now: chrono::NaiveDateTime) -> SprintTimes {
        let start = parse_moment(self.start.as_deref());
        let started = start
            .or_else(|| parse_moment(self.locked.as_deref()))
            .map(|m| short_moment(&m))
            .unwrap_or_else(|| match self.opened.as_str() {
                "" => "-".to_string(),
                d => crate::text::short_day(d).to_string(),
            });
        let end = self.end();
        let cut = match (parse_moment(self.cut.as_deref()), self.due.as_deref()) {
            (Some(c), _) => short_moment(&c),
            (None, Some(d)) => crate::text::short_day(d).to_string(),
            (None, None) => "-".to_string(),
        };
        let left = end.map_or_else(
            || "-".to_string(),
            |e| match (e - now).num_minutes() {
                _ if self.queued => "queued".to_string(),
                _ if e <= now => "over".to_string(),
                0 => "<1m".to_string(),
                m if m < 60 => format!("{m}m"),
                m if m < 48 * 60 => format!("{}h {}m", m / 60, m % 60),
                m => format!("{}d", m / (24 * 60)),
            },
        );
        let finish_at = (self.remaining_weight > 0 && self.rate_per_hour > 0.0).then(|| {
            let mins = (f64::from(self.remaining_weight) / self.rate_per_hour * 60.0).ceil();
            let from = start.filter(|s| self.queued && *s > now).unwrap_or(now);
            from + chrono::Duration::minutes(mins.min(1e7) as i64)
        });
        let finish = match finish_at {
            // A feed from a notes that predates the weights reads 0 weight with rows still open:
            // no data, never done.
            _ if self.done >= self.committed => "done".to_string(),
            None => crate::reading::NO_DATA.to_string(),
            Some(f) if f.date() == now.date() => format!("~{}", f.format("%H:%M")),
            Some(f) => format!("~{}", short_moment(&f)),
        };
        SprintTimes {
            started,
            cut,
            left,
            finish,
            late: matches!((finish_at, end), (Some(f), Some(e)) if f > e),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Feed {
    /// The day the feed was read (`YYYY-MM-DD`, the CLI's clock), what `filed` compares to.
    pub today: String,
    /// `None` from a notes that predates `totals`: every Board number then reads `-`, never 0.
    pub totals: Option<Totals>,
    pub projects: Vec<Project>,
    /// Every project's open rows; never a `focus` row.
    pub rows: Vec<Row>,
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
    pub errors: Vec<String>,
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

    /// Every open row not held: a held row (its `#at/` date is ahead) is on the Held chip, not
    /// among the places to look, until the feed stops carrying `held_until` on its date.
    pub fn unheld_rows(&self) -> Vec<&Row> {
        let mut rows = self.open_rows(None);
        rows.retain(|r| !r.held());
        rows
    }

    /// The rows `totals.open` counts ([`Row::on_board`]), in `open_rows`' order: the Board card ranks these.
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
        rows.sort_by_key(|r| (section_order(r.section.as_deref()), r.rank));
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

    /// The tiers line in the CLI's words ([`Tiers`]): every project's from the feed's `tiers`, one
    /// project's from its `projects` entry. None when the feed carries neither (an older notes,
    /// or a project it does not list), so a view shows nothing rather than a 0: notes and the hub
    /// build from this one repo, so that skew lasts one rebuild.
    pub fn agent_tiers(&self, scope: Option<(&str, &str)>) -> Option<String> {
        match scope {
            None => self.tiers.clone(),
            Some((profile, project)) => self
                .projects
                .iter()
                .find(|p| p.profile == profile && p.project == project)?
                .tiers
                .clone(),
        }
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

    /// Give every row its [`row_title`] (plan files under `home`), each row
    /// under an epic that epic's title, and each epic its [`Children`], counted over the open
    /// and the closed rows by their `of/<id>` tags (the closed count from `closed_of`, which no
    /// window cuts).
    pub fn titles(&mut self, home: &str) {
        for r in self.rows.iter_mut().chain(&mut self.done) {
            let (title, summary) = row_title(home, &r.text);
            (r.title, r.summary) = (Shown::name(&title), Shown::sub(&summary));
        }
        let by: std::collections::HashMap<(String, String), String> = self
            .rows
            .iter()
            .chain(&self.done)
            .filter_map(|r| {
                Some((
                    (r.project.clone()?.to_lowercase(), r.id.clone()?),
                    r.title.full().to_string(),
                ))
            })
            .collect();
        // The rows link (`Kind::Children`) is the `of/<id>` tag filter, so the count reads the
        // same tag: a row with a second `#of/` tag counts under each epic, and another project's
        // row counts too. A sub-epic lists on the epics chip, not among the epic's rows, so it is
        // not counted.
        let mut kids: std::collections::HashMap<String, Children> =
            std::collections::HashMap::new();
        for (r, closed) in self
            .rows
            .iter()
            .map(|r| (r, false))
            .chain(self.done.iter().map(|r| (r, true)))
            .filter(|(r, _)| !r.is_epic())
        {
            for e in r.tags.iter().filter_map(|t| t.strip_prefix("of/")) {
                let c = kids.entry(e.to_lowercase()).or_default();
                if closed {
                    c.done += 1;
                } else {
                    c.open += 1;
                }
            }
        }
        for r in self.rows.iter_mut().chain(&mut self.done) {
            r.epic = match (r.project.as_deref(), r.parent.as_deref()) {
                (Some(p), Some(e)) => by.get(&(p.to_lowercase(), e.to_string())).cloned(),
                _ => None,
            };
            r.children = match (r.is_epic(), r.id.as_deref()) {
                (true, Some(id)) => {
                    let id = id.to_lowercase();
                    let mut c = kids.get(&id).copied().unwrap_or_default();
                    if let Some(closed) = &self.closed_of {
                        c.done = closed.get(&id).copied().unwrap_or_default();
                    }
                    Some(c)
                }
                _ => None,
            };
        }
        self.tree_order();
    }

    /// Give every row its `depth` and `tree` key: per project, the epics' trees first in sheet
    /// order, each row under its parent by the `parent` link (`#of/`), siblings in sheet order
    /// (section, then rank), then the rows under no parent. A parent in another project, or on no
    /// sheet, or a cycle of links, leaves the row a root of its own.
    fn tree_order(&mut self) {
        type Key = (String, String);
        let place = |r: &Row| format!("{:02}{:020}", section_order(r.section.as_deref()), r.rank);
        let at = |r: &Row| -> Option<Key> {
            Some((
                r.project.as_deref()?.to_lowercase(),
                r.id.as_deref()?.to_lowercase(),
            ))
        };
        let nodes: std::collections::HashMap<Key, (Option<String>, String)> = self
            .rows
            .iter()
            .chain(&self.done)
            .filter_map(|r| Some((at(r)?, (r.parent.clone(), place(r)))))
            .collect();
        for r in self.rows.iter_mut().chain(&mut self.done) {
            let project = r.project.as_deref().unwrap_or_default().to_lowercase();
            let mut path = vec![place(r)];
            let mut up = r.parent.clone();
            while let Some(id) = up.take() {
                if path.len() > TREE_LINKS {
                    // A cycle of `#of/` links: the row is a root of its own.
                    path.truncate(1);
                    break;
                }
                if let Some((next, p)) = nodes.get(&(project.clone(), id.to_lowercase())) {
                    path.push(p.clone());
                    up = next.clone();
                }
            }
            r.depth = path.len() - 1;
            let loose = r.depth == 0 && !r.is_epic();
            path.reverse();
            r.tree = format!(
                "{}/{project}/{}/{}",
                r.profile,
                u8::from(loose),
                path.join("/")
            );
        }
    }

    /// Put each active queue item's state on the rows its `row:` (`<project>:<id>`) names.
    pub fn queue_states(&mut self, items: &[crate::queue::Item]) {
        let mut by: std::collections::HashMap<(&str, &str), &'static str> =
            std::collections::HashMap::new();
        for i in items {
            let word = match i.state {
                crate::queue::State::Queued => "queued",
                crate::queue::State::Running => "running",
                crate::queue::State::Waiting => "waiting",
                crate::queue::State::Review => "review",
                crate::queue::State::Done => continue,
            };
            if let Some((p, id)) = i.row.as_deref().and_then(|r| r.split_once(':')) {
                by.insert((p, id), word);
            }
        }
        for r in &mut self.rows {
            if let (Some(p), Some(id)) = (r.project.as_deref(), r.id.as_deref()) {
                r.queue = by.get(&(p, id)).map(|w| (*w).to_string());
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
                done: format!("{}/{}", s.done, s.committed),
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
    let t = crate::text::title(text);
    let title = match t.title.is_empty() {
        true => text.trim().to_string(),
        false => t.title,
    };
    (title, t.summary)
}

pub fn feed(runner: &dyn Runner) -> Result<Feed, String> {
    let out = runner.run(&["notes".into(), "board".into(), "--json".into()])?;
    let mut f: Feed = serde_json::from_str(&out).map_err(|e| format!("notes board --json: {e}"))?;
    let (focus, rows): (Vec<Row>, Vec<Row>) = f.rows.drain(..).partition(|r| r.lane == "focus");
    f.rows = rows;
    for r in &mut f.rows {
        r.filed_today = r.filed.as_deref() == Some(f.today.as_str());
    }
    f.titles(&crate::plans::home());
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
    crate::priority::is_word(level).then(|| Verb::Tag {
        raw: raw.into(),
        add: vec![level.into()],
        remove: vec![],
    })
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
    pub lane: String,
    pub verb: Verb,
}

/// A profile or project name: what `notes` itself names them, so nothing else reaches argv.
fn is_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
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
    if priority == crate::priority::row_default() || text.split_whitespace().any(|w| w == tag) {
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
fn given(v: &Option<String>) -> Option<&str> {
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
        if !is_name(p) {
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

/// The argv for one write, or why it is refused. Every free-text value goes after `--`, so a
/// row's `- [ ]` and a text starting with `-` stay values; Start's is the value of `--raw`.
pub fn argv(w: &Write) -> Result<Vec<String>, String> {
    if !is_name(&w.profile) || !is_name(&w.project) {
        return Err("pick a project".into());
    }
    if !LANES.contains(&w.lane.as_str()) {
        return Err("the lane is human or agent".into());
    }
    let mut a: Vec<String> = ["notes", "ptask", &w.project, "--profile", &w.profile]
        .into_iter()
        .map(String::from)
        .collect();
    if w.lane == "agent" {
        a.push("--agent".into());
    }
    let tail = match &w.verb {
        Verb::Add { text, priority, to } => {
            if !one_line(text) {
                return Err("type the task, on one line".into());
            }
            if !crate::priority::is_word(priority.as_str()) {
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
        Verb::Start { raw } => {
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
            if w.lane == "agent" {
                a.push("--agent".into());
            }
            a.extend(["--raw".into(), raw.clone()]);
            return Ok(a);
        }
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
    };
    if !matches!(w.verb, Verb::Add { .. }) && !is_row(&tail) {
        return Err("that is not a row's line".into());
    }
    a.extend(["--".into(), tail]);
    Ok(a)
}

impl Write {
    /// The audit line this write records (`crate::audit`): `board.<verb in the past tense>`, the
    /// project and row as the target, and the verb's own fields as what was asked.
    pub fn audit_entry(&self, actor: &str, via: &str) -> crate::audit::Entry {
        use serde_json::{json, Value};
        let (verb, raw, to) = match &self.verb {
            Verb::Add { text, priority, to } => (
                "add",
                "",
                json!({"text": text, "priority": priority, "to": to}),
            ),
            Verb::Done {
                raw,
                proof,
                unverified,
            } => (
                "done",
                raw.as_str(),
                json!({"proof": proof, "unverified": unverified}),
            ),
            Verb::Start { raw } => ("start", raw.as_str(), Value::Null),
            Verb::Drop { raw, why, dup } => ("drop", raw.as_str(), json!({"why": why, "dup": dup})),
            Verb::Move {
                raw,
                project,
                to,
                children,
            } => (
                "move",
                raw.as_str(),
                json!({"project": project, "to": to, "children": children}),
            ),
            Verb::Promote { raw } => ("promote", raw.as_str(), Value::Null),
            Verb::Demote { raw } => ("demote", raw.as_str(), Value::Null),
            Verb::Edit {
                raw,
                text,
                append,
                detail,
            } => (
                "edit",
                raw.as_str(),
                json!({"text": given(text), "append": given(append), "detail": detail.iter().map(|d| d.trim()).filter(|d| !d.is_empty()).collect::<Vec<_>>()}),
            ),
            Verb::Reopen { id, why } => ("reopen", id.as_str(), json!({ "why": why })),
            Verb::Tag { raw, add, remove } => {
                ("tag", raw.as_str(), json!({"add": add, "remove": remove}))
            }
        };
        let target = format!("{} {raw}", self.project);
        crate::audit::Entry::new(
            actor,
            &format!("board.{}", crate::audit::past(verb)),
            target.trim(),
            via,
        )
        .to(to)
    }
}

/// Run one write: its output, or its stderr (a stale row says nothing matched).
pub fn apply(runner: &dyn Runner, w: &Write) -> Result<String, String> {
    runner.run(&argv(w)?)
}

pub mod count;
#[cfg(test)]
mod tests;
pub mod waiting;
