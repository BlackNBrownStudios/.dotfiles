//! The Stack tab, both surfaces: what the agent system is made of and whether it is wired. One
//! inner tab per part, each read from the store that owns it (dashboards rule 8), never a copy:
//!
//! | part     | store |
//! |----------|-------|
//! | skills   | `~/.claude/skills/*/SKILL.md` frontmatter; uses from the token-usage day snapshots (`costs::snapshots`); drift from the nightly docs-cleanup `skills.json` (`skill-drift --json`); runners from each agentctl conf's `SKILL=` |
//! | agents   | `~/.claude/agents/*.md` frontmatter; the runner count from the agentctl confs, whose home is Sessions' Runners |
//! | hooks    | `~/.claude/settings.json` `hooks`, the codex source `~/.config/codex/hooks.json`, and the Stop hook's `stop-checks.d` and `stop-post.d` |
//! | rules    | `fleet-bench rules --json`, the one reader of `rules.jsonl`; and `.claude/rules/*.md` with its `paths:` |
//!
//! `skill-drift` takes minutes, so the tab reads the snapshot the nightly runner already writes
//! and names its day. A part that could not be read says so in `hub_core::reading`'s words,
//! never as an empty table (rule 6).

use crate::display::Shown;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::links::{Kind, Link};
use crate::outcomes;
use crate::reading::NOT_READ;
use crate::session_actions::Runner;
use crate::table::{Row, Val};
use crate::vocab::{Level, ALL, MISSING};
use agent_core::conf::unquote;

/// The window a skill's uses are counted over: a month of day snapshots.
pub const USE_DAYS: usize = 30;

/// Where each part is read from. `from_env` is the deployed tree; tests point it at fixtures.
#[derive(Clone, Debug)]
pub struct Paths {
    pub skills: PathBuf,
    pub agents: PathBuf,
    /// The private overlay's checkout: a skill or agent whose file resolves under it is private.
    pub private: PathBuf,
    pub settings: PathBuf,
    pub codex_hooks: PathBuf,
    /// `~/.claude/hooks`, holding `stop-checks.d` and `stop-post.d`.
    pub hooks: PathBuf,
    /// docs-cleanup's inbox: one `<YYYYMMDD>/skills.json` a night.
    pub drift: PathBuf,
    pub tokens: PathBuf,
    /// agentctl's runner confs, `<name>.conf` each.
    pub runners: PathBuf,
    /// The public repo's `.claude/rules`, the path-scoped rules.
    pub rule_files: PathBuf,
    /// The fleet map, whose `## Flows` table names each flow's one definition.
    pub architecture: PathBuf,
    /// What `~/` means in that table.
    pub home: PathBuf,
    /// The checkouts a `Checked by` test path is read under, the first that has it.
    pub repos: Vec<PathBuf>,
}

impl Paths {
    pub fn from_env() -> Paths {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        Paths {
            skills: home.join(".claude/skills"),
            agents: home.join(".claude/agents"),
            private: home.join(".dotfiles-private"),
            settings: home.join(".claude/settings.json"),
            codex_hooks: home.join(".config/codex/hooks.json"),
            hooks: home.join(".claude/hooks"),
            drift: agent_core::paths::home_state("agentctl/docs-cleanup"),
            tokens: crate::boards::token_usage_dir(),
            runners: home.join(".config/agentctl/agents"),
            rule_files: home.join(".dotfiles/.claude/rules"),
            architecture: home.join(".config/agentctl/ARCHITECTURE.md"),
            repos: vec![home.join(".dotfiles"), home.join(".dotfiles-private")],
            home,
        }
    }
}

/// The tab, as both surfaces draw it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stack {
    pub at: i64,
    pub skills: Vec<Skill>,
    /// The day of the drift snapshot the skills' drift column is, `YYYY-MM-DD`; empty when none.
    pub drift_day: String,
    /// How many day snapshots the uses column sums (at most `USE_DAYS`).
    pub use_days: usize,
    pub agents: Vec<Agent>,
    /// agentctl runners: a count here, the list on Sessions' Runners (rule 2).
    pub runners: usize,
    pub hooks: Vec<Hook>,
    pub rules: Vec<Rule>,
    pub rule_files: Vec<RuleFile>,
    pub flows: Vec<Flow>,
    /// Each inner tab's count of rows that need a look, by inner id: the strip's pills.
    pub strip: BTreeMap<String, usize>,
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub errors: Vec<Shown>,
}

/// One skill.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Skill {
    /// Sent as `name`.
    #[serde(rename = "name")]
    pub skill: String,
    pub category: String,
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub description: Shown,
    /// `public` or `private`: the repo its SKILL.md lives in.
    pub repo: String,
    /// The `paths:` globs: a skill with any is listed only once a session touches a match.
    pub paths: Vec<String>,
    /// Skill calls over the window (the snapshots' spans); None when no snapshot was read.
    pub calls: Option<u64>,
    /// The runners whose conf names this skill (`SKILL=`).
    pub runners: Vec<String>,
    /// The drift snapshot's findings for it, lower-case type and its item.
    pub drift: Vec<Finding>,
    /// The newest sessions that ran it (`RAN_PER_SKILL`, over `USE_DAYS`), each linked to its page.
    pub ran: Vec<SkillRun>,
}

/// One session that ran a skill, as its outcome row says.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "RanRead")]
pub struct SkillRun {
    pub session_id: String,
    pub project: String,
    pub title: crate::display::Shown,
    pub updated: String,
    pub calls: u64,
    pub link: Link,
}

/// A [`SkillRun`] as written: its link goes out as the href it draws, so it is rebuilt from the
/// session id, and its title reads back under its role.
#[derive(Deserialize)]
struct RanRead {
    session_id: String,
    project: String,
    #[serde(deserialize_with = "crate::display::read::title")]
    title: crate::display::Shown,
    updated: String,
    calls: u64,
}

impl From<RanRead> for SkillRun {
    fn from(r: RanRead) -> SkillRun {
        SkillRun {
            link: Link::to(Kind::Session, &r.session_id),
            session_id: r.session_id,
            project: r.project,
            title: r.title,
            updated: r.updated,
            calls: r.calls,
        }
    }
}

/// How many sessions a skill's backlinks list.
pub const RAN_PER_SKILL: usize = 10;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub kind: String,
    /// What it names: a path, or `30d` for an unused skill. Sent as `item`.
    #[serde(rename = "item")]
    pub target: String,
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub detail: Shown,
}

pub const DRIFT: &str = "drift";
pub const SCOPED: &str = "scoped";
pub const RUN: &str = "runner";

impl Row for Skill {
    const COLUMNS: &'static [&'static str] =
        &["skill", "category", "repo", "calls", "runners", "drift"];
    const STATES: &'static [&'static str] = &[ALL, DRIFT, SCOPED, RUN];
    const FACETS: &'static [&'static str] = &["category", "repo", "drift"];
    const LEAD: &'static str = "skill";
    const GLANCE: &'static [&'static str] = &["category", "calls", "drift"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (
            DRIFT,
            "the nightly skill-drift snapshot names a broken part; unused is shown, not counted",
        ),
        (
            SCOPED,
            "has paths: so it is listed only once a session touches a match",
        ),
        (RUN, "an agentctl runner's conf names it as its SKILL"),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "skill" => Val::Text(self.skill.clone()),
            "category" => Val::word(&self.category),
            "repo" => Val::word(&self.repo),
            "calls" => self.calls.map(|n| n as f64).into(),
            "runners" => Val::word(&self.runners.join(", ")),
            "drift" => Val::word(&self.drift_words().join(", ")),
            _ => Val::None,
        }
    }

    fn vals(&self, col: &str) -> Vec<Val> {
        match col {
            "runners" => self.runners.iter().map(|r| Val::word(r)).collect(),
            "drift" => self.drift_words().iter().map(|w| Val::word(w)).collect(),
            _ => vec![self.val(col)],
        }
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            DRIFT => self.drifts(),
            SCOPED => !self.paths.is_empty(),
            RUN => !self.runners.is_empty(),
            _ => true,
        }
    }

    fn text(&self) -> String {
        format!(
            "{}\n{}\n{}",
            self.skill,
            self.category,
            self.description.full()
        )
        .to_lowercase()
    }

    fn link(&self, col: &str) -> Option<Link> {
        match col {
            "runners" => self.runners.first().map(|r| Link::to(Kind::Runner, r)),
            _ => None,
        }
    }
}

impl Skill {
    /// Whether a finding names a broken part: an unused skill is a fact, not a fault.
    pub fn drifts(&self) -> bool {
        self.drift.iter().any(|f| f.kind != "unused")
    }

    /// Its finding kinds, each once, in the snapshot's order.
    pub fn drift_words(&self) -> Vec<String> {
        let mut w: Vec<String> = vec![];
        for f in &self.drift {
            if !w.contains(&f.kind) {
                w.push(f.kind.clone());
            }
        }
        w
    }
}

/// One subagent definition.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    /// Sent as `name`.
    #[serde(rename = "name")]
    pub agent: String,
    /// The `model:` it pins; empty inherits the caller's.
    pub model: String,
    pub tools: String,
    pub repo: String,
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub description: Shown,
}

impl Row for Agent {
    const COLUMNS: &'static [&'static str] = &["agent", "model", "tools", "repo"];
    const STATES: &'static [&'static str] = &[ALL];
    const FACETS: &'static [&'static str] = &["model", "repo"];
    const LEAD: &'static str = "agent";
    const GLANCE: &'static [&'static str] = &["model", "repo"];

    fn val(&self, col: &str) -> Val {
        match col {
            "agent" => Val::Text(self.agent.clone()),
            "model" => Val::word(if self.model.is_empty() {
                "inherit"
            } else {
                &self.model
            }),
            "tools" => Val::word(&self.tools),
            "repo" => Val::word(&self.repo),
            _ => Val::None,
        }
    }

    fn in_state(&self, _s: &str) -> bool {
        true
    }

    fn text(&self) -> String {
        format!(
            "{}\n{}\n{}",
            self.agent,
            self.tools,
            self.description.full()
        )
        .to_lowercase()
    }
}

/// One hook: an entry of a harness's hooks config, or a file the Stop hook runs from its dirs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hook {
    /// `claude` or `codex`.
    pub harness: String,
    pub event: String,
    /// The tool matcher; empty matches every call.
    pub matcher: String,
    /// The script it runs, by file name, or the command as written when it names none.
    pub script: String,
    pub command: String,
    /// Where the entry is written: `settings.json`, `hooks.json`, `stop-checks.d`, `stop-post.d`.
    pub from: String,
    /// The script resolves to a file on disk; false is a hook that cannot run.
    pub found: bool,
    /// The script's file, when the command names its place; what its ledger rows are matched on.
    /// Only `read` uses it, so it is not sent or kept.
    #[serde(skip)]
    pub path: Option<PathBuf>,
    /// The ledger's mechanism rows whose source is this script's file: what it enforces, on Rules.
    pub rules: usize,
    /// Those rows' `source` as the ledger spells it, so a link to them filters on exactly that.
    pub source: String,
}

impl Row for Hook {
    const COLUMNS: &'static [&'static str] =
        &["harness", "event", "matcher", "script", "from", "rules"];
    const STATES: &'static [&'static str] = &[ALL, MISSING];
    const FACETS: &'static [&'static str] = &["harness", "event", "from"];
    const LEAD: &'static str = "script";
    const GLANCE: &'static [&'static str] = &["harness", "event", "matcher"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[(
        MISSING,
        "the script it names is not on disk, so the hook cannot run",
    )];

    fn val(&self, col: &str) -> Val {
        match col {
            "harness" => Val::word(&self.harness),
            "event" => Val::word(&self.event),
            "matcher" => Val::word(if self.matcher.is_empty() {
                "*"
            } else {
                &self.matcher
            }),
            "script" => Val::Text(self.script.clone()),
            "from" => Val::word(&self.from),
            "rules" => Val::Num(self.rules as f64),
            _ => Val::None,
        }
    }

    fn vals(&self, col: &str) -> Vec<Val> {
        match col {
            "matcher" if self.matcher.is_empty() => vec![Val::word("*")],
            "matcher" => self.matcher.split('|').map(Val::word).collect(),
            _ => vec![self.val(col)],
        }
    }

    fn in_state(&self, s: &str) -> bool {
        s != MISSING || !self.found
    }

    fn text(&self) -> String {
        format!("{}\n{}\n{}", self.event, self.matcher, self.command).to_lowercase()
    }
}

/// One rule of `rules.jsonl`, as `fleet-bench rules --json` states it today.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub rule: Shown,
    /// `invariant` or `provisional`.
    pub kind: String,
    pub source: String,
    /// `rule` (text a session reads) or `mechanism` (a hook, script or config that enforces one).
    pub form: String,
    pub number: String,
    /// `high`, `med` or `low`.
    #[serde(deserialize_with = "crate::display::read::chip")]
    pub confidence: Shown,
    /// fleet-bench's one verdict: `ok`, `stale` (its anchor is gone from its source), `absent`
    /// (the source is not on this machine, or the API its measure reads did not answer), `dead` (its measure printed no number), `restates`
    /// (its bound is a copy of the number its measure reads), `layer` (a global row that applies to fewer than two repos, or a repo
    /// row restating a global one) or `moved` (its measured number
    /// disagrees with its recorded confidence).
    pub state: String,
    /// The hue of `state`, judged once here (`Row::TONES`) for both surfaces.
    pub level: Level,
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub today: Shown,
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub revisit: Shown,
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub why: Shown,
}

pub const OK: &str = "ok";
pub const STALE: &str = "stale";
pub const MOVED: &str = "moved";
pub const RESTATES: &str = "restates";
pub const LAYER: &str = "layer";
pub const ABSENT: &str = "absent";
pub const DEAD: &str = "dead";
/// The chip Rules opens on, the rules a session reads; mechanisms are one chip away.
pub const RULES_FORM: &str = "rules";
pub const MECHANISMS: &str = "mechanisms";
pub const MECHANISM: &str = "mechanism";

impl Rule {
    /// The hue of a verdict word: `ok` plain, a word `Row::TONES` names by its level, any other
    /// word amber (a state fleet-bench adds is not read as fine).
    pub fn level_of(state: &str) -> Level {
        if state == OK {
            Level::Ok
        } else {
            crate::vocab::tone(Self::TONES, state).unwrap_or(Level::Warn)
        }
    }
}

impl Row for Rule {
    const COLUMNS: &'static [&'static str] =
        &["rule", "kind", "number", "confidence", "state", "source"];
    const STATES: &'static [&'static str] = &[
        RULES_FORM, MECHANISMS, ALL, STALE, MOVED, RESTATES, LAYER, DEAD, ABSENT,
    ];
    const FACETS: &'static [&'static str] = &["kind", "confidence", "state"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "rule";
    const GLANCE: &'static [&'static str] = &["kind", "state"];
    const TONES: &'static [(&'static str, Level)] = &[
        (STALE, Level::Warn),
        (MOVED, Level::Warn),
        (RESTATES, Level::Warn),
        (LAYER, Level::Warn),
        (ABSENT, Level::Warn),
        (DEAD, Level::Bad),
    ];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (
            RULES_FORM,
            "text a session reads, plus any mechanism that is not ok",
        ),
        (
            MECHANISMS,
            "a hook, script or config that enforces a rule, not text a session reads",
        ),
        (STALE, "its anchor text is gone from its source file"),
        (
            MOVED,
            "its measured number disagrees with its recorded confidence: a confident row past its bound, or a low one back inside it",
        ),
        (
            RESTATES,
            "its bound is a copy of the number its measure reads from its own source; the reading is the number",
        ),
        (
            LAYER,
            "a global-file row that applies to fewer than two repos, or a repo row restating a global one; it belongs in one layer",
        ),
        (DEAD, "its measure printed no number"),
        (
            ABSENT,
            "its source file is not on this machine, or the API its measure reads did not answer, so nothing here checked it",
        ),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "rule" => Val::Text(self.rule.full().to_string()),
            "kind" => Val::word(&self.kind),
            "number" => Val::word(&self.number),
            "confidence" => Val::word(self.confidence.text()),
            "state" => Val::word(&self.state),
            "source" => Val::word(&self.source),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        match s {
            ALL => true,
            // The rules a session reads, and any mechanism that needs a look: a broken
            // enforcer is the row least to be hidden.
            RULES_FORM => self.form != MECHANISM || (self.state != OK && self.state != ABSENT),
            MECHANISMS => self.form == MECHANISM,
            _ => self.state == s,
        }
    }

    fn in_default(&self) -> bool {
        self.in_state(RULES_FORM)
    }

    fn text(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}",
            self.rule.full(),
            self.source,
            self.today.full(),
            self.why.full()
        )
        .to_lowercase()
    }
}

/// One path-scoped rule file: its name and the globs that load it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RuleFile {
    /// Sent as `name`.
    #[serde(rename = "name")]
    pub file: String,
    pub paths: Vec<String>,
}

/// One flow of the fleet, a row of the `## Flows` table in ARCHITECTURE.md: the one doc section
/// that defines it, its picture, and the test that fails when the code leaves that section.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Flow {
    /// The row's Flow cell, the name the flow and picture routes find it by. Sent as `flow`.
    #[serde(rename = "flow")]
    pub flow_id: String,
    #[serde(deserialize_with = "crate::display::read::note_kept")]
    pub question: Shown,
    /// As the table writes it, `~/<path>#<anchor>`.
    pub source: String,
    /// `~/<path>.svg`, or empty.
    pub picture: String,
    /// Test paths under one of the repos, or empty when nothing checks it.
    pub checked: Vec<String>,
    /// `ok`, `unchecked` (no test holds the doc to the code) or `broken` (a path, heading or
    /// test it names is gone).
    pub state: String,
    /// The hue of `state`, judged once here (`Row::TONES`) for both surfaces.
    pub level: Level,
    /// What is broken, one line each.
    #[serde(deserialize_with = "crate::display::read::notes_kept")]
    pub why: Vec<Shown>,
    /// The doc, anchor and picture files the flow and picture routes read; written with the rest
    /// so a kept read (agent-web's, across a restart) still opens them.
    pub doc: PathBuf,
    pub anchor: String,
    pub svg: Option<PathBuf>,
}

pub const UNCHECKED: &str = "unchecked";
pub const BROKEN: &str = "broken";

impl Flow {
    /// The hue of a flow's state word: `ok` plain, `unchecked` amber, `broken` red.
    pub fn level_of(state: &str) -> Level {
        if state == OK {
            Level::Ok
        } else {
            crate::vocab::tone(Self::TONES, state).unwrap_or(Level::Warn)
        }
    }
}

impl Row for Flow {
    const COLUMNS: &'static [&'static str] =
        &["flow", "question", "source", "picture", "checked", "state"];
    const STATES: &'static [&'static str] = &[ALL, UNCHECKED, BROKEN];
    const FACETS: &'static [&'static str] = &["state"];
    const LEAD: &'static str = "flow";
    const GLANCE: &'static [&'static str] = &["checked", "state"];
    const TONES: &'static [(&'static str, Level)] =
        &[(UNCHECKED, Level::Warn), (BROKEN, Level::Bad)];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        (
            UNCHECKED,
            "no test fails when the code leaves the doc, so the doc may drift",
        ),
        (BROKEN, "a doc, heading, picture or test it names is gone"),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "flow" => Val::Text(self.flow_id.clone()),
            "question" => Val::word(self.question.full()),
            "source" => Val::word(self.source.strip_prefix("~/").unwrap_or(&self.source)),
            "picture" => Val::word(self.picture.rsplit('/').next().unwrap_or_default()),
            "checked" => Val::word(
                &self
                    .checked
                    .iter()
                    .map(|t| t.rsplit('/').next().unwrap_or(t))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            "state" => Val::word(&self.state),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        self.state == s
    }

    fn text(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}",
            self.flow_id,
            self.question.full(),
            self.source,
            self.checked.join(" ")
        )
        .to_lowercase()
    }
}

/// A heading's GitHub anchor: lowercase, keep letters, digits, `-` and `_`, spaces to `-`.
pub fn slug(heading: &str) -> String {
    heading
        .to_lowercase()
        .chars()
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// The markdown under the heading whose anchor is `anchor`, up to the next heading of the same
/// or a higher level, `#` lines inside a fence not counted. Image lines are dropped: the picture
/// is served on its own.
pub fn section(md: &str, anchor: &str) -> Option<String> {
    let mut fence = false;
    let mut level = None;
    let mut out = Vec::new();
    for line in md.lines() {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = !fence;
        }
        let depth = t.chars().take_while(|c| *c == '#').count();
        let heading = !fence && (1..=6).contains(&depth) && t[depth..].starts_with(' ');
        match level {
            None if heading && slug(t[depth..].trim()) == anchor => level = Some(depth),
            None => continue,
            Some(l) if heading && depth <= l => break,
            Some(_) => {}
        }
        let image = !fence && t.starts_with("![") && t.trim_end().ends_with(')');
        // An image line goes with the blank line after it, so no gap is left.
        if image || (t.is_empty() && out.last().is_some_and(|l: &&str| l.trim().is_empty())) {
            continue;
        }
        out.push(line);
    }
    level.map(|_| out.join("\n").trim().to_string())
}

/// The cells of one markdown table row, backticks dropped.
fn cells(line: &str) -> Vec<String> {
    let t = line.trim();
    t.strip_prefix('|')
        .and_then(|t| t.strip_suffix('|'))
        .unwrap_or(t)
        .split('|')
        .map(|c| c.trim().replace('`', ""))
        .collect()
}

fn read_flows(paths: &Paths, errors: &mut Vec<String>) -> Vec<Flow> {
    let Ok(md) = std::fs::read_to_string(&paths.architecture) else {
        errors.push(format!("{} not read", paths.architecture.display()));
        return Vec::new();
    };
    let Some(table) = section(&md, "flows") else {
        errors.push(format!("{}: no ## Flows", paths.architecture.display()));
        return Vec::new();
    };
    // The first table under the heading, and only it: a later table or subsection is prose.
    let is_row = |l: &&str| l.trim_start().starts_with('|');
    let mut rows = table.lines().skip_while(|l| !is_row(l)).take_while(is_row);
    let head: Vec<String> = rows
        .next()
        .map(cells)
        .unwrap_or_default()
        .iter()
        .map(|c| c.to_lowercase())
        .collect();
    let col = |name: &str| head.iter().position(|h| h == name);
    let (Some(fi), Some(qi), Some(di), Some(pi), Some(ci)) = (
        col("flow"),
        col("question"),
        col("defined in"),
        col("picture"),
        col("checked by"),
    ) else {
        errors.push(format!(
            "{}: the Flows table needs Flow, Question, Defined in, Picture and Checked by",
            paths.architecture.display()
        ));
        return Vec::new();
    };
    let home = |p: &str| match p.strip_prefix("~/") {
        Some(rest) => paths.home.join(rest),
        None => PathBuf::from(p),
    };
    let blank = |c: &str| c.is_empty() || c == "-" || c.eq_ignore_ascii_case("none");
    // Several flows share one doc, so each is read once per pass.
    let mut docs: std::collections::HashMap<PathBuf, Option<String>> = Default::default();
    rows.skip(1)
        .map(cells)
        .map(|mut c| {
            let mut why = Vec::new();
            // A short row is shown broken, never dropped: losing a flow silently is the drift this
            // table exists to catch.
            if c.len() < head.len() {
                why.push(format!(
                    "the row has {} cells, the header {}",
                    c.len(),
                    head.len()
                ));
                c.resize(head.len(), String::new());
            }
            let (file, anchor) = c[di].split_once('#').unwrap_or((&c[di], ""));
            let doc = home(file);
            let text = docs
                .entry(doc.clone())
                .or_insert_with(|| std::fs::read_to_string(&doc).ok());
            match text {
                None => why.push(format!("{file} is gone")),
                Some(_) if anchor.is_empty() => why.push(format!("{file}: no #anchor")),
                Some(text) if section(text, anchor).is_none() => {
                    why.push(format!("{file}: no heading #{anchor}"))
                }
                Some(_) => {}
            }
            let picture = if blank(&c[pi]) {
                String::new()
            } else {
                c[pi].clone()
            };
            let svg = (!picture.is_empty()).then(|| home(&picture));
            if svg.as_ref().is_some_and(|p| !p.is_file()) {
                why.push(format!("{picture} is gone"));
            }
            let checked: Vec<String> = if blank(&c[ci]) {
                Vec::new()
            } else {
                c[ci].split(',').map(|t| t.trim().to_string()).collect()
            };
            for t in &checked {
                if !paths.repos.iter().any(|r| r.join(t).is_file()) {
                    why.push(format!("{t} is gone"));
                }
            }
            let state = if !why.is_empty() {
                BROKEN
            } else if checked.is_empty() {
                UNCHECKED
            } else {
                OK
            };
            Flow {
                flow_id: c[fi].clone(),
                question: Shown::note_kept(&c[qi]),
                source: c[di].clone(),
                picture,
                checked,
                state: state.to_string(),
                level: Flow::level_of(state),
                why: why.iter().map(|w| Shown::note_kept(w)).collect(),
                doc,
                anchor: anchor.to_string(),
                svg,
            }
        })
        .collect()
}

/// A flow's doc section, read now, for the page a row opens. The section's own heading line is
/// dropped: the page's head already names the flow, so keeping it would say the name twice. A
/// section with nothing under its heading is None, so a caller says the doc is gone, not shows a blank.
pub fn flow_section(flow: &Flow) -> Option<String> {
    let text = section(&std::fs::read_to_string(&flow.doc).ok()?, &flow.anchor)?;
    let (_heading, body) = text.split_once('\n')?;
    Some(body.trim().to_string()).filter(|b| !b.is_empty())
}

/// The whole tab: each part read from its store, the slow `fleet-bench rules` through `runner`.
pub fn read(paths: &Paths, runner: &dyn Runner, now: i64) -> Stack {
    let mut errors = vec![];
    let (drift_day, drift) = read_drift(&paths.drift, &mut errors);
    let (use_days, calls) = read_calls(&paths.tokens, &mut errors);
    let by_skill = runner_skills(&paths.runners);
    let mut ran = read_ran(runner, &mut errors);
    let mut skills = read_skills(paths, &mut errors);
    for s in &mut skills {
        s.calls = (use_days > 0).then(|| calls.get(&s.skill).copied().unwrap_or(0));
        s.runners = by_skill.get(&s.skill).cloned().unwrap_or_default();
        s.drift = drift.get(&s.skill).cloned().unwrap_or_default();
        s.ran = ran.remove(&s.skill).unwrap_or_default();
    }
    let agents = read_agents(paths, &mut errors);
    let runners = conf_names(&paths.runners).len();
    let mut hooks = read_hooks(paths, &mut errors);
    let rules = read_rules(runner, &mut errors);
    // A hook's rows are the mechanism rows whose source is the same file, symlinks resolved
    // (the ledger names the checkout, a hook command the stowed link), never a namesake elsewhere.
    let file = |p: &Path| std::fs::canonicalize(p).ok();
    let mechanisms: Vec<(PathBuf, &str)> = rules
        .iter()
        .filter(|r| r.form == MECHANISM)
        .filter_map(|r| {
            let p = match r.source.strip_prefix("~/") {
                Some(rest) => paths.home.join(rest),
                None => PathBuf::from(&r.source),
            };
            Some((file(&p)?, r.source.as_str()))
        })
        .collect();
    for h in &mut hooks {
        let Some(mine) = h.path.as_deref().and_then(file) else {
            continue;
        };
        let rows: Vec<&str> = mechanisms
            .iter()
            .filter(|(f, _)| *f == mine)
            .map(|(_, s)| *s)
            .collect();
        h.rules = rows.len();
        h.source = rows.first().map(|s| s.to_string()).unwrap_or_default();
    }
    let rule_files = read_rule_files(&paths.rule_files);
    let flows = read_flows(paths, &mut errors);
    let strip = BTreeMap::from([
        (
            "flows".to_string(),
            flows.iter().filter(|f| f.state != OK).count(),
        ),
        (
            "skills".to_string(),
            skills.iter().filter(|s| s.drifts()).count(),
        ),
        (
            "hooks".to_string(),
            hooks.iter().filter(|h| !h.found).count(),
        ),
        (
            "rules".to_string(),
            rules
                .iter()
                .filter(|r| r.state != OK && r.state != ABSENT)
                .count(),
        ),
    ]);
    Stack {
        at: now,
        skills,
        drift_day,
        use_days,
        agents,
        runners,
        hooks,
        rules,
        rule_files,
        flows,
        strip,
        errors: crate::display::Shown::notes(errors),
    }
}

/// A markdown file's frontmatter as flat keys: `key: value`, a `>-` or `|` block folded to one
/// line, a `- item` list joined by newlines, and one level of nesting as `parent.key`.
pub fn frontmatter(md: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut lines = md.lines();
    if lines.next().map(str::trim) != Some("---") {
        return out;
    }
    let body: Vec<&str> = lines.take_while(|l| l.trim() != "---").collect();
    let mut parent: Option<String> = None;
    let mut i = 0;
    while i < body.len() {
        let line = body[i];
        i += 1;
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        let Some((k, v)) = line.trim().split_once(':') else {
            continue;
        };
        if k.starts_with("- ") || line.trim_start().starts_with("- ") {
            continue;
        }
        let key = match (&parent, indented) {
            (Some(p), true) => format!("{p}.{}", k.trim()),
            _ => k.trim().to_string(),
        };
        if !indented {
            parent = None;
        }
        let v = v.trim();
        // The lines below this key that belong to it: deeper indented than the key itself.
        let depth = line.len() - line.trim_start().len();
        let mut more = vec![];
        while i < body.len() {
            let n = body[i];
            let nd = n.len() - n.trim_start().len();
            // A list may sit at its key's own indent (`paths:` then `- "a/**"`).
            let item = nd == depth && n.trim_start().starts_with("- ");
            if !n.trim().is_empty() && nd <= depth && !item {
                break;
            }
            more.push(n.trim());
            i += 1;
        }
        let value = if matches!(v, ">" | ">-" | "|" | "|-") {
            let sep = if v.starts_with('|') { "\n" } else { " " };
            more.iter()
                .filter(|l| !l.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(sep)
        } else if v.is_empty() && more.iter().any(|l| l.starts_with("- ")) {
            more.iter()
                .filter_map(|l| l.strip_prefix("- "))
                .map(unquote)
                .collect::<Vec<_>>()
                .join("\n")
        } else if v.is_empty() && !more.is_empty() {
            // A map: its keys are read on their own as `key.child`.
            parent = Some(key.clone());
            i -= more.len();
            continue;
        } else {
            unquote(v).to_string()
        };
        out.insert(key, value);
    }
    out
}

/// A frontmatter list value: a `- item` block (one per line) or a `[a, b]` flow list.
fn list(v: &str) -> Vec<String> {
    let v = v.trim();
    let inner = v.strip_prefix('[').and_then(|x| x.strip_suffix(']'));
    let items: Vec<&str> = match inner {
        Some(i) => i.split(','),
        None if v.is_empty() => return vec![],
        None => v.split('\n'),
    }
    .collect();
    items
        .into_iter()
        .map(|x| unquote(x).to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

fn repo_of(path: &Path, private: &Path) -> String {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let private = std::fs::canonicalize(private).unwrap_or_else(|_| private.to_path_buf());
    if real.starts_with(&private) {
        "private".into()
    } else {
        "public".into()
    }
}

fn read_skills(paths: &Paths, errors: &mut Vec<String>) -> Vec<Skill> {
    let Ok(dir) = std::fs::read_dir(&paths.skills) else {
        errors.push(format!("skills: {NOT_READ}: {}", paths.skills.display()));
        return vec![];
    };
    let mut out: Vec<Skill> = dir
        .filter_map(Result::ok)
        .filter_map(|e| {
            let file = e.path().join("SKILL.md");
            let md = std::fs::read_to_string(&file).ok()?;
            let fm = frontmatter(&md);
            let dir_name = e.file_name().to_string_lossy().to_string();
            Some(Skill {
                skill: fm.get("name").cloned().unwrap_or(dir_name),
                category: fm.get("metadata.category").cloned().unwrap_or_default(),
                description: Shown::note_kept(fm.get("description").map_or("", String::as_str)),
                repo: repo_of(&file, &paths.private),
                paths: fm.get("paths").map(|p| list(p)).unwrap_or_default(),
                ..Default::default()
            })
        })
        .collect();
    out.sort_by(|a, b| a.skill.cmp(&b.skill));
    out
}

impl From<outcomes::Ran> for SkillRun {
    fn from(r: outcomes::Ran) -> SkillRun {
        SkillRun {
            link: Link::to(Kind::Session, &r.session_id),
            title: Shown::title(
                &crate::text::headline(r.title.as_ref().map_or("", |t| t.full())).0,
            ),
            updated: r.updated.unwrap_or_default(),
            session_id: r.session_id,
            project: r.project,
            calls: r.calls,
        }
    }
}

/// Each skill's newest sessions from the outcome rows (`agentctl-session-outcomes ran`), which
/// the nightly run writes: a session still live has no row yet, so it is not listed.
fn read_ran(runner: &dyn Runner, errors: &mut Vec<String>) -> BTreeMap<String, Vec<SkillRun>> {
    let by = outcomes::ran(runner, USE_DAYS, RAN_PER_SKILL).unwrap_or_else(|e| {
        errors.push(format!(
            "skill sessions: {NOT_READ}: agentctl-session-outcomes ran: {e}"
        ));
        BTreeMap::new()
    });
    by.into_iter()
        .map(|(skill, rows)| (skill, rows.into_iter().map(SkillRun::from).collect()))
        .collect()
}

fn read_agents(paths: &Paths, errors: &mut Vec<String>) -> Vec<Agent> {
    let Ok(dir) = std::fs::read_dir(&paths.agents) else {
        errors.push(format!("agents: {NOT_READ}: {}", paths.agents.display()));
        return vec![];
    };
    let mut out: Vec<Agent> = dir
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .filter_map(|p| {
            let fm = frontmatter(&std::fs::read_to_string(&p).ok()?);
            let stem = p.file_stem()?.to_string_lossy().to_string();
            Some(Agent {
                agent: fm.get("name").cloned().unwrap_or(stem),
                model: fm.get("model").cloned().unwrap_or_default(),
                tools: fm
                    .get("tools")
                    .map(|t| list(t).join(", "))
                    .unwrap_or_default(),
                repo: repo_of(&p, &paths.private),
                description: Shown::note_kept(fm.get("description").map_or("", String::as_str)),
            })
        })
        .collect();
    out.sort_by(|a, b| a.agent.cmp(&b.agent));
    out
}

/// The newest drift snapshot's findings by skill, and its day. `skill-drift --json` exits 1 when
/// it finds anything, so the runner keeps the file either way.
fn read_drift(dir: &Path, errors: &mut Vec<String>) -> (String, BTreeMap<String, Vec<Finding>>) {
    let mut days: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| n.len() == 8 && n.bytes().all(|b| b.is_ascii_digit()))
                .collect()
        })
        .unwrap_or_default();
    days.sort();
    let Some((day, v)) = days.iter().rev().find_map(|d| {
        let t = std::fs::read_to_string(dir.join(d).join("skills.json")).ok()?;
        Some((
            d.clone(),
            serde_json::from_str::<serde_json::Value>(&t).ok()?,
        ))
    }) else {
        errors.push(format!(
            "skill drift: {NOT_READ}: no skills.json under {}",
            dir.display()
        ));
        return (String::new(), BTreeMap::new());
    };
    let mut by: BTreeMap<String, Vec<Finding>> = BTreeMap::new();
    for f in v["findings"].as_array().into_iter().flatten() {
        let Some(skill) = f["skill"].as_str() else {
            continue;
        };
        by.entry(skill.to_string()).or_default().push(Finding {
            kind: f["type"].as_str().unwrap_or_default().to_lowercase(),
            target: f["item"].as_str().unwrap_or_default().to_string(),
            detail: Shown::note_kept(f["detail"].as_str().unwrap_or_default()),
        });
    }
    let day = format!("{}-{}-{}", &day[..4], &day[4..6], &day[6..]);
    (day, by)
}

/// Skill calls by skill over the newest `USE_DAYS` snapshots, and how many were read.
fn read_calls(dir: &Path, errors: &mut Vec<String>) -> (usize, BTreeMap<String, u64>) {
    let snaps = crate::costs::snapshots(dir, USE_DAYS, errors);
    let mut by: BTreeMap<String, u64> = BTreeMap::new();
    for s in &snaps {
        for d in &s.skills {
            *by.entry(d.skill.clone()).or_default() += d.spans;
        }
    }
    (snaps.len(), by)
}

fn conf_names(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "conf"))
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// Each skill the runner confs name (`SKILL=`), with the runners naming it.
fn runner_skills(dir: &Path) -> BTreeMap<String, Vec<String>> {
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for p in conf_names(dir) {
        let Ok(t) = std::fs::read_to_string(&p) else {
            continue;
        };
        let name = p
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        for l in t.lines() {
            if let Some(v) = l.trim().strip_prefix("SKILL=") {
                let v = unquote(v);
                if !v.is_empty() {
                    by.entry(v.to_string()).or_default().push(name.clone());
                }
            }
        }
    }
    by
}

/// The script a hook command runs: the first word naming a `.sh` or `.py` file, quotes dropped and
/// `~`, `$HOME` and `${HOME}` filled in, and whether it is on disk. A command naming no script, or
/// one under another variable or a relative path the harness resolves, counts as found.
fn script_of(command: &str, home: &Path) -> (String, bool, Option<PathBuf>) {
    let word = command
        .split_whitespace()
        .map(|w| w.trim_matches(|c| c == '"' || c == '\''))
        .find(|w| w.ends_with(".sh") || w.ends_with(".py"));
    let Some(w) = word else {
        return (command.to_string(), true, None);
    };
    let home_rel = ["~/", "$HOME/", "${HOME}/"]
        .iter()
        .find_map(|p| w.strip_prefix(p));
    let path = home_rel.map_or_else(|| PathBuf::from(w), |r| home.join(r));
    let name = path
        .file_name()
        .map_or(w.to_string(), |n| n.to_string_lossy().to_string());
    // Only a path that names its own place can be checked from here.
    let checkable = home_rel.is_some() || path.is_absolute();
    let found = !checkable || path.is_file();
    (name, found, checkable.then_some(path))
}

/// A harness's `hooks` object: event -> [{matcher, hooks: [{command}]}].
fn config_hooks(v: &serde_json::Value, harness: &str, from: &str, home: &Path) -> Vec<Hook> {
    let mut out = vec![];
    let Some(events) = v["hooks"].as_object() else {
        return out;
    };
    for (event, groups) in events {
        for g in groups.as_array().into_iter().flatten() {
            let matcher = g["matcher"].as_str().unwrap_or_default().to_string();
            for h in g["hooks"].as_array().into_iter().flatten() {
                let command = h["command"].as_str().unwrap_or_default().to_string();
                let (script, found, path) = script_of(&command, home);
                out.push(Hook {
                    harness: harness.into(),
                    event: event.clone(),
                    matcher: matcher.clone(),
                    script,
                    command,
                    from: from.into(),
                    found,
                    path,
                    ..Default::default()
                });
            }
        }
    }
    out
}

fn read_hooks(paths: &Paths, errors: &mut Vec<String>) -> Vec<Hook> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mut out = vec![];
    for (file, harness, from) in [
        (&paths.settings, "claude", "settings.json"),
        (&paths.codex_hooks, "codex", "hooks.json"),
    ] {
        match std::fs::read_to_string(file)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        {
            Some(v) => out.extend(config_hooks(&v, harness, from, &home)),
            None => errors.push(format!("{harness} hooks: {NOT_READ}: {}", file.display())),
        }
    }
    for d in ["stop-checks.d", "stop-post.d"] {
        let dir = paths.hooks.join(d);
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|rd| rd.filter_map(Result::ok).map(|e| e.path()).collect())
            .unwrap_or_default();
        files.sort();
        for f in files.into_iter().filter(|f| f.is_file()) {
            let name = f
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            out.push(Hook {
                harness: "claude".into(),
                event: "Stop".into(),
                matcher: String::new(),
                script: name,
                command: f.display().to_string(),
                from: d.into(),
                found: true,
                path: Some(f),
                ..Default::default()
            });
        }
    }
    out
}

fn read_rules(runner: &dyn Runner, errors: &mut Vec<String>) -> Vec<Rule> {
    let argv = ["fleet-bench", "rules", "--json"].map(String::from);
    let parsed = runner.run(&argv).and_then(|o| {
        serde_json::from_str::<Vec<serde_json::Value>>(&o).map_err(|e| e.to_string())
    });
    let rows = match parsed {
        Ok(r) => r,
        Err(e) => {
            errors.push(format!("rules: {NOT_READ}: fleet-bench rules --json: {e}"));
            return vec![];
        }
    };
    let s = |v: &serde_json::Value| match v {
        serde_json::Value::String(t) => t.clone(),
        serde_json::Value::Null => String::new(),
        o => o.to_string(),
    };
    rows.iter()
        .map(|r| {
            let state = s(&r["state"]);
            Rule {
                rule: Shown::note_kept(&s(&r["rule"])),
                kind: s(&r["kind"]),
                source: s(&r["source"]),
                form: s(&r["form"]),
                // A measured rule shows what its measure read today beside its recorded number.
                number: match (s(&r["number"]), r["value"].is_number()) {
                    (n, false) => n,
                    (n, true) if n.is_empty() => s(&r["value"]),
                    (n, true) => format!("{n} (now {})", s(&r["value"])),
                },
                confidence: Shown::chip(&s(&r["confidence"])),
                // fleet-bench decides the state, the one verdict `rules --check` fails on too.
                state: state.clone(),
                level: Rule::level_of(&state),
                today: Shown::note_kept(&s(&r["today"])),
                revisit: Shown::note_kept(&s(&r["revisit"])),
                why: Shown::note_kept(&s(&r["why"])),
            }
        })
        .collect()
}

fn read_rule_files(dir: &Path) -> Vec<RuleFile> {
    let mut out: Vec<RuleFile> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "md"))
                .filter_map(|p| {
                    let fm = frontmatter(&std::fs::read_to_string(&p).ok()?);
                    Some(RuleFile {
                        file: p.file_name()?.to_string_lossy().to_string(),
                        paths: fm.get("paths").map(|v| list(v)).unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| a.file.cmp(&b.file));
    out
}

#[cfg(test)]
mod tests;
