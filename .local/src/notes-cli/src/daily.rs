//! `notes today` — idempotent daily-note creation with carry-forward.
//!
//! Model: ONE task list in the note, fed by two files that differ by whether a task has a
//! time trigger.
//!   - **`## Focus`** = today's list. Unfinished items carry forward, day-stamped. There is
//!     no second list: two lists in one note make every glance a merge, and anything a
//!     schedule surfaces IS today's work.
//!   - **backlog** (`backlog.md`) = no time trigger. A someday list you pull from by hand;
//!     a task left there `backlog::MAX_DAYS` returns to Focus at `#low`.
//!   - **schedule** (`schedule.md`) = a time trigger. `[YYYY-MM-DD]` fires ONCE within
//!     `LEAD_DAYS` and the master line is consumed; `(every:…)` fires each matching day and
//!     the master line is kept. Tagging a surfaced task with a far-future date pushes it
//!     back out to the schedule, which is what makes the date a two-way verb.
//!   - **parked** (`#parked` in Focus) = set aside but kept in view, under `### Parked`. Its
//!     `#due` is the follow-up, `PARK_DAYS` out when none was given; that day it returns to
//!     its priority lane ([`follow_up`]). It never moves to the schedule.
//!
//! The line directly under the `# <date>` title is `Briefing: <headline> [[link]]`, once the
//! briefing is written. Below the human's own lists the note carries one generated section,
//! `## Morning`: one line each for the briefing (plus its top "Needs you" items), YESTERDAY's day
//! log (today's is a partial day) and the knowledge engine, each linking the file that holds
//! the detail. Everything that changes during the day is a
//! status page (`status.rs`: watches, comms, inbox) or a regenerated file (`board.rs`), reached
//! from the footer, one link per line.
//!
//! The note repeats no page the footer links: the lab index, comms and the per-project links each
//! stay on their own page.

use crate::config::{self, Profile};
use crate::md;
use crate::sheet::indent_of;
use crate::status;
use crate::sweep;
use agent_core::cli::Logger;
use agent_core::day::{self, Day};
use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) mod inbox_page;

mod refs;
pub use refs::*;

mod scaffold;
use scaffold::*;

pub fn today_path(p: &Profile) -> PathBuf {
    let today = day::text(day::today());
    p.daily.join(format!("{today}.md"))
}

/// Today's refs subdirectory for this profile (`<refs>/<YYYY-MM-DD>`).
pub fn today_refs_dir(p: &Profile) -> PathBuf {
    let today = day::text(day::today());
    p.refs.join(today)
}

/// Every target `resolve_path` knows, as `notes path` lists them for an unknown one.
pub const PATH_TARGETS: &str = "daily, daily-dir, archive, refs, refs-today, root, backlog, schedule, zettel, meetings, index, knowledge, projects, captures, captures-today, inbox";

/// Resolve a named profile path for editor/shell integration (`notes path <target>`).
/// This is the single source of truth that nvim, the `ref`/`refs` aliases, and the
/// hub landing session (`tmx root hub`) all consume — so no consumer hardcodes a vault path. Returns
/// `None` for an unknown target so the caller can report it.
pub fn resolve_path(p: &Profile, target: &str) -> Option<PathBuf> {
    Some(match target {
        "daily" => today_path(p),
        "daily-dir" => p.daily.clone(),
        // Where `notes archive` moves old daily notes (`YYYY/YYYY-MM/`): the engine's backfill reads it.
        "archive" => p.archive.clone(),
        "refs" => p.refs.clone(),
        "refs-today" => today_refs_dir(p),
        "root" => p.root.clone(),
        // `backlog` is the name that describes it: the standing list with NO time trigger.
        "backlog" => p.backlog.clone(),
        "schedule" => p.schedule.clone(),
        "zettel" => p.zettel.clone(),
        "meetings" => p.meetings.clone(),
        "index" => p.index.clone(),
        "knowledge" => p.knowledge.clone(),
        // The org's projects root. Added so `lab-roots.sh` can ASK for it rather than restating
        // it: that file hardcoded all four roots and its own comments named config.toml as "the
        // other place that has to know" — two declarations of one fact, where missing the second
        // makes a project silently resolve to "" and vanish from its bus. `?` because an org may
        // legitimately have no projects root, which is not the same as an unknown target.
        "projects" => p.projects.clone()?,
        "captures" => p.captures.clone(),
        "inbox" => p.inbox(),
        "captures-today" => p.captures.join(format!("{}.md", day::text(day::today()))),
        _ => return None,
    })
}

pub fn run(p: &Profile, log: &Logger) -> Result<()> {
    let today = day::today();
    fs::create_dir_all(&p.daily)
        .with_context(|| format!("creating daily dir {}", p.daily.display()))?;
    ensure_backlogs(p, log)?;

    let note = today_path(p);
    ensure_note(p, log, today, &note)?;
    link_refs_on(p, log, today)?;
    ensure_footer(p, &note)?;
    space_headings(&note)?;
    // Each feed writes its status page, then strips its section from the note. Swallowed like
    // the board below: a page that cannot be written must never abort the note.
    if let Err(e) = refresh_watches(p, log, &note) {
        log.warn("today", &format!("watches page skipped: {e}"));
    }
    if let Err(e) = crate::comms::refresh(p, log, &note) {
        log.warn("today", &format!("comms page skipped: {e}"));
    }
    if let Err(e) = inbox_page::refresh_inbox(p, log, &note) {
        log.warn("today", &format!("inbox page skipped: {e}"));
    }
    // The project/agent board is regenerated as a FILE, not a section — the footer links it.
    // Same "render an external source each run" pattern as the sections above; the target
    // differs precisely so the note stays the human's focus surface. A failure here must
    // not abort the note, so it is logged and swallowed like the sweep below.
    if let Err(e) = crate::board::write(log) {
        log.warn("today", &format!("board refresh skipped: {e}"));
    }
    // Bucket `## Focus` by priority (Urgent/High/Low + Done) so a day whose items
    // just carried forward flat lands organized, matching the nvim on-save sweep. Idempotent,
    // writes only on change; a failure here never aborts note creation.
    let _ = crate::focus_sweep::sweep(p, log);
    Ok(())
}

/// Create today's note unless it is there. One at a time, from the look to the last save: a second
/// run that also saw no note would write over the first one's, after the first took its rows out
/// of the schedule and the backlog.
fn ensure_note(p: &Profile, log: &Logger, today: Day, note: &Path) -> Result<()> {
    let _lock = p.lock("daily")?;
    if note.exists() {
        log.info("today", &format!("exists {}", note.display()));
        return Ok(());
    }
    create_note(p, log, today, note)?;
    log.info("today", &format!("created {}", note.display()));
    Ok(())
}

fn create_note(p: &Profile, log: &Logger, today: Day, note: &Path) -> Result<()> {
    let today_s = day::text(today);
    let Carried {
        mut focus_keep,
        focus_defer,
        phone_block,
    } = carry_from_prev(p, today, &today_s)?;

    // The SCHEDULE: one pass surfaces both kinds of trigger into Focus — a `[date]` within
    // the lead window (consumed) and an `(every:…)` firing today (master line kept).
    // Only a missing schedule is empty: an unreadable one read as empty is saved over below.
    let sched_before = agent_core::files::read_or_empty(&p.schedule)
        .with_context(|| format!("reading the schedule {}", p.schedule.display()))?;
    let (promoted, sched_pruned) = promote_schedule(&sched_before, today);
    let n_promoted = promoted.iter().filter(|l| !is_child(l)).count();

    let mut focus_keys = row_keys(focus_keep.iter().map(String::as_str));
    // Dedup against what already carried forward: a habit whose surfaced copy is still
    // open from yesterday must not land twice.
    focus_keep.extend(unseen(&promoted, &mut focus_keys));

    // The BACKLOG returns what sat there `MAX_DAYS`, at #low, so a someday list cannot bury a task.
    let _backlog_lock = p.lock(crate::backlog::LOCK)?;
    let backlog_before = agent_core::files::read_or_empty(&p.backlog)
        .with_context(|| format!("reading the backlog {}", p.backlog.display()))?;
    let (returned, backlog_after) = crate::backlog::stale(&backlog_before, today);
    let n_returned = returned.iter().filter(|l| md::is_task(l)).count();
    focus_keep.extend(unseen(&returned, &mut focus_keys));

    let s = render_note(&today_s, &phone_block, &focus_keep);
    md::write_atomic(note, &s).with_context(|| format!("writing {}", note.display()))?;
    if n_promoted > 0 {
        log.info(
            "today",
            &format!("surfaced {n_promoted} scheduled item(s) into Focus"),
        );
    }
    save_schedule(p, log, &sched_before, sched_pruned, focus_defer)?;
    // Written after the note, so a crash between the two leaves a task in both, never in
    // neither; and last, so a failure here cannot keep the schedule from being saved.
    save_backlog(p, log, &backlog_before, &backlog_after, n_returned)
}

/// What a new daily note takes from the one before it.
#[derive(Default)]
struct Carried {
    /// Unfinished Focus items that stay in today's Focus.
    focus_keep: Vec<String>,
    /// Focus items dated beyond the lead window, bound for the schedule.
    focus_defer: Vec<String>,
    /// The phone section, carried whole.
    phone_block: String,
}

/// Read the latest note before `today_s` and carry its open Focus items and phone section.
fn carry_from_prev(p: &Profile, today: Day, today_s: &str) -> Result<Carried> {
    let mut c = Carried::default();
    let Some(prev) = latest_prev(&p.daily, today_s)? else {
        return Ok(c);
    };
    let prev_date = file_date(&prev).unwrap_or(today);
    let mut content = fs::read_to_string(&prev)
        .with_context(|| format!("reading previous note {}", prev.display()))?;
    // Drop the trailing backlog footer before extracting sections. The last H2 sits
    // directly above `\n---\nBacklogs:`, and `capture` only stops at the next H2 — so without this the footer bleeds
    // into the carried section and re-seeds a stale `Backlogs:` line downstream.
    strip_backlog_footer(&mut content);

    // Focus = "now": carry unfinished items forward; a task dated beyond the lead
    // window is pushed out to the scheduled backlog instead of cluttering today.
    // Swept first, so a line the day's last sweep never saw is a task like the rest.
    let swept = crate::focus_sweep::sweep_content(&content);
    // Raw, blanks kept: a blank between rows is a group break the human made, and it
    // carries with the rows (the sweep after creation trims it where it no longer splits).
    if let Some(lines) = md::capture(swept.as_ref().unwrap_or(&content), md::FOCUS) {
        let lines: Vec<String> = lines.into_iter().map(String::from).collect();
        let carried = carry_focus(&lines, today, prev_date);
        (c.focus_keep, c.focus_defer) = route_by_due(&carried, today);
    }

    c.phone_block = crate::phone::carry_block(&content, &p.phone_heading);
    Ok(c)
}

/// The new note's text: front matter, title, Notes (with the phone block), Focus.
fn render_note(today_s: &str, phone_block: &str, focus_keep: &[String]) -> String {
    let mut s = format!("---\ndate: {today_s}\ntags: [daily]\n---\n\n# {today_s}\n\n");
    // Notes sits ABOVE Focus: Focus carries every open task forward and runs ~20 lines, so a
    // Notes section below it was scrolled past and stayed empty on most days. Every reader
    // finds both sections by heading name (md::section_span), so the order is free to choose.
    s.push_str("## Notes\n\n");
    s.push_str(phone_block);
    s.push_str("## Focus\n");
    for l in focus_keep {
        s.push_str(l);
        s.push('\n');
    }
    s
}

/// Persist the schedule: pruned (consumed dates removed) + newly deferred items.
fn save_schedule(
    p: &Profile,
    log: &Logger,
    sched_before: &str,
    sched_pruned: String,
    defers: Vec<String>,
) -> Result<()> {
    let mut seen = row_keys(sched_pruned.lines());
    let fresh = unseen(&defers, &mut seen);
    let n_deferred = fresh.iter().filter(|l| !is_child(l)).count();
    let sched_after = if fresh.is_empty() {
        sched_pruned
    } else {
        md::insert_under_heading(&sched_pruned, "Active", &fresh)
    };
    if sched_after == sched_before {
        return Ok(());
    }
    md::write_atomic(&p.schedule, &sched_after)
        .with_context(|| format!("writing {}", p.schedule.display()))?;
    if n_deferred > 0 {
        log.info(
            "today",
            &format!("deferred {n_deferred} item(s) to scheduled backlog"),
        );
    }
    Ok(())
}

/// Write the backlog with the returned items gone, when it changed.
fn save_backlog(
    p: &Profile,
    log: &Logger,
    before: &str,
    after: &str,
    n_returned: usize,
) -> Result<()> {
    if after == before {
        return Ok(());
    }
    md::write_atomic(&p.backlog, after)
        .with_context(|| format!("writing {}", p.backlog.display()))?;
    if n_returned > 0 {
        log.info(
            "today",
            &format!(
                "returned {n_returned} backlog item(s) to Focus after {} days",
                crate::backlog::MAX_DAYS
            ),
        );
    }
    Ok(())
}

/// Active-project `(name, summary_path)` pairs from the configured `projects` dir
/// (e.g. lab/projects/current): each immediate subdir that contains a `summary.md`,
/// sorted by name, `_`-prefixed dirs (e.g. `_index`) skipped. Empty when no `projects`
/// dir is configured or it has no qualifying entries. Shared source of truth between
/// the daily note's discovery fallback and the `notes projects` picker.
pub(crate) fn discover_project_dirs(p: &Profile) -> Vec<(String, PathBuf)> {
    let Some(dir) = p.projects.as_ref() else {
        return Vec::new();
    };
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let summary = path.join("summary.md");
        if !path.is_dir() || !summary.exists() {
            continue;
        }
        match path.file_name().and_then(|n| n.to_str()) {
            Some(name) if !name.starts_with('_') => found.push((name.to_string(), summary)),
            _ => {}
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

/// How many days ahead of its `[date]` a task surfaces in Due ("a couple days
/// before"). While `due > today + LEAD_DAYS` the task waits in the scheduled backlog.
const LEAD_DAYS: i64 = 2;

/// Days out a task parked with no `#due` gets its follow-up, stamped the first morning it carries.
// mechanism: the choice is per task, a `#due` on the row; a settings row would put the fleet `settings` CLI under `notes today`, which the phone lacks
const PARK_DAYS: i64 = 7;

/// A parked Focus task's follow-up, applied as it carries. One whose `#due` came since the last
/// note (`prev_date`, so a weekend gap still counts) loses `#parked`, and the sweep puts it back
/// in its priority lane with the date still on it. One with no `#due`, or a stale one from
/// before the last note (parked again after it came back), gets a fresh one `PARK_DAYS` out.
/// Only a top-level row: an indented one moves with its parent.
fn follow_up(line: &str, today: Day, prev_date: Day) -> String {
    if !md::is_parked(line) || line.starts_with(char::is_whitespace) {
        return line.to_string();
    }
    match md::find_due(line, today) {
        Some(due) if due > today => line.to_string(),
        Some(due) if due > prev_date => md::unpark(line),
        _ => md::add_tag(
            &md::split_due(line).0,
            &md::due_tag(day::add(today, PARK_DAYS), today),
        ),
    }
}

/// A line indented under a row, a subtask or a note: it goes where its row goes.
fn is_child(line: &str) -> bool {
    line.starts_with(char::is_whitespace) && !line.trim().is_empty()
}

/// The keys of the top-level tasks in `lines`. A subtask's words are its parent's business: it
/// neither counts as held nor makes a row of the same words a duplicate.
fn row_keys<'a>(lines: impl Iterator<Item = &'a str>) -> std::collections::HashSet<String> {
    lines
        .filter(|l| md::is_task(l) && !is_child(l))
        .map(md::task_key)
        .collect()
}

/// `lines` less the rows `seen` already holds, each child going the way of its row. A held row
/// with a subtask stays: the copy already there may not have it.
fn unseen(lines: &[String], seen: &mut std::collections::HashSet<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for block in lines.chunk_by(|_, next| is_child(next)) {
        let fresh = seen.insert(md::task_key(&block[0]));
        if fresh || block[1..].iter().any(|l| md::is_task(l)) {
            out.extend_from_slice(block);
        }
    }
    out
}

/// A swept `## Focus` as it carries: each open task day-stamped, with the notes under it, and
/// one blank (or the human's own `---`) before a task where they left a group break between
/// rows of one lane. A lane heading or the sweep's rule above `### Done` ends a break, so the
/// sweep's own spacing never carries. An open subtask of a row that stays behind (a finished one)
/// carries as a row of its own, so it never lands under the row above it.
fn carry_focus(lines: &[String], today: Day, prev_date: Day) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut under_open = false;
    let mut row_indent: Option<usize> = None; // of the carried row, None once one stays behind
    let mut gap: Option<&'static str> = None;
    for (n, l) in lines.iter().enumerate() {
        let rule = sweep::is_group_rule(lines, n);
        if l.trim().is_empty() || rule {
            if out.is_empty() {
                gap = None;
            } else {
                sweep::mark_break(&mut gap, if rule { sweep::RULE } else { "" });
            }
        } else if md::is_open_task(l) {
            let l = if row_indent.is_some_and(|r| indent_of(l) > r) {
                l.as_str()
            } else {
                row_indent = Some(indent_of(l));
                l.trim_start()
            };
            if let Some(b) = gap.take() {
                out.push(b.to_string());
            }
            out.push(md::stamp_line(
                &follow_up(l, today, prev_date),
                today,
                prev_date,
            ));
            under_open = true;
        } else if under_open && is_child(l) && !md::is_task(l) {
            gap = None;
            out.push(l.clone());
        } else {
            if row_indent.is_some_and(|r| indent_of(l) <= r) {
                row_indent = None;
            }
            under_open = false;
            gap = None;
        }
    }
    out
}

/// Partition carried lines into `(keep, defer)`: a task dated more than `LEAD_DAYS`
/// ahead is deferred to the scheduled backlog; undated, due-soon, overdue and parked stay
/// (a parked task waits in the note's `### Parked`, where the human can see it).
fn route_by_due(lines: &[String], today: Day) -> (Vec<String>, Vec<String>) {
    let horizon = day::add(today, LEAD_DAYS);
    let mut keep = Vec::new();
    let mut defer = Vec::new();
    let mut deferring = false;
    // A group break stays in the note, never in the schedule: it lands before the next KEPT
    // task, so one beside a deferred task neither leads, trails nor doubles.
    let mut gap: Option<&'static str> = None;
    for l in lines {
        // carry_focus emits a break only as a blank or the human's `---`
        if l.is_empty() || l == sweep::RULE {
            if keep.is_empty() {
                gap = None;
            } else {
                sweep::mark_break(&mut gap, if l.is_empty() { "" } else { sweep::RULE });
            }
            continue;
        }
        if !is_child(l) {
            deferring =
                !md::is_parked(l) && md::find_due(l, today).is_some_and(|due| due > horizon);
        }
        if deferring {
            defer.push(l.clone());
        } else {
            if !is_child(l) {
                if let Some(b) = gap.take() {
                    keep.push(b.to_string());
                }
            }
            keep.push(l.clone());
        }
    }
    (keep, defer)
}

/// Surface today's due work out of the SCHEDULE's `## Active` in ONE pass, and return
/// `(surfaced, remaining_schedule_content)`.
///
/// This replaced two functions that differed by a single behaviour. `promote_scheduled`
/// matched a `[date]` token, emitted the task and REMOVED the line; `emit_recurring`
/// matched an `(every:…)` token, emitted the task and KEPT the file untouched. Same
/// input shape, same output section, same helpers — the only real difference is
/// consume-vs-keep, and that is decided by which token the line carries, not by which
/// file it sits in. Two files for one idea is what made the footer list three
/// "backlogs" for two concepts.
///
/// Surfaced lines get a fresh created stamp and lose an `(every:…)` token, so a surfaced
/// copy is an ordinary task and the master line keeps its trigger. A date stays on the
/// surfaced task as its visible `#due` tag ([`md::stamp_line`]).
fn promote_schedule(content: &str, today: Day) -> (Vec<String>, String) {
    let horizon = day::add(today, LEAD_DAYS);
    let mut promoted = Vec::new();
    let mut out: Vec<String> = Vec::new();
    let mut in_active = false;
    let mut consumed: Option<usize> = None; // indent of a row that left, so its children go too
    for line in content.lines() {
        if is_child(line) && consumed.is_some_and(|c| indent_of(line) > c) {
            promoted.push(line.to_string());
            continue;
        }
        consumed = None;
        if let Some(rest) = line.strip_prefix("## ") {
            in_active = rest.trim().eq_ignore_ascii_case("Active");
            out.push(line.to_string());
            continue;
        }
        if in_active && md::is_task(line) && !md::is_checked(line) {
            // A `[date]` fires ONCE: emit it and drop the master line.
            if let Some(due) = md::find_due(line, today) {
                if due <= horizon {
                    promoted.push(md::stamp_line(line.trim_start(), today, today));
                    consumed = Some(indent_of(line));
                    continue;
                }
            }
            // An `(every:…)` fires EVERY matching day: emit a copy, keep the master line.
            // Checked before the fall-through so a line carrying both tokens still lands
            // in exactly one branch — the date wins, because a dated one-off that also
            // repeats is a contradiction and the date is the more specific instruction.
            if md::recurs_on(line, today) {
                promoted.push(md::stamp_line(
                    &md::strip_every(line.trim_start()),
                    today,
                    today,
                ));
                // no `continue`: the master line is kept below
            }
        }
        out.push(line.to_string());
    }
    let mut new_content = out.join("\n");
    if content.ends_with('\n') && !new_content.ends_with('\n') {
        new_content.push('\n');
    }
    (promoted, new_content)
}

fn latest_prev(dir: &Path, today_s: &str) -> Result<Option<PathBuf>> {
    if !dir.exists() {
        return Ok(None);
    }
    let mut dates: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            if path.extension().and_then(|e| e.to_str()) == Some("md")
                && day::parse(stem).is_some()
                && stem != today_s
            {
                dates.push(path);
            }
        }
    }
    dates.sort();
    Ok(dates.pop())
}

fn file_date(path: &Path) -> Option<Day> {
    let stem = path.file_stem()?.to_str()?;
    day::parse(stem)
}

/// Render the Sentinel registry for the daily note: a one-line roster summary, then a
/// line per watch that actually needs the human (TRIP / ERROR / paused).
///
/// A healthy watch is deliberately NOT given a line. Its full assertion and target would
/// be prose reporting that nothing is wrong, in the note whose whole point is the human's
/// focus: `watch-companion-loop list --long` is where a watch explains itself.
///
/// Read-only — never writes. ASCII state markers (OK / TRIP / ERROR / paused / -).
/// One watch, as read off the registry. The status page composes its own line from these
/// fields, so they stay separate rather than pre-joined.
pub(crate) struct WatchRow {
    /// Unhealthy first (0), healthy/unknown next (1), paused last (2).
    pub rank: u8,
    pub name: String,
    pub wher: String,
    pub action: String,
    pub probe: String,
    pub interval: String,
    pub state: String,
}

/// Read the Sentinel registry. Sorted, and ALL ranks kept - the caller decides what to drop.
pub(crate) fn watch_rows(p: &Profile) -> Vec<WatchRow> {
    let Some(dir) = p.watches.as_ref() else {
        return Vec::new();
    };
    if !dir.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut rows: Vec<WatchRow> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let (stem, paused) = if let Some(s) = fname.strip_suffix(".yaml") {
            (s, false)
        } else if let Some(s) = fname.strip_suffix(".yaml.paused") {
            (s, true)
        } else {
            continue;
        };
        let content = fs::read_to_string(&path).unwrap_or_default();
        let name = md::parse_yaml_scalar(&content, "name").unwrap_or_else(|| stem.to_string());
        // The one fact a glance most needs and could never get here: 8 of 10 live
        // watches are `probe: command`, which has no `target`, so without `where` the
        // line cannot say which system it is even about.
        let wher = md::parse_yaml_scalar(&content, "where").unwrap_or_default();
        // Only the status page has room for this: the remedy the manifest already states, so
        // a trip does not send you back to the yaml to find out what to run.
        let action = md::parse_yaml_scalar(&content, "action").unwrap_or_default();
        let probe = md::parse_yaml_scalar(&content, "probe").unwrap_or_else(|| "?".into());
        let interval = md::parse_yaml_scalar(&content, "interval").unwrap_or_else(|| "?".into());
        let state = if paused {
            "paused".to_string()
        } else {
            fs::read_to_string(p.watches_state.join(format!("{name}.state")))
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "-".to_string())
        };
        // Unhealthy first (0), healthy/unknown next (1), paused last (2); then by name.
        let rank = match state.as_str() {
            "TRIP" | "ERROR" => 0,
            "paused" => 2,
            _ => 1,
        };
        // `at: <where>` deliberately mirrors what a Sentinel notification says, so the
        // daily note and the page you get on your phone read the same way. `what` is
        // dropped here: on a line you only see because something is WRONG, the standing
        // assertion is the least useful part -- you want the name, the system, and how
        // stale the signal is.
        rows.push(WatchRow {
            rank,
            name,
            wher,
            action,
            probe,
            interval,
            state,
        });
    }
    rows.sort_by(|a, b| a.rank.cmp(&b.rank).then(a.name.cmp(&b.name)));
    rows
}

/// The roster summary line, counted from the RANKS rather than by re-reading state, so it
/// can never disagree with the rows beneath it.
pub(crate) fn watch_summary(rows: &[WatchRow]) -> String {
    let total = rows.len();
    let bad = rows.iter().filter(|r| r.rank == 0).count();
    let paused = rows.iter().filter(|r| r.rank == 2).count();
    let healthy = total - bad - paused;

    let mut parts = vec![format!("{healthy} OK")];
    if bad > 0 {
        parts.push(format!("{bad} tripped"));
    }
    if paused > 0 {
        parts.push(format!("{paused} paused"));
    }
    format!("{total} watches - {}", parts.join(", "))
}

/// Is the watch registry actually on THIS machine?
///
/// Stronger than `p.watches.is_some()` on purpose. The notes config is gitignored and copied
/// between machines by hand, so a second machine can easily have the key set while
/// `~/.agent/watches` does not exist there - at which point the registry reads empty and a
/// page written elsewhere looks stale rather than absent.
fn watches_present(p: &Profile) -> bool {
    p.watches.as_ref().is_some_and(|d| d.is_dir())
}

/// When the watch picture last CHANGED, from the `.since` epochs the watch loop writes only
/// on a state transition.
///
/// Deliberately not `.lastrun`, which every probe touches: with a 5m watch in the registry
/// that would rewrite the page 288 times a day, which is worse than the note this page exists
/// to quiet. `None` when no watch has ever transitioned, so the clause is omitted rather than
/// rendering the epoch.
fn watch_stamp(p: &Profile) -> Option<String> {
    let newest = fs::read_dir(&p.watches_state)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "since"))
        .filter_map(|e| fs::read_to_string(e.path()).ok())
        .filter_map(|s| s.trim().parse::<i64>().ok())
        .max()?;
    Some(fleet_base::clock::local_md_hm(newest))
}

/// A manifest `action` is a paragraph; a sub-bullet has room for the instruction.
fn first_sentence(s: &str) -> String {
    let head = s.split_once(". ").map(|(a, _)| a).unwrap_or(s).trim();
    if head.chars().count() <= 120 {
        return head.to_string();
    }
    let cut: String = head.chars().take(117).collect();
    format!("{cut}...")
}

pub(crate) fn watches_page(p: &Profile) -> status::Page {
    let rows = watch_rows(p);
    let stat = (!rows.is_empty()).then(|| match watch_stamp(p) {
        Some(t) => format!("{} - as of {t}", watch_summary(&rows)),
        None => watch_summary(&rows),
    });
    status::Page {
        feed: status::Feed::Watches,
        head: Vec::new(),
        lead: Vec::new(),
        more: Vec::new(),
        stat,
        rows: rows
            .into_iter()
            .map(|r| status::Row {
                attention: r.rank != 1,
                sort: (r.rank, r.name.clone()),
                head: format!("{} {} ({}, {})", r.state, r.name, r.probe, r.interval),
                detail: vec![
                    ("at".to_string(), r.wher),
                    ("do".to_string(), first_sentence(&r.action)),
                ],
            })
            .collect(),
    }
}

/// Every profile's project dirs, by name: the chain event log is the machine's, so a filing can
/// land in any profile's project.
pub(crate) fn all_project_dirs() -> Vec<(String, PathBuf)> {
    let all = profile_project_dirs().unwrap_or_default();
    all.into_iter().map(|(_, name, dir)| (name, dir)).collect()
}

/// Every project of every profile as `(profile, project, dir)`, in profile order; a profile that
/// does not resolve is skipped.
pub(crate) fn profile_project_dirs() -> Result<Vec<(String, String, PathBuf)>> {
    let mut out = Vec::new();
    for name in crate::config::all_profile_names()? {
        let Ok(p) = crate::config::resolve(Some(&name)) else {
            continue;
        };
        for (proj, summary) in discover_project_dirs(&p) {
            if let Some(dir) = summary.parent() {
                out.push((name.clone(), proj, dir.to_path_buf()));
            }
        }
    }
    Ok(out)
}

/// Publish a feed's status page, then take its `## heading` out of the note - in that order,
/// and only once the page is actually on disk.
///
/// The ordering is the whole safety argument. Stripping a section whose replacement was not
/// written would destroy the only copy, and on a machine that does not host the source it
/// would strip a section another machine wrote and synced in. Both are refused here, so a
/// machine mid-rollout converges instead of fighting: it never removes what it did not write.
pub(crate) fn publish_and_strip(
    p: &Profile,
    log: &Logger,
    note: &Path,
    page: &status::Page,
    source_present: bool,
    heading: &str,
) -> Result<()> {
    let outcome = status::publish(&p.root, &p.daily, log, page, source_present)?;
    if matches!(outcome, status::Outcome::Skipped(_))
        || !status::page_path(&p.root, page.feed).exists()
    {
        return Ok(());
    }
    let content = fs::read_to_string(note)?;
    let stripped = remove_section(&content, heading);
    if stripped != content {
        md::write_atomic(note, &stripped)?;
        log.info("today", &format!("moved ## {heading} to the status page"));
    }
    Ok(())
}

fn refresh_watches(p: &Profile, log: &Logger, note: &Path) -> Result<()> {
    publish_and_strip(
        p,
        log,
        note,
        &watches_page(p),
        watches_present(p),
        "Watches",
    )
}

#[cfg(test)]
mod tests;
