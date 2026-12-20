//! `notes today` — idempotent daily-note creation with carry-forward.
//!
//! Model: ONE task list in the note, fed by two files that differ by whether a task has a
//! time trigger.
//!   - **`## Focus`** = today's list. Unfinished items carry forward, day-stamped. There is
//!     no second list: `## Due` ("on deck", formerly `## Priority`) was removed because two
//!     lists in one note make every glance a merge, and anything a schedule surfaces IS
//!     today's work. A pre-migration note's Due items fold into Focus so nothing strands.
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
//! `scheduled.md` + `recurring.md` merged into `schedule.md`: they were two files for one
//! idea, differing only in consume-vs-keep, which the TOKEN already decides. Only one of
//! the three files was ever a backlog, which is why the footer used to list three
//! "backlogs" for two concepts.
//!
//! The line directly under the `# <date>` title is `Briefing: <headline> [[link]]`, once the
//! briefing is written. Below the human's own lists the note carries one generated section,
//! `## Morning`: one line each for the briefing (plus its top "Needs you" items), YESTERDAY's day
//! log (today's is a partial day) and the knowledge engine, each linking the file that holds
//! the detail. Everything that changes during the day is a
//! status page (`status.rs`: watches, comms, inbox) or a regenerated file (`board.rs`), reached
//! from the footer, one link per line.
//!
//! Removed for repeating a page the footer already links: `## Current Projects` (the whole lab
//! index), `## Work` (a job roster), `## Comms` (now a status page), and `## Projects` (alpha/beta
//! quick links, which the Board's per-project headings and the project index both carry).

use crate::config::{self, Profile};
use crate::md;
use crate::status;
use crate::sweep;
use agent_core::cli::Logger;
use anyhow::{Context, Result};
use chrono::{Local, NaiveDate};
use std::fs;
use std::path::{Path, PathBuf};

mod refs;
pub use refs::*;

mod migrate;
pub(crate) use migrate::*;

pub fn today_path(p: &Profile) -> PathBuf {
    let today = Local::now().date_naive().format("%Y-%m-%d").to_string();
    p.daily.join(format!("{today}.md"))
}

/// Today's refs subdirectory for this profile (`<refs>/<YYYY-MM-DD>`).
pub fn today_refs_dir(p: &Profile) -> PathBuf {
    let today = Local::now().date_naive().format("%Y-%m-%d").to_string();
    p.refs.join(today)
}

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
        // `scheduled`/`recurring`/`carryover` are back-compat aliases. Both files merged
        // into the one schedule, so every old name resolves there rather than to a path
        // that no longer exists — an editor alias pointing at a dead file fails silently.
        "schedule" | "scheduled" | "carryover" | "carry" | "recurring" => p.schedule.clone(),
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
        "captures-today" => p.captures.join(format!(
            "{}.md",
            Local::now().date_naive().format("%Y-%m-%d")
        )),
        _ => return None,
    })
}

pub fn run(p: &Profile, log: &Logger) -> Result<()> {
    let today = Local::now().date_naive();
    migrate_log_to_daily(p, log)?;
    fs::create_dir_all(&p.daily)
        .with_context(|| format!("creating daily dir {}", p.daily.display()))?;
    ensure_backlogs(p, log)?;

    let note = today_path(p);
    if note.exists() {
        log.info("today", &format!("exists {}", note.display()));
    } else {
        create_note(p, log, today, &note)?;
        log.info("today", &format!("created {}", note.display()));
    }
    conform_legacy_sections(&note, log)?;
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
    if let Err(e) = refresh_inbox(p, log, &note) {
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

fn create_note(p: &Profile, log: &Logger, today: NaiveDate, note: &Path) -> Result<()> {
    let today_s = today.format("%Y-%m-%d").to_string();

    let mut focus_keep: Vec<String> = Vec::new();
    let mut focus_defer: Vec<String> = Vec::new();
    let mut phone_block = String::new();

    if let Some(prev) = latest_prev(&p.daily, &today_s)? {
        let prev_date = file_date(&prev).unwrap_or(today);
        let mut content = fs::read_to_string(&prev)
            .with_context(|| format!("reading previous note {}", prev.display()))?;
        // Drop the trailing backlog footer before extracting sections. The last H2
        // (`## Due`, or legacy `## Priority`) sits directly above `\n---\nBacklogs:`,
        // and `capture` only stops at the next H2 — so without this the footer bleeds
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
            (focus_keep, focus_defer) = route_by_due(&carried, today);
        }

        phone_block = crate::phone::carry_block(&content, &p.phone_heading);

        // `## Due` is GONE — one task list, not two. It existed as "on deck" beside Focus's
        // "now", but the split cost more than it bought: two lists in one note means every
        // glance is a merge, and a surfaced item routinely sat in Due while the work it
        // named was already in Focus. Anything a schedule surfaces IS today's work.
        //
        // Still READ here (and its `## Priority` ancestor) so a pre-migration note does not
        // strand its items: they fold into Focus and carry forward normally from then on.
        let legacy_due =
            md::section_lines(&content, "Due").or_else(|| md::section_lines(&content, "Priority"));
        if let Some(lines) = legacy_due {
            let carried = carry(&lines, today, prev_date);
            let (keep, defer) = route_by_due(&carried, today);
            focus_keep.extend(keep);
            focus_defer.extend(defer);
        }
    }

    // The SCHEDULE: one pass surfaces both kinds of trigger into Focus — a `[date]` within
    // the lead window (consumed) and an `(every:…)` firing today (master line kept).
    let sched_before = fs::read_to_string(&p.schedule).unwrap_or_default();
    let (promoted, sched_pruned) = promote_schedule(&sched_before, today);
    let n_promoted = promoted.iter().filter(|l| !is_note(l)).count();

    let mut focus_keys: std::collections::HashSet<String> = focus_keep
        .iter()
        .filter(|l| md::is_task(l))
        .map(|l| md::task_key(l))
        .collect();
    // Dedup against what already carried forward: a habit whose surfaced copy is still
    // open from yesterday must not land twice.
    focus_keep.extend(unseen(promoted, &mut focus_keys));

    // The BACKLOG returns what sat there `MAX_DAYS`, at #low, so a someday list cannot bury a task.
    let _backlog_lock = p.lock(crate::backlog::LOCK)?;
    let backlog_before = fs::read_to_string(&p.backlog).unwrap_or_default();
    let (returned, backlog_after) = crate::backlog::stale(&backlog_before, today);
    let n_returned = returned.iter().filter(|l| md::is_task(l)).count();
    focus_keep.extend(unseen(returned, &mut focus_keys));

    let mut s = format!("---\ndate: {today_s}\ntags: [daily]\n---\n\n# {today_s}\n\n");
    // Notes sits ABOVE Focus: Focus carries every open task forward and runs ~20 lines, so a
    // Notes section below it was scrolled past and stayed empty on most days. Every reader
    // finds both sections by heading name (md::section_span), so the order is free to choose.
    s.push_str("## Notes\n\n");
    s.push_str(&phone_block);
    s.push_str("## Focus\n");
    for l in &focus_keep {
        s.push_str(l);
        s.push('\n');
    }

    md::write_atomic(note, &s).with_context(|| format!("writing {}", note.display()))?;
    if n_promoted > 0 {
        log.info(
            "today",
            &format!("surfaced {n_promoted} scheduled item(s) into Focus"),
        );
    }
    // Persist the schedule: pruned (consumed dates removed) + newly deferred items.
    let defers: Vec<String> = focus_defer;
    let mut seen: std::collections::HashSet<String> = sched_pruned
        .lines()
        .filter(|l| md::is_task(l))
        .map(md::task_key)
        .collect();
    let fresh = unseen(defers, &mut seen);
    let n_deferred = fresh.iter().filter(|l| !is_note(l)).count();
    let sched_after = if fresh.is_empty() {
        sched_pruned
    } else {
        md::insert_under_heading(&sched_pruned, "Active", &fresh)
    };
    if sched_after != sched_before {
        md::write_atomic(&p.schedule, &sched_after)
            .with_context(|| format!("writing {}", p.schedule.display()))?;
        if n_deferred > 0 {
            log.info(
                "today",
                &format!("deferred {n_deferred} item(s) to scheduled backlog"),
            );
        }
    }
    // Written after the note, so a crash between the two leaves a task in both, never in
    // neither; and last, so a failure here cannot keep the schedule from being saved.
    if backlog_after != backlog_before {
        md::write_atomic(&p.backlog, &backlog_after)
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
fn follow_up(line: &str, today: NaiveDate, prev_date: NaiveDate) -> String {
    if !md::is_parked(line) || line.starts_with(char::is_whitespace) {
        return line.to_string();
    }
    match md::find_due(line, today) {
        Some(due) if due > today => line.to_string(),
        Some(due) if due > prev_date => md::unpark(line),
        _ => md::add_tag(
            &md::split_due(line).0,
            &md::due_tag(today + chrono::Duration::days(PARK_DAYS), today),
        ),
    }
}

/// Drop checked + empty items; day-stamp the rest. Non-task lines pass through.
fn carry(lines: &[String], today: NaiveDate, prev_date: NaiveDate) -> Vec<String> {
    lines
        .iter()
        .filter_map(|l| {
            if md::is_checked(l) || md::is_empty_unchecked(l) {
                None
            } else if md::is_task(l) {
                Some(md::stamp_line(l, today, prev_date))
            } else {
                Some(l.clone())
            }
        })
        .collect()
}

/// A line indented under a task that is no task itself: a note, which goes where its task goes.
fn is_note(line: &str) -> bool {
    line.starts_with(char::is_whitespace) && !line.trim().is_empty() && !md::is_task(line)
}

/// `lines` less the tasks `seen` already holds, each note going the way of its task.
fn unseen(lines: Vec<String>, seen: &mut std::collections::HashSet<String>) -> Vec<String> {
    let mut keep = true;
    lines
        .into_iter()
        .filter(|l| {
            if !is_note(l) {
                keep = seen.insert(md::task_key(l));
            }
            keep
        })
        .collect()
}

/// A swept `## Focus` as it carries: each open task day-stamped, with the notes under it, and
/// one blank (or the human's own `---`) before a task where they left a group break between
/// rows of one lane. A lane heading or the sweep's rule above `### Done` ends a break, so the
/// sweep's own spacing never carries.
fn carry_focus(lines: &[String], today: NaiveDate, prev_date: NaiveDate) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut under_open = false;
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
            if let Some(b) = gap.take() {
                out.push(b.to_string());
            }
            out.push(md::stamp_line(
                &follow_up(l, today, prev_date),
                today,
                prev_date,
            ));
            under_open = true;
        } else if under_open && is_note(l) {
            gap = None;
            out.push(l.clone());
        } else {
            under_open = false;
            gap = None;
        }
    }
    out
}

/// Partition carried lines into `(keep, defer)`: a task dated more than `LEAD_DAYS`
/// ahead is deferred to the scheduled backlog; undated, due-soon, overdue and parked stay
/// (a parked task waits in the note's `### Parked`, where the human can see it).
fn route_by_due(lines: &[String], today: NaiveDate) -> (Vec<String>, Vec<String>) {
    let horizon = today + chrono::Duration::days(LEAD_DAYS);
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
        if !is_note(l) {
            deferring =
                !md::is_parked(l) && md::find_due(l, today).is_some_and(|due| due > horizon);
        }
        if deferring {
            defer.push(l.clone());
        } else {
            if !is_note(l) {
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
fn promote_schedule(content: &str, today: NaiveDate) -> (Vec<String>, String) {
    let horizon = today + chrono::Duration::days(LEAD_DAYS);
    let mut promoted = Vec::new();
    let mut out: Vec<String> = Vec::new();
    let mut in_active = false;
    let mut consumed = false; // the line above left the schedule, so its notes go too
    for line in content.lines() {
        if consumed && is_note(line) {
            promoted.push(line.to_string());
            continue;
        }
        consumed = false;
        if let Some(rest) = line.strip_prefix("## ") {
            in_active = rest.trim().eq_ignore_ascii_case("Active");
            out.push(line.to_string());
            continue;
        }
        if in_active && md::is_task(line) && !md::is_checked(line) {
            // A `[date]` fires ONCE: emit it and drop the master line.
            if let Some(due) = md::find_due(line, today) {
                if due <= horizon {
                    promoted.push(md::stamp_line(line, today, today));
                    consumed = true;
                    continue;
                }
            }
            // An `(every:…)` fires EVERY matching day: emit a copy, keep the master line.
            // Checked before the fall-through so a line carrying both tokens still lands
            // in exactly one branch — the date wins, because a dated one-off that also
            // repeats is a contradiction and the date is the more specific instruction.
            if md::recurs_on(line, today) {
                promoted.push(md::stamp_line(&md::strip_every(line), today, today));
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
                && is_date(stem)
                && stem != today_s
            {
                dates.push(path);
            }
        }
    }
    dates.sort();
    Ok(dates.pop())
}

fn is_date(s: &str) -> bool {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

fn file_date(path: &Path) -> Option<NaiveDate> {
    let stem = path.file_stem()?.to_str()?;
    NaiveDate::parse_from_str(stem, "%Y-%m-%d").ok()
}

/// Render the Sentinel registry for the daily note: a one-line roster summary, then a
/// line per watch that actually needs the human (TRIP / ERROR / paused).
///
/// A healthy watch is deliberately NOT given a line. This section used to print all ten
/// with their full assertion and target, which is ~2000 characters of prose reporting
/// that nothing is wrong — in the note whose whole point is the human's focus. The
/// detail did not become less true, it just does not belong on a glance surface:
/// `watch-companion-loop list --long` is where a watch explains itself. The summary
/// line follows the `## Comms` pattern in the same note (counts up top, only what needs
/// you below).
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
    let dt = chrono::DateTime::from_timestamp(newest, 0)?.with_timezone(&Local);
    Some(dt.format("%m-%d %H:%M").to_string())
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

/// The inbox page, its score read only when the page will be published ([`inbox_present`]).
pub(crate) fn inbox_page(p: &Profile) -> status::Page {
    inbox_page_scored(p, true)
}

/// The inbox page with the triage score read fresh from judge-eval and kept in
/// [`score_cache`], or, when `fresh` is false, the score the last fresh read kept, so a
/// report filed or read does not wait on judge-eval.
fn inbox_page_scored(p: &Profile, fresh: bool) -> status::Page {
    let cache = score_cache(p);
    let score = match (inbox_present(p), fresh) {
        (false, _) => None,
        (true, true) => {
            let s = triage_score(p, JUDGE_EVAL_BIN, JUDGE_EVAL_TIMEOUT);
            let _ = fs::write(&cache, s.as_deref().unwrap_or_default());
            s
        }
        (true, false) => fs::read_to_string(&cache)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    };
    inbox_page_in(p, &all_project_dirs(), score.as_deref())
}

/// The triage score the last fresh inbox page read, next to the chain event log.
fn score_cache(p: &Profile) -> PathBuf {
    crate::ingest::path(p).with_file_name("inbox-triage-score")
}

/// The one scorer of every runner lane, inbox-triage's included (`~/.local/src/docs/judges.md`).
const JUDGE_EVAL_BIN: &str = "judge-eval";
/// A timeout guard: judge-eval reads in about 4s (2026-11-22), and a stuck one must not hold
/// the page or the sweep step; `notes report add` and `read` reuse the kept score.
const JUDGE_EVAL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// inbox-triage's 7d score as `<bin> inbox-triage --json` words it in its `score_7d`, the cell
/// agent-web's Workers table shows: `<text> (<title>)`, such as `87% untouched (7d, 407 of 470
/// right, 283 pending, triage-untouched)`. judge-eval reads `p`'s record (`NOTES_PROFILE`).
/// None, with the reason on stderr, when judge-eval gives no such cell within `limit`: the page
/// then shows no score rather than one counted a second way.
fn triage_score(p: &Profile, bin: &str, limit: std::time::Duration) -> Option<String> {
    let why = match read_bounded(
        std::process::Command::new(bin)
            .args(["inbox-triage", "--json"])
            .env("NOTES_PROFILE", &p.name),
        limit,
    ) {
        Ok(out) => {
            let cell = serde_json::from_slice::<serde_json::Value>(&out)
                .ok()
                .and_then(|v| {
                    v.get("agents")?
                        .as_array()?
                        .iter()
                        .find(|a| a.get("agent").and_then(|n| n.as_str()) == Some("inbox-triage"))?
                        .get("score_7d")
                        .cloned()
                });
            let field = |k: &str| cell.as_ref()?.get(k)?.as_str().map(str::to_string);
            match (field("text"), field("title")) {
                (Some(text), Some(title)) => return Some(format!("{text} ({title})")),
                _ => format!("{bin} inbox-triage --json gave no score_7d"),
            }
        }
        Err(why) => why,
    };
    eprintln!("(no triage score on the inbox page: {why})");
    None
}

/// `cmd`'s stdout once it exits 0, its stderr passed through; killed past `limit`.
fn read_bounded(
    cmd: &mut std::process::Command,
    limit: std::time::Duration,
) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdout(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.read_to_end(&mut buf);
        let _ = tx.send(buf);
    });
    let Ok(out) = rx.recv_timeout(limit) else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("{name} gave no answer in {}s", limit.as_secs()));
    };
    match child.wait() {
        Ok(st) if st.success() => Ok(out),
        Ok(st) => Err(format!("{name} exited {st}")),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

/// What the intake sweep did on one day and what still waits, read from the record, the outbox
/// and the sheets. [`collect_inbox`] fills it; [`render_inbox`] turns it into the page and
/// reads nothing.
struct InboxDay {
    today: String,
    /// The day's intake events, the record's order.
    events: Vec<crate::ingest::Event>,
    filed: usize,
    joined: usize,
    planned: usize,
    added: usize,
    moved: usize,
    left: usize,
    refused: usize,
    dropped: Result<usize>,
    /// Each ask intake made of the human, once per text.
    asks: Vec<InboxAsk>,
    /// What intake last did with each outbox line it did not file (`refused` or `not filed`),
    /// and why, by the line's text.
    outbox_why: std::collections::HashMap<String, (&'static str, String)>,
    /// The outbox lines, once per text, oldest first.
    waiting: Vec<crate::sheet::InboxLine>,
    /// Today's quick-captures, as page heads.
    captures: Vec<String>,
    /// Each sheet's `## Inbox` that holds lines: (project, count).
    inboxes: Vec<(String, usize)>,
    links: InboxLinks,
    reports: Vec<String>,
    decisions: Vec<String>,
}

impl InboxDay {
    /// What waits (the outbox plus every sheet's `## Inbox`, the count `board --json` carries as
    /// `.inbox`) and how much of it is the outbox, for the page's stat line.
    fn waiting_words(&self) -> String {
        let sheets: usize = self.inboxes.iter().map(|(_, n)| n).sum();
        format!(
            "{} waiting ({} in the outbox)",
            self.waiting.len() + sheets,
            self.waiting.len()
        )
    }
}

/// Each project's sheet, as the wikilink target.
type InboxLinks = std::collections::HashMap<String, String>;

/// One ask intake made of the human: `i` is the event's place in the record.
struct InboxAsk {
    i: usize,
    at: String,
    from: String,
    text: String,
    /// The ask's id: answer it there and the line files itself.
    id: String,
}

/// Project `n` as a link to its sheet; as written when it has none.
fn inbox_name(links: &InboxLinks, n: &str) -> String {
    match links.get(n) {
        Some(s) => format!("[[{s}|{n}]]"),
        None => n.to_string(),
    }
}

/// Each project's sheet, keyed by project. A name that two dirs share is read from the first.
fn inbox_sheets(dirs: &[(String, PathBuf)]) -> std::collections::HashMap<String, PathBuf> {
    let mut sheets = std::collections::HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for (n, d) in dirs.iter().filter(|(n, _)| seen.insert(n.as_str())) {
        if let Some(s) = crate::project_tasks::task_sheet(d) {
            sheets.insert(n.clone(), s);
        }
    }
    sheets
}

/// The day's intake counts and what intake asked, left and refused, from the record's events.
fn tally_intake(day: &mut InboxDay) {
    // A line a later sweep leaves, refuses or asks again counts once: each set holds
    // (where, text).
    let mut left_lines: std::collections::HashSet<(&str, &str)> = Default::default();
    let mut refused_lines = left_lines.clone();
    let mut asked: std::collections::HashSet<&str> = Default::default();
    let events = &day.events;
    for (i, ev) in events.iter().enumerate() {
        match ev.action.as_str() {
            "moved" => {
                let filed_later = |e: &crate::ingest::Event| {
                    matches!(e.action.as_str(), "filed" | "dup")
                        && e.from == ev.to
                        && e.text == ev.text
                };
                if !events[i + 1..].iter().any(filed_later) {
                    day.moved += 1;
                }
            }
            "filed" => day.filed += 1,
            "dup" => day.joined += 1,
            "added" if session_intake(ev) => day.added += 1,
            "planned" => day.planned += 1,
            "refused" => {
                refused_lines.insert((&ev.from, &ev.text));
                if ev.from == "outbox" {
                    day.outbox_why.insert(
                        ev.text.clone(),
                        (
                            "refused",
                            ev.why.clone().unwrap_or_else(|| "no reason given".into()),
                        ),
                    );
                }
            }
            "left" => {
                left_lines.insert((&ev.from, &ev.text));
                if ev.from == "outbox" {
                    day.outbox_why.insert(
                        ev.text.clone(),
                        (
                            "not filed",
                            ev.why.clone().unwrap_or_else(|| "no reason given".into()),
                        ),
                    );
                }
            }
            "asked" if asked.insert(&ev.text) => day.asks.push(InboxAsk {
                i,
                at: ev.ts.get(11..16).unwrap_or("--:--").to_string(),
                from: ev.from.clone(),
                text: ev.text.clone(),
                id: ev.why.clone().unwrap_or_default(),
            }),
            _ => {}
        }
    }
    (day.left, day.refused) = (left_lines.len(), refused_lines.len());
}

/// Today's quick-captures: the bullet lines in `captures/<today>.md` outside its `## Dropped`,
/// each with a short `(sess <id>)` suffix when it carried a session marker.
fn inbox_captures(p: &Profile, today: &str) -> Vec<String> {
    let content = fs::read_to_string(p.captures.join(format!("{today}.md"))).unwrap_or_default();
    let lines: Vec<&str> = content.lines().collect();
    let gone = md::section_span(&lines, crate::line_store::DROPPED).unwrap_or(0..0);
    lines
        .iter()
        .enumerate()
        .filter(|(i, l)| !gone.contains(i) && l.trim_start().starts_with("- "))
        .map(|(_, l)| *l)
        .filter_map(|line| {
            let core = inbox_core(line)?;
            let suffix = md::comment_marker(line, "session")
                .map(|id| format!(" (sess {})", id.split('-').next().unwrap_or(&id)))
                .unwrap_or_default();
            Some(format!("captured: {core}{suffix}"))
        })
        .collect()
}

/// Every read the inbox page needs for today: the record, the outbox, the captures, the
/// sheets, the reports and the open decisions. Each project is found in `dirs` (name, dir).
fn collect_inbox(p: &Profile, dirs: &[(String, PathBuf)]) -> InboxDay {
    let today_date = Local::now().date_naive();
    let today = today_date.format("%Y-%m-%d").to_string();
    // The queue, dispatch and land steps share the record but are not intake.
    // Other hosts' admissions too (razer-laptop runs inbox-triage), as `notes log` shows them.
    let mut events = crate::ingest::fleet_day(p, &today);
    events.retain(crate::ingest::Event::is_intake);
    let sheets = inbox_sheets(dirs);
    let links: InboxLinks = sheets
        .iter()
        .map(|(k, s)| (k.clone(), config::wikilink(&p.vault, s)))
        .collect();
    let waiting = crate::waiting::outbox(p);
    // Each sheet's `## Inbox` that holds lines.
    let inboxes: Vec<(String, usize)> = dirs
        .iter()
        .map(|(n, d)| (n.clone(), crate::waiting::sheet_lines(d).len()))
        .filter(|(_, count)| *count > 0)
        .collect();
    let mut day = InboxDay {
        dropped: dropped_today(p, &sheets, today_date),
        captures: inbox_captures(p, &today),
        reports: crate::report::inbox_lines(p, today_date),
        decisions: decisions(dirs, &|n| inbox_name(&links, n)),
        today,
        events,
        filed: 0,
        joined: 0,
        planned: 0,
        added: 0,
        moved: 0,
        left: 0,
        refused: 0,
        asks: Vec::new(),
        outbox_why: Default::default(),
        waiting,
        inboxes,
        links,
    };
    tally_intake(&mut day);
    day
}

/// The inbox status page: the reports filed for the human, what waits on them, and what the
/// intake sweep did today, counted. `notes log` keeps every line and where it went.
///
/// - Reports (first): the report stream, [`crate::report::inbox_lines`].
/// - Needs you: each line still in the outbox, once, with intake's latest why when it left the
///   line unfiled (`in the outbox, not filed: <line>`); each ask intake made of the human; and
///   today's quick-captures (the bullet lines in `captures/<today>.md`, each with a short
///   `(sess <id>)` suffix when it carried a session marker, so it links back via `claude -r`).
///   A line intake left that is no longer in the outbox, and a write intake refused, are
///   intake's own, so they are counted and never listed here.
/// - Handled today: one line counting what intake filed, joined, planned, added and moved.
/// - Waiting in project inboxes: each sheet whose `## Inbox` holds lines, with the count.
///
/// Each project is found in `dirs` (project name, dir). The stat line ends with `score`, the
/// triage lane's score from [`triage_score`], when there is one.
fn inbox_page_in(p: &Profile, dirs: &[(String, PathBuf)], score: Option<&str>) -> status::Page {
    render_inbox(&collect_inbox(p, dirs), score)
}

/// The Needs you rows from the outbox: each line once, with intake's why when it left it.
/// A line intake asked about is listed once, as its ask.
fn outbox_rows(day: &InboxDay) -> Vec<status::Row> {
    let asked: std::collections::HashSet<&str> = day.asks.iter().map(|a| a.text.as_str()).collect();
    let waiting = day.waiting.iter().enumerate();
    waiting
        .filter(|(_, l)| !asked.contains(l.text.as_str()))
        .map(|(i, l)| {
            let (head, detail) = match day.outbox_why.get(l.text.as_str()) {
                Some((verb, why)) => (
                    format!("in the outbox, {verb}: {}", l.text),
                    vec![("why".to_string(), why.to_string())],
                ),
                None => (format!("waiting in the outbox: {}", l.text), vec![]),
            };
            status::Row {
                attention: true,
                sort: (0, format!("o{i:04}")),
                head,
                detail,
            }
        })
        .collect()
}

/// Count the synced store entries, including drops another host made without a local event.
fn dropped_today(
    p: &Profile,
    sheets: &std::collections::HashMap<String, PathBuf>,
    today: NaiveDate,
) -> Result<usize> {
    let count = |text: &str| {
        crate::line_store::dropped(text)
            .iter()
            .filter(|d| d.on == Some(today))
            .count()
    };
    let mut total = 0;
    for path in std::iter::once(&p.outbox).chain(sheets.values()) {
        match fs::read_to_string(path) {
            Ok(text) => total += count(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
        }
    }
    for (_, content) in crate::inbox::files(p)? {
        total += count(&content);
    }
    Ok(total)
}

fn dropped_row(day: &InboxDay) -> status::Row {
    let count = match &day.dropped {
        Ok(n) => n.to_string(),
        Err(e) => format!("not read ({e:#})"),
    };
    row(false, 0, format!("dropped today: {count}; list: `notes outbox dropped`, `notes ptask <project> inbox dropped`, `notes inbox dropped`"), vec![])
}

/// The inbox page for the day [`collect_inbox`] read. It reads nothing itself.
fn render_inbox(day: &InboxDay, score: Option<&str>) -> status::Page {
    let mut rows: Vec<status::Row> = vec![dropped_row(day)];
    for ask in &day.asks {
        let from = inbox_name(&day.links, &ask.from);
        rows.push(row(
            true,
            ask.i,
            format!("{} asked you ({from}): {}", ask.at, ask.text),
            vec![("answer".into(), format!("agent-ask card {}", ask.id))],
        ));
    }
    rows.extend(outbox_rows(day));
    for (i, head) in day.captures.iter().enumerate() {
        rows.push(status::Row {
            attention: true,
            sort: (1, format!("{i:04}")),
            head: head.clone(),
            detail: vec![],
        });
    }
    let InboxDay {
        filed,
        joined,
        planned,
        added,
        moved,
        left,
        refused,
        ..
    } = *day;
    if filed + joined + planned + added + moved + left + refused > 0 {
        rows.push(status::Row {
            attention: false,
            sort: (2, String::new()),
            head: format!(
                "{filed} filed, {joined} joined, {planned} planned, {added} added by sessions, {moved} moved to a project inbox, {left} left, {refused} refused; each line and where it went: `notes log`"
            ),
            detail: vec![],
        });
    }
    let mut inboxes: Vec<String> = day
        .inboxes
        .iter()
        .map(|(n, count)| format!("{}: {count} waiting", inbox_name(&day.links, n)))
        .collect();
    inboxes.sort();
    inboxes.dedup();
    status::Page {
        feed: status::Feed::Inbox,
        stat: Some(format!(
            "{}: {filed} filed, {joined} joined, {planned} planned, {added} added by sessions, {left} left, {} asked you, {refused} refused, {}, {} captured{}",
            day.today,
            day.asks.len(),
            day.waiting_words(),
            day.captures.len(),
            score.map(|s| format!("; triage score {s}")).unwrap_or_default()
        )),
        rows,
        head: vec![status::Section {
            heading: "Reports".into(),
            guide: Some(
                "Filed for you to read. Older ones: `notes report list`, or agent-web Today -> Reports."
                    .into(),
            ),
            lines: day.reports.clone(),
        }],
        lead: vec![status::Section {
            heading: "Decisions for you".into(),
            guide: Some("Answer in the outbox: `<id>: <your answer>`".into()),
            lines: day.decisions.clone(),
        }],
        more: vec![
            ("Waiting in project inboxes".into(), inboxes),
            ("Your sheets, changed by sessions".into(), sheet_actions(&day.events)),
        ],
    }
}

/// Decisions listed by name; past this many the rest are counted per project.
const DECISIONS_SHOWN: usize = 10;

/// Every open `decide(...)` row of every project, either owner's, as page lines
/// `<id> <project>[ (agent)]: <words> (<priority>, <age>d)`: the highest priority first,
/// then the oldest. Past [`DECISIONS_SHOWN`] one line counts the rest per project. The rows are
/// read where `notes board` reads them; the page is the one place that lists them all.
fn decisions(dirs: &[(String, PathBuf)], name: &dyn Fn(&str) -> String) -> Vec<String> {
    use crate::agent_sheet::{owner, Lane};
    let today = Local::now().date_naive();
    // (priority rank, since, id, project, line)
    let mut found: Vec<(usize, NaiveDate, String, &str, String)> = Vec::new();
    for (n, d) in dirs {
        let Some(open) = crate::project_tasks::current_rows_for_dir(d) else {
            continue;
        };
        for l in open.rows.iter().map(|r| &r.text) {
            if crate::projects::row_type_area(l).is_none_or(|(t, _)| t != "decide") {
                continue;
            }
            let Some(id) = md::row_id(l) else { continue };
            let tag = md::task_priority(l).unwrap_or(md::default_priority());
            let rank = md::PRIORITIES
                .iter()
                .position(|(_, t, _)| *t == tag)
                .unwrap_or(md::DEFAULT_PRIORITY);
            let since = md::find_since(l, today).unwrap_or(today);
            let tags: Vec<String> = md::find_hashtags(l)
                .into_iter()
                .map(|t| format!("#{t}"))
                .collect();
            let text = md::task_text(l);
            let words: Vec<&str> = text
                .split_once("): ")
                .map_or(text.as_str(), |(_, r)| r)
                .split_whitespace()
                .filter(|w| !tags.contains(&w.to_lowercase()))
                .collect();
            let board = if owner(l) == Lane::Agent {
                " (agent)"
            } else {
                ""
            };
            let line = format!(
                "{id} {}{board}: {} ({}, {}d)",
                name(n),
                words.join(" "),
                md::PRIORITIES[rank].0,
                (today - since).num_days()
            );
            found.push((rank, since, id, n.as_str(), line));
        }
    }
    found.sort_by(|a, b| (a.0, a.1, &a.2).cmp(&(b.0, b.1, &b.2)));
    found.dedup_by(|a, b| a.2 == b.2);
    let rest = found.split_off(found.len().min(DECISIONS_SHOWN));
    let mut lines: Vec<String> = found.into_iter().map(|f| f.4).collect();
    if !rest.is_empty() {
        let mut per: std::collections::BTreeMap<&str, usize> = Default::default();
        for f in &rest {
            *per.entry(f.3).or_default() += 1;
        }
        let mut per: Vec<(&str, usize)> = per.into_iter().collect();
        per.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        let by: Vec<String> = per.iter().map(|(p, c)| format!("{p} {c}")).collect();
        lines.push(format!("... and {} more: {}", rest.len(), by.join(", ")));
    }
    lines
}

/// A session's or a runner's new row on a human sheet: intake that did not come through the
/// sweep, so the page counts it under Handled today. The human's own adds and the agent lane's
/// follow-ups are counted under "Your sheets, changed by sessions".
fn session_intake(e: &crate::ingest::Event) -> bool {
    e.action == "added" && e.lane == "human" && e.id.is_some() && e.by != "human"
}

/// Past this many, the page lists the newest and points at `notes log`.
const SHEET_ACTIONS_SHOWN: usize = 10;

/// The day's verb writes for the page: a line each for a row a session changed on the human's
/// own sheets, the newest [`SHEET_ACTIONS_SHOWN`], oldest first; every other write (the
/// human's own, Focus, the agent boards, dispatch's notes) is one count, `notes log` has each.
/// Intake has its own rows above, so a line added to the outbox, or added and then filed, or a
/// session's new row on a human sheet, is not told twice here.
fn sheet_actions(events: &[crate::ingest::Event]) -> Vec<String> {
    // A sweep wrote no sheet itself: its summary is on Log, a stopped one on the pipeline line.
    // An inbox line dropped is intake too.
    let told_above = |i: usize, e: &crate::ingest::Event| {
        agent_core::lines::INTAKE_STEPS.contains(&e.action.as_str())
            || e.action == "dropped"
            || session_intake(e)
            || (e.action == "added"
                && (e.from == "outbox"
                    || events[i + 1..].iter().any(|n| {
                        matches!(n.action.as_str(), "filed" | "dup")
                            && n.from == e.from
                            && n.text == e.text
                    })))
    };
    let (yours, rest): (Vec<_>, Vec<_>) = events
        .iter()
        .enumerate()
        .filter(|(i, e)| !told_above(*i, e))
        .map(|(_, e)| e)
        // A writer is a session or a runner unless it is the human or unrecorded.
        .partition(|e| {
            (e.lane == "human" || e.from == "focus") && !matches!(e.by.as_str(), "human" | "")
        });

    let hidden = yours.len().saturating_sub(SHEET_ACTIONS_SHOWN);
    let mut lines = Vec::new();
    if hidden > 0 {
        lines.push(format!("+{hidden} older, not shown: `notes log`"));
    }
    // `log_line` leads with `YYYY-MM-DD `; the page is one day, so its rows lead with the time.
    lines.extend(yours[hidden..].iter().map(|e| {
        let l = crate::ingest::log_line(e);
        l.get(11..).unwrap_or(&l).to_string()
    }));
    match rest.len() {
        0 => {}
        1 => lines.push("1 other write: `notes log`".into()),
        n => lines.push(format!("{n} other writes: `notes log`")),
    }
    lines
}

/// One event's row: under Needs you when `attention`, in the record's order.
fn row(attention: bool, i: usize, head: String, detail: Vec<(String, String)>) -> status::Row {
    status::Row {
        attention,
        sort: (if attention { 0 } else { 2 }, format!("{i:04}")),
        head,
        detail,
    }
}

/// Publish the inbox page and take any `## Inbox` section out of the note. The page is owned
/// by the machine that runs the intake sweep, the one holding the chain event log: that record
/// is per-machine state, so a second machine rendering the page from its own (empty) record
/// would fight the first through the vault's git sync.
fn refresh_inbox(p: &Profile, log: &Logger, note: &Path) -> Result<()> {
    publish_and_strip(p, log, note, &inbox_page(p), inbox_present(p), "Inbox")
}

fn inbox_present(p: &Profile) -> bool {
    p.captures.is_dir() && crate::ingest::path(p).exists()
}

/// `notes ingest page`: publish the inbox page alone, which the sweep runs after each pass so
/// the summary is current without a full `notes today`.
pub fn publish_inbox_page(p: &Profile, log: &Logger) -> Result<i32> {
    status::publish(&p.root, &p.daily, log, &inbox_page(p), inbox_present(p))?;
    Ok(0)
}

/// Publish the inbox page with the kept triage score, for `notes report add` and `read`:
/// judge-eval takes seconds, and a mark-read click in agent-web waits on this.
pub fn publish_inbox_page_kept_score(p: &Profile, log: &Logger) -> Result<()> {
    let page = inbox_page_scored(p, false);
    status::publish(&p.root, &p.daily, log, &page, inbox_present(p))?;
    Ok(())
}

/// Core text of an inbox capture line, for display + dedup: strip a leading bullet or
/// checkbox (`-`, `- [ ]`, `- [x]`), a trailing `<!-- … -->` comment (the source's
/// session marker), and a trailing ` (sess …)` suffix (a re-rendered task). `None` when
/// nothing meaningful remains.
fn inbox_core(line: &str) -> Option<String> {
    let t = line.trim();
    let rest = t
        .strip_prefix("- [ ]")
        .or_else(|| t.strip_prefix("- [x]"))
        .or_else(|| t.strip_prefix("- [X]"))
        .or_else(|| t.strip_prefix('-'))?;
    let mut rest = rest.trim();
    if let Some(i) = rest.find("<!--") {
        rest = rest[..i].trim_end();
    }
    if rest.ends_with(')') {
        if let Some(p) = rest.rfind(" (sess ") {
            rest = rest[..p].trim_end();
        }
    }
    if rest.is_empty() {
        None
    } else {
        Some(rest.to_string())
    }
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
