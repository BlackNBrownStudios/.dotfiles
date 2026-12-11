//! Release windows (`stages.md`, "Release windows"): the rows a version commits to when it
//! opens, the interrupt lane that is the only way into a focus project's open window, and the
//! score its cut writes into the frozen note.
//!
//! A window is one file, `<project>/sprints/<vX.Y.Z>.md`. Its `## Committed` section is the
//! snapshot: one line per row with the row's id kept, under a head marker with the day the
//! window opened and the day it is due. The cut reads it back to count what was delivered,
//! carried, dropped and interrupted, and writes the result as `## Score` in the same file; the
//! frozen version note only links to it. Nothing else is stored: carried is the
//! committed rows still open at the cut (the rows `carry_open` stamps `carried:N`) or deferred
//! to a later version.

use crate::epics::Index;
use crate::md;
use crate::project_sweep;
use crate::project_tasks;
use crate::projects;
use crate::sheet::{self, V};
use anyhow::Result;
use chrono::NaiveDate;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

mod score;
pub(crate) use score::*;

mod history;
pub(crate) use history::*;

/// The sprint file section holding a window's committed rows.
const COMMITTED: &str = "Committed";
/// The sprint file section holding a window's score, written by its cut.
const SCORE: &str = "Score";
/// The directory of a project holding one file per window.
pub(crate) const SPRINTS_DIR: &str = "sprints";
/// The tag a row carries when it entered a frozen window after it opened.
const INTERRUPT: &str = "#interrupt";
const HEAD: &str = "<!-- window:";
/// Closes the committed rows, so a line added under them later is not read as committed.
const END: &str = "<!-- /window -->";

/// A row's identity across both lanes and the agent note: its id, else its text key.
fn key(line: &str) -> String {
    md::row_id(line).unwrap_or_else(|| md::task_key(&md::drop_tag(line, INTERRUPT)))
}

/// A `## Committed` line (`- <text> <!-- id:x -->`) read as the row it was.
fn snapshot_row(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("- ")?;
    Some(format!("- [ ] {rest}"))
}

fn has_interrupt(line: &str) -> bool {
    md::find_hashtags(line).iter().any(|t| t == "interrupt")
}

/// Is `line` in the window `keys` holds: one of its committed rows, or a row that entered through
/// the interrupt lane. The rows the agent board's Sprint tier keeps (`project_sweep::tier`).
pub(crate) fn holds(keys: &HashSet<String>, line: &str) -> bool {
    has_interrupt(line) || keys.contains(&key(line))
}

/// What a window committed to, read back from its agent note.
#[derive(Debug)]
pub(crate) struct Snapshot {
    pub opened: NaiveDate,
    pub due: Option<NaiveDate>,
    /// The cut a sprint lock set ([`lock_sprint`]); a window recorded at a cut has none.
    pub cut: Option<chrono::NaiveDateTime>,
    /// The moment a sprint lock was taken; `None` for a window recorded at a cut, or locked
    /// before the head carried it.
    pub locked: Option<chrono::NaiveDateTime>,
    /// When a queued sprint ([`queue_sprint`]) starts: the cut of the window before it. `None` for
    /// a sprint that started when it was locked, or a window recorded at a cut.
    pub start: Option<chrono::NaiveDateTime>,
    /// The sessions dispatch may run its rows in at once (`slots=`, [`set_slots`]); `None` for a
    /// sprint locked without `--slots`, whose rows dispatch starts as it always has.
    pub slots: Option<u32>,
    pub keys: HashSet<String>,
    /// The committed lines in snapshot order, read as rows (`- [ ] <text> <!-- id:x -->`).
    pub rows: Vec<String>,
}

impl Snapshot {
    /// When the window ends: its sprint lock's cut, else the end of its due day.
    fn end(&self) -> Option<chrono::NaiveDateTime> {
        self.cut.or_else(|| self.due.map(day_end))
    }
}

/// The rows of version `cur` in one project: open and closed, both lanes plus the rows the
/// Done window already rolled into the agent note. Untagged epics span releases, so they are
/// never committed or counted (`gated_rows`).
#[derive(Debug, Default)]
pub(crate) struct Rows {
    pub open: Vec<String>,
    /// How many of `open`, from the front, are the project's own (human) sheet's rows.
    pub human: usize,
    pub closed: Vec<String>,
    /// Open rows aimed at a later version: a committed row deferred there was carried.
    pub later: Vec<String>,
}

/// The project whose window holds project `dir`'s rows: the parent that versions it
/// ([`projects::version_parent_dir`]), else itself. A game's new rows freeze, wait and are held
/// by the playground's sprint.
pub(crate) fn home(dir: &Path) -> PathBuf {
    projects::version_parent_dir(dir).unwrap_or_else(|| dir.to_path_buf())
}

/// Project `dir` and the projects it versions ([`projects::version_child_dirs`]): the sheets one
/// window reads, `dir` first.
fn family(dir: &Path) -> Vec<PathBuf> {
    std::iter::once(dir.to_path_buf())
        .chain(projects::version_child_dirs(dir))
        .collect()
}

fn rows_of(dir: &Path, cur: V, ix: &Index) -> Rows {
    let mut r = Rows::default();
    // A queued version holds only the rows tagged for it: every untagged row is the open one's.
    let queued = is_queued(dir, cur);
    let mine = |l: &str| !queued || sheet::target(l) == Some(cur);
    let homes = family(dir);
    let humans = homes.len();
    let lanes = homes
        .iter()
        .cloned()
        .chain(homes.iter().map(|d| projects::agent_dir(d)));
    for (i, lane) in lanes.enumerate() {
        let content = project_tasks::task_sheet(&lane)
            .and_then(|p| fs::read_to_string(p).ok())
            .unwrap_or_default();
        r.open.extend(
            sheet::current_rows(&content, Some(cur))
                .into_iter()
                .map(|(_, l)| l.to_string())
                .filter(|l| ix.counts(l) && mine(l)),
        );
        if i + 1 == humans {
            r.human = r.open.len();
        }
        let lines: Vec<&str> = content.lines().collect();
        r.later.extend(
            lines
                .iter()
                .filter(|l| md::is_open_task(l) && sheet::is_later(l, Some(cur)))
                .map(|l| l.to_string()),
        );
        r.closed.extend(
            project_tasks::done_rows_of(&content, Some(cur))
                .into_iter()
                .map(|rg| lines[rg.start].to_string())
                .filter(|l| mine(l)),
        );
    }
    // A child's swept Done rows sit in its own note of this version (its agent board archives
    // under the open version it reads, the parent's).
    for home in &homes {
        let note = fs::read_to_string(projects::agent_note_path(home, &projects::fmt_version(cur)))
            .unwrap_or_default();
        r.closed.extend(project_tasks::note_done_rows(&note));
    }
    r.closed.retain(|l| ix.counts(l));
    r.later.retain(|l| ix.counts(l));
    r
}

/// [`rows_of`] plus the committed rows it cannot find: a row closed and swept into another
/// version's agent note (the done archive) is looked up by its id there, so it still counts as
/// delivered instead of dropping out of the window (ar-3826).
fn rows_for(dir: &Path, cur: V, ix: &Index, snap: &Snapshot) -> Rows {
    let mut r = rows_of(dir, cur, ix);
    let seen: HashSet<String> = r
        .open
        .iter()
        .chain(&r.closed)
        .chain(&r.later)
        .map(|l| key(l))
        .collect();
    let mut lost: HashSet<&String> = snap.keys.iter().filter(|k| !seen.contains(*k)).collect();
    if lost.is_empty() {
        return r;
    }
    let ver = projects::fmt_version(cur);
    for home in family(dir) {
        let notes = projects::version_notes(&projects::agent_dir(&home).join("versions"));
        for (v, path) in notes {
            if projects::fmt_version(v) == ver {
                continue;
            }
            let note = fs::read_to_string(path).unwrap_or_default();
            for l in project_tasks::note_done_rows(&note) {
                if lost.remove(&key(&l)) {
                    r.closed.push(l);
                }
            }
        }
    }
    r
}

/// Is version `v` past the project's open version: a queued window ([`queue_sprint`]) until the
/// open version rolls and `v` opens. Derived, never stored, so a roll rewrites nothing.
pub(crate) fn is_queued(dir: &Path, v: V) -> bool {
    projects::open_version(dir).is_some_and(|o| v > o)
}

/// The `## Committed` section for `open`: the head marker, then one line per row, and how many.
/// The moments are a sprint lock's `cut=`, `locked=` and a queued sprint's `start=`.
fn section(
    open: &[String],
    opened: NaiveDate,
    due: Option<NaiveDate>,
    moments: [(&str, Option<&str>); 3],
) -> (String, usize) {
    let due = due.map_or_else(|| "-".to_string(), |d| d.to_string());
    let stamps: String = moments
        .iter()
        .filter_map(|(k, v)| v.map(|v| format!(" {k}={v}")))
        .collect();
    let mut seen = HashSet::new();
    let rows: Vec<String> = open
        .iter()
        .filter(|l| seen.insert(key(l)))
        .map(|l| {
            let line = format!("- {}", md::task_text(l));
            match md::row_id(l) {
                Some(id) => md::add_marker(&line, &format!("id:{id}")),
                None => line,
            }
        })
        .collect();
    let body = format!(
        "## {COMMITTED}\n{HEAD} opened={opened} due={due}{stamps} -->\n{}{END}\n",
        rows.iter().map(|r| format!("{r}\n")).collect::<String>()
    );
    (body, rows.len())
}

/// Record the rows version `cur` commits to in its agent note, once. Returns how many, or
/// `None` when the window already has its snapshot: a window opens once, and a second
/// snapshot would quietly count mid-window adds as committed.
///
/// A window commits only what fits it. The agent lane fills its [`capacity`] the way the agent
/// board fills (`project_sweep::fit`: pinned rows, then `#requested` and fault rows, then sheet order, at least
/// the board floor); the human lane has no measured pace, so only its pinned rows (in progress,
/// `#urgent`, due soon) go in. The rest stay open on the version uncommitted, so the score counts
/// the sprint and not the whole backlog, and the cut carries them as it carries every open row.
pub(crate) fn record(
    dir: &Path,
    project: &str,
    cur: V,
    opened: NaiveDate,
    due: Option<NaiveDate>,
    ix: &Index,
) -> Result<Option<usize>> {
    if read(dir, cur).is_some() {
        return Ok(None);
    }
    // A row still waiting at the window's end (its due day's) cannot land in it, so it is no part
    // of the promise, nor a row a cut would hold on (ar-3833). A window with no due day has no end
    // to land by: a gate from its first day on waits.
    let end = due.map_or_else(|| opened.and_time(chrono::NaiveTime::MIN), day_end);
    let open = open_ids(dir);
    let landing = |l: &&String| !waiting(l, opened, end, &open, &HashSet::new());
    let (human, agent) = lanes(dir, cur, ix);
    let human: Vec<&str> = human.iter().filter(landing).map(String::as_str).collect();
    let agent: Vec<&str> = agent.iter().filter(landing).map(String::as_str).collect();
    let fitted = |lines: &[&str], budget: u32, floor: usize| -> Vec<String> {
        let fits = project_sweep::fit(lines, budget, floor, opened, Some(cur));
        lines
            .iter()
            .zip(fits)
            .filter(|&(_, f)| f)
            .map(|(l, _)| l.to_string())
            .collect()
    };
    let floor = crate::config::sheet_shape().agent_board_floor;
    let mut committed = fitted(&human, 0, 0);
    committed.extend(fitted(&agent, capacity(dir, opened, due), floor));
    let (body, n) = section(
        &committed,
        opened,
        due,
        [("cut", None), ("locked", None), ("start", None)],
    );
    write_section(dir, project, cur, &body)?;
    Ok(Some(n))
}

/// Version `cur`'s open rows by lane, human then agent, one slot per row: a row on both sheets
/// is the agent board's, which the capacity measures.
fn lanes(dir: &Path, cur: V, ix: &Index) -> (Vec<String>, Vec<String>) {
    let rows = rows_of(dir, cur, ix);
    let (human, agent) = rows.open.split_at(rows.human);
    let mut seen = HashSet::new();
    let agent: Vec<String> = agent
        .iter()
        .filter(|l| seen.insert(key(l)))
        .cloned()
        .collect();
    let human: Vec<String> = human
        .iter()
        .filter(|l| seen.insert(key(l)))
        .cloned()
        .collect();
    (human, agent)
}

/// The sprint file of version `v` in project `dir`: `<project>/sprints/<vX.Y.Z>.md`.
pub(crate) fn sprint_path(dir: &Path, v: V) -> PathBuf {
    dir.join(SPRINTS_DIR)
        .join(format!("{}.md", projects::fmt_version(v)))
}

/// A sprint file's first lines, before any section.
fn sprint_header(project: &str, ver: &str) -> String {
    format!("# {project} {ver} sprint\n")
}

/// Set section `heading` of the sprint file at `path` to `body`: an earlier section of that name
/// is removed, and the new one goes at the end. The file is created with its header when absent.
fn put_section(path: &Path, project: &str, ver: &str, heading: &str, body: &str) -> Result<()> {
    let note = match fs::read_to_string(path) {
        Ok(n) => n,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            sprint_header(project, ver)
        }
        Err(e) => return Err(e.into()),
    };
    let lines: Vec<&str> = note.lines().collect();
    let kept = match md::section_span(&lines, heading) {
        Some(span) => [&lines[..span.start - 1], &lines[span.end..]]
            .concat()
            .join("\n"),
        None => note.clone(),
    };
    md::write_atomic(path, &format!("{}\n\n{body}", kept.trim_end()))
}

/// Set the version's `## Committed` section in its sprint file to `body`.
fn write_section(dir: &Path, project: &str, cur: V, body: &str) -> Result<()> {
    put_section(
        &sprint_path(dir, cur),
        project,
        &projects::fmt_version(cur),
        COMMITTED,
        body,
    )
}

/// What [`lock_sprint`] or [`queue_sprint`] committed: the version, rows, the capacity they
/// filled, how many rows the snapshot it replaced held, the pinned rows (`#urgent` or in
/// progress) too heavy for what was left, when it starts, and the cut.
#[derive(Debug)]
pub(crate) struct Locked {
    pub version: V,
    pub rows: usize,
    pub capacity: u32,
    pub replaced: usize,
    pub pinned_left_out: usize,
    pub start: chrono::NaiveDateTime,
    pub cut: chrono::NaiveDateTime,
}

/// The `cut=` stamp in a sprint's head.
pub(crate) const CUT_FORMAT: &str = "%Y-%m-%dT%H:%M";

/// The longest sprint `--hours` takes: a month. A longer window is a cut window, not a sprint.
pub(crate) const MAX_SPRINT_MINUTES: u32 = 30 * 24 * 60;

/// The end of day `d`: the first moment of the next.
fn day_end(d: NaiveDate) -> chrono::NaiveDateTime {
    (d + chrono::Duration::days(1)).and_time(chrono::NaiveTime::MIN)
}

/// The row ids open on either of project `dir`'s sheets: the rows an `#after/` gate still waits on.
fn open_ids(dir: &Path) -> HashSet<String> {
    let homes = family(dir);
    homes
        .iter()
        .cloned()
        .chain(homes.iter().map(|d| projects::agent_dir(d)))
        .filter_map(|lane| project_tasks::task_sheet(&lane))
        .filter_map(|p| fs::read_to_string(p).ok())
        .flat_map(|c| {
            c.lines()
                .filter(|l| md::is_open_task(l))
                .filter_map(md::row_id)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Is row `line` still waiting at `cut`, so it cannot land by it: behind `#after/<id>` of a row in
/// `open` and not in `landed`, or held by an `#at/` gate (`#at/<HHMM>` read on `today`) that opens
/// at or after `cut` or that it cannot read. A window's snapshot ([`record`], [`lock_sprint`])
/// leaves such a row out, and [`admit`] sends an urgent one on to the next window, the one it can
/// ship in.
fn waiting(
    line: &str,
    today: NaiveDate,
    cut: chrono::NaiveDateTime,
    open: &HashSet<String>,
    landed: &HashSet<String>,
) -> bool {
    let head = line.split("<!--").next().unwrap_or(line);
    head.split_whitespace().any(|w| {
        (w.strip_prefix("#at/")
            .is_some_and(|at| crate::at_gate::opens(at, today).is_none_or(|at| at >= cut)))
            || w.strip_prefix("#after/")
                .is_some_and(|id| open.contains(id) && !landed.contains(id))
    })
}

/// Lock version `cur`'s window as a sprint of `minutes` from `now`: the human's call
/// (`--commit <name> --hours <h>`), so unlike [`record`] it replaces an earlier snapshot, and a
/// week-long window can be cut down to what lands by the cut. The capacity is the agent lane's
/// shipped weight for that many hours ([`sprint_capacity`]), and every row spends it, pinned
/// rows included: `#urgent` first, then rows in progress, then the release's blockers (rows
/// under an open epic aimed at `cur` or earlier, [`Index::blocks_release`]), then `#requested` and fault (`fix(area):`)
/// rows, then the rest, smallest first within each, so a short sprint fills with rows that land by the
/// cut; a row too heavy for what is left is skipped. No floor, since a short sprint promises
/// only what fits. A row still waiting cannot land by the cut and is left out: one behind
/// `#after/<id>` of a row open on either sheet, or held by an `#at/` gate that opens at or after
/// the cut, or that it cannot read (the cut row itself is one). An in-progress row left out
/// stays pinned on the board, uncommitted, and is counted in [`Locked::pinned_left_out`]; a
/// blocker left out is not pinned and waits uncommitted with the rest ([`uncommitted`]). The
/// sprint is the agent lane's measured promise, so the human lane, which has no measured pace,
/// commits nothing. A lock that would commit no row is refused and the earlier snapshot kept.
pub(crate) fn lock_sprint(
    dir: &Path,
    project: &str,
    cur: V,
    now: chrono::NaiveDateTime,
    minutes: u32,
    ix: &Index,
) -> Result<Locked> {
    lock(dir, project, cur, (now, None), minutes, ix, &HashSet::new())
}

/// The sprints queued behind the open version `open`, soonest first: each next patch version
/// while its agent note holds a window snapshot ([`queue_sprint`]).
pub(crate) fn queued_chain(dir: &Path, open: V) -> Vec<V> {
    std::iter::successors(Some(open), |&v| {
        let n = projects::next_version(Some(v), projects::Bump::Patch);
        read(dir, n).map(|_| n)
    })
    .skip(1)
    .collect()
}

/// Lock a sprint queued behind the open version `open`'s while that one runs: `target`, else the
/// patch after the last sprint already queued ([`queued_chain`]), so any number queue in a row.
/// It takes the rows tagged `#v<target>` only, starts at the cut of the window before it (its
/// sprint lock's, else the end of its due day) and runs `minutes` from there; its capacity and
/// order are [`lock_sprint`]'s. A row waiting `#after/` a row an earlier window committed is not
/// waiting, since that row lands by the start. A roll opens the next one as it is: `record` keeps
/// a snapshot it finds. Refused when `target` is not past `open`, or the window before it (the
/// previous patch, the open one or a queued one) has no snapshot, or one with no cut and no due
/// day, to start after.
pub(crate) fn queue_sprint(
    dir: &Path,
    project: &str,
    open: V,
    target: Option<V>,
    now: chrono::NaiveDateTime,
    minutes: u32,
) -> Result<Locked> {
    let chain = queued_chain(dir, open);
    let next = target.unwrap_or_else(|| {
        projects::next_version(Some(*chain.last().unwrap_or(&open)), projects::Bump::Patch)
    });
    let (nv, ov) = (projects::fmt_version(next), projects::fmt_version(open));
    anyhow::ensure!(next > open, "{nv} is not past the open version {ov}");
    anyhow::ensure!(
        next.2 > 0,
        "{nv} cannot queue: sprints chain by patch behind the open version {ov}"
    );
    let behind = (next.0, next.1, next.2 - 1);
    let before: Vec<V> = std::iter::once(open)
        .chain(chain)
        .take_while(|&v| v <= behind)
        .collect();
    let v = projects::fmt_version(behind);
    let snap = read(dir, behind)
        .filter(|_| before.last() == Some(&behind))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "{nv} queues behind {v}, which has no window; lock {ov} first (--commit --hours), then queue each sprint in turn"
            )
        })?;
    let start = snap
        .end()
        .ok_or_else(|| anyhow::anyhow!("{v}'s window has no cut or due day to start after"))?;
    let landed: HashSet<String> = before
        .iter()
        .filter_map(|&w| read(dir, w))
        .flat_map(|s| s.keys)
        .collect();
    let l = lock(
        dir,
        project,
        next,
        (now, Some(start)),
        minutes,
        &Index::of(dir, Some(next)),
        &landed,
    )?;
    follow_cut(dir, next, l.cut)?;
    Ok(l)
}

/// After window `v` is (re)locked with cut `cut`, move each sprint queued behind it to start at
/// the cut before it, keeping its length and rows, so the chain has no gap and no overlap.
/// Returns the versions it moved.
pub(crate) fn follow_cut(dir: &Path, v: V, cut: chrono::NaiveDateTime) -> Result<Vec<V>> {
    let mut moved = Vec::new();
    let mut prev = cut;
    for w in queued_chain(dir, v) {
        let Some(snap) = read(dir, w) else { break };
        if snap.start.is_some_and(|s| s != prev) {
            moved.push(w);
        }
        prev = move_start(dir, w, &snap, prev)?;
    }
    Ok(moved)
}

/// [`lock_sprint`] of version `cur` taken at `now`, starting at `start` (now when `None`); rows
/// waiting only on a row in `landed` are not waiting.
fn lock(
    dir: &Path,
    project: &str,
    cur: V,
    (now, start): (chrono::NaiveDateTime, Option<chrono::NaiveDateTime>),
    minutes: u32,
    ix: &Index,
    landed: &HashSet<String>,
) -> Result<Locked> {
    anyhow::ensure!(
        (1..=MAX_SPRINT_MINUTES).contains(&minutes),
        "a sprint runs 1 minute to {} hours",
        MAX_SPRINT_MINUTES / 60
    );
    let replaced = read(dir, cur).map_or(0, |s| s.keys.len());
    let today = now.date();
    let begin = start.unwrap_or(now);
    let cut = begin + chrono::Duration::minutes(minutes.into());
    let cap = sprint_capacity(dir, minutes);
    let open = open_ids(dir);
    let urgent = |l: &str| md::task_priority(l) == Some("#urgent");
    let (_, agent) = lanes(dir, cur, ix);
    let agent: Vec<String> = agent
        .into_iter()
        .filter(|l| !waiting(l, today, cut, &open, landed))
        .collect();
    let class = |l: &str| {
        if urgent(l) {
            0
        } else if md::is_in_progress(l) {
            1
        } else if ix.blocks_release(l, cur) {
            2
        } else if crate::rank::of(l, today).called_for() {
            3
        } else {
            4
        }
    };
    let mut order: Vec<usize> = (0..agent.len()).collect();
    order.sort_by_key(|&i| (class(&agent[i]), projects::size_weight(&agent[i])));
    let mut room = cap;
    let mut take = vec![false; agent.len()];
    for i in order {
        let w = projects::size_weight(&agent[i]);
        if w <= room {
            room -= w;
            take[i] = true;
        }
    }
    let pinned_left_out = agent
        .iter()
        .zip(&take)
        .filter(|&(l, &t)| !t && class(l) < 2)
        .count();
    let committed: Vec<String> = agent
        .into_iter()
        .zip(take)
        .filter(|&(_, t)| t)
        .map(|(l, _)| l)
        .collect();
    anyhow::ensure!(
        !committed.is_empty(),
        "no row fits a sprint of capacity {cap} by {}; kept the earlier snapshot",
        cut.format("%Y-%m-%d %H:%M")
    );
    let c = cut.format(CUT_FORMAT).to_string();
    let at = now.format(CUT_FORMAT).to_string();
    let from = start.map(|s| s.format(CUT_FORMAT).to_string());
    let (body, rows) = section(
        &committed,
        begin.date(),
        Some(cut.date()),
        [
            ("cut", Some(&c)),
            ("locked", Some(&at)),
            ("start", from.as_deref()),
        ],
    );
    write_section(dir, project, cur, &body)?;
    Ok(Locked {
        version: cur,
        rows,
        capacity: cap,
        replaced,
        pinned_left_out,
        start: begin,
        cut,
    })
}

/// Record on version `v`'s sprint head the sessions dispatch may run its rows in at once
/// (`slots=N`), in place of any it had: the sprint's share of the live target, which dispatch
/// starts its rows in first and never past (`fleet-dispatch` `sprint_slots_why`). A lock rewrites
/// the head, so a relock without `--slots` has none. Refused when `v` has no window.
pub(crate) fn set_slots(dir: &Path, v: V, n: u32) -> Result<()> {
    anyhow::ensure!(n >= 1, "--slots takes 1 or more sessions");
    anyhow::ensure!(
        read(dir, v).is_some(),
        "{} has no window to give slots to",
        projects::fmt_version(v)
    );
    rewrite_head(dir, v, |h| {
        let inner = h
            .trim_start()
            .strip_prefix(HEAD)
            .and_then(|r| r.trim_end().strip_suffix("-->"))
            .ok_or_else(|| anyhow::anyhow!("the sprint head {h:?} does not end in -->"))?;
        let kept: Vec<&str> = inner
            .split_whitespace()
            .filter(|t| !t.starts_with("slots="))
            .collect();
        Ok(format!("{HEAD} {} slots={n} -->", kept.join(" ")))
    })
}

/// Rewrite version `v`'s sprint head line with `f`, every other line of its note as it is.
fn rewrite_head(dir: &Path, v: V, f: impl Fn(&str) -> Result<String>) -> Result<()> {
    let path = sprint_path(dir, v);
    let note = fs::read_to_string(&path)?;
    let lines: Vec<String> = note
        .lines()
        .map(|l| {
            if l.trim_start().starts_with(HEAD) {
                f(l)
            } else {
                Ok(l.to_string())
            }
        })
        .collect::<Result<_>>()?;
    let mut text = lines.join("\n");
    if note.ends_with('\n') {
        text.push('\n');
    }
    md::write_atomic(&path, &text)
}

/// The slots project `dir`'s sprints hold at once: the most any of its open or queued sprints was
/// locked with, since a project runs one sprint at a time. Version `except` (the one being
/// relocked) and a sprint whose cut is past `now` hold none.
pub(crate) fn slots_held(dir: &Path, except: Option<V>, now: chrono::NaiveDateTime) -> u32 {
    let Some(open) = projects::open_version(dir) else {
        return 0;
    };
    std::iter::once(open)
        .chain(queued_chain(dir, open))
        .filter(|&v| Some(v) != except)
        .filter_map(|v| read(dir, v))
        .filter(|s| s.cut.is_none_or(|c| c > now))
        .filter_map(|s| s.slots)
        .max()
        .unwrap_or(0)
}

/// Refuse slots that would oversubscribe the live target: `others` held by every other project's
/// sprints plus `mine`, this project's once locked, past `target` (`fleet-dispatch headroom`'s).
pub(crate) fn slots_fit(others: u32, mine: u32, target: u32) -> Result<()> {
    anyhow::ensure!(
        others + mine <= target,
        "--slots {mine} would give the open sprints {} slots, past the live target of {target} \
         sessions ({others} held by other projects' sprints); lower --slots or let a sprint cut first",
        others + mine
    );
    Ok(())
}

/// The weight the agent lane ships in `minutes`: its shipped weight over the budget window scaled
/// to them, rounded up. The fleet runs around the clock, so a day is 24 hours.
pub(crate) fn sprint_capacity(dir: &Path, minutes: u32) -> u32 {
    let (shipped, window) = shipped_rate(dir);
    u32::try_from((shipped * u64::from(minutes)).div_ceil(window)).unwrap_or(u32::MAX)
}

/// The agent lane's pace: the weight it shipped over the budget window, and that window in
/// minutes. The one rate a sprint's capacity ([`sprint_capacity`]) and its projected finish
/// ([`rate_per_hour`]) both read.
fn shipped_rate(dir: &Path) -> (u64, u64) {
    let days = project_tasks::BUDGET_WINDOW_DAYS;
    let shipped = u64::from(project_tasks::board_budget(dir, days));
    (shipped, u64::from(days) * 24 * 60)
}

/// [`shipped_rate`] as weight per hour; 0.0 with no shipping history.
pub(crate) fn rate_per_hour(dir: &Path) -> f64 {
    let (shipped, window) = shipped_rate(dir);
    shipped as f64 * 60.0 / window as f64
}

/// The weight a window opened on `opened` and due on `due` can deliver: the agent lane's shipped
/// weight scaled to [`span_days`]. Zero with no shipping history, when only pinned rows and the
/// board floor are committed.
pub(crate) fn capacity(dir: &Path, opened: NaiveDate, due: Option<NaiveDate>) -> u32 {
    project_tasks::board_budget(dir, span_days(opened, due, projects::cadence_of(dir)))
}

/// The days a window runs, which its capacity is measured in: opened to due, at least one, or
/// the stage's cadence when it has no due day.
fn span_days(opened: NaiveDate, due: Option<NaiveDate>, cadence: i64) -> u32 {
    let days = due.map_or(cadence, |d| (d - opened).num_days().max(1));
    u32::try_from(days).unwrap_or(0)
}

/// The day an open window is due: the cadence's day after the last cut, or the human's target
/// day for this version when that comes first (a window cut early for a promised build).
pub(crate) fn due_on(
    last_cut: Option<NaiveDate>,
    cadence: i64,
    cur: V,
    target: Option<(V, NaiveDate)>,
) -> Option<NaiveDate> {
    let by_cadence = last_cut.map(|d| d + chrono::Duration::days(cadence));
    let by_target = target.filter(|(v, _)| *v == cur).map(|(_, d)| d);
    match (by_cadence, by_target) {
        (Some(c), Some(t)) => Some(c.min(t)),
        (c, t) => t.or(c),
    }
}

/// The snapshot of version `cur` (the `## Committed` section of its sprint file), `None` when its
/// window was never recorded.
pub(crate) fn read(dir: &Path, cur: V) -> Option<Snapshot> {
    let note = fs::read_to_string(sprint_path(dir, cur)).ok()?;
    let lines: Vec<&str> = note.lines().collect();
    let span = md::section_span(&lines, COMMITTED)?;
    let body = &lines[span];
    let at = body.iter().position(|l| l.trim_start().starts_with(HEAD))?;
    let head = body[at];
    let field = |k: &str| {
        md::marker_token(head, k).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    };
    let moment = |k: &str| {
        md::marker_token(head, k)
            .and_then(|c| chrono::NaiveDateTime::parse_from_str(c, CUT_FORMAT).ok())
    };
    let rows: Vec<String> = body[at + 1..]
        .iter()
        .take_while(|l| l.trim() != END)
        .filter_map(|l| snapshot_row(l))
        .collect();
    Some(Snapshot {
        opened: field("opened=")?,
        due: field("due="),
        cut: moment("cut="),
        locked: moment("locked="),
        start: moment("start="),
        slots: md::marker_token(head, "slots=").and_then(|n| n.parse().ok()),
        keys: rows.iter().map(|r| key(r)).collect(),
        rows,
    })
}

/// Open a queued sprint of `v` at `now`: when the roll comes after its planned `start=`, move
/// `start=` to `now` and `cut=` (and `due=`) by the same amount, so the sprint keeps its length
/// and rows instead of opening shortened or already over. Returns the cut it opens with, or
/// `None` when `v` has no queued snapshot (no `start=`).
pub(crate) fn open_queued(
    dir: &Path,
    v: V,
    now: chrono::NaiveDateTime,
) -> Result<Option<chrono::NaiveDateTime>> {
    let Some(snap) = read(dir, v) else {
        return Ok(None);
    };
    let (Some(start), Some(cut)) = (snap.start, snap.cut) else {
        return Ok(None);
    };
    if now <= start {
        return Ok(Some(cut));
    }
    move_start(dir, v, &snap, now).map(Some)
}

/// Move queued sprint `v`'s `start=` to `to`, and its `cut=` (and `due=`) by the same amount,
/// so it keeps its length and rows. Returns the new cut; a snapshot with no `start=` or `cut=`
/// is left as it is.
fn move_start(
    dir: &Path,
    v: V,
    snap: &Snapshot,
    to: chrono::NaiveDateTime,
) -> Result<chrono::NaiveDateTime> {
    let (Some(start), Some(cut)) = (snap.start, snap.cut) else {
        return Ok(to);
    };
    if to == start {
        return Ok(cut);
    }
    let new_cut = cut + (to - start);
    let (old_s, old_c) = (start.format(CUT_FORMAT), cut.format(CUT_FORMAT));
    let (new_s, new_c) = (to.format(CUT_FORMAT), new_cut.format(CUT_FORMAT));
    rewrite_head(dir, v, |l| {
        let h = l
            .replace(&format!("start={old_s}"), &format!("start={new_s}"))
            .replace(&format!("cut={old_c}"), &format!("cut={new_c}"));
        Ok(match snap.due {
            Some(d) => h.replace(&format!("due={d}"), &format!("due={}", new_cut.date())),
            None => h,
        })
    })?;
    Ok(new_cut)
}

/// The Sprint count of an open window, agent-core's shape (the feed carries it).
pub(crate) use agent_core::board_feed::Sprint;

/// The count of a window's [`tasks`]: every one is committed, the open and doing ones open.
pub(crate) fn sprint_of(tasks: &[Task]) -> Sprint {
    Sprint {
        open: tasks.iter().filter(|t| t.is_open()).count(),
        committed: tasks.len(),
    }
}

/// One row a window holds, where it stands now.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub(crate) struct Task {
    pub id: Option<String>,
    pub text: String,
    /// `open`, `doing` (`[/]`), `done`, `dropped` (closed as dropped or duplicate), `deferred`
    /// (moved to a later version) or `gone` (on neither sheet).
    pub state: &'static str,
    pub weight: u32,
    /// It entered after the window opened (`#interrupt`), not with the snapshot.
    pub interrupt: bool,
    /// `urgent`, `high` or `low`, as the board reads the row.
    pub priority: &'static str,
    /// The merge commit a closed row's marker names (`commit:`, agent-land's stamp), which the
    /// release-cut lane checks a green full run contains before an `#urgent` patch cut.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// The repo the row's first `pr:<repo>#<n>` names (`shipped::pr_repo`, the roll's rule too),
    /// absent for a bare `pr:<n>`: a commit landed in another repo is no fix the release-cut lane
    /// can find in its own green run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr_repo: Option<String>,
}

impl Task {
    pub(crate) fn is_open(&self) -> bool {
        matches!(self.state, "open" | "doing")
    }

    fn of(line: &str, state: &'static str, interrupt: bool) -> Task {
        Task {
            id: md::row_id(line),
            text: md::drop_tag(&md::task_text(line), INTERRUPT),
            state,
            weight: projects::size_weight(line),
            interrupt,
            priority: md::priority_word(line),
            commit: crate::shipped::commit_of(line),
            pr_repo: crate::shipped::pr_repo(line),
        }
    }
}

/// The rows version `cur`'s window holds, `None` when it was never recorded: the snapshot's rows
/// in its order, each as its live row stands, then the interrupts that entered since. One row
/// per key, an open copy ahead of a closed one.
pub(crate) fn tasks(dir: &Path, cur: V) -> Option<Vec<Task>> {
    open_window(dir, cur).map(|w| w.tasks)
}

/// The open version's window as the board reads it ([`open_window`]): one read of the sheets.
#[derive(Debug, Default)]
pub(crate) struct WindowRows {
    /// The rows it holds ([`tasks`]).
    pub tasks: Vec<Task>,
    /// The ids of the version's rows a sprint moves through without committing them
    /// ([`uncommitted`]).
    pub uncommitted: Vec<String>,
    /// How many of the version's closed rows it does not hold ([`closed_uncommitted`]).
    pub closed_uncommitted: usize,
}

/// The open version `cur`'s [`WindowRows`], `None` when it was never recorded.
pub(crate) fn open_window(dir: &Path, cur: V) -> Option<WindowRows> {
    let snap = read(dir, cur)?;
    let rows = rows_for(dir, cur, &Index::of(dir, Some(cur)), &snap);
    let tasks = window_tasks(&snap, &rows);
    Some(WindowRows {
        uncommitted: uncommitted(&tasks, &rows),
        closed_uncommitted: closed_uncommitted(&snap, &rows),
        tasks,
    })
}

/// How many of the version's closed rows (both lanes, the agent note's Done rows included, never
/// a dropped one or an epic) the window does not hold: work that closed before the snapshot was
/// taken, or moved without being committed. Release-cut cuts a due window that committed no rows
/// on these, since the snapshot is the score, never the gate on what ships (ar-8891).
fn closed_uncommitted(snap: &Snapshot, rows: &Rows) -> usize {
    rows.closed
        .iter()
        .filter(|l| !md::is_dropped(l) && !has_interrupt(l))
        .map(|l| key(l))
        .filter(|k| !snap.keys.contains(k))
        .collect::<HashSet<_>>()
        .len()
}

/// The ids of the version's unstarted agent-lane rows (`- [ ]`, ones the window counts,
/// [`Index::counts`], so not an epic) that `tasks`, its window, does
/// not hold: rows left out at the lock because they waited or did not
/// fit, which dispatch ranks as the sprint's, after its committed rows. A row that unblocks
/// mid-sprint moves at once, with no relock; the score never counts it.
fn uncommitted(tasks: &[Task], rows: &Rows) -> Vec<String> {
    let held: HashSet<&str> = tasks.iter().filter_map(|t| t.id.as_deref()).collect();
    let mut seen = HashSet::new();
    rows.open[rows.human..]
        .iter()
        .filter(|l| !md::is_in_progress(l))
        .filter_map(|l| md::row_id(l))
        .filter(|id| !held.contains(id.as_str()) && seen.insert(id.clone()))
        .collect()
}

fn window_tasks(snap: &Snapshot, rows: &Rows) -> Vec<Task> {
    window_lines(snap, rows)
        .into_iter()
        .map(|(state, line, interrupt)| Task::of(&line, state, interrupt))
        .collect()
}

/// The window's rows as [`window_tasks`] and [`page`] list them: each one's state, its line as it
/// stands now (the snapshot's own when it is on neither sheet), and whether it entered as an
/// interrupt.
fn window_lines(snap: &Snapshot, rows: &Rows) -> Vec<(&'static str, String, bool)> {
    let state = |l: &str| {
        if md::is_dropped(l) {
            "dropped"
        } else if md::is_checked(l) {
            "done"
        } else if md::is_in_progress(l) {
            "doing"
        } else {
            "open"
        }
    };
    let find = |k: &str| {
        let hit = |ls: &[String]| ls.iter().find(|l| key(l) == k).cloned();
        hit(&rows.open)
            .map(|l| (state(&l), l))
            .or_else(|| hit(&rows.closed).map(|l| (state(&l), l)))
            .or_else(|| hit(&rows.later).map(|l| ("deferred", l)))
    };
    let mut seen = HashSet::new();
    let mut out: Vec<(&'static str, String, bool)> = snap
        .rows
        .iter()
        .filter(|r| seen.insert(key(r)))
        .map(|r| match find(&key(r)) {
            Some((st, l)) => (st, l, false),
            None => ("gone", r.clone(), false),
        })
        .collect();
    let entered = rows
        .open
        .iter()
        .chain(rows.closed.iter().filter(|l| !md::is_dropped(l)))
        .filter(|l| has_interrupt(l));
    for l in entered {
        if seen.insert(key(l)) {
            out.push((state(l), l.clone(), true));
        }
    }
    out
}

/// What became of a row of a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Outcome {
    Delivered,
    /// Still open: carried once the window is cut.
    Open,
    Carried,
    Dropped,
}

/// One row of a sprint page: where it came out. `state` is the row as it stands now, `gone` for a
/// committed row on neither sheet nor in the done archive (counted dropped, shown as unknown).
#[derive(Debug, serde::Serialize)]
pub(crate) struct PageRow {
    pub id: Option<String>,
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub area: Option<String>,
    pub title: String,
    pub pts: u32,
    pub state: &'static str,
    pub outcome: Outcome,
    /// Done in the window but not committed: it entered after the lock.
    pub interrupt: bool,
}

/// A sprint's page, as `notes projects --sprints <p> --version <v> --json` emits it: the window's
/// head, its frozen `## Score` when it was cut, and every row with its outcome. The counts are
/// [`tally`]'s over the same rows, read live, so the outcomes of the committed rows sum to them.
/// A cut window's rows keep moving after the cut (a carried row ships, a drop is swept), so its
/// live counts drift from the frozen `score` and the page shows both.
#[derive(Debug, serde::Serialize)]
pub(crate) struct Page {
    pub version: String,
    /// `open`, `queued` (behind the open version) or `closed` (cut, or below the open version).
    pub state: &'static str,
    pub opened: String,
    pub due: Option<String>,
    pub locked: Option<String>,
    /// The cut: the day it ran once closed, else a locked sprint's planned moment.
    pub cut: Option<String>,
    pub timing: Option<String>,
    #[serde(flatten)]
    pub tally: Tally,
    /// The score a cut froze, `None` while the window runs.
    pub score: Option<Past>,
    pub rows: Vec<PageRow>,
}

/// Version `cur`'s sprint page. An error when it has no sprint file: a version that never
/// recorded a window is not an empty one.
pub(crate) fn page(dir: &Path, cur: V) -> Result<Page> {
    let ver = projects::fmt_version(cur);
    let snap = read(dir, cur).ok_or_else(|| anyhow::anyhow!("no sprint file for {ver}"))?;
    let ix = Index::of(dir, Some(cur));
    let rows = rows_for(dir, cur, &ix, &snap);
    let classes = Classes::of(&snap, &rows);
    let score = history(dir).into_iter().find(|p| p.version == ver);
    // A window below the open version is over, scored or not: what it left open was carried.
    let over = score.is_some() || projects::open_version(dir).is_some_and(|o| cur < o);
    let cut = |o: Outcome| match (o, over) {
        (Outcome::Open, true) => Outcome::Carried,
        _ => o,
    };
    let page_rows = window_lines(&snap, &rows)
        .into_iter()
        .map(|(state, line, interrupt)| {
            let k = key(&line);
            let outcome = if interrupt {
                if classes.shipped.contains(&k) {
                    Outcome::Delivered
                } else {
                    Outcome::Open
                }
            } else {
                classes.committed(&k)
            };
            let (kind, area) = projects::row_type_area(&line).unzip();
            PageRow {
                id: md::row_id(&line),
                kind,
                area,
                title: projects::row_title(&line),
                pts: projects::size_weight(&line),
                state,
                outcome: cut(outcome),
                interrupt,
            }
        })
        .collect();
    let state = if over {
        "closed"
    } else if is_queued(dir, cur) {
        "queued"
    } else {
        "open"
    };
    Ok(Page {
        version: ver,
        state,
        opened: snap.opened.to_string(),
        due: snap.due.map(|d| d.to_string()),
        locked: snap.locked.map(|c| c.format(CUT_FORMAT).to_string()),
        cut: score
            .as_ref()
            .and_then(|p| p.cut.clone())
            .or_else(|| snap.cut.map(|c| c.format(CUT_FORMAT).to_string())),
        timing: score.as_ref().and_then(|p| p.timing.clone()),
        tally: tally(&snap, &rows),
        score,
        rows: page_rows,
    })
}

/// Where a window's build stands, read off its cut row (the `release(...)` row the release skill
/// files with an `#at/<date>/<HHMM>` gate): held until its time, queued once the time has come,
/// building while a session has it (`[/]`), built when it closed. `None` when no cut row names
/// the project: nothing is queued to build it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Build {
    None,
    Held,
    Queued,
    Building,
    Built,
}

impl Build {
    /// Its name in the feed ([`agent_core::board_feed::SprintLine`]'s `build`).
    pub(crate) fn name(self) -> &'static str {
        match self {
            Build::None => "none",
            Build::Held => "held",
            Build::Queued => "queued",
            Build::Building => "building",
            Build::Built => "built",
        }
    }

    /// Its word in a sprint line: `-` with no cut row.
    fn word(self) -> &'static str {
        match self {
            Build::None => "-",
            b => b.name(),
        }
    }
}

/// A window's cut: the moment its cut row holds, and where its build stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cut {
    pub at: chrono::NaiveDateTime,
    pub build: Build,
}

/// What a window's line needs beyond its [`Sprint`]: the days it opened and is due, and what the
/// last cut carried into it.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Frame {
    pub opened: NaiveDate,
    pub due: Option<NaiveDate>,
    /// When a sprint lock was taken ([`Snapshot::locked`]).
    pub locked: Option<chrono::NaiveDateTime>,
    /// The cut that lock set ([`Snapshot::cut`]).
    pub cut: Option<chrono::NaiveDateTime>,
    /// When a queued sprint starts ([`Snapshot::start`]).
    pub start: Option<chrono::NaiveDateTime>,
    /// The sessions its rows may run in at once ([`Snapshot::slots`]).
    pub slots: Option<u32>,
    /// Its version is past the open one ([`is_queued`]): it has not started.
    pub queued: bool,
    pub carried: Option<usize>,
}

/// Version `cur`'s [`Frame`] in project `dir`, `None` when its window was never recorded. The
/// carried count is the last cut's `## Score` line, `None` before any cut was scored or for a
/// queued window, which no cut has carried into yet.
pub(crate) fn frame(dir: &Path, cur: V) -> Option<Frame> {
    let snap = read(dir, cur)?;
    let queued = is_queued(dir, cur);
    Some(Frame {
        opened: snap.opened,
        due: snap.due,
        locked: snap.locked,
        cut: snap.cut,
        start: snap.start,
        slots: snap.slots,
        queued,
        carried: if queued {
            None
        } else {
            last(dir).and_then(|w| count_of(&w.line, "carried"))
        },
    })
}

/// The number after `word` in a score line ([`cut_line`]): `carried 2` is `Some(2)`.
fn count_of(line: &str, word: &str) -> Option<usize> {
    line.split([',', ';'])
        .find_map(|p| p.trim().strip_prefix(word))?
        .trim_start()
        .split(|c: char| !c.is_ascii_digit())
        .next()?
        .parse()
        .ok()
}

/// A day as a reader places it: its weekday in the coming week (today to 6 days on), else month and
/// day, so a past day is never a bare weekday.
fn day_word(day: NaiveDate, today: NaiveDate) -> String {
    let fmt = if (0..=6).contains(&(day - today).num_days()) {
        "%a"
    } else {
        "%m-%d"
    };
    day.format(fmt).to_string()
}

/// The one line every surface shows for a focus window:
/// `<project> <version> <done>/<committed> cut <day time> build <state>`, then `, carried N` when
/// the last cut carried rows in, or `, queued from <day time>` for a queued window. The cut is its
/// cut row's moment, else the window's due day, `-` with neither. `done` is the committed rows
/// closed so far (`committed - open`).
pub(crate) fn sprint_line(
    project: &str,
    version: &str,
    s: Sprint,
    (frame, cut): (&Frame, Option<Cut>),
    today: NaiveDate,
) -> String {
    let when = match (cut, frame.due) {
        (Some(c), _) => format!("{} {}", day_word(c.at.date(), today), c.at.format("%H:%M")),
        (None, Some(due)) => day_word(due, today),
        (None, None) => "-".to_string(),
    };
    let build = cut.map_or(Build::None, |c| c.build);
    let mut line = format!(
        "{project} {version} {}/{} cut {when} build {}",
        s.committed.saturating_sub(s.open),
        s.committed,
        build.word()
    );
    if let Some(n) = frame.carried {
        line.push_str(&format!(", carried {n}"));
    }
    if frame.queued {
        let from = frame.start.map_or_else(
            || day_word(frame.opened, today),
            |s| format!("{} {}", day_word(s.date(), today), s.format("%H:%M")),
        );
        line.push_str(&format!(", queued from {from}"));
    }
    line
}

#[cfg(test)]
mod tests;
