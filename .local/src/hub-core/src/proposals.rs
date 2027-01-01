//! What analysis streams propose to the human: the open records of `agent-propose`, its only
//! writer, for Home's Proposals section on both surfaces. An accept or a reject goes through
//! the same CLI, which runs the verb, so neither surface decides what a proposal does.

use serde::{Deserialize, Serialize};

use crate::session_actions::{argv, Runner};
use crate::table::{Row, Sum, Val};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Proposal {
    pub id: String,
    pub stream: String,
    pub project: String,
    #[serde(deserialize_with = "crate::display::read::name")]
    pub title: crate::display::Shown,
    #[serde(deserialize_with = "crate::display::read::note")]
    pub why: crate::display::Shown,
    /// The file or record the proposal rests on.
    #[serde(rename = "evidence")]
    pub evidence_ref: String,
    pub verb: String,
    /// What an accept will run, from the CLI that runs it, shown exactly.
    #[serde(rename = "does")]
    pub command: String,
    pub created: String,
    pub expires: String,
    /// Why the last accept failed; such a proposal stays open.
    #[serde(deserialize_with = "crate::display::read::note_opt")]
    pub error: Option<crate::display::Shown>,
}

impl Proposal {
    /// When it was filed, in epoch seconds.
    pub fn at(&self) -> Option<i64> {
        chrono::DateTime::parse_from_rfc3339(&self.created)
            .ok()
            .map(|t| t.timestamp())
    }
}

/// The Proposals table on both surfaces. A chip is what an accept does.
impl Row for Proposal {
    const COLUMNS: &'static [&'static str] = &["stream", "project", "proposal", "created", "verb"];
    const STATES: &'static [&'static str] = &["all", "queue", "row", "mem0", "none"];
    const FACETS: &'static [&'static str] = &["stream", "project"];
    const KEY: &'static [&'static str] = &["project", "stream", "proposal"];
    const LEAD: &'static str = "proposal";
    const GLANCE: &'static [&'static str] = &["stream", "project"];

    fn val(&self, col: &str) -> Val {
        let text = |s: &str| Val::Text(s.to_string());
        match col {
            "stream" => text(&self.stream),
            "project" => text(&self.project),
            "proposal" => text(self.title.full()),
            "verb" => text(&self.verb),
            "created" => self.at().map_or(Val::None, |t| Val::Num(t as f64)),
            _ => Val::None,
        }
    }

    fn in_state(&self, s: &str) -> bool {
        self.verb == s
    }
}

/// The CLI this module reads and writes through.
const CLI: &str = "agent-propose";

/// The open proposals, newest first.
pub fn read(runner: &dyn Runner) -> Result<Vec<Proposal>, String> {
    let out = runner.run(&argv(&[CLI, "list", "--json"]))?;
    let mut rows: Vec<Proposal> =
        serde_json::from_str(&out).map_err(|e| format!("agent-propose list: {e}"))?;
    rows.reverse();
    Ok(rows)
}

/// "12 from 4 streams", worded once for both surfaces.
pub fn heading(rows: &[Proposal]) -> String {
    let mut streams: Vec<&str> = rows.iter().map(|p| p.stream.as_str()).collect();
    streams.sort_unstable();
    streams.dedup();
    let word = if streams.len() == 1 {
        "stream"
    } else {
        "streams"
    };
    format!("{} from {} {word}", rows.len(), streams.len())
}

/// One stream of the open proposals as Home draws it: its count and how old they are, so a wall
/// of one stream's proposals is one row and the records open from it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct StreamRow {
    pub stream: String,
    /// The one project its proposals name, else "N projects".
    pub project: String,
    pub count: usize,
    /// When the newest and the oldest were filed, in epoch seconds; None when none parses.
    pub newest: Option<i64>,
    pub oldest: Option<i64>,
}

/// Home's streams are a table on the shared table (docs/dashboards.md rule 7): one row a stream,
/// searched, filtered by project and sorted by count or age. `newest` and `oldest` are epoch
/// seconds, so the sort is the age.
impl Row for StreamRow {
    const COLUMNS: &'static [&'static str] = &["stream", "project", "newest", "oldest", "count"];
    const STATES: &'static [&'static str] = &["all"];
    const FACETS: &'static [&'static str] = &["project"];
    const KEY: &'static [&'static str] = &["project", "stream"];
    const SUMS: &'static [(&'static str, Sum)] = &[("count", Sum::Count)];
    const LEAD: &'static str = "stream";
    const GLANCE: &'static [&'static str] = &["project", "count"];

    fn val(&self, col: &str) -> Val {
        match col {
            "stream" => Val::word(&self.stream),
            "project" => Val::word(&self.project),
            "newest" => self.newest.map(|t| t as f64).into(),
            "oldest" => self.oldest.map(|t| t as f64).into(),
            "count" => Val::Num(self.count as f64),
            _ => Val::None,
        }
    }

    fn in_state(&self, _state: &str) -> bool {
        true
    }
}

/// The open proposals one row per stream, the stream with the newest proposal first.
pub fn by_stream(rows: &[Proposal]) -> Vec<StreamRow> {
    let mut out: Vec<(StreamRow, Vec<&str>)> = vec![];
    for p in rows {
        let at = p.at();
        let i = out
            .iter()
            .position(|(r, _)| r.stream == p.stream)
            .unwrap_or_else(|| {
                let row = StreamRow {
                    stream: p.stream.clone(),
                    project: String::new(),
                    count: 0,
                    newest: None,
                    oldest: None,
                };
                out.push((row, vec![]));
                out.len() - 1
            });
        let (r, projects) = &mut out[i];
        r.count += 1;
        r.newest = r.newest.max(at);
        r.oldest = match (r.oldest, at) {
            (Some(o), Some(t)) => Some(o.min(t)),
            (o, t) => o.or(t),
        };
        if !projects.contains(&p.project.as_str()) {
            projects.push(&p.project);
        }
    }
    let mut out: Vec<StreamRow> = out
        .into_iter()
        .map(|(mut r, projects)| {
            r.project = match projects[..] {
                [one] => one.to_string(),
                _ => format!("{} projects", projects.len()),
            };
            r
        })
        .collect();
    out.sort_by_key(|r| std::cmp::Reverse(r.newest));
    out
}

fn is_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub(crate) fn decision_argv(verb: &str, id: &str) -> Result<Vec<String>, String> {
    if !is_id(id) {
        return Err("bad proposal id".into());
    }
    Ok(argv(&[CLI, verb, id]))
}

/// `agent-propose accept <id>`: runs the proposal's verb, then records the decision.
pub fn accept(runner: &dyn Runner, id: &str) -> Result<String, String> {
    runner.run(&decision_argv("accept", id)?)
}

/// `agent-propose reject <id>`: records the decision; the verb never runs.
pub fn reject(runner: &dyn Runner, id: &str) -> Result<String, String> {
    runner.run(&decision_argv("reject", id)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::table::View;
    use std::cell::RefCell;

    struct Fake {
        out: Result<String, String>,
        calls: RefCell<Vec<Vec<String>>>,
    }

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.calls.borrow_mut().push(argv.to_vec());
            self.out.clone()
        }
    }

    fn fake(out: Result<&str, &str>) -> Fake {
        Fake {
            out: out.map(String::from).map_err(String::from),
            calls: RefCell::default(),
        }
    }

    const LIST: &str = r#"[
      {"id":"aa","stream":"dream","project":"dotfiles","title":"Keep plain tables","verb":"none",
       "does":"nothing runs: the decision is recorded","created":"2026-10-21T10:00:00Z","key":"k"},
      {"id":"bb","stream":"ci-failures","project":"playground","title":"Own the Multi timeout",
       "verb":"queue","does":"agent-queue add --project playground -- x","error":"it failed",
       "created":"2026-11-05T10:00:00Z"}]"#;

    #[test]
    fn read_is_newest_first_and_keeps_what_accept_runs() {
        let rows = read(&fake(Ok(LIST))).unwrap();
        assert_eq!(rows[0].id, "bb");
        assert_eq!(rows[0].command, "agent-queue add --project playground -- x");
        assert_eq!(
            rows[0].error.as_ref().map(crate::display::Shown::full),
            Some("it failed")
        );
        assert_eq!(rows[1].error, None);
    }

    #[test]
    fn a_failed_read_says_why() {
        assert_eq!(read(&fake(Err("no jq"))).unwrap_err(), "no jq");
        assert!(read(&fake(Ok("not json")))
            .unwrap_err()
            .starts_with("agent-propose list:"));
    }

    #[test]
    fn heading_counts_rows_and_streams() {
        let rows = read(&fake(Ok(LIST))).unwrap();
        assert_eq!(heading(&rows), "2 from 2 streams");
        assert_eq!(heading(&rows[..1]), "1 from 1 stream");
    }

    #[test]
    fn a_stream_is_one_row_with_its_count_and_ages_and_the_newest_stream_leads() {
        let p = |stream: &str, project: &str, created: &str| Proposal {
            stream: stream.into(),
            project: project.into(),
            created: created.into(),
            ..Default::default()
        };
        let rows = [
            p("ci-failures", "unity", "2026-11-15T10:00:00Z"),
            p("dream", "dotfiles", "2026-11-22T10:00:00Z"),
            p("ci-failures", "unity", "2026-11-21T10:00:00Z"),
            p("ci-failures", "other", "not a time"),
        ];
        let got = by_stream(&rows);
        let at = |c: &str| p("", "", c).at();
        assert_eq!(
            got.iter()
                .map(|r| (r.stream.as_str(), r.count))
                .collect::<Vec<_>>(),
            [("dream", 1), ("ci-failures", 3)]
        );
        assert_eq!(got[0].project, "dotfiles");
        assert_eq!(got[1].project, "2 projects");
        assert_eq!(
            (got[1].newest, got[1].oldest),
            (at("2026-11-21T10:00:00Z"), at("2026-11-15T10:00:00Z"))
        );
        assert!(by_stream(&[]).is_empty());
    }

    #[test]
    fn the_table_filters_by_verb_and_column_and_sorts_by_time() {
        let rows = read(&fake(Ok(LIST))).unwrap();
        let ids =
            |v: View| -> Vec<String> { v.apply(&rows).iter().map(|p| p.id.clone()).collect() };
        let view = |q, s, sort, dir| View::new::<Proposal>(q, s, sort, dir);
        assert_eq!(ids(view("", "queue", "", "")), ["bb"]);
        assert_eq!(ids(view("project:dot", "", "", "")), ["aa"]);
        assert_eq!(ids(view("", "", "created", "asc")), ["aa", "bb"]);
    }

    #[test]
    fn the_streams_table_filters_by_project_searches_the_name_and_sorts_by_count() {
        let row = |stream: &str, project: &str, count: usize| StreamRow {
            stream: stream.into(),
            project: project.into(),
            count,
            newest: Some(10),
            oldest: Some(5),
        };
        let rows = [
            row("dream", "dotfiles", 2),
            row("ci-failures", "unity", 7),
            row("docs-cleanup", "dotfiles", 4),
        ];
        let names = |q: &str, sort: &str, dir: &str| -> Vec<String> {
            View::new::<StreamRow>(q, "", sort, dir)
                .apply(&rows)
                .iter()
                .map(|r| r.stream.clone())
                .collect()
        };
        assert_eq!(names("project:unity", "", ""), ["ci-failures"]);
        assert_eq!(
            names("fail", "", ""),
            ["ci-failures"],
            "a bare word finds a stream"
        );
        assert_eq!(
            names("", "count", "desc"),
            ["ci-failures", "docs-cleanup", "dream"]
        );
        assert_eq!(
            names("project:dotfiles", "count", "asc"),
            ["dream", "docs-cleanup"]
        );
    }

    #[test]
    fn accept_and_reject_each_run_their_own_verb() {
        let f = fake(Ok("ok"));
        accept(&f, "0a1b").unwrap();
        reject(&f, "0a1b").unwrap();
        let calls = f.calls.borrow();
        assert_eq!(calls[0], ["agent-propose", "accept", "0a1b"]);
        assert_eq!(calls[1], ["agent-propose", "reject", "0a1b"]);
    }

    #[test]
    fn a_bad_id_never_reaches_the_cli() {
        let f = fake(Ok("ok"));
        for id in ["", "--by", "../x", "0A"] {
            assert!(accept(&f, id).is_err(), "{id}");
        }
        assert!(f.calls.borrow().is_empty());
    }
}
