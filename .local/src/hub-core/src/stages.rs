//! The Ladder inner tab of Projects, both surfaces: the stage gate, the nightly stage filer and
//! which row kinds dispatch runs, then where each staged project stands on its target stage, then
//! every Requirements row of stages.md. Three stores, each read once here (dashboards rule 8):
//!
//! | part         | store |
//! |--------------|-------|
//! | projects     | `stages.json`, written by the private `agentctl-project-index` nightly stage pass |
//! | requirements | `project-stage-check --requirements --json`, the one stages.md parser |
//! | kinds        | `~/.config/fleet-dispatch/kinds.json`, each kind's rank and `enabled` |
//!
//! Every number is the check's own count; this module only orders the rows and words the lines,
//! so the TUI and the web print the same. A store that could not be read says so in
//! `hub_core::reading`'s words, never as an empty table (rule 6).

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Local, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::reading::{self, State};
use crate::session_actions::Runner;
use crate::table::{Row, Sum, Val};
use crate::vocab::{Level, HUMAN, NOT_YET};

pub mod page;

/// Where the doc a surface links in the tab's head lives.
pub const DOC: &str = "~/.local/src/docs/stages.md";

/// The doc as a page names it: its file name, since a local path means nothing in a browser.
pub(crate) fn doc_name() -> &'static str {
    DOC.rsplit('/').next().unwrap_or(DOC)
}

/// The check-kind words both surfaces print, the mockup's: a predicate that runs, a human
/// sign-off (`vocab::HUMAN`), and a row with no check yet (`vocab::NOT_YET`).
pub const TEST: &str = "test";

/// A project's state words: the check could not run, a row of its target stage fails, or none does.
pub const NOT_READ: &str = reading::NOT_READ;
pub const FAILING: &str = "failing";
pub const MET: &str = "met";

#[derive(Clone, Debug)]
pub struct Paths {
    pub stages: PathBuf,
    pub kinds: PathBuf,
}

impl Paths {
    /// The stores' homes, each movable by the env its writer reads (`AGENTCTL_INBOX` for the
    /// project-index runner; kinds.json where fleet-dispatch reads it, `fleet::kinds::path`).
    pub fn from_env() -> Paths {
        Paths {
            stages: agent_core::paths::home_state_dir("AGENTCTL_INBOX", "agentctl/project-index")
                .join("stages.json"),
            kinds: fleet_tools::kinds::path(),
        }
    }
}

/// One staged project on its target stage, as the nightly `--file` pass counted it: the stage after
/// its own, or a later one an open epic raised (prod checks itself). `next` names that target.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    /// The project's name, half of its `profile/name` key.
    #[serde(rename = "name")]
    pub project: String,
    pub profile: String,
    pub stage: String,
    #[serde(deserialize_with = "crate::display::read::next")]
    pub next: crate::display::Shown,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub met: u32,
    pub total: u32,
    pub fail: u32,
    pub todo: u32,
    pub human: u32,
    /// Gaps `project-stage-check --file` holds open on the agent sheet (a line of the stage's
    /// rollup row, or a row of its own) and its rows closed; with an error, unknown like the
    /// check's counts.
    pub filed_open: u32,
    pub filed_closed: u32,
    /// Why the check could not run; its counts are then unknown, never zero.
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<Shown>,
    /// Where `stage` sits on the ladder, lowest first; what the STAGE column sorts by.
    /// Set by `worded`, so a stages.json that carries one is overwritten.
    pub stage_rank: Option<usize>,
    /// `failing`, `met` or `not read`, and the cells both surfaces print.
    pub state: Cow<'static, str>,
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub met_says: Shown,
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub filed_says: Shown,
}

impl Project {
    pub fn key(&self) -> String {
        format!("{}/{}", self.profile, self.project)
    }

    fn worded(mut self, ladder: &[String]) -> Project {
        self.stage_rank = ladder.iter().position(|s| *s == self.stage);
        self.state = match (&self.error, self.fail) {
            (Some(_), _) => NOT_READ,
            (None, 0) => MET,
            _ => FAILING,
        }
        .into();
        self.met_says = match self.error {
            Some(_) => Shown::chip(NOT_READ),
            // Nothing checkable on the target stage (every row human or not yet): no count to show.
            None if self.total == 0 => Shown::default(),
            None => Shown::chip(&format!("{}/{}", self.met, self.total)),
        };
        self.filed_says = match self.error {
            Some(_) => Shown::default(),
            None => Shown::chip(&format!("{}/{}", self.filed_open, self.filed_closed)),
        };
        self
    }

    /// Worst first: a check that could not run, then the most failing rows.
    fn order(&self) -> (u8, std::cmp::Reverse<u32>) {
        let s = match &*self.state {
            NOT_READ => 0,
            FAILING => 1,
            _ => 2,
        };
        (s, std::cmp::Reverse(self.fail))
    }
}

impl Row for Project {
    const COLUMNS: &'static [&'static str] = &[
        "project", "type", "stage", "next", "met", "failing", "filed",
    ];
    const STATES: &'static [&'static str] = &["all", FAILING, MET, NOT_READ];
    const FACETS: &'static [&'static str] = &["type", "stage"];
    const KEY: &'static [&'static str] = &["project"];
    const SUMS: &'static [(&'static str, Sum)] = &[("failing", Sum::Count), ("filed", Sum::Count)];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "project";
    const GLANCE: &'static [&'static str] = &["stage", "met", "failing"];
    const STATUS: &'static str = "stage";
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (
            FAILING,
            "a row of its target stage fails its check; the nightly pass lists each on one row",
        ),
        (MET, "every row of its target stage that has a check passes"),
        (
            NOT_READ,
            "project-stage-check could not run; the opened row says why",
        ),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "project" => Val::word(&self.project),
            "type" => Val::word(self.kind.as_deref().unwrap_or("")),
            "stage" => Val::word(&self.stage),
            "next" => Val::word(self.next.full()),
            "met" if self.error.is_some() || self.total == 0 => Val::None,
            "met" => Val::Num(f64::from(self.met) / f64::from(self.total)),
            "failing" if self.error.is_some() => Val::None,
            "failing" => Val::Num(f64::from(self.fail)),
            "filed" if self.error.is_some() => Val::None,
            "filed" => Val::Num(f64::from(self.filed_open)),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        self.state == s
    }

    fn rank(&self, col: &str) -> Val {
        match col {
            "stage" => self.stage_rank.map_or(Val::None, |r| Val::Num(r as f64)),
            _ => self.val(col),
        }
    }

    fn link(&self, col: &str) -> Option<Link> {
        (col == "project").then(|| Link::to(Kind::Project, self.key()))
    }

    fn tone(&self, chip: &str) -> Option<Level> {
        match chip {
            FAILING | NOT_READ => Some(Level::Bad),
            MET => Some(Level::Ok),
            _ => None,
        }
    }
}

/// One Requirements row of stages.md, as `project-stage-check --requirements --json` reads it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Requirement {
    pub stage: String,
    pub applies: Vec<String>,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub requirement: Shown,
    /// The Check cell: a predicate in backticks, `human`, or `not yet...` with what it waits on,
    /// kept as written so the predicate keeps its code.
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub check: Shown,
    /// `predicate`, `human` or `not-yet`, the script's word; `check_kind` is the one printed.
    pub kind: String,
    /// The skills the requirement names that exist, the ones that do the work.
    pub skills: Vec<String>,
    /// The Dept cell: the id of the Departments row this requirement belongs to.
    pub dept: String,
    /// The printed kind (`test`, `human` or `not yet`), set after the read from `kind`.
    pub check_kind: Cow<'static, str>,
    pub stage_rank: Option<usize>,
}

impl Row for Requirement {
    const COLUMNS: &'static [&'static str] = &["stage", "applies", "requirement", "check", "by"];
    const STATES: &'static [&'static str] = &["all", TEST, HUMAN, NOT_YET];
    const FACETS: &'static [&'static str] = &["stage", "applies", "check"];
    const KEY: &'static [&'static str] = &["stage", "requirement"];
    const LEAD: &'static str = "requirement";
    const GLANCE: &'static [&'static str] = &["stage", "applies", "check"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (
            TEST,
            "a shell check project-stage-check runs; a failing one is filed nightly",
        ),
        (HUMAN, "the human signs it off; never filed"),
        (
            NOT_YET,
            "no check exists yet; it reports as TODO, never as a failure",
        ),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "stage" => Val::word(&self.stage),
            "applies" => Val::word(&self.applies.join(", ")),
            "requirement" => Val::word(self.requirement.full()),
            "check" => Val::word(&self.check_kind),
            "by" => Val::word(&self.skills.join(", ")),
            _ => Val::None,
        }
    }

    fn vals(&self, col: &str) -> Vec<Val> {
        match col {
            "applies" => self.applies.iter().map(|a| Val::word(a)).collect(),
            "by" => self.skills.iter().map(|a| Val::word(a)).collect(),
            _ => vec![self.val(col)],
        }
    }

    fn in_state(&self, s: &str) -> bool {
        self.check_kind == s
    }

    fn text(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}\n{}",
            self.stage,
            self.applies.join(" "),
            self.requirement.full(),
            self.check.full(),
            self.skills.join(" ")
        )
        .to_lowercase()
    }

    fn rank(&self, col: &str) -> Val {
        match col {
            "stage" => self.stage_rank.map_or(Val::None, |r| Val::Num(r as f64)),
            _ => self.val(col),
        }
    }
}

fn kind_says(kind: &str) -> &'static str {
    match kind {
        "predicate" => TEST,
        "human" => HUMAN,
        _ => NOT_YET,
    }
}

/// The tab, as both surfaces print it: each line word for word, each table's rows ordered.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ladder {
    pub ladder: Vec<String>,
    /// `Gate` line: from when a failing row blocks a stage move.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub gate_says: Shown,
    pub gate_level: Level,
    /// `Filer` line: the nightly stage pass, when it last ran and what it did.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub filer_says: Shown,
    pub filer_level: Level,
    /// `Kinds` line: the row kinds dispatch runs, and the ones it leaves for the human.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub kinds_says: Shown,
    pub kinds_level: Level,
    pub projects: Vec<Project>,
    /// Why there are no project rows, when it is not that none is staged; empty when read.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub projects_says: Shown,
    pub requirements: Vec<Requirement>,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub requirements_says: Shown,
    /// Projects whose check fails or could not run: the inner tab's count.
    pub failing: usize,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Snapshot {
    generated_at: String,
    ladder: Vec<String>,
    file: Filed,
    projects: Vec<Project>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Filed {
    filed: u32,
    met: u32,
    epics: u32,
    errors: u32,
}

/// One row of stages.md's Departments table, as `project-stage-check --requirements --json` reads
/// it: the id a Requirements row's `Dept` names, its title, the question its tab answers, and the
/// docs it owns.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Department {
    pub id: String,
    #[serde(deserialize_with = "crate::display::read::name")]
    pub title: Shown,
    /// The question its tab answers, the tab's second line.
    #[serde(deserialize_with = "crate::display::read::sub")]
    pub question: Shown,
    /// The docs and work it owns, kept as written so a doc path keeps its code.
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub owns: Shown,
}

/// The `Filer` line of a live snapshot: when the nightly pass ran and what it did.
fn filer_says(f: &Filed, when: &str) -> String {
    let mut says = format!(
        "last {when}: {} filed, {} met, {} epics",
        f.filed, f.met, f.epics
    );
    if f.errors > 0 {
        says += &format!(", {} failed to write", f.errors);
    }
    says
}

/// What `project-stage-check --requirements --json` prints.
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Reqs {
    pub enforced_from: Option<String>,
    pub requirements: Vec<Requirement>,
    pub departments: Vec<Department>,
}

fn one() -> i64 {
    1
}

#[derive(Deserialize)]
struct KindConf {
    /// fleet-dispatch reads a missing rank as 1 (`.rank // 1`).
    #[serde(default = "one")]
    rank: i64,
    #[serde(default)]
    enabled: bool,
}

/// Reads the three stores and words the tab; never fails as a whole, each part says its own state.
pub fn read(runner: &dyn Runner, paths: &Paths, now: DateTime<Local>) -> Ladder {
    let snap = std::fs::read_to_string(&paths.stages);
    build(snap, standard(runner), kinds(&paths.kinds), now)
}

/// Every Requirements row and Department of stages.md, unworded, from the one parser: what
/// `hub_core::departments` reads for each department's words and the stage that makes it due.
pub fn standard(runner: &dyn Runner) -> Result<Reqs, String> {
    runner
        .run(&[
            "project-stage-check".into(),
            "--requirements".into(),
            "--json".into(),
        ])
        .and_then(|out| {
            serde_json::from_str::<Reqs>(&out)
                .map_err(|e| format!("project-stage-check --requirements: {e}"))
        })
}

/// The kinds on and off (kinds.json `enabled`, the one home), lowest rank first, then by name.
fn kinds(path: &Path) -> Result<(Vec<String>, Vec<String>), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let map: std::collections::BTreeMap<String, KindConf> =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut all: Vec<(&String, &KindConf)> = map.iter().collect();
    all.sort_by_key(|(k, c)| (c.rank, (*k).clone()));
    let pick = |on: bool| {
        all.iter()
            .filter(|(_, c)| c.enabled == on)
            .map(|(k, _)| (*k).clone())
            .collect()
    };
    Ok((pick(true), pick(false)))
}

/// The tab from what each store answered: `snap` the stages.json text (a missing file is a filer
/// that has not run), `reqs` the parsed requirements, `kinds` the kinds on and off.
fn build(
    snap: std::io::Result<String>,
    reqs: Result<Reqs, String>,
    kinds: Result<(Vec<String>, Vec<String>), String>,
    now: DateTime<Local>,
) -> Ladder {
    let mut out = Ladder::default();
    let (snap, snap_state) = read_snapshot(snap, now);
    out.ladder = snap.ladder.clone();
    filer_line(&mut out, &snap, &snap_state, now);
    project_rows(&mut out, snap, &snap_state);
    requirement_rows(&mut out, reqs, now);
    kinds_line(&mut out, kinds);
    out
}

/// The snapshot and how fresh it is: a missing file is a filer that has not run.
fn read_snapshot(snap: std::io::Result<String>, now: DateTime<Local>) -> (Snapshot, State) {
    match snap {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Snapshot::default(), State::Never),
        Err(e) => (
            Snapshot::default(),
            State::NotRead(format!("stages.json: {e}")),
        ),
        Ok(text) => match serde_json::from_str::<Snapshot>(&text) {
            Err(e) => (
                Snapshot::default(),
                State::NotRead(format!("stages.json: {e}")),
            ),
            Ok(s) => {
                let at = DateTime::parse_from_rfc3339(&s.generated_at)
                    .ok()
                    .map(|t| t.timestamp());
                let state = match at {
                    None => State::NotRead("stages.json has no generated_at".into()),
                    Some(t) => State::of_age(Some(t), now.timestamp(), crate::costs::STALE_SECS),
                };
                (s, state)
            }
        },
    }
}

const FILER: &str = "nightly stage pass";

/// The Filer line: when the pass last ran and what it did, or that it stopped.
fn filer_line(out: &mut Ladder, snap: &Snapshot, snap_state: &State, now: DateTime<Local>) {
    match snap_state {
        State::Live => {
            let f = &snap.file;
            let at = DateTime::parse_from_rfc3339(&snap.generated_at)
                .map(|t| t.with_timezone(&now.timezone()))
                .ok();
            let when = at.map_or_else(String::new, |t| {
                if t.date_naive() == now.date_naive() {
                    format!("{} today", t.format("%H:%M"))
                } else {
                    t.format("%m-%d %H:%M").to_string()
                }
            });
            out.filer_says = Shown::note(&filer_says(f, &when));
            if f.errors > 0 {
                out.filer_level = Level::Bad;
            }
        }
        // The rows of a stale snapshot still show, under a filer line that says it stopped.
        s => {
            out.filer_says = Shown::note(&s.sentence(FILER));
            out.filer_level = s.level();
        }
    }
}

/// The project rows, worst first, and the failing count; a snapshot never read says why instead.
fn project_rows(out: &mut Ladder, snap: Snapshot, snap_state: &State) {
    if matches!(snap_state, State::Never | State::NotRead(_)) {
        out.projects_says = Shown::note(&snap_state.sentence(FILER));
        return;
    }
    let mut rows: Vec<Project> = snap
        .projects
        .into_iter()
        .map(|p| p.worded(&out.ladder))
        .collect();
    rows.sort_by(|a, b| {
        a.order()
            .cmp(&b.order())
            .then(b.stage_rank.cmp(&a.stage_rank))
            .then(a.project.cmp(&b.project))
    });
    out.failing = rows.iter().filter(|p| p.state != MET).count();
    out.projects = rows;
}

/// The requirements and the Gate line.
fn requirement_rows(out: &mut Ladder, reqs: Result<Reqs, String>, now: DateTime<Local>) {
    match reqs {
        Ok(r) => {
            out.gate_says = Shown::note(&gate(r.enforced_from.as_deref(), now.date_naive()));
            out.gate_level = if r.enforced_from.is_some() {
                Level::Ok
            } else {
                Level::Warn
            };
            out.requirements = r
                .requirements
                .into_iter()
                .map(|mut q| {
                    q.check_kind = kind_says(&q.kind).into();
                    q.stage_rank = out.ladder.iter().position(|s| *s == q.stage);
                    q
                })
                .collect();
        }
        Err(e) => {
            let s = State::NotRead(e);
            out.gate_says = Shown::note(&s.sentence("the gate"));
            out.gate_level = s.level();
            out.requirements_says = Shown::note(&s.sentence("the requirements"));
        }
    }
}

/// The Kinds line: the kinds on and off.
fn kinds_line(out: &mut Ladder, kinds: Result<(Vec<String>, Vec<String>), String>) {
    let listed = |ks: Vec<String>| -> String {
        if ks.is_empty() {
            "none".into()
        } else {
            ks.join(" ")
        }
    };
    match kinds {
        Ok((on, off)) => {
            out.kinds_says = Shown::note(&format!("on {}; off {}", listed(on), listed(off)));
        }
        Err(e) => {
            let s = State::NotRead(e);
            out.kinds_says = Shown::note(&s.sentence("kinds.json"));
            out.kinds_level = s.level();
        }
    }
}

/// The gate line from stages.md's `Enforced from:` date.
fn gate(from: Option<&str>, today: NaiveDate) -> String {
    let Some(from) = from else {
        return "stages.md names no Enforced from date, so a failing row only reports".into();
    };
    match NaiveDate::parse_from_str(from, "%Y-%m-%d") {
        Ok(d) if d > today => {
            let days = (d - today).num_days();
            format!(
                "report only until {from} (in {}), then a failing row blocks a stage move",
                agent_core::fmt::counted(days as usize, "day")
            )
        }
        Ok(_) => format!("enforced since {from}: a failing row blocks a stage move"),
        Err(_) => format!("stages.md's Enforced from date {from:?} is not a date"),
    }
}

/// The Departments table of the shipped stages.md, read the way `project-stage-check` does: the
/// fixture every test of a surface that lists departments builds on, so its ids cannot drift.
#[cfg(test)]
pub(crate) fn stages_md_departments() -> Vec<Department> {
    include_str!("../../docs/stages.md")
        .lines()
        .skip_while(|l| *l != "## Departments")
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .filter(|l| l.starts_with("| ") && !l.starts_with("| Id") && !l.starts_with("| ---"))
        .map(|l| {
            let c: Vec<&str> = l.trim_matches('|').split('|').map(str::trim).collect();
            Department {
                id: c[0].into(),
                title: crate::display::Shown::name(c[1]),
                question: Shown::sub(c[2]),
                owns: Shown::note_kept(c[3]),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::View;
    use chrono::TimeZone;

    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 11, 13, 9, 0, 0).unwrap()
    }

    fn snap(at: DateTime<Local>) -> String {
        serde_json::json!({
            "generated_at": at.to_rfc3339(),
            "ladder": ["draft", "dev", "alpha", "beta", "prod"],
            "file": {"filed": 4, "met": 1, "epics": 0, "errors": 0},
            "projects": [
                {"name": "calm", "profile": "personal", "stage": "beta", "next": "prod", "type": "app",
                 "met": 9, "total": 9, "fail": 0, "todo": 2, "human": 1, "filed_open": 0, "filed_closed": 3},
                {"name": "busy", "profile": "bnb", "stage": "alpha", "next": "beta", "type": "game",
                 "met": 7, "total": 24, "fail": 4, "todo": 8, "human": 3, "filed_open": 4, "filed_closed": 0},
                {"name": "lost", "profile": "bnb", "stage": "dev", "error": "lost is not checked out here"}
            ]
        })
        .to_string()
    }

    fn reqs() -> Result<Reqs, String> {
        Ok(serde_json::from_value(serde_json::json!({
            "enforced_from": "2026-11-19",
            "requirements": [
                {"stage": "draft", "applies": ["base"], "requirement": "A lab sheet", "check": "`true`", "kind": "predicate", "skills": [], "dept": "product"},
                {"stage": "alpha", "applies": ["game", "app"], "requirement": "Plays through", "check": "human", "kind": "human", "skills": ["game-eval"]},
                {"stage": "beta", "applies": ["store"], "requirement": "A page", "check": "not yet: a probe", "kind": "not-yet", "skills": []}
            ]
        }))
        .unwrap())
    }

    fn kinds_ok() -> Result<(Vec<String>, Vec<String>), String> {
        Ok((vec!["fix".into(), "feat".into()], vec!["legal".into()]))
    }

    #[test]
    fn a_page_names_the_doc_by_its_file_name() {
        assert_eq!(doc_name(), "stages.md");
        assert!(DOC.ends_with(doc_name()));
    }

    #[test]
    fn projects_lead_with_the_unread_then_the_most_failing_and_say_their_cells() {
        let l = build(Ok(snap(now())), reqs(), kinds_ok(), now());
        // agent-web keeps the ladder across a restart, worded cells and all.
        crate::assert_reads_back(&l);
        let names: Vec<_> = l.projects.iter().map(|p| p.project.as_str()).collect();
        assert_eq!(names, ["lost", "busy", "calm"]);
        let busy = &l.projects[1];
        assert_eq!(
            (&*busy.state, busy.met_says.text(), busy.filed_says.text()),
            (FAILING, "7/24", "4/0")
        );
        assert_eq!(busy.stage_rank, Some(2));
        // A check that could not run has no counts, never a zero.
        assert_eq!(
            (
                &*l.projects[0].state,
                l.projects[0].met_says.text(),
                l.projects[0].filed_says.text()
            ),
            (NOT_READ, NOT_READ, "")
        );
        assert_eq!(l.projects[0].val("filed"), Val::None);
        assert_eq!(l.projects[0].val("next"), Val::None);
        assert_eq!(l.projects[0].val("failing"), Val::None);
        // Nothing checkable on the target stage is no count, never a met `0/0`.
        let bare = Project {
            project: "bare".into(),
            ..Default::default()
        }
        .worded(&[]);
        assert_eq!((&*bare.state, bare.met_says.text()), (MET, ""));
        assert_eq!(l.failing, 2);
        assert_eq!(l.filer_says, "last 09:00 today: 4 filed, 1 met, 0 epics");
        assert_eq!(l.kinds_says, "on fix feat; off legal");
        assert_eq!(
            l.gate_says,
            "report only until 2026-11-19 (in 6 days), then a failing row blocks a stage move"
        );
    }

    #[test]
    fn a_missing_or_broken_snapshot_says_so_and_a_stale_one_keeps_its_rows() {
        let gone = build(
            Err(std::io::ErrorKind::NotFound.into()),
            reqs(),
            kinds_ok(),
            now(),
        );
        assert!(gone.projects.is_empty());
        assert_eq!(gone.projects_says, "No nightly stage pass yet");
        assert_eq!(gone.filer_level, Level::Warn);
        let bad = build(Ok("{".into()), reqs(), kinds_ok(), now());
        assert!(
            bad.projects_says
                .text()
                .starts_with("Not read: stages.json"),
            "{}",
            bad.projects_says
        );
        let old = now() - chrono::Duration::hours(40);
        let stale = build(Ok(snap(old)), reqs(), kinds_ok(), now());
        assert_eq!(stale.projects.len(), 3);
        assert!(
            stale
                .filer_says
                .text()
                .starts_with("Nightly stage pass stopped reporting"),
            "{}",
            stale.filer_says
        );
        // NEGATIVE CONTROL: a fresh one is Live, no state words on the filer line.
        assert_eq!(
            build(Ok(snap(now())), reqs(), kinds_ok(), now()).filer_level,
            Level::Ok
        );
    }

    #[test]
    fn requirements_print_the_mockup_words_and_filter_by_each_applies_tag() {
        let l = build(Ok(snap(now())), reqs(), kinds_ok(), now());
        let kinds: Vec<_> = l.requirements.iter().map(|r| &*r.check_kind).collect();
        assert_eq!(kinds, [TEST, HUMAN, NOT_YET]);
        let pick = |q: &str, s: &str| {
            View::new::<Requirement>(q, s, "", "")
                .apply(&l.requirements)
                .iter()
                .map(|r| r.requirement.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(pick("applies:app", ""), ["Plays through"]);
        assert_eq!(pick("", NOT_YET), ["A page"]);
        assert_eq!(pick("game-eval", ""), ["Plays through"]);
        // NEGATIVE CONTROL: a tag no row carries keeps nothing.
        assert!(pick("applies:infra", "").is_empty());
    }

    #[test]
    fn an_unreadable_requirement_list_or_kinds_file_says_so() {
        let l = build(
            Ok(snap(now())),
            Err("exit 2".into()),
            Err("kinds.json: gone".into()),
            now(),
        );
        assert_eq!(l.requirements_says, "Not read: exit 2");
        assert_eq!(l.gate_level, Level::Warn);
        assert_eq!(l.kinds_says, "Not read: kinds.json: gone");
        assert!(l.requirements.is_empty());
    }

    #[test]
    fn the_gate_reports_before_its_date_and_enforces_from_it() {
        let d = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap();
        assert_eq!(
            gate(Some("2026-11-19"), d("2026-11-18")),
            "report only until 2026-11-19 (in 1 day), then a failing row blocks a stage move"
        );
        assert_eq!(
            gate(Some("2026-11-19"), d("2026-11-19")),
            "enforced since 2026-11-19: a failing row blocks a stage move"
        );
        assert!(gate(None, d("2026-11-19")).contains("only reports"));
    }

    #[test]
    fn kinds_order_by_rank_then_name_and_split_on_enabled() {
        let dir = std::env::temp_dir().join(format!("hub-stages-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("kinds.json");
        std::fs::write(&f, r#"{"feat":{"rank":1,"enabled":true},"fix":{"rank":0,"enabled":true},"legal":{"rank":1,"enabled":false},"chore":{"rank":1,"enabled":true},"docs":{"enabled":true}}"#).unwrap();
        let got = kinds(&f);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            got.unwrap(),
            (
                // docs has no rank: fleet-dispatch reads it as 1, so it sorts among the 1s.
                vec!["fix".into(), "chore".into(), "docs".into(), "feat".into()],
                vec!["legal".into()]
            )
        );
    }
}
