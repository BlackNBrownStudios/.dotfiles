//! The board feed's wire types, defined once: notes-cli writes them (`notes board --json`,
//! `notes projects --sprints --json`) and hub-core reads them, so writer and reader never drift
//! field by field. Each side keeps its own behaviour on them (notes-cli counts, hub-core draws);
//! a side with fields of its own wraps a type here with `#[serde(flatten)]`.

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
    /// The agent rows on the board (notes-cli `board::FeedRow::on_agent_board`): the AGENTS
    /// chip's count, the tiers line's Today.
    pub agent_open: usize,
    /// Open feature epics on the human sheet aimed at a release (`#vX.Y.Z`), and the untagged
    /// ones aimed at none (notes-cli `epics::strip_counts`); standing `<system> to standard`
    /// epics are in neither.
    pub epic_open: usize,
    pub epic_backlog: usize,
    /// Lines waiting in the project's `## Inbox` sections, both lanes, for the triager.
    pub inbox: usize,
    /// Its window, agent board and feature epics in the CLI's words (notes-cli `board::tiers`),
    /// so no surface formats them. `None` from a notes that predates it: then no line.
    pub tiers: Option<String>,
    /// The open version's release window counted (notes-cli `window::sprint_of`), `None` with
    /// no window recorded: then its agent board is the rolling Today tier alone.
    pub sprint: Option<Sprint>,
}

/// The board's one count, the feed's `totals`: every open row, open or doing, on the human and
/// agent sheets of every profile, never a Focus, closed or held row (an open row whose `#at/`
/// date is ahead counts from that date), an epic, nor a parked agent row: `open == agent + human`.
/// Home's Board card and the waybar hover's `all lanes` line show `open`; the tiers line's Today,
/// waybar's `T` and the hub and agent-web Projects strip show `agent`, the agent board dispatch
/// pulls from (the AGENTS chip's count, never a held row), so no reader counts for itself.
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
    /// The same split over the agent board (`agent`), whose rest is open rows still waiting.
    pub agent_running: usize,
    pub agent_queued: usize,
    /// The agent board's open rows no item has picked up: `agent - agent_running - agent_queued`.
    /// The Flow rail's backlog node and the Candidates table's total equal this count: hub-core's
    /// `tasks::preset("backlog")` keeps the same rows, pinned by the shared agent-board fixture.
    pub backlog: usize,
    pub human: usize,
    pub agent: usize,
    pub epic_open: usize,
    pub epic_backlog: usize,
    pub sprint: Sprint,
    /// `agent` and `human` per profile (org), by the same rules, in feed order: the Projects
    /// dropdown's per-org split. Empty from a notes that predates it.
    pub profiles: Vec<ProfileTotal>,
}

impl Totals {
    /// The profile's entry, added in feed order the first time it is seen.
    pub fn profile(&mut self, name: &str) -> &mut ProfileTotal {
        let i = match self.profiles.iter().position(|p| p.profile == name) {
            Some(i) => i,
            None => {
                self.profiles.push(ProfileTotal {
                    profile: name.to_string(),
                    ..ProfileTotal::default()
                });
                self.profiles.len() - 1
            }
        };
        &mut self.profiles[i]
    }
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

impl Past {
    /// The sprint file this window's score is in, under the project's directory.
    pub fn file(&self) -> String {
        format!("sprints/{}.md", self.version)
    }

    /// `26/26`, delivered of committed.
    pub fn score(&self) -> String {
        format!("{}/{}", self.delivered, self.committed)
    }
}
