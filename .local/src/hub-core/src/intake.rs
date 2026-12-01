//! The intake view (`agentctl intake`, the `intake` row of `action_table`): what waits to be filed
//! and what gates it, one line a part, composed from the readers that own each part and copying
//! none of their data. A part that cannot be read says why on its own line; the rest still print.
//!
//! - outbox: `notes outbox show --json` (`outbox::doc`)
//! - inbox: each project's `## Inbox` count from `notes board --json` (`tasks::feed`)
//! - cap today: `notes ingest cap --days 1 --json`, the daily intake cap per board
//! - queue: `agent-queue admission --json`, what can start and the adds held today
//! - runners: the inbox-* runners' switches from `agentctl list --json`

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::gateway::Conf;
use crate::session_actions::Runner;

/// Every command the view runs, each a read.
pub const READS: [&[&str]; 5] = [
    &["notes", "outbox", "show", "--json"],
    &["notes", "board", "--json"],
    CAP,
    ADMISSION,
    RUNNERS,
];
const CAP: &[&str] = &["notes", "ingest", "cap", "--days", "1", "--json"];
const ADMISSION: &[&str] = &["agent-queue", "admission", "--json"];
/// `agentctl list --json`, which the intake review reads for the runner's switch too.
pub(crate) const RUNNERS: &[&str] = &["agentctl", "list", "--json"];

/// The runners that work the intake share this prefix (`inbox-triage`, `inbox-plan`, ...).
const RUNNER_PREFIX: &str = "inbox-";

/// One board's cap line as `notes ingest cap --json` prints it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Cap {
    pub date: String,
    pub project: String,
    pub cap: u64,
    pub admitted: u64,
    pub refused: u64,
}

/// What `agent-queue admission --json` prints, the parts the view reads.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Admission {
    pub on: bool,
    pub runnable: u64,
    pub limit: u64,
    pub day: Day,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Day {
    pub held: u64,
    pub why: BTreeMap<String, u64>,
}

/// Each part, or why it could not be read.
#[derive(Clone, Debug, PartialEq)]
pub struct Intake {
    pub waiting: Result<usize, String>,
    /// `(project, lines)` for each project with a line waiting, most first.
    pub inbox: Result<Vec<(String, usize)>, String>,
    pub caps: Result<Vec<Cap>, String>,
    pub admission: Result<Admission, String>,
    /// `(runner, on)`, in `agentctl list` order.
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
        caps: run(runner, CAP).and_then(|out| {
            out.lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| json::<Cap>(CAP, l))
                .collect()
        }),
        admission: run(runner, ADMISSION).and_then(|o| json(ADMISSION, &o)),
        runners: run(runner, RUNNERS)
            .and_then(|o| json::<Vec<Conf>>(RUNNERS, &o))
            .map(|confs| {
                confs
                    .into_iter()
                    .filter(|c| c.name.starts_with(RUNNER_PREFIX))
                    .map(|c| (c.name, c.enabled))
                    .collect()
            }),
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
        line("cap today", &i.caps, |v| {
            none_or(
                v.iter()
                    .map(|c| match c.refused {
                        0 => format!("{} {}/{}", c.project, c.admitted, c.cap),
                        r => format!("{} {}/{}, {r} refused", c.project, c.admitted, c.cap),
                    })
                    .collect(),
                "; ",
                "no board admitted or refused a row today",
            )
        }),
        line("queue", &i.admission, |a| {
            let why = none_or(
                a.day.why.iter().map(|(k, n)| format!("{k} {n}")).collect(),
                ", ",
                "",
            );
            let held = match (a.day.held, why.is_empty()) {
                (0, _) => "no adds held today".to_string(),
                (n, true) => format!("{n} adds held today"),
                (n, false) => format!("{n} adds held today ({why})"),
            };
            match a.on {
                true => format!("{} of {} can start; {held}", a.runnable, a.limit),
                false => format!("{} can start, admission off; {held}", a.runnable),
            }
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

    fn fake(out: [Result<&str, &str>; 5]) -> Fake {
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
    const CAPS: &str = "{\"date\":\"2026-11-30\",\"project\":\"agent-runtime\",\"cap\":10,\"admitted\":4,\"refused\":1}\n{\"date\":\"2026-11-30\",\"project\":\"gungan\",\"cap\":10,\"admitted\":10,\"refused\":0}\n";
    const ADMIT: &str = r#"{"on":true,"runnable":1,"limit":30,"held_7d":177,"day":{"held":26,"why":{"cap":26}},"admits":true}"#;
    const LIST: &str = r#"[{"name":"dream","enabled":true},{"name":"inbox-triage","enabled":true},{"name":"inbox-size","enabled":false}]"#;

    #[test]
    fn each_part_is_one_line_from_its_reader() {
        let f = fake([Ok(OUTBOX), Ok(BOARD), Ok(CAPS), Ok(ADMIT), Ok(LIST)]);
        assert_eq!(
            render(&read(&f)),
            "outbox      3 waiting\n\
             inbox       agent-runtime 42, trader 2\n\
             cap today   agent-runtime 4/10, 1 refused; gungan 10/10\n\
             queue       1 of 30 can start; 26 adds held today (cap 26)\n\
             runners     inbox-triage on, inbox-size off"
        );
    }

    #[test]
    fn a_part_that_cannot_be_read_says_why_and_the_rest_still_print() {
        let f = fake([
            Ok(OUTBOX),
            Err("notes: no profile"),
            Ok(""),
            Ok("not json"),
            Ok(LIST),
        ]);
        let out = render(&read(&f));
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[0], "outbox      3 waiting");
        assert_eq!(lines[1], "inbox       unreadable: notes: no profile");
        assert_eq!(
            lines[2],
            "cap today   no board admitted or refused a row today"
        );
        assert!(lines[3].starts_with("queue       unreadable: agent-queue admission --json:"));
        assert_eq!(lines[4], "runners     inbox-triage on, inbox-size off");
    }

    #[test]
    fn admission_off_and_nothing_held_read_plainly() {
        let f = fake([
            Ok(OUTBOX),
            Ok(r#"{"projects":[]}"#),
            Ok(CAPS),
            Ok(r#"{"on":false,"runnable":4,"limit":0,"day":{"held":0,"why":{}}}"#),
            Ok("[]"),
        ]);
        let out = render(&read(&f));
        assert!(out.contains("inbox       none waiting"), "{out}");
        assert!(
            out.contains("queue       4 can start, admission off; no adds held today"),
            "{out}"
        );
        assert!(out.contains("runners     no inbox-* runner"), "{out}");
    }
}
