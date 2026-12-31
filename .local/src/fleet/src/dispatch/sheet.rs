//! The decision sheet (plan naur P4, ar-7826): every agent row only the human can decide is one line on
//! its board's one open sheet, an approval ask (never judged) that offers start or sheet per line
//! and never drop, since only the human drops a row (notes ptask drop). SHEET_Q opens its question, which
//! is how a reader tells a sheet from any other ask (ask/due.rs owns it). A row on it is gated
//! #ask/<sheet>/line, a gate no answer clears (line is no option), so every answer is settled line by
//! line (reconcile.sh settle_sheet_line). The rows' gates are the record of which sheets are open; there
//! is no store of its own. A row of a project dispatch does not list, or has off, is held by that, as one of a kind that is
//! off or that no worker takes is, and is on no sheet (rowstate_contract.rs held_by).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), for reconcile.sh's settle:
//! sheet-join --profile P --project P --id ID --rec R --text T [--gate OLD] [--sheet ASK]
//!     the board on stdin; the row as a line of the board's open sheet (ASK first, the one this run joined), its sheet id printed; exit 1 when none took it
//! sheet-row --profile P --project P --id ID [-- DETAIL...]
//!     the agent row handed to the human in place, each detail line on its brief; exit 2 when notes refused it for want
//!     of a capability key (agent_core::capabilities::NO_KEY_EXIT), so the sheet asks for one; exit 1 on any other failure

use super::closers::{self, BoardRow};
use super::key_text;
use super::op::{line, Ops};
use crate::ask::due::SHEET_Q;
use crate::ask::sys::{run, Opt};
use fleet_base::call::need;
use fleet_base::ere::Ere;
use fleet_base::json::{self, Value};
use fleet_store::queue::asks::is_id;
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
        &["--profile", "--project", "--id"],
        usize::MAX,
        |c| {
            let (prof, p, id) = (
                c.flag("--profile").unwrap_or(""),
                need(c, "--project")?,
                need(c, "--id")?,
            );
            Ok(match to_human(prof, p, id, &c.words) {
                Handed::Done => 0,
                Handed::NoKey => 2,
                Handed::Failed => 1,
            })
        },
    ),
];

/// The sheet's options: recs takes each line's own recommendation.
const SHEET_OPTS: &str = "recs=take each line's recommendation, in brackets after its row id|start-all=an agent starts every row as it reads, your answer the approval|sheet-all=every row moves to your human sheet";

/// What a sheet's terms mean, ahead of its first line.
pub(crate) const SHEET_CTX: &str = "Decision sheet terms: a line is one agent-board row only you can decide; start = an agent starts it as it reads, your answer the approval; sheet = it moves to your human sheet. Pick one option for every line, or name lines first, like \"gm-4 sheet, gm-9 start, rest recs\"; a line your answer does not name goes on the next sheet. key = notes moves it to your sheet only with a capability key: answer \"gm-4 sheet <key>\" or \"gm-4 start\", and no bulk option decides it. Only you drop a row: \"gm-4 drop\", or notes ptask drop. Lines:";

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
    /// Put the row on its board's one open sheet as a line of its own (agent-ask line), else on a new
    /// sheet with it as the first line, gate #ask/<sheet>/line, `old` gate off in the same write. The
    /// gate goes on before the line, so a row the board will not gate leaves no line on any sheet.
    /// False when no sheet takes the line or the row cannot be gated; a new sheet is then cancelled.
    /// `rec` is start or sheet, and may carry ", capability: <key>"; or key, a row notes would not
    /// move to the human sheet without a capability key, which only its own word settles.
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
        let Page {
            profile: prof,
            project: p,
        } = at;
        let key = format!("{prof}/{p}");
        let mut gate = old.to_string();
        let tries: Vec<String> = self
            .of
            .get(&key)
            .cloned()
            .into_iter()
            .chain(open(prof, p, board))
            .collect();
        for a in tries {
            let g = format!("ask/{a}/line");
            if !gate_row(prof, p, &g, &gate, id) {
                return false;
            }
            gate = g;
            match crate::ask::TOOL.call(&["line", &a, &line]).run().rc {
                0 => {
                    self.of.insert(key, a);
                    return true;
                }
                // That sheet is closed, so try the next; any other: it is open and the write failed.
                1 => continue,
                _ => return false,
            }
        }
        let Some(aid) = post(prof, p, &line) else {
            return false;
        };
        if !gate_row(prof, p, &format!("ask/{aid}/line"), &gate, id) {
            let why = format!("fleet-dispatch could not gate row {id} on it");
            crate::ask::TOOL.call(&["drop", &aid, &why]).run();
            return false;
        }
        self.of.insert(key, aid);
        true
    }
}

/// A new sheet for `p` with `line` its first, posted by no session; its id, None when it did not post.
fn post(prof: &str, p: &str, line: &str) -> Option<String> {
    let ctx = format!("{SHEET_CTX} - {line}");
    let q = format!("{SHEET_Q} start each {p} agent row below, or move it to your sheet?");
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
        SHEET_OPTS,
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
    is_id(&aid).then_some(aid)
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

/// The sheets the board may have open: each ask an open agent row of that project and profile, in
/// `## Waiting` too, is
/// gated #ask/<id>/line on, unique and sorted.
fn open(prof: &str, p: &str, board: &Value) -> Vec<String> {
    let gate = Ere::new("^ask/[A-Za-z0-9_-]+/line$");
    let mut ids: Vec<String> = ["rows", "waiting"]
        .iter()
        .flat_map(|k| board.at(k).items())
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

/// `tag --add g` with each of the space-separated `old` gates removed in the same write.
fn tag_words<'a>(g: &'a str, old: &'a str) -> Vec<&'a str> {
    let mut w = vec!["tag", "--add", g];
    for o in old.split_whitespace().filter(|o| *o != g) {
        w.extend(["--remove", o]);
    }
    w
}

/// Gate the row on `g`, `old` off in the same write; false when the board will not.
fn gate_row(prof: &str, p: &str, g: &str, old: &str, id: &str) -> bool {
    let mut w = tag_words(g, old);
    w.push(id);
    closers::notes(&agent_row(prof, p), &w, &Opt::silent()).ok()
}

/// What [`to_human`] did with the row.
pub(super) enum Handed {
    Done,
    /// notes' human door refused it: no detail or brief line names a capability key.
    NoKey,
    /// notes would not retag it for any other reason.
    Failed,
}

/// Hand the agent row to the human: `ptask owner` retags it #owner/human in place, its id kept (so a
/// row gated #after/ on it still is), with each detail line (the capability that says why it is the
/// human's) added to its brief.
pub(super) fn to_human(prof: &str, p: &str, id: &str, details: &[String]) -> Handed {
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
    match closers::notes(&row, &w, &Opt::silent()).code {
        0 => Handed::Done,
        agent_core::capabilities::NO_KEY_EXIT => Handed::NoKey,
        _ => Handed::Failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dead_gate_comes_off_with_the_sheet_gate_and_the_sheet_gate_is_kept() {
        assert_eq!(
            tag_words("ask/s/line", "ask/k1 after/x ask/s/line"),
            [
                "tag",
                "--add",
                "ask/s/line",
                "--remove",
                "ask/k1",
                "--remove",
                "after/x"
            ]
        );
        assert_eq!(tag_words("g", ""), ["tag", "--add", "g"]);
    }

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
            {"project":"p","owner":"agent","state":"open","tags_cased":["ask/A2/line"],"tags":["ask/a2/line"]},
            {"project":"p","owner":"agent","state":"doing","tags":["ask/c3/line"]},
            {"project":"q","owner":"agent","state":"open","tags":["ask/d4/line"]}],
            "waiting":[{"project":"p","owner":"agent","state":"open","tags":["ask/w5/line"]}]}"#,
        )
        .unwrap();
        assert_eq!(open("", "p", &board), vec!["A2", "b1", "w5"]);
    }
}
