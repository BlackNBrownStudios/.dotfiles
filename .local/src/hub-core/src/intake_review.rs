//! The intake review (agent-web's Intake panel under Daily's outbox, `agentctl intake-review`): one
//! row per line waiting in the outbox and in each project's `## Inbox`, with the answer a triage dry
//! run kept for it, composed from the readers that own each part and copying none of their data. The
//! buttons beside it are rows of `action_table` (its `intake` module), each the CLI verb that owns it.
//!
//! - waiting lines: `notes outbox list --json`, and `notes ptask <p> inbox --json` for each project
//!   `notes board --json` counts lines for (`tasks::feed`)
//! - kept answers: `agentctl-inbox-triage --report --json`, worded by the triager (`says`)
//! - inbox switches: `notes projects --switches`, a project at `inbox off` is left by every sweep
//! - the runner: `inbox-triage` in `agentctl list --json`

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::gateway::Conf;
use crate::session_actions::Runner;

/// The triager, whose verbs the review rows run and whose report the view reads.
pub const TRIAGE: &str = "agentctl-inbox-triage";
/// The source name the triager gives the outbox's lines.
pub const OUTBOX: &str = "outbox";
const RUNNER: &str = "inbox-triage";
const OUTBOX_LIST: &[&str] = &["notes", "outbox", "list", "--json"];
const REPORT: &[&str] = &[TRIAGE, "--report", "--json"];
const SWITCHES: &[&str] = &["notes", "projects", "--switches"];
const RUNNERS: &[&str] = &["agentctl", "list", "--json"];

#[derive(Deserialize)]
struct Waiting {
    raw: String,
    text: String,
}

#[derive(Deserialize)]
struct Kept {
    from: String,
    raw: String,
    hash: String,
    #[serde(default)]
    answer: serde_json::Value,
    says: String,
}

/// One waiting line.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Line {
    /// `outbox` or the project whose `## Inbox` it waits in.
    pub from: String,
    /// The line byte for byte, which `notes outbox move|drop` names it by.
    pub raw: String,
    pub text: String,
    /// The kept answer's hash, which `--change` and `apply --only` take; none until a dry run.
    pub hash: Option<String>,
    /// The kept answer's action (`file`, `typed`, `dup`, `skip`, `improvement`).
    pub action: Option<String>,
    /// The kept answer in the triager's words.
    pub says: Option<String>,
    /// The source is switched `#inbox/off`: no dry run or apply reads it.
    pub off: bool,
}

/// The review: every waiting line, and what the panel's head shows. A part that could not be read
/// is one of `errors`; the rest still show.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Review {
    pub lines: Vec<Line>,
    /// The inbox-triage runner's switch, none when `agentctl list` could not be read.
    pub runner_on: Option<bool>,
    /// The projects a line may move to, the board's own.
    pub projects: Vec<String>,
    pub errors: Vec<String>,
}

fn run(runner: &dyn Runner, argv: &[&str]) -> Result<String, String> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    runner.run(&argv)
}

fn json<T: for<'de> Deserialize<'de>>(argv: &[&str], out: &str) -> Result<T, String> {
    serde_json::from_str(out.trim()).map_err(|e| format!("{}: {e}", argv.join(" ")))
}

fn waiting(runner: &dyn Runner, from: &str, argv: &[&str]) -> Result<Vec<Line>, String> {
    let got: Vec<Waiting> = json(argv, &run(runner, argv)?)?;
    Ok(got
        .into_iter()
        .map(|w| Line {
            from: from.to_string(),
            raw: w.raw,
            text: w.text,
            hash: None,
            action: None,
            says: None,
            off: false,
        })
        .collect())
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
            l.action = k.answer["action"].as_str().map(str::to_string);
            l.hash = Some(k.hash);
            l.says = Some(k.says);
        }
    }
}

pub fn read(runner: &dyn Runner) -> Review {
    let mut r = Review::default();
    match waiting(runner, OUTBOX, OUTBOX_LIST) {
        Ok(v) => r.lines.extend(v),
        Err(e) => r.errors.push(e),
    }
    let off = run(runner, SWITCHES)
        .map(|o| inbox_off(&o))
        .unwrap_or_else(|e| {
            r.errors.push(format!("{}: {e}", SWITCHES.join(" ")));
            BTreeSet::new()
        });
    match crate::tasks::feed(runner) {
        Ok(f) => {
            let names: BTreeSet<String> = f.projects.iter().map(|p| p.project.clone()).collect();
            let with: BTreeSet<&str> = f
                .projects
                .iter()
                .filter(|p| p.inbox > 0)
                .map(|p| p.project.as_str())
                .collect();
            for p in with {
                let argv = ["notes", "ptask", p, "inbox", "--json"];
                match waiting(runner, p, &argv) {
                    Ok(v) => r.lines.extend(v.into_iter().map(|l| Line {
                        off: off.contains(p),
                        ..l
                    })),
                    Err(e) => r.errors.push(format!("{p}: {e}")),
                }
            }
            r.projects = names.into_iter().collect();
        }
        Err(e) => r.errors.push(e),
    }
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

/// The review as `agentctl intake-review` prints it: a head line, then each line with its hash
/// and source, and its kept answer under it.
pub fn render(r: &Review) -> String {
    let kept = r.lines.iter().filter(|l| l.hash.is_some()).count();
    let runner = match r.runner_on {
        Some(true) => "on",
        Some(false) => "off",
        None => "unknown",
    };
    let mut out = vec![format!(
        "inbox-triage {runner}; {} lines waiting, {kept} with a kept answer",
        r.lines.len()
    )];
    out.extend(r.errors.iter().map(|e| format!("unreadable: {e}")));
    for l in &r.lines {
        let hash = l.hash.as_deref().unwrap_or("-");
        let off = if l.off { " (inbox off)" } else { "" };
        out.push(format!("{hash:<10}  {:<14}  {}{off}", l.from, l.text));
        if let Some(s) = &l.says {
            out.push(format!("{:<28}{s}", ""));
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

    const OUTBOX_LINES: &str = r#"[{"line":1,"raw":"- fix waybar chip","text":"fix waybar chip","details":[]},
        {"line":2,"raw":"- same twice","text":"same twice"},{"line":3,"raw":"- same twice","text":"same twice"}]"#;
    const BOARD: &str = r#"{"today":"2026-11-30","projects":[
        {"profile":"home","project":"agent-runtime","inbox":1},
        {"profile":"home","project":"quiet","inbox":0},
        {"profile":"home","project":"game","inbox":1}],"rows":[],"done":[]}"#;
    const KEPT: &str = r#"[{"from":"outbox","raw":"- fix waybar chip","text":"fix waybar chip","hash":"0123456789",
        "answer":{"action":"file","rows":["fix(waybar): x"]},"says":"file on dotfiles: fix(waybar): x"},
        {"from":"outbox","raw":"- same twice","text":"same twice","hash":"abcdefabcd","answer":{"action":"skip"},"says":"skip"},
        {"from":"outbox","raw":"- gone","text":"gone","hash":"ffffffffff","answer":{"action":"skip"},"says":"skip"}]"#;

    fn all_readers<'a>(
        report: Result<&'a str, &'a str>,
    ) -> Vec<(&'a str, Result<&'a str, &'a str>)> {
        vec![
            ("notes outbox list --json", Ok(OUTBOX_LINES)),
            (
                "notes projects --switches",
                Ok("game\tinbox\toff\nagent-runtime\tdispatch\toff\n"),
            ),
            ("notes board --json", Ok(BOARD)),
            (
                "notes ptask agent-runtime inbox --json",
                Ok(r#"[{"raw":"- [ ] P6 intake review","text":"P6 intake review"}]"#),
            ),
            (
                "notes ptask game inbox --json",
                Ok(r#"[{"raw":"- jump","text":"jump"}]"#),
            ),
            ("agentctl-inbox-triage --report --json", report),
            (
                "agentctl list --json",
                Ok(r#"[{"name":"dream","enabled":true},{"name":"inbox-triage","enabled":false}]"#),
            ),
        ]
    }

    #[test]
    fn every_waiting_line_is_a_row_with_its_kept_answer() {
        let r = read(&fake(&all_readers(Ok(KEPT))));
        assert_eq!(r.errors, Vec::<String>::new());
        assert_eq!(r.runner_on, Some(false));
        assert_eq!(r.projects, ["agent-runtime", "game", "quiet"]);
        let rows: Vec<(&str, &str, Option<&str>, bool)> = r
            .lines
            .iter()
            .map(|l| (l.from.as_str(), l.text.as_str(), l.hash.as_deref(), l.off))
            .collect();
        assert_eq!(
            rows,
            [
                ("outbox", "fix waybar chip", Some("0123456789"), false),
                ("outbox", "same twice", Some("abcdefabcd"), false),
                ("outbox", "same twice", None, false),
                ("agent-runtime", "P6 intake review", None, false),
                ("game", "jump", None, true),
            ]
        );
        assert_eq!(r.lines[0].action.as_deref(), Some("file"));
        assert_eq!(
            render(&r).lines().take(3).collect::<Vec<_>>(),
            [
                "inbox-triage off; 5 lines waiting, 2 with a kept answer",
                "0123456789  outbox          fix waybar chip",
                "                            file on dotfiles: fix(waybar): x",
            ]
        );
        assert!(render(&r).ends_with("-           game            jump (inbox off)"));
    }

    #[test]
    fn a_report_that_cannot_be_read_says_why_and_the_lines_still_show() {
        let r = read(&fake(&all_readers(Err("no such command"))));
        assert_eq!(r.errors, ["no such command"]);
        assert_eq!(r.lines.len(), 5);
        assert!(r.lines.iter().all(|l| l.hash.is_none()));
        assert!(render(&r).contains("\nunreadable: no such command\n"));
    }
}
