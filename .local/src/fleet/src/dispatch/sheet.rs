//! The decision sheet (plan naur P4, ar-7826): every agent row only the human can decide is one line on
//! its board's one open sheet, an approval ask (never judged) that offers start, sheet or leave per line
//! and never drop, since only the human drops a row (notes ptask drop). SHEET_Q opens its question, which
//! is how a reader tells a sheet from any other ask (ask/due.rs owns it). A row on it is gated
//! #ask/<sheet>/line, a gate no answer clears (line is no option), so every answer is settled line by
//! line (reconcile.sh settle_sheet_line). A project dispatch does not list, or has off, is one line for
//! all those rows, each gated #ask/<sheet>/project (`Sheets::project`): start the project, or its rows go
//! to its Inbox. The rows' gates are the record of which sheets are open; there is no store of its own.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), for reconcile.sh's settle:
//! sheet-join --profile P --project P --id ID --rec R --text T [--gate OLD] [--sheet ASK]
//!     the board on stdin; the row as a line of the board's open sheet (ASK first, the one this run joined), its sheet id printed; exit 1 when none took it
//! sheet-row --profile P --project P --id ID --body B [-- DETAIL...]
//!     the agent row handed to the human in place, each detail line on its brief; exit 1 when notes would not retag it

use super::closers::{self, BoardRow};
use super::key_text;
use super::op::{line, Ops};
use crate::ask::due::SHEET_Q;
use crate::ask::sys::{run, Opt};
use crate::call::need;
use crate::ere::Ere;
use crate::json::{self, Value};
use std::collections::HashMap;

pub(super) const OPS: &Ops = &[
    (
        "sheet-join",
        &[
            "--profile",
            "--project",
            "--id",
            "--rec",
            "--text",
            "--gate",
            "--sheet",
        ],
        0,
        |c| {
            let (prof, p, id) = (
                c.flag("--profile").unwrap_or(""),
                need(c, "--project")?,
                need(c, "--id")?,
            );
            let board = json::parse(&c.stdin_text()?).ok_or("sheet-join: the board is no JSON")?;
            let mut sheets = Sheets::default();
            if let Some(a) = c.flag("--sheet").filter(|a| !a.is_empty()) {
                sheets.of.insert(format!("{prof}/{p}"), a.to_string());
            }
            let (rec, text) = (need(c, "--rec")?, c.flag("--text").unwrap_or(""));
            let gate = c.flag("--gate").unwrap_or("");
            let at = Page {
                profile: prof,
                project: p,
            };
            if !sheets.join(at, id, rec, text, &board, gate) {
                return Ok(1);
            }
            Ok(line(sheets.of.remove(&format!("{prof}/{p}"))))
        },
    ),
    (
        "sheet-row",
        &["--profile", "--project", "--id", "--body"],
        usize::MAX,
        |c| {
            let (prof, p, id) = (
                c.flag("--profile").unwrap_or(""),
                need(c, "--project")?,
                need(c, "--id")?,
            );
            let body = c.flag("--body").unwrap_or("");
            Ok(i32::from(!to_human(prof, p, id, body, &c.words)))
        },
    ),
];

/// The sheet's options: recs takes each line's own recommendation.
const SHEET_OPTS: &str = "recs=take each line's recommendation, in brackets after its row id|start-all=an agent starts every row as it reads, your answer the approval|sheet-all=every row moves to your human sheet|leave-all=every row stays on the agent board as it is, and is not asked again";

/// What a sheet's terms mean, ahead of its first line.
pub(crate) const SHEET_CTX: &str = "Decision sheet terms: a line is one agent-board row only you can decide; start = an agent starts it as it reads, your answer the approval; sheet = it moves to your human sheet; leave = it stays on the agent board and no sheet asks about it again. Pick one option for every line, or name lines first, like \"gm-4 sheet, gm-9 leave, rest recs\"; a line your answer does not name goes on the next sheet. Only you drop a row: \"gm-4 drop\", or notes ptask drop. A project line (a project name, then \"project\" and its recommendation) is every row of a project dispatch does not list, has switched off or runs core work only on: \"<project> start\" = you start the project (its lab stage, its checkout, or its switch back on) and dispatch takes its rows; \"<project> inbox\" = its rows leave the agent board for the project Inbox, each \"reopen <id>\" to take it back; leave and sheet act on each of its rows, and recs takes its recommendation. Lines:";

/// How many row ids one project line names (mechanism: how long one sheet line reads, no dispatch policy).
const PROJECT_LINE_IDS: usize = 12;

/// A board: its profile (empty for notes' own default) and project.
#[derive(Clone, Copy)]
pub(super) struct Page<'a> {
    pub(super) profile: &'a str,
    pub(super) project: &'a str,
}

/// The sheet each `<profile>/<project>` joined this run: the board was read before it, so a second
/// line would otherwise open a sheet of its own.
#[derive(Default)]
pub(super) struct Sheets {
    of: HashMap<String, String>,
}

impl Sheets {
    /// Put the row on its board's one open sheet as a line of its own, gate #ask/<sheet>/line, `old`
    /// gate off in the same write. `rec` is start, sheet or leave, and may carry ", capability: <key>".
    pub(super) fn join(
        &mut self,
        at: Page,
        id: &str,
        rec: &str,
        text: &str,
        board: &Value,
        old: &str,
    ) -> bool {
        let line = format!("{id} ({rec}): {}", sheet_text(text));
        self.put(at, "line", &line, board, old, &[id.to_string()])
    }

    /// The rows a project line decides, one line on its board's open sheet (gate #ask/<sheet>/project):
    /// start the project or send its rows to its Inbox. `rec` is leave or inbox, which recs takes.
    pub(super) fn project(
        &mut self,
        at: Page,
        why: &str,
        board: &Value,
        rec: &str,
        ids: &[String],
    ) -> bool {
        let p = at.project;
        let mut named = ids
            .iter()
            .take(PROJECT_LINE_IDS)
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        if ids.len() > PROJECT_LINE_IDS {
            named += &format!(" and {} more", ids.len() - PROJECT_LINE_IDS);
        }
        let line = format!("{p} (project, {rec}): rows {named}: {}", sheet_text(why));
        self.put(at, "project", &line, board, "", ids)
    }

    /// One line on the board's one open sheet (agent-ask line), else a new sheet with it as the first
    /// line, each row gated #ask/<sheet>/<kind>, `gate` off in the same write. The gates go on before
    /// the line, so a row the board will not gate leaves no line on any sheet. False when no sheet takes
    /// the line or a row cannot be gated; a new sheet left with no row is cancelled.
    fn put(
        &mut self,
        at: Page,
        kind: &str,
        line: &str,
        board: &Value,
        gate: &str,
        ids: &[String],
    ) -> bool {
        let Page {
            profile: prof,
            project: p,
        } = at;
        let key = format!("{prof}/{p}");
        let lo = line_opts(kind, p);
        let mut gate = gate.to_string();
        let tries: Vec<String> = self
            .of
            .get(&key)
            .cloned()
            .into_iter()
            .chain(open(prof, p, board))
            .collect();
        for a in tries {
            let g = format!("ask/{a}/{kind}");
            if !gate_all(prof, p, &g, &gate, ids) {
                return false;
            }
            gate = g;
            let mut w = vec!["line"];
            if !lo.is_empty() {
                w.extend(["--options", &lo]);
            }
            w.extend([a.as_str(), line]);
            match crate::ask::TOOL.call(&w).run().rc {
                0 => {
                    self.of.insert(key, a);
                    return true;
                }
                // That sheet is closed, so try the next; any other: it is open and the write failed.
                1 => continue,
                _ => return false,
            }
        }
        let opts = if lo.is_empty() {
            SHEET_OPTS.to_string()
        } else {
            format!("{SHEET_OPTS}|{lo}")
        };
        let ctx = format!("{SHEET_CTX} - {line}");
        let q = format!("{SHEET_Q} start, move to your sheet, or leave each {p} agent row below?");
        let mut w = vec![
            "env",
            "-u",
            "CLAUDE_CODE_SESSION_ID",
            "-u",
            "TMUX",
            "-u",
            "TMUX_PANE",
            "-u",
            "AGENTCTL_NAME",
            "agent-ask",
            "post",
            "--kind",
            "approval",
            "--project",
            p,
        ];
        if !prof.is_empty() {
            w.extend(["--profile", prof]);
        }
        w.extend([
            "--options",
            &opts,
            "--recommend",
            "recs",
            "--why",
            "each line's recommendation follows the rule that put its row here",
            "--context",
            &ctx,
            "--",
            &q,
        ]);
        let posted = run(&w, &Opt::quiet());
        let aid = posted.out.lines().last().unwrap_or("").to_string();
        if !is_id(&aid) {
            return false;
        }
        if !gate_all(prof, p, &format!("ask/{aid}/{kind}"), &gate, ids) {
            let why = format!("fleet-dispatch could not gate row {} on it", ids.join(" "));
            crate::ask::TOOL.call(&["drop", &aid, &why]).run();
            return false;
        }
        self.of.insert(key, aid);
        true
    }
}

fn is_id(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A line's text: plain ASCII, no tag, at most 240 characters.
pub(super) fn sheet_text(s: &str) -> String {
    let plain: String = s.chars().filter(|c| (' '..='~').contains(c)).collect();
    let words = plain.split(' ').collect::<Vec<_>>();
    let mut out = String::new();
    // `(^| )#[^ ]+` goes, with the space before it; then runs of spaces squeeze to one.
    for (i, w) in words.iter().enumerate() {
        if w.starts_with('#') && w.len() > 1 {
            continue;
        }
        if i > 0 {
            out.push(' ');
        }
        out.push_str(w);
    }
    while out.contains("  ") {
        out = out.replace("  ", " ");
    }
    out.chars().take(240).collect()
}

/// The options a line of `kind` adds to its sheet: a project line's two answers, "<project> start"
/// and "<project> inbox" (sheet_pick reads both), so an answer naming one is an option agent-ask
/// answer takes (ar-10079); a row line none.
pub(crate) fn line_opts(kind: &str, p: &str) -> String {
    if kind != "project" {
        return String::new();
    }
    format!("{p} start=you start the project (its lab stage, its checkout) and dispatch lists its rows|{p} inbox=its rows leave the agent board for the project Inbox")
}

/// The sheets the board may have open: each ask an open agent row of that project and profile is
/// gated #ask/<id>/line or #ask/<id>/project on, unique and sorted.
fn open(prof: &str, p: &str, board: &Value) -> Vec<String> {
    let gate = Ere::new("^ask/[A-Za-z0-9_-]+/(line|project)$");
    let mut ids: Vec<String> = board
        .at("rows")
        .items()
        .iter()
        .filter(|r| {
            key_text(r, "project") == p
                && key_text(r, "profile") == prof
                && key_text(r, "owner") == "agent"
                && key_text(r, "state") == "open"
        })
        .flat_map(tags)
        .filter(|t| gate.is_match(t))
        .filter_map(|t| t.split('/').nth(1).map(String::from))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// A board row's tags, as cased as the board kept them.
pub(super) fn tags(r: &Value) -> Vec<String> {
    let t = match r.at("tags_cased") {
        Value::Null => r.at("tags"),
        t => t,
    };
    t.items().iter().map(Value::text).collect()
}

fn agent_row(prof: &str, p: &str) -> BoardRow {
    BoardRow {
        profile: prof.to_string(),
        project: p.to_string(),
        lane: "agent".into(),
        key: String::new(),
    }
}

/// Gate each row; at the first the board will not gate, the rows before it lose `g` again and it is
/// false, so a line holds all of its rows or none, and the next route joins them again.
fn gate_all(prof: &str, p: &str, g: &str, old: &str, ids: &[String]) -> bool {
    let row = agent_row(prof, p);
    for (n, id) in ids.iter().enumerate() {
        let mut w = vec!["tag", "--add", g];
        if !old.is_empty() && old != g {
            w.extend(["--remove", old]);
        }
        w.push(id);
        if !closers::notes(&row, &w, &Opt::silent()).ok() {
            for done in &ids[..n] {
                closers::notes(&row, &["tag", "--remove", g, done], &Opt::silent());
            }
            return false;
        }
    }
    true
}

/// Hand the agent row to the human: `ptask owner` retags it #owner/human in place, its id kept (so a
/// row gated #after/ on it still is), with each detail line (the capability that says why it is the
/// human's) added to its brief, then its #worker/ tags come off, so no worker takes it (ar-7683).
/// False when notes would not retag it.
pub(super) fn to_human(prof: &str, p: &str, id: &str, body: &str, details: &[String]) -> bool {
    let row = BoardRow {
        profile: prof.to_string(),
        project: p.to_string(),
        lane: String::new(),
        key: String::new(),
    };
    let mut w = vec!["owner", id, "human"];
    for d in details {
        w.extend(["--detail", d.as_str()]);
    }
    if !closers::notes(&row, &w, &Opt::silent()).ok() {
        return false;
    }
    for g in body
        .split_whitespace()
        .filter_map(|w| w.strip_prefix("#worker/"))
    {
        let g = format!("worker/{g}");
        closers::notes(&row, &["tag", "--remove", &g, id], &Opt::silent());
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_plain_ascii_with_no_tag_and_one_space() {
        assert_eq!(sheet_text("fix  the #x thing #size/s"), "fix the thing");
        assert_eq!(sheet_text("#x fix"), " fix");
        assert_eq!(sheet_text("caf\u{e9} ok"), "caf ok");
        assert_eq!(sheet_text(&"a".repeat(300)).len(), 240);
    }

    #[test]
    fn the_open_sheets_are_the_gates_of_open_agent_rows() {
        let board = json::parse(
            r#"{"rows":[{"project":"p","profile":"","owner":"agent","state":"open","tags":["ask/b1/line","after/x"]},
            {"project":"p","owner":"agent","state":"open","tags_cased":["ask/A2/project"],"tags":["ask/a2/project"]},
            {"project":"p","owner":"agent","state":"doing","tags":["ask/c3/line"]},
            {"project":"q","owner":"agent","state":"open","tags":["ask/d4/line"]}]}"#,
        )
        .unwrap();
        assert_eq!(open("", "p", &board), vec!["A2", "b1"]);
    }

    #[test]
    fn only_a_project_line_adds_options() {
        assert_eq!(line_opts("line", "p"), "");
        assert!(line_opts("project", "gm").starts_with("gm start="));
    }
}
