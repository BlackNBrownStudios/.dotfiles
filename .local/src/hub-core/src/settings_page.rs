//! The Settings tab's page: every registry setting, grouped, with the value in force, its default,
//! where it came from (the schedule row that holds it: who set it, until when), whether a standing
//! override has outlived `stale_days`, and the bounds a typed editor needs; and a key's history,
//! or the newest changes of every key. Both come from the `settings` CLI (`settings --json`,
//! `settings history [KEY] --json`), the same
//! read `settings_get` answers from, so the page shows the value the readers act on. The writers
//! are `settings::set` and `settings::end`; this module only words what to draw, once for agent-web
//! and the hub TUI.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::display::Shown;
use crate::projects::Stats;
use crate::session_actions::{argv as argv_of, Runner};
use crate::settings::{at, source_text, text, Row, Setting, Settings};

/// The page's sections, in the order they are drawn: `(id, heading, registry groups)`. A section is
/// the system its settings belong to, not the first word of a key, so Settings' Fleet reads as a
/// handful of systems rather than one heading per key prefix (2026-12-08, the human: "seems like
/// giant list"). A group listed nowhere is its own section, its id with a capital, after these;
/// the locked rows are one section whatever their group's.
pub const SECTIONS: &[(&str, &str, &[&str])] = &[
    ("human", "Human in loop", &["human"]),
    ("capacity", "Capacity", &["pace", "source", "gh"]),
    ("runners", "Runners", &["runner"]),
    ("hooks", "Hooks", &["hook"]),
    (
        "sessions",
        "Sessions and landing",
        &[
            "session", "land", "workers", "propose", "notify", "settings",
        ],
    ),
    ("models", "Models and CI", &["model", "ci"]),
    ("kpi", "KPI bars", &["kpi"]),
    ("queue", "Queue", &["queue"]),
    ("dispatch", "Dispatch", &["dispatch"]),
    ("classes", "Class mix", &["classes"]),
    ("kinds", "Row kinds", &["kinds"]),
    // `locked` is no registry group: every locked row comes here, whatever its key's
    ("locked", "Locked", &["locked"]),
];

/// The registry groups Flow's intake link draws (the queue settings). agent-web and hub-tui both
/// read it from `Group::inner`.
pub const INTAKE_GROUPS: &[&str] = &["queue"];

/// The registry groups Flow's dispatch link draws: what fleet-dispatch reads to pick and start a row
/// (2026-12-07, the human: dispatch's controls go where intake's went). Every other group is
/// Settings' Fleet.
pub const DISPATCH_GROUPS: &[&str] = &["dispatch", "classes", "kinds"];

/// The sections Settings' Bars inner tab draws: the scorecard's bars, targets the work is held to
/// rather than controls the fleet runs on, so they no longer fill half of Fleet.
pub const BARS_GROUPS: &[&str] = &["kpi"];

/// One entry of a setting's schedule, worded: the value, when it runs, who set it and its state.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    pub value: String,
    /// `Mon 14:02`, or `-` for the default.
    pub from: String,
    /// `Tue 22:00`, or `-` for a standing value and the default.
    pub until: String,
    /// `agent-web`, `hand` or `config file`.
    pub by: String,
    /// `In force`, `Upcoming`, `Shadowed` (a standing value under a window) or `Default`.
    pub state: Cow<'static, str>,
    /// What `end` takes: the window's start. None for a standing value or the default.
    pub start: Option<i64>,
    /// The row can be ended: a window, or a standing override.
    pub can_end: bool,
}

/// One setting as the page draws and edits it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub key: String,
    /// The registry label, else the key's own name.
    pub label: String,
    /// `int`, `float`, `bool`, `enum` or `list`: which editor the page draws; `locked` draws none.
    pub kind: String,
    /// The value in force, typed (null when unreadable), for an editor's start value.
    pub value: Value,
    pub value_text: String,
    pub default: Value,
    pub default_text: String,
    /// `default`, `override`, `window`, `unreadable` or `locked`.
    pub source: Cow<'static, str>,
    /// `default`, `override` or `window to Tue 22:00`.
    pub source_text: String,
    /// When the window in force ends.
    pub until: Option<i64>,
    /// Who set the value in force (`agent-web`, `hand`), or `-` for the default.
    pub by: String,
    /// When the standing override was set or the window began, `-` for the default.
    pub since: String,
    /// `since` as the epoch second it names, which the Fleet table sorts by; None for the default.
    pub since_at: Option<i64>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub values: Vec<String>,
    /// `0 to 1000`, `true, false` or the allowed values; empty when the registry gives none.
    pub range: String,
    pub description: String,
    /// The longer text behind the one-line description; empty when the registry gives none.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub detail: Shown,
    /// The human's dated reason for its default, from its conf (`settings why`); empty when none.
    pub why: String,
    pub reader: String,
    pub scope: String,
    /// Who may set it: `human` or `any`; empty on a locked row.
    pub who: String,
    /// The `rules.jsonl` id behind its `who`, or behind the lock.
    pub rule: String,
    /// A locked row's (kind `locked`, a safety switch set by no one): the file a PR changes, and why.
    pub file: String,
    pub reason: String,
    /// `ok`, `warn` (a stale override) or `bad` (a row the CLI cannot read).
    pub level: Cow<'static, str>,
    /// Why the level is not `ok`, with the command that clears it.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub note: Shown,
    pub overridden: bool,
    /// A standing override older than the CLI's `stale_days`.
    pub stale: bool,
    /// Every override and window not ended, then the default.
    pub schedule: Vec<Schedule>,
}

/// One section of the page ([`SECTIONS`]) and its settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    #[serde(deserialize_with = "crate::display::read::name")]
    pub title: Shown,
    pub items: Vec<Item>,
    /// Where it is drawn: `intake` (`INTAKE_GROUPS`) or `dispatch` (`DISPATCH_GROUPS`), each a Flow
    /// link's panel, `bars` (`BARS_GROUPS`), Settings' Bars, or `fleet`, Settings' Fleet.
    pub inner: Cow<'static, str>,
    /// The Runners section's runners ([`runners_of`]), one row each; empty on every other section.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runners: Vec<RunnerRow>,
}

/// One runner on Settings' Runners section: a surface draws it as one row, its switch and call
/// budget inline and every key when the row opens. It names keys of the section's `items`, so each
/// value has one copy.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RunnerRow {
    pub id: String,
    /// `runner.<id>.ENABLED`, when the registry has it.
    pub on: Option<String>,
    /// `runner.<id>.BUDGET_CALL_USD`, when the registry has it.
    pub budget: Option<String>,
    /// Every key of the runner in the registry's order, the two above included.
    pub keys: Vec<String>,
}

/// The section whose rows [`runners_of`] folds, one row per runner.
pub const RUNNERS_SECTION: &str = "runners";

/// One row per runner of `runner.<id>.<NAME>` items, in the order each runner first comes; an item
/// with no runner id is left out.
pub fn runners_of(items: &[Item]) -> Vec<RunnerRow> {
    let mut rows: Vec<RunnerRow> = vec![];
    for it in items {
        let mut parts = it.key.splitn(3, '.');
        let (Some("runner"), Some(id), Some(name)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let at = match rows.iter().position(|r| r.id == id) {
            Some(at) => at,
            None => {
                rows.push(RunnerRow {
                    id: id.to_string(),
                    ..RunnerRow::default()
                });
                rows.len() - 1
            }
        };
        let r = &mut rows[at];
        match name {
            "ENABLED" => r.on = Some(it.key.clone()),
            "BUDGET_CALL_USD" => r.budget = Some(it.key.clone()),
            _ => {}
        }
        r.keys.push(it.key.clone());
    }
    rows
}

/// The counts above the table.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tally {
    pub total: usize,
    /// Settings whose value in force is an override or a window.
    pub overridden: usize,
    /// Windows not ended (in force or ahead).
    pub windows: usize,
    /// The soonest end of a window in force, and its words.
    pub next_end: Option<i64>,
    pub next_end_text: String,
    pub stale: usize,
    pub unreadable: usize,
    pub stale_days: Option<u32>,
    pub window_max_days: Option<u32>,
}

/// One project's switches, as its page's tags set them (`notes projects --stats --json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectRow {
    pub profile: String,
    pub name: String,
    pub stage: String,
    /// `paused` or `open`.
    pub intake: Cow<'static, str>,
    /// `on` or `off`: inbox-triage leaves an off project's inbox lines waiting.
    pub inbox: Cow<'static, str>,
    /// One of `projects::dispatch_words`: dispatch starts none of an off project's rows, only the
    /// core rows of a core project, and a backfill project's only once no other board has a row
    /// that qualifies.
    pub dispatch: Cow<'static, str>,
    /// The most of the starts dispatch gives it, in percent; none with no cap.
    pub share: Option<u32>,
    /// `focus` while the page carries a live `#prio/focus`, else `normal`.
    pub prio: Cow<'static, str>,
    /// When the focus ends (`MM-DD HH:MM`), while `prio` is focus.
    pub focus_until: String,
    /// Its open rows (`progress.open`), what a project dispatch leaves waiting has queued up.
    pub open: u32,
}

impl ProjectRow {
    /// `profile/name`, as a table names the project.
    pub fn label(&self) -> String {
        format!("{}/{}", self.profile, self.name)
    }
}

/// Flow's dispatch panel's project table (was Settings' Projects inner tab): a per-project switch table. Its own `error`, so a failed stats read leaves
/// the registry settings drawn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ProjectsGroup {
    pub error: Option<String>,
    pub rows: Vec<ProjectRow>,
    /// The lengths a focus may be set for besides notes' default, in hours.
    pub focus_hours: Vec<u32>,
}

/// What the tab draws; `error` says so when `settings` could not be read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub error: Option<String>,
    pub tally: Tally,
    pub groups: Vec<Group>,
    pub projects: ProjectsGroup,
}

/// A registry group's section: its id, heading and place in [`SECTIONS`]; a group listed nowhere
/// is its own, its id with a capital, after every listed one.
fn section(group: &str) -> (String, String, usize) {
    SECTIONS
        .iter()
        .enumerate()
        .find(|(_, (_, _, groups))| groups.contains(&group))
        .map_or_else(
            || {
                let mut c = group.chars();
                let title = c
                    .next()
                    .map_or(String::new(), |f| f.to_uppercase().chain(c).collect());
                (group.to_string(), title, SECTIONS.len())
            },
            |(at, (id, title, _))| ((*id).to_string(), (*title).to_string(), at),
        )
}

/// Where a group's rows sit within its section: in the order the section lists its groups.
fn rank_in(section: &str, group: &str) -> usize {
    SECTIONS
        .iter()
        .find(|(id, _, _)| *id == section)
        .and_then(|(_, _, groups)| groups.iter().position(|g| *g == group))
        .unwrap_or(0)
}

/// The range a set of `k` takes.
fn range(k: &Setting) -> String {
    let n = |v: Option<f64>| v.map_or("any".into(), |v| format!("{v}"));
    match k.kind.as_str() {
        "int" | "float" if k.min.is_some() || k.max.is_some() => {
            format!("{} to {}", n(k.min), n(k.max))
        }
        "bool" => "true, false".into(),
        "enum" | "list" => k.values.clone().unwrap_or_default().join(", "),
        "locked" => format!("PR to {}", k.file.as_deref().unwrap_or("its file")),
        _ => String::new(),
    }
}

fn schedule(s: &Settings, k: &Setting) -> Vec<Schedule> {
    let mut rows: Vec<Schedule> = s
        .schedule
        .iter()
        .filter(|r| r.key == k.key)
        .map(|r| Schedule {
            value: text(&r.value),
            from: r.from.map_or("-".into(), at),
            until: r.until.map_or("-".into(), at),
            by: r.by.clone(),
            state: match r.state.as_str() {
                "upcoming" => "Upcoming",
                "shadowed" => "Shadowed",
                _ => "In force",
            }
            .into(),
            start: r.until.and(r.from),
            can_end: true,
        })
        .collect();
    rows.push(Schedule {
        value: text(&k.default),
        from: "-".into(),
        until: "-".into(),
        by: "config file".into(),
        state: if k.source == "default" {
            "In force".into()
        } else {
            "Default".into()
        },
        start: None,
        can_end: false,
    });
    rows
}

/// The row that holds the value in force: the window now running, else the standing override.
fn holder<'a>(s: &'a Settings, k: &Setting) -> Option<&'a Row> {
    let mine = || s.schedule.iter().filter(|r| r.key == k.key);
    match k.source.as_str() {
        "window" => mine().find(|r| r.until.is_some() && r.state == "in_force"),
        "override" => mine().find(|r| r.until.is_none()),
        _ => None,
    }
}

/// The row's level and its note: a bad row stops its readers, a standing override long in force is a
/// second default.
fn health(s: &Settings, k: &Setting, unreadable: bool, stale: bool) -> (&'static str, String) {
    if unreadable {
        (
            "bad",
            format!(
                "unreadable: a bad row stops its readers; settings end {} drops it",
                k.key
            ),
        )
    } else if stale {
        let since = s
            .schedule
            .iter()
            .find(|r| r.key == k.key && r.until.is_none())
            .and_then(|r| r.from)
            .map_or("-".into(), at);
        (
            "warn",
            format!(
                "a standing override since {since} is a second default: settings promote {key} makes it the default, settings end {key} drops it",
                key = k.key
            ),
        )
    } else {
        ("ok", String::new())
    }
}

/// The source the page shows: an unreadable row's is "unreadable" (a locked row is never one).
fn source_of(k: &Setting, unreadable: bool) -> &'static str {
    if unreadable {
        return "unreadable";
    }
    match k.source.as_str() {
        "window" => "window",
        "override" => "override",
        "locked" => "locked",
        _ => "default",
    }
}

fn item(s: &Settings, k: &Setting) -> Item {
    let held = holder(s, k);
    let locked = k.locked();
    let unreadable =
        !locked && (matches!(k.source.as_str(), "" | "malformed") || k.value.is_null());
    let stale = s.stale_days.is_some_and(|d| {
        s.schedule.iter().any(|r| {
            r.key == k.key
                && r.until.is_none()
                && r.from.is_some_and(|f| f < s.now - i64::from(d) * 86_400)
        })
    });
    let (level, note) = health(s, k, unreadable, stale);
    Item {
        key: k.key.clone(),
        label: k.label.clone().unwrap_or_else(|| {
            k.key
                .split_once('.')
                .map_or(k.key.clone(), |(_, n)| n.to_string())
        }),
        kind: k.kind.clone(),
        value: k.value.clone(),
        value_text: text(&k.value),
        default: k.default.clone(),
        default_text: text(&k.default),
        source: source_of(k, unreadable).into(),
        source_text: source_text(k),
        until: k.until,
        by: held.map_or("-".into(), |r| r.by.clone()),
        since: held.and_then(|r| r.from).map_or("-".into(), at),
        since_at: held.and_then(|r| r.from),
        min: k.min,
        max: k.max,
        values: k.values.clone().unwrap_or_default(),
        range: range(k),
        description: k.description.clone().unwrap_or_default(),
        detail: k.detail.clone().unwrap_or_else(|| Shown::note("")),
        why: k.why.clone().unwrap_or_default(),
        reader: k.reader.clone().unwrap_or_default(),
        scope: k.scope.clone().unwrap_or_default(),
        who: k.who.clone().unwrap_or_default(),
        rule: k.rule.clone().unwrap_or_default(),
        file: k.file.clone().unwrap_or_default(),
        reason: k.reason.clone().unwrap_or_default(),
        level: level.into(),
        note: Shown::note(&note),
        overridden: matches!(k.source.as_str(), "override" | "window"),
        stale,
        // a locked row has no value, default or override to list
        schedule: if locked { vec![] } else { schedule(s, k) },
    }
}

/// Each registry row in its section ([`SECTIONS`]), the sections in their order, each holding its
/// groups' rows in its order and the registry's order within a group.
fn sections_of(s: &Settings) -> Vec<Group> {
    // (section's place, rank of the row's group in it, the row), sorted stably so a section's rows
    // keep the registry's order within each of its groups
    let mut rows: Vec<(usize, usize, String, String, Item)> = vec![];
    for k in &s.settings {
        // the locked rows are one section whatever their key's: the switches no one sets
        let group = if k.locked() {
            "locked"
        } else {
            k.group.as_str()
        };
        let (id, title, at) = section(group);
        let rank = rank_in(&id, group);
        rows.push((at, rank, id, title, item(s, k)));
    }
    rows.sort_by_key(|r| (r.0, r.1));
    let mut groups: Vec<Group> = vec![];
    for (_, _, id, title, it) in rows {
        match groups.iter_mut().find(|g| g.id == id) {
            Some(g) => g.items.push(it),
            None => groups.push(Group {
                inner: inner_of(&id).into(),
                title: Shown::name(&title),
                id,
                items: vec![it],
                runners: vec![],
            }),
        }
    }
    groups
}

/// The page from one read of `settings --json`. A failed read is the page's error, never an empty
/// all-clear.
pub fn page(s: Result<Settings, String>) -> Page {
    let s = match s {
        Ok(s) => s,
        Err(error) => {
            return Page {
                error: Some(error),
                ..Page::default()
            }
        }
    };
    let mut groups = sections_of(&s);
    if let Some(g) = groups.iter_mut().find(|g| g.id == RUNNERS_SECTION) {
        g.runners = runners_of(&g.items);
    }
    let items = || groups.iter().flat_map(|g| g.items.iter());
    let next_end = items()
        .filter(|i| i.source == "window")
        .filter_map(|i| i.until)
        .min();
    let tally = Tally {
        // a locked row has no value to set, so it is not one of the settings counted
        total: items().filter(|i| i.kind != "locked").count(),
        overridden: items().filter(|i| i.overridden).count(),
        windows: s.schedule.iter().filter(|r| r.until.is_some()).count(),
        next_end,
        next_end_text: next_end.map_or(String::new(), at),
        stale: items().filter(|i| i.stale).count(),
        unreadable: items().filter(|i| i.source == "unreadable").count(),
        stale_days: s.stale_days,
        window_max_days: s.window_max_days,
    };
    Page {
        error: None,
        tally,
        groups,
        projects: ProjectsGroup::default(),
    }
}

/// Where a section is drawn ([`Group::inner`]): a Flow link's panel, Settings' Bars, or Fleet.
pub fn inner_of(section: &str) -> &'static str {
    if INTAKE_GROUPS.contains(&section) {
        "intake"
    } else if DISPATCH_GROUPS.contains(&section) {
        "dispatch"
    } else if BARS_GROUPS.contains(&section) {
        "bars"
    } else {
        "fleet"
    }
}

/// `YYYY-MM-DD HH:MM +ZZZZ` as `MM-DD HH:MM`, the form the Projects tab's Focus strip shows.
fn focus_end(until: Option<&str>) -> String {
    until
        .map(|u| u.get(5..16).unwrap_or(u).to_string())
        .unwrap_or_default()
}

/// The dispatch panel's project table from one read of `notes projects --stats --json`: every project, sorted by
/// profile then name. A failed read is the group's error, never an empty table.
pub fn projects_group(stats: Result<Vec<Stats>, String>) -> ProjectsGroup {
    let mut rows: Vec<ProjectRow> = match stats {
        Ok(s) => s
            .into_iter()
            .map(|s| ProjectRow {
                profile: s.profile,
                name: s.name,
                stage: s.stage,
                intake: if s.intake == "paused" {
                    "paused".into()
                } else {
                    "open".into()
                },
                inbox: if s.inbox == "off" {
                    "off".into()
                } else {
                    "on".into()
                },
                dispatch: crate::projects::dispatch_words()
                    .iter()
                    .find(|w| **w == s.dispatch)
                    .copied()
                    .unwrap_or("on")
                    .into(),
                share: s.share,
                prio: if s.prio == "focus" {
                    "focus".into()
                } else {
                    "normal".into()
                },
                focus_until: if s.prio == "focus" {
                    focus_end(s.focus_until.as_deref())
                } else {
                    String::new()
                },
                open: s.progress.open,
            })
            .collect(),
        Err(error) => {
            return ProjectsGroup {
                error: Some(error),
                rows: vec![],
                focus_hours: crate::projects::FOCUS_HOURS.to_vec(),
            }
        }
    };
    rows.sort_by(|a, b| (&a.profile, &a.name).cmp(&(&b.profile, &b.name)));
    ProjectsGroup {
        error: None,
        rows,
        focus_hours: crate::projects::FOCUS_HOURS.to_vec(),
    }
}

/// The registry as the page words it, with no projects group: the read the Fleet tab makes, which
/// never pays for `notes projects --stats`.
pub fn read_fleet(runner: &dyn Runner) -> Page {
    page(crate::settings::read(runner))
}

/// The projects group alone, from its own read of `notes projects --stats --json`.
pub fn read_projects(runner: &dyn Runner) -> ProjectsGroup {
    projects_group(crate::projects::stats(runner))
}

/// One key's item as `settings --json --group <its group>` holds it now.
fn fresh_item(runner: &dyn Runner, group: &str, key: &str) -> Result<Item, String> {
    let p = page(crate::settings::read_group(runner, group));
    if let Some(e) = p.error {
        return Err(e);
    }
    p.groups
        .into_iter()
        .flat_map(|g| g.items)
        .find(|i| i.key == key)
        .ok_or_else(|| format!("{key} is not in the {group} group"))
}

fn group_of(s: &crate::settings::Settings, key: &str) -> Result<String, String> {
    s.settings
        .iter()
        .find(|k| k.key == key)
        .map(|k| k.group.clone())
        .ok_or_else(|| format!("{key} is not a registry key"))
}

/// `settings set`, answered with the key's item as the store now holds it.
pub fn set_item(runner: &dyn Runner, req: &crate::settings::Set) -> Result<Item, String> {
    let s = crate::settings::read(runner)?;
    let argv = crate::settings::set_argv(&s, req)?;
    let group = group_of(&s, &req.key)?;
    runner.run(&argv)?;
    fresh_item(runner, &group, &req.key)
}

/// `settings end`, answered with the key's item as the store now holds it.
pub fn end_item(runner: &dyn Runner, e: &crate::settings::End) -> Result<Item, String> {
    let s = crate::settings::read(runner)?;
    let argv = crate::settings::end_argv(&s, e)?;
    let group = group_of(&s, &e.key)?;
    runner.run(&argv)?;
    fresh_item(runner, &group, &e.key)
}

/// Read the registry and the projects, and word the page.
pub fn read(runner: &dyn Runner) -> Page {
    let mut p = page(crate::settings::read(runner));
    p.projects = projects_group(crate::projects::stats(runner));
    p
}

/// The most changes the every-key history (Settings' Recent changes) sends, newest first.
pub const RECENT_MAX: usize = 50; // mechanism: the section's length on the page, not a per-host choice

/// One set or end in a key's history, worded.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Event {
    /// When it was made, epoch seconds, for the sort.
    pub when: i64,
    pub at: String,
    /// The key it changed.
    pub key: String,
    /// `set`, `end` or `refused` (a set or end the who or locked rule stopped).
    pub op: String,
    pub by: String,
    /// What happened, in a line: `set 300 until Tue 22:00`, `ended the standing override`.
    pub what: Shown,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Line {
    at: i64,
    key: String,
    op: String,
    value: Value,
    from: Option<i64>,
    until: Option<i64>,
    by: String,
}

fn event(l: Line) -> Event {
    let what = match (l.op.as_str(), l.until, l.from) {
        ("set", Some(u), Some(f)) => {
            format!("set {} from {} until {}", text(&l.value), at(f), at(u))
        }
        ("set", ..) => format!("set {}, standing", text(&l.value)),
        ("end", _, Some(f)) => format!("ended the window from {}", at(f)),
        ("end", ..) => "ended the standing override".into(),
        ("refused", ..) if l.value.is_null() => "refused an end".into(),
        ("refused", ..) => format!("refused a set of {}", text(&l.value)),
        (op, ..) => op.to_string(),
    };
    Event {
        when: l.at,
        at: at(l.at),
        key: l.key,
        op: l.op,
        by: l.by,
        what: Shown::note(&what),
    }
}

/// A key as `settings history` takes it: `group.NAME`, no leading dash, nothing a shell or an
/// option would read.
fn key_ok(key: &str) -> bool {
    !key.is_empty()
        && !key.starts_with('-')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Every set and end of `key`, newest first; with no key, the newest `RECENT_MAX` of every key.
/// The CLI refuses a key the registry lacks and its words come back as the error.
pub fn history(runner: &dyn Runner, key: Option<&str>) -> Result<Vec<Event>, String> {
    let argv = match key {
        Some(k) if !key_ok(k) => return Err(format!("'{k}' is not a setting key")),
        Some(k) => argv_of(&["settings", "history", k, "--json"]),
        None => argv_of(&["settings", "history", "--json"]),
    };
    let out = runner.run(&argv)?;
    let lines: Vec<Line> = serde_json::from_str(out.trim())
        .map_err(|e| format!("settings history {} --json: {e}", key.unwrap_or("")))?;
    let mut ev: Vec<Event> = lines.into_iter().map(event).collect();
    ev.sort_by_key(|e| std::cmp::Reverse(e.when));
    if key.is_none() {
        ev.truncate(RECENT_MAX);
    }
    Ok(ev)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const NOW: i64 = 1_795_516_600;

    fn conf(stale_days: &str) -> Settings {
        serde_json::from_str(&format!(
            r#"{{"now":{NOW},"window_max_days":7,{stale_days}
        "settings":[
          {{"key":"pace.PACE_SLACK_PCT","group":"pace","label":"Pace slack","type":"int","value":9,"default":5,"source":"override","min":0,"max":50,"description":"d","reader":"claude-acct room"}},
          {{"key":"pace.SESSION_RATE","group":"pace","type":"float","value":0.07,"default":0.07,"source":"default","min":0,"max":1}},
          {{"key":"pace.BURN_OVER_PCT","group":"pace","type":"int","value":300,"default":400,"source":"window","until":{NOW_END},"min":0,"max":1000}},
          {{"key":"pace.RESERVE_PCT","group":"pace","type":"int","value":null,"default":10,"source":"malformed"}},
          {{"key":"runner.shepherd.ENABLED","group":"runner","type":"bool","value":true,"default":true,"source":"default"}}],
        "schedule":[
          {{"key":"pace.PACE_SLACK_PCT","value":9,"from":{OLD},"until":null,"by":"hand","state":"in_force"}},
          {{"key":"pace.BURN_OVER_PCT","value":300,"from":{FROM},"until":{NOW_END},"by":"agent-web","state":"in_force"}},
          {{"key":"pace.BURN_OVER_PCT","value":200,"from":{LATER},"until":{LATER_END},"by":"hand","state":"upcoming"}}]}}"#,
            NOW_END = NOW + 70_000,
            OLD = NOW - 20 * 86_400,
            FROM = NOW - 600,
            LATER = NOW + 100_000,
            LATER_END = NOW + 200_000,
        ))
        .unwrap()
    }

    fn items(p: &Page) -> Vec<&Item> {
        // Every page a test reads reads back whole: agent-web keeps it across a restart.
        crate::assert_reads_back(p);
        p.groups.iter().flat_map(|g| g.items.iter()).collect()
    }

    #[test]
    fn a_page_groups_by_registry_group_and_carries_what_an_editor_needs() {
        let p = page(Ok(conf(r#""stale_days":14,"#)));
        let ids: Vec<_> = p
            .groups
            .iter()
            .map(|g| (g.id.as_str(), g.title.text()))
            .collect();
        assert_eq!(ids, [("capacity", "Capacity"), ("runners", "Runners")]);
        let it = items(&p);
        let slack = it[0];
        assert_eq!(
            (slack.label.as_str(), slack.kind.as_str()),
            ("Pace slack", "int")
        );
        assert_eq!(
            (slack.min, slack.max, slack.range.as_str()),
            (Some(0.0), Some(50.0), "0 to 50")
        );
        assert_eq!(it[1].label, "SESSION_RATE", "no label: the key's own name");
        assert_eq!(it[4].range, "true, false");
        assert_eq!(slack.default_text, "5");
    }

    #[test]
    fn intakes_and_dispatchs_groups_are_their_flow_links_kpi_is_bars_and_the_rest_fleet() {
        let s: Settings = serde_json::from_str(
            r#"{"now":1795516600,"settings":[
              {"key":"pace.RESERVE_PCT","group":"pace","type":"int","value":10,"default":10,"source":"default"},
              {"key":"queue.AQ_HELD_DAYS","group":"queue","type":"int","value":7,"default":7,"source":"default"},
              {"key":"dispatch.LOW_WATER","group":"dispatch","type":"int","value":2,"default":2,"source":"default"},
              {"key":"classes.on","group":"classes","type":"bool","value":true,"default":true,"source":"default"},
              {"key":"kinds.fix.enabled","group":"kinds","type":"bool","value":true,"default":true,"source":"default"},
              {"key":"kpi.judge_precision_min","group":"kpi","type":"int","value":90,"default":90,"source":"default"},
              {"key":"ci.gate.on","group":"ci","type":"bool","value":true,"default":true,"source":"default"}],
              "schedule":[]}"#,
        )
        .unwrap();
        let p = page(Ok(s));
        let inner: Vec<_> = p
            .groups
            .iter()
            .map(|g| (g.id.as_str(), &*g.inner))
            .collect();
        assert_eq!(
            inner,
            [
                ("capacity", "fleet"),
                ("models", "fleet"),
                ("kpi", "bars"),
                ("queue", "intake"),
                ("dispatch", "dispatch"),
                ("classes", "dispatch"),
                ("kinds", "dispatch"),
            ]
        );
    }

    #[test]
    fn a_section_holds_its_systems_groups_in_its_order_and_an_unlisted_group_comes_last() {
        let s: Settings = serde_json::from_str(
            r#"{"now":1795516600,"settings":[
              {"key":"zeta.ON","group":"zeta","type":"bool","value":true,"default":true,"source":"default"},
              {"key":"gh.BUDGET_RESERVE","group":"gh","type":"int","value":500,"default":500,"source":"default"},
              {"key":"land.REVIEW_SHARE","group":"land","type":"int","value":50,"default":50,"source":"default"},
              {"key":"pace.RESERVE_PCT","group":"pace","type":"int","value":10,"default":10,"source":"default"},
              {"key":"session.AWAY_AFTER_MIN","group":"session","type":"int","value":30,"default":30,"source":"default"},
              {"key":"pace.SESSION_RATE","group":"pace","type":"float","value":0.07,"default":0.07,"source":"default"}],
              "schedule":[]}"#,
        )
        .unwrap();
        let p = page(Ok(s));
        let shape: Vec<_> = p
            .groups
            .iter()
            .map(|g| {
                let keys: Vec<_> = g.items.iter().map(|i| i.key.as_str()).collect();
                (g.id.as_str(), g.title.text(), keys)
            })
            .collect();
        assert_eq!(
            shape,
            [
                (
                    "capacity",
                    "Capacity",
                    vec!["pace.RESERVE_PCT", "pace.SESSION_RATE", "gh.BUDGET_RESERVE"]
                ),
                (
                    "sessions",
                    "Sessions and landing",
                    vec!["session.AWAY_AFTER_MIN", "land.REVIEW_SHARE"]
                ),
                ("zeta", "Zeta", vec!["zeta.ON"]),
            ]
        );
        assert_eq!(&*p.groups[2].inner, "fleet");
    }

    #[test]
    fn the_runners_section_folds_its_keys_into_one_row_per_runner() {
        let s: Settings = serde_json::from_str(
            r#"{"now":1795516600,"settings":[
              {"key":"runner.ask-judge.ENABLED","group":"runner","type":"enum","values":["yes","no"],"value":"yes","default":"yes","source":"default"},
              {"key":"runner.shepherd.ENABLED","group":"runner","type":"enum","values":["yes","no"],"value":"no","default":"yes","source":"override"},
              {"key":"runner.ask-judge.BUDGET_CALL_USD","group":"runner","type":"float","value":0.5,"default":0.5,"source":"default"},
              {"key":"runner.ask-judge.PRECEDENTS","group":"runner","type":"int","value":5,"default":5,"source":"default"},
              {"key":"pace.RESERVE_PCT","group":"pace","type":"int","value":10,"default":10,"source":"default"}],
              "schedule":[]}"#,
        )
        .unwrap();
        let p = page(Ok(s));
        let runners = &p.groups.iter().find(|g| g.id == RUNNERS_SECTION).unwrap();
        assert_eq!(
            runners.items.len(),
            4,
            "the items stay whole for a surface that draws them"
        );
        assert_eq!(
            runners.runners,
            [
                RunnerRow {
                    id: "ask-judge".into(),
                    on: Some("runner.ask-judge.ENABLED".into()),
                    budget: Some("runner.ask-judge.BUDGET_CALL_USD".into()),
                    keys: vec![
                        "runner.ask-judge.ENABLED".into(),
                        "runner.ask-judge.BUDGET_CALL_USD".into(),
                        "runner.ask-judge.PRECEDENTS".into(),
                    ],
                },
                RunnerRow {
                    id: "shepherd".into(),
                    on: Some("runner.shepherd.ENABLED".into()),
                    budget: None,
                    keys: vec!["runner.shepherd.ENABLED".into()],
                },
            ]
        );
        let capacity = p.groups.iter().find(|g| g.id == "capacity").unwrap();
        assert!(capacity.runners.is_empty(), "only Runners folds");
        assert_eq!(
            items(&p).len(),
            5,
            "every key is still an item, and the page reads back"
        );
    }

    #[test]
    fn every_registry_runner_key_lands_on_exactly_one_runner_row() {
        // the public fixture is the registry: every runner.<id>.<NAME> key is one runner's, and the
        // page has one row per runner id, not one per key
        let reg: Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/settings/settings.json"
        ))
        .unwrap();
        let mut ids: Vec<&str> = vec![];
        let mut keys = 0;
        for k in reg["settings"].as_array().unwrap() {
            let key = k["key"].as_str().unwrap();
            if let Some(rest) = key.strip_prefix("runner.") {
                let id = rest.split('.').next().unwrap();
                if !ids.contains(&id) {
                    ids.push(id);
                }
                keys += 1;
            }
        }
        let items: Vec<Item> = reg["settings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| Item {
                key: k["key"].as_str().unwrap().into(),
                ..Item::default()
            })
            .collect();
        let rows = runners_of(&items);
        assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ids);
        assert_eq!(rows.iter().map(|r| r.keys.len()).sum::<usize>(), keys);
        assert!(rows.len() < keys, "{} rows for {keys} keys", rows.len());
    }

    #[test]
    fn every_id_inner_of_routes_is_a_section_id() {
        // inner_of matches section ids, so a renamed section would fall back to Fleet unseen
        let ids: Vec<&str> = SECTIONS.iter().map(|(id, _, _)| *id).collect();
        for id in INTAKE_GROUPS
            .iter()
            .chain(DISPATCH_GROUPS)
            .chain(BARS_GROUPS)
        {
            assert!(ids.contains(id), "{id} is no SECTIONS id");
        }
    }

    #[test]
    fn every_registry_group_has_a_section() {
        // the public fixture is byte-identical to the private registry (settings_registry.bats), so
        // a new key prefix fails here until SECTIONS places it in a system
        let reg: Value = serde_json::from_str(include_str!(
            "../../../../tests/fixtures/settings/settings.json"
        ))
        .unwrap();
        let listed: Vec<&str> = SECTIONS
            .iter()
            .flat_map(|(_, _, g)| g.iter().copied())
            .collect();
        for k in reg["settings"].as_array().unwrap() {
            let key = k["key"].as_str().unwrap();
            let group = key.split('.').next().unwrap();
            assert!(
                listed.contains(&group),
                "{key}: group {group} has no section"
            );
        }
        // and no group sits in two sections
        let mut seen = listed.clone();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), listed.len());
    }

    #[test]
    fn a_locked_row_is_its_own_group_with_its_reason_file_and_rule_and_nothing_to_edit() {
        let s: Settings = serde_json::from_str(
            r#"{"now":1795516600,"settings":[
              {"key":"pace.RESERVE_PCT","group":"pace","type":"int","value":10,"default":10,"source":"default","who":"human","rule":"settings-who-human"},
              {"key":"hook.release-guard.MODE","group":"hook","type":"locked","value":null,"default":null,"source":"locked","rule":"hook-release-guard","file":".claude/hooks/release-guard.py","reason":"A pushed tag cannot be taken back."}],
              "schedule":[]}"#,
        )
        .unwrap();
        let p = page(Ok(s));
        let ids: Vec<_> = p
            .groups
            .iter()
            .map(|g| (g.id.as_str(), g.title.text()))
            .collect();
        assert_eq!(ids, [("capacity", "Capacity"), ("locked", "Locked")]);
        let it = items(&p);
        let lock = it[1];
        assert_eq!(lock.kind, "locked");
        assert_eq!(
            (&*lock.source, &*lock.level, lock.range.as_str()),
            ("locked", "ok", "PR to .claude/hooks/release-guard.py"),
            "no value is not unreadable on a locked row"
        );
        assert_eq!(
            (lock.rule.as_str(), lock.reason.as_str(), lock.who.as_str()),
            (
                "hook-release-guard",
                "A pushed tag cannot be taken back.",
                ""
            )
        );
        assert!(lock.schedule.is_empty());
        assert_eq!(
            (p.tally.total, p.tally.unreadable),
            (1, 0),
            "a locked row is not a setting counted"
        );
        // negative control: the settable row keeps its who and its default schedule row
        assert_ne!(it[0].kind, "locked");
        assert_eq!(
            (it[0].who.as_str(), it[0].rule.as_str()),
            ("human", "settings-who-human")
        );
        assert_eq!(it[0].schedule.len(), 1);
    }

    #[test]
    fn the_value_in_force_names_who_set_it_and_until_when() {
        let p = page(Ok(conf(r#""stale_days":14,"#)));
        let burn = items(&p)[2];
        assert_eq!((&*burn.source, burn.by.as_str()), ("window", "agent-web"));
        assert_eq!(burn.source_text, format!("window to {}", at(NOW + 70_000)));
        assert_eq!(burn.until, Some(NOW + 70_000));
        let states: Vec<_> = burn.schedule.iter().map(|r| &*r.state).collect();
        assert_eq!(states, ["In force", "Upcoming", "Default"]);
        assert_eq!(burn.schedule[0].start, Some(NOW - 600));
        assert!(burn.schedule[0].can_end && !burn.schedule[2].can_end);
        let plain = items(&p)[1];
        assert_eq!(
            (&*plain.source, plain.by.as_str(), plain.since.as_str()),
            ("default", "-", "-")
        );
    }

    #[test]
    fn a_standing_override_past_stale_days_is_amber_and_names_its_two_ways_out() {
        let p = page(Ok(conf(r#""stale_days":14,"#)));
        let slack = items(&p)[0];
        assert!(slack.stale && slack.overridden);
        assert_eq!(&*slack.level, "warn");
        assert!(
            slack
                .note
                .full()
                .contains("settings promote pace.PACE_SLACK_PCT"),
            "{}",
            slack.note.full()
        );
        assert!(
            slack
                .note
                .full()
                .contains("settings end pace.PACE_SLACK_PCT"),
            "{}",
            slack.note.full()
        );
        // negative control: a window is never stale, however long ago it began
        assert!(!items(&p)[2].stale);
        // and with no stale_days in the read, nothing is called stale
        let p = page(Ok(conf("")));
        assert!(!items(&p)[0].stale && items(&p)[0].level == "ok");
    }

    #[test]
    fn an_unreadable_row_is_red_and_says_which_command_drops_it() {
        let p = page(Ok(conf(r#""stale_days":14,"#)));
        let bad = items(&p)[3];
        assert_eq!(
            (&*bad.source, &*bad.level, bad.value_text.as_str()),
            ("unreadable", "bad", "-")
        );
        assert!(bad.note.full().contains("settings end pace.RESERVE_PCT"));
    }

    #[test]
    fn the_tally_counts_overrides_windows_the_next_end_and_stale() {
        let t = page(Ok(conf(r#""stale_days":14,"#))).tally;
        assert_eq!(
            (t.total, t.overridden, t.windows, t.stale, t.unreadable),
            (5, 2, 2, 1, 1)
        );
        assert_eq!(t.next_end, Some(NOW + 70_000));
        assert_eq!(t.next_end_text, at(NOW + 70_000));
        assert_eq!((t.stale_days, t.window_max_days), (Some(14), Some(7)));
    }

    #[test]
    fn a_failed_read_is_the_pages_error_and_never_an_empty_all_clear() {
        let p = page(Err("settings: boom".into()));
        assert_eq!(p.error.as_deref(), Some("settings: boom"));
        assert!(p.groups.is_empty() && p.tally.total == 0);
    }

    struct Fake(RefCell<Vec<String>>, String);
    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.borrow_mut().push(argv.join(" "));
            Ok(self.1.clone())
        }
    }

    /// A runner whose `settings --json` answers with the value the last `set` or `end` left.
    struct Store(RefCell<Vec<String>>, RefCell<u32>);
    impl Runner for Store {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.borrow_mut().push(argv.join(" "));
            if argv.iter().any(|a| a == "--json") {
                let v = *self.1.borrow();
                return Ok(format!(
                    r#"{{"now":{NOW},"settings":[
                      {{"key":"pace.PACE_SLACK_PCT","group":"pace","type":"int","value":{v},"default":5,"source":"{}"}},
                      {{"key":"pace.SESSION_RATE","group":"pace","type":"float","value":0.07,"default":0.07,"source":"default"}}],"schedule":[]}}"#,
                    if v == 5 { "default" } else { "override" }
                ));
            }
            *self.1.borrow_mut() = if argv.get(1).map(String::as_str) == Some("end") {
                5
            } else {
                12
            };
            Ok("ok".into())
        }
    }

    #[test]
    fn set_and_end_answer_with_the_keys_item_as_the_store_now_holds_it() {
        let r = Store(RefCell::new(vec![]), RefCell::new(5));
        let req = crate::settings::Set {
            key: "pace.PACE_SLACK_PCT".into(),
            value: "12".into(),
            ..Default::default()
        };
        let it = set_item(&r, &req).unwrap();
        assert_eq!((it.value_text.as_str(), &*it.source), ("12", "override"));
        let ran = r.0.borrow();
        assert_eq!(
            ran.last().unwrap(),
            "settings --json --group pace",
            "the answer reads the key's group alone, not every setting"
        );
        drop(ran);
        let it = end_item(
            &r,
            &crate::settings::End {
                key: "pace.PACE_SLACK_PCT".into(),
                from: None,
            },
        )
        .unwrap();
        assert_eq!((it.value_text.as_str(), &*it.source), ("5", "default"));
        assert!(set_item(
            &r,
            &crate::settings::Set {
                key: "no.SUCH".into(),
                ..req
            }
        )
        .is_err());
    }

    #[test]
    fn history_is_newest_first_and_worded() {
        let r = Fake(
            RefCell::new(vec![]),
            r#"[{"at":100,"op":"set","key":"k","value":"9","from":100,"until":null,"by":"hand"},
                {"at":300,"op":"end","key":"k","value":null,"from":null,"until":null,"by":"agent-web"},
                {"at":200,"op":"set","key":"k","value":"3","from":200,"until":900,"by":"agent-web"}]"#
                .into(),
        );
        let h = history(&r, Some("pace.WAKE_BUDGET")).unwrap();
        assert_eq!(r.0.borrow()[0], "settings history pace.WAKE_BUDGET --json");
        let ops: Vec<_> = h.iter().map(|e| e.op.as_str()).collect();
        assert_eq!(ops, ["end", "set", "set"]);
        assert_eq!(h[0].what.full(), "ended the standing override");
        assert_eq!(
            h[1].what.full(),
            format!("set 3 from {} until {}", at(200), at(900))
        );
        assert_eq!(h[2].what.full(), "set 9, standing");
    }

    #[test]
    fn a_refused_set_or_end_says_which_and_what_was_tried() {
        let r = Fake(
            RefCell::new(vec![]),
            r#"[{"at":100,"op":"refused","key":"k","value":"0","from":null,"until":null,"by":"CLAUDECODE=1"},
                {"at":200,"op":"refused","key":"k","value":null,"from":null,"until":null,"by":"CLAUDECODE=1"}]"#
                .into(),
        );
        let h = history(&r, Some("pace.RESERVE_PCT")).unwrap();
        let what: Vec<_> = h.iter().map(|e| e.what.full()).collect();
        assert_eq!(what, ["refused an end", "refused a set of 0"]);
    }

    #[test]
    fn no_key_reads_every_key_newest_first_capped_each_naming_its_key() {
        let lines: Vec<String> = (0..RECENT_MAX as i64 + 5)
            .map(|i| format!(r#"{{"at":{i},"op":"set","key":"k{i}","value":"1","from":{i},"until":null,"by":"hand"}}"#))
            .collect();
        let r = Fake(RefCell::new(vec![]), format!("[{}]", lines.join(",")));
        let h = history(&r, None).unwrap();
        assert_eq!(r.0.borrow()[0], "settings history --json");
        assert_eq!(h.len(), RECENT_MAX);
        assert_eq!(h[0].key, format!("k{}", RECENT_MAX + 4));
        assert_eq!(h[0].when, RECENT_MAX as i64 + 4);
        // negative control: one key keeps every change, past the cap
        assert_eq!(
            history(&r, Some("pace.WAKE_BUDGET")).unwrap().len(),
            RECENT_MAX + 5
        );
    }

    #[test]
    fn a_key_that_could_be_an_option_or_carry_a_shell_never_reaches_argv() {
        let r = Fake(RefCell::new(vec![]), "[]".into());
        for bad in ["", "--json", "-x", "a b", "a;b", "a$(b)", "a\nb", "../x"] {
            assert!(history(&r, Some(bad)).is_err(), "{bad:?}");
        }
        assert!(r.0.borrow().is_empty(), "no command ran");
        assert!(history(&r, Some("pace.WAKE_BUDGET")).is_ok());
    }

    #[test]
    fn the_projects_group_is_every_project_sorted_with_its_switches_and_a_failed_read_is_its_error()
    {
        let stats: Vec<Stats> = serde_json::from_str(
            r#"[{"profile":"bnb","name":"zed","stage":"live","intake":"open","inbox":"on","dispatch":"on"},
                {"profile":"bnb","name":"apo","intake":"paused","inbox":"off","dispatch":"off","share":30},
                {"profile":"acme","name":"web"}]"#,
        )
        .unwrap();
        let g = projects_group(Ok(stats));
        let names: Vec<_> = g
            .rows
            .iter()
            .map(|r| (r.profile.as_str(), r.name.as_str()))
            .collect();
        assert_eq!(names, [("acme", "web"), ("bnb", "apo"), ("bnb", "zed")]);
        let apo = &g.rows[1];
        assert_eq!(
            (&*apo.intake, &*apo.inbox, &*apo.dispatch, apo.share),
            ("paused", "off", "off", Some(30))
        );
        // a notes that sends none of the switches reads every one at its default
        let web = &g.rows[0];
        assert_eq!(
            (&*web.intake, &*web.inbox, &*web.dispatch, web.share),
            ("open", "on", "on", None)
        );
        // A focus is a project's prio and its end; a project off focus reads normal with no end.
        let stats: Vec<Stats> = serde_json::from_str(
            r#"[{"profile":"bnb","name":"on","prio":"focus","focus_until":"2026-12-01 14:30 +0000"},
                {"profile":"bnb","name":"off","focus_until":"2026-12-01 14:30 +0000"}]"#,
        )
        .unwrap();
        let g = projects_group(Ok(stats));
        assert_eq!(
            (&*g.rows[0].prio, g.rows[0].focus_until.as_str()),
            ("normal", "")
        );
        assert_eq!(
            (&*g.rows[1].prio, g.rows[1].focus_until.as_str()),
            ("focus", "12-01 14:30")
        );
        assert_eq!(g.focus_hours, crate::projects::FOCUS_HOURS);
        // Each dispatch word notes sends is shown as it is, and a word it does not know reads `on`.
        let stats: Vec<Stats> = serde_json::from_str(
            r#"[{"profile":"bnb","name":"a","dispatch":"core"},
                {"profile":"bnb","name":"b","dispatch":"backfill"},
                {"profile":"bnb","name":"c","dispatch":"off"},
                {"profile":"bnb","name":"d","dispatch":"paused"}]"#,
        )
        .unwrap();
        let words: Vec<_> = projects_group(Ok(stats))
            .rows
            .iter()
            .map(|r| r.dispatch.to_string())
            .collect();
        assert_eq!(words, ["core", "backfill", "off", "on"]);
        let bad = projects_group(Err("notes: boom".into()));
        assert!(bad.rows.is_empty() && bad.error.as_deref() == Some("notes: boom"));
    }
}
