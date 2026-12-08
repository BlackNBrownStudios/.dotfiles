//! The gate verb: each board gate tag clear, pending (why, in hold_for's words) or dead (it can never
//! clear: take it off the row, or settle what it names), and any other tag none. `after/<row>` and
//! `outbox/<slug>` read the board; every other gate is a queue hold tag the hold evaluator answers.
//! One `notes board --json --id` read and one evaluation serve every tag.

use super::board::{self, DUP_HOPS};
use super::hold::{self, head, item_row, Eval, World};
use super::{asks, store, tags, writers};
use crate::json::{quote, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// One line of the gate's answer.
pub struct Line {
    pub tag: String,
    pub state: String,
    pub why: String,
    pub queue: String,
    pub stack: String,
    pub row: String,
}

impl Line {
    fn new(tag: &str, state: &str, why: String) -> Line {
        Line {
            tag: tag.into(),
            state: state.into(),
            why,
            queue: String::new(),
            stack: String::new(),
            row: String::new(),
        }
    }

    /// A gate that is not clear holds its row.
    pub fn blocks(&self) -> bool {
        matches!(self.state.as_str(), "pending" | "dead")
    }

    pub fn text(&self) -> String {
        let row = if self.row.is_empty() {
            String::new()
        } else {
            format!(" (row {})", self.row)
        };
        let why = if self.why.is_empty() {
            String::new()
        } else {
            format!(": {}", self.why)
        };
        format!("{:<8} {}{row}{why}", self.state, self.tag)
    }

    pub fn json(&self) -> String {
        let mut o = format!(
            "{{\"tag\":{},\"state\":{},\"why\":{},\"queue\":{},\"stack\":{}",
            quote(&self.tag),
            quote(&self.state),
            quote(&self.why),
            quote(&self.queue),
            quote(&self.stack)
        );
        if !self.row.is_empty() {
            o += &format!(",\"row\":{}", quote(&self.row));
        }
        o + "}"
    }
}

fn is_after(t: &str) -> bool {
    t.len() > 6 && t.starts_with("after/")
}

/// The desk classes agent-hold knows: the first field of each line of `classes`.
pub fn desk_classes(hold_bin: &str) -> Vec<String> {
    hold::run(hold_bin, &["classes"], &[])
        .1
        .lines()
        .map(|l| l.split('\t').next().unwrap_or("").to_string())
        .collect()
}

/// The first active item of that slug, else the latest finished one.
fn find_any(dir: &Path, slug: &str) -> Option<String> {
    let f = store::active_copies(dir, slug)
        .into_iter()
        .next()
        .or_else(|| store::latest_done(dir, slug))?;
    Some(f.display().to_string())
}

fn digits(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit())
}

/// "; <the gate it should be>" for an `#after/` id no board row has, when the id says what was meant:
/// a date or a time is an `#at/` gate, an agent-ask's id (bare or as `ask-<id>`) is an `#ask/` gate,
/// and a queue item's slug is `#after/` its row.
pub fn after_fix(w: &World, id: &str) -> String {
    let b = id.as_bytes();
    if id.is_ascii()
        && b.len() == 10
        && digits(&id[..4], 4)
        && digits(&id[5..7], 2)
        && digits(&id[8..], 2)
        && b[4] == b'-'
        && b[7] == b'-'
    {
        return format!("; a date is an at gate: #at/{id}/HHMM");
    }
    if digits(id, 4) {
        return format!("; a time is an at gate: #at/{id}");
    }
    let bare = id.strip_prefix("ask-").unwrap_or(id);
    for a in [id, bare] {
        if asks::find(&w.asks, a).is_some() {
            return format!("; {a} is an agent-ask, its gate is #ask/{a}");
        }
    }
    let row = find_any(&w.dir, id)
        .map(|f| item_row(&f))
        .unwrap_or_default();
    match row.split_once(':') {
        Some((_, k)) => format!("; {id} is a queue item, its row is #after/{k}"),
        None => String::new(),
    }
}

/// One gate evaluation over the board and the queue.
pub struct Gate<'a> {
    w: &'a World,
    notes: String,
    e: Eval<'a>,
    all: bool,
    board: Option<Value>,
    unread: bool,
    rs: HashMap<String, String>,
    nophase: HashSet<String>,
    live: Option<HashMap<String, Vec<String>>>,
    queue: HashMap<String, String>,
    bad: HashMap<String, String>,
    holds: HashMap<String, hold::Hold>,
}

impl<'a> Gate<'a> {
    pub fn new(w: &'a World, notes: &str, all: bool) -> Self {
        Gate {
            w,
            notes: notes.into(),
            e: Eval::new(w),
            all,
            board: None,
            unread: false,
            rs: HashMap::new(),
            nophase: HashSet::new(),
            live: None,
            queue: HashMap::new(),
            bad: HashMap::new(),
            holds: HashMap::new(),
        }
    }

    /// `--all`: every gate tag on the board's open rows, sorted, and the board kept for the gate.
    pub fn board_tags(&mut self) -> Result<Vec<String>, String> {
        let b = board::read(&self.notes, "", &[]).ok_or("gate --all: notes board --json failed")?;
        let mut tags: Vec<String> = board::open_rows(&b).flat_map(board::row_tags).collect();
        tags.sort();
        tags.dedup();
        self.nophase = board::nophase(&b);
        self.board = Some(b);
        Ok(tags)
    }

    /// The answer for each tag, in order, then the rows a held `hold/` tag grants (with `--all`).
    pub fn lines(&mut self, tags: &[String]) -> Vec<Line> {
        let tags: Vec<String> = tags
            .iter()
            .map(|t| t.strip_prefix('#').unwrap_or(t).to_string())
            .collect();
        self.prepare(&tags);
        let mut out = Vec::new();
        let mut held = Vec::new();
        for t in &tags {
            let Some(l) = self.line(t) else { continue };
            if t.starts_with("hold/") && l.state == "pending" {
                held.push(t.clone());
            }
            out.push(l);
        }
        if self.all {
            out.extend(self.grants(&held));
        }
        out
    }

    /// The hold of every hold tag in one evaluation, and the state of every `after/` row in one read.
    fn prepare(&mut self, tags: &[String]) {
        let (mut keys, w) = (Vec::new(), self.w);
        for t in tags.iter().filter(|t| !is_after(t)) {
            let options = |id: &str| asks::options_for(&w.asks, id);
            let Some(q) = tags::queue_tag(t, &options) else {
                continue;
            };
            match writers::check_tags(w, &q, None, "", true) {
                Ok(()) => keys.push((t.clone(), q.clone())),
                Err(m) => {
                    self.bad.insert(t.clone(), m);
                }
            }
            self.queue.insert(t.clone(), q);
        }
        for (t, q) in keys {
            let h = self.e.hold("", &q, "", "", false);
            self.holds.insert(t, h);
        }
        let ids: Vec<String> = tags
            .iter()
            .filter(|t| is_after(t))
            .map(|t| t[6..].to_string())
            .collect();
        if !ids.is_empty() {
            match board::rows_state(&self.notes, &ids) {
                Some(m) => self.rs = m,
                None => self.unread = true,
            }
        }
    }

    fn line(&mut self, t: &str) -> Option<Line> {
        if is_after(t) {
            return Some(self.after_line(t));
        }
        if let Some(q) = self.queue.get(t).cloned() {
            let mut l = self.hold_line(t);
            l.queue = q;
            return Some(l);
        }
        match self.outbox_line(t) {
            Some(l) => Some(l),
            None if self.all => None,
            None => Some(Line::new(t, "none", String::new())),
        }
    }

    fn hold_line(&self, t: &str) -> Line {
        if let Some(why) = self.bad.get(t) {
            return Line::new(t, "dead", why.clone());
        }
        let h = &self.holds[t];
        let state = match (h.why.is_empty(), h.dead) {
            (true, _) => "clear",
            (false, true) => "dead",
            (false, false) => "pending",
        };
        Line::new(t, state, h.why.replacen(':', " ", 1))
    }

    /// An `after/<row id>` gate: clear once that row closed done, dead once it was dropped or when no
    /// row has that id, pending while it is open or the board cannot be read. A dup-closed row reads
    /// as the row it was folded into.
    fn after_line(&mut self, t: &str) -> Line {
        let name = &t[6..];
        let (mut id, mut via) = (name.to_string(), String::new());
        let mut r = self.rs.get(&id).cloned().unwrap_or_default();
        for _ in 0..DUP_HOPS {
            let Some(next) = r.strip_prefix("dup:").filter(|n| !n.is_empty()) else {
                break;
            };
            let next = next.to_string();
            via += &format!(" (folded into {next})");
            r = self.rs.get(&next).cloned().unwrap_or_default();
            id = next;
        }
        let word = |s: &str| format!("after {name}{via}: {s}");
        match r.as_str() {
            s if s.starts_with("dup:") => Line::new(
                t,
                "dead",
                word(&format!(
                    "folded more than {DUP_HOPS} times; gate on the row that owns the work"
                )),
            ),
            "done" => Line::new(t, "clear", String::new()),
            "dropped" => Line::new(
                t,
                "dead",
                word("that row was dropped, so it never closes done; take the tag off the row"),
            ),
            "open" => self.open_row(t, &id, &via),
            _ if self.unread => Line::new(
                t,
                "pending",
                format!("after {name} (notes board --json failed)"),
            ),
            _ => Line::new(
                t,
                "dead",
                word(&format!(
                    "no board row has that id{}",
                    after_fix(self.w, &id)
                )),
            ),
        }
    }

    /// An open row whose item is live with an open PR is stacked, which clears the gate for a plan
    /// phase (it builds on that PR). With `--all`, only when every open row carrying the tag is a
    /// phase; one tag asked alone, when the add asking stacks. Any other row waits for the close.
    fn open_row(&mut self, t: &str, id: &str, via: &str) -> Line {
        let name = &t[6..];
        let (stk, slug) = self.stack_row(id);
        if stk.is_empty() {
            return Line::new(t, "pending", format!("after {name}{via} (open)"));
        }
        let stacks = if self.all {
            !self.nophase.contains(t)
        } else {
            self.w.add_stacks
        };
        if !stacks {
            let why = format!("after {name}{via} (open; its item's open PR {stk} is a base only for a plan phase that builds, not a check)");
            return Line::new(t, "pending", why);
        }
        let mut l = Line::new(t, "clear", format!("stacked on {stk}"));
        l.stack = slug;
        l
    }

    /// The open PR of the live item working that row, and its slug; both empty when none has one.
    fn stack_row(&mut self, id: &str) -> (String, String) {
        let dir = self.w.dir.clone();
        let live = self.live.get_or_insert_with(|| live_rows(&dir));
        for s in live.get(id).cloned().unwrap_or_default() {
            let pr = self.e.stack_pr(&s);
            if !pr.is_empty() {
                return (pr, s);
            }
        }
        (String::new(), String::new())
    }

    /// An `outbox/<slug>` gate: pending while a follow-up from that item waits in the outbox or an
    /// inbox, dead once none does. None for any other tag.
    fn outbox_line(&mut self, t: &str) -> Option<Line> {
        let slug = t.strip_prefix("outbox/").filter(|s| !s.is_empty())?;
        if self.board.is_none() {
            self.board = board::read(&self.notes, "", &[]);
        }
        let Some(b) = &self.board else {
            return Some(Line::new(
                t,
                "pending",
                format!("outbox {slug} (notes board --json failed)"),
            ));
        };
        if board::outbox_writers(b).contains(&slug.to_ascii_lowercase()) {
            let why = format!("outbox {slug} (a follow-up from {slug} waits in the outbox or an inbox for triage)");
            return Some(Line::new(t, "pending", why));
        }
        let why = format!("outbox {slug}: no line from {slug} waits any more; triage filed it and rewrites this gate to #after/<its row> (agent-queue outbox-filed), or it was dropped with no row; take the tag off the row");
        Some(Line::new(t, "dead", why))
    }

    /// For each held `hold/<res>` tag, a clear line naming the row for every open row carrying it
    /// that the hold grants by its row, epic or plan: one agent-hold check with every such row's
    /// names. The tag's own line stays pending, so every other row carrying it still waits.
    fn grants(&self, held: &[String]) -> Vec<Line> {
        let Some(b) = &self.board else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for t in held {
            let res = t.strip_prefix("hold/").unwrap_or(t);
            let rows = granted_rows(b, t);
            let all: Vec<&str> = rows
                .iter()
                .flat_map(|(_, n)| n.split_whitespace())
                .collect();
            let hit = granted(&self.w.hold_bin, res, &all);
            for (id, names) in &rows {
                let Some(n) = names.split_whitespace().find(|n| hit.contains(*n)) else {
                    continue;
                };
                let mut l = Line::new(t, "clear", format!("granted {n} by the {res} hold"));
                l.queue = self.queue.get(t).cloned().unwrap_or_default();
                l.row = id.clone();
                out.push(l);
            }
        }
        out
    }
}

/// The slugs of the running, waiting and review items working each row, by the row's id.
fn live_rows(dir: &Path) -> HashMap<String, Vec<String>> {
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    for st in ["running", "waiting", "review"] {
        for f in store::items_in(&dir.join(st)) {
            let f = f.display().to_string();
            let (slug, row) = (head(&f, "slug"), item_row(&f));
            let key = row.rsplit(':').next().unwrap_or("");
            if !slug.is_empty() && row.contains(':') && !key.is_empty() {
                m.entry(key.to_string()).or_default().push(slug);
            }
        }
    }
    m
}

/// Each open row carrying the tag, with the names a hold grant can give it.
fn granted_rows(b: &Value, tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for r in board::open_rows(b) {
        let tags = board::row_tags(r);
        if matches!(r.get("id"), None | Some(Value::Null)) || !tags.iter().any(|x| x == tag) {
            continue;
        }
        let of: Vec<String> = tags
            .iter()
            .filter(|x| x.starts_with("of/"))
            .map(|x| format!("#{x}"))
            .collect();
        let text = format!("{} {}", board::row_text(r), of.join(" "));
        let id = board::field(r, "id");
        let names = hold::grant_names(&id, &text, "");
        out.push((id, names));
    }
    out
}

/// The names `agent-hold check <res> --for <names>` says it granted.
fn granted(hold_bin: &str, res: &str, names: &[&str]) -> HashSet<String> {
    if names.is_empty() {
        return HashSet::new();
    }
    let mut args = vec!["check", res, "--no-caller", "--for"];
    args.extend(names);
    let (_, _, err) = hold::run_both(hold_bin, &args, &[]);
    err.lines()
        .filter_map(|l| {
            l.strip_prefix("granted: ")?
                .split_once(' ')?
                .1
                .strip_prefix("for ")
        })
        .flat_map(str::split_whitespace)
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_reads_as_text_and_as_json() {
        let mut l = Line::new("hold/x", "clear", "granted a by the x hold".into());
        l.row = "r1".into();
        assert_eq!(
            l.text(),
            "clear    hold/x (row r1): granted a by the x hold"
        );
        assert_eq!(
            l.json(),
            r#"{"tag":"hold/x","state":"clear","why":"granted a by the x hold","queue":"","stack":"","row":"r1"}"#
        );
        let n = Line::new("t", "none", String::new());
        assert_eq!((n.text().as_str(), n.blocks()), ("none     t", false));
        assert!(!n.json().contains("\"row\""));
    }

    #[test]
    fn a_tag_with_nothing_after_after_is_no_after_gate() {
        assert!(is_after("after/x") && !is_after("after/") && !is_after("outbox/x"));
    }
}
