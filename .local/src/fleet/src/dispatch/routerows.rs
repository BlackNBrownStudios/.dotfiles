//! `fleet-dispatch route` (P229 of the port plan): each open agent row with no live owner moved to the
//! owner its row-state names, and each open item's unlinked story row linked to it (QUEUE.md, Board
//! contract), so its owner is live on the next record. Each run pass takes the same moves over its own
//! record (headroom.sh exits_pass, the `route-rows` op).
//!
//! The moves (rowstate_contract.rs gives each row one):
//! shape    the row promoted as a shaping item (promote.rs `shaping`, its slug the row id): the row stays on
//!          the board, started, and the item's session splits it into rows S or M with a brief, or rewrites it
//!          in place when an open row gates #after/ on it, since a split drops the id that gate reads (ar-1380)
//! sheet    the row on its board's one open decision sheet (sheet.rs), recommended as row-state's `rec` says
//! gate     the row tagged with the gate its waits skip named
//! ungate   each #after/ on a row dropped or never filed comes off, or, where the dropped row's work moved to
//!          open rows, the row is gated on those instead (movedgates.rs); each dead #outbox/<slug> is swapped for
//!          the open rows filed #from/<slug> (ar-8441); each #pr/ on a PR closed unmerged comes off (ar-8776)
//! link     an open item's story row linked to that item (agent-queue link, ar-7563)
//! settle   the started rows no live item names, settled by reap's rules once a run (the bash entry's
//!          `route-settle`, settle.sh, until reap is native)
//! project  every row a project line decides (rowstate_contract.rs on_line), one line of its board's sheet
//!
//! It posts no ask of its own per row: a start-or-drop ask per row held every start of a pass and let the
//! judge of asks drop rows (2026-12-06). A row the board no longer has open on the agent lane is left.
//!
//! route [--dry-run]                 the native verb, over a fresh row-state report; --dry-run prints `<move> TAB <project> TAB <id> TAB <why>` per row and moves nothing
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! route-rows --file F [--dry-run 1] the same over the row-state record F (exits_pass)

use super::op::Ops;
use super::promote::{self, Rules};
use super::sheet::{self, Page, Sheets};
use super::{adopt, key_text, movedgates, sys, verbs};
use crate::ask::sys::{run, Opt};
use crate::call::{emit, need, say};
use crate::json::{self, Value};
use std::collections::{HashMap, HashSet};

pub(super) const OPS: &Ops = &[("route-rows", &["--file", "--dry-run"], 0, |c| {
    let file = need(c, "--file")?;
    let text = std::fs::read_to_string(file).unwrap_or_default();
    Ok(route_rows(&text, file, c.flag("--dry-run") == Some("1")))
})];

/// `route [--dry-run]`: route's moves over a fresh row-state report, on the lease holder alone.
pub fn verb(args: &[String]) -> i32 {
    let dry = match args {
        [] => false,
        [a] if a == "--dry-run" => true,
        _ => {
            say(sys::TOOL, "usage: fleet-dispatch route [--dry-run]");
            return 2;
        }
    };
    if let Err((why, _)) = adopt::ready("route") {
        say(sys::TOOL, &why);
        return 1;
    }
    let entry = match verbs::bash_entry() {
        Ok(e) => e,
        Err(why) => {
            say(sys::TOOL, &format!("route: {why}"));
            return 2;
        }
    };
    let entry = entry.to_string_lossy();
    let report = run(
        &[&entry, "row-state", "--dry-run", "--json"],
        &Opt::default(),
    );
    if report.code == 2 {
        emit(report.out.trim_end_matches('\n'));
        return 2;
    }
    route_rows(&report.out, "of this route", dry)
}

/// One move row-state gave an open agent row of the board.
struct Move {
    mv: String,
    prof: String,
    project: String,
    id: String,
    gate: String,
    rec: String,
    item: String,
    gated: bool,
    why: String,
    raw: String,
}

const MOVES: &[&str] = &[
    "shape", "sheet", "gate", "ungate", "link", "project", "settle",
];

/// Take each move of the row-state `report`; 1 only when the board or the record does not read.
fn route_rows(report: &str, file: &str, dry: bool) -> i32 {
    let Some(board) = sys::board(&[]) else {
        say(sys::TOOL, "route: notes board --json failed");
        return 1;
    };
    let Some(report) = json::parse(report) else {
        say(
            sys::TOOL,
            &format!("route: the row-state record {file} did not parse"),
        );
        return 1;
    };
    let moves = moves(&board, &report);
    if dry {
        let out: Vec<String> = moves
            .iter()
            .map(|m| format!("{}\t{}\t{}\t{}", m.mv, m.project, m.id, m.why))
            .collect();
        if !out.is_empty() {
            emit(out.join("\n"));
        }
        return 0;
    }
    let mut run = Run::new(board);
    for m in &moves {
        run.take(m);
    }
    run.project_lines();
    if !run.settle.is_empty() {
        settle(&run.settle);
    }
    if run.moved > 0 {
        say(
            sys::TOOL,
            &format!("routed {} unowned row(s) to their owner", run.moved),
        );
    }
    if run.linked > 0 {
        say(
            sys::TOOL,
            &format!("linked {} story row(s) to their queue item", run.linked),
        );
    }
    0
}

/// A row's tags as the board kept them.
fn tags(r: &Value) -> Vec<String> {
    sheet::tags(r)
}

fn open_or_doing(r: &Value) -> bool {
    matches!(key_text(r, "state").as_str(), "open" | "doing")
}

/// The moves of `report`: each open agent row of the board with no live owner and a move route takes (a
/// started one for settle alone), and each live one carrying a link (a live row has no why, so a link's
/// says what it links).
fn moves(board: &Value, report: &Value) -> Vec<Move> {
    let rows = board.at("rows").items();
    let mut by: HashMap<(String, String), &Value> = HashMap::new();
    for r in rows {
        if !matches!(r.at("id"), Value::Null) && key_text(r, "owner") == "agent" && open_or_doing(r)
        {
            by.insert((key_text(r, "project"), key_text(r, "id")), r);
        }
    }
    let gated: HashSet<String> = rows
        .iter()
        .filter(|r| open_or_doing(r))
        .flat_map(tags)
        .filter_map(|t| t.strip_prefix("after/").map(String::from))
        .collect();
    let dash = |v: &Value| match v {
        Value::Null => "-".to_string(),
        v => v.text(),
    };
    let mut out = vec![];
    for rec in report.at("rows").items() {
        let mv = key_text(rec, "move");
        if !MOVES.contains(&mv.as_str()) || (rec.at("live").truthy() && mv != "link") {
            continue;
        }
        let (project, key) = (key_text(rec, "project"), key_text(rec, "key"));
        let Some(row) = by.get(&(project.clone(), key.clone())) else {
            continue;
        };
        if (key_text(row, "state") == "doing") != (mv == "settle") || key.is_empty() {
            continue;
        }
        let item = dash(rec.at("item"));
        let mut why = key_text(rec, "why");
        if mv == "link" && why.is_empty() {
            why = format!("the story row of open item {item}, which has no row");
        }
        out.push(Move {
            prof: key_text(row, "profile"),
            gate: dash(rec.at("gate")),
            rec: dash(rec.at("rec")),
            gated: gated.contains(&key),
            why: why.replace(['\t', '\n', '\x1f'], " "),
            raw: bare(&key_text(row, "raw")),
            mv,
            project,
            id: key,
            item,
        });
    }
    out
}

/// A row's text with no checkbox, no trailing comment and no trailing space.
fn bare(raw: &str) -> String {
    let mut s = raw;
    if s.starts_with("- [") && s.is_char_boundary(4) && s.get(4..6) == Some("] ") {
        s = &s[6..];
    }
    let s = s.split("<!--").next().unwrap_or("");
    s.trim_end().to_string()
}

/// One route's state across its moves.
struct Run {
    board: Value,
    sheets: Sheets,
    /// Each project line's rows, its why and its rec, by `<profile>/<project>`, in the order first seen.
    projects: Vec<(String, String, Vec<String>, String, String)>,
    settle: Vec<String>,
    rules: Option<Result<Rules, i32>>,
    moved: usize,
    linked: usize,
}

impl Run {
    fn new(board: Value) -> Run {
        Run {
            board,
            sheets: Sheets::default(),
            projects: vec![],
            settle: vec![],
            rules: None,
            moved: 0,
            linked: 0,
        }
    }

    fn agent(&self, m: &Move, words: &[&str]) -> bool {
        let row = super::closers::BoardRow {
            profile: m.prof.clone(),
            project: m.project.clone(),
            lane: "agent".into(),
            key: String::new(),
        };
        super::closers::notes(&row, words, &Opt::silent()).ok()
    }

    fn take(&mut self, m: &Move) {
        let (p, id) = (m.project.as_str(), m.id.as_str());
        match m.mv.as_str() {
            "link" => self.link(m),
            "project" => self.project(m),
            "settle" => self.settle.push(format!("{p}:{id}")),
            "shape" | "sheet" | "gate" | "ungate" => match self.moved_row(m) {
                Ok(()) => {
                    sys::logline(&format!("route: {} {p} agent row {id} ({})", m.mv, m.why));
                    self.moved += 1;
                }
                Err(why) => say(sys::TOOL, &format!("route: {why}")),
            },
            _ => {}
        }
    }

    /// A shape, sheet, gate or ungate move made on the row; Err says why it was not.
    fn moved_row(&mut self, m: &Move) -> Result<(), String> {
        let (p, id) = (m.project.as_str(), m.id.as_str());
        match m.mv.as_str() {
            "shape" => {
                let rules = self.rules.get_or_insert_with(Rules::load);
                let row = Value::obj(vec![
                    ("profile", json::text(&m.prof)),
                    ("project", json::text(p)),
                    ("owner", json::text("agent")),
                    ("key", json::text(id)),
                ]);
                let task = shape_brief(m);
                matches!(rules, Ok(r) if promote::shaping(&row, &task, r))
                    .then_some(())
                    .ok_or(format!("could not start {p} {id} as a shaping item"))
            }
            "sheet" => {
                let text = format!("{}; {}", m.why, m.raw);
                let at = Page {
                    profile: &m.prof,
                    project: p,
                };
                self.sheets
                    .join(at, id, &m.rec, &text, &self.board, "")
                    .then_some(())
                    .ok_or(format!("{p} {id} did not join its board's decision sheet"))
            }
            "gate" => self
                .agent(m, &["tag", "--add", &m.gate, id])
                .then_some(())
                .ok_or(format!("could not gate {p} {id} #{}", m.gate)),
            _ => {
                let words = self.ungate(m).ok_or(format!(
                    "could not read where the rows {p} {id} waits on went"
                ))?;
                let mut w: Vec<&str> = vec!["tag"];
                w.extend(words.iter().map(String::as_str));
                w.push(id);
                self.agent(m, &w)
                    .then_some(())
                    .ok_or(format!("could not retag {p} {id} ({})", words.join(" ")))
            }
        }
    }

    /// A row that names a queue item with no row of its own is linked to it.
    fn link(&mut self, m: &Move) {
        let (p, id) = (m.project.as_str(), m.id.as_str());
        let rowref = format!("{p}:{id}");
        let prof = format!("profile={}", m.prof);
        let mut w = vec!["link", &m.item, &rowref];
        if !m.prof.is_empty() {
            w.push(&prof);
        }
        w.push("--free");
        let ran = sys::call_ran(sys::queue(&w));
        if !ran.ok() {
            let said = format!("{}{}", ran.out, ran.err);
            let last = said
                .trim_end_matches('\n')
                .rsplit('\n')
                .next()
                .unwrap_or("");
            say(sys::TOOL, &format!("route: {p} agent row {id} names queue item {}, which has no row, but would not link ({last})", m.item));
            return;
        }
        sys::logline(&format!(
            "route: link {p} agent row {id} to queue item {}",
            m.item
        ));
        self.linked += 1;
    }

    /// A row of an unlisted project joins that project's one line, sent once every row is read.
    fn project(&mut self, m: &Move) {
        let key = format!("{}/{}", m.prof, m.project);
        let at = self.projects.iter().position(|e| e.0 == key);
        let at = at.unwrap_or_else(|| {
            self.projects
                .push((key, m.prof.clone(), vec![], String::new(), String::new()));
            self.projects.len() - 1
        });
        let e = &mut self.projects[at];
        // A project with one row recommending leave stays leave.
        if e.4 != "leave" {
            e.4 = m.rec.clone();
        }
        e.3 = m.why.clone();
        e.2.push(m.id.clone());
        self.moved += 1;
    }

    /// The tag words of an ungate: each gate off, each `#after/` on the open rows its work went to on.
    /// None when where the dead rows' work went could not be read.
    fn ungate(&self, m: &Move) -> Option<Vec<String>> {
        let gates: Vec<&str> = m.gate.split_whitespace().filter(|g| *g != "-").collect();
        let dead: Vec<String> = gates
            .iter()
            .filter_map(|g| g.strip_prefix("after/").map(String::from))
            .collect();
        let copies = if dead.is_empty() {
            vec![]
        } else {
            movedgates::copies(&m.id, &dead, &self.board)?
        };
        let mut words = vec![];
        for g in gates {
            let to = if let Some(slug) = g.strip_prefix("outbox/") {
                outbox_copy(&self.board, slug, &m.id, &m.prof)
            } else if g.starts_with("pr/") {
                vec![]
            } else {
                let dead = g.strip_prefix("after/").unwrap_or(g);
                copies
                    .iter()
                    .find(|(d, _)| d == dead)
                    .map(|(_, to)| to.clone())
                    .unwrap_or_default()
            };
            words.extend(["--remove".to_string(), g.to_string()]);
            for c in to {
                words.extend(["--add".to_string(), format!("after/{c}")]);
            }
        }
        Some(words)
    }

    /// The `project` rows, one line a project; a project whose line did not go in takes its rows off
    /// the moved count.
    fn project_lines(&mut self) {
        for (key, prof, ids, why, rec) in std::mem::take(&mut self.projects) {
            let p = key.split_once('/').map_or(key.as_str(), |(_, p)| p);
            let named = ids.join(" ");
            let at = Page {
                profile: &prof,
                project: p,
            };
            if self.sheets.project(at, &why, &self.board, &rec, &ids) {
                sys::logline(&format!(
                    "route: project {p} agent rows {named} on one decision-sheet line ({why})"
                ));
            } else {
                say(sys::TOOL, &format!("route: {p} agent rows {named} did not join one line on its board's decision sheet"));
                self.moved -= ids.len();
            }
        }
    }
}

/// The open rows of the gated row's profile, other than it and any row already gated #after/ on it (no
/// cycle) or on the same #outbox/ gate (a plan phase its session added --after outbox/<itself> carries
/// both, ar-10402), whose text carries #from/<slug>: the rows triage filed from that item's outbox lines,
/// which a dead #outbox/<slug> gate waits on in its place (ar-8441); none when it filed none.
fn outbox_copy(board: &Value, slug: &str, me: &str, prof: &str) -> Vec<String> {
    let slug = slug.to_lowercase();
    let (from, gate, after) = (
        format!("#from/{slug}"),
        format!("outbox/{slug}"),
        format!("after/{me}"),
    );
    let mut ids: Vec<String> = board
        .at("rows")
        .items()
        .iter()
        .filter(|r| {
            let id = key_text(r, "id");
            let t: Vec<String> = tags(r).iter().map(|t| t.to_lowercase()).collect();
            !matches!(r.at("id"), Value::Null)
                && id != me
                && open_or_doing(r)
                && key_text(r, "profile") == prof
                && !t.contains(&after)
                && !t.contains(&gate)
                && key_text(r, "raw")
                    .to_lowercase()
                    .split_whitespace()
                    .any(|w| w == from)
        })
        .map(|r| key_text(r, "id"))
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The started rows no live item names go by reap's own rules once now, not at the next pass's reap
/// (ar-8999): the bash entry's `route-settle` (settle.sh), which reap's sweeps still are.
fn settle(rows: &[String]) {
    let Ok(entry) = verbs::bash_entry() else {
        say(
            sys::TOOL,
            "route: no bash entry, so the next reap settles the started rows",
        );
        return;
    };
    let entry = entry.to_string_lossy();
    let mut w = vec![entry.as_ref(), "route-settle"];
    w.extend(rows.iter().map(String::as_str));
    run(
        &w,
        &Opt {
            err_out: true,
            ..Opt::default()
        },
    );
}

/// The task of a row's shaping item: the session splits the row into agent rows each S or M with a
/// brief, or, for one piece of work or a row an open row gates #after/ on (a split drops the id that
/// gate reads, ar-1380), rewrites it in place and returns the item so dispatch picks it. An ungated
/// `duplicate` skip instead checks the work the judge named and drops the row onto it when it covers
/// the whole change (ar-8733); a rec of ask is a decision, which an ask carries, never a sheet line.
fn shape_brief(m: &Move) -> String {
    let (p, id) = (&m.project, &m.id);
    let how = if m.rec == "ask" {
        format!("Its human step is a decision, which is an ask (capabilities.md), never a sheet line. When the row, its links or a check you can run already settle it, rewrite the row in place to the agent work that is left. Else post that decision as one ask in plain words with your pick (agent-ask post --recommend), gate the row on it (notes ptask {p} --owner agent tag --add ask/<its id> {id}), and rewrite the row in place so the work after the answer is agent work, S or M with a brief.")
    } else if m.gated {
        format!("An open row gates #after/ on {id}, so keep its id: rewrite the row in place to S or M with a brief, and file any work beyond that as new rows.")
    } else if m.why.starts_with("judge: duplicate:") {
        format!("Check the queue item or PR the reason names. When it covers the whole change: agent-queue drop {id} --dup-of <its slug> (an open item) or --done-by <owner/repo#N> (a merged PR) --why \"<what covers it>\", and stop. When it covers part: rewrite the row in place to what is left, S or M with a brief. When it covers none: rewrite the row so its difference from that work is plain.")
    } else {
        format!("Split it into agent rows each #size/s or #size/m with a brief (notes ptask {p} --owner agent split {id} --as ...), or, when it is one piece of work, rewrite the row in place to S or M with a brief.")
    };
    // The judge reads a brief cut to DISPATCH_DETAIL_CHARS, so a brief whose goal or check sits past it is skipped as unclear (ar-11438).
    let chars = crate::dispatch_constants::DISPATCH_DETAIL_CHARS;
    format!(
        "Shape agent row {id} of {p}, which no worker can take as it reads ({}). {how} The judge reads only the first {chars} characters of a brief, so put goal, do and check inside them and any history after them. Change no code. A row kept in place: agent-queue return {id} --why \"shaped in place\", so dispatch picks it; a split: agent-queue move {id} done --status ok. Row: {}\n",
        m.why, m.raw
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> Value {
        json::parse(
            r#"{"rows":[
            {"id":"a-1","project":"p","owner":"agent","state":"open","raw":"- [ ] fix it <!-- id:a-1 -->","tags":[]},
            {"id":"a-2","project":"p","owner":"agent","state":"doing","raw":"- [/] run it","tags":[]},
            {"id":"a-3","project":"p","owner":"agent","state":"open","raw":"- [ ] after it","tags":["after/a-1"]},
            {"id":"h-1","project":"p","owner":"human","state":"open","raw":"- [ ] #from/ar-9 filed","tags":[]},
            {"id":"a-4","project":"p","owner":"agent","state":"open","raw":"- [ ] #from/AR-9 also","tags_cased":["outbox/ar-9"],"tags":["outbox/ar-9"]}
            ]}"#,
        )
        .unwrap()
    }

    #[test]
    fn a_move_needs_its_row_open_and_unowned_and_a_settle_a_started_row() {
        let report = json::parse(
            r#"{"rows":[
            {"project":"p","key":"a-1","move":"shape","why":"too big\there"},
            {"project":"p","key":"a-2","move":"shape"},
            {"project":"p","key":"a-2","move":"settle"},
            {"project":"p","key":"a-3","move":"sheet","live":true},
            {"project":"p","key":"a-3","move":"link","live":true,"item":"ar-5"},
            {"project":"p","key":"zz","move":"gate"},
            {"project":"p","key":"a-1","move":"report"}]}"#,
        )
        .unwrap();
        let m = moves(&board(), &report);
        let got: Vec<_> = m.iter().map(|m| (m.mv.as_str(), m.id.as_str())).collect();
        assert_eq!(
            got,
            vec![("shape", "a-1"), ("settle", "a-2"), ("link", "a-3")]
        );
        assert!(m[0].gated, "a-3 waits on a-1");
        assert_eq!(m[0].why, "too big here");
        assert_eq!(m[0].raw, "fix it");
        assert_eq!(m[0].gate, "-");
        assert_eq!(
            m[2].why,
            "the story row of open item ar-5, which has no row"
        );
    }

    #[test]
    fn an_outbox_copy_is_an_open_row_of_the_profile_filed_from_the_slug() {
        assert_eq!(outbox_copy(&board(), "AR-9", "a-1", ""), vec!["h-1"]);
        assert!(outbox_copy(&board(), "ar-9", "h-1", "").is_empty());
    }

    #[test]
    fn a_gated_row_is_shaped_in_place_and_an_ask_by_an_ask() {
        let m = |gated, rec: &str, why: &str| Move {
            mv: "shape".into(),
            prof: String::new(),
            project: "p".into(),
            id: "a-1".into(),
            gate: "-".into(),
            rec: rec.into(),
            item: "-".into(),
            gated,
            why: why.into(),
            raw: "fix it".into(),
        };
        // a row an open row gates #after/ on keeps its id even as a duplicate: a drop would remove the
        // id the gate reads; agent-queue's clear_shaping_row finds the paragraph by its lead (SHAPE_LEAD)
        let dup = shape_brief(&m(
            true,
            "-",
            "judge: duplicate: twin-open does the same fix",
        ));
        assert!(dup.contains("keep its id") && !dup.contains("agent-queue drop"));
        assert!(dup.starts_with("Shape agent row a-1 of p, "));
        // a split closes the shaping item with a close agent-queue takes (ar-8832)
        assert!(dup.contains("a split: agent-queue move a-1 done --status ok"));
        // the session is told the judge's cut, read from the constant the judge cuts by, not copied (ar-11438)
        let cut = crate::dispatch_constants::DISPATCH_DETAIL_CHARS;
        assert!(dup.contains(&format!(
            "The judge reads only the first {cut} characters of a brief"
        )));
        assert!(shape_brief(&m(false, "-", "judge: duplicate: ar-1")).contains("--dup-of"));
        assert!(shape_brief(&m(true, "ask", "x")).contains("never a sheet line"));
        assert!(shape_brief(&m(false, "-", "x")).starts_with(
            "Shape agent row a-1 of p, which no worker can take as it reads (x). Split it"
        ));
    }
}
