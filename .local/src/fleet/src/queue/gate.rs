//! The gate verb: each board gate tag clear, pending (why, in the hold evaluator's words) or dead (it can
//! never clear: take it off the row, or settle what it names), and any other tag none. `after/<row>` and
//! `outbox/<slug>` are read from the board here; every other gate is a hold tag the evaluator answers
//! (`hold.rs`), asked once for all the tags of a call. One `notes board --json --id` read and one rbw
//! listing serve every tag; `--all` also reads the open board for its tags.

use super::board::{self, Board, DUP_HOPS, NOTES};
use super::hold::redgreen::Red;
use super::hold::{self, Eval, World};
use super::{asks, cli, owners, store, tags, writers};
use fleet_base::json::quote;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    Clear,
    Pending,
    Dead,
    None,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Clear => "clear",
            State::Pending => "pending",
            State::Dead => "dead",
            State::None => "none",
        }
    }
}

/// Why a row may not start yet for one gate tag in state `state` (a `State::word`), the clause
/// the walk joins (candidates.rs, through walkload gates): none for a clear
/// gate or a tag that is no gate, a dead one "never clears", any other "waits on" its why (the tag
/// when it has none). The one copy of that wording.
pub fn wait_clause(tag: &str, state: &str, why: &str) -> Option<String> {
    let is = |s: State| state == s.word();
    if is(State::Clear) || is(State::None) {
        None
    } else if is(State::Dead) {
        Some(format!("gate #{tag} never clears: {why}"))
    } else {
        Some(format!(
            "waits on {}",
            if why.is_empty() { tag } else { why }
        ))
    }
}

/// One line of the gate verb's answer.
#[derive(Debug, Clone)]
pub struct Line {
    pub tag: String,
    pub state: State,
    pub why: String,
    /// The queue hold tags the gate means, which promote puts on the row's item.
    pub queue: String,
    /// The row a grant is for.
    pub row: Option<String>,
}

impl Line {
    fn new(tag: &str, state: State, why: String) -> Line {
        Line {
            tag: tag.into(),
            state,
            why,
            queue: String::new(),
            row: None,
        }
    }

    /// `<state padded to 8> <tag>[ (row R)][: why]`.
    pub fn text(&self) -> String {
        let row = self
            .row
            .as_ref()
            .map_or(String::new(), |r| format!(" (row {r})"));
        let why = if self.why.is_empty() {
            String::new()
        } else {
            format!(": {}", self.why)
        };
        format!("{:<8} {}{row}{why}", self.state.word(), self.tag)
    }

    /// The `{tag, state, why, queue[, row]}` line `jq -c` printed.
    pub fn json(&self) -> String {
        let row = self
            .row
            .as_ref()
            .map_or(String::new(), |r| format!(",\"row\":{}", quote(r)));
        format!(
            "{{\"tag\":{},\"state\":{},\"why\":{},\"queue\":{}{row}}}",
            quote(&self.tag),
            quote(self.state.word()),
            quote(&self.why),
            quote(&self.queue)
        )
    }
}

/// The active item with that slug; none for no item. A slug in two active files is one item written
/// twice: no caller may read either copy as the item.
pub fn find_item(dir: &Path, slug: &str) -> Result<Option<PathBuf>, String> {
    let mut c = store::active_copies(dir, slug);
    match c.len() {
        0 | 1 => Ok(c.pop()),
        _ => Err(super::cli::twins(slug, &c)),
    }
}

/// The active item, else the latest finished one.
pub fn find_any(dir: &Path, slug: &str) -> Result<Option<PathBuf>, String> {
    Ok(find_item(dir, slug)?.or_else(|| store::latest_done(dir, slug)))
}

/// The PRs that are the item `slug`'s own work (owners.rs `own_refs`), after any the same `set`
/// writes (`set`), space-separated. A `pr/` gate on one waits for the item's own work to merge, so
/// it never releases (ar-4042).
pub fn own_prs(dir: &Path, slug: &str, set: &str) -> Result<String, String> {
    let mut refs = set.to_string();
    if let Some(f) = find_item(dir, slug)? {
        refs.push(' ');
        refs.push_str(&owners::own_refs(&f));
    }
    Ok(refs)
}

/// The first field of each line agent-hold's `classes` prints: the desk classes it knows.
fn desk_classes(w: &World) -> Vec<String> {
    hold::run(&w.hold_bin, &["classes"], &[])
        .1
        .lines()
        .map(|l| l.split('\t').next().unwrap_or("").to_string())
        .collect()
}

/// check_tags: the refusal of a hold tag the queue could not read, so a gate is never silently open or
/// shut. `slug` is the item whose tags they are, and `own_prs` its recorded PRs (a `pr/` tag on one
/// is refused). A board gate may name a decision sheet's line or project.
pub fn check_tags(
    w: &World,
    tags: &str,
    slug: Option<&str>,
    own_prs: &str,
    board_gate: bool,
) -> Result<(), String> {
    // gate: aq-check-tags
    if tags.trim().is_empty() {
        return Ok(());
    }
    let ctx = tags::Ctx {
        slug: slug.map(String::from),
        own_prs: own_prs
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|r| !r.is_empty())
            .map(String::from)
            .collect(),
        desk_classes: if tags.split(' ').any(|t| t.starts_with("desk:")) {
            desk_classes(w)
        } else {
            Vec::new()
        },
        board_gate,
    };
    let notes = agent_core::sheet_rows::notes_dir();
    let pending = |spec: &str| asks::pending(Some(&w.asks), &notes, spec);
    let options = |id: &str| cli::options_of(&w.asks, id);
    tags::check(
        tags,
        &ctx,
        &tags::Asks {
            pending: &pending,
            options: &options,
        },
    )
}

/// after_fix: "; <the gate it should be>" for an `after/` id no board row has, when the id says what
/// was meant: a date or a time is an `at/` gate, and an agent-ask's id (bare or as `ask-<id>`) an `ask/`
/// gate. Nothing otherwise (ar-4471, ar-5747).
pub fn after_fix(w: &World, id: &str) -> String {
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let b = id.as_bytes();
    if b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && digits(&id[..4], 4)
        && digits(&id[5..7], 2)
        && digits(&id[8..], 2)
    {
        return format!("; a date is an at gate: #at/{id}/HHMM");
    }
    if digits(id, 4) {
        return format!("; a time is an at gate: #at/{id}");
    }
    let mut prev = "";
    for a in [id, id.strip_prefix("ask-").unwrap_or(id)] {
        if a == prev {
            continue;
        }
        prev = a;
        if agent_core::asks::find(&w.asks, a).is_some() {
            return format!("; {a} is an agent-ask, its gate is #ask/{a}");
        }
    }
    String::new()
}

/// What a dead gate on a cancelled queue item says after its slug. A dispatch route reads it to take the gate off
/// (rowstate_contract.rs `lifts`); a failed item can be queued again, so its gate says that and stays.
pub(crate) const ITEM_CANCELLED: &str = ": that item closed cancelled, ";

/// `<tag>` without a leading `#`.
fn bare(t: &str) -> &str {
    crate::text::unprefix(t, '#')
}

/// The id of an `after/<id>` gate: a board row's, or the slug of a queue item.
fn after_id(t: &str) -> Option<&str> {
    t.strip_prefix("after/").filter(|i| !i.is_empty())
}

/// What `agent-hold check` said on stderr for these names: each `granted: <x> for <name>`'s name.
fn granted(w: &World, res: &str, names: &[&str]) -> BTreeSet<String> {
    let mut args = vec!["check", res, "--no-caller", "--for"];
    args.extend(names);
    let Ok(out) = fleet_base::output(
        Command::new(&w.hold_bin)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null()),
    ) else {
        return BTreeSet::new();
    };
    String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter_map(|l| l.strip_prefix("granted: "))
        .filter_map(|l| l.split_once(' ').map(|(_, r)| r))
        .filter_map(|r| r.strip_prefix("for "))
        .flat_map(str::split_whitespace)
        .map(String::from)
        .collect()
}

/// One evaluation of the gate verb: the board, the holds, the row states and the live items it reads
/// are each read once, however many tags ask.
pub struct Engine<'a> {
    w: &'a World,
    e: Eval<'a>,
    all: bool,
    board: Option<Board>,
    board_read: bool,
    qtags: HashMap<String, String>,
    bad: HashMap<String, String>,
    holds: HashMap<String, (String, bool)>,
    rows: HashMap<String, String>,
    /// The open rows among `rows`, whose text says whether they fix a red main.
    open: HashMap<String, board::Row>,
    unread: bool,
}

impl<'a> Engine<'a> {
    pub fn new(w: &'a World) -> Self {
        Engine {
            w,
            e: Eval::new(w),
            all: false,
            board: None,
            board_read: false,
            qtags: HashMap::new(),
            bad: HashMap::new(),
            holds: HashMap::new(),
            rows: HashMap::new(),
            open: HashMap::new(),
            unread: false,
        }
    }

    /// `--all`: the gate tags of the open board and of the rows held in Waiting, which a board that
    /// cannot be read fails.
    pub fn all(w: &'a World) -> Result<(Self, Vec<String>), String> {
        let mut g = Engine::new(w);
        g.all = true;
        g.board_read = true;
        g.board = board::read_live(NOTES, "");
        let b = g
            .board
            .as_ref()
            .ok_or("gate --all: notes board --json failed")?;
        let tags = board::open_tags(b);
        Ok((g, tags))
    }

    fn board(&mut self) -> Option<&Board> {
        if !self.board_read {
            self.board_read = true;
            self.board = board::read_live(NOTES, "");
        }
        self.board.as_ref()
    }

    /// The item gates of every hold gate among `tags`, each hold asked in one evaluation, and the state
    /// of every `after/` row in one board read (it finds a row wherever it sits: open in any version,
    /// closed, dropped or dup-closed, either lane, rolled into a version note).
    pub fn prepare(&mut self, tags: &[String]) {
        let options = |id: &str| cli::options_of(&self.w.asks, id);
        let mut keys = Vec::new();
        let mut checked = Vec::new();
        for t in tags.iter().map(|t| bare(t)) {
            if after_id(t).is_some() || self.qtags.contains_key(t) {
                continue;
            }
            let Some(q) = tags::item_gates(t, &options) else {
                if let Some(why) = tags::unread_at(t) {
                    self.qtags.insert(t.to_string(), String::new());
                    self.bad.insert(t.to_string(), why);
                }
                continue;
            };
            checked.push((t.to_string(), q.clone()));
            self.qtags.insert(t.to_string(), q);
        }
        for (t, q) in checked {
            match check_tags(self.w, &q, None, "", true) {
                Ok(()) => keys.push(t),
                Err(m) => {
                    self.bad.insert(t, m);
                }
            }
        }
        for t in keys {
            let h = self.e.hold("", &self.qtags[&t], "", "", false);
            let read = match self.dropped(&t).filter(|_| h.why.is_empty()) {
                Some(why) => (why, true),
                None => (h.why, h.dead),
            };
            self.holds.insert(t, read);
        }
        let mut ids: Vec<String> = tags
            .iter()
            .filter_map(|t| after_id(bare(t)))
            .filter(|i| !self.rows.contains_key(*i))
            .map(String::from)
            .collect();
        let of_items: Vec<String> = ids.iter().filter_map(|i| self.item_row(i)).collect();
        ids.extend(of_items);
        if !ids.is_empty() {
            let r = board::rows_state(NOTES, &ids);
            self.rows.extend(r.states);
            self.open.extend(r.open);
            self.unread |= r.unread;
        }
    }

    /// Why the `ask/` gate `t` never starts its row though its answer is one it names: that answer drops
    /// the row (asks::drops), which reap closes (reconcile.rs other_answer).
    /// Read off the board tag, never in asks::pending: an item's own `ask/<id>/<every option>` wakes the
    /// session that asked on any answer, a drop too, and a bare `ask/<id>` has that same queue tag.
    fn dropped(&self, t: &str) -> Option<String> {
        let id = super::gatetag::ask_id(t)?;
        let named = asks::answer_names(&self.w.asks, &id);
        asks::drops(t, &named)
            .then(|| format!("ask/{id} answered {}, which drops the row", named[0]))
    }

    /// The id of the row the queue item `slug` has, for a slug that is no row's id.
    fn item_row(&mut self, slug: &str) -> Option<String> {
        if writers::row_shaped(slug) {
            return None;
        }
        let row = hold::item_row(&self.e.item_of(slug)?.display().to_string());
        Some(writers::row_id(&row).to_string()).filter(|r| !r.is_empty())
    }

    /// An `after/<slug>` gate on a queue item with no row, which a return writes for what it waits on
    /// (writers.rs after_gates): the queue is that item's only record, so it reads as an `after:` on it
    /// does (Eval::after_status), but for one returned with its new row still on its way, in the outbox or
    /// filed and not linked yet: pending, or route would take the gate off and the row would start ahead of
    /// the work it waits on (ar-13420). None for no such item, and for one with a row, whose row answers.
    fn item_line(&mut self, slug: &str) -> Option<(State, String)> {
        let f = self.e.item_of(slug)?;
        let file = f.display().to_string();
        if !hold::item_row(&file).is_empty() {
            return None;
        }
        if store::state_of(&self.w.dir, &file) != "done" {
            let green = Red::of_item(&f).and_then(|r| self.e.green(&r));
            return Some(match green {
                Some(why) => (State::Clear, format!("after {slug} (open), but {why}")),
                None => (State::Pending, format!("after {slug} (open)")),
            });
        }
        let st = store::header(&f, "status").unwrap_or_default();
        if st == "cancelled" && store::field(&f, "end_reason") == "returned" {
            match self.board() {
                None => {
                    let why = format!("after {slug} (returned; notes board --json failed)");
                    return Some((State::Pending, why));
                }
                Some(b) if board::row_coming(b, slug) => {
                    let why = format!("after {slug} (returned; its row waits for triage)");
                    return Some((State::Pending, why));
                }
                Some(_) => {}
            }
        }
        Some(match st.as_str() {
            "ok" => (State::Clear, String::new()),
            "cancelled" => (
                State::Dead,
                format!("after {slug}{ITEM_CANCELLED}so it never closes ok; take the tag off the row"),
            ),
            _ => (
                State::Dead,
                format!("after {slug}: that item closed {st}; queue it again (agent-queue reopen {slug} --queue), or take the tag off the row"),
            ),
        })
    }

    /// An `after/<id>` gate: clear once that row closed done, dead once it was dropped or when no row
    /// or item has that id, pending while it is open or the board cannot be read; a dup-closed row reads
    /// as the row it was folded into, a queue item's slug as its row, or as the item when it has none
    /// (item_line). An open row that fixes a red main is clear, with why, once main passes the test it
    /// names (hold/redgreen.rs).
    fn after_line(&mut self, row: &str) -> (State, String) {
        let (mut id, mut via) = (row.to_string(), String::new());
        if !self.rows.contains_key(&id) {
            if let Some(own) = self.item_row(&id) {
                via = format!(" (its row {own})");
                id = own;
            }
        }
        let mut r = self.rows.get(&id).cloned().unwrap_or_default();
        for _ in 0..DUP_HOPS {
            let Some(to) = r.strip_prefix("dup:").filter(|d| !d.is_empty()) else {
                break;
            };
            via.push_str(&format!(" (folded into {to})"));
            id = to.to_string();
            r = self.rows.get(&id).cloned().unwrap_or_default();
        }
        let what = row;
        match r.as_str() {
            s if s.starts_with("dup:") => (
                State::Dead,
                format!("after {what}{via}: folded more than {DUP_HOPS} times; gate on the row that owns the work"),
            ),
            "done" => (State::Clear, String::new()),
            "dropped" => (
                State::Dead,
                format!("after {what}{via}: that row was dropped, so it never closes done; take the tag off the row"),
            ),
            // Open: pending whatever PR its item has open. A plan phase too waits for the row to close
            // done, never building on unmerged code (ar-10426; any other row, ar-4537).
            "open" => {
                let red = self.open.get(&id).and_then(Red::of_row);
                match red.and_then(|r| self.e.green(&r)) {
                    Some(why) => (State::Clear, format!("after {what}{via} (open), but {why}")),
                    None => (State::Pending, format!("after {what}{via} (open)")),
                }
            }
            _ if self.unread => (
                State::Pending,
                format!("after {what} (notes board --json failed)"),
            ),
            _ => self.item_line(&id).unwrap_or_else(|| {
                let fix = after_fix(self.w, &id);
                let why = format!("after {what}{via}: no board row has that id{fix}");
                (State::Dead, why)
            }),
        }
    }

    /// The gate `after/<id>`: its state and why.
    pub(crate) fn row_state(w: &'a World, id: &str) -> (State, String) {
        let mut g = Engine::new(w);
        g.prepare(&[format!("after/{id}")]);
        g.after_line(id)
    }

    /// row_state of each of these rows, in one board read.
    pub(crate) fn row_states(w: &'a World, mut ids: Vec<String>) -> Vec<(String, (State, String))> {
        let mut g = Engine::new(w);
        g.prepare(
            &ids.iter()
                .map(|id| format!("after/{id}"))
                .collect::<Vec<_>>(),
        );
        ids.drain(..)
            .map(|id| {
                let line = g.after_line(&id);
                (id, line)
            })
            .collect()
    }

    /// An `outbox/<slug>` gate: pending while a follow-up from that item waits in the outbox or an inbox.
    fn outbox_line(&mut self, t: &str) -> Option<(State, String)> {
        let slug = t.strip_prefix("outbox/").filter(|s| !s.is_empty())?;
        Some(match self.board() {
            None => (State::Pending, format!("outbox {slug} (notes board --json failed)")),
            Some(b) if board::outbox_writers(b).contains(&slug.to_ascii_lowercase()) => (
                State::Pending,
                format!("outbox {slug} (a follow-up from {slug} waits in the outbox or an inbox for triage)"),
            ),
            Some(_) => (
                State::Dead,
                format!("outbox {slug}: no line from {slug} waits any more; triage filed it and rewrites this gate to #after/<its row> (agent-queue outbox-filed), or it was dropped with no row; take the tag off the row"),
            ),
        })
    }

    /// The line for one tag; none for a tag that is no gate when `--all` asks.
    pub fn line(&mut self, tag: &str) -> Option<Line> {
        let t = bare(tag);
        if let Some(id) = after_id(t) {
            let (state, why) = self.after_line(id);
            return Some(Line::new(t, state, why));
        }
        if let Some(q) = self.qtags.get(t).cloned() {
            let (state, why) = match (self.bad.get(t), self.holds.get(t)) {
                (Some(m), _) => (State::Dead, m.clone()),
                (None, Some((why, dead))) => {
                    let state = if why.is_empty() {
                        State::Clear
                    } else if *dead {
                        State::Dead
                    } else {
                        State::Pending
                    };
                    // The reason leads with its tag (`hold/gpu (by x)`), read as words: `hold gpu (by x)`.
                    let why = match why.split_once('/') {
                        Some((k, rest)) if !k.contains(' ') => format!("{k} {rest}"),
                        _ => why.clone(),
                    };
                    (state, why)
                }
                (None, None) => (State::Clear, String::new()),
            };
            let mut l = Line::new(t, state, why);
            l.queue = q;
            return Some(l);
        }
        match self.outbox_line(t) {
            Some((state, why)) => Some(Line::new(t, state, why)),
            None if self.all => None,
            None => Some(Line::new(t, State::None, String::new())),
        }
    }

    /// A clear line naming the row, for each open row (Waiting's included) carrying a held `hold/<res>` tag that the hold
    /// grants by its row, epic or plan (hold::grant_names): one agent-hold check --for a tag with
    /// every such row's names. The tag's own line stays pending, so every other row carrying it still
    /// waits (2026-11-24, ar-5235).
    pub fn grants(&mut self, held: &[String]) -> Vec<Line> {
        let mut out = Vec::new();
        let Some(b) = self.board.as_ref() else {
            return out;
        };
        let options = |id: &str| cli::options_of(&self.w.asks, id);
        for t in held {
            let mut names: Vec<(&str, String)> = b
                .rows
                .iter()
                .chain(&b.waiting)
                .filter(|r| r.open() && r.tags.contains(t))
                .filter_map(|r| {
                    let id = r.id.as_deref().filter(|i| !i.is_empty())?;
                    Some((id, row_grant_names(id, &r.brief, &r.tags)))
                })
                .collect();
            let mut seen = BTreeSet::new();
            names.retain(|(id, _)| seen.insert(*id));
            let all: Vec<&str> = names
                .iter()
                .flat_map(|(_, n)| n.split_whitespace())
                .collect();
            if all.is_empty() {
                continue;
            }
            let res = t.strip_prefix("hold/").unwrap_or(t);
            let hit = granted(self.w, res, &all);
            let q = tags::item_gates(t, &options).unwrap_or_default();
            for (id, ns) in &names {
                let Some(n) = ns.split_whitespace().find(|n| hit.contains(*n)) else {
                    continue;
                };
                let mut l = Line::new(t, State::Clear, format!("granted {n} by the {res} hold"));
                l.queue = q.clone();
                l.row = Some((*id).to_string());
                out.push(l);
            }
        }
        out
    }

    /// A `hold/<res>` gate whose hold grants one of a row's grant `names` (hold::hold_pending, which
    /// answers nothing once the hold grants a name).
    fn grants_row(&self, tag: &str, names: &str) -> bool {
        let res = tag.strip_prefix("hold/").filter(|r| !r.is_empty());
        res.is_some_and(|r| self.e.hold_pending(r, names).is_empty())
    }
}

/// The names an agent-hold grant can give a board row (hold::grant_names): its id, each epic its
/// `#of/` tags name, and the plan its brief names.
fn row_grant_names(id: &str, brief: &str, tags: &[String]) -> String {
    let of: Vec<String> = tags
        .iter()
        .filter(|g| g.starts_with("of/"))
        .map(|g| format!("#{g}"))
        .collect();
    hold::grant_names(id, &format!("{brief} {}", of.join(" ")), "")
}

/// The row keys (the part after the last `:`) of every row starting an item file starts: each one its
/// `takes:` names, and its own row (hold::item_row), which a plan phase item names with no `takes:`
/// (ar-11125).
pub fn taken_keys(f: &str) -> Vec<String> {
    let (takes, row) = (hold::head(f, "takes"), hold::item_row(f));
    takes
        .split_whitespace()
        .chain([row.as_str()])
        .filter_map(|t| t.rsplit(':').next().filter(|k| !k.is_empty()))
        .map(String::from)
        .collect()
}

/// taken_keys of every queued item in the queue `dir`.
pub(super) fn queued_keys(dir: &Path) -> Vec<String> {
    store::items_in(&dir.join("queued"))
        .iter()
        .flat_map(|f| taken_keys(&f.display().to_string()))
        .collect()
}

/// The gates of the board rows queued items take, their own rows among them (ar-10219, ar-11125).
/// Starting an item starts each row it takes, so it waits while one of those rows carries a gate that is not clear, as promote holds the row
/// itself; a plan phase item that takes a row never went through promote. One `notes board --json
/// --id` read serves every row the queued items take; a board that cannot be read keeps them waiting,
/// as it keeps promote from starting a row.
pub struct Taken<'a> {
    g: Engine<'a>,
    /// Each row asked for: its tags and grant names when open, empty when it is closed or no board
    /// row has that id, None when the board could not be read.
    rows: HashMap<String, Option<TakenRow>>,
    /// A board read made before any row was asked for (of_read), taken in on the first ask.
    ahead: Option<BoardRead>,
}

/// The row keys a board read asked for and its board, none when it failed.
pub(super) type BoardRead = (Vec<String>, Option<Board>);

#[derive(Default)]
struct TakenRow {
    tags: Vec<String>,
    names: String,
}

impl<'a> Taken<'a> {
    fn empty(w: &'a World) -> Self {
        Taken {
            g: Engine::new(w),
            rows: HashMap::new(),
            ahead: None,
        }
    }

    /// Reads the rows every queued item takes (taken_keys), in one board read.
    pub fn new(w: &'a World) -> Self {
        let mut t = Taken::empty(w);
        t.read(&queued_keys(&w.dir));
        t
    }

    /// The rows of a read already made. Their gates are prepared only once an item asks.
    pub(super) fn of_read(w: &'a World, read: BoardRead) -> Self {
        Taken {
            ahead: Some(read),
            ..Taken::empty(w)
        }
    }

    /// The PRs the gates of a read made ahead wait on: those of its asked rows that are open.
    pub(super) fn ahead_prs(&self) -> Vec<String> {
        let Some((asked, Some(b))) = &self.ahead else {
            return Vec::new();
        };
        b.rows
            .iter()
            .filter(|r| r.open() && r.id.as_ref().is_some_and(|id| asked.contains(id)))
            .flat_map(|r| &r.tags)
            .filter_map(|t| hold::gate_pr(bare(t)))
            .collect()
    }

    /// Reads each row of `keys` not asked for yet; a row whose read failed is not asked again.
    fn read(&mut self, keys: &[String]) {
        if let Some((asked, b)) = self.ahead.take() {
            self.fill(&asked, b.as_ref());
        }
        let miss: Vec<String> = keys
            .iter()
            .filter(|k| !self.rows.contains_key(*k))
            .cloned()
            .collect();
        if miss.is_empty() {
            return;
        }
        self.fill(&miss, board::read_ids(NOTES, "", &miss).as_ref());
    }

    /// Records what the read `b` says of each row of `keys`, and prepares their gates.
    fn fill(&mut self, keys: &[String], b: Option<&Board>) {
        for k in keys {
            self.rows.insert(k.clone(), b.map(|_| TakenRow::default()));
        }
        let Some(b) = b else { return };
        let mut tags = Vec::new();
        for r in b.rows.iter().filter(|r| r.open()) {
            let Some(id) = r.id.as_deref() else { continue };
            if let Some(Some(v)) = self.rows.get_mut(id) {
                v.tags.clone_from(&r.tags);
                v.names = row_grant_names(id, &r.brief, &r.tags);
                tags.extend(r.tags.iter().cloned());
            }
        }
        self.g.prepare(&tags);
    }

    /// Why an item taking the rows `keys` waits, and whether it never clears (a dead gate wins): none
    /// when each row is closed, gone or carries no gate that holds. An `after/` gate naming another row
    /// the item takes, or the one it runs on, is the item's own work, so it does not hold it, nor does one
    /// naming a row of `reviewed`, the work a review item starts ahead of (Eval::reviewed_rows), and a held
    /// `hold/<res>` gate the hold grants to the row (its id, epic or plan, as `gate --all` reads it for
    /// promote) is clear.
    pub fn wait(&mut self, keys: &[String], reviewed: &[String]) -> Option<(String, bool)> {
        self.read(keys);
        let mut pending = None;
        for k in keys {
            let own = |t: &str| {
                after_id(t).is_some_and(|id| keys.iter().chain(reviewed).any(|x| x == id))
            };
            let Some(lines) = self.held(k, &own) else {
                pending.get_or_insert_with(|| {
                    format!("takes {k}, whose gates cannot be read (notes board --json failed)")
                });
                continue;
            };
            for l in lines {
                let dead = l.state == State::Dead;
                let verb = if dead { "never clears" } else { "waits" };
                let why = format!("takes {k}, whose gate #{} {verb}: {}", l.tag, l.why);
                if dead {
                    return Some((why, true));
                }
                pending.get_or_insert(why);
            }
        }
        pending.map(|why| (why, false))
    }

    /// The gates of the row `k` that are not clear, in its tag order, past the tags `skip` names: a
    /// held `hold/<res>` the hold grants the row is clear. None when its tags could not be read.
    pub fn held(&mut self, k: &str, skip: &dyn Fn(&str) -> bool) -> Option<Vec<Line>> {
        let Taken { g, rows, .. } = self;
        let row = rows.get(k)?.as_ref()?;
        let mut out = Vec::new();
        for t in row.tags.iter().filter(|t| !skip(bare(t))) {
            let Some(l) = g.line(t) else { continue };
            match l.state {
                State::Clear | State::None => {}
                State::Pending if g.grants_row(&l.tag, &row.names) => {}
                State::Pending | State::Dead => out.push(l),
            }
        }
        Some(out)
    }

    /// A Taken over board rows already read (the Waiting rows, the Tasks rows): each open row with an
    /// id, its gates prepared in one evaluation. `states` seeds `after/` row states, so a test reads
    /// no board.
    pub fn of_rows(w: &'a World, rows: &[&board::Row], states: &[(&str, &str)]) -> Self {
        let mut t = Taken::empty(w);
        for (k, v) in states {
            t.g.rows.insert((*k).into(), (*v).into());
        }
        let mut tags = Vec::new();
        for r in rows.iter().filter(|r| r.open()) {
            let Some(id) = r.id.as_deref().filter(|i| !i.is_empty()) else {
                continue;
            };
            let names = row_grant_names(id, &r.brief, &r.tags);
            let v = TakenRow {
                tags: r.tags.clone(),
                names,
            };
            t.rows.insert(id.into(), Some(v));
            tags.extend(r.tags.iter().cloned());
        }
        t.g.prepare(&tags);
        t
    }

    /// Whether an `after/` row's state could not be read, so its gate reads pending for that alone.
    pub fn unread(&self) -> bool {
        self.g.unread
    }

    /// A Taken that has read these rows (key, the open row's tags, None for a failed read) and whose
    /// `after/` rows are in these states, so a test reads no board.
    #[cfg(test)]
    pub fn with_rows(
        w: &'a World,
        rows: &[(&str, Option<&[&str]>)],
        states: &[(&str, &str)],
    ) -> Self {
        let mut t = Taken::empty(w);
        for (k, tags) in rows {
            let v = tags.map(|v| {
                let tags: Vec<String> = v.iter().map(|s| s.to_string()).collect();
                let names = row_grant_names(k, "", &tags);
                TakenRow { tags, names }
            });
            t.rows.insert((*k).into(), v);
        }
        for (k, v) in states {
            t.g.rows.insert((*k).into(), (*v).into());
        }
        t
    }
}

/// The gate verb's answer for `tags` (with `--all`, every gate tag of the open board's rows too) and
/// its exit: 0 when every gate is clear, else 3.
pub fn verb(w: &World, all: bool, tags: &[String]) -> Result<(Vec<Line>, i32), String> {
    let (mut g, tags) = if all {
        let (g, open) = Engine::all(w)?;
        let mut t = tags.to_vec();
        t.extend(open);
        (g, t)
    } else {
        (Engine::new(w), tags.to_vec())
    };
    g.prepare(&tags);
    let mut out = Vec::new();
    let (mut rc, mut held) = (0, Vec::new());
    for t in &tags {
        let Some(l) = g.line(t) else { continue };
        if matches!(l.state, State::Pending | State::Dead) {
            rc = 3;
        }
        if l.state == State::Pending && l.tag.starts_with("hold/") && l.tag.len() > 5 {
            held.push(l.tag.clone());
        }
        out.push(l);
    }
    if all && !held.is_empty() {
        out.extend(g.grants(&held));
    }
    Ok((out, rc))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wait_clause_reads_as_gate_wait_said_it() {
        // gate_wait's words: dead "gate #T never clears: WHY",
        // any other state "waits on WHY", the tag for a gate with no why.
        assert_eq!(
            wait_clause("after/ar-5", "dead", "after ar-5: that row was dropped").as_deref(),
            Some("gate #after/ar-5 never clears: after ar-5: that row was dropped")
        );
        assert_eq!(
            wait_clause("after/ar-5", "dead", "").as_deref(),
            Some("gate #after/ar-5 never clears: ")
        );
        assert_eq!(
            wait_clause("ask/a1", "pending", "ask a1 (pending)").as_deref(),
            Some("waits on ask a1 (pending)")
        );
        assert_eq!(
            wait_clause("hold/gpu", "pending", "").as_deref(),
            Some("waits on hold/gpu")
        );
        // NEGATIVE CONTROL: a clear gate and a tag that is no gate say nothing
        assert_eq!(wait_clause("after/ar-5", "clear", "x"), None);
        assert_eq!(wait_clause("prio/high", "none", ""), None);
    }

    #[test]
    fn a_line_prints_as_the_bash_verb_did() {
        let mut l = Line::new("after/ar-1", State::Pending, "after ar-1 (open)".into());
        assert_eq!(l.text(), "pending  after/ar-1: after ar-1 (open)");
        assert_eq!(
            l.json(),
            r#"{"tag":"after/ar-1","state":"pending","why":"after ar-1 (open)","queue":""}"#
        );
        l = Line::new("hold/x", State::Clear, String::new());
        l.row = Some("r-2".into());
        l.queue = "hold/x".into();
        assert_eq!(l.text(), "clear    hold/x (row r-2)");
        assert!(l.json().ends_with(r#""queue":"hold/x","row":"r-2"}"#));
        assert_eq!(
            Line::new("zz", State::None, String::new()).text(),
            "none     zz"
        );
    }

    #[test]
    fn an_after_row_reads_through_its_folds_and_names_what_it_found() {
        use crate::queue::writers::fixture::{item, world};
        let s = fleet_base::test_util::Scratch::new("gate-after");
        let w = world(&s);
        item(&w, "running", "z", "row: ar:ar-4\nopen_pr: o/r#1\n");
        let mut g = Engine::new(&w);
        for (k, v) in [
            ("a", "done"),
            ("b", "dropped"),
            ("c", "open"),
            ("d", "dup:a"),
            ("e", "dup:e"),
            ("ar-4", "open"),
        ] {
            g.rows.insert(k.into(), v.into());
        }
        let line = |g: &mut Engine, t: &str| {
            let l = g.line(t).unwrap();
            (l.state.word(), l.why)
        };
        assert_eq!(line(&mut g, "after/a"), ("clear", String::new()));
        assert_eq!(line(&mut g, "#after/d").0, "clear");
        assert_eq!(line(&mut g, "after/d").1, "");
        assert_eq!(
            line(&mut g, "after/b").1,
            "after b: that row was dropped, so it never closes done; take the tag off the row"
        );
        assert_eq!(
            line(&mut g, "after/c"),
            ("pending", "after c (open)".into())
        );
        let e = line(&mut g, "after/e");
        assert_eq!(e.0, "dead");
        assert!(e.1.contains("folded more than 4 times"), "{}", e.1);
        assert_eq!(
            line(&mut g, "after/zz").1,
            "after zz: no board row has that id"
        );
        g.unread = true;
        assert_eq!(
            line(&mut g, "after/zz"),
            ("pending", "after zz (notes board --json failed)".into())
        );
        // An open row whose item is live with an open PR stays pending for every asker, a plan
        // phase's --all pass too: it waits for the row to close done (ar-10426).
        let open = ("pending", "after ar-4 (open)".to_string());
        assert_eq!(line(&mut g, "after/ar-4"), open);
        assert_eq!(g.line("outbox/").unwrap().state.word(), "none");
        g.all = true;
        assert_eq!(line(&mut g, "after/ar-4"), open);
    }

    /// ar-12084: a row whose work waits on an item with no row had no gate to wait by, so the item sat queued.
    #[test]
    fn an_after_on_an_items_slug_reads_its_row_or_the_item_when_it_has_none() {
        use crate::queue::writers::fixture::{done, item, world};
        let s = fleet_base::test_util::Scratch::new("gate-after-item");
        let w = world(&s);
        item(&w, "running", "live", "");
        item(&w, "running", "rowed", "row: ar:ar-4\n");
        // returned to a row the return filed it (file_row writes row: on the closed item)
        done(&w, "moved", "cancelled", "row: ar:ar-5\n");
        done(&w, "landed", "ok", "");
        done(&w, "stopped", "cancelled", "");
        done(&w, "broke", "failed", "");
        // closed once, then queued again: the live copy answers
        done(&w, "again", "failed", "");
        item(&w, "queued", "again", "");
        // a row's id wins over an item of that slug
        item(&w, "running", "ar-6", "");
        let mut g = Engine::new(&w);
        for (k, v) in [("ar-4", "open"), ("ar-5", "done"), ("ar-6", "done")] {
            g.rows.insert(k.into(), v.into());
        }
        let mut line = |id: &str| {
            let l = g.line(&format!("after/{id}")).unwrap();
            (l.state.word(), l.why)
        };
        let open = |why: &str| ("pending", why.to_string());
        assert_eq!(line("live"), open("after live (open)"));
        assert_eq!(line("again"), open("after again (open)"));
        assert_eq!(line("rowed"), open("after rowed (its row ar-4) (open)"));
        for met in ["moved", "landed", "ar-6"] {
            assert_eq!(line(met), ("clear", String::new()), "{met}");
        }
        // only the cancelled one's words take the gate off: the failed one can run again
        for (slug, lifts) in [("stopped", true), ("broke", false)] {
            let (state, why) = line(slug);
            assert_eq!(
                (state, why.contains(ITEM_CANCELLED)),
                ("dead", lifts),
                "{why}"
            );
        }
        assert_eq!(
            line("none-such").1,
            "after none-such: no board row has that id"
        );
    }

    #[test]
    fn an_after_on_a_returned_item_is_pending_until_its_row_is_linked_or_its_line_dropped() {
        use crate::queue::writers::fixture::{done, world};
        let s = fleet_base::test_util::Scratch::new("gate-after-returned");
        let w = world(&s);
        for slug in ["lined", "filed", "gone"] {
            done(&w, slug, "cancelled", "end_reason: returned\n");
        }
        let read = |b: Option<Board>, slug: &str| {
            let mut g = Engine::new(&w);
            (g.board_read, g.board) = (true, b);
            let l = g.line(&format!("after/{slug}")).unwrap();
            (l.state.word(), l.why.contains(ITEM_CANCELLED))
        };
        let feed = || {
            board::parse(
                r#"{"rows":[{"id":"ar-1","state":"open","details":["item: filed"]}],
                    "inbox":{"lines":[{"raw":"- [ ] x","item":"lined"}]}}"#,
            )
        };
        assert_eq!(read(feed(), "lined"), ("pending", false));
        assert_eq!(read(feed(), "filed"), ("pending", false));
        assert_eq!(read(None, "lined"), ("pending", false));
        // NEGATIVE CONTROL: triage dropped its line, so no row ever comes and route may take the gate off.
        assert_eq!(read(feed(), "gone"), ("dead", true));
    }

    // ar-11365: a landing waited 20 hours on an open row whose red test another PR had fixed.
    #[test]
    fn an_open_row_whose_red_test_passes_on_main_again_is_clear_and_says_why() {
        use crate::queue::writers::fixture::{script, world};
        let s = fleet_base::test_util::Scratch::new("gate-red");
        let mut w = world(&s);
        w.cases = script(
            &s.0.join("bin/hub-cases"),
            "case \"$*\" in *fixed.bats*) echo 'fixed.bats passes on main since run 9 (5e0ca856)';; *) exit 1;; esac",
        );
        let mut g = Engine::new(&w);
        for (id, title) in [
            ("a", "fix(tests): fixed.bats fails #why/red-main"),
            ("b", "fix(tests): still.bats fails #why/red-main"),
            ("c", "fix(tests): fixed.bats is slow #why/ci-time"),
        ] {
            g.rows.insert(id.into(), "open".into());
            let row = board::Row {
                title: title.into(),
                brief: title.into(),
                project: "runtime".into(),
                filed: "2026-12-21".into(),
                ..board::Row::default()
            };
            g.open.insert(id.into(), row);
        }
        g.rows.insert("d".into(), "dup:a".into());
        let mut line = |t: &str| {
            let l = g.line(t).unwrap();
            (l.state.word(), l.why)
        };
        let why = "(open), but fixed.bats passes on main since run 9 (5e0ca856)";
        assert_eq!(line("after/a"), ("clear", format!("after a {why}")));
        let d = line("after/d");
        assert_eq!(d.0, "clear");
        assert!(d.1.ends_with(why), "{}", d.1);
        assert_eq!(line("after/b"), ("pending", "after b (open)".into()));
        assert_eq!(line("after/c"), ("pending", "after c (open)".into()));
    }

    // ar-10219: a plan phase item that took ar-10166 started past its open #after/ar-10159.
    #[test]
    fn a_taken_row_holds_its_item_on_each_gate_that_is_not_clear() {
        use crate::queue::writers::fixture::world;
        let s = fleet_base::test_util::Scratch::new("gate-taken");
        let w = world(&s);
        let mut t = Taken::with_rows(
            &w,
            &[
                ("ar-1", Some(&["of/ar-9", "size/s", "after/ar-2"])),
                ("ar-2", Some(&[])),
                ("ar-3", Some(&["of/ar-9", "why/runtime-fault"])),
                ("ar-4", Some(&["after/ar-5"])),
                ("ar-6", Some(&["after/ar-1"])),
                ("ar-7", Some(&[])),
                ("ar-8", None),
            ],
            &[("ar-2", "open"), ("ar-5", "dropped")],
        );
        let keys = |k: &[&str]| k.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            t.wait(&keys(&["ar-1"]), &[]),
            Some((
                "takes ar-1, whose gate #after/ar-2 waits: after ar-2 (open)".into(),
                false
            ))
        );
        // No gate among its tags, a closed or missing row, and an after/ on a row the item also takes.
        assert_eq!(t.wait(&keys(&["ar-3"]), &[]), None);
        assert_eq!(t.wait(&keys(&["ar-7"]), &[]), None);
        assert_eq!(t.wait(&keys(&["ar-6", "ar-1", "ar-2"]), &[]), None);
        let (why, dead) = t.wait(&keys(&["ar-3", "ar-4"]), &[]).unwrap();
        assert!(dead, "{why}");
        assert!(
            why.starts_with(
                "takes ar-4, whose gate #after/ar-5 never clears: after ar-5: that row was dropped"
            ),
            "{why}"
        );
        // A row the board could not be read for waits.
        assert_eq!(
            t.wait(&keys(&["ar-8"]), &[]),
            Some((
                "takes ar-8, whose gates cannot be read (notes board --json failed)".into(),
                false
            ))
        );
    }

    #[test]
    fn a_gate_answered_with_the_drop_it_names_is_dead_and_holds_an_item_taking_its_row() {
        use crate::queue::writers::fixture::world;
        let s = fleet_base::test_util::Scratch::new("gate-dropped");
        let w = world(&s);
        for (id, answer) in [("Dr1", "drop"), ("Mv1", "move")] {
            fleet_base::test_util::write(
                &w.asks.join(format!("game/{id}.md")),
                &format!("id: {id}\nstatus: answered\nanswered_by: human\noptions: drop|move\nanswer: {answer}\n"),
            );
        }
        let tags = ["ask/Dr1/drop/move", "ask/Dr1", "ask/Mv1/drop/move"].map(String::from);
        let mut g = Engine::new(&w);
        g.prepare(&tags);
        let l = g.line("#ask/Dr1/drop/move").unwrap();
        assert!(l.state == State::Dead, "{}", l.why);
        assert_eq!(l.why, "ask Dr1 answered drop, which drops the row");
        // NEGATIVE CONTROLS: a bare gate clears on any answer, and another option starts the row.
        for t in ["ask/Dr1", "ask/Mv1/drop/move"] {
            let l = g.line(t).unwrap();
            assert!(l.state == State::Clear, "{t}: {}", l.why);
        }
        let mut t = Taken::with_rows(&w, &[("ar-1", Some(&["ask/Dr1/drop/move"]))], &[]);
        t.g.prepare(&tags);
        let (why, dead) = t.wait(&["ar-1".to_string()], &[]).unwrap();
        assert!(dead, "{why}");
    }

    // A held hold/ gate waits, unless the hold grants it to the row's epic, as promote reads it.
    #[test]
    fn a_read_made_ahead_answers_for_its_rows() {
        use crate::queue::writers::fixture::world;
        let s = fleet_base::test_util::Scratch::new("gate-ahead");
        let w = world(&s);
        let keys = |k: &[&str]| k.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let b = board::parse(
            r#"{"rows":[{"id":"ar-1","state":"open","tags":["at/2099-01-02/0900"]},
                {"id":"ar-2","state":"open","tags":[]}]}"#,
        );
        let mut t = Taken::of_read(&w, (keys(&["ar-1", "ar-2", "ar-3"]), b));
        let (why, dead) = t.wait(&keys(&["ar-1"]), &[]).unwrap();
        assert!(!dead, "{why}");
        assert!(
            why.starts_with("takes ar-1, whose gate #at/2099-01-02/0900 waits"),
            "{why}"
        );
        // No gate, and a row the board does not have: neither is asked for again.
        assert_eq!(t.wait(&keys(&["ar-2", "ar-3"]), &[]), None);
        // A failed read keeps its rows waiting.
        let mut t = Taken::of_read(&w, (keys(&["ar-1"]), None));
        let (why, _) = t.wait(&keys(&["ar-1"]), &[]).unwrap();
        assert!(why.contains("cannot be read"), "{why}");
    }

    #[test]
    fn a_taken_rows_hold_gate_clears_when_the_hold_grants_it_to_the_row() {
        use crate::queue::writers::fixture::script;
        use crate::queue::writers::fixture::world;
        let s = fleet_base::test_util::Scratch::new("gate-taken-grant");
        let mut w = world(&s);
        // gpu is held by plan-x, which grants it to epic ar-9.
        w.hold_bin = script(
            &s.0.join("bin/agent-hold2"),
            r#"case $1 in check) for a; do [ "$a" = ar-9 ] && exit 0; done; echo "held: gpu by plan-x"; exit 1;; esac"#,
        );
        let mut t = Taken::with_rows(
            &w,
            &[
                ("ar-10", Some(&["of/ar-9", "hold/gpu"])),
                ("ar-11", Some(&["hold/gpu"])),
            ],
            &[],
        );
        t.g.qtags.insert("hold/gpu".into(), "hold/gpu".into());
        let held = ("hold/gpu (by plan-x)".to_string(), false);
        t.g.holds.insert("hold/gpu".into(), held);
        assert_eq!(t.wait(&["ar-10".to_string()], &[]), None);
        assert_eq!(
            t.wait(&["ar-11".to_string()], &[]),
            Some((
                "takes ar-11, whose gate #hold/gpu waits: hold gpu (by plan-x)".into(),
                false
            ))
        );
    }

    #[test]
    fn a_grant_reads_every_name_agent_hold_answers_for() {
        use crate::queue::writers::fixture::{script, world};
        let s = fleet_base::test_util::Scratch::new("gate-granted");
        let mut w = world(&s);
        w.hold_bin = script(
            &s.0.join("bin/agent-hold2"),
            r#"echo "granted: $2 for ar-1 plan-x" >&2; exit 1"#,
        );
        let got = granted(&w, "critical", &["ar-1", "ar-2", "plan-x"]);
        assert_eq!(got.into_iter().collect::<Vec<_>>(), ["ar-1", "plan-x"]);
    }
}
