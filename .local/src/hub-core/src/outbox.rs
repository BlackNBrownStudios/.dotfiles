//! The outbox's reader (Daily's outbox view), for both hub surfaces: the outbox as the editor holds it
//! (`notes outbox show --json`) and what intake did today (`notes log --day <today> --json`, the
//! chain event log `status/inbox.md` is drawn from). The writer is `notes outbox put --base`, run
//! by agent-web, which this reader never calls: a read cannot change the file.

use crate::display::Shown;
use crate::links::{Kind, Link};
use crate::session_actions::Runner;
use crate::table::{Row, Val};
use crate::vocab::Level;
use serde::{Deserialize, Serialize};

/// The intake steps "Handled today" lists. `moved` (outbox -> an inbox) is left out: the same
/// sweep files the line a moment later, and the filing is the step that names the row.
const HANDLED: [&str; 6] = ["filed", "dup", "planned", "left", "asked", "refused"];

/// The outbox as `notes outbox show --json` prints it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Doc {
    pub path: String,
    /// What `put --base` takes: the items' hash when they were read.
    pub hash: String,
    /// The `## Outbox` items, the markdown the page edits.
    #[serde(rename = "text")]
    pub body_md: String,
    /// Lines the sweep has not taken yet.
    pub waiting: usize,
    /// The intake tags a line may carry, notes-cli's one table (`notes outbox tags`).
    pub tags: Vec<Tag>,
}

/// One intake tag: what is typed and what it does.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tag {
    pub tag: String,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub does: Shown,
}

/// One intake step from the chain event log.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub ts: String,
    /// The intake step: `filed`, `dup`, `left` and the rest of [`HANDLED`].
    #[serde(rename = "action")]
    pub verb: String,
    pub from: String,
    pub to: String,
    pub lane: String,
    /// The line's words.
    #[serde(deserialize_with = "crate::display::read::note")]
    pub text: Shown,
    pub id: Option<String>,
    /// How the sweep decided it, or why the line stayed.
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub why: Option<Shown>,
    /// The first row's words as filed.
    #[serde(deserialize_with = "crate::display::read::name_opt")]
    pub row: Option<Shown>,
    /// Who wrote it: `inbox-triage`, a session, a queue item, `human`.
    pub by: String,
}

/// Handled today is a table on the shared table (docs/dashboards.md rule 7): the chip is the
/// step's action, and a bare word searches the line, its why and who wrote it. A `left` or
/// `refused` step is the warm one, the lines a person has to look at.
impl Row for Step {
    const COLUMNS: &'static [&'static str] = &[
        "when", "action", "project", "id", "line", "why", "lane", "by",
    ];
    const STATES: &'static [&'static str] =
        &["all", "filed", "dup", "planned", "left", "asked", "refused"];
    const FACETS: &'static [&'static str] = &["project", "lane", "by"];
    const KEY: &'static [&'static str] = &["when", "action", "line"];
    const HIDE_EMPTY: bool = true;
    const LEAD: &'static str = "line";
    const GLANCE: &'static [&'static str] = &["action", "when"];
    const STATUS: &'static str = "action";
    const LEGEND: &'static [(&'static str, &'static str)] = &[
        ("filed", "the line became a row on a board"),
        ("dup", "the line matched a row already filed"),
        ("planned", "the line went into a plan"),
        ("left", "the sweep left the line in place, and says why"),
        ("asked", "the sweep asked the human about the line"),
        ("refused", "the line was turned away, and says why"),
    ];

    fn val(&self, col: &str) -> Val {
        match col {
            "when" => Val::word(&self.ts),
            "action" => Val::word(&self.verb),
            "project" => Val::word(&self.to),
            "id" => self.id.as_deref().map_or(Val::None, Val::word),
            "line" => Val::word(self.text.full()),
            "why" => self.why.as_ref().map_or(Val::None, |w| Val::word(w.full())),
            "lane" => Val::word(&self.lane),
            "by" => Val::word(&self.by),
            _ => Val::None,
        }
    }

    fn in_state(&self, state: &str) -> bool {
        self.verb == state
    }

    fn link(&self, col: &str) -> Option<Link> {
        (col == "project" && !self.to.is_empty()).then(|| Link::to(Kind::Project, &self.to))
    }

    fn tone(&self, chip: &str) -> Option<Level> {
        matches!(chip, "left" | "refused").then_some(Level::Warn)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct View {
    pub doc: Doc,
    /// Today's steps, newest first.
    pub handled: Vec<Step>,
    /// `3 filed, 1 left`: one count per action, in [`HANDLED`] order, zeros left out.
    pub counts: Shown,
}

/// The outbox alone; agent-web reads its path to know which directory to watch.
pub fn doc(runner: &dyn Runner) -> Result<Doc, String> {
    let argv = ["notes", "outbox", "show", "--json"].map(String::from);
    parse_doc(&runner.run(&argv)?)
}

/// A doc as `show --json` and `put` print it.
pub fn parse_doc(json: &str) -> Result<Doc, String> {
    serde_json::from_str(json).map_err(|e| format!("notes outbox show --json: {e}"))
}

pub fn read(runner: &dyn Runner, today: &str) -> Result<View, String> {
    let doc = doc(runner)?;
    Ok(build(doc, &log(runner, today)))
}

/// The day's record as `notes log --day --json` prints it. A day with no record yet is an empty
/// log, not an error for the page.
pub fn log(runner: &dyn Runner, today: &str) -> String {
    let argv = ["notes", "log", "--day", today, "--json"].map(String::from);
    runner.run(&argv).unwrap_or_default()
}

/// The intake steps of the record's JSON lines, newest first; a line that does not parse, and a
/// step the page does not list, is skipped.
pub fn steps(log: &str) -> Vec<Step> {
    let mut handled: Vec<Step> = log
        .lines()
        .filter_map(|l| serde_json::from_str::<Step>(l).ok())
        .filter(|s| HANDLED.contains(&s.verb.as_str()))
        .collect();
    handled.reverse();
    handled
}

/// The view from the doc and the record's JSON lines.
pub fn build(doc: Doc, log: &str) -> View {
    let handled = steps(log);
    let counts = HANDLED
        .iter()
        .filter_map(|a| {
            let n = handled.iter().filter(|s| s.verb == *a).count();
            (n > 0).then(|| format!("{n} {a}"))
        })
        .collect::<Vec<_>>()
        .join(", ");
    View {
        counts: Shown::note(&counts),
        doc,
        handled,
    }
}

/// `HH:MM` of an RFC 3339 stamp, or the stamp when it has no time.
pub fn clock(ts: &str) -> &str {
    ts.get(11..16).unwrap_or(ts)
}

/// One step as the page says it: `filed ar-12 in agent-runtime: <words>`, or
/// `left: <words> (why: ...)`.
pub fn say(s: &Step) -> String {
    let id = s.id.as_deref().map(|i| format!(" {i}")).unwrap_or_default();
    let place = if s.to.is_empty() {
        String::new()
    } else {
        format!(" in {}", s.to)
    };
    let why = s
        .why
        .as_ref()
        .filter(|w| !w.is_empty())
        .map(|w| format!(" (why: {})", w.full()))
        .unwrap_or_default();
    format!("{}{id}{place}: {}{why}", s.verb, s.text.full())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(String, Result<String, String>);
    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            if argv[1] == "outbox" {
                assert_eq!(argv, ["notes", "outbox", "show", "--json"]);
                return Ok(self.0.clone());
            }
            assert_eq!(argv, ["notes", "log", "--day", "2026-11-05", "--json"]);
            self.1.clone()
        }
    }

    const LOG: &str = r#"{"ts":"2026-11-05T07:20:39-08:00","action":"moved","from":"outbox","to":"demo","lane":"","text":"one"}
{"ts":"2026-11-05T07:20:44-08:00","action":"filed","from":"demo","to":"demo","lane":"agent","text":"one","id":"de-3"}
not json
{"ts":"2026-11-05T08:00:00-08:00","action":"edited","from":"demo","to":"","lane":"","text":"x"}
{"ts":"2026-11-05T09:10:00-08:00","action":"left","from":"outbox","to":"","lane":"","text":"tidy stuff","why":"too vague"}"#;

    #[test]
    fn the_doc_and_todays_intake_steps_newest_first() {
        let doc = r##"{"path":"/n/outbox.md","hash":"ab","text":"- [ ] two","waiting":1,"tags":[{"tag":"#ask","does":"a quick answer"}]}"##;
        let v = read(&Fake(doc.into(), Ok(LOG.into())), "2026-11-05").unwrap();
        assert_eq!(v.doc.hash, "ab");
        assert_eq!(v.doc.body_md, "- [ ] two");
        assert_eq!(
            v.doc.tags,
            [Tag {
                tag: "#ask".into(),
                does: Shown::note("a quick answer")
            }]
        );
        let said: Vec<String> = v.handled.iter().map(say).collect();
        assert_eq!(
            said,
            [
                "left: tidy stuff (why: too vague)",
                "filed de-3 in demo: one"
            ],
            "moved and edited are not intake steps here; a torn line is skipped"
        );
        assert_eq!(v.counts, "1 filed, 1 left");
        assert_eq!(clock(&v.handled[0].ts), "09:10");
    }

    #[test]
    fn no_record_today_is_an_empty_log_and_a_bad_doc_says_which_command() {
        let doc = r#"{"path":"p","hash":"h","text":"","waiting":0}"#;
        let v = read(&Fake(doc.into(), Err("no record".into())), "2026-11-05").unwrap();
        assert!(v.handled.is_empty());
        assert_eq!(v.counts, "");
        let e = read(&Fake("nope".into(), Ok(String::new())), "2026-11-05").unwrap_err();
        assert!(e.starts_with("notes outbox show --json"), "{e}");
    }
}
