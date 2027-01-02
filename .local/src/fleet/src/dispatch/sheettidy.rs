//! Tidying the decision sheets (ar-13132): each reap, a pending sheet with no unfinished row gated on it is
//! cancelled, a finished row's line comes off a sheet that keeps others, and a board's later sheets fold
//! onto its oldest, so a board has one open sheet holding only rows that wait on it. The ask store says
//! which sheets are open (sheet.rs open); the board says which rows still wait.

use super::key_text;
use super::sheet::{gate_row, tags};
use crate::ask::due::SHEET_Q;
use crate::ask::sheetline::sheet_lines;
use agent_core::asks::{files, root, Ask, Scope};
use fleet_base::call::say;
use fleet_base::json::Value;
use std::collections::BTreeMap;
use std::path::Path;

/// A pending decision sheet: its id, board and lines (`(row, line)`, in order).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Open {
    pub(super) id: String,
    pub(super) profile: String,
    pub(super) project: String,
    pub(super) lines: Vec<(String, String)>,
}

/// Every pending decision sheet under `root` in `scope`, oldest first (`created`, then id). The directory it
/// sits in is its project (`<root>/<project>/<id>.md`).
pub(super) fn pending(root: &Path, scope: Scope) -> Vec<Open> {
    let mut v: Vec<(String, Open)> = files(root, scope)
        .iter()
        .filter_map(|f| Some((f, Ask::read(f)?)))
        .filter(|(_, a)| a.get("status") == "pending" && a.get("question").starts_with(SHEET_Q))
        .map(|(f, a)| {
            let open = Open {
                id: a.id_or(f).to_string(),
                profile: a.get("profile").to_string(),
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

/// What tidying a sheet does, in order.
#[derive(Debug, PartialEq)]
enum Tidy {
    /// No unfinished row is left on it: cancelled, `why` naming its rows.
    Drop { id: String, why: String },
    /// These rows finished: their lines come off a sheet that keeps others.
    Unline { id: String, rows: Vec<String> },
    /// The row moves from a later sheet of its board onto the board's first, with its line.
    Fold {
        prof: String,
        project: String,
        row: String,
        from: String,
        to: String,
        line: String,
    },
}

/// The board's rows and `## Waiting` rows.
fn board_rows(board: &Value) -> impl Iterator<Item = &Value> {
    ["rows", "waiting"]
        .into_iter()
        .flat_map(|k| board.at(k).items())
}

/// The rows on the board in any state but done or dropped gated on sheet `id` of `p`: a row that still
/// waits on the gate in any state keeps its line.
fn rows_on(board: &Value, p: &str, id: &str) -> Vec<String> {
    let gate = format!("ask/{id}/line");
    board_rows(board)
        .filter(|r| {
            key_text(r, "project") == p
                && !matches!(key_text(r, "state").as_str(), "done" | "dropped")
                && tags(r).iter().any(|t| t.eq_ignore_ascii_case(&gate))
        })
        .map(|r| key_text(r, "id"))
        .collect()
}

/// The cancel of a sheet no unfinished row is on, naming the rows its lines held.
fn finished(s: &Open) -> Tidy {
    let rows: Vec<&str> = s.lines.iter().map(|l| l.0.as_str()).collect();
    let why = if rows.is_empty() {
        "fleet-dispatch: no open row is on this sheet".to_string()
    } else {
        format!(
            "fleet-dispatch: every row on this sheet is finished: {}",
            rows.join(", ")
        )
    };
    Tidy::Drop {
        id: s.id.clone(),
        why,
    }
}

/// A later sheet of a board whose first is `to`: each live row with a line folds onto `to`, and the sheet is
/// cancelled once every one does; a live row with no line keeps it open, its finished lines taken off.
fn fold(s: &Open, live: &[String], gone: Vec<String>, to: &str) -> Vec<Tidy> {
    let mut out = vec![];
    let mut all = true;
    for row in live {
        match s.lines.iter().find(|l| &l.0 == row) {
            Some((_, line)) => out.push(Tidy::Fold {
                prof: s.profile.clone(),
                project: s.project.clone(),
                row: row.clone(),
                from: s.id.clone(),
                to: to.to_string(),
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
    out
}

/// What each pending sheet needs so every board has at most one, holding only rows that wait on it. A sheet
/// of a project the board lists no row of is left: an unread board is no proof its rows finished.
fn tidy(board: &Value, sheets: &[Open]) -> Vec<Tidy> {
    let listed = |p: &str| board_rows(board).any(|r| key_text(r, "project") == p);
    let mut out = vec![];
    let mut first: BTreeMap<(String, String), String> = BTreeMap::new();
    for s in sheets.iter().filter(|s| listed(&s.project)) {
        let live = rows_on(board, &s.project, &s.id);
        if live.is_empty() {
            out.push(finished(s));
            continue;
        }
        let gone: Vec<String> = s
            .lines
            .iter()
            .map(|l| l.0.clone())
            .filter(|r| !live.contains(r))
            .collect();
        let key = (s.profile.clone(), s.project.clone());
        if let Some(to) = first.get(&key) {
            out.extend(fold(s, &live, gone, to));
            continue;
        }
        if !gone.is_empty() {
            out.push(Tidy::Unline {
                id: s.id.clone(),
                rows: gone,
            });
        }
        first.insert(key, s.id.clone());
    }
    out
}

/// One fold: the line goes on `to` first, so a row is never gated on a sheet with no line for it; then the
/// gate moves, and a gate that will not move takes the line off again. True when the row moved.
fn move_row(prof: &str, p: &str, row: &str, from: &str, to: &str, line: &str) -> bool {
    let lined = crate::ask::TOOL.call(&["line", to, line]).run().rc == 0;
    let (g, old) = (format!("ask/{to}/line"), format!("ask/{from}/line"));
    let moved = lined && gate_row(prof, p, &g, &old, row);
    if lined && !moved {
        crate::ask::TOOL.call(&["unline", to, row]).run();
    }
    moved
}

/// tidy_sheets (reap step `sheets`): every pending decision sheet tidied (`tidy`). A fold that does not
/// write keeps its sheet open this pass, so no row is left on a cancelled one.
pub(super) fn tidy_sheets() -> i32 {
    let sheets = pending(&root(), Scope::All);
    if sheets.is_empty() {
        return 0;
    }
    let Some(board) = super::sys::board(&[]) else {
        return 0;
    };
    let mut failed: Vec<String> = vec![];
    for t in tidy(&board, &sheets) {
        let said = match t {
            Tidy::Drop { id, .. } if failed.contains(&id) => continue,
            Tidy::Drop { id, why } => {
                let rc = crate::ask::TOOL.call(&["drop", &id, &why]).run().rc;
                format!("drop {id} ({why}): rc {rc}")
            }
            Tidy::Unline { id, rows } => {
                let mut w = vec!["unline", id.as_str()];
                w.extend(rows.iter().map(String::as_str));
                let rc = crate::ask::TOOL.call(&w).run().rc;
                format!("{} off {id}: rc {rc}", rows.join(", "))
            }
            Tidy::Fold {
                prof,
                project,
                row,
                from,
                to,
                line,
            } => {
                let moved = move_row(&prof, &project, &row, &from, &to, &line);
                if !moved {
                    failed.push(from.clone());
                }
                format!(
                    "{row} from {from} to {to}: {}",
                    if moved { "moved" } else { "failed" }
                )
            }
        };
        say(super::sys::TOOL, &format!("tidy_sheets: {said}"));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::json;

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
                    prof: "personal".into(),
                    project: "p".into(),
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
