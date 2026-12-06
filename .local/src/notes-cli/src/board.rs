//! `notes board` - every project's open version: the queue and the agent sheets, one file each.
//!
//! WHY THIS IS A FILE AND NOT A SECTION
//!
//! The daily note is the human's FOCUS surface. Rendering the board into it was the
//! obvious move and is the wrong one: the note is what gets opened in nvim every morning,
//! and anything pasted above `## Focus` competes with the one list the human actually
//! maintains. `## Current Projects` already proved that — a static index copy that earned
//! its removal. So the board is a file the footer LINKS: visible in one click, never in
//! the way.
//!
//! WHY IT CANNOT DISAGREE WITH `notes ptask list`
//!
//! It reads each project's `## Tasks` through `project_tasks::current_rows_for_dir` - the same
//! sheet, the same heading resolution and the same open-task predicate that `notes ptask
//! list` uses. There is one list, rendered twice, rather than two
//! lists that drift. The two boards read two SHEETS through that one parser: the project's
//! own `README.md` and its `agent/README.md`. Neither filters the other, so no board can
//! hide a row from the list it belongs to.
//!
//! CROSS-PROFILE ON PURPOSE
//!
//! Every profile's projects land in one file. "I don't know where <that app> is" was a
//! real complaint: per-profile surfaces mean the work you are not currently looking at is
//! invisible, which is the failure mode a board exists to prevent.

use crate::agent_sheet::Lane;
use crate::config::{self, Profile};
use crate::daily;
use crate::logging::Logger;
use crate::md;
use crate::project_sweep;
use crate::project_tasks;
use crate::sheet::{self, V};
use agent_core::fmt;
use anyhow::{Context, Result};
use chrono::Local;
use std::fs;
use std::path::PathBuf;

mod release;
pub use release::*;

mod ids;
// The open rows by their #of/ parent in any release: the feed's `open_of`.
mod open_of;
pub use ids::*;
use open_of::open_parents;
// The open rows aimed past the open version: the feed's `later`, with --later.
mod later;
use later::later_rows;
// Which rows Today counts, and the test that pins it to the hub's AGENTS chip.
mod agent_board;
// Running (`run:`) vs queued: the split of the totals' `doing`.
mod running;

pub(crate) mod id_rows;

/// THE board — one file, one address, the same for every org.
///
/// This used to derive from the profile's own `project_index`, which made a cross-org artifact
/// have a per-org address. Two things went wrong at once and neither was visible: `write()`
/// resolved the ACTIVE profile, so the aggregate landed wherever the current org happened to
/// point (personal, in practice) and `notes --profile bnb today` silently rewrote personal's
/// file; while `ensure_footer` used the PER-PROFILE address, so every non-active org's daily
/// note linked a `board.md` that had never been written there. Verified on disk: one board
/// existed, and bnb's note carried a dangling `Board: [[projects/board]]`.
///
/// Anchoring to the vault removes the disagreement by construction — there is no longer a
/// per-profile answer for the two sides to differ on.
pub fn board_path(p: &Profile) -> Option<PathBuf> {
    Some(p.board.clone())
}

/// The agent board, DERIVED as a sibling of the board rather than configured separately.
///
/// Same argument `board_path` makes above: one address, identical on every profile. A second
/// config key would be a second thing to get wrong, and two surfaces that disagree about
/// where the agent lane lives is exactly the bug that left orgs linking a board nobody wrote.
pub fn agent_board_path(p: &Profile) -> Option<PathBuf> {
    Some(p.board.with_file_name("agent-board.md"))
}

/// A project's name as a link to the SHEET the rows came from, so the board is a launchpad
/// and not just a readout: the whole point of seeing "14 open" is getting to the file where
/// you fill the next one in.
///
/// Vault-relative, like the daily note's footer link to the board, because the board is one
/// cross-org file at the vault root. A profile-root-relative target resolves only for
/// `personal` (whose root IS the vault) and dangles for every other org - the same class of
/// bug `board_path` above documents.
///
/// Falls back to the bare name when the vault cannot be resolved or the sheet is missing. An
/// unlinked heading is a cosmetic loss; a dangling wikilink is a broken promise.
fn linked_name(name: &str, dir: &std::path::Path) -> String {
    let Ok(p) = config::resolve(None) else {
        return name.to_string();
    };
    link_for(name, &p.vault, project_tasks::task_sheet(dir).as_deref())
}

/// The pure half of [`linked_name`]: vault + sheet -> the heading text.
///
/// Split out so the link rule is testable without a configured vault and without writing a
/// scratch project into the human's real notes to exercise it.
fn link_for(name: &str, vault: &std::path::Path, sheet: Option<&std::path::Path>) -> String {
    let Some(sheet) = sheet else {
        return name.to_string();
    };
    let target = config::wikilink(vault, sheet);
    // `wikilink` returns the path UNCHANGED when it is not under `vault`, so an absolute or
    // `..`-escaping target means "outside the vault" and must not become a link.
    if target.is_empty() || target.starts_with("..") || target.starts_with('/') {
        return name.to_string();
    }
    format!("[[{target}|{name}]]")
}

/// The open version's rows of `lane` for this project.
///
/// The lane names a DIRECTORY, so this is one parser pointed at one of two sheets rather
/// than one sheet split by a tag. A board can no longer hide a row from the human's own
/// list, which is what a filtered human lane did.
/// Tasks only: an epic is a deliverable, listed by `notes ptask <p> epics` and the web's epics chip.
fn lane_tasks(dir: &std::path::Path, lane: Lane) -> Option<(String, Vec<String>)> {
    let w = project_tasks::current_rows_for_dir(&lane.dir(dir))?;
    let rows = w.rows.into_iter().map(|r| r.text);
    Some((
        w.version,
        rows.filter(|t| !crate::epics::is_epic(t)).collect(),
    ))
}

/// The one line the human board gives a project's playtest.md: how many checks wait, linked
/// to the file. Never the rows themselves: they are played from the file. `None` when no check
/// is open.
fn playtest_line(dir: &std::path::Path) -> Option<String> {
    let vault = config::resolve(None).ok()?.vault;
    playtest_line_for(dir, &vault)
}

/// The pure half of [`playtest_line`], linked by the same fail-closed rule as a heading.
fn playtest_line_for(dir: &std::path::Path, vault: &std::path::Path) -> Option<String> {
    let n = crate::playtest::open_count(dir);
    if n == 0 {
        return None;
    }
    let link = link_for("playtest.md", vault, Some(&crate::playtest::path(dir)));
    Some(format!(
        "- {} waiting -> {link}\n",
        fmt::counted(n, "playtest check")
    ))
}

/// The `N open` tail both renderers share, so the two counts cannot disagree. On the agent
/// lane, project `name` at `dir` in [`tiers`]'s words, read from its feed entry.
fn counts(open: &[String], lane: Lane, name: &str, dir: &std::path::Path) -> String {
    match lane {
        Lane::Human => format!("{} open", open.len()),
        Lane::Agent => {
            feed_for_dir("", name, dir, chrono::Local::now().date_naive())
                .0
                .tiers
        }
    }
}

/// `Sprint O/C | Today N | Release epics E | Epic backlog B`, as every surface shows it: the
/// release windows' rows still open of the rows they hold ([`crate::window::Sprint`], left out
/// when none counts: no window recorded, or in the totals no project that runs sprints), the agent board's rows
/// ([`FeedRow::on_agent_board`]), and the human sheet's feature epics aimed at a release and not
/// ([`crate::epics::strip_counts`]). The one formatter: the feed carries its words (`tiers`, on
/// the feed and on each project), so hub-core and agent-web show them and format none.
pub(crate) fn tiers(
    sprint: crate::window::Sprint,
    today: usize,
    (epics, epic_backlog): (usize, usize),
) -> String {
    let head = if sprint.committed > 0 {
        format!("Sprint {}/{} | ", sprint.open, sprint.committed)
    } else {
        String::new()
    };
    format!("{head}Today {today} | Release epics {epics} | Epic backlog {epic_backlog}")
}

/// The feed totals of `p`'s projects in [`tiers`]'s words: what `notes doctor` and each
/// profile's heading on `agent-board.md` show.
pub(crate) fn agent_tiers(p: &config::Profile) -> String {
    let today = chrono::Local::now().date_naive();
    let (mut projects, mut rows) = (Vec::new(), Vec::new());
    for (name, summary) in daily::discover_project_dirs(p) {
        let Some(dir) = summary.parent() else {
            continue;
        };
        let (proj, r) = feed_for_dir(&p.name, &name, dir, today);
        projects.push(proj);
        rows.extend(r);
    }
    Totals::of(&rows, &projects).tiers()
}

/// One line per agent board (project) that holds more than `max` open `#urgent` rows (a board
/// holding more has no urgent left), or any older than `max_age_days` days (not being treated as
/// urgent) by its created tag, else its `since:` marker. The two bars are `kpi.urgent_per_board_max`
/// and `kpi.stale_urgent_d_max` in the settings registry (`config::urgent_bars`), not constants here
/// (a row with neither has no age and is not counted old). An epic is not counted: its priority
/// is derived from its children, which are counted themselves. Ordered by project name; empty
/// when every board is clear.
fn urgent_findings(
    rows: &[FeedRow],
    today: chrono::NaiveDate,
    max: usize,
    max_age_days: i64,
) -> Vec<String> {
    let mut by_board: std::collections::BTreeMap<&str, (usize, usize)> = Default::default();
    for r in rows {
        if r.lane != "agent"
            || r.r#type.as_deref() == Some("epic")
            || r.priority != "urgent"
            || r.untriaged
        {
            continue;
        }
        let old = r
            .since
            .as_deref()
            .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .is_some_and(|d| (today - d).num_days() > max_age_days);
        let e = by_board
            .entry(r.project.as_deref().unwrap_or("?"))
            .or_default();
        e.0 += 1;
        e.1 += usize::from(old);
    }
    by_board
        .into_iter()
        .filter(|(_, (n, old))| *n > max || *old > 0)
        .map(|(name, (n, old))| format!("{name} {n} urgent ({old} older than {max_age_days}d)"))
        .collect()
}

/// [`urgent_findings`] over every project of `p`, for `notes doctor`.
pub(crate) fn agent_urgent_findings(
    p: &config::Profile,
    max: usize,
    max_age_days: i64,
) -> Vec<String> {
    let today = chrono::Local::now().date_naive();
    let mut rows = Vec::new();
    for (name, summary) in daily::discover_project_dirs(p) {
        let Some(dir) = summary.parent() else {
            continue;
        };
        rows.extend(feed_for_dir(&p.name, &name, dir, today).1);
    }
    urgent_findings(&rows, today, max, max_age_days)
}

/// One project's rendered block, or `None` when it has no task sheet.
fn project_block(name: &str, dir: &std::path::Path, lane: Lane) -> Option<String> {
    let (version, open) = lane_tasks(dir, lane)?;

    let mut s = format!(
        "## {} · {version} — {}\n",
        linked_name(name, &lane.dir(dir)),
        counts(&open, lane, name, dir)
    );
    if open.is_empty() {
        // On the HUMAN board an idle project is a fact worth rendering: omitting it would
        // read as "not set up" rather than "nothing queued". On the agent board it is noise -
        // every project is scaffolded with an empty agent sheet, so rendering the idle ones
        // buries the working ones under sixteen empty stanzas.
        if lane == Lane::Agent {
            return None;
        }
        s.push_str("_(nothing queued)_\n");
    }
    for l in &open {
        s.push_str(&format!("- [ ] {}\n", render(l)));
    }
    if lane == Lane::Human {
        s.push_str(&playtest_line(dir).unwrap_or_default());
    }
    Some(s)
}

/// One project as a SINGLE line, for an org that is not the one you are working today.
///
/// The board has to hold every org or it is not a board, and it has to be readable or nobody
/// opens it. One client project contributing 47 multi-sentence rows made the two goals fight;
/// folding the orgs you are not in settles it without hiding anything, because the count is
/// still exact and the name is still a link to the full list. On the human board a project
/// with playtest checks waiting gets its playtest line indented under that one.
fn project_rollup_line(name: &str, dir: &std::path::Path, lane: Lane) -> Option<String> {
    let (version, open) = lane_tasks(dir, lane)?;
    if open.is_empty() && lane == Lane::Agent {
        return None; // same rule folded: an idle agent sheet is not worth a row
    }
    let mut s = format!(
        "- {} {version} - {}",
        linked_name(name, &lane.dir(dir)),
        counts(&open, lane, name, dir)
    );
    let next = open.first().map(|l| render(l));
    if let Some(next) = next {
        s.push_str(&format!(" - next: {}", truncate_words(&next, 60)));
    }
    s.push('\n');
    if let Some(pl) = playtest_line(dir).filter(|_| lane == Lane::Human) {
        s.push_str(&format!("  {pl}"));
    }
    Some(s)
}

/// Truncate on a word boundary so a folded line stays one line. Never mid-word: a rollup is
/// a pointer, and a pointer that reads as garbled text is worse than a shorter one.
fn truncate_words(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    for w in s.split_whitespace() {
        if out.chars().count() + w.chars().count() + 1 > max {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    // A single word longer than `max` leaves `out` empty; hard-cut it rather than emit
    // nothing, so the row still says something.
    if out.is_empty() {
        out = s.chars().take(max).collect();
    }
    format!("{out}...")
}

/// A task line as the board shows it: checkbox stripped, HTML comments dropped. Keeps the
/// text the human typed, so a board row is greppable back to its sheet.
///
/// A stray `#ai` is deliberately NOT stripped. The tag routes nothing now, and a board that
/// silently swallowed it would render a tagged row identically to an untagged one - leaving
/// whoever typed it waiting on an agent that was never told. Let it show as the raw text it
/// is; `notes doctor` reports it.
fn render(line: &str) -> String {
    // `task_text`, not `task_key`: the latter lower-cases because it is a de-duplication
    // key, which turned every board row into `pr #423`.
    md::task_text(line)
}

/// Render + write the board across every configured profile. Returns its path.
///
/// A profile that fails to resolve is skipped rather than fatal: this runs from
/// `notes today`, and one broken profile must not stop the note being written — the same
/// rule `focus::list_all` follows.
pub fn write(log: &Logger) -> Result<Option<PathBuf>> {
    let active = config::resolve(None)?;
    // Before rendering: every project has an agent sheet, and its human sheet links there.
    // Here rather than in `write_one` because that runs once per LANE and this is per
    // project - and because a board that renders a link to a file nobody created is the
    // dangling-wikilink failure `link_for` exists to prevent.
    let _ = crate::agent_sheet::ensure_all(log);
    let human = board_path(&active);
    if let Some(p) = agent_board_path(&active) {
        write_one(log, &p, Lane::Agent)?;
        retire_ai_board(log, &p);
    }
    match human {
        Some(p) => write_one(log, &p, Lane::Human).map(Some),
        None => Ok(None),
    }
}

/// Delete the pre-rename `ai-board.md` once `agent-board.md` has been written in its place.
///
/// Without this the vault keeps a second board that nothing regenerates and nothing links: a
/// stale copy of the agent lane, frozen at whatever the last old binary wrote, indistinguishable
/// at a glance from the live one. That is the drift this whole layout exists to avoid.
///
/// Guarded on the `id: ai-board` line so it can only ever remove a file THIS code generated.
/// A best-effort cleanup, never fatal: a board that wrote fine must not fail the run (and
/// `notes today` calls this) because an old sibling could not be unlinked.
fn retire_ai_board(log: &Logger, agent_board: &std::path::Path) {
    let legacy = agent_board.with_file_name("ai-board.md");
    let Ok(content) = fs::read_to_string(&legacy) else {
        return;
    };
    if !content.lines().any(|l| l.trim() == "id: ai-board") {
        return;
    }
    match fs::remove_file(&legacy) {
        Ok(()) => log.info("board", &format!("retired {}", legacy.display())),
        Err(e) => log.info(
            "board",
            &format!("could not retire {}: {e}", legacy.display()),
        ),
    }
}

/// Render + write ONE board. Two lanes, one renderer, so `board.md` and `agent-board.md` cannot
/// disagree about what a project's list holds.
/// Both are `generated: true`: every host regenerates them, so store-sync's `derived` driver keeps one
/// side's copy whole instead of stopping the sync on a text conflict (ar-6890).
fn write_one(log: &Logger, path: &std::path::Path, lane: Lane) -> Result<PathBuf> {
    let today = Local::now().date_naive().format("%Y-%m-%d");
    let (id, title, blurb) = match lane {
        Lane::Human => (
            "board",
            "Board",
            "_Every project's `## Tasks` - the queue, every open item whoever does \
             it. What the agents are breaking down underneath it is on the \
             [[lab/projects/agent-board|agent board]]. Generated by `notes board` (and each \
             `notes today`) from the project sheets - edit a task on its project \
             sheet, never here._",
        ),
        Lane::Agent => (
            "agent-board",
            "Agent board",
            "_Each project's `agent/README.md` — the agents' working board: the subtasks and \
             state under a queue row, so interrupted work can be picked up. The queue \
             itself is on the [[lab/projects/board|board]]. Generated by `notes board`; edit \
             a task on its agent sheet, never here._",
        ),
    };
    let mut s = format!(
        "---\nid: {id}\ngenerated: true\ntags: [board, projects]\n---\n\n# {title} — {today}\n\n{blurb}\n\n"
    );

    // Order and fold are read from config, not decided here. A board whose lead org depends
    // on `names.sort()` puts the most important work first only by luck of the alphabet.
    let layout = config::board_layout().unwrap_or_default();

    let mut blocks = 0;
    for name in layout.sort(config::all_profile_names()?) {
        let Ok(p) = config::resolve(Some(&name)) else {
            continue;
        };
        let dirs = daily::discover_project_dirs(&p);
        if dirs.is_empty() {
            continue;
        }
        let full = layout.is_full(&name);
        let mut profile_blocks: Vec<String> = Vec::new();
        for (proj, summary) in &dirs {
            let Some(dir) = summary.parent() else {
                continue;
            };
            let rendered = if full {
                project_block(proj, dir, lane)
            } else {
                project_rollup_line(proj, dir, lane)
            };
            if let Some(b) = rendered {
                profile_blocks.push(b);
            }
        }
        if profile_blocks.is_empty() {
            continue;
        }
        // The profile is the grouping the human already thinks in (personal vs bnb vs a
        // job), and it is what `notes --profile X ptask` needs to act on a row.
        //
        // `_(folded)_` is load-bearing: without it a one-line-per-project org reads as a
        // project list that has lost its tasks, rather than a deliberate summary.
        if full {
            s.push_str(&format!("# {name}\n\n"));
        } else {
            s.push_str(&format!("# {name} _(folded)_\n\n"));
        }
        if lane == Lane::Agent {
            s.push_str(&format!("{}\n\n", agent_tiers(&p)));
        }
        for b in profile_blocks {
            blocks += 1;
            s.push_str(&b);
            // A full org's blocks are stanzas and each needs air; a folded org is ONE list
            // and a blank between its rows would break it into unrelated fragments.
            if full {
                s.push('\n');
            }
        }
        if !full {
            s.push('\n');
        }
    }

    if blocks == 0 {
        // Two different facts, and saying the wrong one sends you looking for a setup
        // problem that is not there. An idle agent board is the normal resting state.
        s.push_str(match lane {
            Lane::Human => "_(no project has a task sheet yet)_\n",
            Lane::Agent => "_(nothing in flight - no project has agent work open)_\n",
        });
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("creating board dir {}", parent.display()))?;
    }
    md::write_atomic(path, &s).with_context(|| format!("writing {}", path.display()))?;
    log.info(
        "board",
        &format!("wrote {blocks} project(s) to {}", path.display()),
    );
    Ok(path.to_path_buf())
}

/// `notes board --agent [--project N]...` — print the agent lane as `<project>\t<text>`.
///
/// The READ side of the board, for the session preflight: what an agent left unfinished on
/// this project, so a fresh session can pick the work up rather than restart it.
///
/// Three properties this must hold, all of them because a hook calls it at turn 1:
///
/// 1. NEVER writes. `run` regenerates board.md; this does not touch it. A preflight that
///    rewrites the human's board as a side effect of being asked a question is a
///    surprise, and it would fight `notes today` for the file.
/// 2. ALWAYS exits 0. No projects, no matches, no sheets, no `projects` dir configured --
///    all are ordinary answers meaning "nothing queued". Only a hard I/O error is an
///    error, and even then the caller guards with `|| true`.
/// 3. Reuses `lane_tasks` + `render`, so it cannot drift from what `agent-board.md` shows.
///    One resolver, not a second opinion about where a lane lives.
///
/// An empty `projects` filter means every project, so a caller that cannot resolve the
/// join still gets the whole lane rather than silence.
pub fn print_agent(projects: &[String]) -> Result<i32> {
    let wanted: Vec<String> = projects.iter().map(|p| p.to_lowercase()).collect();

    for name in config::all_profile_names()? {
        let Ok(p) = config::resolve(Some(&name)) else {
            continue;
        };
        for (proj, summary) in daily::discover_project_dirs(&p) {
            if !wanted.is_empty() && !wanted.contains(&proj.to_lowercase()) {
                continue;
            }
            let Some(dir) = summary.parent() else {
                continue;
            };
            for row in agent_rows_for_dir(&proj, dir) {
                println!("{row}");
            }
        }
    }
    Ok(0)
}

/// The per-project half of `print_agent`, split out so it is testable without a configured
/// profile tree. Returns `<project>\t<text>` rows from the agent sheet's open version.
///
/// WIRE FORMAT, not a display: `session-preflight.sh` splits these positionally on the tab.
/// Adding a column or a prefix breaks turn-1 injection in a hook that cannot report it.
fn agent_rows_for_dir(proj: &str, dir: &std::path::Path) -> Vec<String> {
    let Some((_version, open)) = lane_tasks(dir, Lane::Agent) else {
        return Vec::new();
    };
    open.iter()
        .map(|line| format!("{proj}\t{}", render(line)))
        .collect()
}

/// One row of the task feed: `notes board --json`, the one shape every board UI reads. Open
/// rows are the feed's `rows`, closed ones its `done`.
///
/// A VIEW over the sheets, never a store: each field is read off the line on each call, and
/// `raw` is the line itself, which a UI hands back to `notes ptask --exact` to act on it.
/// `version` is the sheet's version (`None` for a playtest check, which has none) and `game`
/// the playtest heading (`None` on a sheet row).
#[derive(Clone, Debug, serde::Serialize, PartialEq)]
struct FeedRow {
    profile: String,
    /// None for a Focus row: the daily cockpit belongs to the profile, not a project.
    project: Option<String>,
    lane: &'static str,
    version: Option<String>,
    game: Option<String>,
    state: &'static str,
    /// The row's tag as its word; an epic's is its most urgent open row's, or `empty` with none
    /// ([`epic_ranked`]).
    priority: &'static str,
    /// `#tier/N`: how hard the row is, which `fleet-dispatch` matches against a worker's max.
    tier: Option<u8>,
    /// `#worker/<name>`: the dispatch worker the row is assigned to.
    worker: Option<String>,
    /// `#requested`: the human asked for this row (their quote rides in it); never dispatched at night.
    requested: bool,
    /// The row's own `#vX.Y.Z` tag: the release it is aimed at (`None` when it has none, and
    /// then it ships with the sheet's open `version`).
    target: Option<String>,
    /// `plan` for a `#plan` row (a plan before work), else `None`. `oneshot` is retired
    /// (`RETIRED_TAGS`): a row with no `#plan` is worked in one shot.
    mode: Option<&'static str>,
    /// `#go`: the plan needs no review before the build.
    go: bool,
    /// The row carries an `#ask/<id>` gate: it waits on that ask (the id is in `tags_cased`).
    ask: bool,
    /// `YYYY-MM-DDTHH:MM` (local) while an open row's `#at/` gate is still ahead: dispatch will
    /// not start it before then, so a view shows it held, not open ([`crate::at_gate::held_until`]).
    /// Derived from the tag on each read, never written.
    held_until: Option<String>,
    /// An open row dispatch will not take and nobody is working: its latest verdict is a held exit
    /// ([`crate::dispatch_hold`]), or the human's `#hold/row-<id>` is on it. Never a started row.
    /// Neither the AGENTS chip nor its count lists it, since it cannot move.
    parked: bool,
    /// `<!-- id:<code>-<n> -->`: the row's stable id, which every `ptask` verb takes as a query.
    id: Option<String>,
    /// The `type(area):` prefix split out; `None` on a row without a well-formed one.
    r#type: Option<String>,
    area: Option<String>,
    /// `#size/s|m|l`: s a small single PR, m one PR, l needs a plan. The band of `points`
    /// when the row has them ([`crate::epics::POINTS`]), else its own `#size/` tag.
    size: Option<String>,
    /// `#pts/<n>`: the row's effort estimate on the points scale, `None` when unscored.
    points: Option<u32>,
    text: String,
    tags: Vec<String>,
    /// `tags` as written: `tags` is lower-cased for grouping, and a gate tag's value is data
    /// (`#ask/kxL6vp`), which agent-queue `gate` reads from here.
    tags_cased: Vec<String>,
    marker: Option<String>,
    since: Option<String>,
    /// `filed:YYYY-MM-DD` in the marker: the day the triager filed it from an inbox.
    filed: Option<String>,
    sheet: String,
    line: usize,
    raw: String,
    /// The lines indented under the row (`goal:`, `check:`, children), trimmed; empty for a
    /// Focus or playtest row.
    details: Vec<String>,
    /// False when the row's profile has `automation = false`: board automation (dispatch,
    /// triage) skips it, and the UIs still show it.
    automation: bool,
    /// The line carries no priority tag: `priority` is the rank's default, and
    /// `agentctl-inbox-triage --backlog --priority` gives it a real one. Never an epic, whose
    /// priority is derived ([`epic_ranked`]).
    untriaged: bool,
    /// An open agent-board row with no brief (README "The brief"): no `goal:` plus `check:`
    /// detail line, and not exempt ([`crate::projects::needs_brief`], doctor's `no brief`).
    /// False on every other lane and on a closed row.
    unbriefed: bool,
    /// The slug of the row's `#why/<slug>`: why it has its priority, one of
    /// `priority-reasons.tsv`. None for a row with no reason.
    prio_why: Option<String>,
    /// The sheet section the sweep lays the row out in: `epics`, `now`, `next`, `board` (an
    /// agent-board row inside the budget), `backlog`, or `done` for a closed row
    /// ([`project_sweep::section_of`]). `None` on a Focus or playtest row, which no sheet
    /// section holds.
    section: Option<&'static str>,
    /// [`crate::rank`] as one number, smaller sooner: within a section, the sheet's order.
    /// Comparable across sheets, so a reader sorts by it instead of deriving its own order.
    rank: u64,
    /// `#dueMMDD` as `YYYY-MM-DD`.
    due: Option<String>,
    /// The project's target day (`Target:`, as `YYYY-MM-DD`) when the row is aimed at the targeted
    /// version ([`crate::rank::Aim`]): the due date `rank` reads beside `due`, never a pin.
    release_due: Option<String>,
    /// The id the row's `#of/<id>` names: its epic or story.
    parent: Option<String>,
    /// The `#size/` weight ([`crate::epics::WEIGHTS`], 1 unsized): what a forecast sums.
    weight: u32,
    /// `done:YYYY-MM-DD`: the day a closed row closed. `None` on an open row.
    closed: Option<String>,
    /// The PRs the marker names (`pr:<n>`).
    prs: Vec<String>,
    /// `dup:<id>`: the row a dup close folded this one into, which owns its work from then on.
    dup: Option<String>,
}

/// One project in the feed, rows or not: a UI needs every project to offer `add` on it.
#[derive(Debug, serde::Serialize)]
struct FeedProject {
    profile: String,
    project: String,
    dir: String,
    version: Option<String>,
    open: usize,
    /// The agent rows on the board ([`FeedRow::on_agent_board`]): the tiers line's Today.
    agent_open: usize,
    /// Open feature epics on the human sheet aimed at a release (`#vX.Y.Z`), and the untagged
    /// ones not yet aimed at any ([`crate::epics::strip_counts`]).
    epic_open: usize,
    epic_backlog: usize,
    playtest_open: usize,
    /// Lines waiting in the project's `## Inbox` sections, both lanes ([`crate::waiting`]).
    inbox: usize,
    /// Its window, agent board and feature epics in [`tiers`]'s words, which every surface shows.
    tiers: String,
    /// Closed rows past the Done window on both sheets, which the next sweep rolls off:
    /// `fleet-bench chain`'s `done_inline_old`.
    done_old: usize,
    /// The profile's `automation` key (see [`FeedRow::automation`]).
    automation: bool,
    /// Whether its windows are sprints ([`crate::window::runs_sprints`]), read once: only then
    /// does it list in `.sprints` and count in [`Totals`]'s Sprint.
    #[serde(skip)]
    runs_sprints: bool,
    /// The open version's release window counted ([`crate::window::Sprint::of`]), `None` when it has none:
    /// then its agent board is the rolling Today tier alone. Kept for every project, since the
    /// sweep tiers its agent board by that window either way.
    sprint: Option<crate::window::Sprint>,
    /// The rows that window holds ([`crate::window::tasks`]), which `sprint` counts; carried on
    /// the project's [`FeedSprint`], not here.
    #[serde(skip)]
    tasks: Vec<crate::window::Task>,
    /// The open version's rows that window did not commit ([`crate::window::open_window`]),
    /// carried on the project's [`FeedSprint`], not here.
    #[serde(skip)]
    uncommitted: Vec<String>,
}

/// The board's one count: every open task (open or doing) on the human, agent and playtest
/// sheets of every profile, never an epic (the epics chip's), a Focus or a closed row, nor a held one (an open row whose
/// `#at/` date is ahead counts from that date). Home's Board card and the waybar
/// hover's `all lanes` line show `open`; the tiers line's Today, waybar's `T` and the hub and
/// agent-web Projects strip show `agent`, the agent board dispatch pulls from
/// ([`FeedRow::on_agent_board`]: no held row, the AGENTS chip's count), so none counts
/// for itself. `sprint` is the windows of the projects that run sprints summed (the tiers line's Sprint and
/// waybar's `S`), and `epic_open` and `epic_backlog` every project's feature epics
/// ([`tiers`]: `Sprint O/C | Today N | Release epics E | Epic backlog B`).
#[derive(Debug, Default, serde::Serialize, PartialEq)]
struct Totals {
    open: usize,
    doing: usize,
    /// `doing` split by `run:` in the row's marker ([`running`]): `running + queued == doing`; `queued` is a
    /// `doing` row without `run:`, on any lane.
    running: usize,
    queued: usize,
    /// The same split over the agent board (`agent`), whose rest is open rows still waiting.
    agent_running: usize,
    agent_queued: usize,
    /// The agent board's open rows no item has picked up: `agent - agent_running - agent_queued`.
    /// The Flow rail's backlog node and the Candidates heading read this one count.
    backlog: usize,
    /// Open human-sheet rows that wait on the human: every one but a `doing` row whose item has
    /// started (`run:` in the marker, [`running`]), which an agent session is working. The only
    /// lane count that leaves rows out of `open`, so `open - agent - playtest` is not `human`.
    human: usize,
    agent: usize,
    playtest: usize,
    epic_open: usize,
    epic_backlog: usize,
    sprint: crate::window::Sprint,
    /// `agent` and `human` per profile (org), by the same rules, in feed order: the Projects
    /// dropdown's per-org split.
    profiles: Vec<ProfileTotal>,
}

/// One profile's share of [`Totals`]' `agent` and `human`.
#[derive(Debug, Default, serde::Serialize, PartialEq)]
struct ProfileTotal {
    profile: String,
    agent: usize,
    human: usize,
}

impl Totals {
    /// The profile's entry, added in feed order the first time it is seen.
    fn profile(&mut self, name: &str) -> &mut ProfileTotal {
        let i = match self.profiles.iter().position(|p| p.profile == name) {
            Some(i) => i,
            None => {
                self.profiles.push(ProfileTotal {
                    profile: name.to_string(),
                    ..ProfileTotal::default()
                });
                self.profiles.len() - 1
            }
        };
        &mut self.profiles[i]
    }

    /// The totals in [`tiers`]'s words.
    fn tiers(&self) -> String {
        tiers(self.sprint, self.agent, (self.epic_open, self.epic_backlog))
    }

    fn of(rows: &[FeedRow], projects: &[FeedProject]) -> Totals {
        let mut t = Totals {
            epic_open: projects.iter().map(|p| p.epic_open).sum(),
            epic_backlog: projects.iter().map(|p| p.epic_backlog).sum(),
            agent: rows.iter().filter(|r| r.on_agent_board()).count(),
            ..Totals::default()
        };
        for r in rows.iter().filter(|r| r.on_agent_board()) {
            t.profile(&r.profile).agent += 1;
        }
        for s in projects
            .iter()
            .filter(|p| p.runs_sprints)
            .filter_map(|p| p.sprint)
        {
            t.sprint += s;
        }
        for r in rows
            .iter()
            .filter(|r| r.state != "done" && r.r#type.as_deref() != Some("epic") && !r.held())
        {
            // A row held to a future `#at/` date is no open work until that date, on any lane: it
            // is in the feed (the Held chip lists it) and in no count.
            match r.lane {
                "human" => {
                    // The org keeps its entry whatever its rows are; `human` is the field doc's rule.
                    let org = t.profile(&r.profile);
                    if !r.is_running() {
                        org.human += 1;
                        t.human += 1;
                    }
                }
                "agent" => {}
                "playtest" => t.playtest += 1,
                _ => continue,
            }
            t.open += 1;
            t.doing += usize::from(r.state == "doing");
        }
        t.count_running(rows);
        t
    }
}

#[derive(Default, serde::Serialize)]
struct Feed {
    today: String,
    totals: Totals,
    projects: Vec<FeedProject>,
    rows: Vec<FeedRow>,
    /// Closed rows, newest first: each sheet's `### Done`, and with `--done-days N` the rows
    /// rolled into `agent/versions/` too, closed in the last N days. Never dropped rows.
    done: Vec<FeedRow>,
    /// Every closed row by the epic its `of/<id>` tag names (lower-cased id), the sheet's Done
    /// and every rolled `versions/` note, never windowed: `done` is a window, so a count of an
    /// epic's closed rows reads this. Epics and dropped rows are not counted.
    closed_of: std::collections::BTreeMap<String, usize>,
    /// Every open row by the parent its `of/<id>` tag names (lower-cased id), on every sheet and
    /// in any release ([`open_parents`]), so a parent whose children were all aimed at a later
    /// release still reads as one: `fleet-dispatch` skips each id here, since its row closes
    /// with its children.
    open_of: std::collections::BTreeMap<String, usize>,
    /// With `--later` only: every open task row aimed at a release past its project's open
    /// version ([`later_rows`]), in `rows`' shape. Absent when empty, so a reader without the
    /// flag sees the feed it always had.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    later: Vec<FeedRow>,
    /// One line per open release window ([`sprint_lines`]), the words every surface shows beside
    /// `totals.sprint`, their sum.
    sprints: Vec<FeedSprint>,
    /// Every project's open window, focus or not ([`open_window`]), in `sprints`' shape: what
    /// `agentctl-release-cut` cuts, since a window is cut on its due day whether or not it is a
    /// sprint (stages.md, Release windows, Cut).
    windows: Vec<FeedSprint>,
    /// `totals` in [`tiers`]'s words, which every surface shows beside the table.
    tiers: String,
    /// Every line waiting untriaged, the one count ([`crate::waiting`]).
    inbox: crate::waiting::Waiting,
}

/// One focus window as the feed carries it: its counts and cut for a reader that sorts or
/// colours, and `line`, the one formatter's words ([`crate::window::sprint_line`]) for every
/// reader that shows it.
#[derive(Debug, PartialEq, serde::Serialize)]
struct FeedSprint {
    profile: String,
    project: String,
    version: String,
    done: usize,
    committed: usize,
    /// The window's due day, `YYYY-MM-DD`.
    due: Option<String>,
    /// The cut row's moment, `YYYY-MM-DDTHH:MM`, when one names the project.
    cut: Option<String>,
    build: crate::window::Build,
    /// What the last cut carried into this window, `None` before any cut was scored.
    carried: Option<usize>,
    line: String,
    /// The day the window opened, `YYYY-MM-DD`.
    opened: String,
    /// When a sprint lock was taken, `YYYY-MM-DDTHH:MM`; `None` for a window recorded at a cut.
    locked: Option<String>,
    /// A sprint locked behind the open one, at any depth in the chain ([`crate::window::queue_sprint`]):
    /// it has not started.
    queued: bool,
    /// When a queued sprint starts, `YYYY-MM-DDTHH:MM`: the cut of the window before it.
    start: Option<String>,
    /// The sessions dispatch may run its rows in at once (`--slots`, [`crate::window::set_slots`]);
    /// `None` when it was locked without them.
    slots: Option<u32>,
    /// The rows the window holds, as they stand.
    tasks: Vec<crate::window::Task>,
    /// The ids of the open version's unstarted agent-lane rows the window does not hold
    /// ([`crate::window::open_window`]): dispatch ranks them as the sprint's after `tasks`, so a
    /// row that unblocks mid-sprint moves with no relock. Not scored; empty for a queued sprint.
    uncommitted: Vec<String>,
    /// The weight of the tasks still open or in progress.
    remaining_weight: u32,
    /// The agent lane's shipped weight per hour over the budget window
    /// ([`crate::window::rate_per_hour`]); 0.0 with no shipping history.
    rate_per_hour: f64,
}

/// How many days past a window's due day its cut row may be gated and still be its cut: a late
/// cut is this window's, a release weeks on is not. Provisional (2026-11-19, a guess from one
/// window that cut a day late); revisit when a cut slips further.
const CUT_SLACK_DAYS: i64 = 3;

/// Whether `text` holds `name` as a whole word: no letter, digit or `-` either side, so a short name
/// does not match inside another word.
fn names_word(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '-';
    text.match_indices(name).any(|(i, m)| {
        !text[..i].chars().next_back().is_some_and(word)
            && !text[i + m.len()..].chars().next().is_some_and(word)
    })
}

/// The cut row of the window `frame` describes, among `rows` (open) and `done`: a `release(...)`
/// row of the project's profile that names the project (its own, or in its text, as the release
/// skill's title names every target) and carries a dated `#at/` gate after the day the window
/// opened to [`CUT_SLACK_DAYS`] past its due day (a later gate is another release, such as a
/// festival demo). The gate nearest the due day wins.
fn cut_of<'a>(
    fp: &FeedProject,
    frame: &crate::window::Frame,
    (rows, done): (&'a [FeedRow], &'a [FeedRow]),
    now: chrono::NaiveDateTime,
) -> Option<crate::window::Cut> {
    use crate::window::{Build, Cut};
    let name = fp.project.to_lowercase();
    let named = |r: &FeedRow| {
        r.project.as_deref() == Some(fp.project.as_str())
            || names_word(&r.text.to_lowercase(), &name)
    };
    let found = |r: &'a FeedRow| {
        let at = crate::at_gate::dated(&r.raw)?;
        (r.profile == fp.profile
            && r.r#type.as_deref() == Some("release")
            && named(r)
            && at.date() > frame.opened
            && frame
                .due
                .is_none_or(|d| (at.date() - d).num_days() <= CUT_SLACK_DAYS))
        .then_some((r, at))
    };
    rows.iter()
        .chain(done)
        .filter_map(found)
        .min_by_key(|(_, at)| {
            let off = frame.due.map_or(0, |d| (at.date() - d).num_days().abs());
            (off, *at)
        })
        .map(|(r, at)| Cut {
            at,
            build: match r.state {
                "done" => Build::Built,
                "doing" => Build::Building,
                _ if at > now => Build::Held,
                _ => Build::Queued,
            },
        })
}

/// A line for every sprint, in feed order: the open window of each project that runs sprints
/// ([`crate::window::runs_sprints`]), followed by every sprint queued behind it, soonest first
/// ([`crate::window::queued_chain`]). Another project's window is not a sprint.
fn sprint_lines(
    projects: &[FeedProject],
    rows: (&[FeedRow], &[FeedRow]),
    now: chrono::NaiveDateTime,
) -> Vec<FeedSprint> {
    projects
        .iter()
        .filter(|fp| fp.runs_sprints)
        .flat_map(|fp| {
            let dir = std::path::Path::new(&fp.dir);
            let queued = fp
                .version
                .as_deref()
                .and_then(crate::projects::parse_version)
                .map(|cur| crate::window::queued_chain(dir, cur))
                .unwrap_or_default()
                .into_iter()
                .filter_map(|next| {
                    let f = crate::window::frame(dir, next)?;
                    let tasks = crate::window::tasks(dir, next)?;
                    let s = crate::window::Sprint::of(&tasks);
                    Some(feed_sprint(fp, (next, s, &f, (&tasks, &[])), rows, now))
                });
            open_window(fp, rows, now)
                .into_iter()
                .chain(queued)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Project `fp`'s open window as a [`FeedSprint`], `None` when its open version has none. Every
/// project's, focus or not, is `.windows`, which release-cut reads; a queued sprint is never cut.
fn open_window(
    fp: &FeedProject,
    rows: (&[FeedRow], &[FeedRow]),
    now: chrono::NaiveDateTime,
) -> Option<FeedSprint> {
    let cur = fp
        .version
        .as_deref()
        .and_then(crate::projects::parse_version)?;
    let f = crate::window::frame(std::path::Path::new(&fp.dir), cur)?;
    let s = fp.sprint?;
    Some(feed_sprint(
        fp,
        (cur, s, &f, (&fp.tasks, &fp.uncommitted)),
        rows,
        now,
    ))
}

/// One window's [`FeedSprint`]: version `v` of project `fp`, its count, frame, tasks and the
/// rows it did not commit.
fn feed_sprint(
    fp: &FeedProject,
    (v, sprint, frame, (tasks, uncommitted)): (
        crate::sheet::V,
        crate::window::Sprint,
        &crate::window::Frame,
        (&[crate::window::Task], &[String]),
    ),
    rows: (&[FeedRow], &[FeedRow]),
    now: chrono::NaiveDateTime,
) -> FeedSprint {
    let version = crate::projects::fmt_version(v);
    let moment = |m: chrono::NaiveDateTime| m.format(crate::window::CUT_FORMAT).to_string();
    // A sprint lock's cut ends the sprint even when no cut row names the project yet.
    let cut = cut_of(fp, frame, rows, now).or(frame.cut.map(|at| crate::window::Cut {
        at,
        build: crate::window::Build::None,
    }));
    let line = crate::window::sprint_line(&fp.project, &version, sprint, (frame, cut), now.date());
    FeedSprint {
        profile: fp.profile.clone(),
        project: fp.project.clone(),
        version,
        done: sprint.committed.saturating_sub(sprint.open),
        committed: sprint.committed,
        due: frame.due.map(|d| d.to_string()),
        cut: cut.map(|c| moment(c.at)),
        build: cut.map_or(crate::window::Build::None, |c| c.build),
        carried: frame.carried,
        line,
        opened: frame.opened.to_string(),
        locked: frame.locked.map(moment),
        queued: frame.queued,
        start: frame.start.map(moment),
        slots: frame.slots,
        remaining_weight: tasks.iter().filter(|t| t.is_open()).map(|t| t.weight).sum(),
        tasks: tasks.to_vec(),
        uncommitted: uncommitted.to_vec(),
        rate_per_hour: crate::window::rate_per_hour(std::path::Path::new(&fp.dir)),
    }
}

/// Where a feed row was read: everything about it that is not on the line.
struct Origin<'a> {
    profile: &'a str,
    project: Option<&'a str>,
    lane: &'static str,
    version: Option<&'a str>,
    game: Option<&'a str>,
    sheet: &'a std::path::Path,
    /// A project sheet's row, which the sweep lays out in a section; false for Focus and
    /// playtest rows.
    sheet_row: bool,
    /// The project's targeted version and the rows aimed at it, for the rank of an open row;
    /// `None` off a project sheet, or with no target.
    aim: Option<&'a crate::rank::Aim>,
}

/// `done`, `doing` or `open`, by the line's checkbox.
fn row_state(line: &str) -> &'static str {
    if md::is_checked(line) {
        "done"
    } else if line.trim_start().starts_with("- [/]") {
        "doing"
    } else {
        "open"
    }
}

/// A tag another feed field already carries (release, created, done, backlog, tier, worker,
/// size, points, priority reason, requested), so `tags` leaves it out.
fn is_field_tag(t: &str) -> bool {
    md::is_version_tag(t)
        || md::is_created_tag(t)
        || md::is_done_tag(t)
        || md::is_backlog_tag(t)
        || md::looks_like_tier(t)
        || ["worker/", "size/", "pts/", crate::reasons::TAG]
            .iter()
            .any(|p| t.starts_with(p))
        || t == "requested"
}

/// The feed row for one open task `line`. Priority is the line's tag, else the rank's default
/// (`md::default_priority`) with `untriaged` set, so a reader orders it and triage still finds it. `tags` are the hashtags no other field already
/// carries: not the priority, tier, worker, requested, size, release tag or created tag
/// (`since`).
fn feed_row(
    o: &Origin,
    (line_no, line): (usize, &str),
    details: Vec<String>,
    today: chrono::NaiveDate,
) -> FeedRow {
    let priority = md::priority_word(line);
    let words: Vec<&str> = md::PRIORITIES.iter().map(|(w, _, _)| *w).collect();
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    let cased = md::find_hashtags_cased(head);
    let all: Vec<String> = cased.iter().map(|t| t.to_lowercase()).collect();
    let tier = all.iter().find_map(|t| md::tier_tag(t));
    let worker = all
        .iter()
        .find_map(|t| t.strip_prefix("worker/").map(str::to_string));
    let requested = all.iter().any(|t| t == "requested");
    let target = all.iter().find(|t| md::is_version_tag(t)).cloned();
    let mode = all.iter().any(|t| t == "plan").then_some("plan");
    let go = all.iter().any(|t| t == "go");
    let ask = all.iter().any(|t| t.starts_with("ask/"));
    let size = crate::projects::size_name(line);
    let (ty, area) = crate::projects::row_type_area(line).unzip();
    let (tags, tags_cased): (Vec<String>, Vec<String>) = all
        .into_iter()
        .zip(cased)
        .filter(|(t, _)| !words.contains(&t.as_str()) && !is_field_tag(t))
        .unzip();
    FeedRow {
        profile: o.profile.to_string(),
        project: o.project.map(str::to_string),
        lane: o.lane,
        version: o.version.map(str::to_string),
        game: o.game.map(str::to_string),
        state: row_state(line),
        priority,
        tier,
        worker,
        requested,
        target,
        mode,
        go,
        ask,
        held_until: crate::at_gate::feed_label(line, today),
        parked: crate::dispatch_hold::parks(row_state(line), &tags),
        id: md::row_id(line),
        r#type: ty,
        area,
        size,
        points: crate::projects::points_of(line),
        text: md::task_text(line),
        tags,
        tags_cased,
        marker: md::marker_of(line),
        since: md::find_since(line, today).map(|d| d.format("%Y-%m-%d").to_string()),
        filed: project_tasks::filed_on(line),
        sheet: o.sheet.display().to_string(),
        line: line_no,
        raw: line.trim_end().to_string(),
        unbriefed: o.lane == "agent"
            && md::is_open_task(line)
            && crate::projects::needs_brief(line, &details),
        details,
        automation: true,
        untriaged: md::task_priority(line).is_none(),
        prio_why: crate::reasons::slug_of(line),
        section: o.sheet_row.then(|| {
            if md::is_checked(line) {
                "done"
            } else {
                project_sweep::section_of(line, o.lane == "agent").name()
            }
        }),
        rank: crate::rank::aimed(line, today, o.aim).key(),
        due: md::find_due(line, today).map(|d| d.format("%Y-%m-%d").to_string()),
        release_due: o
            .aim
            .and_then(|a| a.due_of(line))
            .map(|d| d.format("%Y-%m-%d").to_string()),
        parent: crate::epics::parent_of(line),
        weight: crate::projects::size_weight(line),
        closed: project_tasks::done_on(line).map(|d| d.format("%Y-%m-%d").to_string()),
        prs: md::pr_refs(line),
        dup: md::marker_token(line, "dup:")
            .filter(|d| md::is_row_id(d))
            .map(str::to_string),
    }
}

/// An epic `row` as the feed prints it: it ranks and shows as its most urgent open row
/// ([`crate::epics::Index::epic_priority`]), or as [`crate::epics::EMPTY`], ranked `#low`, with
/// none. Never by a tag of its own, and never untriaged, so triage never tags one.
fn epic_ranked(
    mut row: FeedRow,
    line: &str,
    tree: &crate::epics::Index,
    today: chrono::NaiveDate,
    aim: Option<&crate::rank::Aim>,
) -> FeedRow {
    // An epic with no id can have no `#of/<id>` rows under it, so it is empty.
    let prio = row.id.as_deref().and_then(|id| tree.epic_priority(id));
    row.priority = prio.map_or(crate::epics::EMPTY, |i| md::PRIORITIES[i].0);
    row.untriaged = false;
    row.prio_why = None;
    let mut rank = crate::rank::aimed(line, today, aim);
    rank.prio = prio.unwrap_or(md::PRIORITIES.len() - 1) as u8;
    row.rank = rank.key();
    row
}

/// Every open row of one project dir: its sheet's open version, its agent sheet's, and its
/// playtest checks, in that order. Split from [`print_json`] to test without a vault.
fn feed_for_dir(
    profile: &str,
    project: &str,
    dir: &std::path::Path,
    today: chrono::NaiveDate,
) -> (FeedProject, Vec<FeedRow>) {
    let mut rows = Vec::new();
    let mut version = None;
    let (mut open, mut playtest_open) = (0, 0);
    let mut inbox = 0;
    let mut done_old = 0;
    let aim = crate::rank::Aim::of(dir);
    // Built on the first epic row only: most projects have none.
    let tree = std::cell::OnceCell::new();
    for (lane, name) in [(Lane::Human, "human"), (Lane::Agent, "agent")] {
        let Some(w) = project_tasks::current_rows_for_dir(&lane.dir(dir)) else {
            continue;
        };
        if lane == Lane::Human {
            version = Some(w.version.clone());
            open = w.rows.len();
        }
        inbox += w.inbox;
        done_old += w.done_old;
        let o = Origin {
            profile,
            project: Some(project),
            lane: name,
            version: Some(&w.version),
            game: None,
            sheet: &w.sheet,
            sheet_row: true,
            aim: aim.as_ref(),
        };
        for r in w.rows {
            let mut row = feed_row(&o, (r.line, &r.text), r.details, today);
            if name == "agent" {
                let at = (project, row.id.as_deref(), row.state == "open");
                crate::dispatch_hold::park_row(&mut row.parked, at, crate::dispatch_hold::held());
            }
            if row.r#type.as_deref() != Some("epic") {
                rows.push(row);
                continue;
            }
            let tree = tree
                .get_or_init(|| crate::epics::Index::of(dir, crate::projects::open_version(dir)));
            rows.push(epic_ranked(row, &r.text, tree, today, o.aim));
        }
    }
    let file = crate::playtest::path(dir);
    if let Ok(content) = fs::read_to_string(&file) {
        for (n, game, l) in crate::playtest::open_rows(&content) {
            playtest_open += 1;
            let o = Origin {
                profile,
                project: Some(project),
                lane: "playtest",
                version: None,
                game: Some(&game),
                sheet: &file,
                sheet_row: false,
                aim: None,
            };
            rows.push(feed_row(&o, (n, l), Vec::new(), today));
        }
    }
    let (epic_open, epic_backlog) = crate::epics::strip_counts(dir);
    let (tasks, uncommitted) = version
        .as_deref()
        .and_then(crate::projects::parse_version)
        .and_then(|v| crate::window::open_window(dir, v))
        .map_or((None, Vec::new()), |(t, u)| (Some(t), u));
    let sprint = tasks.as_deref().map(crate::window::Sprint::of);
    let agent_open = rows.iter().filter(|r| r.on_agent_board()).count();
    let proj = FeedProject {
        runs_sprints: crate::window::runs_sprints(dir),
        tiers: tiers(
            sprint.unwrap_or_default(),
            agent_open,
            (epic_open, epic_backlog),
        ),
        sprint,
        tasks: tasks.unwrap_or_default(),
        uncommitted,
        profile: profile.to_string(),
        project: project.to_string(),
        dir: dir.display().to_string(),
        version,
        open,
        agent_open,
        epic_open,
        epic_backlog,
        playtest_open,
        inbox,
        done_old,
        automation: true,
    };
    (proj, rows)
}

/// The weight the agent rows of project `dir` closed with a PR in the last `days` days: its
/// shipped throughput, which sizes the agent board's budget. A close with no PR (a stage-check
/// auto-close) is not counted.
pub(crate) fn shipped_weight(
    project: &str,
    dir: &std::path::Path,
    today: chrono::NaiveDate,
    days: i64,
) -> u32 {
    done_for_dir("", project, dir, today, Closed::Last(days))
        .iter()
        .filter(|r| r.lane == "agent" && !r.prs.is_empty())
        .map(|r| r.weight)
        .sum()
}

/// Is the sheet row at `r` aimed past the open version `cur`?
fn sheet_is_later(content: &str, r: &std::ops::Range<usize>, cur: Option<crate::sheet::V>) -> bool {
    content
        .lines()
        .nth(r.start)
        .is_some_and(|l| crate::sheet::is_later(l, cur))
}

/// How far back [`done_for_dir`] reads closed rows.
#[derive(Clone, Copy)]
enum Closed {
    /// Each sheet's `### Done` only, whatever the day (a row with no `done:` marker too).
    Sheet,
    /// The sheet's Done plus the rolled `versions/` rows closed in the last N days.
    Last(i64),
    /// Every rolled `versions/` row, whatever the day, and no sheet row.
    Rolled,
}

/// One lane's task sheet as read: its path, its text and its open version; `None` when the lane
/// has no sheet or it cannot be read.
fn read_sheet(ldir: &std::path::Path) -> Option<(PathBuf, String, Option<V>)> {
    let path = project_tasks::task_sheet(ldir)?;
    let content = fs::read_to_string(&path).ok()?;
    Some((path, content, project_tasks::open_version_for(ldir)))
}

/// The closed rows of one project dir, both lanes, newest first: each sheet's `### Done` rows
/// (one aimed at a later version filed under that version), and with `days`, also the rows
/// rolled into `agent/versions/*.md`, all closed in the last `days` days. Dropped rows never:
/// Done is finished work.
fn done_for_dir(
    profile: &str,
    project: &str,
    dir: &std::path::Path,
    today: chrono::NaiveDate,
    days: Closed,
) -> Vec<FeedRow> {
    let recent = |line: &str| match days {
        Closed::Sheet | Closed::Rolled => true,
        Closed::Last(n) => {
            project_tasks::done_on(line).is_some_and(|d| (0..n).contains(&(today - d).num_days()))
        }
    };
    let mut out = Vec::new();
    let mut take = |o: &Origin, content: &str, ranges: Vec<std::ops::Range<usize>>| {
        let lines: Vec<&str> = content.lines().collect();
        for r in ranges {
            let line = lines[r.start];
            if md::is_dropped(line) || !recent(line) {
                continue;
            }
            let details = lines[r.start + 1..r.end]
                .iter()
                .map(|l| l.trim().to_string())
                .collect();
            out.push(feed_row(o, (r.start + 1, line), details, today));
        }
    };
    let sheets: &[(Lane, &str)] = match days {
        Closed::Rolled => &[],
        _ => &[(Lane::Human, "human"), (Lane::Agent, "agent")],
    };
    for &(lane, name) in sheets {
        let Some((path, content, cur)) = read_sheet(&lane.dir(dir)) else {
            continue;
        };
        let version = crate::projects::version_or_default(cur);
        let o = Origin {
            profile,
            project: Some(project),
            lane: name,
            version: Some(&version),
            game: None,
            sheet: &path,
            sheet_row: true,
            aim: None,
        };
        take(&o, &content, project_tasks::done_rows_of(&content, cur));
        // A row aimed at a queued sprint that closed early is closed too, filed under its own
        // version: a gate's `#after/` on it reads this feed.
        let later: Vec<_> = project_tasks::done_rows(&content)
            .into_iter()
            .filter(|r| sheet_is_later(&content, r, cur))
            .collect();
        for r in later {
            let aim = content.lines().nth(r.start).and_then(crate::sheet::target);
            let v = crate::projects::version_or_default(aim);
            take(
                &Origin {
                    version: Some(&v),
                    ..o
                },
                &content,
                vec![r],
            );
        }
    }
    let notes = match days {
        Closed::Sheet => Vec::new(),
        Closed::Last(_) | Closed::Rolled => {
            crate::projects::version_notes(&crate::projects::agent_dir(dir).join("versions"))
        }
    };
    for (v, note) in notes {
        let Ok(content) = fs::read_to_string(&note) else {
            continue;
        };
        let version = Some(crate::projects::fmt_version(v));
        let lines: Vec<&str> = content.lines().collect();
        for lane in [Lane::Human, Lane::Agent] {
            let Some(span) = md::section_span(&lines, project_tasks::archive_section(lane)) else {
                continue;
            };
            let o = Origin {
                profile,
                project: Some(project),
                lane: if lane == Lane::Human {
                    "human"
                } else {
                    "agent"
                },
                version: version.as_deref(),
                game: None,
                sheet: &note,
                sheet_row: true,
                aim: None,
            };
            let ranges = project_tasks::done_rows(&content)
                .into_iter()
                .filter(|r| span.contains(&r.start))
                .collect();
            take(&o, &content, ranges);
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.closed.clone()));
    out
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod windows_tests;
