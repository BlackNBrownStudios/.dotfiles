//! The board feed: `notes board --json` read into rows, with the counts and lines a board view shows.

use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::session_actions::Runner;

use super::{groups, waiting, Project, Row, Sprint, SprintClock, SprintLine, SprintRow, Totals};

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
    /// Home's Needs you ([`super::needs::Listed`]), set by a surface that holds its own feed.
    #[serde(skip)]
    pub needs: super::needs::Listed,
}

/// Is `r` in `scope`, a (profile, project), or is there no scope?
fn in_scope(r: &Row, scope: Option<(&str, &str)>) -> bool {
    scope.is_none_or(|(profile, project)| {
        r.wire.profile == profile && r.wire.project.as_deref() == Some(project)
    })
}

impl Feed {
    /// The open rows of one project as (profile, project), or of every project: the rows table
    /// before any view, in the sheet's order: by section, then the feed's rank. Neither is
    /// derived here; notes-cli's sweep and rank own both.
    /// The row `project`'s `id` names, open or closed; the project matches without case.
    pub fn row(&self, project: &str, id: &str) -> Option<&Row> {
        self.rows.iter().chain(&self.done).find(|r| {
            r.wire.id.as_deref() == Some(id)
                && r.wire
                    .project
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
            .filter(|r| r.wire.state != "done" && in_scope(r, scope))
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
            .filter(|r| r.wire.filed.as_deref() == Some(self.day.as_str()))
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
    /// first, each day's by project, so Done reads as the days' work, and last Home's Needs you.
    pub fn board_rows(&self, scope: Option<(&str, &str)>) -> Vec<&Row> {
        self.board_with(&self.needs.rows, scope)
    }

    /// [`Feed::board_rows`] with `needs` in place of its own, for a feed kept in a shared cache.
    pub fn board_with<'a>(&'a self, needs: &'a [Row], scope: Option<(&str, &str)>) -> Vec<&'a Row> {
        let mut done: Vec<&Row> = self.done.iter().filter(|r| in_scope(r, scope)).collect();
        done.sort_by(|a, b| {
            b.wire
                .closed
                .cmp(&a.wire.closed)
                .then_with(|| a.wire.project.cmp(&b.wire.project))
                .then_with(|| a.wire.profile.cmp(&b.wire.profile))
        });
        let mut rows = self.open_rows(scope);
        rows.extend(done);
        rows.extend(needs.iter().filter(|r| in_scope(r, scope)));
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
            if let (Some(p), Some(id)) = (r.wire.project.as_deref(), r.wire.id.as_deref()) {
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

pub fn feed(runner: &dyn Runner) -> Result<Feed, String> {
    let out = runner.run(&["notes", "board", "--json", "--waiting"].map(String::from))?;
    let mut f: Feed = serde_json::from_str(&out).map_err(|e| format!("notes board --json: {e}"))?;
    let (focus, rows): (Vec<Row>, Vec<Row>) =
        f.rows.drain(..).partition(|r| r.wire.owner.is_none());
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
        match f.focus.iter_mut().find(|c| c.profile == r.wire.profile) {
            Some(c) => c.open += 1,
            None => f.focus.push(FocusOpen {
                profile: r.wire.profile,
                open: 1,
            }),
        }
    }
    Ok(f)
}
