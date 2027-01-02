//! Route: a sweep's untyped lines, each filed by the one model call's answer (or a dry run's kept
//! answer, intake.rs): filed as rows, joined to an open row as a dup, left for the planner, kept
//! as an improvement or idea, asked of the human, or skipped. The checks between the model and the
//! board live here: a dup the line's own words link to, a sibling of its item, a blocker of a
//! returned row, board work called an improvement, an epic a session proposes.

use super::line::{is_proposal, is_session, or, DOOR_RC, GATE_RC};
use super::link::{epics_open, systems_line, under_epic, untagged, Epic};
use super::model::{answer_lines, answer_object, clean, jstr};
use super::rows::{parent_word, row_checked, unparented};
use super::{field, managed, run_cmd, Line, Pass};
use crate::reasons::Reason;
use fleet_base::ere::Ere;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::process::Command;

/// The longest row text route files, in characters.
const ROW_CHARS: usize = 150; // mechanism: the row title length notes doctor holds rows to

/// One model answer, its fields as the route prompt names them; control characters read as spaces.
#[derive(Default)]
struct Answer {
    n: usize,
    action: String,
    id: String,
    /// The batch line this one repeats (`line`).
    of: Option<usize>,
    dest: String,
    lane: String,
    plan: bool,
    why: String,
    epic: String,
    own: String,
    rows: Vec<String>,
    projects: Vec<String>,
    by: String,
    goal: String,
    check: String,
    class: String,
}

impl Answer {
    fn parse(line: &str) -> Option<Answer> {
        let (n, v) = answer_object(line)?;
        let s = |k: &str| {
            jstr(v.get(k))
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>()
        };
        let strs = |k: &str| -> Vec<String> {
            v[k].as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|x| x.replace(char::is_control, " "))
                .collect()
        };
        let of = v["line"]
            .as_f64()
            .map(|f| f.floor())
            .filter(|f| *f >= 1.0)
            .map(|f| f as usize);
        Some(Answer {
            n: usize::try_from(n).unwrap_or(0),
            action: s("action"),
            id: s("id"),
            of,
            dest: s("project"),
            lane: s("lane"),
            plan: v["plan"] == Value::Bool(true),
            why: s("why"),
            epic: s("epic"),
            own: s("own"),
            rows: strs("rows"),
            projects: strs("projects"),
            by: if v["by"] == "human" { "human" } else { "model" }.into(),
            goal: s("goal"),
            check: s("check"),
            class: s("class"),
        })
    }
}

/// One route's lines and what each answer did, by line number: the row a filed line wrote, the
/// project of every line filed or joined, why a line was left, and the outbox lines left (recorded
/// after the loop, with the projects their neighbours went to).
struct Route<'a> {
    lines: &'a [Line],
    board: Value,
    epics: Vec<Epic>,
    done: Vec<bool>,
    n: usize,
    line_id: HashMap<usize, String>,
    line_dest: HashMap<usize, String>,
    line_left: HashMap<usize, String>,
    left_why: BTreeMap<usize, String>,
    filed_board: Option<Value>,
}

impl Route<'_> {
    /// `lines` on `board`, none of them answered yet.
    fn new(lines: &[Line], board: Value) -> Route<'_> {
        Route {
            lines,
            epics: epics_open(&board),
            board,
            done: vec![false; lines.len()],
            n: 0,
            line_id: HashMap::new(),
            line_dest: HashMap::new(),
            line_left: HashMap::new(),
            left_why: BTreeMap::new(),
            filed_board: None,
        }
    }

    fn line(&self) -> &Line {
        &self.lines[self.n - 1]
    }

    /// The projects the nearest outbox lines filed above and below line `n` went to, `a,b`; a line
    /// asked again keeps what its first sweep named.
    fn near(&self, n: usize) -> String {
        let named = &self.lines[n - 1].near;
        if !named.is_empty() {
            return named.join(",");
        }
        let dest = |m: usize| {
            (self.lines[m - 1].from == "outbox")
                .then(|| self.line_dest.get(&m))
                .flatten()
                .filter(|d| !d.is_empty())
        };
        let up = (1..n).rev().find_map(dest);
        let down = (n + 1..=self.lines.len())
            .find_map(dest)
            .filter(|d| Some(*d) != up);
        let both: Vec<&str> = [up, down]
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        both.join(",")
    }
}

/// The words hold `w`, matched whole and case-blind.
pub(super) fn has_word(text: &str, w: &str) -> bool {
    text.split_whitespace().any(|t| t.eq_ignore_ascii_case(w))
}

/// `text` as a row led by its words, when one of `types` (space-separated) leads those and the row
/// loses nothing to the length cut; a `#size/xl` line is the planner's to split. Its leading tags move to the end, less the `#agent`, `#p:` and
/// `#from/` the filing reads off the line, and any the board refuses there (`#medium`, a second priority).
fn typed_row(text: &str, types: &str) -> Option<String> {
    let words = Ere::new("^(#[^[:space:]]+[[:space:]]+)+").replace(text, "", false);
    let off_line =
        |t: &str| t == "#agent" || ["#p:", "#from/", "#want/"].iter().any(|p| t.starts_with(p));
    let refused =
        |row: &str| !crate::projects::row_findings(&format!("- [ ] {row}"), false).is_empty();
    let row = text[..text.len() - words.len()]
        .split_whitespace()
        .filter(|t| !off_line(t))
        .fold(words, |row, tag| {
            let tagged = crate::md::add_tag(&row, tag);
            if refused(&tagged) {
                row
            } else {
                tagged
            }
        });
    let alt = types.split_whitespace().collect::<Vec<_>>().join("|");
    let typed = Ere::new(&format!("^({alt})(\\([^()]*\\))?!?:[[:space:]]")).is_match(&row);
    (typed && !has_word(text, "#size/xl") && clean(&row, ROW_CHARS) == clean(&row, usize::MAX))
        .then_some(row)
}

/// The item a session's line came from (its ` #from/<item>`), lower-cased, or empty. A systemd unit
/// (`agent-ask-deliver.service`) is no item, as notes-cli `origin_item` reads it.
pub(super) fn from_item(text: &str) -> String {
    let word = Ere::new(" #from/([^[:space:]]+)")
        .group(&format!(" {text}"), 1)
        .to_lowercase();
    if word.ends_with(".service") {
        return String::new();
    }
    word.chars()
        .take_while(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(*c))
        .collect()
}

/// from_item, or empty when the line also waits on that item (`#outbox/<item>`): a plan phase a
/// session added `--after outbox/<its own item>` is the row waiting on the follow-up.
pub(super) fn follow_up_of(text: &str) -> String {
    let slug = from_item(text);
    if slug.is_empty() || has_word(text, &format!("#outbox/{slug}")) {
        String::new()
    } else {
        slug
    }
}

/// The line marks itself the blocker of the row its item was returned on (`#why/blocks-work`).
pub(super) fn blocker_line(text: &str) -> bool {
    has_word(text, "#why/blocks-work")
}

/// The words carry the word `#plan` (never a `#plan/<slug>` tag).
fn has_plan_word(w: &str) -> bool {
    has_word(w, "#plan")
}

/// A shaping session takes the line (board-keys.sh `shaped`): `#size/l`, `#size/xl` or `#plan`.
pub(super) fn shaped(text: &str) -> bool {
    Ere::icase(fleet::board_keys::SHAPE_TAG_ERE).is_match(text)
}

pub(super) fn want_channel(from: &str) -> &'static str {
    if from == "outbox" {
        "outbox"
    } else {
        "human"
    }
}

/// (project, id) of the open row a session returned gated on the line's item (`agent-queue return
/// <item> --gate outbox/<item>`). An unmarked line is its blocker only while no line of the item
/// marked `#why/blocks-work` waits in the board's inbox: a nice-to-have is never filed as it.
pub(super) fn blocker_of(text: &str, board: &Value) -> Option<(String, String)> {
    let slug = follow_up_of(text);
    if slug.is_empty() {
        return None;
    }
    let gate = format!("outbox/{slug}");
    let tags = |r: &Value| {
        r.get("tags_cased")
            .filter(|t| !t.is_null())
            .or(r.get("tags"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let gated = |r: &&Value| {
        !field(r, "id").is_empty()
            && !field(r, "project").is_empty()
            && field(r, "state") != "done"
            && tags(r)
                .iter()
                .filter_map(Value::as_str)
                .any(|t| t.to_lowercase() == gate)
    };
    let row = board["rows"].as_array().into_iter().flatten().find(gated)?;
    if !blocker_line(text) {
        let from = format!("#from/{slug}");
        let lines = board["inbox"]["lines"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|l| field(l, "raw"));
        if lines
            .filter(|l| l.to_lowercase().contains(&from))
            .any(|l| blocker_line(l) && follow_up_of(l) == slug)
        {
            return None;
        }
    }
    Some((field(row, "project").into(), field(row, "id").into()))
}

/// `row` as it files when the line is a blocker (blocker_of), past the intake gate: its own urgent
/// or high reason stands, any other gives way to `#why/blocks-work` at `#high` (`#urgent` when the
/// row said so). Any other row as it is.
fn blocker_row(r: &str, text: &str, board: &Value, list: Option<&[Reason]>) -> String {
    if r.is_empty() || blocker_of(text, board).is_none() {
        return r.into();
    }
    let slug = Ere::new("[[:space:]]#why/([a-z0-9-]+)").group(&format!(" {r} "), 1);
    let lvl = list
        .into_iter()
        .flatten()
        .find(|x| x.slug == slug)
        .map_or("", |x| x.priority.as_str());
    if !matches!(slug.as_str(), "requested" | "quick-fault" | "")
        && matches!(lvl, "urgent" | "high")
    {
        return r.into();
    }
    let mut pri = "#high";
    let mut out = Vec::new();
    for t in r.split_whitespace() {
        match t.to_lowercase().as_str() {
            "#urgent" => pri = "#urgent",
            w if w.starts_with("#why/") || matches!(w, "#high" | "#normal" | "#low") => {}
            _ => out.push(t),
        }
    }
    format!("{} {pri} #why/blocks-work", out.join(" "))
}

/// Field `k` of open row `id` on the board, None when it has no such row or the field is empty.
fn row_field(b: &Value, id: &str, k: &str) -> Option<String> {
    let rows = b["rows"].as_array().into_iter().flatten();
    let row = rows.into_iter().find(|x| field(x, "id") == id);
    row.map(|x| field(x, k).to_string())
        .filter(|v| !v.is_empty())
}

/// The lane and the model's brief (goal and check) as detail lines, which the agent board's door asks for.
fn routed_args(lane: &str, goal: &str, check: &str) -> Vec<String> {
    let mut a = Vec::new();
    if lane == "agent" {
        a.extend(["--owner".into(), "agent".into()]);
    }
    if !goal.is_empty() && !check.is_empty() {
        a.extend([
            "--detail".into(),
            format!("goal: {}", clean(goal, 200)),
            "--detail".into(),
            format!("check: {}", clean(check, 200)),
        ]);
    }
    a
}

impl Pass {
    /// A sweep's untyped lines filed by the one model call's answers, or by `given` (a dry run's
    /// kept ones, intake.rs), on the board the pass read. The call's exit, else 0.
    pub(super) fn route(&mut self, lines: &[Line], given: Option<Vec<String>>) -> i32 {
        let out = match given {
            Some(a) => a,
            None => match self.route_ask(lines) {
                Ok(a) => a,
                Err(rc) => return rc,
            },
        };
        let mut r = Route::new(lines, self.board_v.clone());
        let mut answers: Vec<Answer> = out.iter().filter_map(|l| Answer::parse(l)).collect();
        // A repeat of a line above sorts after every other answer, so the row it joins is filed first.
        answers.sort_by_key(|a| a.of.unwrap_or(0));
        for a in answers {
            if (1..=lines.len()).contains(&a.n)
                && !r.done[a.n - 1]
                && !lines[a.n - 1].raw.is_empty()
            {
                r.done[a.n - 1] = true;
                r.n = a.n;
                self.route_one(&mut r, a);
            }
        }
        for (&n, why) in &r.left_why {
            self.left_near("outbox", &lines[n - 1].text, why, &r.near(n));
        }
        // A line with no answer is not recorded: the next sweep asks again.
        self.kept += r.done.iter().filter(|d| !**d).count() as u32;
        0
    }

    /// A line passed over. An outbox one is recorded after the loop, beside its neighbours' projects.
    fn leave(&mut self, r: &mut Route, why: &str) {
        let l = r.line().clone();
        if l.from == "outbox" {
            r.left_why.insert(r.n, why.into());
        } else {
            self.left(&l.from, &l.text, why);
        }
    }

    fn route_one(&mut self, r: &mut Route, mut a: Answer) {
        let line = r.line().clone();
        let (from, text, n) = (line.from.as_str(), line.text.as_str(), r.n);
        let why = clean(&a.why, 100);
        let (mut dest, mut how) = self.verdict_dest(from, n, &a, &why);
        if is_proposal(text) {
            if let Some(d) = self.apply_proposal(r, &a, &dest, &why, &how) {
                r.line_dest.insert(n, d);
            }
            return;
        }
        if let Some((d, lane, rows, h)) = self.file_instead(r, &a, &dest, &how) {
            (dest, how) = (d, h);
            (a.action, a.lane, a.rows) = ("file".into(), lane, rows);
        }
        match a.action.as_str() {
            "file" | "dup" => {
                a.dest = dest;
                self.file_or_dup(r, a, &how);
            }
            "improvement" | "idea" => {
                let kept = if a.action == "idea" {
                    self.keep_idea(from, &line.raw, text, &dest)
                } else {
                    self.improvement_dest(from, text, &dest)
                        .is_some_and(|d| self.improve_line(from, &line.raw, text, &d, &how))
                };
                if kept {
                    r.line_dest.insert(n, or(&dest, from).into());
                }
            }
            "ask" => self.ask_verdict(r, &a, &why),
            "skip" => self.skip_verdict(r, &a, &how, or(&why, "skipped")),
            _ => self.leave(r, or(&why, "skipped")),
        }
    }

    /// Where a verdict files, and the how it is recorded with: an outbox line's own words win
    /// over its neighbours' project when they name one on the board.
    fn verdict_dest(&mut self, from: &str, n: usize, a: &Answer, why: &str) -> (String, String) {
        let dest = clean(&a.dest, 60);
        let own = clean(&a.own, 60);
        let mine = from == "outbox" && a.action == "file" && !own.is_empty() && own != dest;
        if !mine || !self.on_board(&own) {
            return (dest, format!("{}: {}", a.by, or(why, "no why")));
        }
        self.say(&format!(
            "outbox: line {n}'s own words point to {own}, its neighbours to {}: filed on {own}",
            or(&dest, "none")
        ));
        let how = format!("own words: {own}; model: {}", or(why, "no why"));
        (own, how)
    }

    /// The projects an ask offers: at most three on the board, in the model's order.
    fn ask_projects(&self, a: &Answer) -> Vec<String> {
        let mut cv: Vec<String> = Vec::new();
        let named = a.projects.iter().flat_map(|p| p.split(','));
        for p in named.map(|p| clean(p, 60)) {
            if cv.len() < 3 && !p.is_empty() && !cv.contains(&p) && self.on_board(&p) {
                cv.push(p);
            }
        }
        cv
    }

    /// An ask verdict: an outbox line of no session asks the human which project it is for.
    fn ask_verdict(&mut self, r: &Route, a: &Answer, why: &str) {
        let (from, text) = (r.line().from.clone(), r.line().text.clone());
        if from != "outbox" || is_session(&text) {
            self.left(&from, &text, or(why, "skipped"));
            return;
        }
        let cv = self.ask_projects(a);
        let ctx = clean(&ask_context(r.lines, r.n, &text), 600);
        self.ask_project(&text, why, &ctx, &cv);
    }

    /// A skip verdict: an outbox line's why is held for the line's record, another is left.
    fn skip_verdict(&mut self, r: &mut Route, a: &Answer, how: &str, why: &str) {
        let line = r.line().clone();
        let (from, text, n) = (line.from.as_str(), line.text.as_str(), r.n);
        let lw = &mut r.left_why;
        let mut leave = |p: &mut Pass, w: &str| {
            if from == "outbox" {
                lw.insert(n, w.into());
            } else {
                p.left(from, text, w);
            }
        };
        self.route_skip(&line, how, &a.class, why, &mut leave);
    }

    /// A file or dup verdict: the rows checked and filed (on the line's project, or the outbox
    /// line moved to its project first), or the line joined to the open row it repeats. `a` is the
    /// answer as the checks left it, its `dest` where it files.
    fn file_or_dup(&mut self, r: &mut Route, mut a: Answer, how: &str) {
        let (args, asv) = if a.action == "dup" {
            let Some(args) = self.dup_args(r, &mut a) else {
                return;
            };
            (args, Vec::new())
        } else {
            let Some(got) = self.file_args(r, &a, how) else {
                return;
            };
            got
        };
        self.land_verdict(r, &a, args, asv, how);
    }

    /// A dup verdict's `file_line` args, `a.dest` set to the open row's project; None when the
    /// line was left. A repeat of a line above (`of`) joins the row that line filed; every filing is done
    /// by now, so one board read after them holds the row, its project and lane.
    fn dup_args(&mut self, r: &mut Route, a: &mut Answer) -> Option<Vec<String>> {
        let Some(of) = a.of else {
            let id = clean(&a.id, 40);
            if id.is_empty() {
                self.leave(r, "dup of no row");
                return None;
            }
            // A dup's project and lane are the open row's, never the model's word for them.
            a.dest = row_field(&r.board, &id, "project").unwrap_or_default();
            let owner = row_field(&r.board, &id, "owner").unwrap_or_else(|| "human".into());
            return Some(vec!["--dup".into(), id, "--owner".into(), owner]);
        };
        let Some(id) = r.line_id.get(&of).filter(|i| !i.is_empty()).cloned() else {
            let why = r
                .line_left
                .get(&of)
                .cloned()
                .unwrap_or_else(|| format!("dup of line {of}, which filed no row"));
            self.leave(r, &why);
            return None;
        };
        if self.dry {
            a.dest = r.line_dest.get(&of).cloned().unwrap_or_default();
            return Some(vec!["--dup".into(), id]);
        }
        if r.filed_board.is_none() {
            let b = self.notes_json::<Value>(&["board", "--json"]).map(managed);
            r.filed_board = Some(b.unwrap_or_else(|_| json!({"rows": []})));
        }
        let b = r.filed_board.as_ref().expect("read above");
        a.dest = row_field(b, &id, "project").unwrap_or_default();
        let owner = row_field(b, &id, "owner").unwrap_or_else(|| "human".into());
        Some(vec!["--dup".into(), id, "--owner".into(), owner])
    }

    /// A file verdict's `file_line` args and its checked rows; None when the line was left, or
    /// left for a plan: work that needs one is planned before it reaches a board (QUEUE.md "Board
    /// contract"), so the line stays in its project's Inbox for the planner.
    fn file_args(
        &mut self,
        r: &mut Route,
        a: &Answer,
        how: &str,
    ) -> Option<(Vec<String>, Vec<String>)> {
        let (dest, lane, rows) = (a.dest.as_str(), a.lane.as_str(), &a.rows);
        let line = r.line().clone();
        let (from, text, n) = (line.from.as_str(), line.text.as_str(), r.n);
        if a.plan || has_plan_word(text) || has_plan_word(&rows.join(" ")) {
            if from == "outbox" && dest.is_empty() {
                self.leave(r, "no project");
            } else if self.leave_for_plan(&line, dest, lane, how, false) {
                r.line_dest.insert(n, or(dest, from).into());
            }
            return None;
        }
        let p = or(dest, from).to_string();
        let reasons = self.reason_list.as_deref();
        let asv: Vec<String> = rows
            .iter()
            .map(|row| {
                let c = row_checked(
                    &clean(row, ROW_CHARS),
                    &p,
                    &r.epics,
                    text,
                    &r.board,
                    reasons,
                );
                blocker_row(&c, text, &r.board, reasons)
            })
            .filter(|c| !c.is_empty())
            .collect();
        if asv.is_empty() {
            self.leave(r, "no row");
            return None;
        }
        let mut args = routed_args(lane, &a.goal, &a.check);
        // A routed line is a want, which the writer stamps; a session's follow-up is no one's.
        if !is_session(text) {
            args.extend(["--want".into(), want_channel(from).into()]);
        }
        Some((args, asv))
    }

    /// Files a file or dup verdict's line by its args (an outbox line moved to `a.dest` first)
    /// and records the row it wrote and the project it went to.
    fn land_verdict(
        &mut self,
        r: &mut Route,
        a: &Answer,
        mut args: Vec<String>,
        asv: Vec<String>,
        how: &str,
    ) {
        let line = r.line().clone();
        let (from, dest, n) = (line.from.as_str(), a.dest.as_str(), r.n);
        // The line as it waits now: a move out of the outbox changes its sheet and its raw words.
        let mut at = line.clone();
        if from == "outbox" {
            if dest.is_empty() {
                return self.leave(r, "no project");
            }
            if self
                .move_out(dest, &line.raw, &line.text, how, false)
                .is_err()
            {
                return;
            }
            (at.raw, at.from) = (self.moved_raw.clone(), dest.to_string());
        } else if !dest.is_empty() && dest != from {
            args.extend(["--project".into(), dest.to_string()]);
        }
        let epic = if a.action == "file" {
            a.epic.as_str()
        } else {
            ""
        };
        args.extend(["--why".into(), how.into()]);
        let p = or(dest, from).to_string();
        match self.file_routed(&at, &p, epic, asv, args) {
            0 => {}
            2 => {
                r.line_dest.insert(n, p);
                r.line_left.insert(n, self.left_why.clone());
                return;
            }
            3 => {
                let why = format!("the door: {}; {how}", self.door_why);
                if self.leave_for_plan(&line, dest, "agent", &why, true) {
                    r.line_dest.insert(n, p);
                }
                return;
            }
            _ => return,
        }
        if a.action == "file" {
            let id = if self.dry {
                format!("<the row of line {n}>")
            } else {
                self.filed_id.clone()
            };
            r.line_id.insert(n, id);
        }
        r.line_dest.insert(n, p);
    }

    /// file_line for one routed line, as it waits now, its rows (`--as`) under `epic` when it
    /// names one. A new epic goes on its sheet before its rows and is dropped again when the board refuses them. Exit 6 is
    /// the evidence gate or the board's own refusal (a pause), told apart by notes' words: a line the
    /// gate refuses is kept as an improvement, and one the board refuses waits in its inbox,
    /// `left_why` set (`paused: <board>:`, asked again once it reopens; `the board refused it:`).
    /// 0 filed; 2 left or kept as an improvement; 3 left in the Inbox by the door; 1 not filed.
    fn file_routed(
        &mut self,
        line: &Line,
        p: &str,
        epic: &str,
        rows: Vec<String>,
        mut args: Vec<String>,
    ) -> i32 {
        self.left_why.clear();
        let (eid, made) = self.routed_epic(p, epic, &rows);
        for r in rows {
            let r = if eid.is_empty() {
                r
            } else {
                under_epic(&r, &eid)
            };
            args.extend(["--as".into(), r]);
        }
        let rc = self.file_line(&line.from, &line.raw, &line.text, &args);
        if rc != GATE_RC && rc != DOOR_RC {
            return i32::from(rc != 0);
        }
        if !made.is_empty() {
            self.drop_refused_epic(p, &made);
        }
        if rc != GATE_RC {
            return 3;
        }
        self.gate_refused(&line.from, &line.raw, &line.text, p)
    }

    /// The epic a routed line's rows go under, `(id, made)`: made is the id when this filed it new.
    /// Only when a row would go under it (a split's rows all carry their own parent).
    fn routed_epic(&mut self, p: &str, epic: &str, rows: &[String]) -> (String, String) {
        if epic.is_empty() || !unparented(rows) {
            return Default::default();
        }
        match self.epic_add(p, &clean(epic, 150)) {
            Ok(Some((id, twin))) => {
                let made = if twin { String::new() } else { id.clone() };
                (id, made)
            }
            Ok(None) => Default::default(),
            Err(w) => {
                self.say(&format!(
                    "{p}: epic not filed ({w}); its rows go under their standing epics"
                ));
                Default::default()
            }
        }
    }

    /// The epic filed for rows the board then refused goes again.
    fn drop_refused_epic(&mut self, p: &str, made: &str) {
        let who = if self.door_why.is_empty() {
            "the board's intake"
        } else {
            "the board door"
        };
        let why = format!("{who}: its rows were not filed");
        if !self
            .notes(&["ptask", p, "drop", "--why", &why, "--", made])
            .ok()
        {
            self.say(&format!(
                "{p}: epic {made} has no rows, the board refused them"
            ));
        }
    }

    /// Whether the last exit 6 was the evidence gate's, by its words ([`crate::gate::GATE_MARK`]).
    pub(super) fn no_evidence(&self) -> bool {
        self.gate_why.contains(crate::gate::GATE_MARK)
    }

    /// Exit 6 from file_line: the evidence gate's refusal keeps the line as an improvement (2),
    /// drops a session's line no one will ask about again (1), or fails (1); the board's own
    /// refusal (a pause) leaves it in its inbox (2).
    pub(super) fn gate_refused(&mut self, src: &str, raw: &str, text: &str, p: &str) -> i32 {
        // Any other exit 6 is the board's own (a pause) and holds an admitted line in its inbox.
        if !self.no_evidence() {
            let last = or(&self.gate_why, "exit 6").lines().last().unwrap_or("");
            let words = clean(last, 160);
            self.left_why = if self.gate_why.contains("is paused for intake") {
                format!("paused: {p}: {words}")
            } else {
                format!("the board refused it: {words}")
            };
            self.say(&format!("{p}: left in its inbox, {}: {raw}", self.left_why));
            let lw = self.left_why.clone();
            self.left(src, text, &lw);
            return 2;
        }
        // A line both the gate and `notes improve` refuse has no home: a session's is dropped,
        // since no later sweep asks about it again, unless a shaping session takes it.
        if is_session(text) && !shaped(text) && self.board_work_line(p, text) {
            let why =
                "refused: the intake gate takes no row for it, and notes improve refuses it too";
            self.drop_session(src, raw, text, why);
            return 1;
        }
        let why = "intake gate: no evidenced fault, plan phase or ask";
        if self.improve_line(src, raw, text, p, why) {
            2
        } else {
            1
        }
    }

    /// `notes improve` refuses the words as board work (exit 3: what the gate admits), so an
    /// improvement verdict on them files them instead.
    fn board_work_line(&self, p: &str, text: &str) -> bool {
        p != "outbox" && self.notes(&["improve", p, "--check", "--", text]).code == 3
    }

    /// A line that needs a plan stays in a project's `## Inbox` (an outbox line moved to `p`
    /// first, unless `moved`), recorded `left` with the why `plan: lane <lane>[; project <p>]; <how>`,
    /// which `notes inbox-plan` reads. False when it was not left.
    pub(super) fn leave_for_plan(
        &mut self,
        line: &Line,
        p: &str,
        lane: &str,
        how: &str,
        moved: bool,
    ) -> bool {
        let (from, p) = (line.from.as_str(), or(p, &line.from).to_string());
        let lane = if lane == "agent" { "agent" } else { "human" };
        let (mut at, mut t, mut on) = (from.to_string(), line.text.clone(), String::new());
        if from == "outbox" {
            if !moved
                && self
                    .move_out(&p, &line.raw, &line.text, how, false)
                    .is_err()
            {
                return false;
            }
            at.clone_from(&p);
            if !self.dry {
                // The words the project's Inbox holds now (the move takes its `#p:` word off).
                let inbox: Vec<Value> = self
                    .notes_json(&["ptask", &p, "inbox", "--json"])
                    .unwrap_or_default();
                let found = inbox
                    .iter()
                    .find(|l| field(l, "raw") == self.moved_raw)
                    .map(|l| field(l, "text").to_string());
                let Some(found) = found.filter(|f| !f.is_empty()) else {
                    self.say(&format!(
                        "{p}: moved, but not found in its inbox to leave for the planner: {}",
                        self.moved_raw
                    ));
                    self.failed += 1;
                    return false;
                };
                t = found;
            }
        } else if p != from {
            on = format!("; project {p}");
        }
        self.say(&format!("{at}: left in the inbox for the planner: {t}"));
        self.left(&at, &t, &format!("plan: lane {lane}{on}; {how}"));
        true
    }

    /// A line's own words as its row ([`typed_row`]). Any other line gets a `#plan` ahead, so route
    /// leaves it for the planner.
    fn own_row(&mut self, text: &str) -> String {
        let types = self.row_types().unwrap_or_else(|| "none".into());
        typed_row(text, &types).unwrap_or_else(|| format!("#plan {text}"))
    }

    /// Whether session item `from` works row `id`: by its own name, or by the record ([`crate::gate::rows_of`])
    /// (a plan phase's item is `<plan>-p<N>`, never its row's id).
    fn worked_by(&self, from: &str, id: &str) -> bool {
        !from.is_empty()
            && crate::gate::rows_of(&self.events(), from)
                .iter()
                .any(|r| r.eq_ignore_ascii_case(id))
    }

    /// (dest, lane, rows) when the model called the line a dup of an open row its own words link
    /// to: its `#of/` parent, filed under it; a row its `#after/` waits on, or
    /// the row its `#from/` session works, which would close with the follow-up inside, filed as
    /// its own row. A child takes its parent's lane, and so does a session's line; a person's
    /// line that waits on a row is theirs unless it says `#agent`.
    fn own_link_dup(
        &mut self,
        n: usize,
        a: &Answer,
        text: &str,
        board: &Value,
        dest: &str,
    ) -> Option<(String, String, Vec<String>)> {
        let id = clean(&a.id, 40);
        if a.action != "dup" || a.of.is_some() || id.is_empty() {
            return None;
        }
        let (link, human) = if id == parent_word(text) {
            (
                format!("names {id} as its own parent: filed under it"),
                false,
            )
        } else if has_word(text, &format!("#after/{id}")) {
            (
                format!("waits on {id}: filed as its own row"),
                !is_session(text),
            )
        } else if self.worked_by(&from_item(text), &id) {
            (
                format!("was split off {id} by its own session: filed as its own row"),
                false,
            )
        } else {
            return None;
        };
        let rows = board["rows"].as_array().into_iter().flatten();
        let parent = rows
            .into_iter()
            .find(|r| field(r, "id") == id && field(r, "state") != "done")?
            .clone();
        self.say(&format!("line {n} {link}, not as its dup"));
        let dest = if dest.is_empty() {
            field(&parent, "project").to_string()
        } else {
            dest.into()
        };
        let lane = match (a.lane.as_str(), has_word(text, "#agent"), human) {
            ("", true, _) => "agent".into(),
            ("", false, true) => "human".into(),
            ("", false, false) => field(&parent, "owner").to_string(),
            (l, _, _) => l.into(),
        };
        let rows = if a.rows.iter().all(String::is_empty) {
            vec![self.own_row(text)]
        } else {
            a.rows.clone()
        };
        Some((dest, lane, rows))
    }

    /// The project to file on (may be empty) when the model called the line a dup of a sibling:
    /// the batch line `of`, or the open row whose `was:` lines came from the same `#from/` item in
    /// other words. One session wrote both as separate lines, so the line files as its own row;
    /// a `was:` in the same words is the line sent again, and the dup stands.
    fn sibling_dup(&self, r: &Route, a: &Answer, text: &str) -> Option<String> {
        let item = from_item(text);
        if a.action != "dup" || item.is_empty() {
            return None;
        }
        let said = untagged(&text.to_lowercase());
        let dest = if let Some(of) = a.of {
            let other = &r.lines.get(of.checked_sub(1)?)?.text;
            (from_item(other) == item && untagged(&other.to_lowercase()) != said).then_some(())?;
            r.line_dest.get(&of).cloned().unwrap_or_default()
        } else {
            let id = clean(&a.id, 40);
            let row = r.board["rows"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|x| field(x, "id") == id && field(x, "state") != "done")?;
            let tag = format!("#from/{item}");
            let was: Vec<Vec<String>> = row["details"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|d| d.strip_prefix("was: "))
                .map(|d| {
                    d.to_lowercase()
                        .split(' ')
                        .map(String::from)
                        .collect::<Vec<_>>()
                })
                .filter(|w| w.contains(&tag))
                .collect();
            let plain = |w: &Vec<String>| {
                w.iter()
                    .filter(|x| !Ere::new("^#[a-z]").is_match(x))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            (!was.is_empty() && was.iter().all(|w| plain(w) != said)).then_some(())?;
            field(row, "project").to_string()
        };
        let other =
            a.of.map_or_else(|| clean(&a.id, 40), |of| format!("line {of}"));
        self.say(&format!(
            "line {} and {other} are two lines of {item}: filed as its own row, not as a dup",
            r.n
        ));
        Some(dest)
    }

    /// The dest, lane, rows and how of a verdict filed as written instead: a dup of the line's own
    /// parent, gate or origin row, or of a sibling of its item; an improvement or skip of a blocker (blocker_of),
    /// whose gated row would otherwise re-dispatch with the blocker unowned; an
    /// improvement verdict on board work, which `notes improve` refuses and every later sweep skips.
    fn file_instead(
        &mut self,
        r: &Route,
        a: &Answer,
        dest: &str,
        how: &str,
    ) -> Option<(String, String, Vec<String>, String)> {
        let l = r.line().clone();
        if let Some((d, ln, rows)) = self.own_link_dup(r.n, a, &l.text, &r.board, dest) {
            return Some((d, ln, rows, how.into()));
        }
        if let Some(d) = self.sibling_dup(r, a, &l.text) {
            let rows = if a.rows.iter().all(String::is_empty) {
                vec![self.own_row(&l.text)]
            } else {
                a.rows.clone()
            };
            return Some((or(dest, &d).into(), a.lane.clone(), rows, how.into()));
        }
        if matches!(a.action.as_str(), "improvement" | "skip") {
            if let Some((bp, bid)) = blocker_of(&l.text, &r.board) {
                return Some((
                    or(dest, &bp).into(),
                    "agent".into(),
                    vec![l.text.clone()],
                    format!("blocks row {bid}, filed as its #after gate; {how}"),
                ));
            }
        }
        if a.action != "improvement"
            || !is_session(&l.text)
            || !self.board_work_line(or(dest, &l.from), &l.text)
        {
            return None;
        }
        Some((
            dest.into(),
            "agent".into(),
            vec![self.own_row(&l.text)],
            format!("board work, not an improvement; {how}"),
        ))
    }

    /// The model's verdict on an epic a session proposes. file: the epic goes through epic_add, so
    /// `notes ptask add` checks it as triage's, and the line joins it as its `was:` words; dup: the
    /// line joins the open epic the model names; skip and improvement say why. The epic's project
    /// once the line has left, else None.
    fn apply_proposal(
        &mut self,
        r: &mut Route,
        a: &Answer,
        dest: &str,
        why: &str,
        how: &str,
    ) -> Option<String> {
        let line = r.line().clone();
        let (from, text) = (line.from.as_str(), line.text.as_str());
        let mut how = how.to_string();
        match a.action.as_str() {
            "file" | "dup" => {}
            act @ ("skip" | "improvement") => {
                if why.is_empty() {
                    self.leave(r, &format!("{act} of an epic proposal with no why"));
                    return None;
                }
                // An improvement `notes improve` refuses as board work is filed as the epic, as
                // file_instead does for a row.
                if act == "improvement" && self.board_work_line(or(dest, from), text) {
                    how = format!("board work, not an improvement; {how}");
                } else {
                    let ok = if act == "skip" {
                        self.drop_session(from, &line.raw, text, &how)
                    } else {
                        self.improvement_dest(from, text, dest)
                            .is_some_and(|d| self.improve_line(from, &line.raw, text, &d, &how))
                    };
                    return ok.then(|| or(dest, from).into());
                }
            }
            _ => {
                self.leave(r, or(why, "skipped"));
                return None;
            }
        }
        let (p, eid, how) = if a.action == "dup" {
            self.joined_epic(r, a, &how)?
        } else {
            self.filed_epic(r, a, dest, &how)?
        };
        let (mut src, mut raw) = (from.to_string(), line.raw.clone());
        let mut args: Vec<String> = ["--dup", &eid, "--owner", "human"]
            .map(String::from)
            .to_vec();
        if from == "outbox" {
            self.move_out(&p, &raw, text, &how, false).ok()?;
            (raw, src) = (self.moved_raw.clone(), p.clone());
        } else if p != from {
            args.extend(["--project".into(), p.clone()]);
        }
        args.extend(["--why".into(), how]);
        (self.file_line(&src, &raw, text, &args) == 0).then_some(p)
    }

    /// An epic proposal's dup verdict: the open epic it joins, `(project, id, how)`; None when
    /// the id names no open epic (left).
    fn joined_epic(
        &mut self,
        r: &mut Route,
        a: &Answer,
        how: &str,
    ) -> Option<(String, String, String)> {
        let eid = clean(&a.id, 40);
        let found = r.epics.iter().find(|e| !eid.is_empty() && e.id == eid);
        let Some(p) = found.map(|e| e.project.clone()) else {
            let why = format!("dup of {}, which is no open epic", or(&eid, "no row"));
            self.leave(r, &why);
            return None;
        };
        let how = format!("epic proposal: joins open epic {eid}; {how}");
        Some((p, eid, how))
    }

    /// An epic proposal's file verdict: the epic filed (or its open twin) on `dest`, else the
    /// line's own project, `(project, id, how)`; None when it has no project (left) or the epic
    /// was not filed (refused).
    fn filed_epic(
        &mut self,
        r: &mut Route,
        a: &Answer,
        dest: &str,
        how: &str,
    ) -> Option<(String, String, String)> {
        let line = r.line().clone();
        let (from, text) = (line.from.as_str(), line.text.as_str());
        let p = if !dest.is_empty() || from == "outbox" {
            dest
        } else {
            from
        }
        .to_string();
        if p.is_empty() {
            self.leave(r, "no project");
            return None;
        }
        // The epic the model wrote, else the line's own words.
        let epic = a
            .rows
            .iter()
            .find(|x| untagged(x).starts_with("epic("))
            .map_or(text, String::as_str);
        match self.epic_add(&p, &clean(epic, 150)) {
            Ok(Some((id, twin))) => {
                let what = if twin {
                    "twin of open epic"
                } else {
                    "filed as new epic"
                };
                let how = format!("epic proposal: {what} {id}; {how}");
                Some((p, id, how))
            }
            Ok(None) => {
                let how = format!("epic proposal: filed as a new epic; {how}");
                Some((p, "<the new epic>".into(), how))
            }
            Err(w) => {
                self.say(&format!(
                    "{from}: epic proposal not filed, left: {} ({w})",
                    line.raw
                ));
                let why = format!("epic proposal not filed: {w}");
                self.note("refused", from, &why, text, "");
                self.failed += 1;
                None
            }
        }
    }

    /// The one model call for route's lines, its answer lines (the block, no markers); a dry run
    /// keeps them (intake.rs), so the apply writes what it printed.
    fn route_ask(&mut self, lines: &[Line]) -> Result<Vec<String>, i32> {
        let types = self.row_types().ok_or(1)?;
        let board = self.board_v.clone();
        let wide = lines.iter().any(|l| l.from == "outbox");
        let closest = self.closest_rows(lines)?;
        let open = if wide {
            newest_rows(&board)
        } else {
            String::new()
        };
        let epics: Vec<String> = epics_open(&board).into_iter().map(|e| e.line).collect();
        let covered = run_cmd(Command::new("fleet-dispatch").arg("covered"), None);
        let unattended = covered
            .out
            .lines()
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let flag = |b: bool| if b { "1" } else { "" };
        let session = lines.iter().any(|l| is_session(&l.text));
        let proposal = lines.iter().any(|l| is_proposal(&l.text));
        let (names, batch, systems, epics, shared) = (
            project_names(&board),
            route_batch(lines),
            systems_of(&board, lines, wide),
            epics.join("\n"),
            super::line::shared_repos(),
        );
        let vars: [(&str, &str); 11] = [
            ("types", &types),
            ("names", &names),
            ("batch", batch.trim_end()),
            ("open", &open),
            ("closest", &closest),
            ("epics", &epics),
            ("systems", &systems),
            ("unattended", &unattended),
            ("shared_repos", &shared),
            ("session_line", flag(session)),
            ("proposal_line", flag(proposal)),
        ];
        let out = self.call_model("route.md", &vars, lines.len(), "route", None)?;
        let Some(block) = answer_lines(&out) else {
            return Err(self.fail_why(
                "route: model returned no answer block",
                "route: the model returned no answer block",
            ));
        };
        let answers = unclaimed(&block);
        if self.dry {
            self.intake_keep(lines, &answers);
        }
        Ok(answers)
    }

    /// A project's inbox line is shown only its closest rows, never its whole board.
    fn closest_rows(&mut self, lines: &[Line]) -> Result<String, i32> {
        let mut closest = Vec::new();
        for (k, l) in lines.iter().enumerate().filter(|(_, l)| l.from != "outbox") {
            let Some(rows) = self.similar_rows(k + 1, &l.from, &l.text) else {
                self.why("notes ptask similar failed");
                return Err(1);
            };
            closest.extend(
                rows.into_iter()
                    .map(|r| r.chars().take(200).collect::<String>()),
            );
        }
        Ok(closest.join("\n"))
    }
}

/// The board's projects, `name (profile)`, sorted.
fn project_names(board: &Value) -> String {
    let projects = board["projects"].as_array().into_iter().flatten();
    let mut names: Vec<String> = projects
        .map(|p| format!("{} ({})", field(p, "project"), field(p, "profile")))
        .collect();
    names.sort();
    names.dedup();
    names.join(", ")
}

/// The numbered lines the model routes, each with its hint, its neighbours' projects and details.
fn route_batch(lines: &[Line]) -> String {
    let mut batch = String::new();
    for (k, l) in lines.iter().enumerate() {
        batch += &format!("{}. [{}] {}", k + 1, l.from, l.text);
        if !l.hint.is_empty() {
            batch += &format!(
                " (tagged #p:{}, which is no project; it may name one of the projects above)",
                l.hint
            );
        }
        if !l.near.is_empty() {
            batch += &format!(
                " (asked before: the lines written beside it went to {})",
                l.near.join(" and ")
            );
        }
        batch.push('\n');
        l.details.iter().for_each(|d| batch += &format!("   {d}\n"));
    }
    batch
}

/// An outbox line can go anywhere, so with one in the batch each project shows its newest open
/// rows, `id<TAB>project<TAB>owner<TAB>text`.
fn newest_rows(board: &Value) -> String {
    let rows = board["rows"].as_array().into_iter().flatten();
    let rows: Vec<Value> = rows
        .filter(|r| {
            !field(r, "project").is_empty()
                && field(r, "state") != "done"
                && !field(r, "id").is_empty()
        })
        .cloned()
        .collect();
    let mut open = Vec::new();
    for (_, mut g) in super::grouped(&rows, |r| field(r, "project").to_string()) {
        g.sort_by(|a, b| field(a, "since").cmp(field(b, "since")));
        g.reverse();
        for r in g.iter().take(8) {
            let owner = if r["owner"].is_null() {
                "null".into()
            } else {
                jstr(r.get("owner"))
            };
            let (id, p, t) = (field(r, "id"), field(r, "project"), field(r, "text"));
            open.push(
                format!("{id}\t{p}\t{owner}\t{t}")
                    .chars()
                    .take(160)
                    .collect::<String>(),
            );
        }
    }
    open.join("\n")
}

/// The system lists of the projects a line can go to: its own, or every one for an outbox line.
fn systems_of(board: &Value, lines: &[Line], wide: bool) -> String {
    let mut sysp: Vec<String> = if wide {
        let projects = board["projects"].as_array().into_iter().flatten();
        projects.map(|p| field(p, "project").to_string()).collect()
    } else {
        let own = lines.iter().map(|l| l.from.clone());
        own.filter(|f| f != "outbox").collect()
    };
    sysp.sort();
    sysp.dedup();
    let systems: Vec<String> = sysp
        .iter()
        .map(|p| {
            let listed = crate::standing::systems(crate::standing::SYSTEMS_BIN, p);
            systems_line(p, &listed.unwrap_or_default())
        })
        .filter(|s| !s.is_empty())
        .collect();
    systems.join("\n")
}

/// The answer lines with any `by` removed: only --change (intake.rs) sets it, so a model's answer
/// cannot claim a person chose it.
fn unclaimed(block: &[&str]) -> Vec<String> {
    block
        .iter()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|mut v| {
            v.as_object_mut()
                .map(|o| {
                    o.remove("by");
                })
                .map(|()| v.to_string())
        })
        .collect()
}

/// What the person wrote around outbox line `n`, so the which-project ask can be answered from its card alone.
fn ask_context(lines: &[Line], n: usize, text: &str) -> String {
    let mut ctx = format!("Your outbox line: {text}");
    for (k, when) in [(n - 1, "before"), (n + 1, "after")] {
        if let Some(l) = k
            .checked_sub(1)
            .and_then(|i| lines.get(i))
            .filter(|l| l.from == "outbox")
        {
            ctx += &format!(". Written {when} it: {}", l.text);
        }
    }
    ctx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(from: &str, text: &str) -> Line {
        Line {
            from: from.into(),
            raw: format!("- {text}"),
            text: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn an_answer_reads_its_fields_and_only_a_human_by() {
        let a = Answer::parse(r#"{"n": 2.5, "action": "dup", "line": 1, "plan": true, "by": "human", "rows": ["a", 3, "b\tc"], "why": "x\ny"}"#).unwrap();
        assert_eq!(
            (a.n, a.of, a.plan, a.by.as_str(), a.why.as_str()),
            (2, Some(1), true, "human", "x y")
        );
        assert_eq!(a.rows, vec!["a", "b c"]);
        let b = Answer::parse(r#"{"n": 1, "line": "1", "by": "me", "plan": "yes"}"#).unwrap();
        assert_eq!((b.of, b.plan, b.by.as_str()), (None, false, "model"));
    }

    #[test]
    fn a_lines_leading_tags_do_not_hide_its_row_type() {
        let row = |t: &str| typed_row(t, "fix feat");
        let tagged = "#agent #p:p #rbw/Key #from/sc-3 #high fix(x): y #size/s";
        let moved = "fix(x): y #size/s #rbw/Key #high";
        assert_eq!(row(tagged).as_deref(), Some(moved));
        // A tag the board refuses would fail the whole filing.
        let refused = "#medium #low fix(x): y #high";
        assert_eq!(row(refused).as_deref(), Some("fix(x): y #high"));
        let full = format!("fix(x): {}", "y".repeat(ROW_CHARS - 8));
        let named = format!("#agent #from/a-long-plan-name-p1 {full}");
        assert_eq!(row(&named), Some(full), "the line's own tags take no room");
        assert_eq!(row("fix(x): y").as_deref(), Some("fix(x): y"));
        assert_eq!(row("#agent #size/xl feat(x): y"), None, "to be split first");
        let caused = "#high fix(x): y <!-- cause:runner:gc -->";
        let kept = "fix(x): y #high <!-- cause:runner:gc -->";
        assert_eq!(row(caused).as_deref(), Some(kept));
        assert_eq!(row("#agent look at x"), None, "no type: the planner's");
        assert_eq!(row(&format!("fix(x): {}", "y".repeat(ROW_CHARS))), None);
    }

    /// Folded in, the follow-up would close with the row its own session works.
    #[test]
    fn a_dup_of_the_row_its_own_session_works_files_as_its_own_row() {
        let record =
            std::env::temp_dir().join(format!("triage-own-row-{}.jsonl", std::process::id()));
        let mut added = crate::ingest::Event::new("item-added", "p", "running", "x (P2)");
        (added.id, added.item) = (Some("sc-7".into()), Some("my-plan-p2".into()));
        std::fs::write(
            &record,
            format!("{}\n", serde_json::to_string(&added).unwrap()),
        )
        .unwrap();
        let mut p = Pass {
            record: record.clone(),
            ..Default::default()
        };
        let board = json!({"rows": [
            {"id": "sc-3", "state": "open", "project": "p", "owner": "agent"},
            {"id": "sc-7", "state": "open", "project": "p", "owner": "agent"},
        ]});
        let mut own = |id: &str, from: &str| {
            let a = Answer::parse(
                &json!({"n": 1, "action": "dup", "id": id, "rows": ["fix(x): y"]}).to_string(),
            );
            let text = format!("#agent #from/{from} fix(x): y");
            p.own_link_dup(1, &a.unwrap(), &text, &board, "").is_some()
        };
        assert!(own("sc-3", "sc-3"), "the session is named by its row");
        assert!(
            own("sc-7", "my-plan-p2"),
            "by its item, which the record ties to the row"
        );
        assert!(
            !own("sc-3", "sc-5"),
            "another row's session: the dup stands"
        );
        assert!(
            !own("sc-3", "my-plan-p2"),
            "another row's item: the dup stands"
        );
        std::fs::remove_file(record).unwrap();
    }

    #[test]
    fn the_item_of_a_line_is_its_from_word_unless_it_waits_on_it() {
        assert_eq!(from_item("fix(a): b #from/Ar-12.x"), "ar-12");
        assert_eq!(from_item("x #from/agent-ask-deliver.service"), "");
        assert_eq!(follow_up_of("x #from/ar-1"), "ar-1");
        assert_eq!(follow_up_of("x #from/ar-1 #outbox/ar-1"), "");
        assert!(blocker_line("x #WHY/blocks-work"));
        assert!(has_plan_word("a #plan b") && !has_plan_word("a #plan/slug"));
    }

    #[test]
    fn a_blocker_files_at_high_with_its_reason_unless_its_own_is_high() {
        let board = json!({"rows": [{"id": "ar-9", "project": "p", "state": "open", "tags": ["outbox/s1"]}], "inbox": {"lines": []}});
        let text = "fix(a): b #from/s1";
        assert_eq!(blocker_of(text, &board), Some(("p".into(), "ar-9".into())));
        assert_eq!(
            blocker_row("fix(a): b #why/tidy #normal", text, &board, None),
            "fix(a): b #high #why/blocks-work"
        );
        assert_eq!(
            blocker_row("fix(a): b #URGENT", text, &board, None),
            "fix(a): b #urgent #why/blocks-work"
        );
        let list = vec![Reason {
            slug: "red-main".into(),
            priority: "high".into(),
            only: false,
        }];
        assert_eq!(
            blocker_row("fix(a): b #why/red-main", text, &board, Some(&list)),
            "fix(a): b #why/red-main"
        );
        // a marked blocker of the same item waiting in the inbox takes the place of an unmarked one
        let waits = json!({"rows": board["rows"], "inbox": {"lines": [{"raw": "- fix(a): c #from/s1 #why/blocks-work"}]}});
        assert_eq!(blocker_of(text, &waits), None);
        assert!(blocker_of("fix(a): c #from/s1 #why/blocks-work", &waits).is_some());
    }

    #[test]
    fn the_context_names_the_outbox_lines_written_beside_it() {
        let lines = [line("outbox", "a"), line("outbox", "b"), line("p", "c")];
        assert_eq!(
            ask_context(&lines, 2, "b"),
            "Your outbox line: b. Written before it: a"
        );
        assert_eq!(
            ask_context(&lines, 1, "a"),
            "Your outbox line: a. Written after it: b"
        );
    }

    #[test]
    fn routed_args_need_both_halves_of_the_brief() {
        assert_eq!(routed_args("agent", "g", ""), vec!["--owner", "agent"]);
        assert_eq!(
            routed_args("", "g", "c"),
            vec!["--detail", "goal: g", "--detail", "check: c"]
        );
    }

    /// A dry pass (it writes nothing, and counts what it would do) on projects p, q, r and s.
    fn dry(rows: Value) -> Pass {
        let projects: Vec<Value> = ["p", "q", "r", "s"]
            .iter()
            .map(|p| json!({"project": p, "profile": "x"}))
            .collect();
        Pass {
            dry: true,
            board_v: json!({"projects": projects, "rows": rows}),
            ..Default::default()
        }
    }

    /// The pass's route at line `n`.
    fn at<'a>(p: &Pass, lines: &'a [Line], n: usize) -> Route<'a> {
        let mut r = Route::new(lines, p.board_v.clone());
        r.n = n;
        r
    }

    fn says(v: Value) -> Answer {
        Answer::parse(&v.to_string()).unwrap()
    }

    /// An open agent row of p, its `was:` line from session s1.
    fn open_row() -> Value {
        json!([{"id": "p-1", "project": "p", "owner": "agent", "state": "open", "type": "fix",
                "text": "fix(a): one", "details": ["goal: x", "was: fix(a): one #from/s1"]}])
    }

    #[test]
    fn a_repeat_joins_the_row_its_line_filed_whichever_answer_came_first() {
        let lines = [line("p", "fix(a): b"), line("p", "fix(a): b again")];
        let mut p = dry(json!([]));
        let given = vec![
            r#"{"n": 2, "action": "dup", "line": 1}"#.to_string(),
            r#"{"n": 1, "action": "file", "rows": ["fix(a): b"]}"#.to_string(),
        ];
        assert_eq!(p.route(&lines, Some(given)), 0);
        assert_eq!((p.filed, p.kept), (2, 0));
    }

    #[test]
    fn only_the_first_answer_to_a_real_line_counts_and_the_rest_wait() {
        let mut lines = [line("p", "a"), line("p", "b"), line("p", "c")];
        lines[1].raw.clear();
        let mut p = dry(json!([]));
        let file = |n: usize| json!({"n": n, "action": "file", "rows": ["fix(a): b"]}).to_string();
        let given = [0, 1, 1, 2, 4].map(file).to_vec();
        assert_eq!(p.route(&lines, Some(given)), 0);
        assert_eq!((p.filed, p.kept), (1, 2), "lines 2 and 3 are asked again");
    }

    #[test]
    fn a_left_line_names_the_projects_its_nearest_neighbours_went_to() {
        let mut lines: Vec<Line> = ["a", "b", "c", "d", "e"]
            .map(|t| line("outbox", t))
            .to_vec();
        lines[3].from = "s".into();
        let p = dry(json!([]));
        let near = |lines: &[Line], dests: &[(usize, &str)]| {
            let mut r = at(&p, lines, 3);
            r.line_dest = dests.iter().map(|(n, d)| (*n, d.to_string())).collect();
            r.near(3)
        };
        assert_eq!(
            near(&lines, &[(1, "r"), (2, "p"), (4, "s"), (5, "q")]),
            "p,q"
        );
        assert_eq!(near(&lines, &[(1, "r"), (2, ""), (5, "r")]), "r");
        assert_eq!(near(&lines, &[(5, "q")]), "q");
        assert_eq!(near(&lines, &[(3, "p"), (4, "s")]), "");
        lines[2].near = vec!["x".into(), "y".into()];
        assert_eq!(near(&lines, &[(2, "p")]), "x,y", "the first sweep's stand");
    }

    #[test]
    fn a_lines_own_words_pick_its_project_only_for_an_outbox_line_filed_on_the_board() {
        let mut p = dry(json!([]));
        let mut of = |from: &str, own: &str, action: &str, why: &str| {
            let a = says(json!({"n": 1, "action": action, "project": "p", "own": own}));
            p.verdict_dest(from, 1, &a, why)
        };
        let own = ("q".to_string(), "own words: q; model: w".to_string());
        assert_eq!(of("outbox", "q", "file", "w"), own);
        assert_eq!(
            of("outbox", "q", "file", "").1,
            "own words: q; model: no why"
        );
        let model = ("p".to_string(), "model: w".to_string());
        assert_eq!(
            of("p", "q", "file", "w"),
            model,
            "an inbox line has a project"
        );
        assert_eq!(
            of("outbox", "q", "dup", "w"),
            model,
            "a dup goes to its row"
        );
        assert_eq!(of("outbox", "nope", "file", "w"), model, "no such project");
        assert_eq!(of("outbox", "", "file", "w"), model);
        assert_eq!(
            of("outbox", "p", "file", ""),
            ("p".into(), "model: no why".into())
        );
    }

    #[test]
    fn an_ask_offers_three_board_projects_once_each_in_the_models_order() {
        let p = dry(json!([]));
        let a = says(json!({"n": 1, "projects": ["s,nope", "q", " ", "s", "p", "r"]}));
        assert_eq!(p.ask_projects(&a), ["s", "q", "p"]);
    }

    #[test]
    fn only_a_persons_outbox_line_is_asked_about() {
        let asks = |l: Line| {
            let (mut p, lines) = (dry(json!([])), [l]);
            let given = json!({"n": 1, "action": "ask", "projects": ["p"]}).to_string();
            p.route(&lines, Some(vec![given]));
            (p.asked, p.kept)
        };
        assert_eq!(asks(line("outbox", "look")), (1, 0));
        assert_eq!(asks(line("p", "look")), (0, 1));
        assert_eq!(asks(line("outbox", "look #from/s1")), (0, 1));
    }

    #[test]
    fn a_dup_takes_its_project_and_lane_from_the_open_row_not_the_model() {
        let lines = [line("outbox", "a")];
        let mut p = dry(open_row());
        let mut dup = |id: &str| {
            let mut r = at(&p, &lines, 1);
            let mut a =
                says(json!({"n": 1, "action": "dup", "id": id, "project": "q", "lane": "human"}));
            let args = p.dup_args(&mut r, &mut a);
            (args, a.dest, r.left_why.remove(&1))
        };
        let (args, dest, _) = dup("p-1");
        assert_eq!(args.unwrap(), ["--dup", "p-1", "--owner", "agent"]);
        assert_eq!(dest, "p");
        let (args, dest, _) = dup("p-9");
        assert_eq!(args.unwrap(), ["--dup", "p-9", "--owner", "human"]);
        assert_eq!(dest, "", "no such row, so no project to file on");
        let (args, _, left) = dup("");
        assert_eq!((args, left.as_deref()), (None, Some("dup of no row")));
    }

    #[test]
    fn a_repeat_of_a_line_that_filed_no_row_is_left_with_that_lines_reason() {
        let lines = [line("outbox", "a"), line("outbox", "b")];
        let mut p = dry(json!([]));
        let mut r = at(&p, &lines, 2);
        let mut a = says(json!({"n": 2, "action": "dup", "line": 1}));
        assert_eq!(p.dup_args(&mut r, &mut a), None);
        assert_eq!(r.left_why[&2], "dup of line 1, which filed no row");
        r.line_left.insert(1, "paused: p: shut".into());
        assert_eq!(p.dup_args(&mut r, &mut a), None);
        assert_eq!(r.left_why[&2], "paused: p: shut");
        r.line_id.insert(1, "p-7".into());
        r.line_dest.insert(1, "p".into());
        assert_eq!(p.dup_args(&mut r, &mut a).unwrap(), ["--dup", "p-7"]);
        assert_eq!(a.dest, "p");
    }

    #[test]
    fn a_filed_line_is_a_want_unless_a_session_wrote_it() {
        let lines = [
            line("outbox", "b"),
            line("p", "b"),
            line("outbox", "b #from/s1"),
        ];
        let mut p = dry(json!([]));
        let a = says(
            json!({"n": 1, "action": "file", "project": "p", "lane": "agent", "rows": ["fix(a): b #of/p-99", ""]}),
        );
        let mut args = |n: usize| {
            let (args, rows) = p.file_args(&mut at(&p, &lines, n), &a, "w").unwrap();
            assert_eq!(rows, ["fix(a): b"], "no such epic, and no empty row");
            args
        };
        assert_eq!(args(1), ["--owner", "agent", "--want", "outbox"]);
        assert_eq!(args(2), ["--owner", "agent", "--want", "human"]);
        assert_eq!(args(3), ["--owner", "agent"]);
    }

    #[test]
    fn work_that_needs_a_plan_waits_in_its_projects_inbox() {
        let filed = |text: &str, v: Value| {
            let lines = [line("outbox", text)];
            let mut p = dry(json!([]));
            let mut r = at(&p, &lines, 1);
            let got = p.file_args(&mut r, &says(v), "w").is_some();
            (got, r.line_dest.remove(&1), r.left_why.remove(&1))
        };
        let row = "fix(a): b";
        let planned = (false, Some("p".to_string()), None);
        let on_p = |plan: bool, row: &str| json!({"n": 1, "action": "file", "project": "p", "plan": plan, "rows": [row]});
        assert_eq!(filed("b", on_p(false, row)), (true, None, None));
        assert_eq!(filed("b", on_p(true, row)), planned);
        assert_eq!(filed("b #plan", on_p(false, row)), planned);
        assert_eq!(filed("b", on_p(false, "fix(a): b #plan")), planned);
        let nowhere = json!({"n": 1, "action": "file", "plan": true});
        assert_eq!(
            filed("b", nowhere),
            (false, None, Some("no project".into()))
        );
        let no_row = json!({"n": 1, "action": "file", "project": "p", "rows": [""]});
        assert_eq!(filed("b", no_row), (false, None, Some("no row".into())));
    }

    #[test]
    fn a_dup_of_the_row_a_line_hangs_on_files_as_its_own_row() {
        let board = json!({"rows": open_row()});
        let own = |text: &str, lane: &str, dest: &str, extra: Value| {
            let mut v =
                json!({"n": 1, "action": "dup", "id": "p-1", "lane": lane, "rows": ["fix(a): c"]});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            let got = dry(json!([])).own_link_dup(1, &says(v), text, &board, dest);
            got.map(|(d, l, rows)| {
                assert_eq!(rows, ["fix(a): c"]);
                format!("{d} {l}")
            })
        };
        let none = || json!({});
        let of = |text: &str, lane: &str, dest: &str| own(text, lane, dest, none());
        assert_eq!(
            of("c #of/p-1", "", "").as_deref(),
            Some("p agent"),
            "the parent's lane"
        );
        assert_eq!(
            of("c #of/p-1", "human", "q").as_deref(),
            Some("q human"),
            "the verdict's"
        );
        assert_eq!(
            of("c #after/p-1", "", "").as_deref(),
            Some("p human"),
            "a person's wait"
        );
        assert_eq!(
            of("c #after/p-1 #agent", "", "").as_deref(),
            Some("p agent")
        );
        assert_eq!(
            of("c #after/p-1 #from/s9", "", "").as_deref(),
            Some("p agent")
        );
        assert_eq!(of("c", "", ""), None, "no link: the dup stands");
        let text = "c #of/p-1";
        assert_eq!(own(text, "", "", json!({"action": "file"})), None);
        assert_eq!(own(text, "", "", json!({"line": 1})), None);
        assert_eq!(
            own("c #of/p-9", "", "", json!({"id": "p-9"})),
            None,
            "no open row"
        );
    }

    #[test]
    fn two_lines_of_one_session_in_other_words_are_two_rows() {
        let lines = [
            line("p", "fix(a): one #from/s1"),
            line("p", "fix(b): two #from/s1"),
            line("p", "fix(a): One #from/s1 #high"),
            line("p", "fix(b): two #from/s2"),
            line("p", "fix(b): two"),
        ];
        let p = dry(open_row());
        let sibling = |n: usize, v: Value| {
            let mut r = at(&p, &lines, n);
            r.line_dest.insert(1, "q".into());
            p.sibling_dup(&r, &says(v), &lines[n - 1].text)
        };
        let of = || json!({"n": 1, "action": "dup", "line": 1});
        let id = || json!({"n": 1, "action": "dup", "id": "p-1"});
        for (say, dest) in [(of(), "q"), (id(), "p")] {
            assert_eq!(sibling(2, say.clone()).as_deref(), Some(dest));
            assert_eq!(sibling(3, say.clone()), None, "the same words sent again");
            assert_eq!(sibling(4, say.clone()), None, "another session's");
            assert_eq!(sibling(5, say), None, "no session's");
        }
        assert_eq!(
            sibling(2, json!({"n": 1, "action": "file", "id": "p-1"})),
            None
        );
        assert_eq!(
            sibling(2, json!({"n": 1, "action": "dup", "id": "p-9"})),
            None
        );
    }

    #[test]
    fn a_blocker_the_model_would_pass_over_is_filed_for_an_agent() {
        let p = json!([{"id": "p-9", "project": "p", "state": "open", "tags": ["outbox/s1"]}]);
        let mut p = dry(p);
        let lines = [line("outbox", "fix(a): b #from/s1")];
        let mut of = |action: &str, dest: &str| {
            let r = at(&p, &lines, 1);
            p.file_instead(&r, &says(json!({"n": 1, "action": action})), dest, "w")
        };
        let filed = |dest: &str| {
            let how = "blocks row p-9, filed as its #after gate; w".to_string();
            let rows = vec!["fix(a): b #from/s1".to_string()];
            Some((dest.to_string(), "agent".to_string(), rows, how))
        };
        assert_eq!(of("skip", ""), filed("p"));
        assert_eq!(of("improvement", "q"), filed("q"));
        assert_eq!(of("file", "p"), None);
    }

    #[test]
    fn a_filed_line_records_its_row_and_project_and_one_with_no_project_is_left() {
        let lines = [line("outbox", "b"), line("p", "c")];
        let land = |n: usize, action: &str, dest: &str| {
            let mut p = dry(json!([]));
            let mut r = at(&p, &lines, n);
            let a = says(json!({"n": n, "action": action, "project": dest}));
            p.land_verdict(&mut r, &a, Vec::new(), vec!["fix(a): b".into()], "w");
            let id = r.line_id.contains_key(&n);
            (
                p.routed,
                p.filed,
                id,
                r.line_dest.remove(&n),
                r.left_why.len(),
            )
        };
        let to = |d: &str| Some(d.to_string());
        assert_eq!(land(1, "file", "q"), (1, 1, true, to("q"), 0));
        assert_eq!(land(1, "file", ""), (0, 0, false, None, 1));
        assert_eq!(land(2, "file", "q"), (0, 1, true, to("q"), 0));
        assert_eq!(land(2, "dup", ""), (0, 1, false, to("p"), 0));
    }

    #[test]
    fn a_refused_row_waits_in_its_inbox_named_by_why_the_board_refused_it() {
        let refused = |words: &str| {
            let mut p = dry(json!([]));
            p.gate_why = words.into();
            assert_eq!(p.gate_refused("p", "- b", "b", "p"), 2);
            assert_eq!(p.kept, 1);
            p.left_why
        };
        let shut = "Error: x\np is paused for intake";
        assert_eq!(refused(shut), "paused: p: p is paused for intake");
        assert_eq!(refused("no room"), "the board refused it: no room");
        assert_eq!(refused(""), "the board refused it: exit 6");
    }

    #[test]
    fn a_passed_over_line_is_left_unless_a_session_wrote_it_or_it_is_vague() {
        let skip = |from: &str, text: &str, v: Value| {
            let (mut p, lines) = (dry(json!([])), [line(from, text)]);
            p.route(&lines, Some(vec![v.to_string()]));
            (p.kept, p.dropped, p.vague)
        };
        let say = |class: &str| json!({"n": 1, "action": "skip", "class": class, "why": "w"});
        assert_eq!(skip("outbox", "b", say("")), (1, 0, vec![]));
        assert_eq!(skip("p", "b", say("")), (1, 0, vec![]));
        assert_eq!(skip("p", "b #from/s1", say("vague")), (0, 1, vec![]));
        let held: Vec<(String, String, String)> = vec![("p".into(), "b".into(), "w".into())];
        assert_eq!(skip("p", "b", say("vague")), (0, 0, held));
        let unknown = json!({"n": 1, "action": "dance"});
        assert_eq!(skip("outbox", "b", unknown), (1, 0, vec![]));
    }

    #[test]
    fn a_kept_idea_names_the_project_it_went_to() {
        let lines = [line("outbox", "b")];
        let mut p = dry(json!([]));
        let mut idea = |dest: &str| {
            let mut r = at(&p, &lines, 1);
            p.route_one(
                &mut r,
                says(json!({"n": 1, "action": "idea", "project": dest})),
            );
            r.line_dest.remove(&1)
        };
        assert_eq!(idea("q").as_deref(), Some("q"));
        assert_eq!(idea("nope"), None);
    }

    /// An epic proposal's verdict: its project, and the pass's filed, dropped and failed counts.
    fn proposal(from: &str, v: Value, left: &str) -> (Option<String>, [u32; 3]) {
        let lines = [line(from, "epic(menu): one outcome #from/s1")];
        let mut p = dry(
            json!([{"id": "q-1", "project": "q", "type": "epic", "state": "open", "text": "epic(menu): x"}]),
        );
        let mut r = at(&p, &lines, 1);
        let a = says(v);
        let (dest, why) = (a.dest.clone(), a.why.clone());
        let got = p.apply_proposal(&mut r, &a, &dest, &why, "w");
        assert_eq!(r.left_why.get(&1).map_or("", String::as_str), left);
        (got, [p.filed, p.dropped, p.failed])
    }

    #[test]
    fn a_proposed_epic_joins_only_an_open_epic() {
        let dup = |id: &str| json!({"n": 1, "action": "dup", "id": id, "project": "p"});
        let joined = (Some("q".to_string()), [1, 0, 0]);
        assert_eq!(proposal("outbox", dup("q-1"), ""), joined);
        assert_eq!(proposal("p", dup("q-1"), ""), joined);
        let none = (None, [0, 0, 0]);
        let why = "dup of q-9, which is no open epic";
        assert_eq!(proposal("outbox", dup("q-9"), why), none);
        let why = "dup of no row, which is no open epic";
        assert_eq!(proposal("outbox", dup(""), why), none);
    }

    #[test]
    fn a_proposed_epic_is_filed_on_its_project_in_the_models_words_or_its_own() {
        let file = |dest: &str, rows: &[&str]| json!({"n": 1, "action": "file", "project": dest, "rows": rows});
        let on = |p: &str| (Some(p.to_string()), [1, 0, 0]);
        assert_eq!(proposal("outbox", file("q", &[]), ""), on("q"));
        assert_eq!(proposal("p", file("", &[]), ""), on("p"));
        assert_eq!(proposal("p", file("q", &["fix(a): b"]), ""), on("q"));
        let none = (None, [0, 0, 0]);
        assert_eq!(proposal("outbox", file("", &[]), "no project"), none);
        let bad = file("q", &["#new epic(Bad System): x"]);
        assert_eq!(
            proposal("p", bad, ""),
            (None, [0, 0, 1]),
            "its own words, refused"
        );
    }

    #[test]
    fn a_proposed_epic_is_passed_over_only_with_a_why() {
        let skip = |why: &str| json!({"n": 1, "action": "skip", "project": "q", "why": why});
        assert_eq!(
            proposal("outbox", skip("w"), ""),
            (Some("q".into()), [0, 1, 0])
        );
        let no_why = "skip of an epic proposal with no why";
        assert_eq!(proposal("outbox", skip(""), no_why), (None, [0, 0, 0]));
        let ask = json!({"n": 1, "action": "ask"});
        assert_eq!(proposal("outbox", ask, "skipped"), (None, [0, 0, 0]));
    }

    #[test]
    fn the_prompt_shows_each_projects_eight_newest_open_rows() {
        let row = |n: usize| json!({"id": format!("p-{n}"), "project": "p", "owner": "agent", "state": "open", "since": format!("2026-12-0{n}"), "text": "x".repeat(200)});
        let mut rows: Vec<Value> = (1..=9).map(row).collect();
        rows.push(
            json!({"id": "a-1", "project": "a", "owner": null, "state": "open", "text": "t"}),
        );
        rows.push(json!({"id": "a-2", "project": "a", "state": "done"}));
        rows.push(json!({"id": "", "project": "a", "state": "open"}));
        rows.push(json!({"id": "z-1", "state": "open"}));
        let shown = newest_rows(&json!({"rows": rows}));
        let lines: Vec<&str> = shown.lines().collect();
        assert_eq!(lines[0], "a-1\ta\tnull\tt");
        let ids: Vec<&str> = lines[1..].iter().map(|l| &l[..3]).collect();
        assert_eq!(
            ids,
            ["p-9", "p-8", "p-7", "p-6", "p-5", "p-4", "p-3", "p-2"]
        );
        assert_eq!(lines[1].len(), 160);
    }

    #[test]
    fn the_prompt_numbers_each_line_with_what_was_learned_of_it() {
        let mut lines = [line("outbox", "a"), line("p", "b")];
        lines[0].hint = "zz".into();
        lines[0].near = vec!["p".into(), "q".into()];
        lines[1].details = vec!["more".into()];
        assert_eq!(
            route_batch(&lines),
            "1. [outbox] a (tagged #p:zz, which is no project; it may name one of the projects above) (asked before: the lines written beside it went to p and q)\n2. [p] b\n   more\n"
        );
        let b = json!({"projects": [{"project": "q", "profile": "y"}, {"project": "p", "profile": "x"}, {"project": "q", "profile": "y"}]});
        assert_eq!(project_names(&b), "p (x), q (y)");
    }

    #[test]
    fn a_models_answer_cannot_claim_a_person_chose_it() {
        let block = [r#"{"n":1,"by":"human"}"#, "chatter", "[1]"];
        assert_eq!(unclaimed(&block), [r#"{"n":1}"#]);
    }
}
