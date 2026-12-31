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
    fn line(&self) -> &Line {
        &self.lines[self.n - 1]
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
    let off_line = |t: &str| t == "#agent" || t.starts_with("#p:") || t.starts_with("#from/");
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
/// session added `--after outbox/<its own item>` is the row waiting on the follow-up (ar-10402).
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
fn shaped(text: &str) -> bool {
    Ere::icase(fleet_store::board_keys::SHAPE_TAG_ERE).is_match(text)
}

pub(super) fn want_channel(from: &str) -> &'static str {
    if from == "outbox" {
        "outbox"
    } else {
        "human"
    }
}

/// `--blocked-by <text>`: "<project> <id>" of the open row waiting on `text`'s item in the board
/// JSON read from `input` (agentctl-inbox-plan keeps such a line); 1 when none waits or the JSON is bad.
pub(super) fn blocked_by(text: &str, input: impl std::io::Read) -> i32 {
    let board: Value = serde_json::from_reader(input).unwrap_or_default();
    match blocker_of(text, &board) {
        Some((p, id)) => {
            println!("{p} {id}");
            0
        }
        None => 1,
    }
}

/// (project, id) of the open row a session returned gated on the line's item (`agent-queue return
/// <item> --gate outbox/<item>`). An unmarked line is its blocker only while no line of the item
/// marked `#why/blocks-work` waits in the board's inbox: a nice-to-have is never filed as it (ar-9166).
fn blocker_of(text: &str, board: &Value) -> Option<(String, String)> {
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
        let board = self.board_v.clone();
        let mut r = Route {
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
        };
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
        // A left outbox line names the projects of the nearest outbox lines filed above and below
        // it; one asked again keeps what its first sweep named.
        let near_of = |n: usize, up: bool| {
            let mut ms: Box<dyn Iterator<Item = usize>> = if up {
                Box::new((1..n).rev())
            } else {
                Box::new(n + 1..=lines.len())
            };
            ms.find_map(|m| {
                (lines[m - 1].from == "outbox")
                    .then(|| r.line_dest.get(&m).cloned())
                    .flatten()
                    .filter(|d| !d.is_empty())
            })
            .unwrap_or_default()
        };
        for (&n, why) in &r.left_why {
            let mut near = lines[n - 1].near.join(",");
            if near.is_empty() {
                let (up, down) = (near_of(n, true), near_of(n, false));
                near = up.clone();
                if !down.is_empty() && down != up {
                    near = if near.is_empty() {
                        down
                    } else {
                        format!("{near},{down}")
                    };
                }
            }
            self.left_near("outbox", &lines[n - 1].text, why, &near);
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

    fn route_one(&mut self, r: &mut Route, a: Answer) {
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
        let (mut action, mut lane, mut rows, mut id, mut of) = (
            a.action.clone(),
            a.lane.clone(),
            a.rows.clone(),
            a.id.clone(),
            a.of,
        );
        if let Some((d, l, rw, h)) = self.file_instead(r, &a, &dest, &how) {
            (dest, lane, rows, how, action, id, of) =
                (d, l, rw, h, "file".into(), String::new(), None);
        }
        match action.as_str() {
            "file" | "dup" => {
                self.file_or_dup(r, &a, &action, &mut dest, &lane, &rows, &id, of, &how)
            }
            "improvement" | "idea" => {
                let kept = if action == "idea" {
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

    /// An ask verdict: an outbox line of no session asks the human which project, among at most
    /// three on the board in the model's order.
    fn ask_verdict(&mut self, r: &Route, a: &Answer, why: &str) {
        let (from, text) = (r.line().from.clone(), r.line().text.clone());
        if from != "outbox" || is_session(&text) {
            self.left(&from, &text, or(why, "skipped"));
            return;
        }
        let mut cv: Vec<String> = Vec::new();
        for p in a
            .projects
            .iter()
            .flat_map(|p| p.split(','))
            .map(|p| clean(p, 60))
        {
            if cv.len() < 3 && !p.is_empty() && !cv.contains(&p) && self.on_board(&p) {
                cv.push(p);
            }
        }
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
        self.route_skip(from, &line.raw, text, how, &a.class, why, &mut leave);
    }

    /// A file or dup verdict: the rows checked and filed (on the line's project, or the outbox
    /// line moved to its project first), or the line joined to the open row it repeats.
    #[allow(clippy::too_many_arguments)]
    fn file_or_dup(
        &mut self,
        r: &mut Route,
        a: &Answer,
        action: &str,
        dest: &mut String,
        lane: &str,
        rows: &[String],
        id: &str,
        of: Option<usize>,
        how: &str,
    ) {
        let (args, asv) = if action == "dup" {
            let Some(args) = self.dup_args(r, of, id, dest) else {
                return;
            };
            (args, Vec::new())
        } else {
            let Some(got) = self.file_args(r, a, dest, lane, rows, how) else {
                return;
            };
            got
        };
        self.land_verdict(r, a, action, dest, args, asv, how);
    }

    /// A dup verdict's `file_line` args, `dest` set to the open row's project; None when the line
    /// was left. A repeat of a line above (`of`) joins the row that line filed; every filing is done
    /// by now, so one board read after them holds the row, its project and lane.
    fn dup_args(
        &mut self,
        r: &mut Route,
        of: Option<usize>,
        id: &str,
        dest: &mut String,
    ) -> Option<Vec<String>> {
        let Some(of) = of else {
            let id = clean(id, 40);
            if id.is_empty() {
                self.leave(r, "dup of no row");
                return None;
            }
            // A dup's project and lane are the open row's, never the model's word for them.
            *dest = row_field(&r.board, &id, "project").unwrap_or_default();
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
            *dest = r.line_dest.get(&of).cloned().unwrap_or_default();
            return Some(vec!["--dup".into(), id]);
        }
        if r.filed_board.is_none() {
            let b = self.notes_json::<Value>(&["board", "--json"]).map(managed);
            r.filed_board = Some(b.unwrap_or_else(|_| json!({"rows": []})));
        }
        let b = r.filed_board.as_ref().expect("read above");
        *dest = row_field(b, &id, "project").unwrap_or_default();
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
        dest: &str,
        lane: &str,
        rows: &[String],
        how: &str,
    ) -> Option<(Vec<String>, Vec<String>)> {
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

    /// Files a file or dup verdict's line by its args (an outbox line moved to `dest` first) and
    /// records the row it wrote and the project it went to.
    #[allow(clippy::too_many_arguments)]
    fn land_verdict(
        &mut self,
        r: &mut Route,
        a: &Answer,
        action: &str,
        dest: &str,
        mut args: Vec<String>,
        asv: Vec<String>,
        how: &str,
    ) {
        let line = r.line().clone();
        let (from, text, n) = (line.from.as_str(), line.text.as_str(), r.n);
        let (mut src, mut raw) = (from.to_string(), line.raw.clone());
        if from == "outbox" {
            if dest.is_empty() {
                return self.leave(r, "no project");
            }
            if self.move_out(dest, &raw, text, how, false).is_err() {
                return;
            }
            (raw, src) = (self.moved_raw.clone(), dest.to_string());
        } else if !dest.is_empty() && dest != from {
            args.extend(["--project".into(), dest.to_string()]);
        }
        let epic = if action == "file" {
            a.epic.as_str()
        } else {
            ""
        };
        args.extend(["--why".into(), how.into()]);
        let p = or(dest, from).to_string();
        match self.file_routed(&src, &raw, text, &p, epic, asv, args) {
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
        if action == "file" {
            let id = if self.dry {
                format!("<the row of line {n}>")
            } else {
                self.filed_id.clone()
            };
            r.line_id.insert(n, id);
        }
        r.line_dest.insert(n, p);
    }

    /// file_line for one routed line, its rows (`--as`) under `epic` when it names one. A new epic
    /// goes on its sheet before its rows and is dropped again when the board refuses them. Exit 6 is
    /// the evidence gate or the board's own refusal (a pause), told apart by notes' words: a line the
    /// gate refuses is kept as an improvement, and one the board refuses waits in its inbox,
    /// `left_why` set (`paused: <board>:`, asked again once it reopens; `the board refused it:`).
    /// 0 filed; 2 left or kept as an improvement; 3 left in the Inbox by the door; 1 not filed.
    #[allow(clippy::too_many_arguments)]
    fn file_routed(
        &mut self,
        src: &str,
        raw: &str,
        text: &str,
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
        let rc = self.file_line(src, raw, text, &args);
        if rc != GATE_RC && rc != DOOR_RC {
            return i32::from(rc != 0);
        }
        if !made.is_empty() {
            self.drop_refused_epic(p, &made);
        }
        if rc != GATE_RC {
            return 3;
        }
        self.gate_refused(src, raw, text, p)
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
        // Any other exit 6 is the board's own (a pause) and holds an admitted line in its inbox
        // (ar-6777).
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
        // since no later sweep asks about it again (ar-10738), unless a shaping session takes it.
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
    /// which agentctl-inbox-plan reads. False when it was not left.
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
    /// to: its `#of/` parent (ar-5549), filed under it; a row its `#after/` waits on (ar-11238), or
    /// the row its `#from/` session works, which would close with the follow-up inside (hc-2366),
    /// filed as its own row. A child takes its parent's lane, and so does a session's line; a
    /// person's line that waits on a row is theirs unless it says `#agent`.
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
    /// other words. One session wrote both as separate lines, so the line files as its own row
    /// (ar-5824); a `was:` in the same words is the line sent again, and the dup stands.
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
    /// whose gated row would otherwise re-dispatch with the blocker unowned (ar-8824); an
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
                // file_instead does for a row (2026-12-16).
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

    /// hc-2366 and ar-12174 each closed with a follow-up of their own session folded in.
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
        assert_eq!(blocked_by(text, board.to_string().as_bytes()), 0);
        assert_eq!(blocked_by(text, "{\"rows\":[]}".as_bytes()), 1);
        assert_eq!(blocked_by(text, "not json".as_bytes()), 1);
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
}
