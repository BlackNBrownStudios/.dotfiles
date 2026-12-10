//! The Projects tab for both surfaces: one card per lab project with its release window's score
//! (delivered of committed rows, and the due day), its pace, and what is in flight on it. Every
//! number is counted, never judged: `notes projects --stats --json` counts the rows and the
//! window, this module does the arithmetic. A project with no window snapshot says `no window`,
//! never a percent of its whole backlog.
//!
//! Queue items name a REPO-side project (`dotfiles`) while cards are LAB projects
//! (`agent-runtime`, `notes-cockpit`). An item joins a card by its ledger `row:`
//! (`<lab>:<id>`), else by a project name both share. Anything else is listed as unlinked, not
//! guessed at.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::borrow::Cow;

use crate::display::{Fact, Shown};
use crate::home::{self, Running};
use crate::links::{Kind, Link};
use crate::queue::{Item, Queue, State};
use crate::session_actions::Runner;
use crate::table::Val;
use crate::tasks::Feed;
use crate::vocab::Level;

/// The open version's rows and closes, as notes-cli counts them (`Progress` there).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Progress {
    pub open: u32,
    pub done: u32,
    pub open_weight: u32,
    pub done_weight: u32,
    pub closed_7d: u32,
    pub closed_28d: u32,
    pub closed_weight_7d: u32,
    pub closed_weight_28d: u32,
    /// The day of the newest close, `YYYY-MM-DD`; None with none. [`state`] reads it against
    /// `Stats::idle_days`.
    pub last_closed: Option<String>,
    /// The weight of this version's rows filed in the last 28 days: the scope growth the
    /// version ETA nets out of the close rate.
    pub filed_weight_28d: u32,
}

/// The work standing before a targeted version ships, as notes-cli sums it (`TargetWork`
/// there): the open version and every later one up to the target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TargetWork {
    pub open_weight: u32,
    pub closed_weight_28d: u32,
    pub filed_weight_28d: u32,
}

/// The open version's release window as notes-cli counts it against its `## Committed` snapshot
/// (`window::OpenWindow` there): the sprint the card scores. `open` is the committed rows still
/// open, which carry at the cut.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Window {
    pub version: String,
    /// The day the snapshot was taken, `YYYY-MM-DD`.
    pub opened: String,
    /// The day the window is due, `YYYY-MM-DD`; None when the snapshot names none.
    pub due: Option<String>,
    pub committed: u32,
    pub delivered: u32,
    pub open: u32,
    /// The `open` rows' `#size/` weight, 1 unsized: what [`state`] holds against the net rate.
    /// Never below `open`, since a row weighs at least 1; [`Window::open_weight()`] floors it there
    /// for a notes that sends none.
    pub open_weight: u32,
    /// Committed rows closed as dropped or duplicate, or gone from both lanes.
    pub dropped: u32,
    /// Rows tagged `#interrupt` that entered after the snapshot.
    pub interrupted: u32,
    /// When the sprint lock was taken, `YYYY-MM-DDTHH:MM`: set while a sprint runs, None for a
    /// window recorded at a cut.
    pub locked: Option<String>,
    /// Days from today to `due`, negative once past; set by [`Card::from_stats`] over whatever
    /// notes sent, and read back only from a card the hub wrote (agent-web's kept Projects).
    pub days_left: Option<i64>,
}

impl Window {
    /// The open rows' weight, at least one per open row: a notes older than `open_weight` sends
    /// none, and the row count is the weight's true floor, never a guess above it.
    pub fn open_weight(&self) -> u32 {
        self.open_weight.max(self.open)
    }
}

/// The last cut's window score, the `## Score` line of its `sprints/` file (`window::LastWindow`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LastWindow {
    pub version: String,
    pub line: String,
}

/// One row of `notes projects --stats --json`: the fields a card shows. agent-web keeps a read of
/// them across a restart, so a written one reads back whole (`stats_read_back_whole`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Stats {
    pub profile: String,
    pub name: String,
    pub stage: String,
    /// `focus` while the sheet's `#prio/focus` is live, else empty: the sprint switch, the one
    /// project tag left (a row's own priority orders work, `priority.md`).
    pub prio: String,
    /// `paused` while the project page carries `#intake/paused` (its board takes no new agent
    /// row), else `open` or empty.
    pub intake: String,
    /// `off` while the page carries `#inbox/off` (inbox-triage leaves its inbox), else `on`.
    pub inbox: String,
    /// `off` while the page carries `#dispatch/off` (dispatch starts none of its rows), `core`
    /// while it carries `#dispatch/core` (only its core rows start), `backfill` while it carries
    /// `#dispatch/backfill` (taken once no other board has a row), else `on`.
    pub dispatch: String,
    /// The percent of `#dispatch/share/<percent>`: the most of the starts dispatch gives it.
    pub share: Option<u32>,
    /// When the focus ends (`YYYY-MM-DD HH:MM`), while `prio` is focus; past it notes reads empty.
    pub focus_until: Option<String>,
    pub version: Option<String>,
    pub goal: String,
    pub progress: Progress,
    pub status: String,
    pub status_date: String,
    pub status_parts: StatusParts,
    /// The human sheet's epics with their leaf rollup (notes-cli `epics.rs`).
    pub epics: Vec<EpicRollup>,
    /// The version the human promised (`Target:` head line) and its day, `YYYY-MM-DD`.
    pub target_version: Option<String>,
    pub target_on: Option<String>,
    /// The work standing before that version ships; `None` with no target.
    pub target_work: Option<TargetWork>,
    /// The open version's window; `None` when it has no `## Committed` snapshot.
    pub window: Option<Window>,
    /// The last cut's score; `None` when that cut had no snapshot or nothing was cut.
    pub last_window: Option<LastWindow>,
    /// notes' `[projects] idle_days`: days with no close before a project with nothing in
    /// flight and no window reads idle. 0 (a notes that sends none) reads every such project
    /// idle, never active.
    pub idle_days: i64,
}

/// One epic as `--stats --json` rolls it up: leaves only, by size weight.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct EpicRollup {
    pub id: String,
    #[serde(deserialize_with = "crate::display::read::title")]
    pub title: crate::display::Shown,
    /// The system it builds, the area in `epic(<system>):`.
    pub system: String,
    /// The release it is aimed at; empty when it spans releases.
    pub version: String,
    pub open: u32,
    pub done: u32,
    pub open_weight: u32,
    pub done_weight: u32,
}

/// The value the intake key writes for a project at `cur`: a paused intake reopens, an open one pauses.
pub fn next_intake(cur: &str) -> &'static str {
    if cur == "paused" {
        "open"
    } else {
        "paused"
    }
}

/// The value a key writes for a project at `cur`: focus toggles, on and off (`normal`).
pub fn next_prio(cur: &str) -> &'static str {
    if cur == "focus" {
        "normal"
    } else {
        "focus"
    }
}

/// A project or profile name safe to pass as one argument: not empty, not flag-like, and only
/// letters, digits, `-`, `_` and `.`.
pub fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// The STATUS block's labelled lines as `notes projects --stats --json` sends them
/// (`status_parts`). The fields are private: they are read once, by [`Status::of`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusParts {
    done: String,
    doing: String,
    next: String,
    needs: String,
}

/// A project's agent note: the headline, then a key table of what was done, is being done, comes
/// next and needs the human. Both surfaces draw it as sent; the numbers (state, waves, window,
/// gate) are the page's own and are never in it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub headline: Option<Shown>,
    /// One fact per labelled line the note carries, in the order they are written.
    pub rows: Vec<Fact>,
}

impl Status {
    pub fn of(headline: &str, parts: &StatusParts) -> Status {
        let rows = [
            ("Done", &parts.done),
            ("Doing", &parts.doing),
            ("Next", &parts.next),
            ("Needs you", &parts.needs),
        ]
        .into_iter()
        .filter(|(_, v)| !v.trim().is_empty())
        .map(|(l, v)| Fact {
            label: Shown::chip(l),
            value: Shown::note(v),
        })
        .collect();
        Status {
            headline: (!headline.trim().is_empty()).then(|| Shown::note(headline)),
            rows,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.headline.is_none() && self.rows.is_empty()
    }

    /// Every word of the note, for a search.
    fn search_text(&self) -> String {
        self.headline
            .iter()
            .chain(self.rows.iter().map(|f| &f.value))
            .map(|s| s.full())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The opened card's Agent note head: `model-written, <date>`, or `none`.
pub fn note_says(c: &Card) -> String {
    if c.status.is_empty() {
        "none".into()
    } else {
        format!("model-written, {}", c.status_date)
            .trim_end_matches([',', ' '])
            .to_string()
    }
}

/// The Agent note folded to one line, the card's last: `Agent note (model-written, <date>)` over
/// the headline clamped to `w` columns, or `Agent note none`. The labelled lines stay in the
/// opened note; every surface that folds the note reads this one.
pub fn note_line(c: &Card, w: usize) -> String {
    if c.status.is_empty() {
        return format!("Agent note {}", note_says(c));
    }
    let head = format!("Agent note ({})", note_says(c));
    let Some(h) = &c.status.headline else {
        return head;
    };
    let room = w.saturating_sub(head.chars().count() + 2);
    let words = h.full().split_whitespace().collect::<Vec<_>>().join(" ");
    let shown = if words.chars().count() <= room {
        words
    } else if room > 3 {
        let cut: String = words.chars().take(room - 3).collect();
        format!("{}...", cut.trim_end())
    } else {
        return head;
    };
    format!("{head}  {shown}")
}

/// `notes projects --prio <name> --profile <profile> --set <value> [--hours H]`: the one
/// writer. `hours` is how long a focus lasts; `None` takes notes' default.
pub fn set_prio(
    runner: &dyn Runner,
    profile: &str,
    name: &str,
    value: &str,
    hours: Option<u32>,
) -> Result<String, String> {
    if !safe_name(profile)
        || !safe_name(name)
        || !["focus", "normal"].contains(&value)
        || (hours.is_some() && value != "focus")
    {
        return Err(format!("refusing prio {value} for {profile}/{name}"));
    }
    let mut argv: Vec<String> = [
        "notes",
        "projects",
        "--prio",
        name,
        "--profile",
        profile,
        "--set",
        value,
    ]
    .map(String::from)
    .to_vec();
    if let Some(h) = hours {
        argv.extend(["--hours".into(), h.to_string()]);
    }
    runner.run(&argv)
}

/// The project switches the Settings tab writes: a field, and the words it takes. `share` also
/// takes a whole percent, 1 to 100.
pub const SWITCHES: &[(&str, &[&str])] = &[
    ("intake", &["paused", "open"]),
    ("inbox", &["on", "off"]),
    ("dispatch", &["on", "core", "backfill", "off"]),
    ("share", &["none"]),
];

/// The words of the dispatch switch, `on` first: `notes projects --dispatch` is where they are
/// defined, and `SWITCHES` is the one list this crate reads them from.
pub fn dispatch_words() -> &'static [&'static str] {
    SWITCHES
        .iter()
        .find(|(f, _)| *f == "dispatch")
        .map_or(&[], |(_, words)| *words)
}

fn switch_value_ok(field: &str, value: &str) -> bool {
    let Some((_, words)) = SWITCHES.iter().find(|(f, _)| *f == field) else {
        return false;
    };
    words.contains(&value)
        || (field == "share" && value.parse::<u32>().is_ok_and(|n| (1..=100).contains(&n)))
}

/// `notes projects --<field> <name> --profile <profile> --set <value>`: the one writer of a
/// project's switches (`SWITCHES`), each a tag on its page. A paused intake takes no new agent row
/// but the person's own words; `inbox off` leaves its inbox lines waiting; `dispatch off` starts
/// none of its rows, `dispatch core` only its core rows, `dispatch backfill` only once no other board has a row that qualifies; a
/// `share` caps its part of the starts.
pub fn set_switch(
    runner: &dyn Runner,
    profile: &str,
    name: &str,
    field: &str,
    value: &str,
) -> Result<String, String> {
    if !safe_name(profile) || !safe_name(name) || !switch_value_ok(field, value) {
        return Err(format!("refusing {field} {value} for {profile}/{name}"));
    }
    runner.run(
        &[
            "notes",
            "projects",
            &format!("--{field}"),
            name,
            "--profile",
            profile,
            "--set",
            value,
        ]
        .map(String::from),
    )
}

pub fn stats(runner: &dyn Runner) -> Result<Vec<Stats>, String> {
    let out = runner.run(&[
        "notes".into(),
        "projects".into(),
        "--stats".into(),
        "--json".into(),
    ])?;
    serde_json::from_str(&out).map_err(|e| format!("notes projects --stats --json: {e}"))
}

/// This machine's own notes profile (`notes config --machine-profile`), which decides whether a
/// work project is listed here; `personal` when notes cannot say, so a box without notes hides
/// work rather than listing it, and says so on stderr (the same fallback as
/// `project_machine_profile` in project-name.sh).
pub fn machine_profile(runner: &dyn Runner) -> String {
    let out = runner.run(&["notes".into(), "config".into(), "--machine-profile".into()]);
    out.ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            eprintln!(
                "hub-core: `notes config --machine-profile` failed, so work projects are hidden here; rebuild notes"
            );
            "personal".into()
        })
}

/// The projects a task may be queued for, through the registry: a `paths` value agent-queue
/// takes as `--project` (`queue::is_slug`), less the work projects a machine on profile
/// `machine` does not list, and less `drafts` ([`draft_names`]).
pub fn queueable(reg: &project_map::Registry, machine: &str, drafts: &[String]) -> Vec<String> {
    let mut names = reg.path_projects();
    names.retain(|p| {
        crate::queue::is_slug(p) && reg.project_visible(p, machine) && !drafts.contains(p)
    });
    names
}

/// The project names whose every card is a `draft`, whose rows dispatch never starts past
/// `chore(stage)` (stages.md): no picker that files or queues work offers one. A name with one
/// card past draft under another profile is kept.
pub fn draft_names(cards: &[Card]) -> Vec<String> {
    let mut names: Vec<String> = (cards.iter())
        .filter(|c| c.stage == "draft")
        .filter(|c| (cards.iter()).all(|o| o.name != c.name || o.stage == "draft"))
        .map(|c| c.name.clone())
        .collect();
    names.dedup();
    names
}

/// `queueable` for this machine, from the registry at `paths::map_path()`; empty when it cannot be read,
/// with the reason on stderr (the server's journal).
pub fn queueable_here(runner: &dyn Runner, drafts: &[String]) -> Vec<String> {
    // The machine's profile does not change while a server runs, so notes is asked once.
    static MACHINE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    match project_map::Registry::from_path(&agent_core::paths::map_path()) {
        Some(reg) => queueable(
            &reg,
            MACHINE.get_or_init(|| machine_profile(runner)),
            drafts,
        ),
        None => {
            eprintln!(
                "queueable projects: cannot read {}",
                agent_core::paths::map_path().display()
            );
            Vec::new()
        }
    }
}

/// One project's card.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Card {
    pub profile: String,
    pub name: String,
    pub stage: String,
    pub prio: String,
    pub intake: String,
    pub focus_until: Option<String>,
    pub version: Option<String>,
    pub goal: String,
    pub progress: Progress,
    /// Where the current release is, one of [`STATES`] ([`state`]); set by [`build`] once the
    /// queue joins in, empty on a card [`Card::from_stats`] made alone.
    pub state: Cow<'static, str>,
    pub idle_days: i64,
    /// The open version's release window, its `days_left` dated from the card's day; None when
    /// it has no snapshot, which every surface says as `no window`.
    pub window: Option<Window>,
    pub last_window: Option<LastWindow>,
    /// Open rows tagged `#requested` (the human's asks of the agents), both lanes.
    pub requested: usize,
    pub inbox: usize,
    /// Started rows (`[/]`) among the ones `progress.open` counts.
    pub doing: usize,
    /// Rows tagged `#urgent` or `#high` among the ones `progress.open` counts.
    pub hot: usize,
    pub running: Vec<Running>,
    pub waiting: usize,
    /// Every queued item; each can start, since work with a gate is a board row.
    pub queued: usize,
    /// Queue items closed since local midnight, shipped and checks (`queue::done_today`).
    pub today: crate::queue::DoneToday,
    /// Minutes the longest-waiting queued item has sat; None when none is queued.
    pub oldest_ready_min: Option<i64>,
    pub status: Status,
    pub status_date: String,
    /// The department inner tabs its page has (`layout::dept_tabs` over its project-map type): all
    /// nine for a game or app, engineering and ops for infra, none for an untyped project.
    pub dept_tabs: Vec<Cow<'static, str>>,
    /// The agent sheet's open rows on its board and the human sheet's
    /// feature epics (`tasks::Project::agent_tiers`); None until the feed joins in.
    pub agent_tiers: Option<crate::tasks::Tiers>,
    /// The targeted version against its net-rate ETA; None when no target is set.
    pub on_time: Option<OnTime>,
    /// One entry per version the open feature epics are aimed at, earliest first.
    pub versions: Vec<VersionEpics>,
    /// The agent board's points over the last 7 days (`board_flow`); None until
    /// [`build_with_flow`] joins the day-log records, or when none carries points.
    pub board_7d: Option<crate::board_flow::BoardFlow>,
}

/// A targeted version against the day the work up to it closes at the net rate: what the card,
/// `hub projects --status` and the Sentinel `release-late` watch read (`hub projects --json`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnTime {
    pub version: String,
    /// The promised day, `YYYY-MM-DD`.
    pub target_on: String,
    /// The day the work through the target closes at the net rate; None when it never does.
    pub eta_on: Option<String>,
    /// `on track`, `late`, [`NEVER`] (the net rate is at or below zero) or `unread` (notes sent
    /// a target but no `target_work`: an older notes, rebuilt with the hub).
    pub state: Cow<'static, str>,
    /// Days `eta_on` falls after `target_on`; 0 unless late.
    pub late_days: i64,
    /// Weight that still fits before `target_on` at the net rate, after the work already aimed
    /// through the target: negative when that work alone overruns it (a target already past
    /// reads minus the open work), None when the net rate is at or below zero or unread. None
    /// means nothing more fits even when `state` reads on track with nothing open: no scope
    /// added can close at that rate. What release-coordinator `plan` fills with notes'
    /// `target_backlog`.
    pub room_weight: Option<i64>,
}

/// A version's open feature epics by size points (standing epics are upkeep, left out): the
/// Projects tab's line per version.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionEpics {
    pub version: String,
    pub epics: u32,
    pub done_weight: u32,
    pub total_weight: u32,
}

/// The department tabs a card of project-map type `kind` sends (`layout::dept_tabs`), owned so a
/// kept card reads back.
pub fn card_tabs(kind: Option<&str>) -> Vec<Cow<'static, str>> {
    crate::layout::dept_tabs(kind)
        .into_iter()
        .map(Cow::Borrowed)
        .collect()
}

impl Card {
    /// The card's own numbers, before the feed and the queue join in: the one Stats -> Card
    /// mapping, which `build` and `page::status` share. `today` dates the on-time check.
    pub fn from_stats(s: &Stats, today: chrono::NaiveDate) -> Card {
        Card {
            profile: s.profile.clone(),
            name: s.name.clone(),
            stage: s.stage.clone(),
            prio: s.prio.clone(),
            intake: s.intake.clone(),
            focus_until: s.focus_until.clone(),
            version: s.version.clone(),
            goal: s.goal.clone(),
            progress: s.progress.clone(),
            idle_days: s.idle_days,
            window: s.window.clone().map(|mut w| {
                w.days_left = w
                    .due
                    .as_deref()
                    .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                    .map(|d| (d - today).num_days());
                w
            }),
            last_window: s.last_window.clone(),
            on_time: on_time(s, today),
            versions: version_epics(&s.epics),
            status: Status::of(&s.status, &s.status_parts),
            status_date: s.status_date.clone(),
            dept_tabs: card_tabs(
                project_map::cached()
                    .and_then(|r| r.kind(r.lookup(&s.name).unwrap_or(&s.name)))
                    .as_deref(),
            ),
            ..Card::default()
        }
    }

    pub fn in_flight(&self) -> bool {
        !self.running.is_empty() || self.waiting > 0
    }

    /// The board grew over the last 7 days: the one condition the net cell and the Growing part
    /// are amber on.
    pub fn growing(&self) -> bool {
        self.board_7d.is_some_and(|b| b.growing())
    }

    /// Rows closed per week: the open version's rows closed in the last 28 days, over 4. Rounded
    /// here to the one decimal a surface prints: quarters are ties, and Rust and JS break them
    /// apart, so a surface formatting the raw value would read differently from the next.
    pub fn pace(&self) -> f64 {
        (f64::from(self.progress.closed_28d) * 2.5).round() / 10.0
    }
}

/// The list of projects, one row a card. Its own order is in flight first, so no column is
/// sorted until asked. Empty words read as no value, the `-` a surface draws.
impl crate::table::Row for Card {
    const COLUMNS: &'static [&'static str] = &[
        "project", "state", "profile", "stage", "version", "prio", "intake", "open", "net7d",
        "doing", "hot", "done", "7d", "pts", "pts7d", "window", "due", "pace", "run", "wait",
        "queued", "shipped", "oldest",
    ];
    /// `projects` first, the view the table opens on: every project but a draft, whose rows
    /// dispatch never starts beyond its `chore(stage)` (stages.md). `drafts` is one chip away, the
    /// Prefix+p popup's `d`, and `all` last keeps every project.
    const STATES: &'static [&'static str] = &["projects", "in flight", "waiting", "drafts", "all"];
    const FACETS: &'static [&'static str] = &["profile", "stage", "state"];
    const LEAD: &'static str = "project";
    const GLANCE: &'static [&'static str] = &["state", "stage", "open"];
    const TONES: &'static [(&'static str, Level)] = STATE_TONES;

    fn val(&self, col: &str) -> Val {
        let num = |n: Option<u32>| n.map_or(Val::None, |n| Val::Num(f64::from(n)));
        match col {
            "project" => Val::word(&self.name),
            "state" => Val::word(&self.state),
            "profile" => Val::word(&self.profile),
            "stage" => Val::word(&self.stage),
            "version" => self.version.as_deref().map_or(Val::None, Val::word),
            "prio" => Val::word(&self.prio),
            "intake" => Val::word(if self.intake == "paused" {
                "paused"
            } else {
                ""
            }),
            "open" => num(Some(self.progress.open)),
            "net7d" => self.board_7d.map_or(Val::None, |b| Val::Num(b.net as f64)),
            "doing" => Val::Num(self.doing as f64),
            "hot" => Val::Num(self.hot as f64),
            "done" => num(Some(self.progress.done)),
            "7d" => num(Some(self.progress.closed_7d)),
            "pts" => num(Some(self.progress.done_weight)),
            "pts7d" => num(Some(self.progress.closed_weight_7d)),
            "window" => window_share(self).map_or(Val::None, |n| Val::Num(f64::from(n))),
            "due" => self
                .window
                .as_ref()
                .and_then(|w| w.days_left)
                .map_or(Val::None, |d| Val::Num(d as f64)),
            "pace" => Val::Num(self.pace()),
            "run" => Val::Num(self.running.len() as f64),
            "wait" => Val::Num(self.waiting as f64),
            "queued" => Val::Num(self.queued as f64),
            "shipped" => Val::Num(self.today.shipped as f64),
            "oldest" => self
                .oldest_ready_min
                .map_or(Val::None, |m| Val::Num(m as f64)),
            _ => Val::None,
        }
    }

    fn in_default(&self) -> bool {
        self.stage != "draft"
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            "in flight" => self.in_default() && self.in_flight(),
            "waiting" => self.in_default() && self.waiting > 0,
            "drafts" => !self.in_default(),
            "all" => true,
            _ => false,
        }
    }

    /// A bare word searches what a project is called, what it is for and its note.
    fn text(&self) -> String {
        format!(
            "{}\n{}\n{}",
            self.name,
            self.goal,
            self.status.search_text()
        )
        .to_lowercase()
    }

    fn rank(&self, col: &str) -> Val {
        match col {
            // `next_prio`'s words, normal being blank, lowest first.
            "prio" => ["", "focus"]
                .iter()
                .position(|p| *p == self.prio)
                .map_or(Val::None, |i| Val::Num(i as f64)),
            // Worst first ascending: the rule table's order, `late` at 0.
            "state" => STATES
                .iter()
                .position(|s| *s == self.state)
                .map_or(Val::None, |i| Val::Num(i as f64)),
            "version" => self
                .version
                .as_deref()
                .map_or(Val::None, |v| Val::Text(crate::tasks::release_order(v))),
            _ => self.val(col),
        }
    }

    /// The name opens the project's page.
    fn link(&self, col: &str) -> Option<Link> {
        (col == "project")
            .then(|| Link::to(Kind::Project, format!("{}/{}", self.profile, self.name)))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Projects {
    pub cards: Vec<Card>,
    /// Active queue items no card could claim, as `project: title`.
    pub unlinked: Vec<String>,
    pub errors: Vec<String>,
    /// The agent board's rows, `notes board --json` `totals.agent`, so the Projects strip shows
    /// the Board its tiers line names without reading the rows. `None` when the feed failed.
    pub board_open: Option<usize>,
    /// The Board count every surface draws: the chain's Board node (`flow::backlog_count`), the agent
    /// rows no item has picked up. The bar's Projects chip reads this, never `board_open`, which
    /// also holds the rows a session runs and the ones queued. None when the snapshot is unread.
    pub board_backlog: Option<usize>,
    /// `board_open` split into what a session runs now (`board_running`, `run:` in the row's
    /// marker), what holds a queue item no session has started (`board_queued`) and the open
    /// rows still waiting (`board_waiting`), so the three add up to `board_open`; and
    /// `board_epics`, every project's open feature epics, which the board does not count. None
    /// when the feed failed.
    pub board_running: Option<usize>,
    pub board_queued: Option<usize>,
    pub board_waiting: Option<usize>,
    pub board_epics: Option<usize>,
    /// The human sheets' open rows (the feed's `totals.human`), beside `board_open`; and both
    /// per profile (org). None and empty when the feed failed.
    pub board_human: Option<usize>,
    pub board_profiles: Vec<crate::tasks::ProfileTotal>,
    /// The whole agent board's points over the last 7 days, from the same day-log records as the
    /// cards' `board_7d`; None when none carries points.
    pub board_7d: Option<crate::board_flow::BoardFlow>,
}

impl Projects {
    /// The Board count from fleet-bench's snapshot, the one `flow::backlog_count` the chain's Board
    /// node draws. None when the snapshot is unread.
    pub fn set_backlog(&mut self, p: Option<&crate::pipeline::Pipeline>) {
        self.board_backlog = crate::flow::backlog_count(p).and_then(|n| usize::try_from(n).ok());
    }

    /// The agent board's figures from the feed's `totals`: `board_open` is `agent`, split into
    /// the rows a session runs, the doing rows no session has started and the open rows still
    /// waiting, which add up to it; `board_epics` is every project's open feature epics, which
    /// the board never counts. All `None` when the feed failed.
    pub fn set_board(&mut self, totals: Option<crate::tasks::Totals>) {
        self.board_human = totals.as_ref().map(|t| t.human);
        self.board_profiles = totals
            .as_ref()
            .map(|t| t.profiles.clone())
            .unwrap_or_default();
        let totals = totals.as_ref();
        self.board_open = totals.map(|t| t.agent);
        self.board_running = totals.map(|t| t.agent_running);
        self.board_queued = totals.map(|t| t.agent_queued);
        self.board_waiting =
            totals.map(|t| t.agent.saturating_sub(t.agent_running + t.agent_queued));
        self.board_epics = totals.map(|t| t.epic_open + t.epic_backlog);
    }
}

/// What an ETA reads when the net rate is at or below zero: rows are filed as fast as they close.
pub const NEVER: &str = "never at this rate";

/// What a card with no window snapshot says in its window cell, in place of any number.
pub const NO_WINDOW: &str = "no window";

pub const LATE: &str = "late";
pub const AT_RISK: &str = "at risk";
pub const ON_TRACK: &str = "on track";
pub const IDLE: &str = "idle";
pub const PARKED: &str = "parked";
/// An active project with no window: its rows flow as they close. Not a warning, so no hue.
pub const FLOW: &str = "flow";

/// The project states in the order [`state`] tries them, first match wins. The rule table's one
/// home is `docs/stages.md`, "Project state"; `state_words_are_the_stages_md_table` holds the two
/// to the same words in the same order.
pub const STATES: [&str; 6] = [LATE, AT_RISK, ON_TRACK, FLOW, IDLE, PARKED];

/// Each state's hue (dashboards.md rule 5); `flow` and `parked` are in none, so they draw plain.
pub const STATE_TONES: &[(&str, Level)] = &[
    (LATE, Level::Bad),
    (AT_RISK, Level::Warn),
    (ON_TRACK, Level::Ok),
    (IDLE, Level::Warn),
];

/// A state's hue, `None` for grey: what `state_level` in `--json` carries.
pub fn state_level(state: &str) -> Option<Level> {
    crate::vocab::tone(STATE_TONES, state)
}

/// The state, then the window: what the phone row and the anchor's Lab line say, `state_says` in
/// `--json`. A quiet or flowing state with no window is said alone (`flow`, `idle`, `parked`);
/// `late` and `at risk` keep `no window`, the cause to close. A card [`build`] has not stated is
/// its window.
pub fn state_says(c: &Card) -> String {
    let window = window_short(c);
    if c.state.is_empty() {
        window
    } else if c.window.is_none() && ![LATE, AT_RISK].contains(&&*c.state) {
        c.state.to_string()
    } else {
        format!("{}, {window}", c.state)
    }
}

/// Where `c`'s current release is on `today`, by the rule table in `docs/stages.md`, "Project
/// state": the first of [`STATES`] whose rule matches. Every input is counted: the window and
/// its due day, the net weight rate ([`net_rate`]), the target's on-time check, the newest close,
/// and the queue's running and waiting items.
pub fn state(c: &Card, today: chrono::NaiveDate) -> &'static str {
    let day = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok();
    let target_past = c
        .on_time
        .as_ref()
        .and_then(|o| day(&o.target_on))
        .is_some_and(|on| on < today);
    let w = c.window.as_ref();
    // A window with every committed row delivered waits only on its cut: not late.
    let delivered = w.is_some_and(|w| w.open == 0);
    if !delivered && (target_past || w.and_then(|w| w.days_left).is_some_and(|d| d < 0)) {
        return LATE;
    }
    // The weight the net rate closes in the days left, against the committed rows' open weight.
    let net = net_rate(c.progress.closed_weight_28d, c.progress.filed_weight_28d).unwrap_or(0);
    let short = w.is_some_and(|w| {
        w.days_left
            .is_some_and(|d| i64::from(net) * d.max(0) / 28 < i64::from(w.open_weight()))
    });
    let miss = c
        .on_time
        .as_ref()
        .is_some_and(|o| o.state == "late" || o.state == NEVER);
    if short || miss {
        return AT_RISK;
    }
    if w.is_some() {
        return ON_TRACK;
    }
    let closed_lately = c
        .progress
        .last_closed
        .as_deref()
        .and_then(day)
        .is_some_and(|d| (today - d).num_days() < c.idle_days);
    if closed_lately || c.in_flight() {
        FLOW
    } else if c.stage == "draft" {
        PARKED
    } else {
        IDLE
    }
}

/// `part` of `whole` as a whole percent, rounded down so 100 means nothing is left; None when
/// `whole` is 0.
pub fn share(part: u32, whole: u32) -> Option<u32> {
    (whole > 0).then(|| part * 100 / whole)
}

/// Delivered of committed rows as a whole percent, for a bar's fill only (the words are always
/// the counts); None with no window or nothing committed.
pub fn window_share(c: &Card) -> Option<u32> {
    c.window
        .as_ref()
        .and_then(|w| share(w.delivered, w.committed))
}

/// The window's score: `1/84`, delivered of committed rows.
fn score(w: &Window) -> String {
    format!("{}/{}", w.delivered, w.committed)
}

/// A running sprint in words, `v0.5.4 6/15 due 11-19, locked 18:05`; None when no sprint lock
/// holds the open window. The projects chip counts and lists these. A lock past its cut still
/// runs until the cut rolls the version, which opens the next window unlocked: that sprint is
/// late, and its card's state says so.
pub fn sprint_says(c: &Card) -> Option<String> {
    let w = c.window.as_ref()?;
    let at = w.locked.as_deref()?;
    let hm = at.split_once('T').map_or(at, |(_, t)| t);
    Some(format!("{} {}, locked {hm}", w.version, window_short(c)))
}

/// The window in one short cell: `1/84 due 11-22`, `1/84` with no due day, or `no window`.
pub fn window_short(c: &Card) -> String {
    let mut s = window_cell(c);
    if let Some(d) = c.window.as_ref().and_then(|w| w.due.as_ref()) {
        s += &format!(" due {}", crate::text::short_day(d));
    }
    s
}

/// The window's score as a table cell: `1/84`, or `no window`.
pub fn window_cell(c: &Card) -> String {
    c.window
        .as_ref()
        .map_or_else(|| NO_WINDOW.to_string(), score)
}

/// The days to the window's due day as a table cell: `4d`, `today`, `3d over`, or `-` with no
/// window or no due day.
pub fn due_cell(c: &Card) -> String {
    match c.window.as_ref().and_then(|w| w.days_left) {
        None => "-".to_string(),
        Some(0) => "today".to_string(),
        Some(n) if n > 0 => format!("{n}d"),
        Some(n) => format!("{}d over", -n),
    }
}

/// The window in words: `1/84 rows, due 11-22 (4 days left), 2 interrupts`, `(due today)`,
/// `(3 days over)`, or `no window`.
pub fn window_words(c: &Card) -> String {
    let Some(w) = &c.window else {
        return NO_WINDOW.to_string();
    };
    let days = |n: i64| agent_core::fmt::counted(n as usize, "day");
    let mut s = format!("{} rows", score(w));
    match (&w.due, w.days_left) {
        (Some(d), Some(n)) => {
            s += &format!(", due {}", crate::text::short_day(d));
            s += &match n {
                0 => " (due today)".to_string(),
                n if n > 0 => format!(" ({} left)", days(n)),
                n => format!(" ({} over)", days(-n)),
            };
        }
        _ => s += ", no due day",
    }
    if w.interrupted > 0 {
        let n = i64::from(w.interrupted);
        s += &format!(", {}", agent_core::fmt::counted(n as usize, "interrupt"));
    }
    s
}

/// The card's target against its ETA: `target v0.3.0 by 12-15: on track (ETA ~12-01)`,
/// `... late 9 days (ETA ~12-24)`, `... never at this rate`, or `no target`.
pub fn on_time_words(c: &Card) -> String {
    let Some(o) = &c.on_time else {
        return "no target".to_string();
    };
    let eta = o.eta_on.as_deref().map_or_else(String::new, |e| {
        format!(" (ETA ~{})", crate::text::short_day(e))
    });
    let verdict = match &*o.state {
        "late" => format!(
            "late {}{eta}",
            agent_core::fmt::counted(o.late_days as usize, "day")
        ),
        "on track" => format!("on track{eta}"),
        NEVER => NEVER.to_string(),
        _ => "ETA unread (notes sent no target_work; rebuild notes)".to_string(),
    };
    format!(
        "target {} by {}: {verdict}",
        o.version,
        crate::text::short_day(&o.target_on)
    )
}

/// `s`'s target against the day the work through it closes at the net rate, from `today`; None
/// when no target is set.
pub fn on_time(s: &Stats, today: chrono::NaiveDate) -> Option<OnTime> {
    let version = s.target_version.clone()?;
    let on = chrono::NaiveDate::parse_from_str(s.target_on.as_deref()?, "%Y-%m-%d").ok()?;
    let mut o = OnTime {
        version,
        target_on: on.to_string(),
        state: "unread".into(),
        ..OnTime::default()
    };
    let Some(w) = s.target_work else {
        return Some(o);
    };
    let eta = net_eta(w.open_weight, w.closed_weight_28d, w.filed_weight_28d)
        .map(|d| today + chrono::Days::new(u64::from(d)));
    o.late_days = eta.map_or(0, |e| (e - on).num_days().max(0));
    o.eta_on = eta.map(|e| e.to_string());
    o.room_weight = net_room(&w, (on - today).num_days());
    o.state = match eta {
        None => NEVER,
        Some(_) if o.late_days > 0 => "late",
        Some(_) => "on track",
    }
    .into();
    Some(o)
}

/// The open feature epics grouped by the version they are aimed at, earliest first. An epic
/// that spans releases (no version) or is standing upkeep is in none.
pub fn version_epics(epics: &[EpicRollup]) -> Vec<VersionEpics> {
    let mut out: Vec<VersionEpics> = Vec::new();
    for e in epics
        .iter()
        .filter(|e| !e.version.is_empty() && !crate::page::standing(e.title.full(), &e.system))
    {
        let i = match out.iter().position(|v| v.version == e.version) {
            Some(i) => i,
            None => {
                out.push(VersionEpics {
                    version: e.version.clone(),
                    ..VersionEpics::default()
                });
                out.len() - 1
            }
        };
        let v = &mut out[i];
        v.epics += 1;
        v.done_weight += e.done_weight;
        v.total_weight += e.done_weight + e.open_weight;
    }
    out.sort_by_key(|v| crate::tasks::release_order(&v.version));
    out
}

/// One version's epic line: `v0.3.0: 2 open epics, 5 of 20 points done`.
pub fn version_words(v: &VersionEpics) -> String {
    format!(
        "{}: {} open {}, {} of {} points done",
        v.version,
        v.epics,
        agent_core::fmt::noun(v.epics as usize, "epic", "epics"),
        v.done_weight,
        v.total_weight
    )
}

/// Days to close `open` weight at the net rate, weight closed minus weight filed per 28 days,
/// rounded up: 0 when nothing is open, None when the net rate is at or below zero ([`NEVER`]),
/// so a version filled as fast as it empties never reads as closing.
fn net_eta(open: u32, closed_28d: u32, filed_28d: u32) -> Option<u32> {
    if open == 0 {
        return Some(0);
    }
    Some(days_at(open, net_rate(closed_28d, filed_28d)?))
}

/// The net weight rate, weight closed minus weight filed per 28 days; None at or below zero. The
/// one arithmetic the version ETA ([`net_eta`]) and its room ([`net_room`]) apply to the target's
/// work, and the row forecast ([`forecast`]) and the project state ([`state`]) to the project's
/// [`Progress`], so a project filing as fast as it closes reads never on each of them.
fn net_rate(closed_28d: u32, filed_28d: u32) -> Option<u32> {
    closed_28d.checked_sub(filed_28d).filter(|n| *n > 0)
}

/// The weight the net rate closes in `days_left` days (none when past), less what `w` already
/// has open, rounded down; None when the net rate is at or below zero, as [`net_eta`] reads it.
fn net_room(w: &TargetWork, days_left: i64) -> Option<i64> {
    let net = net_rate(w.closed_weight_28d, w.filed_weight_28d)?;
    Some(i64::from(net) * days_left.max(0) / 28 - i64::from(w.open_weight))
}

/// Days to close `weight` at `rate` weight per 28 days, rounded up. `rate` is above 0.
fn days_at(weight: u32, rate: u32) -> u32 {
    (weight * 28).div_ceil(rate)
}

/// Put a forecast day on each open leaf row of the projects `stats` covers: the day it should
/// close at the project's net weight rate ([`net_rate`] over its [`Progress`]), after every row
/// ranked ahead of it, in the sheet's order (section, then rank): the weight ahead and its own,
/// times 28, over the net rate, rounded up, in days from `today`. An epic or a row another row
/// names in `#of/` weighs what its children weigh, so it adds nothing and gets no day. A
/// project whose net rate is at or below zero gets no day, never a guess.
pub fn forecast(feed: &mut Feed, stats: &[Stats], today: chrono::NaiveDate) {
    let parents: std::collections::HashSet<String> =
        feed.rows.iter().filter_map(|r| r.parent.clone()).collect();
    let mut order: Vec<usize> = (0..feed.rows.len()).collect();
    order.sort_by_key(|&i| {
        let r = &feed.rows[i];
        (crate::tasks::section_order(r.section.as_deref()), r.rank)
    });
    let mut ahead: HashMap<(String, String), u32> = HashMap::new();
    for i in order {
        let r = &mut feed.rows[i];
        r.forecast = None;
        let leaf = matches!(
            r.section.as_deref(),
            Some("now" | "next" | "board" | "backlog")
        ) && r.id.as_ref().is_none_or(|id| !parents.contains(id));
        let Some(project) = r.project.clone().filter(|_| leaf) else {
            continue;
        };
        let Some(rate) = stats
            .iter()
            .find(|s| s.name == project && s.profile == r.profile)
            .and_then(|s| net_rate(s.progress.closed_weight_28d, s.progress.filed_weight_28d))
        else {
            continue;
        };
        let sum = ahead.entry((r.profile.clone(), project)).or_default();
        *sum += r.weight.max(1);
        let days = days_at(*sum, rate);
        r.forecast = Some((today + chrono::Days::new(u64::from(days))).to_string());
    }
}

/// The lab project an item belongs to, by the rules in the module doc.
fn owner(i: &Item, labs: &[&str]) -> Option<String> {
    let row = i.row.as_deref().and_then(|r| r.split(':').next());
    [row, Some(i.project.as_str())]
        .into_iter()
        .flatten()
        .find(|p| labs.contains(p))
        .map(String::from)
}

/// A minute count at a glance, `agent_core::fmt::age`'s words: what the `oldest` column prints.
pub fn wait_word(min: Option<i64>) -> String {
    min.map_or_else(|| "-".to_string(), |m| agent_core::fmt::age(m * 60))
}

/// A running item no card owns, as the unlinked list words it: its project and whole title.
fn unlinked(r: &Running) -> String {
    format!("{}: {}", r.project, r.title.full())
}

/// The cards, in flight first (running, then waiting), then by closes in 7 days, then name.
/// `now` dates the queue's waits and its done-today count.
pub fn build(
    stats: &[Stats],
    feed: Option<&Feed>,
    state: &Value,
    queue: Option<&Queue>,
    now: chrono::DateTime<chrono::Utc>,
) -> Projects {
    let mut out = Projects::default();
    let labs: Vec<&str> = stats.iter().map(|s| s.name.as_str()).collect();
    let today = now.with_timezone(&chrono::Local).date_naive();
    let mut cards: Vec<Card> = stats.iter().map(|s| Card::from_stats(s, today)).collect();
    let at = |cards: &mut Vec<Card>, name: &str| cards.iter().position(|c| c.name == name);
    if let Some(f) = feed {
        for p in &f.projects {
            if let Some(c) = cards
                .iter_mut()
                .find(|c| c.name == p.project && c.profile == p.profile)
            {
                c.inbox = p.inbox;
                c.agent_tiers = Some(p.agent_tiers());
            }
        }
        for r in &f.rows {
            let Some(p) = r.project.as_deref() else {
                continue;
            };
            let Some(c) = cards
                .iter_mut()
                .find(|c| c.name == p && c.profile == r.profile)
            else {
                continue;
            };
            c.requested += usize::from(r.requested);
            // DOING and HOT count the rows OPEN counts: the open version's, in the human and
            // agent lanes (nothing aimed at a later release), not yet done.
            let counted = r.state != "done" && (r.version.is_none() || r.version == c.version);
            if counted {
                c.doing += usize::from(r.doing());
                c.hot += usize::from(r.hot());
            }
        }
    }
    if let Some(q) = queue {
        out.errors.extend(q.errors.iter().cloned());
        let by_slug: HashMap<&str, &Item> = q.items.iter().map(|i| (i.slug.as_str(), i)).collect();
        for r in home::running(state, q, feed) {
            let item = by_slug[r.slug.as_str()];
            match owner(item, &labs).and_then(|o| at(&mut cards, &o)) {
                Some(k) => cards[k].running.push(r),
                None => out.unlinked.push(unlinked(&r)),
            }
        }
        let midnight = crate::text::local_day_start(now.timestamp());
        let mut closed: HashMap<usize, Vec<&Item>> = HashMap::new();
        for i in q.items.iter().filter(|i| i.state == State::Done) {
            if let Some(k) = owner(i, &labs).and_then(|o| at(&mut cards, &o)) {
                closed.entry(k).or_default().push(i);
            }
        }
        for (k, items) in closed {
            cards[k].today = crate::queue::done_today(items, midnight);
        }
        for i in q
            .items
            .iter()
            .filter(|i| matches!(i.state, State::Waiting | State::Queued))
        {
            match owner(i, &labs).and_then(|o| at(&mut cards, &o)) {
                Some(k) if i.state == State::Waiting => cards[k].waiting += 1,
                Some(k) => {
                    let c = &mut cards[k];
                    c.queued += 1;
                    if let Some(m) = i.ready_min(now) {
                        c.oldest_ready_min = Some(c.oldest_ready_min.map_or(m, |o| o.max(m)));
                    }
                }
                None => out.unlinked.push(format!("{}: {}", i.project, i.title())),
            }
        }
    }
    // The rule counts what is in flight, so an unread queue states no card (each surface draws
    // `-`) rather than calling an active project idle.
    let queue_read = queue.is_some_and(|q| q.errors.is_empty());
    for c in &mut cards {
        c.state = if queue_read {
            self::state(c, today).into()
        } else {
            "".into()
        };
    }
    cards.sort_by(|a, b| {
        (b.running.len(), b.waiting, b.progress.closed_7d)
            .cmp(&(a.running.len(), a.waiting, a.progress.closed_7d))
            .then_with(|| a.name.cmp(&b.name))
    });
    out.cards = cards;
    out.set_board(feed.and_then(|f| f.totals.clone()));
    out
}

/// A card's one-line progress, the same words on both surfaces, every number named:
/// `v0.0.1 window 1/84 rows, due 11-22 (4 days left), closed 103 in 7d, 239 in 28d; no target`.
/// With no window it says `no window`, and the last cut's score when there was one. It is a
/// sub, so it holds the sub role's cap: the last cut's line is the part cut (with a "..."), so
/// the closed counts and the on-time verdict always show.
pub fn summary(c: &Card) -> String {
    let p = &c.progress;
    let cap = crate::display::Role::Sub.caps().chars;
    let mut s = c.version.clone().unwrap_or_else(|| "no version".into());
    let tail = format!(
        ", closed {} in 7d, {} in 28d; {}",
        p.closed_7d,
        p.closed_28d,
        on_time_words(c)
    );
    if c.window.is_some() {
        s += &format!(" window {}", window_words(c));
    } else {
        s += &format!(" {NO_WINDOW}");
        if let Some(l) = &c.last_window {
            let head = format!(" (last {}: ", l.version);
            let room = cap.saturating_sub(
                s.chars().count() + head.chars().count() + tail.chars().count() + 1,
            );
            // Too little room for words worth reading: leave the last cut out.
            if room >= 12 {
                s += &format!("{head}{})", crate::text::cap(&l.line, room));
            }
        }
    }
    crate::text::cap(&(s + &tail), cap)
}

/// The card's queue in one line, at the head of `counts`: `1 running, 0 waiting, 2 queued`.
fn queue(c: &Card) -> String {
    format!(
        "{} running, {} waiting, {} queued",
        c.running.len(),
        c.waiting,
        c.queued
    )
}

/// What a running item under no epic counts as in [`running_areas`].
pub const NO_EPIC: &str = "no epic";

/// The card's running items counted by their epic's system (`Running::area`), most first, ties
/// by name, and the items under no epic last as [`NO_EPIC`]: `running_areas` in `--json`, the
/// categories the projects chip lists under each project.
pub fn running_areas(c: &Card) -> Vec<(String, usize)> {
    let mut by: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    let mut none = 0;
    for r in &c.running {
        match r.area.as_deref() {
            Some(a) => *by.entry(a).or_default() += 1,
            None => none += 1,
        }
    }
    let mut v: Vec<(String, usize)> = by.into_iter().map(|(a, n)| (a.to_string(), n)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    if none > 0 {
        v.push((NO_EPIC.to_string(), none));
    }
    v
}

/// The card's In flight as a linked count: how many items run, and the Flow tab filtered to
/// this project, where the Running table is the one full home of them (docs/dashboards.md
/// rule 2). The page's own counts line (`counts`) stays beside it.
pub fn flight_line(c: &Card) -> crate::count_line::CountLine {
    use crate::links::{Kind, Link};
    let n = c.running.len();
    crate::count_line::CountLine::new(
        format!("In flight: {n} running -> Flow (project:{})", c.name),
        n,
        crate::vocab::Level::Neutral,
        Link::to(Kind::ProjectQueue, &c.name),
    )
}

/// The opened card's In flight counts: the queue, then rows #requested and the inbox, then its
/// agent board and feature epic counts once the feed joined in.
pub fn counts(c: &Card) -> String {
    let mut s = format!(
        "{}; {} rows #requested, {} in the inbox",
        queue(c),
        c.requested,
        c.inbox
    );
    if let Some(w) = c.agent_tiers.as_ref().and_then(|t| t.words.as_deref()) {
        s += &format!("; {w}");
    }
    s
}

/// The fleet state file as JSON, `Null` when unreadable: what `build` reads beside the stats.
pub fn fleet_state() -> Value {
    std::fs::read_to_string(crate::boards::fleet_state())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

/// The whole join every surface reads: `notes projects --stats --json`, the inbox feed, fleet
/// state and the queue, built into cards. agent-web's `/api/projects` and `hub projects --json`
/// both call this, so the chip, the phone, the web tab and the TUI agree.
pub fn gather() -> Projects {
    let runner = crate::session_actions::System;
    // The cards join only the queue's items, so its stats (about 0.9 s) are not read, and the
    // three reads run at once: the anchor's Stop hook waits on this (regen-anchor.sh).
    let (gathered, feed) = std::thread::scope(|s| {
        let feed = s.spawn(|| crate::tasks::feed(&runner).ok());
        let gathered = gather_read(&runner);
        (
            gathered,
            feed.join().unwrap_or_else(|p| std::panic::resume_unwind(p)),
        )
    });
    gathered(feed.as_ref())
}

/// As `gather`, over a board feed the caller keeps (agent-web's, read on its own bound), so the
/// cards add no `notes board` read of their own.
pub fn gather_with(feed: Option<&crate::tasks::Feed>) -> Projects {
    gather_read(&crate::session_actions::System)(feed)
}

/// The queue items and project stats, read at once, and the build that joins a feed onto them.
fn gather_read<R: Runner + Sync>(
    runner: &R,
) -> impl FnOnce(Option<&crate::tasks::Feed>) -> Projects {
    let state = fleet_state();
    let (items, stats) = std::thread::scope(|s| {
        let items = s.spawn(|| crate::queue::list(runner, "all"));
        let stats = stats(runner);
        (
            items
                .join()
                .unwrap_or_else(|p| std::panic::resume_unwind(p)),
            stats,
        )
    });
    let queue = Queue::from_reads(items, Ok(Default::default()));
    move |feed| match stats {
        Ok(stats) => {
            let flows = board_flow(&crate::boards::daylog_dir());
            let mut p = build_with_flow(
                &stats,
                feed,
                &state,
                Some(&queue),
                &flows,
                chrono::Utc::now(),
            );
            p.set_backlog(crate::pipeline::read().ok().flatten().as_ref());
            p
        }
        Err(e) => Projects {
            errors: vec![e],
            ..Default::default()
        },
    }
}

/// The 7-day board flow ending today from the day-log records in `daylog`
/// (`boards::daylog_dir`): one read per projects load, never per draw.
pub fn board_flow(daylog: &std::path::Path) -> crate::board_flow::Flows {
    crate::board_flow::read(daylog, chrono::Local::now().date_naive())
}

/// The cards ([`build`]) with the board's 7-day flow joined, which the Projects card's Growing
/// part and the net7d cell read: `gather` and the hub's `App::cards` both build through this.
pub fn build_with_flow(
    stats: &[Stats],
    feed: Option<&Feed>,
    state: &Value,
    queue: Option<&Queue>,
    flows: &crate::board_flow::Flows,
    now: chrono::DateTime<chrono::Utc>,
) -> Projects {
    let mut p = build(stats, feed, state, queue, now);
    attach_board_flow(&mut p, flows);
    p
}

/// Join the 7-day board flow onto the cards and the fleet.
fn attach_board_flow(p: &mut Projects, flows: &crate::board_flow::Flows) {
    p.board_7d = flows.fleet;
    for c in &mut p.cards {
        c.board_7d = flows.of(&c.name);
    }
}

/// The `net7d` cell: points filed minus done minus dropped over 7 days, signed (`+120`, `-900`,
/// `0`), or `-` when no day-log record carries points.
pub fn net_cell(c: &Card) -> String {
    c.board_7d.map_or("-".into(), |b| match b.net {
        0 => "0".into(),
        n => format!("{n:+}"),
    })
}

/// The cards as JSON, each with its `summary` line, `in_flight` and `pace`, so a reader prints
/// the same words the TUI does and computes nothing, and `figures`, the Projects card's whole
/// numbers by name (`widget_doc::figures`, absent with any read error), the counts the waybar
/// projects chip shows.
/// The lengths a surface offers a focus besides notes' own default (no `--hours`), which is
/// notes' alone, as its cap is: notes refuses what it does not take.
pub const FOCUS_HOURS: [u32; 3] = [2, 8, 24];

/// The Focus strip over every card, never a view's: the projects on focus now with when each
/// ends, the line that names them, and every project a focus may be set on (one on focus again
/// re-sets its end, which is how a focus is extended).
pub fn focus_json(cards: &[Card]) -> Value {
    let on: Vec<&Card> = cards.iter().filter(|c| c.prio == "focus").collect();
    // `YYYY-MM-DD HH:MM +ZZZZ` as `MM-DD HH:MM`: a focus lasts at most a day, and the stamp
    // is in the zone of the host that served it.
    let ends = |c: &Card| {
        c.focus_until
            .as_deref()
            .map(|u| u.get(5..16).unwrap_or(u).to_string())
            .unwrap_or_default()
    };
    let says = if on.is_empty() {
        "No project is on focus, so none runs sprints.".to_string()
    } else {
        let named: Vec<String> = on
            .iter()
            .map(|c| {
                format!("{} until {}", c.name, ends(c))
                    .trim_end_matches(" until ")
                    .to_string()
            })
            .collect();
        format!(
            "On focus: {}. Its release windows run as sprints until its end.",
            named.join(", ")
        )
    };
    let who =
        |c: &Card| serde_json::json!({"profile": c.profile, "name": c.name, "until": ends(c)});
    serde_json::json!({
        "says": says,
        "on": on.iter().map(|c| who(c)).collect::<Vec<_>>(),
        "all": cards.iter().map(who).collect::<Vec<_>>(),
        "hours": FOCUS_HOURS,
    })
}

pub fn to_json(p: &Projects) -> Value {
    let mut v = serde_json::to_value(p).unwrap_or_default();
    v["figures"] = serde_json::json!(crate::widget_doc::figures(&[crate::cards::projects(p)]));
    if let Some(cards) = v["cards"].as_array_mut() {
        for (j, c) in cards.iter_mut().zip(&p.cards) {
            j["state_level"] = serde_json::to_value(state_level(&c.state)).unwrap_or_default();
            j["state_says"] = state_says(c).into();
            j["summary"] = summary(c).into();
            j["window_says"] = window_short(c).into();
            j["sprint_says"] = sprint_says(c).into();
            j["window_cell"] = window_cell(c).into();
            j["window_share"] = window_share(c).into();
            j["due_cell"] = due_cell(c).into();
            j["counts"] = counts(c).into();
            j["version_lines"] = c.versions.iter().map(version_words).collect();
            j["in_flight"] = c.in_flight().into();
            j["net7d_cell"] = net_cell(c).into();
            j["growing"] = c.growing().into();
            j["pace"] = c.pace().into();
            j["oldest"] = wait_word(c.oldest_ready_min).into();
            j["flight"] = serde_json::to_value(flight_line(c)).unwrap_or_default();
            j["running_areas"] = running_areas(c)
                .into_iter()
                .map(|(area, n)| serde_json::json!({"area": area, "n": n}))
                .collect();
        }
    }
    v
}

#[cfg(test)]
mod tests;
