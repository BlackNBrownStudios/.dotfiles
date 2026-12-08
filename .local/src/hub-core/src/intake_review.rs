//! The intake review (the Flow tab's inbox section, `agentctl intake-review`): one row per line
//! waiting in the outbox and in each project's `## Inbox`, with where it came from, how long it has
//! waited, why it still waits and the answer a triage dry run kept for it, composed from the readers
//! that own each part and copying none of their data. The buttons beside it are rows of
//! `action_table` (its `intake` module), each the CLI verb that owns it.
//!
//! - waiting lines: `notes board --json` `.inbox.lines`, the one count every surface shows
//! - when each came in and why it stayed: the chain event log, through `intake_trace`
//! - kept answers: `agentctl-inbox-triage --report --json`, worded by the triager (`says`)
//! - inbox switches: `notes projects --switches`, a project at `inbox off` is left by every sweep
//! - the runner: `inbox-triage` in `agentctl list --json`

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::gateway::Conf;
use crate::intake::{json, run, RUNNERS};
use crate::intake_trace::{self, DAYS_MAX};
use crate::reading::NOT_READ;
use crate::session_actions::Runner;
use crate::table::{Row, Val};
use crate::vocab::Level;

/// The triager, whose verbs the review rows run and whose report the view reads.
pub const TRIAGE: &str = "agentctl-inbox-triage";
/// The source name the triager gives the outbox's lines.
const OUTBOX: &str = "outbox";
const RUNNER: &str = "inbox-triage";
const REPORT: &[&str] = &[TRIAGE, "--report", "--json"];
const SWITCHES: &[&str] = &["notes", "projects", "--switches"];
const BOARD: &[&str] = &["notes", "board", "--json"];

#[derive(Deserialize)]
struct Kept {
    from: String,
    raw: String,
    hash: String,
    says: String,
}

/// Of `notes board --json` only what the review needs: the projects and the waiting lines.
#[derive(Deserialize)]
struct Board {
    projects: Vec<Project>,
    #[serde(default)]
    inbox: Feed,
}

#[derive(Deserialize)]
struct Project {
    profile: String,
    project: String,
    /// A `draft` is no move target: dispatch never starts its rows past `chore(stage)` (stages.md).
    #[serde(default)]
    stage: Option<String>,
}

#[derive(Deserialize, Default)]
struct Feed {
    #[serde(default)]
    lines: Vec<FeedLine>,
}

/// One waiting line of the feed (notes-cli `waiting::Line`); an outbox line has no project or lane.
#[derive(Deserialize)]
struct FeedLine {
    #[serde(default)]
    profile: String,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    lane: Option<String>,
    text: String,
    raw: String,
}

/// The lane of a sheet's `## Inbox` that no triage reads: `agentctl-inbox-triage` reads each
/// project's human inbox (`notes ptask <p> inbox`), so an agent sheet's line only waits.
const UNREAD_LANE: &str = "agent";

/// One waiting line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// `outbox` or the project whose `## Inbox` it waits in.
    pub from: String,
    /// The sheet a project's line waits on (`human` or `agent`), which `notes ptask` drops it
    /// from; none for an outbox line.
    pub lane: Option<String>,
    /// The line byte for byte, which `notes outbox move|drop` names it by.
    pub raw: String,
    pub text: String,
    /// Who put it there (`source_of`): `red`, `follow-up`, `capture` or `human`.
    pub source: Cow<'static, str>,
    /// When it came in, in epoch seconds; none when the chain event log's last [`DAYS_MAX`] days
    /// do not hold it (an older line, or one written into a sheet by hand).
    pub since: Option<i64>,
    /// Why it still waits when something holds it: its inbox is off, or what triage said when it
    /// left it. None for a line that waits for the next pass.
    pub held: Option<String>,
    /// The kept answer's hash, which `--change` and `apply --only` take; none until a dry run.
    pub hash: Option<String>,
    /// The kept answer in the triager's words.
    pub says: Option<String>,
    /// No dry run or apply reads it: its project is switched `#inbox/off`, or it waits on an
    /// agent sheet (`UNREAD_LANE`); `held` says which.
    pub off: bool,
}

/// One project inbox the panel shows a switch for: one with lines waiting, or one switched off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Inbox {
    /// The notes profile `notes projects --inbox` writes it under.
    pub profile: String,
    pub project: String,
    pub lines: usize,
    pub off: bool,
}

/// The review: every waiting line, and what the panel's head shows. A part that could not be read
/// is one of `errors`; the rest still show.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub lines: Vec<Line>,
    /// The inbox-triage runner's switch, none when `agentctl list` could not be read.
    pub runner_on: Option<bool>,
    /// The projects a line may move to, the board's own.
    pub projects: Vec<String>,
    /// Each project inbox with its `#inbox/off` switch.
    pub inboxes: Vec<Inbox>,
    pub errors: Vec<String>,
}

/// Flow's inbox is a table on the shared table (docs/dashboards.md rule 7): a line's state is
/// `off` when no sweep reads it, `held` when triage left it, `proposed` once a dry run kept an
/// answer, else `waiting`. `since` is when it came in, so its sort is the line's age.
impl Row for Line {
    const COLUMNS: &'static [&'static str] = &[
        "line", "project", "lane", "source", "since", "held", "answer",
    ];
    const STATES: &'static [&'static str] = &["all", "waiting", "proposed", "held", "off"];
    const FACETS: &'static [&'static str] = &["project", "source", "lane"];
    const HIDE_EMPTY: bool = true;
    const PIN: &'static str = "hash";
    const LEAD: &'static str = "line";
    const GLANCE: &'static [&'static str] = &["project", "since"];
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        ("waiting", "no triage answer kept yet: Propose keeps one"),
        (
            "proposed",
            "a dry run kept an answer: approve and Apply files it",
        ),
        ("held", "triage left it, and says why"),
        (
            "off",
            "no sweep reads it: its inbox is off, or it waits on an agent sheet",
        ),
    ];
    const TONES: &'static [(&'static str, Level)] =
        &[("held", Level::Warn), ("off", Level::Neutral)];

    fn val(&self, col: &str) -> Val {
        let opt = |s: &Option<String>| s.as_deref().map_or(Val::None, Val::word);
        match col {
            "line" => Val::word(&self.text),
            "project" => Val::word(&self.from),
            "lane" => opt(&self.lane),
            "source" => Val::word(&self.source),
            "since" => self.since.map(|t| t as f64).into(),
            "held" => opt(&self.held),
            "answer" => opt(&self.says),
            "hash" => opt(&self.hash),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.state() == state
    }
}

impl Line {
    /// The one state chip the line is under (`Row::STATES` past `all`).
    pub fn state(&self) -> &'static str {
        if self.off {
            "off"
        } else if self.held.is_some() {
            "held"
        } else if self.hash.is_some() {
            "proposed"
        } else {
            "waiting"
        }
    }
}

/// The projects at `inbox off` in `notes projects --switches` (`<project> TAB <switch> TAB <value>`).
fn inbox_off(out: &str) -> BTreeSet<String> {
    out.lines()
        .filter_map(|l| {
            let mut f = l.split('\t');
            match (f.next(), f.next(), f.next()) {
                (Some(p), Some("inbox"), Some("off")) => Some(p.to_string()),
                _ => None,
            }
        })
        .collect()
}

/// Each kept answer on the first waiting line of its source and words that has none yet (a line
/// written twice has one answer, as the triager keeps it).
fn join(lines: &mut [Line], kept: Vec<Kept>) {
    for k in kept {
        if let Some(l) = lines
            .iter_mut()
            .find(|l| l.hash.is_none() && l.from == k.from && l.raw == k.raw)
        {
            l.hash = Some(k.hash);
            l.says = Some(k.says);
        }
    }
}

/// Who put a line there: a red (`#red`, or a `red(` title as fleet-bench's kpi counts it), a
/// session's follow-up (`#from/<who>`), a capture from the focus box, else the human's own words.
fn source_of(raw: &str, trace: Option<&intake_trace::Line>) -> &'static str {
    let mut tags = raw.split_whitespace().filter(|w| w.starts_with('#'));
    let text = raw
        .trim_start_matches(['-', '*', ' '])
        .trim_start_matches("[ ] ");
    if tags.clone().any(|t| t == "#red") || text.starts_with("red(") {
        "red"
    } else if tags.any(|t| t.starts_with("#from/")) {
        "follow-up"
    } else if trace.is_some_and(|t| {
        t.steps
            .iter()
            .any(|s| s.phase == "inbox" && s.word == "captured from focus")
    }) {
        "capture"
    } else {
        "human"
    }
}

/// When the line last came into the inbox (its newest capture or split), else its first step.
fn since_of(t: &intake_trace::Line) -> Option<i64> {
    let at = |s: &intake_trace::Step| Some(s.at).filter(|a| *a > 0);
    (t.steps.iter().rev())
        .filter(|s| s.phase == "inbox")
        .find_map(at)
        .or_else(|| t.steps.iter().find_map(at))
}

/// Each waiting line's record in the chain event log, by its folded words.
fn traced(lines: &mut [Line], trace: &[intake_trace::Line]) {
    let by: HashMap<&str, &intake_trace::Line> = (trace.iter())
        .flat_map(|t| t.words.iter().map(move |w| (w.as_str(), t)))
        .collect();
    for l in lines {
        let t = by
            .get(agent_core::lines::fold_line(&l.text).as_str())
            .copied();
        l.source = source_of(&l.raw, t).into();
        l.since = t.and_then(since_of);
        if l.held.is_none() {
            l.held = t.and_then(|t| t.stopped.clone());
        }
    }
}

/// The waiting lines and the board's projects from one feed read: each project's switch (one per
/// profile and name, so a click writes the profile whose lines it counts), every board project
/// (sorted, one per name) as the move targets.
fn board(runner: &dyn Runner, off: &BTreeSet<String>, r: &mut Review) -> Result<(), String> {
    let mut b: Board = json(BOARD, &run(runner, BOARD)?)?;
    let mut waiting: HashMap<(String, String), usize> = HashMap::new();
    r.lines = (b.inbox.lines.into_iter())
        .map(|l| {
            if let Some(p) = &l.project {
                *waiting.entry((l.profile, p.clone())).or_default() += 1;
            }
            let from = l.project.unwrap_or_else(|| OUTBOX.to_string());
            let held = if off.contains(&from) {
                Some("inbox off")
            } else if l.lane.as_deref() == Some(UNREAD_LANE) {
                Some("agent sheet")
            } else {
                None
            };
            Line {
                off: held.is_some(),
                held: held.map(str::to_string),
                from,
                lane: l.lane,
                raw: l.raw,
                text: l.text,
                source: "human".into(),
                since: None,
                hash: None,
                says: None,
            }
        })
        .collect();
    b.projects
        .sort_by(|a, b| (&a.project, &a.profile).cmp(&(&b.project, &b.profile)));
    b.projects
        .dedup_by(|a, b| a.project == b.project && a.profile == b.profile);
    r.inboxes = (b.projects.iter())
        .map(|p| Inbox {
            profile: p.profile.clone(),
            project: p.project.clone(),
            lines: (waiting.get(&(p.profile.clone(), p.project.clone()))).map_or(0, |n| *n),
            off: off.contains(&p.project),
        })
        .filter(|i| i.lines > 0 || i.off)
        .collect();
    // A draft is no move target; filtered before the dedup, so a twin past draft under another
    // profile keeps the name.
    b.projects.retain(|p| p.stage.as_deref() != Some("draft"));
    b.projects.dedup_by(|a, b| a.project == b.project);
    r.projects = b.projects.into_iter().map(|p| p.project).collect();
    Ok(())
}

pub fn read(runner: &dyn Runner) -> Review {
    let mut r = Review::default();
    let off = run(runner, SWITCHES)
        .map(|o| inbox_off(&o))
        .unwrap_or_else(|e| {
            r.errors.push(format!("{}: {e}", SWITCHES.join(" ")));
            BTreeSet::new()
        });
    if let Err(e) = board(runner, &off, &mut r) {
        r.errors.push(e);
    }
    let trace = intake_trace::read(runner, DAYS_MAX);
    r.errors.extend(trace.errors);
    traced(&mut r.lines, &trace.lines);
    match run(runner, REPORT).and_then(|o| json::<Vec<Kept>>(REPORT, &o)) {
        Ok(kept) => join(&mut r.lines, kept),
        Err(e) => r.errors.push(e),
    }
    match run(runner, RUNNERS).and_then(|o| json::<Vec<Conf>>(RUNNERS, &o)) {
        Ok(confs) => r.runner_on = confs.iter().find(|c| c.name == RUNNER).map(|c| c.enabled),
        Err(e) => r.errors.push(e),
    }
    r
}

/// The review as `agentctl intake-review` prints it: a head line, then each line with its hash,
/// source and where it waits, and its kept answer under it.
pub fn render(r: &Review) -> String {
    let kept = r.lines.iter().filter(|l| l.hash.is_some()).count();
    let runner = match r.runner_on {
        Some(true) => "on",
        Some(false) => "off",
        None => NOT_READ,
    };
    let mut out = vec![format!(
        "inbox-triage {runner}; {} lines waiting, {kept} with a kept answer",
        r.lines.len()
    )];
    out.extend(r.errors.iter().map(|e| format!("{NOT_READ}: {e}")));
    for l in &r.lines {
        let hash = l.hash.as_deref().unwrap_or("-");
        let held = l.held.as_ref().map_or(String::new(), |h| format!(" ({h})"));
        out.push(format!(
            "{hash:<10}  {:<9}  {:<14}  {}{held}",
            l.source, l.from, l.text
        ));
        if let Some(s) = &l.says {
            out.push(format!("{:<39}{s}", ""));
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// Answers each reader with its canned output; any other command fails the test.
    struct Fake(BTreeMap<String, Result<String, String>>);

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0
                .get(&argv.join(" "))
                .cloned()
                .unwrap_or_else(|| panic!("the review ran {argv:?}, which is not a reader"))
        }
    }

    fn fake(pairs: &[(&str, Result<&str, &str>)]) -> Fake {
        Fake(
            pairs
                .iter()
                .map(|(k, v)| (k.to_string(), v.map(str::to_string).map_err(str::to_string)))
                .collect(),
        )
    }

    const BOARD: &str = r#"{"today":"2026-11-30","projects":[
        {"profile":"work","project":"game","inbox":0},
        {"profile":"home","project":"agent-runtime","inbox":1},
        {"profile":"home","project":"quiet","inbox":0},
        {"profile":"home","project":"game","inbox":1},
        {"profile":"home","project":"sketch","stage":"draft","inbox":0}],"rows":[],"done":[],
        "inbox":{"total":4,"outbox":3,"sheets":2,"projects":[],"lines":[
        {"source":"outbox","profile":"home","text":"fix waybar chip","raw":"- [ ] fix waybar chip"},
        {"source":"outbox","profile":"home","text":"same twice #from/ar-12","raw":"- [ ] same twice #from/ar-12"},
        {"source":"outbox","profile":"home","text":"red(ci): the nightly","raw":"- [ ] red(ci): the nightly"},
        {"source":"sheet","profile":"home","project":"agent-runtime","lane":"human","text":"P6 intake review","raw":"- [ ] P6 intake review"},
        {"source":"sheet","profile":"home","project":"game","lane":"human","text":"jump","raw":"- jump"},
        {"source":"sheet","profile":"home","project":"agent-runtime","lane":"agent","text":"an agent note","raw":"- an agent note"}]}}"#;
    const KEPT: &str = r#"[{"from":"outbox","raw":"- [ ] fix waybar chip","text":"fix waybar chip","hash":"0123456789",
        "answer":{"action":"file","rows":["fix(waybar): x"]},"says":"file on dotfiles: fix(waybar): x"},
        {"from":"outbox","raw":"- [ ] same twice #from/ar-12","text":"same twice","hash":"abcdefabcd","answer":{"action":"skip"},"says":"skip"},
        {"from":"outbox","raw":"- gone","text":"gone","hash":"ffffffffff","answer":{"action":"skip"},"says":"skip"}]"#;
    /// The chain event log: the waybar line captured from the focus box at 10:00, the agent-runtime
    /// line routed at 09:00 and left by triage at 11:00 under the cap.
    const LOG: &str = concat!(
        r#"{"ts":"2026-11-30T10:00:00-08:00","action":"added","from":"focus","text":"fix waybar chip","by":"human"}"#,
        "\n",
        r#"{"ts":"2026-11-30T09:00:00-08:00","action":"added","from":"outbox","text":"P6 intake review","by":"human"}"#,
        "\n",
        r#"{"ts":"2026-11-30T11:00:00-08:00","action":"left","from":"agent-runtime","text":"P6 intake review","why":"backlog mark","by":"inbox-triage"}"#,
        "\n",
    );

    fn all_readers<'a>(
        report: Result<&'a str, &'a str>,
    ) -> Vec<(&'a str, Result<&'a str, &'a str>)> {
        vec![
            (
                "notes projects --switches",
                Ok("game\tinbox\toff\nagent-runtime\tdispatch\toff\n"),
            ),
            ("notes board --json", Ok(BOARD)),
            ("notes log --days 7 --json", Ok(LOG)),
            ("agentctl-inbox-triage --report --json", report),
            (
                "agentctl list --json",
                Ok(r#"[{"name":"dream","enabled":true},{"name":"inbox-triage","enabled":false}]"#),
            ),
        ]
    }

    #[test]
    fn every_waiting_line_is_a_row_with_its_source_age_why_and_kept_answer() {
        let r = read(&fake(&all_readers(Ok(KEPT))));
        // agent-web keeps the review across a restart, so it reads back whole.
        crate::assert_reads_back(&r);
        assert_eq!(r.errors, Vec::<String>::new());
        assert_eq!(r.runner_on, Some(false));
        assert_eq!(
            r.projects,
            ["agent-runtime", "game", "quiet"],
            "a draft (sketch) is no move target"
        );
        let rows: Vec<(&str, &str, &str, Option<&str>, bool)> = r
            .lines
            .iter()
            .map(|l| {
                (
                    l.from.as_str(),
                    &*l.source,
                    l.text.as_str(),
                    l.hash.as_deref(),
                    l.off,
                )
            })
            .collect();
        assert_eq!(
            rows,
            [
                (
                    "outbox",
                    "capture",
                    "fix waybar chip",
                    Some("0123456789"),
                    false
                ),
                (
                    "outbox",
                    "follow-up",
                    "same twice #from/ar-12",
                    Some("abcdefabcd"),
                    false
                ),
                ("outbox", "red", "red(ci): the nightly", None, false),
                ("agent-runtime", "human", "P6 intake review", None, false),
                ("game", "human", "jump", None, true),
                ("agent-runtime", "human", "an agent note", None, true),
            ]
        );
        let at = |t: &str| crate::fleet::ts(t);
        assert_eq!(r.lines[0].since, at("2026-11-30T10:00:00-08:00"));
        assert_eq!(
            r.lines[3].since,
            at("2026-11-30T09:00:00-08:00"),
            "its capture, not the later left"
        );
        assert_eq!(r.lines[2].since, None, "no record in the window");
    }

    #[test]
    fn a_project_line_names_the_sheet_its_drop_takes_it_from() {
        let r = read(&fake(&all_readers(Ok(KEPT))));
        let lanes: Vec<Option<&str>> = r.lines.iter().map(|l| l.lane.as_deref()).collect();
        assert_eq!(
            lanes,
            [
                None,
                None,
                None,
                Some("human"),
                Some("human"),
                Some("agent")
            ],
            "a project line names the sheet its drop takes it from"
        );
    }

    #[test]
    fn each_switch_counts_its_own_profiles_lines_and_the_render_says_why_held() {
        let r = read(&fake(&all_readers(Ok(KEPT))));
        let held: Vec<Option<&str>> = r.lines.iter().map(|l| l.held.as_deref()).collect();
        assert_eq!(
            held,
            [
                None,
                None,
                None,
                Some("left for you: backlog mark"),
                Some("inbox off"),
                Some("agent sheet"),
            ]
        );
        let inboxes: Vec<(&str, &str, usize, bool)> = r
            .inboxes
            .iter()
            .map(|i| (i.profile.as_str(), i.project.as_str(), i.lines, i.off))
            .collect();
        assert_eq!(
            inboxes,
            [
                ("home", "agent-runtime", 2, false),
                ("home", "game", 1, true),
                ("work", "game", 0, true)
            ],
            "a project with lines or switched off has a switch, one per profile, each counting its own \
             profile's lines; quiet has neither"
        );
        assert_eq!(
            render(&r).lines().take(3).collect::<Vec<_>>(),
            [
                "inbox-triage off; 6 lines waiting, 2 with a kept answer",
                "0123456789  capture    outbox          fix waybar chip",
                "                                       file on dotfiles: fix(waybar): x",
            ]
        );
        assert!(render(&r).contains("\n-           human      game            jump (inbox off)\n"));
        assert!(render(&r)
            .ends_with("-           human      agent-runtime   an agent note (agent sheet)"));
    }

    #[test]
    fn a_report_that_cannot_be_read_says_why_and_the_lines_still_show() {
        let r = read(&fake(&all_readers(Err("no such command"))));
        assert_eq!(r.errors, ["no such command"]);
        assert_eq!(r.lines.len(), 6);
        assert!(r.lines.iter().all(|l| l.hash.is_none()));
        assert!(render(&r).contains("\nnot read: no such command\n"));
    }

    #[test]
    fn the_rows_are_the_feeds_lines_so_the_panel_shows_the_rails_count() {
        // NEGATIVE CONTROL: a feed with no lines lists none, whatever the projects' own counts say.
        let head = BOARD.split(r#""inbox":{"total""#).next().unwrap();
        let empty = head.trim_end().trim_end_matches(',').to_string() + "}";
        let mut readers = all_readers(Ok("[]"));
        readers[1].1 = Ok(&empty);
        let r = read(&fake(&readers));
        assert_eq!(r.errors, Vec::<String>::new());
        assert!(r.lines.is_empty());
        assert_eq!(
            r.inboxes.len(),
            2,
            "only the switched-off game, on each of its profiles: {:?}",
            r.inboxes
        );
    }

    fn row(
        from: &str,
        text: &str,
        source: &'static str,
        hash: Option<&str>,
        held: Option<&str>,
        off: bool,
    ) -> Line {
        Line {
            from: from.into(),
            lane: (from != OUTBOX).then(|| "human".into()),
            raw: format!("- {text}"),
            text: text.into(),
            source: source.into(),
            since: None,
            held: held.map(Into::into),
            hash: hash.map(Into::into),
            says: hash.map(|_| format!("file {text} as a fix row")),
            off,
        }
    }

    #[test]
    fn the_inbox_filters_by_facet_state_and_kept_answer() {
        use crate::table::View;
        let rows = vec![
            row("outbox", "fix the waybar chip", "human", None, None, false),
            row(
                "dotfiles",
                "red on the gate",
                "red",
                Some("a1"),
                None,
                false,
            ),
            row(
                "dotfiles",
                "a held one",
                "follow-up",
                Some("b2"),
                Some("near-dup of ar-1"),
                false,
            ),
            row(
                "game",
                "switched off",
                "capture",
                None,
                Some("inbox off"),
                true,
            ),
        ];
        let n = |q: &str, st: &str| View::new::<Line>(q, st, "", "").apply(&rows).len();
        assert_eq!(n("", ""), 4);
        assert_eq!(n("project:dotfiles", ""), 2);
        assert_eq!(
            n("source:red source:human", ""),
            2,
            "a repeated key is any of them"
        );
        assert_eq!(n("-project:outbox", ""), 3);
        assert_eq!(n("", "waiting"), 1);
        assert_eq!(n("", "proposed"), 1);
        assert_eq!(n("", "held"), 1, "a held line with a kept answer is held");
        assert_eq!(n("", "off"), 1);
        assert_eq!(
            n("\"fix row\"", ""),
            2,
            "a bare word finds a line by its kept answer"
        );
        assert_eq!(n("near-dup", ""), 1, "and by why it is held");
    }
}
