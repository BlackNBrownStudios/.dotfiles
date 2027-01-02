//! The decision sheet (plan naur P4, ar-7826): every agent row only the human can decide is one line on
//! its board's one open sheet, an approval ask (`--human-yes`) that offers start or sheet per line
//! and never drop, since only the human drops a row (notes ptask drop). SHEET_Q opens its question, which
//! is how a reader tells a sheet from any other ask (ask/due.rs owns it). A row on it is gated
//! #ask/<sheet>/line, a gate no answer clears (line is no option), so every answer is settled line by
//! line (reconcile.rs sheet_line). The ask store is the record of which sheets are open (ar-13132: the
//! rows' gates were, so a sheet whose rows had all finished was found by nothing, stayed open, and the next
//! row opened a second); each reap tidies it (sheettidy.rs). A row of a project dispatch does not list, or has off, is held by that, as one of a kind that is
//! off or that no worker takes is, and is on no sheet (rowstate_contract.rs held_by).

use super::closers::{self, BoardRow};
use super::sheettidy::pending;
use crate::ask::due::SHEET_Q;
use crate::child::{run, Opt};
use crate::queue::asks::is_id;
use agent_core::asks::{root, Scope};
use fleet_base::json::Value;
use std::collections::HashMap;
use std::path::Path;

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

/// The sheet each `<profile>/<project>` joined this run, tried first, and what [`Sheets::of`] names.
#[derive(Default)]
pub(super) struct Sheets {
    of: HashMap<String, String>,
}

impl Sheets {
    /// The sheet this run joined on the board, empty when none.
    pub(super) fn of(&self, at: Page) -> String {
        self.of
            .get(&format!("{}/{}", at.profile, at.project))
            .cloned()
            .unwrap_or_default()
    }

    /// Put the row on its board's one open sheet as a line of its own (agent-ask line), else on a new
    /// sheet with it as the first line, gate #ask/<sheet>/line, `old` gate off in the same write. The
    /// gate goes on before the line, so a row the board will not gate leaves no line on any sheet.
    /// False when no sheet takes the line or the row cannot be gated; a new sheet is then cancelled.
    /// `rec` is start or sheet, and may carry ", capability: <key>"; or key, a row notes would not
    /// move to the human sheet without a capability key, which only its own word settles.
    pub(super) fn join(&mut self, at: Page, id: &str, rec: &str, text: &str, old: &str) -> bool {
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
            .chain(open(prof, p, &root()))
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
        // `sheet_answered` frees the rows on the human's own answer only.
        "--human-yes",
        "--why",
        "each line's recommendation follows the rule that put its row here",
        "--context",
        &ctx,
        "--agent",
        "dispatch-sheet",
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

/// The board's pending sheets in the ask store, oldest first; `prof` empty, or a sheet that names no
/// profile, matches any profile.
fn open(prof: &str, p: &str, root: &Path) -> Vec<String> {
    pending(root, Scope::Project(p))
        .into_iter()
        .filter(|o| {
            o.project == p && (prof.is_empty() || o.profile.is_empty() || o.profile == prof)
        })
        .map(|o| o.id)
        .collect()
}

/// A board row's tags, as cased as the board kept them.
pub(super) fn tags(r: &Value) -> Vec<String> {
    let t = match r.at("tags_cased") {
        Value::Null => r.at("tags"),
        t => t,
    };
    t.items().iter().map(Value::text).collect()
}

/// The project's agent lane, as notes ptask names it.
pub(super) fn agent_row(prof: &str, p: &str) -> BoardRow {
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
pub(super) fn gate_row(prof: &str, p: &str, g: &str, old: &str, id: &str) -> bool {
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
    fn the_open_sheets_are_the_pending_sheet_asks_of_the_board_oldest_first_whatever_gates_rows_hold(
    ) {
        let root = std::env::temp_dir().join(format!("sheet-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("p")).unwrap();
        let ask = |id: &str, prof: &str, created: &str, status: &str, q: &str| {
            let body = format!("id: {id}\nproject: p\nprofile: {prof}\ncreated: {created}\nstatus: {status}\nquestion: {q}\ncontext: {SHEET_CTX} - ar-1 (sheet): a\n");
            std::fs::write(root.join("p").join(format!("{id}.md")), body).unwrap();
        };
        let q = format!("{SHEET_Q} start each p agent row below?");
        ask(
            "zNew",
            "personal",
            "2026-12-31T13:00:00-0800",
            "pending",
            &q,
        );
        ask(
            "aOld",
            "personal",
            "2026-12-31T10:00:00-0800",
            "pending",
            &q,
        );
        ask(
            "done1",
            "personal",
            "2026-12-31T09:00:00-0800",
            "cancelled",
            &q,
        );
        ask(
            "other",
            "personal",
            "2026-12-31T09:00:00-0800",
            "pending",
            "Merge this?",
        );
        ask("bnb1", "bnb", "2026-12-31T09:00:00-0800", "pending", &q);
        // A sheet that names no profile (the bats stub's) is any profile's.
        ask("mid", "", "2026-12-31T11:00:00-0800", "pending", &q);
        assert_eq!(open("personal", "p", &root), ["aOld", "mid", "zNew"]);
        assert_eq!(open("", "p", &root), ["bnb1", "aOld", "mid", "zNew"]);
        assert!(open("personal", "q", &root).is_empty());
        assert_eq!(
            pending(&root, Scope::All)[1].lines,
            [("ar-1".to_string(), "ar-1 (sheet): a".to_string())]
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A row's join to the sheet `s1` the run already joined: whether it did, the sheet then known, the calls.
    fn joined(gate: i32, line: i32, posted: &str) -> (bool, String, Vec<String>) {
        let at = || Page {
            profile: "bnb",
            project: "sheet-join",
        };
        let mut sheets = Sheets::default();
        sheets.of.insert("bnb/sheet-join".into(), "s1".into());
        let s = fleet_base::test_util::calls::Script::new();
        s.on("tag --add", gate, "", "")
            .on("agent-ask line s1", line, "", "")
            .ok("agent-ask post", posted);
        let did = sheets.join(at(), "a-1", "start", "fix it", "after/a-0");
        (did, sheets.of(at()), s.log())
    }

    #[test]
    fn a_row_is_gated_on_the_open_sheet_before_its_line_is_written() {
        let (did, sheet, log) = joined(0, 0, "");
        assert!(did && sheet == "s1");
        assert!(
            log[0].contains("--add ask/s1/line --remove after/a-0"),
            "{log:?}"
        );
        assert_eq!(log[1], "agent-ask line s1 a-1 (start): fix it");
        assert_eq!(log.len(), 2);
        // A row that did not take the gate gets no line: its answer would release nothing.
        let (did, _, log) = joined(1, 0, "");
        assert!(!did);
        assert_eq!(log.len(), 1, "{log:?}");
    }

    #[test]
    fn a_closed_sheet_is_followed_by_a_new_one_and_a_failed_write_is_not() {
        let (did, sheet, log) = joined(0, 1, "asked\ns2\n");
        assert!(did && sheet == "s2", "{log:?}");
        assert!(
            log.iter()
                .any(|l| l.contains("--add ask/s2/line --remove ask/s1/line")),
            "{log:?}"
        );
        // The sheet is open and the write failed: a second sheet would ask the human twice.
        let (did, sheet, log) = joined(0, 3, "s2");
        assert!(!did && sheet == "s1");
        assert!(!log.iter().any(|l| l.contains("agent-ask post")), "{log:?}");
        // NEGATIVE CONTROL: a post that gave no id joined nothing
        assert!(!joined(0, 1, "no id here").0);
    }
}
