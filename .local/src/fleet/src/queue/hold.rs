//! hold_for: whether a queued item may start yet, and why not. An `after:` slug still live or closed
//! other than ok, an `after:` board row not closed done, another item at work on a board row it works, a
//! validate item's reviewed PR, a time, a PR, a night set, an ask, an agent-hold resource and its desk
//! turn, an rbw entry. One evaluator answers the listing, dispatch, a hand start and the gate verb
//! (`agent-queue store hold-for`); every answer an external program gives is asked once per call, so
//! a listing of every queued item reads agent-hold, the presence, rbw and each PR once.
//!
//! The forge read (so_pr_view) and the rbw host hop (fleet_host_run) are shared bash: this runs
//! agent-queue's own `glue` verb for them (glue.rs), as one program, until the forge client is ported (P43).

use super::admit::pr_list;
use super::{asks, gate, owners, store, tags, writers};
use crate::clock;
use std::collections::HashMap;
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod prcache;
pub(super) mod redgreen;

/// after_status of a board row that was dropped or is gone; no item closes with this status.
pub(super) const ROW_DROPPED: &str = "dropped"; // mechanism: a word of the after_status contract

/// What a hold reads beyond the queue: each program and setting the front passes (`cli::HOLD_WORLD`).
pub struct World {
    pub dir: PathBuf,
    pub asks: PathBuf,
    /// agent-hold: `check`, `grants`, `classes`.
    pub hold_bin: String,
    /// fleet-presence: its first word is `away` while the human is.
    pub presence: String,
    /// schedules-sync: `pending <repo> [--day <day>]`.
    pub schedules: String,
    /// hub-cases: `main-green`, whether main passes a test again (redgreen.rs).
    pub cases: String,
    pub pr_cache: PathBuf,
    pub pr_ttl: i64,
    pub desk_start_min: i64,
    /// The priority words in rank order (priority.sh PRIO_WORDS).
    pub prio_words: Vec<String>,
    /// AGENT_QUEUE_NOW: `HH:MM` (today) or `YYYY-MM-DDTHH:MM`, local; none reads the wall clock.
    pub now: Option<String>,
    /// agent-queue itself, whose `glue` verb reads a PR's state and rbw.
    pub glue: String,
    /// A page read (`list --cached`): the glue answers a PR from the open-PR list it has (AQ_PR_STALE_OK).
    pub stale_pr: bool,
}

/// hold_for's answer: why the item waits (empty: it may start), whether that wait can never
/// release, `<author>=<PR>` for a validate item that starts stacked on the PR it reviews, and why a
/// wait on open work is over all the same: the red it fixes is gone (redgreen.rs).
#[derive(Debug, Default, PartialEq)]
pub struct Hold {
    pub why: String,
    pub dead: bool,
    pub stack: String,
    pub cleared: String,
}

/// One evaluation: a listing's holds share its memo (items.rs asks every listed queued item's in one).
pub struct Eval<'a> {
    w: &'a World,
    memo: HashMap<String, String>,
    active: Option<Vec<PathBuf>>,
    done: Option<Vec<PathBuf>>,
    now: i64,
    /// Read the rbw listing through the pr_cache dir's TTL file (cache_rbw).
    rbw_cached: bool,
    /// The gates of the rows queued items take, read on the first item that names one (taken_wait).
    taken: Option<Box<gate::Taken<'a>>>,
    /// The PRs of an add under way, which has no file to read them from (owning).
    own_prs: String,
    /// The board rows queued items wait on, read on the first one asked (row_status).
    rows: HashMap<String, (gate::State, String)>,
    /// The `after:` slugs that read ok while still open, and why (Hold::cleared).
    cleared: HashMap<String, String>,
    /// The active items, read on the first queued item row_wait asks about.
    on_rows: Option<Vec<owners::Item>>,
}

/// A program's stdout with its trailing newlines cut, as `$(...)` reads it, and its exit: 127 when
/// it could not start, 128 + the signal that killed it. Its stdin is closed: a batch reads its own.
pub(crate) fn run(prog: &str, args: &[&str], env: &[(&str, String)]) -> (i32, String) {
    let mut cmd = Command::new(prog);
    cmd.args(args).stdin(Stdio::null()).stderr(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    match crate::output(&mut cmd) {
        Ok(o) => (
            o.status
                .code()
                .unwrap_or_else(|| 128 + o.status.signal().unwrap_or(0)),
            String::from_utf8_lossy(&o.stdout)
                .trim_end_matches('\n')
                .to_string(),
        ),
        Err(_) => (127, String::new()),
    }
}

/// Whether the space-separated `list` holds the word `w`.
pub(crate) fn has_word(list: &str, w: &str) -> bool {
    list.split_whitespace().any(|x| x == w)
}

pub(crate) fn head(f: &str, key: &str) -> String {
    if f.is_empty() {
        return String::new();
    }
    store::header(Path::new(f), key).unwrap_or_default()
}

/// fm_body: the lines after the header's `---`, trailing newlines cut, its comment block too (task_body).
pub fn body(f: &Path) -> String {
    let text = fs::read_to_string(f).unwrap_or_default();
    let mut lines = text.split('\n');
    if !lines.by_ref().any(|l| l == "---") {
        return String::new();
    }
    let all = lines.collect::<Vec<_>>().join("\n");
    task_body(all.trim_end_matches('\n')).to_string()
}

/// task_body: an item body without its `## Comments` block (`agent-queue comment`): split_comments' task.
pub fn task_body(b: &str) -> &str {
    split_comments(b).0
}

/// split_comments: an item body split at its `## Comments` block (`agent-queue comment`): the block is the last `## Comments` line followed to the end only by
/// comment lines (comment_line) and blank ones, one comment line at least. The task is the lines before it,
/// trailing newlines cut, and the comments its lines that are not blank. A body with no block is the task
/// itself, with no comments.
pub fn split_comments(b: &str) -> (&str, Vec<&str>) {
    if !b.contains("## Comments") {
        return (b, Vec::new());
    }
    let lines: Vec<&str> = b.split('\n').collect();
    let mut i = lines.len();
    while i > 0 && (lines[i - 1].is_empty() || comment_line(lines[i - 1])) {
        i -= 1;
    }
    let cm: Vec<&str> = lines[i..]
        .iter()
        .copied()
        .filter(|l| !l.is_empty())
        .collect();
    if i == 0 || lines[i - 1] != "## Comments" || cm.is_empty() {
        return (b, Vec::new());
    }
    let off: usize = lines[..i - 1].iter().map(|l| l.len() + 1).sum();
    (b[..off].trim_end_matches('\n'), cm)
}

/// comment_line: `<YYYY-MM-DDTHH:MM:SSZ> <author>: <text>`, the author one or more characters, none a space.
fn comment_line(l: &str) -> bool {
    const SHAPE: &[u8; 21] = b"0000-00-00T00:00:00Z ";
    let b = l.as_bytes();
    b.len() > SHAPE.len()
        && b.iter().zip(SHAPE).all(|(c, s)| {
            if *s == b'0' {
                c.is_ascii_digit()
            } else {
                c == s
            }
        })
        && l[SHAPE.len()..]
            .find(": ")
            .is_some_and(|k| k > 0 && !l[SHAPE.len()..SHAPE.len() + k].contains(' '))
}

/// `^|[[:space:]]` before byte `i` of `s`.
fn starts_word(s: &str, i: usize) -> bool {
    i == 0 || s[..i].ends_with(|c: char| c.is_ascii_whitespace() || c == '\x0b')
}

/// `s` split after its leading digits, at least one: the number and the rest.
fn split_digits(s: &str) -> Option<(&str, &str)> {
    let e = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    (e > 0).then(|| s.split_at(e))
}

/// PHASE_BRIEF_RE's plan: the `/<path>.md` of the first "Phase N[ and M] of the plan <path>:" in
/// `text` (a phase brief), the path running to its first `:`.
pub fn phase_brief(text: &str) -> Option<&str> {
    phase_at(text, starts_word).map(|(path, _)| path)
}

/// [`phase_brief`] with the phase numbers it names, "Phases 4 and 5" -> `["4", "5"]` (phase_close_check
/// reads a brief's phases from there when the item has no `phases:`).
pub fn phase_brief_numbers(text: &str) -> Option<(&str, Vec<&str>)> {
    phase_at(text, starts_word)
}

/// A line that names a plan phase, "Phase N[ and M] of the plan /<path>.md:" at its start or after a
/// space or tab: the lines a brief listing keeps (items.rs brief), since the queue's order reads them.
pub fn phase_line(l: &str) -> bool {
    phase_at(l, |s, i| i == 0 || s[..i].ends_with([' ', '\t'])).is_some()
}

/// The plan path and phase numbers of the first "Phase" in `text` that `start` accepts as a word start
/// and that runs on as a phase brief's "Phase N[ and M] of the plan /<path>.md:".
pub(crate) fn phase_at(
    text: &str,
    start: impl Fn(&str, usize) -> bool,
) -> Option<(&str, Vec<&str>)> {
    text.match_indices("Phase").find_map(|(i, _)| {
        if !start(text, i) {
            return None;
        }
        let r = &text[i + 5..];
        let r = r.strip_prefix('s').unwrap_or(r).strip_prefix(' ')?;
        let (n, mut r) = split_digits(r)?;
        let mut ns = vec![n];
        while let Some((n, x)) = r.strip_prefix(" and ").and_then(split_digits) {
            ns.push(n);
            r = x;
        }
        let r = r.strip_prefix(" of the plan ")?;
        let path = &r[..r.find(':')?];
        (path.starts_with('/') && path.len() > 4 && path.ends_with(".md")).then_some((path, ns))
    })
}

/// plan_row_plan: the plan a plan row's brief names, "Run the open phases of the approved plan
/// <path> in order, one PR each", the longest path the line allows as the bash regex took it.
pub fn plan_row_plan(text: &str) -> Option<&str> {
    const LEAD: &str = "Run the open phases of the approved plan ";
    const TAIL: &str = ".md in order, one PR each";
    text.match_indices(LEAD).find_map(|(i, _)| {
        if !starts_word(text, i) {
            return None;
        }
        let r = &text[i + LEAD.len()..];
        let e = r.rfind(TAIL)?;
        (r.starts_with('/') && e >= 2).then(|| &r[..e + 3])
    })
}

/// grant_names: the names an agent-hold grant can give this work, space-separated: `id`, each epic
/// `text` names (`#of/<id>`), and the slug of its plan (`plan`, else the plan its brief names).
pub fn grant_names(id: &str, text: &str, plan: &str) -> String {
    let mut out = id.to_string();
    for line in text.split('\n') {
        for (i, _) in line.match_indices("#of/") {
            if !starts_word(line, i) {
                continue;
            }
            let r = &line[i + 4..];
            let e = r
                .find(|c: char| !(c.is_ascii_alphanumeric() || "_.-".contains(c)))
                .unwrap_or(r.len());
            if e > 0 && !format!(" {out} ").contains(&format!(" {} ", &r[..e])) {
                out.push(' ');
                out.push_str(&r[..e]);
            }
        }
    }
    let p = if plan.is_empty() {
        phase_brief(text)
            .or_else(|| plan_row_plan(text))
            .unwrap_or("")
    } else {
        plan
    };
    if !p.is_empty() {
        let base = p.trim_end_matches('/').rsplit('/').next().unwrap_or(p);
        let base = base
            .strip_suffix(".md")
            .filter(|b| !b.is_empty())
            .unwrap_or(base);
        out.push(' ');
        out.push_str(base);
    }
    out
}

/// item_row: an item's board row, its `row:` else its `from: board:<row>`.
pub(crate) fn item_row(f: &str) -> String {
    let row = head(f, "row");
    if !row.is_empty() {
        return row;
    }
    head(f, "from")
        .strip_prefix("board:")
        .map(String::from)
        .unwrap_or_default()
}

/// item_grant_names: grant_names of a queue item: its row's id (else its slug), its title and brief,
/// its plan: line.
pub fn item_grant_names(f: &str) -> String {
    let row = item_row(f);
    let id = if row.is_empty() {
        head(f, "slug")
    } else {
        row.split_once(':')
            .map_or(row.clone(), |(_, k)| k.to_string())
    };
    let text = format!("{}\n{}", head(f, "title"), body(Path::new(f)));
    grant_names(&id, &text, &head(f, "plan"))
}

/// human_work: the human asked for this work: added --from human, or a #requested row.
pub(crate) fn human_work(from: &str, tags: &str) -> bool {
    from == "human" || tags::requested(tags)
}

/// desk_class: the item's desk:<class>, other when it names none.
fn desk_class(tags: &str) -> &str {
    tags.split_whitespace()
        .find_map(|t| t.strip_prefix("desk:").filter(|c| !c.is_empty()))
        .unwrap_or("other")
}

/// `pr:?*/?*#[0-9]*`: a pr: tag's ref.
fn pr_tag(tag: &str) -> Option<&str> {
    let r = tag.strip_prefix("pr:")?;
    let ok = r.char_indices().any(|(i, c)| {
        c == '/'
            && i >= 1
            && r[i + 1..].char_indices().any(|(j, d)| {
                d == '#' && j >= 1 && r[i + 1 + j + 1..].starts_with(|e: char| e.is_ascii_digit())
            })
    });
    ok.then_some(r)
}

/// `^rbw:[^/[:space:]]*/[^[:space:]]+$`: an rbw tag in the queue form.
fn rbw_form(tag: &str) -> bool {
    tag.strip_prefix("rbw:")
        .and_then(|r| r.split_once('/'))
        .is_some_and(|(_, name)| !name.is_empty())
}

/// rbw_pending: why the entry `<folder>/<name>` still holds an item, from the glue's listing
/// ("listed" then folder<TAB>name lines, else why it could not be read): empty once listed.
pub fn rbw_pending(spec: &str, listing: &str) -> String {
    let Some(rest) = listing
        .strip_prefix("listed")
        .filter(|r| r.is_empty() || r.starts_with('\n'))
    else {
        return listing.to_string();
    };
    let (folder, name) = spec.split_once('/').unwrap_or((spec, spec));
    let want = format!("{folder}\t{name}");
    if rest.split('\n').any(|l| l == want) {
        String::new()
    } else {
        "not in rbw yet".into()
    }
}

/// `at:HH:MM`.
fn at_clock(tag: &str) -> bool {
    let b = tag.as_bytes();
    b.len() == 8
        && tag.starts_with("at:")
        && b[5] == b':'
        && [3, 4, 6, 7].iter().all(|&i| b[i].is_ascii_digit())
}

/// `at:YYYY-MM-DDTHH:MM`.
fn at_moment(tag: &str) -> bool {
    let b = tag.as_bytes();
    b.len() == 19
        && tag.starts_with("at:")
        && (3..19).all(|i| match i {
            7 | 10 => b[i] == b'-',
            13 => b[i] == b'T',
            16 => b[i] == b':',
            _ => b[i].is_ascii_digit(),
        })
}

/// The board form of a gate: read by nothing on an item, so it holds as dead unless it is an rbw
/// tag in the queue form.
fn board_form(tag: &str) -> bool {
    [
        "at/", "rbw/", "ask/", "pr/", "hold/", "nightly/", "after/", "rbw:",
    ]
    .iter()
    .any(|p| tag.starts_with(p))
}

/// A hold:<resource> tag's answer: held (why, empty when the resource is free), or passed on a grant.
enum Resource {
    Held(String),
    Granted,
}

impl<'a> Eval<'a> {
    pub fn new(w: &'a World) -> Self {
        Eval {
            w,
            memo: HashMap::new(),
            active: None,
            done: None,
            now: clock::now(),
            rbw_cached: false,
            taken: None,
            own_prs: String::new(),
            rows: HashMap::new(),
            cleared: HashMap::new(),
            on_rows: None,
        }
    }

    /// The add under way works these PRs (its --pr, and those its headline lands), so a review of one never holds it (unmerged_review).
    pub fn owning(mut self, prs: &str) -> Self {
        self.own_prs = prs.to_string();
        self
    }

    /// The rbw listing is read once per pr_ttl seconds a host, not once per evaluation: a listing
    /// or a dispatch pass answers from the last read (as pr_state does), so a queued item with an
    /// `rbw:` tag no longer costs an ssh hop to the tools lease holder on every `list` (0.73 s on
    /// hp-victus, ar-9143). Only the listing's hold-for asks for it: a hand start and the gate verb
    /// read rbw live, so a key a session just added shows at once.
    pub fn cache_rbw(mut self) -> Self {
        self.rbw_cached = true;
        self
    }

    /// The glue's rbw listing, from the TTL file `<pr_cache>/_rbw_listing` while it is younger than
    /// pr_ttl. A non-empty answer is cached, a failure message too (it holds the same items until the
    /// TTL passes); an empty one (the glue died or printed nothing) is not, as it would read as clear.
    fn rbw_listing(&self) -> String {
        let read = || run(&self.w.glue, &["glue", "rbw-listing"], &[]).1;
        if !self.rbw_cached {
            return read();
        }
        let f = self.w.pr_cache.join("_rbw_listing");
        if let Some(s) = self.fresh(&f, self.w.pr_ttl) {
            return s;
        }
        let out = read();
        if out.is_empty() {
            return out;
        }
        // Written whole, then renamed in: a concurrent listing never reads half a file. Mode 0600: it
        // names every vault entry.
        let _ = fs::create_dir_all(&self.w.pr_cache);
        let _ = agent_core::files::replace_private(&f, out.as_bytes());
        out
    }

    /// The text of the cache file `f` while it is younger than `ttl` seconds. A file dated in the future
    /// (a clock step) is expired, not fresh.
    fn fresh(&self, f: &Path, ttl: i64) -> Option<String> {
        let s = fs::read_to_string(f).ok()?;
        let at = fs::metadata(f).and_then(|m| m.modified()).ok()?;
        let at = at.duration_since(std::time::UNIX_EPOCH).ok()?;
        (0..ttl)
            .contains(&(self.now - at.as_secs() as i64))
            .then_some(s)
    }

    fn memo(&mut self, key: &str, f: impl FnOnce(&mut Self) -> String) -> String {
        if let Some(v) = self.memo.get(key) {
            return v.clone();
        }
        let v = f(self);
        self.memo.insert(key.to_string(), v.clone());
        v
    }

    /// The files of `slug` among `files`, as store::slug_files picks them.
    fn of_slug(files: &[PathBuf], slug: &str) -> Vec<PathBuf> {
        files
            .iter()
            .filter(|f| {
                f.file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.contains(slug))
                    && store::is_slug(f, slug)
            })
            .cloned()
            .collect()
    }

    /// Every active copy of `slug`; the active dirs are read once per evaluation.
    fn active_of(&mut self, slug: &str) -> Vec<PathBuf> {
        let dir = &self.w.dir;
        let files = self.active.get_or_insert_with(|| {
            store::ACTIVE
                .iter()
                .flat_map(|s| store::items_in(&dir.join(s)))
                .collect()
        });
        Self::of_slug(files, slug)
    }

    /// after_status: what an after: on `slug` reads: empty while it has a live item (or none ever),
    /// else its latest done status. A board row's id that no item has as its slug reads its row (ar-10810):
    /// empty while it is open or the board cannot be read, ok once it is done, else ROW_DROPPED. A live item
    /// or open row that fixes a red main reads ok once main passes its test (redgreen.rs). Asked once a slug
    /// per evaluation.
    pub(crate) fn after_status(&mut self, slug: &str) -> String {
        self.memo(&format!("after:{slug}"), |e| e.after_status_read(slug))
    }

    fn after_status_read(&mut self, slug: &str) -> String {
        let live = self.active_of(slug);
        if !live.is_empty() {
            // A slug in two files is one item written twice: neither copy is read as it.
            let red = redgreen::Red::of_item(&live[0]).filter(|_| live.len() == 1);
            let Some(why) = red.and_then(|r| self.green(&r)) else {
                return String::new();
            };
            let why = format!("after {slug} (open), but {why}");
            self.cleared.insert(slug.into(), why);
            return "ok".into();
        }
        let st = self
            .done_of(slug)
            .and_then(|f| store::header(&f, "status"))
            .unwrap_or_default();
        if !st.is_empty() || !writers::row_shaped(slug) {
            return st;
        }
        let (st, why) = self.row_status(slug);
        match st {
            gate::State::Clear => {
                if !why.is_empty() {
                    self.cleared.insert(slug.into(), why);
                }
                "ok"
            }
            gate::State::Dead => ROW_DROPPED,
            gate::State::Pending | gate::State::None => "",
        }
        .into()
    }

    /// The latest done file of `slug`; the done dirs are listed once per evaluation.
    fn done_of(&mut self, slug: &str) -> Option<PathBuf> {
        let dir = &self.w.dir;
        let done = self.done.get_or_insert_with(|| {
            store::done_days(dir)
                .iter()
                .flat_map(|d| store::items_in(d))
                .collect()
        });
        store::newest_done(Self::of_slug(done, slug))
    }

    /// unmerged_review: when `slug` is a validate item, the PR it reviews and that PR's state, unless it
    /// merged. A review closes ok on either verdict, so its close alone lets nothing after it start: a fail
    /// leaves the PR open (ar-11105). None when `own` or `owning` lists the PR: its own work never waits on
    /// its own merge.
    pub(crate) fn unmerged_review(&mut self, slug: &str, own: &str) -> Option<(String, String)> {
        let r = self.memo(&format!("review:{slug}"), |e| {
            let live = e.active_of(slug).pop();
            live.or_else(|| e.done_of(slug))
                .map(|f| store::reviewed_pr(&f))
                .unwrap_or_default()
        });
        let listed = |prs: &str| pr_list(prs).iter().any(|o| o.eq_ignore_ascii_case(&r));
        if r.is_empty() || listed(own) || listed(&self.own_prs) {
            return None;
        }
        let st = self.memo(&format!("pr:{r}"), |e| e.pr_state(&r));
        (st != "MERGED").then_some((r, st))
    }

    /// The first `after:` slug of the item at `file` that is a review closed ok whose PR closed unmerged, and
    /// that PR: the hold after_hold calls dead.
    pub(crate) fn dead_review(&mut self, file: &Path) -> Option<(String, String)> {
        let own = owners::own_refs(file);
        let after = store::field(file, "after");
        after.split_whitespace().find_map(|s| {
            if self.after_status(s) != "ok" {
                return None;
            }
            let (r, st) = self.unmerged_review(s, &own)?;
            (st == "CLOSED").then(|| (s.to_string(), r))
        })
    }

    /// The first word of an `after:` value that is not finished: a live item, or a board row still open.
    pub(super) fn first_open(&mut self, after: &str) -> Option<String> {
        let open = |s: &&str| {
            self.after_status(s).is_empty()
                && (writers::row_shaped(s) || !self.active_of(s).is_empty())
        };
        after.split_whitespace().find(open).map(String::from)
    }

    /// The state of the board row `id`, and the gate line's why. The first one asked reads every row a
    /// queued item can wait on in the same board read, so a listing of the queue reads the board once.
    fn row_status(&mut self, id: &str) -> (gate::State, String) {
        if !self.rows.contains_key(id) {
            let mut ids = vec![id.to_string()];
            if self.rows.is_empty() {
                for f in store::items_in(&self.w.dir.join("queued")) {
                    let after = store::field(&f, "after");
                    ids.extend(
                        after
                            .split_whitespace()
                            .filter(|s| writers::row_shaped(s))
                            .map(String::from),
                    );
                }
            }
            self.rows.extend(gate::Engine::row_states(self.w, ids));
        }
        self.rows
            .get(id)
            .cloned()
            .unwrap_or((gate::State::Pending, String::new()))
    }

    fn pr_open(&mut self, r: &str) -> bool {
        self.memo(&format!("pr:{r}"), |e| e.pr_state(r)) == "OPEN"
    }

    /// review_stack: `<author>=<PR>` when a validate item's review_pr: is open and its one after:
    /// slug, its author, is live or closed ok (ar-7583).
    fn review_stack(&mut self, dep: &str, tags: &str, after: &str) -> String {
        let a: Vec<&str> = after.split_whitespace().collect();
        if dep.is_empty() || !has_word(tags, "validate") || a.len() != 1 {
            return String::new();
        }
        let r = head(dep, "review_pr");
        if r.is_empty() || !matches!(self.after_status(a[0]).as_str(), "ok" | "") {
            return String::new();
        }
        if self.pr_open(&r) {
            format!("{}={r}", a[0])
        } else {
            String::new()
        }
    }

    /// hold_pending: who holds that agent-hold resource and why, or nothing once it is free or
    /// grants one of `names`. Asked as no session: the session the item will start does not exist yet.
    pub fn hold_pending(&self, res: &str, names: &str) -> String {
        let mut args = vec!["check", res, "--no-caller"];
        if !names.is_empty() {
            args.push("--for");
            args.extend(names.split_whitespace());
        }
        let (rc, out) = run(&self.w.hold_bin, &args, &[]);
        match rc {
            0 => String::new(),
            1 if !out.is_empty() => out
                .strip_prefix(&format!("held: {res} "))
                .unwrap_or(&out)
                .to_string(),
            _ => format!("agent-hold check failed, exit {rc}"),
        }
    }

    /// hold_tag: a hold:<resource> tag's answer. A hold that grants no name passes none, so its
    /// items ask no check of their own (ar-7706).
    fn hold_tag(&mut self, tag: &str, item: &str) -> Resource {
        let res = &tag[5..];
        let why = self.memo(tag, |e| e.hold_pending(res, ""));
        if why.is_empty() || item.is_empty() {
            return Resource::Held(why);
        }
        let grants = self.memo(&format!("grants:{res}"), |e| {
            let (rc, out) = run(&e.w.hold_bin, &["grants", res], &[]);
            match (rc, out.is_empty()) {
                (0, _) => out,
                (_, true) => "?".into(),
                _ => format!("{out}\n?"),
            }
        });
        if grants.is_empty() {
            return Resource::Held(why);
        }
        let names = item_grant_names(item);
        let why = self.memo(&format!("{tag}@{names}"), |e| e.hold_pending(res, &names));
        if why.is_empty() {
            Resource::Granted
        } else {
            Resource::Held(why)
        }
    }

    fn human_away(&mut self) -> bool {
        self.memo("presence", |e| {
            let (_, out) = run(&e.w.presence, &[], &[]);
            out.split(' ').next().unwrap_or("").to_string()
        }) == "away"
    }

    /// desk_starting: the slug of an item started on that resource less than desk_start_min ago,
    /// whose session may not have claimed it yet.
    fn desk_starting(&self, res: &str) -> String {
        for f in store::items_in(&self.w.dir.join("running")) {
            if store::header(&f, "desk_start").unwrap_or_default() != res {
                continue;
            }
            let Some(st) = store::header(&f, "started").and_then(|s| clock::iso_epoch(&s)) else {
                continue;
            };
            if self.now - st < self.w.desk_start_min * 60 {
                return store::header(&f, "slug").unwrap_or_default();
            }
        }
        String::new()
    }

    /// desk_head: `<file>\t<slug>\t<class>` of the queued item that takes the resource next: the
    /// best class (agent-hold classes), then priority, then the oldest. Only an item that could
    /// start counts, and a desk:auth item only while the human is here.
    /// Presence is read only for a desk:auth waiter and the class ranks only when the waiters
    /// differ in class: each is a bash fork, and the two cost a queued listing 180 ms (ar-9524).
    fn desk_head(&mut self, res: &str) -> String {
        let want = format!("hold:{res}");
        let mut best: Vec<(i64, usize, String, String, String)> = Vec::new();
        for f in store::items_in(&self.w.dir.join("queued")) {
            let fs_ = f.display().to_string();
            let tags = head(&fs_, "tags");
            if !has_word(&tags, &want) {
                continue;
            }
            let cls = desk_class(&tags).to_string();
            if cls == "auth" && self.human_away() {
                continue;
            }
            if !self
                .hold(&head(&fs_, "after"), &tags, "", &fs_, true)
                .why
                .is_empty()
            {
                continue;
            }
            let pri = head(&fs_, "priority");
            let p = self
                .w
                .prio_words
                .iter()
                .position(|w| *w == pri)
                .unwrap_or(1);
            let slug = head(&fs_, "slug");
            best.push((0, p, fs_, slug, cls));
        }
        if best.iter().any(|b| b.4 != best[0].4) {
            let ranks = self.memo("classes", |e| run(&e.w.hold_bin, &["classes"], &[]).1);
            for b in &mut best {
                // A classes row is `<class>\t<rank>\t<what it covers>`: the rank is field 2 alone.
                b.0 = ranks
                    .lines()
                    .find_map(|l| {
                        let mut f = l.split('\t');
                        (f.next() == Some(b.4.as_str())).then(|| f.next().unwrap_or(""))
                    })
                    .map_or(9, |r| r.trim().parse().unwrap_or(0));
            }
        }
        best.into_iter()
            .min()
            .map(|(_, _, f, s, c)| format!("{f}\t{s}\t{c}"))
            .unwrap_or_default()
    }

    /// desk_wait: the hold while that free resource goes to another waiter first, one start per
    /// release; a desk:auth item waits while the human is away.
    fn desk_wait(&mut self, res: &str, tags: &str, file: &str) -> String {
        if file.is_empty() {
            return String::new();
        }
        if desk_class(tags) == "auth" && self.human_away() {
            return format!("hold:{res} (desk:auth waits for the human, away)");
        }
        let st = self.memo(&format!("desk-start:{res}"), |e| e.desk_starting(res));
        if !st.is_empty() {
            return format!("hold:{res} (behind {st}, starting)");
        }
        let h = self.memo(&format!("desk:{res}"), |e| e.desk_head(res));
        let mut it = h.splitn(3, '\t');
        match (it.next(), it.next(), it.next()) {
            (Some(f), Some(slug), Some(cls)) if !f.is_empty() && f != file => {
                format!("hold:{res} (behind {slug}, {cls})")
            }
            _ => String::new(),
        }
    }

    /// nightly_pending: what that repo's night set still waits for on `day` (else its newest
    /// night), at the local `stamp`; nothing once it finished. A failing read holds.
    fn nightly_pending(&self, repo: &str, stamp: &str, day: &str) -> String {
        let now = clock::local_epoch(stamp).map_or(String::new(), |t| t.to_string());
        let mut args = vec!["pending", repo];
        if !day.is_empty() {
            args.extend(["--day", day]);
        }
        let (rc, out) = run(&self.w.schedules, &args, &[("SCHEDULES_NOW", now)]);
        match rc {
            0 => String::new(),
            _ if out.is_empty() => "schedules state unreadable".into(),
            _ => out,
        }
    }

    pub(crate) fn ask_pending(&self, spec: &str) -> String {
        asks::pending(
            Some(&self.w.asks),
            &agent_core::sheet_rows::notes_dir(),
            spec,
        )
    }

    /// hold_for: the hold of an item with these `after` and `tags` header values. `file` is the
    /// item (it also names the human's work in a dead hold); `dep` names it for the review stack
    /// alone (empty: `file`, and with both empty the add under way). `desk_scan` skips the desk
    /// turn, as desk_head asks it of every waiter.
    pub fn hold(
        &mut self,
        after: &str,
        tags: &str,
        file: &str,
        dep: &str,
        desk_scan: bool,
    ) -> Hold {
        let dep = if dep.is_empty() { file } else { dep };
        let mut h = self.after_hold(after, tags, file, dep);
        if !h.why.is_empty() {
            return h;
        }
        if let Some((why, dead)) = self
            .tags_hold(tags, file, dep, desk_scan)
            .or_else(|| self.taken_wait(dep))
            .or_else(|| self.row_wait(dep))
        {
            (h.why, h.dead) = (why, dead);
        }
        h
    }

    /// The first tag of `tags` that holds the item, as tag_hold answers it.
    fn tags_hold(
        &mut self,
        tags: &str,
        file: &str,
        dep: &str,
        desk_scan: bool,
    ) -> Option<(String, bool)> {
        if tags.is_empty() {
            return None;
        }
        let at = self.tag_clock(tags);
        tags.split_whitespace()
            .find_map(|tag| self.tag_hold(tag, tags, file, dep, &at, desk_scan))
    }

    /// The item at `file` waits on the gates of its own row and of each row it `takes:` (gate::Taken,
    /// ar-10219, ar-11125): a plan phase item would otherwise start a row past a gate promote holds it
    /// on. `file` is the item (hold's `dep`: a hand start and the desk scan pass it there). None for no
    /// file (hold::head reads none), or one that names no row.
    fn taken_wait(&mut self, file: &str) -> Option<(String, bool)> {
        let keys = gate::taken_keys(file);
        if keys.is_empty() {
            return None;
        }
        let w = self.w;
        self.taken
            .get_or_insert_with(|| Box::new(gate::Taken::new(w)))
            .wait(&keys)
    }

    /// The queued item at `file` waits while another item is ahead of it on a board row it works
    /// (owners::row_wait). None for any other file, so a started item is never held by this.
    fn row_wait(&mut self, file: &str) -> Option<(String, bool)> {
        let dir = &self.w.dir;
        if store::state_of(dir, file) != "queued" {
            return None;
        }
        let mine = owners::Item::read("queued", Path::new(file))?;
        let items = self
            .on_rows
            .get_or_insert_with(|| owners::active_items(dir));
        owners::row_wait(items, &mine).map(|why| (why, false))
    }

    /// The `after:` half of hold_for: every slug in after: must have closed ok; a dead one wins,
    /// since it never releases. A live one holds, open PR or not: a plan phase waits for its
    /// dependency to merge, never building on its unmerged PR (ar-10426). Only a validate item stacks,
    /// on the PR it reviews (review_stack), and one with no author is dead (no_author_hold).
    fn after_hold(&mut self, after: &str, tags: &str, file: &str, dep: &str) -> Hold {
        if let Some(h) = no_author_hold(after, tags, file) {
            return h;
        }
        let stack = self.review_stack(dep, tags, after);
        if !stack.is_empty() {
            return Hold {
                stack,
                ..Hold::default()
            };
        }
        let mut h = Hold::default();
        let mut live: Vec<&str> = Vec::new();
        let mut unmerged = String::new();
        let mut cleared: Vec<String> = Vec::new();
        let own = owners::own_refs(Path::new(dep));
        for s in after.split_whitespace() {
            let dead = match self.after_status(s).as_str() {
                "" => {
                    live.push(s);
                    continue;
                }
                "ok" => match self.unmerged_review(s, &own) {
                    None => {
                        cleared.extend(self.cleared.get(s).cloned());
                        continue;
                    }
                    Some((r, st)) if st == "CLOSED" => {
                        format!("after {s} closed ok, but {r}, the PR it reviewed, closed unmerged, dead: it never releases; settle-after --all sends it back to its row")
                    }
                    Some((r, _)) => {
                        // The words of a pr: tag's hold: a reader takes what follows "after " as live slugs.
                        unmerged = format!("pr:{r} not merged, which {s} reviewed");
                        continue;
                    }
                },
                st if st == ROW_DROPPED => format!("after {s} closed {st}, dead: it never releases (set after= without it); its board row was dropped or is gone: agent-queue gate after/{s}"),
                st => format!("after {s} closed {st}, dead: it never releases (queue {s} again, or set after= without it); who closed it and why: agent-queue show {s}"),
            };
            h.dead = true;
            h.why = dead;
            // The human's own work is theirs to drop: say so before a cleanup loop tries.
            if !file.is_empty() && human_work(&head(file, "from"), tags) {
                h.why.push_str("; a drop by hand takes --why and --ask <an ask naming it, answered cancel or drop>");
            }
            return h;
        }
        h.why = if live.is_empty() {
            unmerged
        } else {
            format!("after {}", live.join(" "))
        };
        h.cleared = cleared.join("; ");
        h
    }

    /// The moment the tags are judged at: AGENT_QUEUE_NOW or now, local, and the night a
    /// nightly: tag judges (the item's at: date, else the newest night).
    fn tag_clock(&self, tags: &str) -> TagClock {
        let stamp = match self.w.now.as_deref().filter(|n| !n.is_empty()) {
            Some(n) if n.contains('T') => n.to_string(),
            Some(n) => format!("{}T{n}", clock::local_day(self.now)),
            None => clock::local_minute(self.now),
        };
        let hm = stamp.split_once('T').map_or("", |(_, t)| t).to_string();
        let nday = tags
            .split_whitespace()
            .filter_map(|t| t.strip_prefix("at:"))
            .filter_map(|d| d.get(..11).filter(|p| at_moment(&format!("at:{p}00:00"))))
            .next_back()
            .map_or(String::new(), |p| p[..10].to_string());
        TagClock { stamp, hm, nday }
    }

    /// One tag's hold, `(why, dead)`, or None when it does not hold.
    fn tag_hold(
        &mut self,
        tag: &str,
        tags: &str,
        file: &str,
        dep: &str,
        at: &TagClock,
        desk_scan: bool,
    ) -> Option<(String, bool)> {
        let held = |why: String| Some((why, false));
        if at_clock(tag) {
            let now: Option<i64> = at.hm.replacen(':', "", 1).parse().ok();
            let when: i64 = tag[3..].replace(':', "").parse().unwrap_or(0);
            return now
                .is_none_or(|n| n < when)
                .then(|| (tag.to_string(), false));
        }
        if at_moment(tag) {
            return (at.stamp.as_str() < &tag[3..]).then(|| (tag.to_string(), false));
        }
        if let Some(r) = pr_tag(tag) {
            return match self.memo(tag, |e| e.pr_state(r)).as_str() {
                "MERGED" => None,
                // Closed unmerged, it can never release: say so.
                "CLOSED" => Some((format!("{tag} closed unmerged, never releases: drop the item or set its tags without it"), true)),
                _ => held(format!("{tag} not merged")),
            };
        }
        if let Some(repo) = tag.strip_prefix("nightly:").filter(|r| !r.is_empty()) {
            let key = format!("nightly:{repo}@{}", at.nday);
            let v = self.memo(&key, |e| e.nightly_pending(repo, &at.stamp, &at.nday));
            return (!v.is_empty()).then(|| (format!("{tag} ({v})"), false));
        }
        if let Some(spec) = tag.strip_prefix("ask:").filter(|r| !r.is_empty()) {
            let v = self.memo(tag, |e| e.ask_pending(spec));
            if v.is_empty() {
                return None;
            }
            let dead = asks::dead(&v);
            let mut why = format!("{tag} ({v})");
            if dead {
                why.push_str(", dead: that ask is closed and never releases it; settle-after --all sends it back to its row");
            }
            return Some((why, dead));
        }
        if tag.len() > 5 && tag.starts_with("hold:") {
            let item = if file.is_empty() { dep } else { file };
            return self.resource_hold(tag, tags, file, item, desk_scan);
        }
        if board_form(tag) {
            return self.board_form_hold(tag);
        }
        None
    }

    /// A hold:<resource> tag's hold: who holds it (unless it grants the item, which then takes no
    /// desk turn either), else the desk turn, which desk_scan skips.
    fn resource_hold(
        &mut self,
        tag: &str,
        tags: &str,
        file: &str,
        item: &str,
        desk_scan: bool,
    ) -> Option<(String, bool)> {
        let Resource::Held(why) = self.hold_tag(tag, item) else {
            return None;
        };
        if !why.is_empty() {
            return Some((format!("{tag} ({why})"), false));
        }
        if desk_scan {
            return None;
        }
        let why = self.desk_wait(&tag[5..], tags, file);
        (!why.is_empty()).then_some((why, false))
    }

    /// A board-form tag's hold: an rbw: entry rbw does not list yet, or any other board form,
    /// dead, since a tag edited past check_tags into the wrong shape holds rather than starting
    /// before its key (ar-6837).
    fn board_form_hold(&mut self, tag: &str) -> Option<(String, bool)> {
        if !rbw_form(tag) {
            return Some((format!("{tag} (not in the queue form an item's hold is read in, never releases: at:HH:MM, rbw:<folder>/<name>, see agent-queue gate)"), true));
        }
        // One rbw list a call, however many rbw: tags it reads.
        let listing = self.memo("rbw", |e| e.rbw_listing());
        let v = rbw_pending(&tag[4..], &listing);
        (!v.is_empty()).then(|| (format!("{tag} ({v})"), false))
    }
}

/// The clock a hold reads its tags at (Eval::tag_clock).
struct TagClock {
    stamp: String,
    hm: String,
    nday: String,
}

/// no_author_hold: a dead hold for a validate item whose after: names no author but itself: start
/// refuses it (dispatch/startload.rs self_why), so a pass that picked it failed a start every pass (2026-12-16: four
/// with after: cleared, ar-10087). An add or return passes no file, so an empty after: is enough there.
fn no_author_hold(after: &str, tags: &str, file: &str) -> Option<Hold> {
    if !has_word(tags, "validate") {
        return None;
    }
    let own = if file.is_empty() {
        String::new()
    } else {
        head(file, "slug")
    };
    if after.split_whitespace().any(|s| s != own) {
        return None;
    }
    let own = if own.is_empty() {
        "<slug>"
    } else {
        own.as_str()
    };
    Some(Hold {
        dead: true,
        why: format!("a validate item whose after: names no author item, so it validates nothing: dead (drop it: agent-queue drop {own} --why \"<its author closed, or its PR landed>\")"),
        ..Hold::default()
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};
    use std::os::unix::fs::PermissionsExt;

    /// A program at `p` that runs `body` under sh.
    pub(super) fn script(p: &Path, body: &str) -> String {
        write(p, &format!("#!/bin/sh\n{body}\n"));
        fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
        p.display().to_string()
    }

    pub(in crate::queue) fn world(s: &Scratch) -> World {
        let d = &s.0;
        World {
            dir: d.join("q"),
            asks: d.join("asks"),
            hold_bin: script(&d.join("bin/agent-hold"), "case $1 in check) exit 0;; esac"),
            presence: script(&d.join("bin/presence"), "echo here"),
            schedules: script(&d.join("bin/schedules"), "exit 0"),
            cases: script(&d.join("bin/hub-cases"), "exit 1"),
            pr_cache: d.join("pr"),
            pr_ttl: 120,
            desk_start_min: 10,
            prio_words: ["urgent", "high", "normal", "low"].map(String::from).to_vec(),
            now: Some("2026-12-08T12:00".into()),
            glue: script(&d.join("bin/glue"), "case $2 in pr-state) echo OPEN;; rbw-listing) printf 'listed\\nf\\tk\\n';; *) exit 0;; esac"),
            stale_pr: false,
        }
    }

    /// A glue whose forge reads PR #2 CLOSED, #3 MERGED, #4 not at all and any other OPEN.
    pub(in crate::queue) fn pr_glue(s: &Scratch) -> String {
        script(
            &s.0.join("bin/glue-forge"),
            "case $3 in *'#2') echo CLOSED;; *'#3') echo MERGED;; *'#4') exit 1;; *) echo OPEN;; esac",
        )
    }

    pub(in crate::queue) fn item(w: &World, state: &str, slug: &str, head: &str) -> String {
        let f = w.dir.join(state).join(format!("1-{slug}.md"));
        write(&f, &format!("slug: {slug}\n{head}---\nbrief\n"));
        f.display().to_string()
    }

    fn done(w: &World, slug: &str, status: &str) {
        write(
            &w.dir.join(format!("done/2026-12-01/1-1-{slug}.md")),
            &format!("slug: {slug}\nstatus: {status}\nfinished: 2026-12-01T00:00:00Z\n---\n"),
        );
    }

    #[test]
    fn an_after_holds_while_live_releases_on_ok_and_dies_on_any_other_close() {
        let s = Scratch::new("hold-after");
        let w = world(&s);
        item(&w, "running", "a", "");
        done(&w, "b", "ok");
        done(&w, "c", "cancelled");
        let f = item(&w, "queued", "x", "from: human\n");
        let mut e = Eval::new(&w);
        assert_eq!(e.hold("b", "", &f, "", false), Hold::default());
        assert_eq!(e.hold("a b never", "", &f, "", false).why, "after a never");
        // A board row's id: open holds, done releases, dropped is dead (after_status_read reads the row).
        for (id, st) in [("lv-1", ""), ("lv-2", "ok"), ("lv-3", ROW_DROPPED)] {
            e.memo.insert(format!("after:{id}"), st.into());
        }
        assert_eq!(e.hold("lv-1 lv-2", "", &f, "", false).why, "after lv-1");
        let gone = e.hold("lv-1 lv-3", "", &f, "", false);
        assert!(gone.dead);
        assert!(
            gone.why.starts_with("after lv-3 closed dropped, dead")
                && gone.why.contains("agent-queue gate after/lv-3"),
            "{}",
            gone.why
        );
        let dead = e.hold("b c a", "", &f, "", false);
        assert!(dead.dead);
        assert!(
            dead.why.starts_with("after c closed cancelled, dead"),
            "{}",
            dead.why
        );
        assert!(
            dead.why.ends_with("answered cancel or drop>"),
            "{}",
            dead.why
        );
    }

    // ar-11105: a failed review closes its validate item ok with the PR still open.
    #[test]
    fn an_after_on_a_review_releases_only_once_the_reviewed_pr_merged() {
        let s = Scratch::new("hold-review");
        let w = world(&s);
        let review = |slug: &str, head: &str| {
            write(
                &w.dir.join(format!("done/2026-12-01/1-1-{slug}.md")),
                &format!("slug: {slug}\nstatus: ok\nverdict: fail\n{head}finished: 2026-12-01T00:00:00Z\n---\n"),
            );
        };
        review("v7", "tags: validate\nreview_pr: o/r#7\n");
        review("v8", "tags: validate\nreview_pr: o/r#8\n");
        review("v0", "tags: validate\n");
        review("plain", "review_pr: o/r#7\n");
        write(&w.pr_cache.join("o_r_8"), "CLOSED\n");
        item(&w, "running", "a", "");
        let land = item(&w, "queued", "x", "title: land o/s#1 once o/r#7 merges\n");
        let own = item(&w, "queued", "y", "open_pr: O/r#7\n");
        let mut e = Eval::new(&w);
        let h = e.hold("v7", "", &land, "", false);
        assert_eq!(
            (h.why.as_str(), h.dead),
            ("pr:o/r#7 not merged, which v7 reviewed", false)
        );
        // A hand start (dep alone) and an add (neither) wait the same; a live slug is named first.
        assert!(!e.hold("v7", "", "", &land, false).why.is_empty());
        assert!(!e.hold("v7", "", "", "", false).why.is_empty());
        assert_eq!(e.hold("v7 a", "", &land, "", false).why, "after a");
        let dead = e.hold("v8", "", &land, "", false);
        assert!(dead.dead && dead.why.contains("o/r#8"), "{}", dead.why);
        // The PR's own worker, a review with no PR recorded and an item that is no review never wait on it.
        assert_eq!(e.hold("v7", "", &own, "", false), Hold::default());
        let lands = item(&w, "queued", "z", "title: land o/r#7 once reviewed\n");
        assert_eq!(e.hold("v7", "", &lands, "", false), Hold::default());
        let mut add = Eval::new(&w).owning("https://github.com/o/r/pull/7");
        assert_eq!(add.hold("v7", "", "", "", false), Hold::default());
        assert_eq!(e.hold("v0 plain", "", &land, "", false), Hold::default());
        // The merge releases it.
        write(&w.pr_cache.join("o_r_7"), "MERGED\n");
        let mut e = Eval::new(&w);
        assert_eq!(e.hold("v7", "", &land, "", false), Hold::default());
    }

    // ar-10219: an item that takes a board row waits on that row's gates, as promote holds the row.
    #[test]
    fn an_item_that_takes_a_gated_row_holds_until_the_gate_clears() {
        let s = Scratch::new("hold-takes");
        let w = world(&s);
        let f = item(&w, "queued", "p", "row: ar:ar-1\ntakes: ar:ar-1\n");
        let g = item(&w, "queued", "q", "takes: ar:ar-3\n");
        let n = item(&w, "queued", "n", "");
        let mut e = Eval::new(&w);
        e.taken = Some(Box::new(gate::Taken::with_rows(
            &w,
            &[
                ("ar-1", Some(&["of/ar-9", "after/ar-2"])),
                ("ar-2", Some(&[])),
                ("ar-3", Some(&["size/s"])),
                ("ar-4", Some(&["after/ar-2"])),
            ],
            &[("ar-2", "open")],
        )));
        let h = e.hold("", "", &f, "", false);
        assert_eq!(
            h.why,
            "takes ar-1, whose gate #after/ar-2 waits: after ar-2 (open)"
        );
        assert!(!h.dead);
        // A hand start and the desk scan pass the item as dep, with no file: it waits the same.
        assert_eq!(e.hold("", "", "", &f, false).why, h.why);
        assert_eq!(e.hold("", "", &g, "", false), Hold::default());
        assert_eq!(e.hold("", "", &n, "", false), Hold::default());
        // Its own after: and tags still answer first.
        assert_eq!(e.hold("a", "", &f, "", false).why, "after a");
        // An item promoted from a row waits on no taken row for that row, which it is doing (ar-11151).
        let own = item(&w, "queued", "o", "from: board:ar:ar-2\ntakes: ar:ar-4\n");
        assert_eq!(e.hold("", "", &own, "", false), Hold::default());
    }

    // ar-11125: a plan phase item names its row with no takes:, and started past that row's gate.
    #[test]
    fn an_item_whose_own_row_is_gated_holds_with_no_takes() {
        let s = Scratch::new("hold-own-row");
        let w = world(&s);
        let f = item(&w, "queued", "p", "row: ar:ar-1\n");
        let g = item(&w, "queued", "q", "from: board:ar:ar-1\n");
        let mut e = Eval::new(&w);
        e.taken = Some(Box::new(gate::Taken::with_rows(
            &w,
            &[("ar-1", Some(&["after/ar-2"]))],
            &[("ar-2", "open")],
        )));
        for f in [&f, &g] {
            assert_eq!(
                e.hold("", "", f, "", false).why,
                "takes ar-1, whose gate #after/ar-2 waits: after ar-2 (open)"
            );
        }
    }

    // ar-10087: four validate items with after: cleared were picked every pass and refused by start.
    #[test]
    fn a_validate_item_with_no_author_is_dead_with_or_without_its_file() {
        let s = Scratch::new("hold-validate");
        let w = world(&s);
        done(&w, "c", "cancelled");
        let v = item(&w, "queued", "v", "tags: validate\n");
        let mut e = Eval::new(&w);
        for after in ["", "v"] {
            let h = e.hold(after, "validate", &v, "", false);
            assert!(h.dead, "after '{after}': {}", h.why);
            assert!(h.why.contains("validates nothing"), "{}", h.why);
        }
        // An add passes no file: an empty after: is dead there too.
        assert!(e.hold("", "validate", "", "", false).dead);
        // NEGATIVE CONTROL: a validate item with an author, and a plain item with no after:, hold nothing dead.
        done(&w, "a", "ok");
        assert!(!e.hold("a", "validate", &v, "", false).dead);
        let x = item(&w, "queued", "x", "");
        assert_eq!(e.hold("", "", &x, "", false), Hold::default());
    }

    // ar-10426: a serial chain ran in parallel, each phase stacked on the one before's open PR.
    #[test]
    fn a_phase_waits_for_its_after_items_merge_whatever_pr_it_has_open() {
        let s = Scratch::new("hold-stack");
        let w = world(&s);
        let a = item(&w, "running", "a", "open_pr: o/r#1\n");
        item(&w, "review", "b", "pr: o/r#2\n");
        let phase = item(&w, "queued", "p", "plan: /x/plan.md\n");
        let plain = item(&w, "queued", "y", "");
        let mut e = Eval::new(&w);
        let waits = |h: Hold| format!("{}|{}", h.why, h.stack);
        assert_eq!(waits(e.hold("a", "", &phase, "", false)), "after a|");
        assert_eq!(waits(e.hold("a b", "", &phase, "", false)), "after a b|");
        assert_eq!(waits(e.hold("a", "", &plain, "", false)), "after a|");
        // The add under way (no file) waits the same.
        assert_eq!(waits(e.hold("b", "", "", "", false)), "after b|");
        // NEGATIVE CONTROL: the landing releases it.
        std::fs::remove_file(&a).unwrap();
        done(&w, "a", "ok");
        let mut e = Eval::new(&w);
        assert_eq!(e.hold("a", "", &phase, "", false), Hold::default());
    }

    #[test]
    fn the_time_tags_compare_against_the_queue_clock() {
        let s = Scratch::new("hold-at");
        let w = world(&s);
        let mut e = Eval::new(&w);
        assert_eq!(e.hold("", "at:11:59", "", "", false).why, "");
        assert_eq!(e.hold("", "at:12:01", "", "", false).why, "at:12:01");
        assert_eq!(
            e.hold("", "at:2026-12-08T13:00", "", "", false).why,
            "at:2026-12-08T13:00"
        );
        assert_eq!(e.hold("", "at:2026-12-08T12:00", "", "", false).why, "");
    }

    #[test]
    fn a_pr_tag_reads_the_cache_and_a_closed_pr_is_dead() {
        let s = Scratch::new("hold-pr");
        let w = world(&s);
        write(&w.pr_cache.join("o_r_7"), "MERGED\n");
        write(&w.pr_cache.join("o_r_8"), "CLOSED\n");
        let mut e = Eval::new(&w);
        assert_eq!(e.hold("", "pr:o/r#7", "", "", false), Hold::default());
        assert!(e.hold("", "pr:o/r#8", "", "", false).dead);
        // A miss asks the glue (OPEN here) and caches its answer.
        assert_eq!(
            e.hold("", "pr:o/r#9", "", "", false).why,
            "pr:o/r#9 not merged"
        );
        assert_eq!(
            fs::read_to_string(w.pr_cache.join("o_r_9")).unwrap(),
            "OPEN\n"
        );
    }

    #[test]
    fn rbw_reads_one_listing_and_a_board_form_is_dead() {
        let s = Scratch::new("hold-rbw");
        let w = world(&s);
        let mut e = Eval::new(&w);
        assert_eq!(e.hold("", "rbw:f/k", "", "", false).why, "");
        assert_eq!(
            e.hold("", "rbw:f/x", "", "", false).why,
            "rbw:f/x (not in rbw yet)"
        );
        let board = e.hold("", "at/2026-11-30/0900", "", "", false);
        assert!(
            board.dead && board.why.contains("not in the queue form"),
            "{}",
            board.why
        );
        assert_eq!(
            rbw_pending("f/k", "rbw locked or missing"),
            "rbw locked or missing"
        );
    }

    #[test]
    fn a_cached_rbw_listing_gives_the_holds_of_a_live_read_and_reads_once_a_ttl() {
        let s = Scratch::new("hold-rbw-cache");
        let mut w = world(&s);
        let count = s.0.join("reads");
        w.glue = script(
            &s.0.join("bin/glue-count"),
            &format!(
                "case $2 in rbw-listing) echo x >> {}; printf 'listed\\nf\\tk\\n';; *) exit 0;; esac",
                count.display()
            ),
        );
        let reads = || fs::read_to_string(&count).map_or(0, |t| t.lines().count());
        let tags = ["rbw:f/k", "rbw:f/x"];
        let live: Vec<_> = tags
            .iter()
            .map(|t| Eval::new(&w).hold("", t, "", "", false))
            .collect();
        assert_eq!(reads(), 2, "an uncached Eval reads once an evaluation");
        // Two cached evaluations: the first reads and writes the file, the second answers from it.
        let first: Vec<_> = {
            let mut e = Eval::new(&w).cache_rbw();
            tags.iter().map(|t| e.hold("", t, "", "", false)).collect()
        };
        let second: Vec<_> = {
            let mut e = Eval::new(&w).cache_rbw();
            tags.iter().map(|t| e.hold("", t, "", "", false)).collect()
        };
        assert_eq!(reads(), 3, "the second cached evaluation read nothing");
        assert_eq!(first, live);
        assert_eq!(second, live);
        // Past the TTL the file is read again; an Eval that did not ask for the cache never uses it.
        let f = w.pr_cache.join("_rbw_listing");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o600,
            "the listing names every vault entry, so only its owner reads it"
        );
        fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
        Eval::new(&w).cache_rbw().hold("", "rbw:f/k", "", "", false);
        assert_eq!(reads(), 4);
        Eval::new(&w).hold("", "rbw:f/k", "", "", false);
        assert_eq!(reads(), 5);
    }

    #[test]
    fn a_future_dated_rbw_file_is_expired_and_an_empty_answer_is_not_kept() {
        let s = Scratch::new("hold-rbw-skew");
        let mut w = world(&s);
        let count = s.0.join("reads");
        let reads = || fs::read_to_string(&count).map_or(0, |t| t.lines().count());
        w.glue = script(
            &s.0.join("bin/glue-count"),
            &format!(
                "case $2 in rbw-listing) echo x >> {}; printf 'listed\\nf\\tk\\n';; *) exit 0;; esac",
                count.display()
            ),
        );
        let f = w.pr_cache.join("_rbw_listing");
        Eval::new(&w).cache_rbw().hold("", "rbw:f/k", "", "", false);
        assert_eq!(reads(), 1);
        // A file dated in the future is expired, not fresh.
        fs::File::options()
            .write(true)
            .open(&f)
            .unwrap()
            .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(3600))
            .unwrap();
        Eval::new(&w).cache_rbw().hold("", "rbw:f/k", "", "", false);
        assert_eq!(reads(), 2);
        // An empty answer (the glue died) is not kept, so the next evaluation reads again.
        fs::remove_file(&f).unwrap();
        w.glue = script(
            &s.0.join("bin/glue-empty"),
            &format!("echo x >> {}", count.display()),
        );
        Eval::new(&w).cache_rbw().hold("", "rbw:f/k", "", "", false);
        Eval::new(&w).cache_rbw().hold("", "rbw:f/k", "", "", false);
        assert_eq!(reads(), 4);
        assert!(!f.exists());
    }

    #[test]
    fn the_desk_reads_presence_for_an_auth_waiter_and_the_classes_for_two_classes_alone() {
        let s = Scratch::new("hold-desk-lazy");
        let mut w = world(&s);
        let log = s.0.join("probes");
        w.presence = script(
            &s.0.join("bin/presence2"),
            &format!("echo presence >> {}; echo here", log.display()),
        );
        w.hold_bin = script(
            &s.0.join("bin/agent-hold2"),
            &format!(
                "case $1 in check) exit 0;; classes) echo classes >> {}; printf 'other\\t5\\tx\\nauth\\t1\\ty\\n';; esac",
                log.display()
            ),
        );
        let probes = || fs::read_to_string(&log).unwrap_or_default();
        item(&w, "queued", "a", "tags: hold:desk\n");
        let b = item(&w, "queued", "b", "tags: hold:desk\n");
        let mut e = Eval::new(&w);
        assert_eq!(
            e.hold("", "hold:desk", &b, "", false).why,
            "hold:desk (behind a, other)"
        );
        assert_eq!(
            probes(),
            "",
            "one class and no auth waiter: neither is read"
        );
        let u = item(&w, "queued", "u", "tags: hold:desk desk:auth\n");
        let mut e = Eval::new(&w);
        assert_eq!(
            e.hold("", "hold:desk", &b, "", false).why,
            "hold:desk (behind u, auth)"
        );
        assert_eq!(e.hold("", "hold:desk desk:auth", &u, "", false).why, "");
        assert_eq!(probes(), "presence\nclasses\n", "each once an evaluation");
    }

    #[test]
    fn a_held_resource_holds_unless_it_grants_the_items_names_and_the_desk_goes_by_class() {
        let s = Scratch::new("hold-desk");
        let mut w = world(&s);
        w.hold_bin = script(
            &s.0.join("bin/agent-hold2"),
            r#"case $1 in
  check) for a; do [ "$a" = ar-9 ] && exit 0; done; [ "$2" = busy ] && { echo "held: busy by s1: why"; exit 1; }; exit 0;;
  grants) echo ar-9;;
  classes) printf 'other\t5\tthe default\nauth\t1\ta 2FA code\n';;
esac"#,
        );
        let granted = item(&w, "queued", "g", "row: ar:ar-9\n");
        let held = item(&w, "queued", "h", "");
        let mut e = Eval::new(&w);
        // The granted item's row, read and ungated: its gates are not under test.
        e.taken = Some(Box::new(gate::Taken::with_rows(
            &w,
            &[("ar-9", Some(&[]))],
            &[],
        )));
        assert_eq!(
            e.hold("", "hold:busy", &held, "", false).why,
            "hold:busy (by s1: why)"
        );
        assert_eq!(e.hold("", "hold:busy", &granted, "", false).why, "");
        // A free resource goes to the best class first: auth before other.
        let other = item(&w, "queued", "o", "tags: hold:desk\n");
        let auth = item(&w, "queued", "u", "tags: hold:desk desk:auth\n");
        let mut e = Eval::new(&w);
        assert_eq!(e.hold("", "hold:desk desk:auth", &auth, "", false).why, "");
        assert_eq!(
            e.hold("", "hold:desk", &other, "", false).why,
            "hold:desk (behind u, auth)"
        );
    }

    #[test]
    fn the_brief_forms_name_their_plan() {
        assert_eq!(
            phase_brief("x\nPhase 4 and 5 of the plan /p/a.md: do it"),
            Some("/p/a.md")
        );
        assert_eq!(
            phase_brief("Phases 2 of the plan /p/b.md:"),
            Some("/p/b.md")
        );
        assert_eq!(phase_brief("xPhase 2 of the plan /p/b.md:"), None);
        assert_eq!(
            plan_row_plan(
                "Run the open phases of the approved plan /p/c.md in order, one PR each."
            ),
            Some("/p/c.md")
        );
        assert_eq!(
            grant_names(
                "ar-1",
                "t #of/ep-2 and #of/ep-2\nPhase 1 of the plan /p/my-plan.md: go",
                ""
            ),
            "ar-1 ep-2 my-plan"
        );
        assert_eq!(grant_names("ar-1", "", "/p/q.md"), "ar-1 q");
    }

    #[test]
    fn task_body_cuts_the_comment_block_and_nothing_else() {
        let c = "2026-12-10T17:40:00Z human: keep the old flag";
        let a = "2026-12-10T18:00:00Z item:x-p1: done";
        assert_eq!(task_body("fix it"), "fix it");
        assert_eq!(
            task_body(&format!("fix it\n\n## Comments\n{c}\n{a}")),
            "fix it"
        );
        assert_eq!(
            task_body(&format!("fix it\n## Comments\n{c}\n\n")),
            "fix it"
        );
        // A heading with no comment line under it, or a line that is no comment, is task text.
        let plain = "fix it\n## Comments\nnone yet";
        assert_eq!(task_body(plain), plain);
        assert_eq!(task_body("fix it\n## Comments\n"), "fix it\n## Comments\n");
        let spaced = "fix it\n## Comments\n2026-12-10T17:40:00Z the human: hi";
        assert_eq!(task_body(spaced), spaced);
        // Only the last block counts: an earlier one is task text.
        let two = format!("a\n## Comments\n{c}\nb\n## Comments\n{a}");
        assert_eq!(task_body(&two), format!("a\n## Comments\n{c}\nb"));
        assert_eq!(task_body(&format!("## Comments\n{c}")), "");
    }
}
