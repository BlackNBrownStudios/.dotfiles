//! The board walk (P265 of the port plan): the loaders and the row loop. A walk reads the lab projects, their boards and the board feed once, and prints one
//! candidate object a row (rank.rs open_row, t3_row). The pass's gates, judged keys and idle pools
//! come in on stdin, so each is still read once a pass (row-facts.sh walk_store).
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! walk --mode open|t3|t3,open [--judging 1]   stdin `gates GS judged GS idle`; a project's rows in the modes' order (row-facts.sh)
//! judged-keys                                 `project TAB lane TAB key TAB line TAB dsig` of the verdict in force on each row (row-facts.sh)
//! idle-repos CLASSES                          `repo TAB pool` per repo whose CI runs on an idle pool (row-facts.sh)
//! suggest                                     suggest.rs

use super::locks::{Locks, Work};
use super::op::{lines, Ops};
use super::pace::has_tag;
use super::promote_tags::{row_item_tags, row_task, with_brief};
use super::rank::{open_row, rank_fields, t3_row, Board, Regs, Today};
use super::rollup::or_text;
use super::rowfacts::{self, cleanup_of, scope_off, t3_skips, Holds};
use super::walkload::{row_kinds, Kinds};
use super::{board, covered, sys, verbs, walk};
use crate::call::{need, say, Call};
use crate::ere::Ere;
use crate::json::{self, Value};
use crate::switches::off_why;
use crate::{row_tags, var};
use agent_core::sheet_rows::row_id;
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub(super) const OPS: &Ops = &[
    ("walk", &["--mode", "--judging"], 0, walk_op),
    ("suggest", &[], 2, super::suggest::op),
    ("judged-keys", &[], 0, |c| match judged_keys() {
        Ok(k) => lines(k).map_err(|e| format!("{}: {e}", c.op)),
        Err(rc) => Ok(rc),
    }),
    ("idle-repos", &[], 1, |c| {
        lines(idle_repos(c.word(0, "a classes file")?))
    }),
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mode {
    Open,
    T3,
}

fn walk_op(c: &Call) -> Result<i32, String> {
    let modes = match need(c, "--mode")? {
        "open" => vec![Mode::Open],
        "t3" => vec![Mode::T3],
        "t3,open" => vec![Mode::T3, Mode::Open],
        m => return Err(format!("walk: --mode {m} is no open, t3 or t3,open")),
    };
    let judging = c.flag("--judging").is_some_and(|j| !j.is_empty());
    let suggest = var("SUGGEST") == "1";
    let text = c.stdin_text()?;
    let (rc, rows) = Input::parse(&text).walk(&modes, judging, suggest, OnceCell::new())?;
    lines(rows.iter().map(|(_, r)| r.to_json()).collect())?;
    Ok(rc)
}

/// suggest's walk: the open rows of every lane, no row held or passed on a verdict.
pub(super) fn listing(input: Input) -> Result<(i32, Vec<Value>), String> {
    let seen = OnceCell::from(Vec::new());
    let (rc, rows) = input.walk(&[Mode::Open], false, true, seen)?;
    Ok((rc, rows.into_iter().map(|(_, r)| r).collect()))
}

/// The trainee floor's walk (trainee_pool.rs): a project's tier-3 rows, then its open ones.
pub(super) fn t3_open(input: &str) -> Result<(i32, Vec<Value>), String> {
    let suggest = var("SUGGEST") == "1";
    let modes = [Mode::T3, Mode::Open];
    let (rc, rows) = Input::parse(input).walk(&modes, false, suggest, OnceCell::new())?;
    Ok((rc, rows.into_iter().map(|(_, r)| r).collect()))
}

/// What a pass hands a walk on stdin, `gates GS judged GS idle`, and what a caller adds after a
/// third GS. `board` is a `notes board --json` the caller already read, which the walk reads in
/// place of its own (ar-11545).
pub(super) struct Input<'a> {
    pub(super) gates: &'a str,
    held: HashSet<String>,
    idle: &'a str,
    pub(super) rest: &'a str,
    board: Option<&'a str>,
}

impl<'a> Input<'a> {
    pub(super) fn parse(text: &'a str) -> Input<'a> {
        let mut parts = text.trim_end_matches('\n').splitn(4, '\x1d');
        let mut next = || parts.next().unwrap_or("");
        let (gates, judged) = (next(), next());
        Input {
            gates,
            held: line_set(judged.lines().map(str::to_string)),
            idle: next(),
            rest: next(),
            board: None,
        }
    }

    /// This input with `board`, a `notes board --json` already read, as the walk's board.
    pub(super) fn reading(self, board: &'a str) -> Input<'a> {
        Input {
            board: Some(board),
            ..self
        }
    }

    /// This input with the rows `judged` names (judged-keys' lines) held.
    pub(super) fn holding(self, judged: Vec<String>) -> Input<'a> {
        let held = line_set(judged.into_iter());
        Input { held, ..self }
    }

    /// A walk of `modes`: its exit, and its rows with the mode that listed each.
    pub(super) fn walk(
        self,
        modes: &[Mode],
        judging: bool,
        suggest: bool,
        verdicts: OnceCell<Vec<Value>>,
    ) -> Result<(i32, Vec<(Mode, Value)>), String> {
        let today = var("DISPATCH_TODAY");
        let pattern = var("DISPATCH_T3_OBSERVER");
        let pass = Pass::new(self, (judging, suggest), (&today, &pattern), verdicts)?;
        let mut rows = Vec::new();
        let rc = pass.run(modes, &mut rows)?;
        Ok((rc, rows))
    }
}

fn line_set(lines: impl Iterator<Item = String>) -> HashSet<String> {
    lines.filter(|l| !l.is_empty()).collect()
}

/// What a pass read of one gate: its state, why it is not clear, the queue words its item takes once it
/// clears, and gate_wait's clause.
#[derive(Default)]
struct Gate {
    state: String,
    why: String,
    queue: String,
    clause: String,
}

/// The gates of the pass (load_gates): the scope holds in force and each gate by its tag (`tag@row id`
/// for a grant).
#[derive(Default)]
pub(super) struct Gates {
    scopes: String,
    by_tag: HashMap<String, Gate>,
}

impl Gates {
    /// `store gates`' answer: the scope holds, RS, a `tag US state US why US queue US clause` line a gate.
    pub(super) fn parse(text: &str) -> Gates {
        let (scopes, rest) = text.split_once('\x1e').unwrap_or((text, ""));
        let by_tag = rest
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(5, '\x1f').collect();
                let at = |i: usize| f.get(i).copied().unwrap_or("").to_string();
                let gate = Gate {
                    state: at(1),
                    why: at(2),
                    queue: at(3),
                    clause: at(4),
                };
                (!at(0).is_empty()).then(|| (at(0), gate))
            })
            .collect();
        Gates {
            scopes: scopes.to_string(),
            by_tag,
        }
    }

    /// Whether a line read `tag` as a gate.
    pub(super) fn knows(&self, tag: &str) -> bool {
        self.by_tag.contains_key(tag)
    }

    /// The gate `tag` is for row `id`: a line for the row's own id (a grant) is read before the tag's.
    fn gate(&self, tag: &str, id: &str) -> Option<&Gate> {
        let own = (!id.is_empty())
            .then(|| self.by_tag.get(&format!("{tag}@{id}")))
            .flatten();
        own.or_else(|| self.by_tag.get(tag))
    }

    /// The state of the gate `tag` is for row `id`, and why it is not clear.
    pub(super) fn of(&self, tag: &str, id: &str) -> Option<(&str, &str)> {
        self.gate(tag, id)
            .map(|g| (g.state.as_str(), g.why.as_str()))
    }

    /// The gate counts as clear from here on.
    pub(super) fn clear(&mut self, tag: &str) {
        self.by_tag.entry(tag.to_string()).or_default().state = "clear".into();
    }

    /// The queue words the gate leaves on the item it held.
    pub(super) fn queue(&self, tag: &str) -> &str {
        self.by_tag.get(tag).map_or("", |g| &g.queue)
    }

    /// Whether an #rbw/ gate is pending.
    pub(super) fn secret_waits(&self) -> bool {
        let mut gates = self.by_tag.iter();
        gates.any(|(t, g)| t.starts_with("rbw/") && g.state == "pending")
    }

    /// gate_wait: why the row may not start yet, a clause a gate that is not clear.
    pub(super) fn wait(&self, gates: &str, id: &str) -> String {
        let clause = |g: &str| match self.gate(g, id) {
            Some(gate) if gate.state == "clear" => None,
            Some(gate) if !gate.clause.is_empty() => Some(gate.clause.clone()),
            _ => Some(format!("waits on {g}")),
        };
        gates
            .split_whitespace()
            .filter_map(clause)
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// A cleared gate is the human's sign-off (policy.md compliance): an answered
/// `#ask/<id>/<option>` (never /left, /line or /project), or a bare `#ask/<sheet>` a decision sheet
/// the human answered left as its start (settle_sheet_line); any other bare `#ask/<id>` clears on any
/// answer, so it signs nothing (ar-10537).
fn signed(gates: &str, root: &Path) -> bool {
    gates.split_whitespace().any(|g| {
        let Some(rest) = g.strip_prefix("ask/") else {
            return false;
        };
        let parts: Vec<&str> = rest.split('/').collect();
        match parts.as_slice() {
            [.., "left" | "line" | "project"] if parts.len() > 1 => false,
            [id] => !id.is_empty() && sheet_answered(root, id),
            [_, _] => true,
            _ => false,
        }
    })
}

/// Whether ask `id` is a decision sheet the human answered.
pub(super) fn sheet_answered(root: &Path, id: &str) -> bool {
    crate::ask::cli::human_decision(root, id).starts_with(crate::ask::due::SHEET_Q)
}

/// What one feed row adds to its board row.
#[derive(Default)]
struct Extra {
    planned: bool,
    /// The details as one JSON string, cut to DISPATCH_DETAIL_CHARS code points.
    details: String,
    /// The details whole, which name the files the row's work changes.
    brief: String,
    plan: bool,
    fault: bool,
    rank: Option<String>,
    release_due: String,
    gates: String,
}

impl Extra {
    /// The details as JSON, an empty string's when the row has none.
    fn details(&self) -> &str {
        if self.details.is_empty() {
            "\"\""
        } else {
            &self.details
        }
    }
}

/// The board feed (`notes board --json`): each row's extras by `project TAB owner TAB id`, the ids
/// that are parents (an open row names them in `#of/`, in any release: the feed's `open_of`), and the
/// sprint rows. A feed with no `open_of` (a notes built before it) knows no parent, so no row is a
/// leaf.
#[derive(Default)]
struct Feed {
    rows: HashMap<String, Extra>,
    parents: Option<HashSet<String>>,
    sprint: HashMap<String, String>,
    /// What a row the feed does not list adds: nothing.
    none: Extra,
}

impl Extra {
    /// What feed row `r` says, its details cut to `detail_chars`.
    fn of(r: &Value, detail_chars: usize, gates: &Gates) -> Extra {
        let details: Vec<String> = r.at("details").items().iter().map(Value::text).collect();
        let brief = details.join("\n");
        let cut: String = brief.chars().take(detail_chars).collect();
        let tags = match r.at("tags_cased") {
            t if t.truthy() => t,
            _ => r.at("tags"),
        };
        let held: Vec<String> = tags
            .items()
            .iter()
            .map(Value::text)
            .filter(|t| gates.by_tag.contains_key(t))
            .collect();
        let opt = |k: &str| r.at(k).truthy().then(|| r.at(k).text());
        Extra {
            planned: details
                .iter()
                .any(|d| d.get(..5).is_some_and(|h| h.eq_ignore_ascii_case("goal:"))),
            details: Value::Str(cut).to_json(),
            brief,
            plan: r
                .at("tags")
                .items()
                .iter()
                .any(|t| t.as_str() == Some("plan")),
            fault: matches!(r.at("fault"), Value::Bool(true)),
            rank: opt("rank"),
            release_due: opt("release_due").unwrap_or_default(),
            gates: held.join(" "),
        }
    }
}

impl Feed {
    fn parse(text: &str, detail_chars: usize, gates: &Gates) -> Option<Feed> {
        let v = json::parse(text.trim())?;
        let parents = match v.get("open_of") {
            Some(Value::Obj(p)) => Some(p.iter().map(|(k, _)| k.clone()).collect()),
            _ => None,
        };
        let sprint = rowfacts::sprint_rows(text)
            .iter()
            .filter_map(|l| {
                let (key, v) = l.strip_prefix("row\t")?.rsplit_once('\t')?;
                Some((key.to_string(), v.to_string()))
            })
            .collect();
        let mut rows = HashMap::new();
        for r in v.at("rows").items() {
            if matches!(r.at("id"), Value::Null) {
                continue;
            }
            let key = |k: &str| r.at(k).text();
            rows.insert(
                format!("{}\t{}\t{}", key("project"), key("owner"), key("id")),
                Extra::of(r, detail_chars, gates),
            );
        }
        Some(Feed {
            rows,
            parents,
            sprint,
            none: Extra::default(),
        })
    }

    fn extra(&self, project: &str, lane: &str, key: &str) -> &Extra {
        let id = format!("{project}\t{lane}\t{key}");
        self.rows.get(&id).unwrap_or(&self.none)
    }

    /// A row's `sprint` and `uncommitted` rank keys: 0 in an open sprint else 1, and 1 for a sprint
    /// row its window did not commit.
    fn sprint_of(&self, project: &str, key: &str) -> (&'static str, &'static str) {
        match self.sprint.get(&format!("{project}\t{key}")) {
            None => ("1", "0"),
            Some(v) if v == "2" => ("0", "1"),
            Some(_) => ("0", "0"),
        }
    }
}

/// `notes ptask`'s `list` as `key TAB row` lines: columns 3 and 4, the key the row's `id:` (which
/// outlives an edit to its text) when the row carries one.
pub(super) fn keyed_rows(list: &str) -> String {
    let mut out = Vec::new();
    for line in list.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        let cut = if f.len() == 1 {
            line.to_string()
        } else {
            f.iter()
                .skip(2)
                .take(2)
                .copied()
                .collect::<Vec<_>>()
                .join("\t")
        };
        let by_id = cut
            .split_once('\t')
            .and_then(|(_, row)| Some(format!("{}\t{row}", row_id(row)?)));
        out.push(by_id.unwrap_or(cut));
    }
    out.join("\n")
}

/// project_repo_path, only when it is a checkout here.
fn repo_of(map: Option<&project_map::Registry>, project: &str) -> Option<String> {
    let p = map?.repo_path(project)?;
    Path::new(p).is_dir().then(|| p.to_string())
}

/// The repo name the checkout's code is pushed to (the runner exporter's `repo` label),
/// else the checkout's own name.
fn pushed_as(dir: &str) -> String {
    let url = agent_core::forge::remote::git(dir, &["remote", "get-url", "origin"])
        .unwrap_or_else(|| dir.to_string());
    let url = agent_core::forge::remote::url_repo(url.trim());
    let name = url.rsplit('/').next().unwrap_or("");
    name.rsplit(':').next().unwrap_or("").to_string()
}

/// The `notes` call of a profile; the CLI's own default when it is empty.
pub(super) fn notes(profile: &str, words: &[&str]) -> String {
    let mut w = vec!["notes"];
    if !profile.is_empty() {
        w.extend(["--profile", profile]);
    }
    w.extend_from_slice(words);
    sys::read(&w, None).out
}

/// What every row of a pass is read against.
struct Pass<'a> {
    suggest: bool,
    judging: bool,
    off_say: bool,
    gates_failed: bool,
    gates: Gates,
    /// The board text the caller read, if it did.
    board: Option<&'a str>,
    /// judged-keys' lines, which hold their rows.
    held: HashSet<String>,
    idle: HashMap<String, String>,
    today: Today<'a>,
    regs: Regs,
    requested: Ere,
    observer: Ere,
    observer_any: bool,
    /// The verdicts in force, read once and only when an auth row asks.
    verdicts: OnceCell<Vec<Value>>,
    locks: Locks,
}

/// What one walk loads once.
struct Loaded {
    feed: Feed,
    workers: walk::Workers,
    ceiling: i64,
    kinds: Kinds,
    map: Option<project_map::Registry>,
    ladder: String,
}

/// One project board a walk reads.
struct Project<'a> {
    /// What every record of its boards carries.
    b: Board<'a>,
    /// pushed_as, read once; empty with no scope hold and no idle pool to match it.
    pushed: &'a str,
    draft: bool,
    /// Why no worker covers it, when it is on DISPATCH_OFF_PROJECTS.
    off: Option<String>,
    /// Worked on in the last day, which suggest marks so a gap in worker cover shows.
    active: bool,
}

/// One board row with what every walk reads of it.
struct Row<'a> {
    key: &'a str,
    text: &'a str,
    /// What on the human-merge list holds it: a tag or kind, or also a skip word.
    skip_tag: String,
    skip_full: String,
    cleanup: u8,
    kind: &'a str,
    scope: String,
}

/// What the walk found of an open row it lists.
struct Open<'a> {
    x: &'a Extra,
    off: String,
    gate_wait: String,
    f: Facts,
    taker: Taker,
}

/// The worker of an open row (its rank, name and tier), or why none takes it.
struct Taker {
    rank: String,
    worker: String,
    tier: String,
    nobody: String,
}

/// walk::facts' answer for a row.
struct Facts {
    own: String,
    tier: String,
    t3tier: String,
    wrank: String,
    worker: String,
    wtier: String,
    nobody: String,
    authpr: String,
    line: String,
    dsig: String,
    prio: String,
    priority: String,
    size: String,
}

impl Facts {
    fn read(rec: &str) -> Facts {
        let mut f = rec.split('\x1f').map(str::to_string);
        let mut next = || f.next().unwrap_or_default();
        Facts {
            own: next(),
            tier: next(),
            t3tier: next(),
            wrank: next(),
            worker: next(),
            wtier: next(),
            nobody: next(),
            authpr: next(),
            line: next(),
            dsig: next(),
            prio: next(),
            priority: next(),
            size: next(),
        }
    }
}

impl<'a> Pass<'a> {
    fn new(
        input: Input<'a>,
        (judging, suggest): (bool, bool),
        (today, observer): (&'a str, &str),
        verdicts: OnceCell<Vec<Value>>,
    ) -> Result<Pass<'a>, String> {
        // Unset is no empty list: a walk without the human-merge list would hold nothing.
        for hold in [
            "DISPATCH_T3_SKIP",
            "DISPATCH_T3_SKIP_WORDS",
            "DISPATCH_CLEANUP_NOT",
        ] {
            if std::env::var_os(hold).is_none() {
                return Err(format!("walk: {hold} is unset"));
            }
        }
        let ere = Ere::icase(observer);
        if !ere.ok() {
            return Err(format!(
                "walk: DISPATCH_T3_OBSERVER {observer:?} is no POSIX ERE"
            ));
        }
        Ok(Pass {
            suggest,
            judging,
            off_say: var("OFF_SAY") == "1",
            gates_failed: !var("GATES_FAILED").is_empty(),
            gates: Gates::parse(input.gates),
            board: input.board,
            held: input.held,
            idle: input
                .idle
                .lines()
                .filter_map(|l| l.split_once('\t'))
                .map(|(r, p)| (r.to_string(), p.to_string()))
                .collect(),
            today: Today::new(today)?,
            regs: Regs::new(),
            requested: Ere::new("(^| )#requested( |$)"),
            observer: ere,
            observer_any: observer.is_empty(),
            verdicts,
            locks: Locks::default(),
        })
    }

    fn run(&self, modes: &[Mode], out: &mut Vec<(Mode, Value)>) -> Result<i32, String> {
        // With the gates unread no board row starts: any row could carry one that is not clear.
        let modes: Vec<Mode> = modes
            .iter()
            .copied()
            .filter(|&m| !self.gates_failed || (self.suggest && m == Mode::Open))
            .collect();
        if modes.is_empty() {
            return Ok(0);
        }
        let loaded = match self.load(&modes)? {
            Ok(l) => l,
            Err(rc) => return Ok(rc),
        };
        for profile in var("DISPATCH_PROFILES").split_whitespace() {
            for l in notes(profile, &["projects"]).lines() {
                let mut f = l.split('\t').filter(|f| !f.is_empty());
                let (name, sheet) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
                if name.is_empty() {
                    continue;
                }
                self.project(&loaded, &modes, (profile, name, sheet), out);
            }
        }
        Ok(0)
    }

    /// What a walk reads once; the inner Err is the exit of a walk that cannot start.
    fn load(&self, modes: &[Mode]) -> Result<Result<Loaded, i32>, String> {
        let ceiling: i64 = number("UNATTENDED_TIER_CEILING")?;
        let workers = match walk::Workers::load(Path::new(&var("DISPATCH_WORKERS")), ceiling) {
            Ok(w) if !w.0.is_empty() => w,
            other => {
                if let Err(why) = other {
                    say(sys::TOOL, &why);
                }
                return Ok(Err(i32::from(modes.contains(&Mode::T3))));
            }
        };
        let Some(feed) = read_feed(
            crate::dispatch_constants::DISPATCH_DETAIL_CHARS,
            &self.gates,
            self.board,
        ) else {
            return Ok(Err(1));
        };
        let kinds = match load_kinds() {
            Ok(k) => k,
            Err(rc) => return Ok(Err(rc)),
        };
        let ladder = var("LAB_STAGES");
        if ladder.trim().is_empty() {
            say(
                sys::TOOL,
                "notes projects --stages printed nothing: no project stage can be read",
            );
        }
        Ok(Ok(Loaded {
            feed,
            workers,
            ceiling,
            kinds,
            map: project_map::Registry::from_path(&sys::map_path()),
            ladder,
        }))
    }

    /// The modes that read a project: all of them, but for one no worker covers only suggest's open
    /// listing, said under OFF_SAY when a walk of open rows leaves it out.
    fn modes_for(&self, modes: &[Mode], off: Option<&str>) -> Vec<Mode> {
        let Some(why) = off else {
            return modes.to_vec();
        };
        if self.suggest {
            return modes.iter().copied().filter(|&m| m == Mode::Open).collect();
        }
        if self.off_say && modes.contains(&Mode::Open) {
            say(sys::TOOL, why);
        }
        Vec::new()
    }

    fn project(
        &self,
        l: &Loaded,
        modes: &[Mode],
        (profile, name, sheet): (&str, &str, &str),
        out: &mut Vec<(Mode, Value)>,
    ) {
        let ladder: Vec<&str> = l.ladder.split_whitespace().collect();
        if ladder.is_empty() {
            return;
        }
        // No stage is the human's question; a draft below dev takes only its stage rows
        // (board::draft_scope).
        let Some(stage) = covered::stage(sheet, &ladder) else {
            return;
        };
        let draft = !covered::dispatchable(stage, &ladder);
        let off = covered::turned_off(&var("DISPATCH_OFF_PROJECTS"), name).then(|| off_why(name));
        let modes = self.modes_for(modes, off.as_deref());
        if modes.is_empty() {
            return;
        }
        let Some(repo) = repo_of(l.map.as_ref(), name) else {
            return;
        };
        let pushed = if self.idle.is_empty() && self.gates.scopes.is_empty() {
            String::new()
        } else {
            pushed_as(&repo)
        };
        let pidle = self.idle.get(&pushed).map_or("", String::as_str);
        let active = self.suggest && modes.contains(&Mode::Open) && committed_today(&repo);
        let p = Project {
            b: Board {
                profile,
                project: name,
                stage,
                repo: &repo,
                pidle,
            },
            pushed: &pushed,
            draft,
            off,
            active,
        };
        for mode in modes {
            let lanes: &[&str] = match mode {
                Mode::Open => &["human", "agent"],
                Mode::T3 => &["agent"],
            };
            for lane in lanes {
                self.board(l, &p, mode, lane, out);
            }
        }
    }

    /// One lane of one project: its rows, each parsed once, then each candidate added to `out`.
    fn board(&self, l: &Loaded, p: &Project, mode: Mode, lane: &str, out: &mut Vec<(Mode, Value)>) {
        let text = lane_rows(p, lane);
        let rows = open_rows(&text, p.draft);
        let texts: Vec<&str> = rows.iter().map(|r| r.2).collect();
        // A board whose kinds did not read starts nothing: a switched-off kind would start otherwise.
        let Some(kinds) = row_kinds(&texts) else {
            let why = format!("no {lane} row of {} starts this pass", p.b.project);
            say(sys::TOOL, &why);
            return;
        };
        let cleanup = var("DISPATCH_CLEANUP_PROJECTS")
            .split_whitespace()
            .any(|c| c == p.b.project);
        let (skip, words, cleanup_not) = (
            var("DISPATCH_T3_SKIP"),
            var("DISPATCH_T3_SKIP_WORDS"),
            var("DISPATCH_CLEANUP_NOT"),
        );
        let holds = Holds {
            skip: &skip,
            words: &words,
            cleanup_not: &cleanup_not,
            scopes: &self.gates.scopes,
            repo: p.pushed,
        };
        for (i, &(n, key, text)) in rows.iter().enumerate() {
            let kind = kinds.get(i).map(String::as_str).unwrap_or("");
            let value = if cleanup {
                l.kinds.cleanup(kind)
            } else {
                String::new()
            };
            let row = read_row(key, text, kind, &value, &holds);
            let object = match mode {
                Mode::Open => self.open(l, p, lane, &row),
                Mode::T3 => self.t3(l, p, &row, n),
            };
            match object {
                Some(Ok(v)) => out.push((mode, v)),
                Some(Err(e)) => eprintln!("fleet-dispatch: board row {key} left out: {e}"),
                None => {}
            }
        }
    }

    /// Why the row may not dispatch whatever the judge says: its kind is off, it is a
    /// parent (which closes when its children do), or a scope hold covers its work.
    fn off(&self, l: &Loaded, row: &Row) -> String {
        if l.kinds.off(row.kind) {
            return format!("kind {} is off", row.kind);
        }
        match &l.feed.parents {
            None => "no parent is known: the board feed has no open_of".into(),
            Some(p) if p.contains(row.key) => "a parent: open rows name it in #of/".into(),
            Some(_) => row.scope.clone(),
        }
    }

    fn facts(&self, l: &Loaded, lane: &str, row: &Row, details: &str) -> Facts {
        let rec = [
            row.key,
            row.text,
            &row.skip_tag,
            &row.skip_full,
            &row.cleanup.to_string(),
            details,
        ]
        .join("\x1f");
        Facts::read(&walk::facts(&l.workers, lane, l.ceiling, &rec))
    }

    fn is_held(&self, project: &str, lane: &str, key: &str, f: &Facts) -> bool {
        covered(&self.held, [project, lane, key], &f.line, &f.dsig)
    }

    /// A row the human-merge list holds may still pass the tier-3 gate under policy.md's
    /// auth-pr rule: its text names auth words alone, and its item carries the rule or its verdict in
    /// force is an auth-pr dispatch. Judging passes any such row, so the judge can name the rule.
    fn authpr(&self, project: &str, row: &Row, judging: bool) -> bool {
        let text = row_tags::said(row.text);
        super::verdicts::auth_words_only(
            text,
            &var("DISPATCH_T3_SKIP_WORDS"),
            &var("DISPATCH_T3_AUTHPR"),
        ) && (judging || self.pr_rule_verdict("auth-pr", project, "agent", row.key))
    }

    /// The row's item carries the rule as a tag, or the row's verdict in force is a
    /// dispatch under it.
    fn pr_rule_verdict(&self, rule: &str, project: &str, lane: &str, key: &str) -> bool {
        sys::show(key).is_some_and(|it| has_tag(&it, rule)) || {
            let all = self.verdicts.get_or_init(|| latest().unwrap_or_default());
            ruled(all, rule, project, lane, key)
        }
    }

    /// The worker that takes an open row; None for a row none takes that the walk does not list.
    fn taker(&self, p: &Project, row: &Row, f: &Facts) -> Option<Taker> {
        if p.off.is_none() && !f.worker.is_empty() {
            return Some(Taker {
                rank: f.wrank.clone(),
                worker: f.worker.clone(),
                tier: f.wtier.clone(),
                nobody: String::new(),
            });
        }
        // suggest shows the agent rows no worker takes too, after the ones one does.
        if !self.suggest || f.own != "agent" {
            return None;
        }
        let tier = if f.tier.is_empty() {
            "null".into()
        } else {
            f.tier.clone()
        };
        let nobody = match &p.off {
            Some(why) => why.clone(),
            None if !f.authpr.is_empty() && self.authpr(p.b.project, row, false) => {
                f.authpr.clone()
            }
            None => f.nobody.clone(),
        };
        Some(Taker {
            rank: "99".into(),
            worker: String::new(),
            tier,
            nobody,
        })
    }

    /// One open row as a candidate (cmd_candidates); None when it is none.
    fn open(
        &self,
        l: &Loaded,
        p: &Project,
        lane: &str,
        row: &Row,
    ) -> Option<Result<Value, String>> {
        let x = l.feed.extra(p.b.project, lane, row.key);
        if x.plan && !self.suggest {
            return None;
        }
        let off = self.off(l, row);
        let mut gate_wait = self.gates.wait(&x.gates, row.key);
        let mut free = off.is_empty() && gate_wait.is_empty();
        if !free && !self.suggest {
            return None;
        }
        let f = self.facts(l, lane, row, x.details());
        if self.is_held(p.b.project, lane, row.key, &f) {
            return None;
        }
        if free {
            gate_wait = self.file_wait(p.b.project, row, x, &f.priority);
            free = gate_wait.is_empty();
        }
        if !free && !self.suggest {
            return None;
        }
        let taker = self.taker(p, row, &f)?;
        let open = Open {
            x,
            off,
            gate_wait,
            f,
            taker,
        };
        Some(self.open_object(l, p, row, open))
    }

    /// The file lock the row's start would meet (promote's past_files), empty for none, as for a plan row.
    /// A queue that did not read adds none here: the promote reads it again and refuses.
    fn file_wait(&self, project: &str, row: &Row, x: &Extra, priority: &str) -> String {
        if x.plan || crate::links_rules::row_plan(&x.brief).is_some() {
            return String::new();
        }
        let task = with_brief(&row_task(row.text), &x.brief);
        let tags = row_item_tags("", row.text, &task);
        let wait = self.locks.wait(&Work {
            project,
            id: row.key,
            task: &task,
            tags: &tags,
            priority,
        });
        wait.ok()
            .flatten()
            .map_or_else(String::new, |why| format!("waits on {why}"))
    }

    /// The candidate object of an open row the walk lists.
    fn open_object(&self, l: &Loaded, p: &Project, row: &Row, open: Open) -> Result<Value, String> {
        let Open {
            x,
            off,
            gate_wait,
            f,
            taker: t,
        } = open;
        let (sprint, uncommitted) = l.feed.sprint_of(p.b.project, row.key);
        let fgates = if f.own == "agent" && gate_wait.is_empty() {
            x.gates.as_str()
        } else {
            ""
        };
        let cleanup = row.cleanup.to_string();
        let rest = [
            bit(x.plan),
            &f.line,
            &f.prio,
            &f.priority,
            &t.tier,
            &t.worker,
            &t.rank,
            &cleanup,
            sprint,
            uncommitted,
            &t.nobody,
            row.kind,
            l.kinds.rank_of(row.kind),
            bit(x.fault),
            &f.size,
            &off,
            x.rank.as_deref().unwrap_or("null"),
            &x.gates,
            &gate_wait,
            &x.release_due,
            &f.own,
            signed_mark(fgates),
        ];
        let record = record(row, x, &f, &rest);
        let mut v = open_row(&p.b, &Value::Bool(p.active), &record)?;
        rank_fields(&mut v, &self.today, &self.regs);
        Ok(v)
    }

    /// Whether a worker may not take an agent-lane row because of tier alone: no tier tag below 3,
    /// not on the human-merge list and not the human's, save an auth row (authpr).
    fn tier_alone(&self, l: &Loaded, p: &Project, row: &Row, x: &Extra, f: &Facts) -> bool {
        let body = row.text.strip_prefix("- [ ] ").unwrap_or(row.text);
        (f.tier.is_empty() || f.tier == "3")
            && row.skip_tag.is_empty()
            && row_tags::owner(body, "agent") != "human"
            && !x.plan
            && self.off(l, row).is_empty()
            // A gated row starts with no verdict (picks.rs), so only a #tier/3 tag makes one tier 3
            // here; an untagged one stays with the worker path, where the board worker takes it.
            && (x.gates.is_empty()
                || (self.gates.wait(&x.gates, row.key).is_empty() && f.tier == "3"))
            && !self.is_held(p.b.project, "agent", row.key, f)
            // last: it reads the row's item and the verdicts
            && (row.skip_full.is_empty() || self.authpr(p.b.project, row, self.judging))
    }

    /// One open agent-lane row only tier keeps from a worker; None when it is none.
    fn t3(
        &self,
        l: &Loaded,
        p: &Project,
        row: &Row,
        order: usize,
    ) -> Option<Result<Value, String>> {
        let x = l.feed.extra(p.b.project, "agent", row.key);
        let f = self.facts(l, "agent", row, x.details());
        if !self.tier_alone(l, p, row, x, &f) {
            return None;
        }
        let (sprint, uncommitted) = l.feed.sprint_of(p.b.project, row.key);
        let (order, cleanup) = (order.to_string(), row.cleanup.to_string());
        let rest = [
            row.text.strip_prefix("- [ ] ").unwrap_or(row.text),
            &f.line,
            &f.prio,
            &f.priority,
            &order,
            &f.size,
            &cleanup,
            x.rank.as_deref().unwrap_or("null"),
            sprint,
            uncommitted,
            &x.gates,
            &f.t3tier,
            signed_mark(&x.gates),
        ];
        let record = record(row, x, &f, &rest);
        let observer = (&self.requested, &self.observer, self.observer_any);
        Some(t3_row(&p.b, observer, &record))
    }
}

/// A number the steering vars must carry.
pub(super) fn number<T: std::str::FromStr>(name: &str) -> Result<T, String> {
    var(name)
        .parse()
        .map_err(|_| format!("walk: {name} is no number"))
}

fn bit(b: bool) -> &'static str {
    if b {
        "1"
    } else {
        "0"
    }
}

/// A candidate record (rank.rs open_row, t3_row): the fields every walk leads with, then its own.
fn record<'a>(row: &Row<'a>, x: &'a Extra, f: &'a Facts, rest: &[&'a str]) -> Vec<&'a str> {
    let mut r = vec![row.key, row.text, x.details(), &f.dsig, bit(x.planned)];
    r.extend_from_slice(rest);
    r
}

/// `signed` as a record field: `1`, else empty.
fn signed_mark(gates: &str) -> &'static str {
    if signed(gates, &agent_core::asks::root()) {
        "1"
    } else {
        ""
    }
}

/// The board feed from `given`, or read when none is, said when it cannot be read (None) or knows
/// no parent.
fn read_feed(detail_chars: usize, gates: &Gates, given: Option<&str>) -> Option<Feed> {
    let read;
    let text = match given {
        Some(text) => Some(text),
        None => {
            read = sys::read(&["notes", "board", "--json"], None);
            read.ok().then_some(read.out.as_str())
        }
    };
    let feed = text.and_then(|t| Feed::parse(t, detail_chars, gates));
    match &feed {
        None => say(
            sys::TOOL,
            "notes board --json failed, so no board row starts this pass",
        ),
        Some(f) if f.parents.is_none() => say(sys::TOOL, "notes board --json has no open_of, so no parent row is known and no board row starts this pass (an old notes? notes-bootstrap --build-only)"),
        Some(_) => {}
    }
    feed
}

/// Whether the row's verdict in force is a dispatch under `rule`.
pub(super) fn ruled(verdicts: &[Value], rule: &str, project: &str, lane: &str, key: &str) -> bool {
    verdicts.iter().any(|v| {
        let is = |k: &str, want: &str| v.at(k).as_str() == Some(want);
        is("project", project)
            && is("owner", lane)
            && is("key", key)
            && is("verdict", "dispatch")
            && is("rule", rule)
    })
}

/// Whether `repo` took a commit in the last 24 hours, suggest's `active`.
fn committed_today(repo: &str) -> bool {
    let args = ["log", "-1", "--since=24.hours", "--format=%h"];
    agent_core::forge::remote::git(repo, &args).is_some_and(|h| !h.trim().is_empty())
}

/// The kind registry; the Err is the exit for one that does not parse.
pub(super) fn load_kinds() -> Result<Kinds, i32> {
    let file = PathBuf::from(sys::or_home(
        "DISPATCH_KINDS",
        ".config/fleet-dispatch/kinds.json",
    ));
    if std::fs::File::open(&file).is_err() {
        say(
            sys::TOOL,
            &format!(
                "no kind registry at {}: every kind ranks alike and dispatches",
                file.display()
            ),
        );
    }
    Kinds::load(&file).map_err(|why| {
        say(sys::TOOL, &why);
        crate::dispatch_conf::EX_CONFIG
    })
}

/// A lane's rows as `key TAB row` lines, as `notes ptask` lists them.
fn lane_rows(p: &Project, lane: &str) -> String {
    let words: &[&str] = if lane == "agent" {
        &["ptask", p.b.project, "--owner", "agent", "list"]
    } else {
        &["ptask", p.b.project, "list"]
    };
    keyed_rows(&notes(p.b.profile, words))
}

/// The open rows of a listed board, each with its place on it (newest first, over every line with a
/// key); a draft project's are those of its stage rollup.
fn open_rows(text: &str, draft: bool) -> Vec<(usize, &str, &str)> {
    let scope: HashSet<String> = if draft {
        board::draft_scope(text).into_iter().collect()
    } else {
        HashSet::new()
    };
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start_matches('\t');
            let (key, row) = line.split_once('\t').unwrap_or((line, ""));
            (!key.is_empty()).then(|| (key, row.trim_matches('\t')))
        })
        .enumerate()
        .map(|(i, (key, row))| (i + 1, key, row))
        .filter(|(_, key, row)| row.starts_with("- [ ]") && (!draft || scope.contains(*key)))
        .collect()
}

/// A board row with its holds read (row-holds' rules, in process).
fn read_row<'a>(
    key: &'a str,
    text: &'a str,
    kind: &'a str,
    cleanup: &str,
    holds: &Holds,
) -> Row<'a> {
    let (skip_tag, skip_full) = t3_skips(text, kind, holds);
    Row {
        key,
        text,
        skip_tag,
        skip_full,
        cleanup: cleanup_of(text, cleanup, holds),
        kind,
        scope: if holds.scopes.is_empty() {
            String::new()
        } else {
            scope_off(key, text, holds)
        },
    }
}

/// A judged-keys line still covers the row: its line and details, its line whatever the details, or a
/// failure's "*" for both.
fn covered(held: &HashSet<String>, row: [&str; 3], line: &str, dsig: &str) -> bool {
    let k = row.map(json::tsv_escape).join("\t");
    [(line, dsig), (line, "*"), ("*", "*")]
        .iter()
        .any(|(l, d)| held.contains(&format!("{k}\t{l}\t{d}")))
}

/// latest_verdicts over the caller's VERDICTS file (all_open reads /dev/null), else the
/// store's.
pub(super) fn latest() -> Result<Vec<Value>, i32> {
    let file = sys::var("VERDICTS").map(PathBuf::from);
    Ok(verbs::latest(file)?
        .iter()
        .filter_map(|l| json::parse(l))
        .collect())
}

/// ROW_JQ's usable: a dispatch or skip whose rule the policy still has.
pub(super) fn usable(verdict: &str, rule: &str, rules: &[String]) -> bool {
    matches!(verdict, "dispatch" | "skip") && rules.iter().any(|r| r == rule)
}

/// judged_keys: the verdict in force on each row (latest_verdicts, the one picks reads): made under
/// the current policy, or a dispatch or skip whose rule the policy still has, checked against the row
/// by held. A row its failures hold is held whatever changed ("*"). A verdict with no dsig holds
/// whatever the details. An `error` holds nothing. Every in-force verdict held before: a row edited
/// A -> B -> A read judged on A's old verdict while picks read B's, so it was neither judged again
/// nor picked (ucp-4659, ar-10761).
pub(super) fn judged_keys() -> Result<Vec<String>, i32> {
    let verdicts = latest()?;
    if verdicts.is_empty() {
        return Ok(Vec::new());
    }
    let sig = verbs::sig()?;
    let rules = crate::judge::rules(Path::new(&var("DISPATCH_POLICY")));
    Ok(judged_lines(&verdicts, &sig, &rules))
}

/// The row line and details verdict `v` covers while it is in force ("*" is any), the one rule of
/// judged_keys and row-state. With no `sig` a verdict holds by its rule alone.
pub(super) fn in_force(v: &Value, sig: Option<&str>, rules: &[String]) -> Option<(String, String)> {
    let text = |k: &str| v.at(k).as_str().unwrap_or("");
    let verdict = text("verdict");
    let current = || {
        let policy = v.at("policy").as_str();
        (policy.is_some() && policy == sig) || usable(verdict, text("rule"), rules)
    };
    match verdict {
        "failed" => Some(("*".into(), "*".into())),
        "error" => None,
        _ => current().then(|| (or_text(v, "line", ""), or_text(v, "dsig", "*"))),
    }
}

fn judged_lines(verdicts: &[Value], sig: &str, rules: &[String]) -> Vec<String> {
    let cell = |v: &Value, k: &str| json::tsv_escape(&or_text(v, k, ""));
    verdicts
        .iter()
        .filter_map(|v| {
            let (line, dsig) = in_force(v, Some(sig), rules)?;
            let (line, dsig) = (json::tsv_escape(&line), json::tsv_escape(&dsig));
            let [p, o, k] = ["project", "owner", "key"].map(|f| cell(v, f));
            Some(format!("{p}\t{o}\t{k}\t{line}\t{dsig}"))
        })
        .collect()
}

/// load_pool_idle: the repos whose CI runs on a pool that sits idle, by the classes file's
/// `idle_pool` knob; nothing with no knob, and said when Prometheus does not answer.
fn idle_repos(classes: &str) -> Vec<String> {
    let Some((pools, below)) = std::fs::read_to_string(classes)
        .ok()
        .as_deref()
        .and_then(rowfacts::idle_pool_cfg)
    else {
        return Vec::new();
    };
    let re = agent_core::prom::label_re(&pools).unwrap_or_default();
    if re.is_empty() {
        return Vec::new();
    }
    // The comparison keeps only the idle pools; one with no slots divides to NaN or +Inf, which it drops.
    let ask = |q: String| {
        agent_core::prom::q(&q, None)
            .ok()
            .and_then(|a| json::parse(a.trim()))
    };
    let idle = ask(format!(
        "cc:pool_busy{{pool=~\"{re}\"}} / cc:pool_slots{{pool=~\"{re}\"}} < {below}"
    ));
    let answers = idle.and_then(|idle| {
        let wf = ask(format!(
            "count by (pool, repo) (github_pool_workflow{{pool=~\"{re}\"}})"
        ))?;
        Some(rowfacts::pool_idle(&idle, &wf))
    });
    answers.unwrap_or_else(|| {
        say(
            sys::TOOL,
            "idle pool: prometheus did not answer, so no row ranks for an idle pool",
        );
        Vec::new()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listed_row_is_keyed_by_its_id_else_its_text() {
        let list = "1\ta\told text\t- [ ] one <!-- since:1 id:gm-7 x -->\n\
                    2\tb\ttwo\t- [ ] two\n\
                    3\tc\tsee id:gm-9\t- [ ] see <!-- id:gm-9 --> later\n";
        assert_eq!(
            keyed_rows(list),
            "gm-7\t- [ ] one <!-- since:1 id:gm-7 x -->\n\
             two\t- [ ] two\n\
             see id:gm-9\t- [ ] see <!-- id:gm-9 --> later"
        );
    }

    #[test]
    fn a_gate_holds_until_clear_and_a_grant_is_read_by_its_row() {
        let g = Gates::parse(
            "res\trepo\t-\t\x1ehold/a\x1fpending\x1fw\x1fq\x1fwaits for a\n\
             hold/a@gm-1\x1fclear\x1f\x1f\x1f\n\
             at/x\x1fclear\x1f\x1f\x1f",
        );
        assert_eq!(g.scopes, "res\trepo\t-\t");
        assert_eq!(g.wait("hold/a at/x", "gm-2"), "waits for a");
        assert_eq!(g.wait("hold/a", "gm-1"), "");
        assert_eq!(g.wait("ask/q at/x", "gm-2"), "waits on ask/q");
        assert_eq!(g.of("hold/a", "gm-2"), Some(("pending", "w")));
        assert_eq!(g.of("hold/a", "gm-1"), Some(("clear", "")));
        assert_eq!(g.of("ask/q", "gm-1"), None);
        assert!(!g.secret_waits());
        assert!(Gates::parse("\x1erbw/k\x1fpending\x1f\x1f\x1f").secret_waits());
    }

    #[test]
    fn only_a_named_option_or_a_human_sheet_answer_signs() {
        let scratch = crate::test_util::Scratch::new("signed");
        let root = scratch.0.as_path();
        for (id, question) in [("bare", "q?"), ("sheet", "Decision sheet: rows")] {
            let body = format!("id: {id}\nstatus: answered\nanswered_by: human\nkind: question\nanswer: a\nquestion: {question}\noptions: a|b\n");
            crate::test_util::write(&root.join(format!("game/{id}.md")), &body);
        }
        assert!(signed("ask/a1/yes", root));
        assert!(signed("at/2026 ask/sheet", root));
        for g in [
            "ask/bare",
            "ask/unfiled",
            "ask/a1/left",
            "ask/a1/line",
            "ask/a1/project",
            "ask/a/b/c",
            "ask/",
            "hold/x",
            "",
        ] {
            assert!(!signed(g, root), "{g}");
        }
    }

    #[test]
    fn a_judged_key_covers_its_row_by_line_and_details() {
        let held: HashSet<String> = ["k1\tL\tD", "k2\tL\t*", "k3\t*\t*"]
            .iter()
            .map(|l| format!("p\tagent\t{l}"))
            .collect();
        let is = |key, line, dsig| covered(&held, ["p", "agent", key], line, dsig);
        assert!(is("k1", "L", "D") && is("k2", "L", "E") && is("k3", "M", "E"));
        assert!(!is("k1", "L", "E") && !is("k1", "M", "D") && !is("k2", "M", "E"));
        assert!(!covered(&held, ["p", "human", "k3"], "M", "E"));
    }

    #[test]
    fn a_verdict_holds_by_its_policy_its_rule_or_its_failure() {
        let v: Vec<Value> = [
            r#"{"project":"p","owner":"agent","key":"a","verdict":"failed"}"#,
            r#"{"project":"p","owner":"agent","key":"b","verdict":"error","policy":"S"}"#,
            r#"{"project":"p","owner":"agent","key":"c","verdict":"skip","policy":"S","line":"L"}"#,
            r#"{"project":"p","owner":"agent","key":"d","verdict":"skip","policy":"old","rule":"fits","line":"L","dsig":"D"}"#,
            r#"{"project":"p","owner":"agent","key":"e","verdict":"skip","policy":"old","rule":"gone"}"#,
        ]
        .iter()
        .map(|l| json::parse(l).unwrap())
        .collect();
        assert_eq!(
            judged_lines(&v, "S", &["fits".to_string()]),
            [
                "p\tagent\ta\t*\t*",
                "p\tagent\tc\tL\t*",
                "p\tagent\td\tL\tD"
            ]
        );
    }
}
