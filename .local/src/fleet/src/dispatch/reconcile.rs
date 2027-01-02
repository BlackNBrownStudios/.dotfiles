//! The gate settle of the reap (P231 of the switch-over, P295): after the session loop, the board is reconciled with
//! the asks and the queue. A row whose ask was answered, cancelled, routed or can never match goes where the answer
//! says (a start, the human's sheet, a drop on the human's words) or onto its board's decision sheet (sheet.rs); a
//! row held by its failures joins that sheet; a shaping item whose row closed is cancelled; and a row gated on a dead
//! row waits on the rows its work went to (movedgates.rs). Only the human drops a row (P15).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table), one a reap step each, so the reap's
//! pass_mark times each on its own:
//! shaped-away       each queued shaping item whose row closed, cancelled as moot, a line each (cancel_shaped_away)
//! sheets            each pending decision sheet tidied: no open row -> cancelled, finished lines off, one a board (sheettidy.rs tidy_sheets)
//! failed-rows       each open agent row its failures hold, on its board's decision sheet, a line each (ask_failed_rows)
//! answered-gates    each open agent row on a dead #ask/ gate, settled by its ask, and each human row they answered drop (settle_answered_gates)
//! moved-gates       each open row gated #after/ on a dead row, moved to the rows its work went to (follow_moved_gates)

use super::candidates::judged_keys;
use super::closers::{self, BoardRow};
use super::op::Ops;
use super::reap::ask_read;
use super::settle_tree::ask_show;
use super::sheet::{agent_row, to_human, Handed, Page, Sheets};
use super::stuck::{ask_post, posting};
use super::switch::{load_gates, Pass};
use super::sys::{self, TOOL};
use super::{feed, key_text, movedgates, orphans, verbs};
use crate::ask::due::SHEET_Q;
use crate::ask::sys::Opt;
use crate::dispatch_conf::Conf;
use crate::queue::asks;
use crate::queue::asktool::Post;
use crate::queue::cancel::is_cancel_answer;
use fleet_base::call::{emit, say};
use fleet_base::clock;
use fleet_base::ere::{re_quote, Ere};
use fleet_base::json::{self, Value};
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

pub(super) const OPS: &Ops = &[
    ("shaped-away", &[], 0, |_| Ok(cancel_shaped_away())),
    ("sheets", &[], 0, |_| Ok(super::sheettidy::tidy_sheets())),
    ("failed-rows", &[], 0, |_| Ok(ask_failed_rows())),
    ("answered-gates", &[], 0, |_| {
        settle_answered_gates(&mut Pass::default())
    }),
    ("moved-gates", &[], 0, |_| {
        follow_moved_gates(&mut Pass::default())
    }),
];

/// An answer or cancel that says to skip the work; the human's alone drops a row.
const SETTLE_SKIP: &str =
    r"\b(skip|skipped|drop|cancel|cancelled|abandon|scrap|not needed|no longer needed)\b";

/// An opening (`opening`) that defers the work: it starts with a hold, or ends on one ("b not yet", "do it later").
/// keep alone is no hold: "keep the new name" is work to do.
const SETTLE_HOLD: &str = r"^(hold|held|wait|parked?|defer|postpone|paused?|later|not yet|not now|keep (it|this|that|them) (held|on hold|parked|waiting|as is))\b|\b(later|not yet|not now|on hold)$";

/// An option slug that is a hold whatever its meaning says, the whole slug: keep-going and no-wait are work.
const HOLD_SLUG: &str = "^(hold|held|later|keep|wait|park|defer|postpone|pause|not-yet|not-now)$";

/// An opening that refuses the work: as settled as a hold.
const SETTLE_NO: &str =
    r"^(no|nope|reject|deny|decline|refuse|stop|do not|don[^ ]*t|never|neither|none|abort)\b";

/// An opening that reads as a no and is a go.
const SETTLE_GO: &str =
    r"^(no[ -]need|no-wait|no (problem|rush|objection)|(do not|don[^ ]*t) (wait|hold))";

/// What a cancelled ask posed again opens its context with, so it is posed once: posed again, it is cancelled for
/// good and its row goes on the decision sheet. A cancel is nobody deciding (lesson 2026-09-16).
const REPOSED_MARK: &str = "Re-posed by fleet-dispatch:";

/// A row's own word on a sheet: "gm-4 sheet", "gm-4: start", "gm-4:start".
const SHEET_WORD: &str =
    "([[:space:]]*[:=][[:space:]]*|[[:space:]]+)(start|sheet|drop)([^a-z0-9_-]|$)";

/// `sed -n '/^<f>: */{s///p;q;}'`: the ask's first `<f>:` line, the spaces after its colon cut.
fn field<'a>(ask: &'a str, f: &str) -> &'a str {
    ask.lines()
        .find_map(|l| l.strip_prefix(f)?.strip_prefix(':'))
        .map_or("", |v| v.trim_start_matches(' '))
}

/// A why for a drop or a sheet line: plain ASCII, no # (a tag) or <> (a marker end), at most `n` long.
fn plain(s: &str, n: usize) -> String {
    s.chars()
        .filter(|c| (' '..='~').contains(c) && !"#<>".contains(*c))
        .take(n)
        .collect()
}

/// A cancel's reason as a why says it.
fn given(rsn: &str) -> &str {
    if rsn.is_empty() {
        "no reason given"
    } else {
        rsn
    }
}

/// The human's board of project `p`.
fn human_row(prof: &str, p: &str) -> BoardRow {
    BoardRow {
        lane: String::new(),
        ..agent_row(prof, p)
    }
}

/// `notes [--profile P] ptask <p> --owner agent <words>`; whether notes took it.
fn ptask(prof: &str, p: &str, words: &[&str]) -> bool {
    closers::notes(&agent_row(prof, p), words, &Opt::silent()).ok()
}

/// The open agent rows of the board with an id, those in `## Waiting` too when the read lists them: profile, project,
/// id and the row.
fn open_agent_rows(board: &Value) -> Vec<(String, String, String, &Value)> {
    open_rows(board, "agent")
}

/// open_agent_rows for the rows of `owner`.
fn open_rows<'a>(board: &'a Value, owner: &str) -> Vec<(String, String, String, &'a Value)> {
    ["rows", "waiting"]
        .iter()
        .flat_map(|k| board.at(k).items())
        .filter(|r| {
            r.str_at("state") == "open" && r.str_at("owner") == owner && !r.at("id").is_null()
        })
        .map(|r| {
            (
                r.str_at("profile").to_string(),
                r.str_at("project").to_string(),
                r.at("id").text(),
                r,
            )
        })
        .collect()
}

/// cancel_shaped_away: a queued shaping item whose row closed before it started (a plan split it, the human
/// dropped it) is cancelled as moot, its why the row's marker: its brief is to rewrite a row no board shows open,
/// and left queued it reads as live work. Only a queued one: a started item's session closes its own. A read that
/// fails changes nothing. Why: ar-8625's shaping item sat queued after a plan split it (ar-10153).
pub(super) fn cancel_shaped_away() -> i32 {
    if verbs::held("land") {
        return 0;
    }
    let Some(items) = sys::queue_items(&["list", "--json", "--state", "active"]) else {
        return 0;
    };
    let row_re = Ere::new(":[a-z]{2,4}-[0-9]+$");
    let shaping: Vec<(String, String)> = items
        .iter()
        .filter(|it| it.str_at("state") == "queued")
        .filter(|it| {
            format!(" {} ", it.str_at("tags")).contains(" shaping ")
                && row_re.is_match(it.str_at("row"))
        })
        .map(|it| {
            let id = it
                .str_at("row")
                .rsplit(':')
                .next()
                .unwrap_or("")
                .to_string();
            (key_text(it, "slug"), id)
        })
        .collect();
    if shaping.is_empty() {
        return 0;
    }
    let ids: Vec<String> = shaping
        .iter()
        .map(|(_, id)| id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let Some(board) = sys::board(&ids) else {
        return 0;
    };
    let closed = closed_rows(&board);
    for (slug, id) in shaping {
        let Some(why) = closed.get(&id) else { continue };
        let w = format!("row {id} closed before its shaping started ({why})");
        let r = sys::call_ran(sys::queue(&["drop", &slug, "--as", "moot", "--why", &w]));
        if !r.ok() {
            let last = sys::last_line(&r);
            say(TOOL, &format!("cancel_shaped_away: could not cancel shaping item {slug} of closed row {id}: {last}"));
            continue;
        }
        sys::logline(&format!(
            "cancelled shaping item {slug}: its row {id} closed ({why})"
        ));
        emit(format!(
            "cancelled shaping item {slug} (row {id} closed: {why})"
        ));
    }
    0
}

/// Each row id every copy of which is done, with its drop marker ("dropped: ...") or "done".
fn closed_rows(board: &Value) -> HashMap<String, String> {
    let rows: Vec<&Value> = board
        .at("rows")
        .items()
        .iter()
        .filter(|r| !r.at("id").is_null())
        .collect();
    let dropped = Ere::new("(dropped: .*)$");
    let mut by: HashMap<String, Vec<&Value>> = HashMap::new();
    for r in rows {
        by.entry(r.at("id").text()).or_default().push(r);
    }
    by.into_iter()
        .filter(|(_, rs)| rs.iter().all(|r| r.str_at("state") == "done"))
        .map(|(id, rs)| {
            let m = dropped.group(rs[0].str_at("marker"), 1);
            (id, if m.is_empty() { "done".into() } else { m })
        })
        .collect()
}

/// The done items that name a row and a PR, read once a reap step and only by one that needs them.
#[derive(Default)]
struct Done(Option<Vec<Value>>);

impl Done {
    /// land_row (orphans.rs): 0 the row closed or its PR is open, 1 no PR holds it, 2 its forge did not answer,
    /// 3 the done items were not read.
    fn land_row(&mut self, p: &str, id: &str) -> i32 {
        if self.0.is_none() {
            let Some(items) =
                sys::queue_items(&["list", "--json", "--state", "done", "--since", "3650d"])
            else {
                return 3;
            };
            let named = |it: &Value| !it.str_at("row").is_empty() && !it.str_at("pr").is_empty();
            self.0 = Some(items.into_iter().filter(named).collect());
        }
        orphans::land_row(self.0.clone().unwrap_or_default(), &format!("{p}:{id}"))
    }
}

/// ask_failed_rows: an open agent row its failures hold (DISPATCH_FIX_TRIES failed records since its last
/// `cleared`, or one marked `hold`) joins its board's decision sheet with each failure's reason, recommended start,
/// or sheet when one failure holds at once. The sheet is an approval: only the human answers it, and it offers no
/// drop (plan naur P4). A `cleared` record naming the sheet ends the hold once the row is on it, so only the answer
/// decides; a row that did not join keeps its hold and joins on the next reap. Work that merged though the row
/// stayed open closes it instead (2026-11-21: ar-4041 and ar-225 asked after their PRs merged).
pub(super) fn ask_failed_rows() -> i32 {
    let held = match judged_keys() {
        Ok(k) => k,
        Err(_) => {
            sys::logline("ask_failed_rows: the verdicts could not be read, so the next reap asks");
            return 1;
        }
    };
    if !held.iter().any(|k| k.split('\t').nth(1) == Some("agent")) {
        return 0;
    }
    let Some(board) = sys::board(&[]) else {
        return 0;
    };
    let (mut sheets, mut done) = (Sheets::default(), Done::default());
    for (prof, p, key, row) in open_agent_rows(&board) {
        if !held.contains(&format!("{p}\tagent\t{key}\t*\t*")) || done.land_row(&p, &key) == 0 {
            continue;
        }
        let text = row_text(row);
        let (n, hold, why) = match failures(&crate::dispatch_conf::verdicts_file(), &p, &key) {
            Ok(f) => f,
            Err(e) => {
                sys::logline(&format!(
                    "ask_failed_rows: {p} agent row {key} keeps its hold: {e}"
                ));
                continue;
            }
        };
        let rec = if hold { "sheet" } else { "start" };
        let line = format!("its last {n} runs failed: {why}; {text}");
        let at = Page {
            profile: &prof,
            project: &p,
        };
        if !sheets.join(at, &key, rec, &line, "") {
            sys::logline(&format!(
                "ask_failed_rows: {p} agent row {key} did not join its board's decision sheet"
            ));
            continue;
        }
        let aid = sheets.of(at);
        if !record_cleared(&p, &key, &aid) {
            sys::logline(&format!("ask_failed_rows: could not record {p} agent row {key}'s move to sheet {aid}, so its hold stays"));
            continue;
        }
        sys::logline(&format!(
            "put {p} agent row {key} on decision sheet {aid} after {n} failures"
        ));
        emit(format!(
            "asked about {p}: {key} (failed {n} times, decision sheet {aid})"
        ));
    }
    0
}

/// The row's text for its sheet line: printable ASCII with no # or ", at most 120 long.
fn row_text(row: &Value) -> String {
    row.or("text", row.at("raw"))
        .text()
        .chars()
        .filter(|c| (' '..='~').contains(c) && !"#\"".contains(*c))
        .take(120)
        .collect()
}

/// The `cleared` record that ends the row's hold now that sheet `aid` asks about it; whether it was written.
fn record_cleared(p: &str, key: &str, aid: &str) -> bool {
    let s = |v: &str| Value::Str(v.to_string());
    let cleared = Value::obj(vec![
        ("project", s(p)),
        ("owner", s("agent")),
        ("key", s(key)),
        ("verdict", s("cleared")),
        (
            "reason",
            s(&format!("asked the human: decision sheet {aid}")),
        ),
        ("ask", s(aid)),
        ("at", s(&clock::local_is(clock::now()))),
    ]);
    let file = crate::dispatch_conf::verdicts_file();
    crate::dispatch_conf::verdicts_append(&file, &format!("{}\n", cleared.to_json())).is_ok()
}

/// The agent row's failed records since its last `cleared`: their count, whether one holds at once, and their
/// reasons, plain ASCII and at most 600 long. Err when the verdicts log at `file` does not read.
fn failures(file: &Path, p: &str, key: &str) -> Result<(usize, bool, String), String> {
    let text = crate::dispatch_conf::verdicts_read(file)?;
    let mine: Vec<Value> = text
        .lines()
        .filter_map(json::parse)
        .filter(|v| {
            v.str_at("project") == p && v.str_at("owner") == "agent" && v.str_at("key") == key
        })
        .filter(|v| matches!(v.str_at("verdict"), "failed" | "cleared"))
        .collect();
    let from = mine
        .iter()
        .rposition(|v| v.str_at("verdict") == "cleared")
        .map_or(0, |i| i + 1);
    let since = &mine[from..];
    let hold = since.iter().any(|v| v.at("hold") == &Value::Bool(true));
    let no = Value::Str("no reason recorded".into());
    let why: Vec<String> = since.iter().map(|v| v.or("reason", &no).text()).collect();
    let why: String = why
        .join("; ")
        .chars()
        .filter(|c| (' '..='~').contains(c))
        .take(600)
        .collect();
    Ok((since.len(), hold, why))
}

/// sheet_pick: what the answer on a decision sheet does to one row's line: start, sheet or drop, else "" (the
/// answer does not decide it). The row's own word first ("gm-4 sheet", "gm-4: start"; drop only so, by the human's
/// word); else the one bulk option the rest of the answer names, every "<id> <word>" pair cut: recs is the line's own
/// recommendation in the sheet's context, start-all and sheet-all their word.
pub(super) fn sheet_pick(id: &str, answer: &str, ctx: &str) -> String {
    let (id, a) = (re_quote(&id.to_lowercase()), answer.to_lowercase());
    let own = Ere::new(&format!("(^|[^a-z0-9_-]){id}{SHEET_WORD}"));
    if own.is_match(&a) {
        return own.group(&a, 3);
    }
    // Named with any other word ("gm-4 leave, rest recs"), it is no part of the rest: a bulk word never starts it.
    if Ere::new(&format!("(^|[^a-z0-9_-]){id}([^a-z0-9_-]|$)")).is_match(&a) {
        return String::new();
    }
    // A key line (ar-12358) is decided by its own word alone: no bulk option starts a row the human kept.
    if Ere::new(&format!("(^| )- {id} \\(key[,)]")).is_match(&ctx.to_lowercase()) {
        return String::new();
    }
    let rest = Ere::new(&format!("(^|[^a-z0-9_-])[a-z]+-[0-9]+{SHEET_WORD}"))
        .substitute(&a, "\\1 \\4", true);
    let named: Vec<&str> = ["recs", "start-all", "sheet-all"]
        .into_iter()
        .filter(|o| Ere::new(&format!("(^|[^a-z0-9_-]){o}([^a-z0-9_-]|$)")).is_match(&rest))
        .collect();
    match named[..] {
        ["recs"] => {
            Ere::new(&format!("(^| )- {id} \\((start|sheet)")).group(&ctx.to_lowercase(), 2)
        }
        [b] => b.trim_end_matches("-all").to_string(),
        _ => String::new(),
    }
}

/// The capability key a sheet answer names for one row, "gm-4 sheet physical"; empty when it names none.
fn answer_key(id: &str, answer: &str) -> String {
    let id = re_quote(&id.to_lowercase());
    Ere::new(&format!(
        "(^|[^a-z0-9_-]){id}[[:space:]:=]+sheet[[:space:]]+(capability:[[:space:]]*)?([a-z][a-z0-9-]*)"
    ))
    .group(&answer.to_lowercase(), 3)
}

/// One open agent row on a dead #ask/ gate, and the ask it waits on as agent-ask shows it.
struct Line<'a> {
    prof: &'a str,
    p: &'a str,
    id: &'a str,
    g: &'a str,
    aid: &'a str,
    ask: &'a str,
    tags: &'a [String],
    /// A row of the human's lane, which only their own pick of the drop its gate names settles.
    human: bool,
}

impl Line<'_> {
    fn at(&self) -> Page<'_> {
        Page {
            profile: self.prof,
            project: self.p,
        }
    }

    /// The gate with its ask moved to `to`, any option it names kept.
    fn moved(&self, to: &str) -> String {
        format!(
            "ask/{to}{}",
            self.g
                .strip_prefix(&format!("ask/{}", self.aid))
                .unwrap_or("")
        )
    }

    fn retag(&self, to: &str) -> bool {
        ptask(
            self.prof,
            self.p,
            &["tag", "--add", to, "--remove", self.g, self.id],
        )
    }

    fn drop(&self, why: &str) {
        let row = if self.human {
            human_row(self.prof, self.p)
        } else {
            agent_row(self.prof, self.p)
        };
        if closers::notes(&row, &["drop", self.id, "--why", why], &Opt::silent()).ok() {
            sys::logline(&format!("dropped {} row {}: {why}", self.p, self.id));
        } else {
            say(
                TOOL,
                &format!(
                    "settle_answered_gates: could not drop {} row {} ({why})",
                    self.p, self.id
                ),
            );
        }
    }
}

/// What one settle reads and keeps across rows: the pass's gates, the sheet each board joined this run, and the
/// done items.
struct Gates<'a> {
    pass: &'a mut Pass,
    sheets: Sheets,
    done: Done,
}

/// settle_answered_gates: each open agent row on a dead #ask/ gate, settled by what its ask says (settle_one).
/// Open rows only: a started row's item already passed its gates. Those in `## Waiting` too: a sheet holds them, and
/// route puts one whose answer was not applied here on a new sheet each pass (ar-12357). An open human row only on the
/// gate its ask was answered drop on, which take_approved_rows no longer hands to an agent (ar-13568).
pub fn settle_answered_gates(pass: &mut Pass) -> Result<i32, String> {
    load_gates(pass)?;
    if !pass.gates_failed.is_empty() {
        return Ok(0);
    }
    let Some(board) = feed::read_feed().and_then(|t| json::parse(&t)) else {
        return Ok(0);
    };
    let agent = open_agent_rows(&board).into_iter().map(|r| (r, false));
    let human = open_rows(&board, "human").into_iter().map(|r| (r, true));
    let rows: Vec<(String, String, String, Vec<String>, bool)> = agent
        .chain(human)
        .map(|((prof, p, id, r), human)| {
            let tags = r
                .or("tags_cased", r.at("tags"))
                .items()
                .iter()
                .map(Value::text)
                .collect();
            (prof, p, id, tags, human)
        })
        .collect();
    let mut gs = Gates {
        pass,
        sheets: Sheets::default(),
        done: Done::default(),
    };
    for (prof, p, id, tags, human) in &rows {
        for g in tags {
            if !(g.len() > 4 && g.starts_with("ask/"))
                || gs.pass.gate_st.get(g).map(String::as_str) != Some("dead")
            {
                continue;
            }
            let aid = g[4..].split('/').next().unwrap_or("");
            let Ok(ask) = ask_show(gs.pass, aid) else {
                continue;
            };
            let line = Line {
                prof,
                p,
                id,
                g,
                aid,
                ask: &ask,
                tags,
                human: *human,
            };
            match gs.settle_one(&line) {
                Settled::Next => continue,
                Settled::Row => break,
                Settled::Stop => return Ok(0),
            }
        }
    }
    Ok(0)
}

enum Settled {
    /// The ask says nothing yet: the row's next gate.
    Next,
    /// The row is settled: the next row.
    Row,
    /// The done items were not read: nothing more this pass.
    Stop,
}

impl Gates<'_> {
    /// One dead #ask/ gate by its ask's status: a cancelled ask follows the ask it joined, closes the row by its
    /// merged work, or settles as a cancel; an open ask the gate can never match goes on the sheet now, not after the
    /// answer (ar-11937; an unread ask is no verdict); an answered one by its answer (any answerer's).
    fn settle_one(&mut self, l: &Line) -> Settled {
        let sheet = field(l.ask, "question").starts_with(SHEET_Q);
        if l.human {
            return self.human_drop(l, sheet);
        }
        match field(l.ask, "status") {
            "cancelled" => self.cancelled(l, sheet),
            "pending" => {
                let why = self.pass.gate_why.get(l.g).map_or("", String::as_str);
                if !why.contains("could not be read") {
                    let why = plain(
                        if why.is_empty() {
                            "its gate reads dead"
                        } else {
                            why
                        },
                        200,
                    );
                    self.sheet_dead(l, &format!("ask {} is open, but {why}", l.aid));
                }
                Settled::Row
            }
            "answered" if sheet => {
                self.sheet_line(l);
                Settled::Row
            }
            "answered" => {
                self.other_answer(l);
                Settled::Row
            }
            _ => Settled::Next,
        }
    }

    /// A row of the human's own: dropped when they answered its ask with the drop its gate names. Any other answer, and
    /// any the judge or an agent gave, leaves it on their sheet.
    fn human_drop(&mut self, l: &Line, sheet: bool) -> Settled {
        if sheet || field(l.ask, "status") != "answered" {
            return Settled::Next;
        }
        let pick = ask_read(self.pass, &["answer-names", l.aid]).unwrap_or_default();
        let (verdict, who, ans) = other_verdict(l.ask, &pick);
        if !(names_drop(l.g, &pick) && matches!(verdict, Other::Drop)) {
            return Settled::Next;
        }
        l.drop(&answered_why(l, &pick, &who, &ans));
        Settled::Row
    }

    /// A cancelled ask: join_ask moved the asker to an older ask, or expire cancelled it as a duplicate of the answer
    /// the human gave since (ar-4703), so the gate follows, options and all. Else its row closes by merged work, or
    /// waits on its open PR (land_row); a forge that did not answer is read again next pass. Only with no merged PR is
    /// the work not done: a routed ask settles as routed, any other as a cancel.
    fn cancelled(&mut self, l: &Line, sheet: bool) -> Settled {
        let rsn = plain(field(l.ask, "closed_reason"), 160);
        let joined = Ere::new("^(joined|duplicate of) ([A-Za-z0-9_-]+):");
        // An ask for one protected change cancelled as superseded (its PR moved) goes to the ask for the content the
        // PR has now (agent-ask successor, ar-12346); a human's or a moot cancel of one goes on below.
        let (how, to) = if joined.is_match(&rsn) {
            let how = joined.group(&rsn, 1);
            let how = if how == "joined" {
                how
            } else {
                "was cancelled as a duplicate of".to_string()
            };
            (how, joined.group(&rsn, 2))
        } else if rsn.starts_with("superseded:") {
            let to = ask_read(self.pass, &["successor", l.aid]).unwrap_or_else(|why| {
                say(TOOL, &format!("settle_answered_gates: {why}"));
                String::new()
            });
            ("was superseded by".to_string(), to)
        } else {
            (String::new(), String::new())
        };
        if !to.is_empty() && ask_show(self.pass, &to).is_ok() {
            if l.retag(&l.moved(&to)) {
                sys::logline(&format!(
                    "moved {} row {} from #{} to ask {to}: ask {} {how} it",
                    l.p, l.id, l.g, l.aid
                ));
            } else {
                say(
                    TOOL,
                    &format!(
                        "settle_answered_gates: could not retag {} row {} from #{} to #ask/{to}",
                        l.p, l.id, l.g
                    ),
                );
            }
            return Settled::Row;
        }
        match self.done.land_row(l.p, l.id) {
            3 => {
                say(
                    TOOL,
                    "settle_answered_gates: could not read the done queue items",
                );
                Settled::Stop
            }
            1 if !self.routed(l, &rsn) => {
                self.cancelled_gate(l, &rsn, sheet);
                Settled::Row
            }
            _ => Settled::Row,
        }
    }

    /// settle_cancelled_gate: a row on an ask cancelled before anyone answered it, not routed and not closed by its
    /// work. A cancelled sheet is not posed again whole: each of its rows joins the next one, and its words drop
    /// none. The human's dated words close the row only when they say so and no other gate holds it
    /// (cancel_closes_row); else the row goes on the sheet, never posed the dismissed question again (ar-8367). A moot
    /// cancel takes the gate off. Any other is posed again once (repose_ask), else the row goes on the sheet (ar-8874).
    fn cancelled_gate(&mut self, l: &Line, rsn: &str, sheet: bool) {
        if sheet {
            self.rejoin(
                l,
                &format!("sheet {} was cancelled ({})", l.aid, given(rsn)),
                false,
            );
        } else if cancelled_by_human(rsn) {
            if cancel_closes_row(&self.pass.gate_st, rsn, l.tags, l.g) {
                drop_cancelled_row(l, rsn);
            } else {
                let why = format!(
                    "ask {} was cancelled in the human's words, and {} waited on it: {rsn}",
                    l.aid, l.g
                );
                self.sheet_dead(l, &why);
            }
        } else if cancelled_moot(rsn) {
            if ptask(l.prof, l.p, &["tag", "--remove", l.g, l.id]) {
                sys::logline(&format!(
                    "took #{} off {} row {}: ask {} was cancelled as moot ({rsn})",
                    l.g, l.p, l.id, l.aid
                ));
            } else {
                let what = format!(
                    "could not take #{} off {} row {} (ask {} cancelled as moot)",
                    l.g, l.p, l.id, l.aid
                );
                say(TOOL, &format!("settle_answered_gates: {what}"));
            }
        } else if !self.repose(l, rsn) {
            let why = format!(
                "ask {} was cancelled ({}) and is not posed again, and {} waited on it",
                l.aid,
                given(rsn),
                l.g
            );
            self.sheet_dead(l, &why);
        }
    }

    /// settle_routed_gate: a row gated on an ask agent-ask routed to the human's sheet (`routed_row:`), which is never
    /// posed again: a post files a second row for the same act (ar-8410). Cancelled after it was routed, the act is
    /// off: the row drops on the human's dated words to close (cancel_closes_row), else it goes on the sheet
    /// (ar-8874). Otherwise the ask stands for the act and the row keeps its gate until the sheet row closes it
    /// (ar-8574). False, doing nothing, for an ask never routed.
    fn routed(&mut self, l: &Line, rsn: &str) -> bool {
        if field(l.ask, "routed_row").is_empty() {
            return false;
        }
        if !field(l.ask, "routed_cancelled").is_empty()
            || !field(l.ask, "closed_reason").starts_with("routed at ")
        {
            if cancelled_by_human(rsn) && cancel_closes_row(&self.pass.gate_st, rsn, l.tags, l.g) {
                drop_cancelled_row(l, rsn);
            } else {
                let why = format!(
                    "ask {} was cancelled after it was routed to the human's sheet ({}), so no close of its row answers {}",
                    l.aid,
                    given(rsn),
                    l.g
                );
                self.sheet_dead(l, &why);
            }
        }
        true
    }

    /// repose_ask: a cancelled ask posed again once, in its row's project when it was filed with none (ar-5747), as a
    /// gate when ask_failed_rows posted it as an approval (a `cleared` verdict names it), its context opening with
    /// REPOSED_MARK and REPOSED/<ask id> naming the new ask, the row's gate moved to it. False when it is not posed
    /// again (posed once already, an ask for one protected change, or no question), so the caller puts the row on the sheet.
    fn repose(&mut self, l: &Line, rsn: &str) -> bool {
        let ctx = field(l.ask, "context");
        // Nor an ask for one protected change: a copy holds content its PR may no longer have, and agent-land takes a
        // yes only to the ask as it posted it (ask/consent.rs), so it could approve nothing (ar-12346).
        if ctx.starts_with(REPOSED_MARK) || ask_read(self.pass, &["successor", l.aid]).is_ok() {
            return false;
        }
        let record = sys::dir().join("reposed").join(l.aid);
        let new = std::fs::read_to_string(&record)
            .unwrap_or_default()
            .trim_end_matches('\n')
            .to_string();
        let known =
            Ere::new("^[A-Za-z0-9_-]+$").is_match(&new) && ask_show(self.pass, &new).is_ok();
        let new = if known {
            new
        } else {
            // A post that failed leaves the gate for the next pass; one with no question goes on the sheet.
            let Some(posted) = post_again(l, rsn, ctx) else {
                return !field(l.ask, "question").is_empty();
            };
            let wrote = std::fs::create_dir_all(record.parent().unwrap_or(&record))
                .and_then(|()| std::fs::write(&record, format!("{posted}\n")));
            if wrote.is_err() {
                say(
                    TOOL,
                    &format!(
                        "settle_answered_gates: could not record {posted} as the re-post of {}",
                        l.aid
                    ),
                );
            }
            posted
        };
        let gate = l.moved(&new);
        if l.retag(&gate) {
            sys::logline(&format!(
                "posed cancelled ask {} again as {new}: {} row {} waits on it",
                l.aid, l.p, l.id
            ));
            emit(format!(
                "asked again about {}: {} (ask {} was cancelled, now #{gate})",
                l.p, l.id, l.aid
            ));
        } else {
            say(
                TOOL,
                &format!(
                    "settle_answered_gates: could not retag {} row {} from #{} to #{gate}",
                    l.p, l.id, l.g
                ),
            );
        }
        true
    }

    /// settle_sheet_line: do what the answered sheet says to one of its rows (sheet_pick), never SETTLE_SKIP over the
    /// whole answer, so a "gm-4 drop" drops gm-4 alone. start retags it #ask/<sheet>, a gate the answer clears; sheet
    /// moves it to the human lane (to_human, the capability its line names); drop drops it on the human's words; an
    /// answer that does not decide it puts it on the next sheet. A bare #ask/<sheet> (a start) reads dead only on an
    /// answer that names several options; that row goes on the next sheet too.
    fn sheet_line(&mut self, l: &Line) {
        if !l.g.ends_with("/line") {
            self.rejoin(
                l,
                &format!("your answer on sheet {} named several options", l.aid),
                false,
            );
            return;
        }
        let (ans, ctx) = (field(l.ask, "answer"), field(l.ask, "context"));
        let pick = sheet_pick(l.id, ans, ctx);
        let why = format!(
            "the human answered \"{}\" on decision sheet {}",
            plain(ans, 160),
            l.aid
        );
        let (p, id, g) = (l.p, l.id, l.g);
        match pick.as_str() {
            "start" => {
                if !l.retag(&format!("ask/{}", l.aid)) {
                    say(TOOL, &format!("settle_answered_gates: could not retag {p} row {id} from #{g} to #ask/{}", l.aid));
                    return;
                }
            }
            "sheet" => {
                if !self.hand_to_human(l, ctx, &why) {
                    return;
                }
            }
            "drop" => {
                if !ptask(l.prof, p, &["drop", id, "--why", &why]) {
                    say(
                        TOOL,
                        &format!("settle_answered_gates: could not drop {p} row {id} ({why})"),
                    );
                    return;
                }
            }
            _ => {
                self.rejoin(l, &format!("{why}, which did not name it"), false);
                return;
            }
        }
        sys::logline(&format!(
            "decision sheet {}: {p} row {id} -> {pick} ({why})",
            l.aid
        ));
    }

    /// The sheet answer's "sheet" for one line: the row moves to the human lane with the capability its line names, or
    /// on a line with none the key the answer names, its gate off; one notes will not move goes on the next sheet, as
    /// a key line when notes wants a capability key (ar-12358). False when it did not move.
    fn hand_to_human(&mut self, l: &Line, ctx: &str, why: &str) -> bool {
        let (p, id, g) = (l.p, l.id, l.g);
        let mut cap = Ere::new(&format!(
            "(^| )- {} \\(sheet, capability: ([^)]+)\\)",
            re_quote(id)
        ))
        .group(ctx, 2);
        if cap.is_empty() {
            cap = answer_key(id, field(l.ask, "answer"));
        }
        let details: Vec<String> = (!cap.is_empty())
            .then(|| format!("capability: {cap}"))
            .into_iter()
            .collect();
        let no_key = match to_human(l.prof, p, id, &details) {
            Handed::Done => None,
            Handed::NoKey => Some(true),
            Handed::Failed => Some(false),
        };
        if let Some(key) = no_key {
            let without = if key { " without a capability key" } else { "" };
            let w = format!("{why}, but notes would not move it to your sheet{without}");
            self.rejoin(l, &w, key);
            return false;
        }
        if !closers::notes(
            &human_row(l.prof, p),
            &["tag", "--remove", g, id],
            &Opt::silent(),
        )
        .ok()
        {
            say(TOOL, &format!("settle_answered_gates: {p} row {id} moved to the human lane, but #{g} stayed on it"));
        }
        true
    }

    /// sheet_rejoin: the row's line of a sheet that did not settle it goes on the board's next sheet, its
    /// recommendation kept (sheet when its line is gone). `key` makes it a key line: its why asks for the key or the
    /// row's own start, and only those settle it, so recs never starts it (sheet_pick, ar-12358).
    fn rejoin(&mut self, l: &Line, why: &str, key: bool) {
        let re = Ere::new(&format!(
            "(^| )- {} \\((start|sheet|key)([^)]*)\\)",
            re_quote(l.id)
        ));
        let ctx = field(l.ask, "context");
        let rec = if key {
            "key".into()
        } else if re.is_match(ctx) {
            format!("{}{}", re.group(ctx, 2), re.group(ctx, 3))
        } else {
            "sheet".into()
        };
        let id = l.id;
        let text = if rec == "key" {
            format!("{why}; answer \"{id} sheet <key>\" with a key of capabilities.md, or \"{id} start\" to give it to an agent, since recs leaves it here")
        } else {
            why.to_string()
        };
        if self.sheets.join(l.at(), id, &rec, &text, l.g) {
            sys::logline(&format!(
                "decision sheet {}: {} row {} -> the next sheet ({why})",
                l.aid, l.p, l.id
            ));
        } else {
            say(TOOL, &format!("settle_answered_gates: {} row {} did not join its board's next decision sheet ({why})", l.p, l.id));
        }
    }

    /// settle_other_answer: an answered ask that is no decision sheet, its gate still dead, settled as other_verdict
    /// reads it.
    fn other_answer(&mut self, l: &Line) {
        let pick = ask_read(self.pass, &["answer-names", l.aid]).unwrap_or_default();
        let (verdict, who, ans) = other_verdict(l.ask, &pick);
        let why = answered_why(l, &pick, &who, &ans);
        match verdict {
            Other::Drop => l.drop(&why),
            Other::Held => held(l, &who, &ans),
            Other::Start => start(l, &who, &ans),
            Other::Sheet => self.sheet_dead(l, &why),
        }
    }

    /// sheet_dead: a row on a dead #ask/ gate no answer will settle joins its board's decision sheet, recommended
    /// sheet, the gate off in the same write: never a start or a drop, and never hidden for good on a gate that cannot
    /// clear (ar-8874). A sheet that will not take it leaves the gate for the next pass.
    fn sheet_dead(&mut self, l: &Line, why: &str) {
        if self.sheets.join(l.at(), l.id, "sheet", why, l.g) {
            let aid = self.sheets.of(l.at());
            sys::logline(&format!(
                "put {} row {} on decision sheet {aid}: {why}",
                l.p, l.id
            ));
        } else {
            say(TOOL, &format!("settle_answered_gates: {} row {} did not join its board's decision sheet ({why})", l.p, l.id));
        }
    }
}

/// Whether the row gate `g` names the drop its ask was answered with (asks::drops); `pick` is agent-ask answer-names'
/// output, an option a line.
fn names_drop(g: &str, pick: &str) -> bool {
    let named: Vec<String> = pick.lines().map(str::to_lowercase).collect();
    asks::drops(g, &named)
}

/// The answer that settles a row on a dead gate, as its drop or its sheet line says it.
fn answered_why(l: &Line, pick: &str, who: &str, ans: &str) -> String {
    let waited = if names_drop(l.g, pick) {
        format!("which #{} waited on", l.g)
    } else {
        format!("and #{} waited on another answer", l.g)
    };
    format!("{who} answered \"{ans}\" to ask {}, {waited}", l.aid)
}

/// What an answer on a dead gate's ask that is no decision sheet does to its row.
#[derive(Debug)]
enum Other {
    /// The human's skip, or their pick of a drop or cancel option: the row drops.
    Drop,
    /// An answer that defers the work, or the human's no: the row stays with agents, dated, and nothing asks again
    /// (held).
    Held,
    /// Any other answer of the human's: the answer clears the gate and an agent does what it says (start).
    Start,
    /// Any other answer of the judge's or an agent's: the row goes on the decision sheet (sheet_dead).
    Sheet,
}

/// Where a decision is said: the first clause of an answer or of an option's meaning, lower case, past the option it
/// picks. "b: it is pushed. Keep the switch off" opens with "it is pushed", which is no hold.
fn opening(s: &str, pick: &str) -> String {
    let mut rest = s.to_lowercase().trim().to_string();
    for lead in ["in session:", pick, "ok", "please"] {
        let after = rest
            .strip_prefix(lead)
            .filter(|r| !r.starts_with(|c: char| c.is_alphanumeric()));
        let after = after.map(|r| r.trim_start_matches(|c: char| !c.is_alphanumeric()));
        if let Some(r) = after.filter(|r| !r.is_empty()) {
            rest = r.to_string();
        }
    }
    let clause = rest.split(['.', ',', ';', ':', '!', '(']).next();
    clause.unwrap_or_default().trim().to_string()
}

/// other_verdict: an answer of the human's is a decision, so it never puts the row on the sheet: words that open with a
/// hold hold it, over any skip after them; their skip, where their words or the picked option's meaning opens,
/// drops it ("a for the three keys. Drop the codex one" is none), and so does their pick of a drop or cancel option,
/// on an approval too, unless the words refuse it ("don't drop it"); an option that is a hold, a no, or
/// anything but the yes on an approval holds it; any other answer starts it. The judge's or an agent's holds it on a
/// hold option alone, and any other goes to the human on the sheet (P15, ar-7844). `pick` is agent-ask answer-names'
/// slug. Also who answered and the answer as a why quotes it, a bare slug with its meaning.
fn other_verdict(ask: &str, pick: &str) -> (Other, String, String) {
    let pick = pick.to_lowercase();
    let pick = if pick.contains('\n') {
        ""
    } else {
        pick.as_str()
    };
    let mut ans = field(ask, "answer").to_string();
    let notes = field(ask, "option_notes")
        .split('|')
        .chain(std::iter::repeat(""));
    let note = field(ask, "options")
        .split('|')
        .zip(notes)
        .find(|(o, n)| !pick.is_empty() && o.to_lowercase() == pick && !n.is_empty())
        .map_or("", |(_, n)| n);
    let (said, means) = (opening(&ans, pick), opening(note, ""));
    let (hold, no, go) = (
        Ere::new(SETTLE_HOLD),
        Ere::new(SETTLE_NO),
        Ere::new(SETTLE_GO),
    );
    let refuses = |s: &str| no.is_match(s) && !go.is_match(s);
    let skip = Ere::icase(&format!("^{SETTLE_SKIP}"));
    // The words as typed, the pick left on: "drop: never worth it" refuses nothing.
    let drops = is_cancel_answer(pick) && !refuses(&opening(&ans, ""));
    let skips = drops || skip.is_match(&said) || skip.is_match(&means);
    let hold_slug = Ere::new(HOLD_SLUG).is_match(pick);
    if !note.is_empty() && ans.to_lowercase() == pick {
        ans = format!("{ans}: {note}");
    }
    // Unset is the human, as the judge reads it (ask/judge.rs).
    let by = field(ask, "answered_by");
    let verdict = if !(by.is_empty() || by == "human") {
        if hold_slug {
            Other::Held
        } else {
            Other::Sheet
        }
    } else if hold.is_match(&said) {
        Other::Held
    } else if skips {
        Other::Drop
    } else if hold_slug
        || hold.is_match(&means)
        || [said.as_str(), means.as_str(), pick]
            .into_iter()
            .any(refuses)
        || field(ask, "kind") == "approval"
    {
        Other::Held
    } else {
        Other::Start
    };
    let who = format!("the {}", if by.is_empty() { "human" } else { by });
    let cut = if ans.chars().count() > 160 { "..." } else { "" };
    (verdict, who, format!("{}{cut}", plain(&ans, 160)))
}

/// The answer as a detail line on its row, so the agent that takes the row acts on it and does not ask again. The row
/// may be the work of the option not picked, and the words here are cut and plain, so it sends the agent to the ask,
/// which has them whole and what the human typed beside the pick (`answer_note`).
fn noted(l: &Line, who: &str, ans: &str) -> bool {
    let line = format!(
        "answered: {who} said \"{ans}\" to ask {0}, and this row waited on another answer ({1}). First read the answer and its note whole with `agent-ask show {0}`, then do only what it says: work it turned down is dropped, work it defers is dated again, and nobody is asked again",
        l.aid, l.g
    );
    ptask(l.prof, l.p, &["edit", l.id, "--detail", &line])
}

/// start: a row whose ask the human answered with another option than the one it waited on waits on the ask alone,
/// which its answer clears, the answer on it: still committed work, so no judge reads it and puts it on a sheet. A
/// write that fails leaves the gate for the next pass, said, and asks nothing.
fn start(l: &Line, who: &str, ans: &str) {
    let (p, id, g, aid) = (l.p, l.id, l.g, l.aid);
    if noted(l, who, ans) && l.retag(&format!("ask/{aid}")) {
        sys::logline(&format!(
            "freed {p} row {id} from #{g}: {who} answered \"{ans}\" to ask {aid}"
        ));
    } else {
        say(
            TOOL,
            &format!("settle_answered_gates: could not free {p} row {id} from #{g} ({who} answered \"{ans}\")"),
        );
    }
}

/// held: a row whose ask was answered with a hold or a no stays with agents, the answer on it and its dead gate
/// swapped for `at/<today + DISPATCH_HELD_DAYS>/0900`, so it waits and asks nothing. A conf that will not read or a
/// write that fails leaves the gate for the next pass, said.
fn held(l: &Line, who: &str, ans: &str) {
    let (p, id, g) = (l.p, l.id, l.g);
    let days = match Conf::load().and_then(|c| c.whole("DISPATCH_HELD_DAYS")) {
        Ok(d) => d,
        Err(e) => {
            say(
                TOOL,
                &format!("settle_answered_gates: {p} row {id} keeps #{g}, since {e}"),
            );
            return;
        }
    };
    let gate = held_gate(clock::today_num(), days);
    let why = format!("{who} answered \"{ans}\" to ask {}", l.aid);
    if noted(l, who, ans) && l.retag(&gate) {
        sys::logline(&format!("held {p} row {id} on #{gate}: {why}"));
    } else {
        say(
            TOOL,
            &format!(
                "settle_answered_gates: could not retag {p} row {id} from #{g} to #{gate} ({why})"
            ),
        );
    }
}

/// The date gate a held row waits on: `days` after day number `today`, at 09:00.
fn held_gate(today: i64, days: i64) -> String {
    format!("at/{}/0900", clock::day_of(today + days))
}

/// The cancelled ask posted again (ask_post), its id; None when it has no question or did not post, each said.
fn post_again(l: &Line, rsn: &str, ctx: &str) -> Option<String> {
    let q = field(l.ask, "question");
    if q.is_empty() {
        say(
            TOOL,
            &format!(
                "settle_answered_gates: cancelled ask {} has no question to pose again ({} row {})",
                l.aid, l.p, l.id
            ),
        );
        return None;
    }
    let kind = match repost_kind(l, &crate::dispatch_conf::verdicts_file()) {
        Ok(k) => k,
        Err(e) => {
            say(TOOL, &format!("settle_answered_gates: cancelled ask {} waits for the next pass to be posed again for {} row {}: {e}", l.aid, l.p, l.id));
            return None;
        }
    };
    let project = match field(l.ask, "project") {
        "" | "_unscoped" => l.p,
        ap => ap,
    };
    let opts = post_options(l.ask);
    let mut context = format!(
        "{REPOSED_MARK} ask {} was cancelled ({}) before anyone answered it, and board row {} ({}) waits on this answer.",
        l.aid,
        given(rsn),
        l.id,
        l.p
    );
    if !ctx.is_empty() {
        context = format!("{context} {ctx}");
    }
    let post = Post {
        kind,
        project,
        profile: l.prof,
        options: &opts,
        recommend: field(l.ask, "recommend"),
        why: field(l.ask, "recommend_why"),
        context: &context,
        question: q,
        ..posting()
    };
    match ask_post(&post) {
        Ok(id) => Some(id),
        Err(e) => {
            say(TOOL, &format!("settle_answered_gates: could not pose cancelled ask {} again for {} row {} ({e})", l.aid, l.p, l.id));
            None
        }
    }
}

/// The kind a cancelled ask is posed again as: its own (question when unset), except a retry-or-drop approval
/// ask_failed_rows posted (a `cleared` verdict names it), which goes back as the gate it is now, so the judge answers it.
/// Err when the verdicts log at `file`, read for an approval only, does not read.
fn repost_kind<'a>(l: &Line<'a>, file: &Path) -> Result<&'a str, String> {
    Ok(match field(l.ask, "kind") {
        "" => "question",
        "approval" if cleared_ask(file, l.aid)? => "gate",
        k => k,
    })
}

/// The ask's options as post takes them, slug=meaning pipe-joined: `options:` holds the slugs and `option_notes:`
/// their meanings, pipe-aligned, and post refuses a bare slug, so a missing meaning reads as agent-ask's audit words.
fn post_options(ask: &str) -> String {
    let options = field(ask, "options");
    if options.is_empty() {
        return String::new();
    }
    let notes: Vec<&str> = field(ask, "option_notes").split('|').collect();
    let note = |i: usize| {
        notes
            .get(i)
            .filter(|n| !n.is_empty())
            .copied()
            .unwrap_or("as the asker offered it")
    };
    let opts: Vec<String> = options
        .split('|')
        .enumerate()
        .map(|(i, o)| format!("{o}={}", note(i)))
        .collect();
    opts.join("|")
}

/// Whether ask_failed_rows posted the ask: a `cleared` verdict names it. One posted before 2026-11-23 was an approval.
fn cleared_ask(file: &Path, aid: &str) -> Result<bool, String> {
    Ok(crate::dispatch_conf::verdicts_read_raw(file)?
        .lines()
        .filter_map(json::parse)
        .any(|v| v.str_at("verdict") == "cleared" && v.str_at("ask") == aid))
}

/// cancelled_by_human: the cancel gives the human's words, "human <date>: <words>" (fleet-asks, "Stuck asks"): the
/// human deciding, so neither the ask nor a sheet's rows are posed again. Posed again, it asked what they had
/// dismissed (8 of 25 re-posts by 2026-12-08).
fn cancelled_by_human(rsn: &str) -> bool {
    Ere::new("^(the )?human( [0-9]{4}-[0-9]{2}-[0-9]{2}[^:]*)?:").is_match(rsn)
}

/// cancelled_moot: the cancel says the question no longer needs an answer: agent-ask expire's "moot: ..." or an
/// agent's "premise gone". Posed again, it asked what nothing waits on (ar-10072).
fn cancelled_moot(rsn: &str) -> bool {
    Ere::new("^(moot|premise gone)([^a-z]|$)").is_match(&rsn.to_lowercase())
}

/// cancel_closes_row: the cancel is the human's dated words ("human <date>: ...") that say to close or skip the
/// work, and no other gate of the row is still pending. "releases are not human rows" says the question was wrong,
/// not that the work is.
fn cancel_closes_row(
    gate_st: &HashMap<String, String>,
    rsn: &str,
    tags: &[String],
    dead: &str,
) -> bool {
    if !Ere::new("^human [0-9]{4}-[0-9]{2}-[0-9]{2}[^:]*:").is_match(rsn) {
        return false;
    }
    let words = rsn.split_once(':').map_or("", |(_, w)| w);
    if !Ere::icase(&format!(r"{SETTLE_SKIP}|\b(close|closed)\b")).is_match(words) {
        return false;
    }
    !tags
        .iter()
        .any(|g| g != dead && gate_st.get(g).is_some_and(|s| s != "dead"))
}

/// drop_cancelled_row: the human's cancel closes the row it gated, as their skip does. The gate is written without
/// its #, which reads as a tag.
fn drop_cancelled_row(l: &Line, rsn: &str) {
    l.drop(&format!(
        "ask {} was cancelled, and its gate {} waited on it: {rsn}",
        l.aid, l.g
    ));
}

/// follow_moved_gates: each open row gated #after/<id> on a row that reads dead waits instead on the rows its work
/// went to (movedgates.rs).
pub fn follow_moved_gates(pass: &mut Pass) -> Result<i32, String> {
    load_gates(pass)?;
    if !pass.gates_failed.is_empty() {
        return Ok(0);
    }
    let dead: Vec<String> = pass
        .gate_st
        .iter()
        .filter(|(g, s)| s.as_str() == "dead" && g.len() > 6 && g.starts_with("after/"))
        .map(|(g, _)| g[6..].to_string())
        .collect();
    if !dead.is_empty() {
        movedgates::follow(&dead);
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_verdicts_log_that_does_not_read_counts_no_failures_and_poses_no_approval() {
        let d = fleet_base::test_util::Scratch::new("reconcile-fault");
        let file = d.join("verdicts.jsonl");
        let line = |ask: &'static str| Line {
            prof: "",
            p: "p",
            id: "a-1",
            g: "ask/a1",
            aid: "a1",
            ask,
            tags: &[],
        };
        let approval = line("kind: approval\n");
        assert_eq!(failures(&file, "p", "a-1"), Ok((0, false, String::new())));
        assert_eq!(repost_kind(&approval, &file), Ok("approval"));
        let row = r#""project":"p","owner":"agent","key":"a-1""#;
        let log = format!(
            "{{{row},\"verdict\":\"cleared\",\"ask\":\"a1\"}}\n{{{row},\"verdict\":\"failed\",\"reason\":\"red\"}}\n"
        );
        std::fs::write(&file, log).unwrap();
        assert_eq!(failures(&file, "p", "a-1"), Ok((1, false, "red".into())));
        assert_eq!(repost_kind(&approval, &file), Ok("gate"));
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
        assert!(failures(&file, "p", "a-1").is_err());
        assert!(repost_kind(&approval, &file).is_err());
        // NEGATIVE CONTROL: a question's kind needs no verdict
        assert_eq!(
            repost_kind(&line("kind: question\n"), &file),
            Ok("question")
        );
    }

    #[test]
    fn a_field_is_its_first_line_with_the_spaces_after_the_colon_cut() {
        let ask = "id: a1\nanswered_by: judge\nanswer:  gm-4 start\nanswer: later";
        assert_eq!(field(ask, "answer"), "gm-4 start");
        assert_eq!(field(ask, "answered_by"), "judge");
        assert_eq!(field(ask, "status"), "");
    }

    #[test]
    fn a_rows_own_word_then_the_one_bulk_option_recs_reads_the_line_two_bulk_options_decide_nothing(
    ) {
        let ctx =
            "Lines: - gm-1 (start): a - gm-2 (sheet, capability: physical): b - gm-12 (leave): c";
        for (id, ans, want) in [
            ("gm-1", "recs", "start"),
            ("gm-2", "rest recs", "sheet"),
            ("gm-1", "gm-1: sheet, rest recs", "sheet"),
            ("gm-1", "gm-1:sheet, rest start-all", "sheet"),
            ("gm-1", "gm-1 leave, rest recs", ""),
            ("gm-1", "gm-1:leave, rest start-all", ""),
            ("gm-1", "leave-all", ""),
            ("gm-12", "recs", ""),
            ("gm-1", "GM-1 drop", "drop"),
            ("gm-1", "gm-12 drop, rest start-all", "start"),
            ("gm-12", "sheet-all", "sheet"),
            ("gm-1", "recs but gm-2 sheet-all", ""),
            ("gm-1", "drop them all", ""),
            ("gm-9", "recs", ""),
        ] {
            assert_eq!(sheet_pick(id, ans, ctx), want, "{id} on {ans:?}");
        }
    }

    #[test]
    fn a_key_line_is_decided_by_its_own_word_alone() {
        let ctx = "Lines: - gm-3 (key): no key - gm-4 (start): a";
        for (id, ans, want) in [
            ("gm-3", "recs", ""),
            ("gm-3", "start-all", ""),
            ("gm-3", "sheet-all", ""),
            ("gm-3", "gm-3 start, rest recs", "start"),
            ("gm-3", "gm-3 sheet physical", "sheet"),
            ("gm-4", "rest recs", "start"),
        ] {
            assert_eq!(sheet_pick(id, ans, ctx), want, "{id} on {ans:?}");
        }
    }

    #[test]
    fn the_answers_key_is_the_word_after_that_rows_sheet() {
        for (ans, want) in [
            ("gm-3 sheet physical, rest recs", "physical"),
            ("GM-3: sheet capability: Real-Money", "real-money"),
            ("gm-3 sheet, gm-4 sheet physical", ""),
            ("gm-3 start", ""),
        ] {
            assert_eq!(answer_key("gm-3", ans), want, "{ans:?}");
        }
    }

    #[test]
    fn the_open_agent_rows_are_those_on_tasks_and_in_waiting() {
        let board = json::parse(
            r#"{"rows":[{"project":"p","owner":"agent","state":"open","id":"a-1"},{"project":"p","owner":"human","state":"open","id":"a-2"}],
            "waiting":[{"project":"p","owner":"agent","state":"open","id":"a-3"},{"project":"p","owner":"agent","state":"started","id":"a-4"}]}"#,
        )
        .unwrap();
        let ids: Vec<String> = open_agent_rows(&board).into_iter().map(|r| r.2).collect();
        assert_eq!(ids, ["a-1", "a-3"]);
        let human: Vec<String> = open_rows(&board, "human")
            .into_iter()
            .map(|r| r.2)
            .collect();
        assert_eq!(human, ["a-2"]);
    }

    #[test]
    fn a_why_says_whether_the_gate_waited_on_the_drop_or_on_another_answer() {
        let why = |g: &str, pick: &str| {
            let l = Line {
                prof: "",
                p: "p",
                id: "a-1",
                g,
                aid: "X1",
                ask: "",
                tags: &[],
                human: false,
            };
            answered_why(&l, pick, "the human", "drop")
        };
        assert_eq!(
            why("ask/X1/drop/move", "drop"),
            "the human answered \"drop\" to ask X1, which #ask/X1/drop/move waited on"
        );
        for (g, pick) in [("ask/X1/move", "drop"), ("ask/X1/drop/move", "drop\nmove")] {
            assert!(why(g, pick).ends_with("waited on another answer"), "{g}");
        }
    }

    #[test]
    fn only_the_humans_dated_words_to_close_with_no_other_gate_pending_close_the_row() {
        let st: HashMap<String, String> = [
            ("ask/a1", "dead"),
            ("after/gm-2", "pending"),
            ("after/gm-3", "clear"),
        ]
        .map(|(k, v)| (k.into(), v.into()))
        .into();
        let tags = |t: &[&str]| t.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(cancel_closes_row(
            &st,
            "human 2026-12-01: close it",
            &tags(&["ask/a1"]),
            "ask/a1"
        ));
        assert!(!cancel_closes_row(
            &st,
            "human 2026-12-01: close it",
            &tags(&["ask/a1", "after/gm-3"]),
            "ask/a1"
        ));
        assert!(!cancel_closes_row(
            &st,
            "the human: skip it",
            &tags(&["ask/a1"]),
            "ask/a1"
        ));
        assert!(!cancel_closes_row(
            &st,
            "human 2026-12-01: releases are not human rows",
            &tags(&["ask/a1"]),
            "ask/a1"
        ));
        assert!(
            cancelled_by_human("the human: skip it")
                && cancelled_by_human("human 2026-12-01 late: no")
        );
        assert!(
            cancelled_moot("Moot: the row landed")
                && cancelled_moot("premise gone")
                && !cancelled_moot("mooted")
        );
    }

    #[test]
    fn no_answer_of_the_humans_reaches_the_sheet_and_the_judges_reaches_it_unless_it_picks_a_hold()
    {
        // answered_by; answer; options; option_notes; pick; verdict; the answer as the why quotes it. The first three
        // are the 2026-12-31 answers to EcznV6, yXUaBv and 3vmb0q, each put on a new sheet before ar-13135.
        let cases = [
            "human;hold;approve|hold;merges|nothing merges;hold;Held;hold: nothing merges",
            "human;hold;go|hold|later;flip|keep it GitHub-first|park;HOLD;Held;hold: keep it GitHub-first",
            "human;later;done|later;you set it up|keep Play off;later;Held;later: keep Play off",
            "human;keep;go|keep;flip it|skip the flip;keep;Drop;keep: skip the flip",
            "judge;later;go|later;go now|wait;later;Held;later: wait",
            "judge;b;a|b;go|skip it;b;Sheet;b: skip it",
            "human;a;a|b;keep it held until I say now|go;a;Held;a: keep it held until I say now",
            "human;later;done|later;you set it up|keep Play off;;Held;later",
            "human;wait;go|wait;merge it|hold the PR open;wait;Held;wait: hold the PR open",
            "human;No, leave it;a|b;go|stop;;Held;No, leave it",
            "human;b;a|b;use the old key|mint a new key;b;Start;b: mint a new key",
            "human;b;a|b;stop|run it, no need to wait;b;Start;b: run it, no need to wait",
            "human;stop;ship|stop;ship it|do not ship;stop;Held;stop: do not ship",
            "human;b;a|b;ship it|never ship it;b;Held;b: never ship it",
            "human;Neither, billing stays;a|b;go|go on;;Held;Neither, billing stays",
            "human;b not yet, CI is full;a|b;go|go on;b;Held;b not yet, CI is full",
            "human;b: skip it for now;a|b;go|go on;b;Drop;b: skip it for now",
            "human;a for three keys. Drop the codex one;a|b;go|go on;a;Start;a for three keys. Drop the codex one",
            "human;do it later;a|b;go|go on;;Held;do it later",
            "human;hold, do not drop it;a|b;go|go on;;Held;hold, do not drop it",
            "human;b: it is pushed. Keep the switch off;a|b;go|go on;b;Start;b: it is pushed. Keep the switch off",
            "human;b, and keep the old file;a|b;go|go on;b;Start;b, and keep the old file",
            "human;b - run it now, don't wait;a|b;go|go on;b;Start;b - run it now, don't wait",
            "human;no need to wait, go with b;a|b;go|go on;b;Start;no need to wait, go with b",
            "human;keep-new-name;a|keep-new-name;go|use the new name;keep-new-name;Start;keep-new-name: use the new name",
            "human;no-wait;a|no-wait;go|run it now;no-wait;Start;no-wait: run it now",
            "judge;keep-going;a|keep-going;go|carry on;keep-going;Sheet;keep-going: carry on",
            "judge;b;a|b;use the old key|mint a new key;b;Sheet;b: mint a new key",
            "human;drop;drop|move;close it|a new board;drop;Drop;drop: close it",
            "human;drop: never worth it;drop|move;close it|a new board;drop;Drop;drop: never worth it",
            "human;yes, drop it;drop|move;close it|a new board;drop;Drop;yes, drop it",
            "human;cancel: the plan covers it;go|cancel;;cancel;Drop;cancel: the plan covers it",
            "human;don't drop it;drop|move;close it|a new board;drop;Held;don't drop it",
            "human;hold, do not drop it;drop|move;close it|a new board;drop;Held;hold, do not drop it",
            "judge;drop;drop|move;close it|a new board;drop;Sheet;drop: close it",
        ];
        for c in cases {
            let f: Vec<&str> = c.split(';').collect();
            let ask = format!(
                "status: answered\nanswered_by: {}\nanswer: {}\noptions: {}\noption_notes: {}\n",
                f[0], f[1], f[2], f[3]
            );
            let (v, who, why) = other_verdict(&ask, f[4]);
            assert_eq!(
                (format!("{v:?}"), who, why),
                (f[5].to_string(), format!("the {}", f[0]), f[6].to_string()),
                "{c}"
            );
        }
    }

    #[test]
    fn an_answer_the_why_cuts_says_so() {
        let (_, _, why) = other_verdict(&format!("answer: go {}\n", "x".repeat(200)), "");
        assert!(why.ends_with("x...") && why.len() == 163, "{why}");
    }

    #[test]
    fn any_answer_but_the_yes_holds_an_approval() {
        let ask = |kind: &str| format!("kind: {kind}\nanswer: fix the title first\n");
        assert!(matches!(other_verdict(&ask("approval"), "").0, Other::Held));
        let drop = "kind: approval\noptions: approve|drop\nanswer: drop: the plan covers it\n";
        assert!(matches!(other_verdict(drop, "drop").0, Other::Drop));
        // NEGATIVE CONTROL: the same words on a question start the row.
        assert!(matches!(
            other_verdict(&ask("question"), "").0,
            Other::Start
        ));
    }

    #[test]
    fn a_held_row_waits_on_the_day_its_days_reach_at_nine_across_a_year_end() {
        let today = clock::day_num("2026-12-31").unwrap();
        assert_eq!(held_gate(today, 7), "at/2027-01-07/0900");
        assert_eq!(held_gate(today, 0), "at/2026-12-31/0900");
    }

    #[test]
    fn a_why_is_plain_ascii_with_no_tag_or_marker_end() {
        assert_eq!(plain("a #tag <b> \u{2014}c", 160), "a tag b c");
        assert_eq!(plain("abcdef", 3), "abc");
    }

    #[test]
    fn a_shaping_item_is_cancelled_only_once_its_row_is_read_closed() {
        let pass = |code: i32, rows: &str| {
            let s = fleet_base::test_util::calls::Script::new();
            s.env(
                "AGENT_FACTORY_DIR",
                concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../../tests/fixtures/factory/factory"
                ),
            );
            s.ok(" check land", "")
                .ok(
                    "agent-queue list --json --state active",
                    r#"{"slug":"shape-split","state":"queued","tags":"shaping size/s","row":"game:gm-3"}"#,
                )
                .on(
                    "notes board --json --id gm-3",
                    code,
                    &format!(r#"{{"rows":[{rows}]}}"#),
                    "",
                )
                .ok("agent-queue drop", "")
                .ok("logger", "");
            assert_eq!(cancel_shaped_away(), 0);
            assert_eq!(s.count("notes board --json --id gm-3"), 1, "{:?}", s.log());
            s.count("agent-queue drop shape-split --as moot --why row gm-3 closed before")
        };
        let closed = r#"{"id":"gm-3","state":"done","marker":"id:gm-3 dropped: split -> gm-4"}"#;
        assert_eq!(pass(0, ""), 0, "a row the read does not return");
        assert_eq!(pass(1, closed), 0, "a read that failed");
        assert_eq!(pass(0, r#"{"id":"gm-3","state":"open"}"#), 0);
        // NEGATIVE CONTROL: the same item goes once the read says its row closed.
        assert_eq!(pass(0, closed), 1);
    }
}
