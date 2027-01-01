//! The decision sheet (plan naur P4, ar-7826): every agent row only the human can decide is one line on
//! its board's one open sheet, an approval ask (never judged) that offers start or sheet per line
//! and never drop, since only the human drops a row (notes ptask drop). SHEET_Q opens its question, which
//! is how a reader tells a sheet from any other ask (ask/due.rs owns it). A row on it is gated
//! #ask/<sheet>/line, a gate no answer clears (line is no option), so every answer is settled line by
//! line (reconcile.rs sheet_line). The ask store is the record of which sheets are open (ar-13132: the
//! rows' gates were, so a sheet whose rows had all finished was found by nothing, stayed open, and the next
//! row opened a second); each reap tidies it (tidy_sheets). A row of a project dispatch does not list, or has off, is held by that, as one of a kind that is
//! off or that no worker takes is, and is on no sheet (rowstate_contract.rs held_by).

use super::closers::{self, BoardRow};
use super::key_text;
use crate::ask::due::{sheet_lines, SHEET_Q};
use crate::ask::sys::{run, Opt};
use crate::queue::asks::is_id;
use agent_core::asks::{files, root, Ask, Scope};
use fleet_base::call::say;
use fleet_base::json::Value;
use std::collections::{BTreeMap, HashMap};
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

/// A pending decision sheet: its id, board and lines (`(row, line)`, in order).
#[derive(Debug, Clone, PartialEq)]
struct Open {
    id: String,
    profile: String,
    project: String,
    lines: Vec<(String, String)>,
}

/// Every pending decision sheet under `root` in `scope`, oldest first.
fn pending(root: &Path, scope: Scope) -> Vec<Open> {
    let mut v: Vec<(String, Open)> = files(root, scope)
        .iter()
        .filter_map(|f| Some((f, Ask::read(f)?)))
        .filter(|(_, a)| a.get("status") == "pending" && a.get("question").starts_with(SHEET_Q))
        .map(|(f, a)| {
            let open = Open {
                id: a.id_or(f).to_string(),
                profile: a.get("profile").to_string(),
                // The directory it sits in is its project (`<root>/<project>/<id>.md`).
                project: f
                    .parent()
                    .and_then(Path::file_name)
                    .map_or(String::new(), |d| d.to_string_lossy().into_owned()),
                lines: sheet_lines(a.get("context"))
                    .into_iter()
                    .map(|(_, r, l)| (r, l))
                    .collect(),
            };
            (format!("{}\t{}", a.get("created"), open.id), open)
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v.into_iter().map(|(_, o)| o).collect()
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

/// What tidying a sheet does, in order.
#[derive(Debug, PartialEq)]
enum Tidy {
    /// No open row is left on it: cancelled, `why` naming its rows.
    Drop { id: String, why: String },
    /// These rows finished: their lines come off a sheet that keeps others.
    Unline { id: String, rows: Vec<String> },
    /// The row moves from a later sheet of its board onto the board's first, with its line.
    Fold {
        row: String,
        from: String,
        to: String,
        line: String,
    },
}

/// The rows on the board (rows and `## Waiting`) in any state but done or dropped, gated on sheet `id`
/// of `p`: a row that still waits on the gate in any state keeps its line.
fn rows_on(board: &Value, p: &str, id: &str) -> Vec<String> {
    let gate = format!("ask/{id}/line");
    ["rows", "waiting"]
        .iter()
        .flat_map(|k| board.at(k).items())
        .filter(|r| {
            key_text(r, "project") == p
                && !matches!(key_text(r, "state").as_str(), "done" | "dropped")
                && tags(r).iter().any(|t| t.eq_ignore_ascii_case(&gate))
        })
        .map(|r| key_text(r, "id"))
        .collect()
}

/// What each pending sheet needs so every board has at most one, holding only open rows. A sheet of a
/// project the board lists no row of is left: an unread board is no proof its rows finished.
fn tidy(board: &Value, sheets: &[Open]) -> Vec<Tidy> {
    let listed = |p: &str| {
        ["rows", "waiting"]
            .iter()
            .flat_map(|k| board.at(k).items())
            .any(|r| key_text(r, "project") == p)
    };
    let mut out = vec![];
    let mut kept: BTreeMap<(String, String), String> = BTreeMap::new();
    for s in sheets.iter().filter(|s| listed(&s.project)) {
        let live = rows_on(board, &s.project, &s.id);
        if live.is_empty() {
            let rows: Vec<&str> = s.lines.iter().map(|l| l.0.as_str()).collect();
            let why = if rows.is_empty() {
                "fleet-dispatch: no open row is on this sheet".to_string()
            } else {
                format!(
                    "fleet-dispatch: every row on this sheet is finished: {}",
                    rows.join(", ")
                )
            };
            out.push(Tidy::Drop {
                id: s.id.clone(),
                why,
            });
            continue;
        }
        let gone: Vec<String> = s
            .lines
            .iter()
            .map(|l| l.0.clone())
            .filter(|r| !live.contains(r))
            .collect();
        let board_key = (s.profile.clone(), s.project.clone());
        let Some(to) = kept.get(&board_key).cloned() else {
            if !gone.is_empty() {
                out.push(Tidy::Unline {
                    id: s.id.clone(),
                    rows: gone,
                });
            }
            kept.insert(board_key, s.id.clone());
            continue;
        };
        // A later sheet: each open row with a line moves to the first; one with none stays, and so does it.
        let mut all = true;
        for row in &live {
            match s.lines.iter().find(|l| &l.0 == row) {
                Some((_, line)) => out.push(Tidy::Fold {
                    row: row.clone(),
                    from: s.id.clone(),
                    to: to.clone(),
                    line: line.clone(),
                }),
                None => all = false,
            }
        }
        if all {
            let why = format!("fleet-dispatch: folded into {to}, its board's one open sheet");
            out.push(Tidy::Drop {
                id: s.id.clone(),
                why,
            });
        } else if !gone.is_empty() {
            out.push(Tidy::Unline {
                id: s.id.clone(),
                rows: gone,
            });
        }
    }
    out
}

/// tidy_sheets (reap step): every pending decision sheet is cancelled once no open row is on it, loses
/// the lines of rows that finished, and folds into its board's first (ar-13132). A fold whose gate or line
/// does not write keeps its sheet open, so no row is left on a cancelled one.
pub(super) fn tidy_sheets() -> i32 {
    let sheets = pending(&root(), Scope::All);
    if sheets.is_empty() {
        return 0;
    }
    let Some(board) = super::sys::board(&[]) else {
        return 0;
    };
    let prof_of: HashMap<&str, &str> = sheets
        .iter()
        .map(|s| (s.id.as_str(), s.profile.as_str()))
        .collect();
    let project_of: HashMap<&str, &str> = sheets
        .iter()
        .map(|s| (s.id.as_str(), s.project.as_str()))
        .collect();
    let mut failed: Vec<String> = vec![];
    for t in tidy(&board, &sheets) {
        match t {
            Tidy::Drop { id, why } => {
                if failed.contains(&id) {
                    continue;
                }
                let rc = crate::ask::TOOL.call(&["drop", &id, &why]).run().rc;
                say(
                    super::sys::TOOL,
                    &format!("tidy_sheets: drop {id} ({why}): rc {rc}"),
                );
            }
            Tidy::Unline { id, rows } => {
                let mut w = vec!["unline", id.as_str()];
                w.extend(rows.iter().map(String::as_str));
                let rc = crate::ask::TOOL.call(&w).run().rc;
                say(
                    super::sys::TOOL,
                    &format!("tidy_sheets: {} off {id}: rc {rc}", rows.join(", ")),
                );
            }
            Tidy::Fold {
                row,
                from,
                to,
                line,
            } => {
                let (prof, p) = (prof_of[from.as_str()], project_of[from.as_str()]);
                // The line goes on first, so a row is never gated on a sheet with no line for it; a gate
                // that will not move takes the line off again.
                let lined = crate::ask::TOOL.call(&["line", &to, &line]).run().rc == 0;
                let (g, old) = (format!("ask/{to}/line"), format!("ask/{from}/line"));
                let moved = lined && gate_row(prof, p, &g, &old, &row);
                if lined && !moved {
                    crate::ask::TOOL.call(&["unline", &to, &row]).run();
                }
                if !moved {
                    failed.push(from.clone());
                }
                say(
                    super::sys::TOOL,
                    &format!(
                        "tidy_sheets: {row} from {from} to {to}: {}",
                        if moved { "moved" } else { "failed" }
                    ),
                );
            }
        }
    }
    0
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
    use fleet_base::json;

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

    fn sheet(id: &str, p: &str, rows: &[&str]) -> Open {
        Open {
            id: id.into(),
            profile: "personal".into(),
            project: p.into(),
            lines: rows
                .iter()
                .map(|r| (r.to_string(), format!("{r} (sheet): t")))
                .collect(),
        }
    }

    fn board(rows: &str) -> Value {
        json::parse(&format!(r#"{{"rows":[{rows}],"waiting":[]}}"#)).unwrap()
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

    #[test]
    fn a_sheet_whose_rows_all_finished_is_dropped_naming_them_and_one_with_an_open_row_stays() {
        let b = board(
            r#"{"id":"ar-2","project":"p","state":"open","tags_cased":["ask/S2/line"]},{"id":"x-1","project":"q","state":"open","tags":[]}"#,
        );
        let sheets = [
            sheet("S1", "p", &["ar-1"]),
            sheet("S2", "p", &["ar-2"]),
            sheet("Q1", "q", &["x-9", "x-8"]),
        ];
        assert_eq!(
            tidy(&b, &sheets),
            [
                Tidy::Drop {
                    id: "S1".into(),
                    why: "fleet-dispatch: every row on this sheet is finished: ar-1".into()
                },
                Tidy::Drop {
                    id: "Q1".into(),
                    why: "fleet-dispatch: every row on this sheet is finished: x-9, x-8".into()
                },
            ]
        );
        // Negative control: the one sheet with its one open row is left as it is.
        assert!(tidy(&b, &[sheet("S2", "p", &["ar-2"])]).is_empty());
        // A board that lists no row of the project is no proof: its sheet stays.
        assert!(tidy(&b, &[sheet("R1", "r", &["r-1"])]).is_empty());
    }

    #[test]
    fn a_finished_row_comes_off_a_sheet_that_keeps_others() {
        let b = board(r#"{"id":"ar-2","project":"p","state":"doing","tags":["ask/s1/line"]}"#);
        assert_eq!(
            tidy(&b, &[sheet("s1", "p", &["ar-1", "ar-2", "ar-3"])]),
            [Tidy::Unline {
                id: "s1".into(),
                rows: vec!["ar-1".into(), "ar-3".into()]
            }]
        );
    }

    #[test]
    fn a_second_open_sheet_folds_into_the_boards_first_and_is_dropped() {
        let b = board(
            r#"{"id":"ar-1","project":"p","state":"open","tags":["ask/s1/line"]},
            {"id":"ar-2","project":"p","state":"open","tags":["ask/s2/line"]},
            {"id":"ar-4","project":"p","state":"open","tags":["ask/s3/line"]}"#,
        );
        let sheets = [
            sheet("s1", "p", &["ar-1"]),
            sheet("s2", "p", &["ar-2", "ar-9"]),
            sheet("s3", "p", &[]),
        ];
        assert_eq!(
            tidy(&b, &sheets),
            [
                Tidy::Fold {
                    row: "ar-2".into(),
                    from: "s2".into(),
                    to: "s1".into(),
                    line: "ar-2 (sheet): t".into()
                },
                Tidy::Drop {
                    id: "s2".into(),
                    why: "fleet-dispatch: folded into s1, its board's one open sheet".into()
                },
                // A gated row with no line to move keeps its sheet open.
            ]
        );
    }
}
