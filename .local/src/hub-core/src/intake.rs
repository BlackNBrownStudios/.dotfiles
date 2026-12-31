//! The intake view (`kblab intake view`, the `intake` row of `action_table`): what waits to be filed
//! and what gates it, one line a part, composed from the readers that own each part and copying
//! none of their data. A part that cannot be read says why on its own line; the rest still print.
//!
//! - outbox: `notes outbox show --json` (`outbox::doc`)
//! - inbox: each project's `## Inbox` count from `notes board --json` (`tasks::feed`)
//! - queue: `agent-queue admission --json`, what can start and the adds sent to the board this week
//! - runners: the inbox-* runners' switches (`fleet::switches`)

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::session_actions::Runner;

/// Every command the view runs, each a read.
pub const READS: [&[&str]; 3] = [
    &["notes", "outbox", "show", "--json"],
    &["notes", "board", "--json", "--waiting"],
    ADMISSION,
];
const ADMISSION: &[&str] = &["agent-queue", "admission", "--json"];

/// The runners that work the intake share this prefix (`inbox-triage`, `inbox-plan`, ...).
const RUNNER_PREFIX: &str = "inbox-";

/// What `agent-queue admission --json` prints, the parts the view reads.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Admission {
    pub runnable: u64,
    pub boarded_7d: u64,
}

/// Each part, or why it could not be read.
#[derive(Clone, Debug, PartialEq)]
pub struct Intake {
    pub waiting: Result<usize, String>,
    /// `(project, lines)` for each project with a line waiting, most first.
    pub inbox: Result<Vec<(String, usize)>, String>,
    pub admission: Result<Admission, String>,
    /// `(runner, on)`, by name.
    pub runners: Result<Vec<(String, bool)>, String>,
}

pub(crate) fn run(runner: &dyn Runner, argv: &[&str]) -> Result<String, String> {
    let argv: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
    runner.run(&argv)
}

pub(crate) fn json<T: for<'de> Deserialize<'de>>(argv: &[&str], out: &str) -> Result<T, String> {
    serde_json::from_str(out.trim()).map_err(|e| format!("{}: {e}", argv.join(" ")))
}

pub fn read(runner: &dyn Runner) -> Intake {
    read_with(
        runner,
        crate::fleet::switches(&crate::fleet::Paths::from_env(), RUNNER_PREFIX),
    )
}

/// `read`, with the intake runners' switches given.
fn read_with(runner: &dyn Runner, runners: Result<Vec<(String, bool)>, String>) -> Intake {
    Intake {
        waiting: crate::outbox::doc(runner).map(|d| d.waiting),
        inbox: crate::tasks::feed(runner).map(|f| {
            // A project on two notes profiles is one project here: its lines are summed.
            let mut by: BTreeMap<String, usize> = BTreeMap::new();
            for p in f.projects.into_iter().filter(|p| p.inbox > 0) {
                *by.entry(p.project).or_default() += p.inbox;
            }
            let mut v: Vec<(String, usize)> = by.into_iter().collect();
            v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            v
        }),
        admission: run(runner, ADMISSION).and_then(|o| json(ADMISSION, &o)),
        runners,
    }
}

fn line<T>(label: &str, part: &Result<T, String>, show: impl Fn(&T) -> String) -> String {
    let body = match part {
        Ok(v) => show(v),
        Err(e) => format!("unreadable: {e}"),
    };
    format!("{label:<12}{body}")
}

fn none_or(parts: Vec<String>, sep: &str, none: &str) -> String {
    if parts.is_empty() {
        none.to_string()
    } else {
        parts.join(sep)
    }
}

/// The view, one line a part.
pub fn render(i: &Intake) -> String {
    [
        line("outbox", &i.waiting, |n| format!("{n} waiting")),
        line("inbox", &i.inbox, |v| {
            none_or(
                v.iter().map(|(p, n)| format!("{p} {n}")).collect(),
                ", ",
                "none waiting",
            )
        }),
        line("queue", &i.admission, |a| {
            format!(
                "{} can start; {} sent to the board this week",
                a.runnable, a.boarded_7d
            )
        }),
        line("runners", &i.runners, |v| {
            none_or(
                v.iter()
                    .map(|(n, on)| format!("{n} {}", if *on { "on" } else { "off" }))
                    .collect(),
                ", ",
                "no inbox-* runner",
            )
        }),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers each reader with its canned output; any other command fails the test.
    struct Fake(BTreeMap<String, Result<String, String>>);

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0
                .get(&argv.join(" "))
                .cloned()
                .unwrap_or_else(|| panic!("the view ran {argv:?}, which is not a reader"))
        }
    }

    fn fake(out: [Result<&str, &str>; 3]) -> Fake {
        Fake(
            READS
                .iter()
                .zip(out)
                .map(|(argv, o)| {
                    (
                        argv.join(" "),
                        o.map(str::to_string).map_err(str::to_string),
                    )
                })
                .collect(),
        )
    }

    const OUTBOX: &str =
        r#"{"path":"/n/outbox.md","hash":"h","text":"- a\n","waiting":3,"tags":[]}"#;
    const BOARD: &str = r#"{"today":"2026-11-30","projects":[
        {"profile":"home","project":"trader","inbox":1},
        {"profile":"work","project":"trader","inbox":1},
        {"profile":"home","project":"quiet","inbox":0},
        {"profile":"home","project":"agent-runtime","inbox":42}],"rows":[],"done":[]}"#;
    const ADMIT: &str = r#"{"runnable":1,"boarded_7d":26,"underway_7d":3}"#;

    fn switches() -> Result<Vec<(String, bool)>, String> {
        Ok(vec![
            ("inbox-size".into(), false),
            ("inbox-triage".into(), true),
        ])
    }

    #[test]
    fn each_part_is_one_line_from_its_reader() {
        let f = fake([Ok(OUTBOX), Ok(BOARD), Ok(ADMIT)]);
        assert_eq!(
            render(&read_with(&f, switches())),
            "outbox      3 waiting\n\
             inbox       agent-runtime 42, trader 2\n\
             queue       1 can start; 26 sent to the board this week\n\
             runners     inbox-size off, inbox-triage on"
        );
    }

    #[test]
    fn a_part_that_cannot_be_read_says_why_and_the_rest_still_print() {
        let f = fake([Ok(OUTBOX), Err("notes: no profile"), Ok("not json")]);
        let out = render(&read_with(&f, switches()));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0], "outbox      3 waiting");
        assert_eq!(lines[1], "inbox       unreadable: notes: no profile");
        assert!(lines[2].starts_with("queue       unreadable: agent-queue admission --json:"));
        assert_eq!(lines[3], "runners     inbox-size off, inbox-triage on");
    }

    #[test]
    fn nothing_sent_to_the_board_reads_plainly() {
        let f = fake([
            Ok(OUTBOX),
            Ok(r#"{"projects":[]}"#),
            Ok(r#"{"runnable":4,"boarded_7d":0,"underway_7d":0}"#),
        ]);
        let out = render(&read_with(&f, Ok(vec![])));
        assert!(out.contains("inbox       none waiting"), "{out}");
        assert!(
            out.contains("queue       4 can start; 0 sent to the board this week"),
            "{out}"
        );
        assert!(out.contains("runners     no inbox-* runner"), "{out}");
    }
}
