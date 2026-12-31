//! The intake review (the Flow tab's inbox section, `kblab intake review`): one row per line
//! waiting in the outbox and in each project's `## Inbox`, with where it came from, how long it has
//! waited, why it still waits and the answer a triage dry run kept for it, composed from the readers
//! that own each part and copying none of their data. The buttons beside it are rows of
//! `action_table` (its `intake` module), each the CLI verb that owns it.
//!
//! - waiting lines: `notes board --json` `.inbox.lines`, the one count every surface shows
//! - when each came in and why it stayed: the chain event log, through `intake_trace`
//! - kept answers: `notes inbox-triage --report --json`, worded by the triager (`says`)
//! - inbox switches: `notes projects --switches`, a project at `inbox off` is left by every sweep
//! - the runner: `inbox-triage`'s switch (`fleet::switches`)

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::display::{Notes, Shown};
use crate::intake::{json, run};
use crate::intake_trace::{self, DAYS_MAX};
use crate::reading::NOT_READ;
use crate::session_actions::Runner;

/// The triager, whose verbs the review rows run and whose report the view reads.
pub const TRIAGE: &[&str] = &["notes", "inbox-triage"];
/// The source name the triager gives the outbox's lines.
const OUTBOX: &str = "outbox";
const RUNNER: &str = "inbox-triage";
const REPORT: &[&str] = &["notes", "inbox-triage", "--report", "--json"];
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

/// One waiting line of the feed (notes-cli `waiting::Line`); an outbox line has no project or owner.
#[derive(Deserialize)]
struct FeedLine {
    #[serde(default)]
    profile: String,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    text: String,
    raw: String,
}

/// The owner of a sheet's `## Inbox` that no triage reads: `notes inbox-triage` reads each
/// project's human inbox (`notes ptask <p> inbox`), so an agent sheet's line only waits.
const UNREAD_OWNER: &str = "agent";

/// One waiting line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    #[serde(default)]
    pub profile: String,
    /// `outbox` or the project whose `## Inbox` it waits in.
    pub from: String,
    /// The owner of the sheet a project's line waits on (`human` or `agent`), which `notes ptask`
    /// drops it from; none for an outbox line.
    pub owner: Option<String>,
    /// The line byte for byte, which `notes outbox move|drop` names it by.
    #[serde(rename = "raw")]
    pub raw_line: String,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub text: Shown,
    /// Who put it there (`source_of`): `red`, `follow-up`, `capture` or `human`.
    pub source: Cow<'static, str>,
    /// When it came in, in epoch seconds; none when the chain event log's last [`DAYS_MAX`] days
    /// do not hold it (an older line, or one written into a sheet by hand).
    pub since: Option<i64>,
    /// Why it still waits when something holds it: its inbox is off, or what triage said when it
    /// left it. None for a line that waits for the next pass.
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub held: Option<Shown>,
    /// The kept answer's hash, which `--change` and `apply --only` take; none until a dry run.
    pub hash: Option<String>,
    /// The kept answer in the triager's words.
    #[serde(default, deserialize_with = "crate::display::read::note_opt")]
    pub says: Option<crate::display::Shown>,
    /// No dry run or apply reads it: its project is switched `#inbox/off`, or it waits on an
    /// agent sheet (`UNREAD_OWNER`); `held` says which.
    pub off: bool,
}

impl Line {
    /// The line as its writer typed it, without the list bullet: what a form to file it starts
    /// from, tags and `type(area):` head kept.
    pub fn written(&self) -> &str {
        unbulleted(&self.raw_line)
    }
}

/// A raw outbox or inbox line without its `- ` or `- [ ] ` bullet.
fn unbulleted(raw: &str) -> &str {
    raw.trim_start_matches(['-', '*', ' '])
        .trim_start_matches("[ ] ")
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
    /// The inbox-triage runner's live switch (`fleet::switches`: the settings override over its
    /// conf), none when that could not be read.
    pub runner_on: Option<bool>,
    /// The projects a line may move to, the board's own.
    pub projects: Vec<String>,
    /// Each project inbox with its `#inbox/off` switch.
    pub inboxes: Vec<Inbox>,
    #[serde(deserialize_with = "crate::display::read::notes")]
    pub errors: Vec<Shown>,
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
            .find(|l| l.hash.is_none() && l.from == k.from && l.raw_line == k.raw)
        {
            l.hash = Some(k.hash);
            l.says = Some(crate::display::Shown::note(&k.says));
        }
    }
}

/// Who put a line there: a red (`#red`, or a `red(` title as fleet-bench's kpi counts it), a
/// session's follow-up (`#from/<who>`), a capture from the focus box, else the human's own words.
fn source_of(raw: &str, trace: Option<&intake_trace::Line>) -> &'static str {
    let mut tags = raw.split_whitespace().filter(|w| w.starts_with('#'));
    let text = unbulleted(raw);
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

/// Each waiting line's record in the chain event log, by its folded words: `folds` holds each
/// line's, folded from the feed's text before it was cleaned for show.
fn traced(lines: &mut [Line], folds: &[String], trace: &[intake_trace::Line]) {
    let by: HashMap<&str, &intake_trace::Line> = (trace.iter())
        .flat_map(|t| t.fold_keys.iter().map(move |w| (w.as_str(), t)))
        .collect();
    for (l, fold) in lines.iter_mut().zip(folds) {
        let t = by.get(fold.as_str()).copied();
        l.source = source_of(&l.raw_line, t).into();
        l.since = t.and_then(since_of);
        if l.held.is_none() {
            l.held = t.and_then(|t| t.stopped.clone());
        }
    }
}

/// The waiting lines and the board's projects from one feed read: each project's switch (one per
/// profile and name, so a click writes the profile whose lines it counts), every board project
/// (sorted, one per name) as the move targets. Returns each line's folded words, for `traced`.
fn board(
    runner: &dyn Runner,
    off: &BTreeSet<String>,
    r: &mut Review,
) -> Result<Vec<String>, String> {
    let mut b: Board = json(BOARD, &run(runner, BOARD)?)?;
    let mut waiting: HashMap<(String, String), usize> = HashMap::new();
    let mut folds = Vec::new();
    r.lines = (b.inbox.lines.into_iter())
        .map(|l| {
            if let Some(p) = &l.project {
                *waiting.entry((l.profile.clone(), p.clone())).or_default() += 1;
            }
            let from = l.project.unwrap_or_else(|| OUTBOX.to_string());
            let held = if off.contains(&from) {
                Some("inbox off")
            } else if l.owner.as_deref() == Some(UNREAD_OWNER) {
                Some("agent sheet")
            } else {
                None
            };
            folds.push(agent_core::lines::fold_line(&l.text));
            Line {
                profile: l.profile,
                off: held.is_some(),
                held: held.map(Shown::note),
                from,
                owner: l.owner,
                raw_line: l.raw,
                text: Shown::note(&l.text),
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
    Ok(folds)
}

pub fn read(runner: &dyn Runner) -> Review {
    read_with(
        runner,
        crate::fleet::switches(&crate::fleet::Paths::from_env(), RUNNER),
    )
}

/// `read`, with the triager's switch given.
fn read_with(runner: &dyn Runner, switches: Result<Vec<(String, bool)>, String>) -> Review {
    let mut r = Review::default();
    let off = run(runner, SWITCHES)
        .map(|o| inbox_off(&o))
        .unwrap_or_else(|e| {
            r.errors.note(format!("{}: {e}", SWITCHES.join(" ")));
            BTreeSet::new()
        });
    let folds = board(runner, &off, &mut r).unwrap_or_else(|e| {
        r.errors.note(&e);
        Vec::new()
    });
    let trace = intake_trace::read(runner, DAYS_MAX);
    r.errors.extend(trace.errors);
    traced(&mut r.lines, &folds, &trace.lines);
    match run(runner, REPORT).and_then(|o| json::<Vec<Kept>>(REPORT, &o)) {
        Ok(kept) => join(&mut r.lines, kept),
        Err(e) => r.errors.note(&e),
    }
    match switches {
        Ok(on) => r.runner_on = on.iter().find(|(n, _)| n == RUNNER).map(|(_, on)| *on),
        Err(e) => r.errors.note(&e),
    }
    r
}

/// The review as `kblab intake review` prints it: a head line, then each line with its hash,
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
    out.extend(r.errors.iter().map(|e| format!("{NOT_READ}: {}", e.full())));
    for l in &r.lines {
        let hash = l.hash.as_deref().unwrap_or("-");
        let held = l.held.as_ref().map_or(String::new(), |h| format!(" ({h})"));
        out.push(format!(
            "{hash:<10}  {:<9}  {:<14}  {}{held}",
            l.source, l.from, l.text
        ));
        if let Some(s) = &l.says {
            out.push(format!("{:<39}{}", "", s.full()));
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
        {"source":"sheet","profile":"home","project":"agent-runtime","owner":"human","text":"P6 intake review","raw":"- [ ] P6 intake review"},
        {"source":"sheet","profile":"home","project":"game","owner":"human","text":"jump","raw":"- jump"},
        {"source":"sheet","profile":"home","project":"agent-runtime","owner":"agent","text":"an agent note","raw":"- an agent note"}]}}"#;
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
        r#"{"ts":"2026-11-30T11:00:00-08:00","action":"left","from":"agent-runtime","text":"P6 intake review","why":"daily cap","by":"inbox-triage"}"#,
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
            ("notes inbox-triage --report --json", report),
        ]
    }

    #[test]
    fn every_waiting_line_is_a_row_with_its_source_age_why_and_kept_answer() {
        let r = read_with(
            &fake(&all_readers(Ok(KEPT))),
            Ok(vec![(RUNNER.into(), false)]),
        );
        // agent-web keeps the review across a restart, so it reads back whole.
        crate::assert_reads_back(&r);
        assert_eq!(r.errors, Vec::<Shown>::new());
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
                    l.text.text(),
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
                    "same twice",
                    Some("abcdefabcd"),
                    false
                ),
                ("outbox", "red", "the nightly", None, false),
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
        let r = read_with(
            &fake(&all_readers(Ok(KEPT))),
            Ok(vec![(RUNNER.into(), false)]),
        );
        assert_eq!(r.lines[3].profile, "home");
        let owners: Vec<Option<&str>> = r.lines.iter().map(|l| l.owner.as_deref()).collect();
        assert_eq!(
            owners,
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
        let r = read_with(
            &fake(&all_readers(Ok(KEPT))),
            Ok(vec![(RUNNER.into(), false)]),
        );
        let held: Vec<Option<&str>> = r
            .lines
            .iter()
            .map(|l| l.held.as_ref().map(Shown::text))
            .collect();
        assert_eq!(
            held,
            [
                None,
                None,
                None,
                Some("left for you: daily cap"),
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
        let r = read_with(
            &fake(&all_readers(Err("no such command"))),
            Ok(vec![(RUNNER.into(), false)]),
        );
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
        let r = read_with(&fake(&readers), Ok(vec![(RUNNER.into(), false)]));
        assert_eq!(r.errors, Vec::<Shown>::new());
        assert!(r.lines.is_empty());
        assert_eq!(
            r.inboxes.len(),
            2,
            "only the switched-off game, on each of its profiles: {:?}",
            r.inboxes
        );
    }
}
