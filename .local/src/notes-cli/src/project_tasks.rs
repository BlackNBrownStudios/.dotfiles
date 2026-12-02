//! `notes ptask <name> ...` - a project's task list, living in the project SHEET's `## Tasks`
//! section. The project analog of `notes focus` (which is the daily note's `## Focus`):
//! project tasks belong in the project `.md` - the template-driven, version-scoped source of
//! truth - so `notes projects --release` freezes a REAL task list into `versions/`, and the
//! daily note keeps only the untagged main tasks.
//!
//! Mirrors `focus.rs` verb-for-verb but points the SAME generic `md` helpers at `## Tasks`
//! instead of the hard-coded `## Focus`. The task SHEET is the README.md/tasks.md that carries
//! a `## Tasks` - decoupled from the `Version:` line, so a release-managed project (version in
//! `changelog/`) can hold a task sheet without owning its version there.

use crate::agent_sheet::Lane;
use crate::config::Profile;
use crate::logging::Logger;
use crate::md::{self, is_match};
use crate::project_sweep;
use crate::projects;
use crate::sheet::{self, V};
use anyhow::{bail, Context, Result};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

mod settle;
pub use settle::*;

mod filing;
pub use filing::*;

mod self_filing;
pub(crate) use self_filing::*;

mod proposed;
use proposed::*;

mod similar;
pub use similar::*;

mod closing;
pub use closing::*;

mod sweep;
pub use sweep::*;

/// The version a directory's rows are read against: its own sheet's `Version:` line, else,
/// for an agent board (which carries none), the human sheet's one level up, else, for a game
/// the playground versions, the playground's ([`projects::version_parent_dir`]).
pub(crate) fn open_version_for(dir: &Path) -> Option<V> {
    let content = task_sheet(dir)
        .and_then(|s| fs::read_to_string(s).ok())
        .unwrap_or_default();
    version_in(dir, &content)
}

/// [`open_version_for`] for a caller already holding the sheet's text.
fn version_in(dir: &Path, content: &str) -> Option<V> {
    projects::sheet_version(content).or_else(|| match dir.parent() {
        Some(human) if dir.ends_with("agent") => open_version_for(human),
        _ => open_version_for(&projects::version_parent_dir(dir)?),
    })
}

/// A `--to`/`--version` argument as a version.
fn parse_to(to: &str) -> Result<V> {
    projects::parse_version(to.trim())
        .ok_or_else(|| anyhow::anyhow!("not a version: '{to}' (want vX.Y.Z)"))
}

/// Refuse a target behind the open version: a tag there is stale the moment it is written.
fn refuse_behind(to: V, cur: Option<V>) -> Result<()> {
    match cur.filter(|c| to < *c) {
        Some(c) => bail!(
            "{} is behind the open version {}",
            projects::fmt_version(to),
            projects::fmt_version(c)
        ),
        None => Ok(()),
    }
}

/// The project's TASK sheet: `README.md` then `tasks.md`, whichever carries a `## Tasks`.
///
/// `pub(crate)` because carrying a live sheet is also how cross-org name resolution picks
/// between two orgs holding the same slug (`projects::project_dir`) — the same rule
/// `lab_project_root` applies on the shell side, kept identical so both agree on which copy
/// is the real one.
pub(crate) fn task_sheet(dir: &Path) -> Option<PathBuf> {
    ["README.md", "tasks.md"].iter().find_map(|n| {
        let p = dir.join(n);
        fs::read_to_string(&p)
            .ok()
            .filter(|c| sheet::has_tasks(c))
            .map(|_| p)
    })
}

/// [`ensure_task_sheet`] for either lane: the project's own sheet, or its agent board.
fn ensure_lane_sheet(p: &Profile, proj_dir: &Path, name: &str, lane: Lane) -> Result<PathBuf> {
    match lane {
        Lane::Human => ensure_task_sheet(proj_dir, name),
        Lane::Agent => crate::agent_sheet::ensure_for(p, proj_dir, name),
    }
}

/// True when two paths are one sheet, through links; by name when either is missing.
fn same_sheet(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Resolve (or create) a project's task sheet. Prefers an existing `## Tasks` sheet; else
/// appends the sections to an existing `README.md`; else scaffolds a fresh `README.md` task
/// sheet. `name` seeds the title of a fresh sheet.
fn ensure_task_sheet(dir: &Path, name: &str) -> Result<PathBuf> {
    if let Some(s) = task_sheet(dir) {
        return Ok(s);
    }
    let readme = dir.join("README.md");
    if let Ok(mut c) = fs::read_to_string(&readme) {
        if !c.ends_with('\n') {
            c.push('\n');
        }
        c.push('\n');
        c.push_str(&sheet::skeleton());
        md::write_atomic(&readme, &c)?;
    } else {
        fs::write(&readme, format!("# {name}\n\n{}", sheet::skeleton()))?;
    }
    Ok(readme)
}

/// A sheet's open version as `notes board --json` reads it: where the sheet is, its version,
/// and each open row of that version with its 1-based line number. Rows aimed at a later
/// release are left out.
pub(crate) struct OpenRows {
    pub sheet: PathBuf,
    pub version: String,
    pub rows: Vec<OpenRow>,
    /// Lines waiting in the sheet's `## Inbox`.
    pub inbox: usize,
    /// Closed rows past the Done window: the ones the next sweep rolls into `versions/`
    /// ([`project_sweep::old_done`]).
    pub done_old: usize,
}

/// One open row: its 1-based line, the line itself, and the lines indented under it.
pub(crate) struct OpenRow {
    pub line: usize,
    pub text: String,
    pub details: Vec<String>,
}

/// A directory's open version, `None` when it has no task sheet at all. The one reader the
/// JSON feed and the rendered board use, so they cannot list different rows.
///
/// Keyed by DIRECTORY rather than profile+name, because the board walks
/// `daily::discover_project_dirs` across every configured profile: it already holds the path
/// and has no name to re-resolve. Same sheet, same section, same open-task predicate the
/// cockpit and `ptask list` use, so the three cannot disagree about what is on a board.
pub(crate) fn current_rows_for_dir(dir: &Path) -> Option<OpenRows> {
    let path = task_sheet(dir)?;
    let content = fs::read_to_string(&path).ok()?;
    let cur = version_in(dir, &content);
    let ctx = project_sweep::Ctx {
        today: chrono::Local::now().date_naive(),
        shape: crate::config::sheet_shape(),
        open: cur,
        rewrite: false,
        systems: Vec::new(),
        tiered: false,
        aim: None,
    };
    let lines: Vec<&str> = content.lines().collect();
    let rows = sheet::current_rows(&content, cur)
        .into_iter()
        .map(|(n, l)| OpenRow {
            line: n,
            text: l.trim_end().to_string(),
            details: md::brief_details(&lines, n - 1),
        })
        .collect();
    Some(OpenRows {
        version: projects::version_or_default(cur),
        sheet: path,
        rows,
        inbox: sheet::inbox_lines(&content).len(),
        done_old: project_sweep::old_done(&content, &ctx).len(),
    })
}

/// The directory a verb acts in: the project's own, or its agent board's.
///
/// Every verb resolves through here so `--agent` is one decision made once, rather than a
/// path choice repeated at eight call sites that can each get it wrong.
fn lane_dir(p: &Profile, name: &str, lane: Lane) -> Result<PathBuf> {
    Ok(lane.dir(&projects::project_dir(p, name)?))
}

/// The sheet and its text, for a named project. `None` when the project has no task sheet yet
/// (a read verb then lists nothing).
fn sheet_and_content(p: &Profile, name: &str, lane: Lane) -> Result<Option<(PathBuf, String)>> {
    let dir = lane_dir(p, name, lane)?;
    let Some(sheet) = task_sheet(&dir) else {
        return Ok(None);
    };
    let content = fs::read_to_string(&sheet)?;
    Ok(Some((sheet, content)))
}

/// Which row a verb acts on: the first open task whose text contains some words, the open
/// task carrying an id (a query shaped like one, `ar-142`), or the one open task whose line
/// is exactly `raw`.
///
/// `Exact` is for a UI. It shows a row from `notes board --json` and acts on that row's `raw`
/// field, so the write is optimistic concurrency without id stamps in the sheets: when the
/// line was edited, ticked or removed since the UI read it, nothing matches, nothing is
/// written, and the verb exits 1 so the UI refreshes. Words could hit a different row.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Pick {
    Words(String),
    Id(String),
    Exact(String),
}

impl Pick {
    /// The pick for `query`, refusing an empty one: an empty query matches every row.
    pub(crate) fn new(query: &str, exact: bool) -> Result<Pick> {
        if exact {
            let raw = query.trim_end();
            if !md::is_open_task(raw) {
                bail!("--exact takes a whole open task line, as `notes board --json` prints it in `raw`");
            }
            return Ok(Pick::Exact(raw.to_string()));
        }
        match Pick::words(query)? {
            Pick::Words(q) if md::is_row_id(&q) => Ok(Pick::Id(q)),
            p => Ok(p),
        }
    }

    /// The query as words from the task, lowercased, refusing an empty one; a row id stays words.
    pub(crate) fn words(query: &str) -> Result<Pick> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            bail!("which one? (provide a word from the task)");
        }
        Ok(Pick::Words(q))
    }

    /// Whether `line` is the row this pick names.
    pub(crate) fn hits(&self, line: &str) -> bool {
        match self {
            Pick::Words(q) => is_match(line, q),
            Pick::Id(id) => md::is_open_task(line) && md::row_id(line).as_deref() == Some(id),
            Pick::Exact(raw) => md::is_open_task(line) && line.trim_end() == raw,
        }
    }

    /// Refuse an exact pick whose line is on `sheet` more than once. Twin rows cannot be
    /// told apart by their text, and the verb would act on whichever comes first, which may
    /// be aimed at another release than the one the UI showed. A missing sheet passes: the
    /// verb itself reports that.
    pub(crate) fn sole_in(&self, sheet: &Path) -> Result<()> {
        if let Pick::Exact(raw) = self {
            let n = fs::read_to_string(sheet)
                .map(|c| c.lines().filter(|l| self.hits(l)).count())
                .unwrap_or(0);
            if n > 1 {
                bail!(
                    "'{raw}' is on {} {n} times; --exact cannot tell twins apart, so nothing was written (edit one by hand)",
                    sheet.display()
                );
            }
        }
        Ok(())
    }

    /// The pick a verb on `sheet` acts on, refused when it could act on the wrong row (nc-47).
    /// [`Pick::sole_in`] refuses twin exact lines. Words that hit more than one open row of
    /// `## Tasks` are refused with each row's id, unless exactly one of them is those words
    /// whole (its [`md::task_key`]), which is picked by its line. An id on two open rows is
    /// refused. A missing sheet passes: the verb itself reports that.
    pub(crate) fn resolve_in(self, sheet: &Path) -> Result<Pick> {
        if let Pick::Exact(_) = self {
            self.sole_in(sheet)?;
            return Ok(self);
        }
        let Ok(content) = fs::read_to_string(sheet) else {
            return Ok(self);
        };
        let lines: Vec<&str> = content.lines().collect();
        let Some(span) = md::section_span(&lines, sheet::TASKS) else {
            return Ok(self);
        };
        let rows: Vec<&str> = lines[span]
            .iter()
            .copied()
            .filter(|l| self.hits(l))
            .collect();
        self.sole_among(&rows, sheet)
    }

    /// The pick for the open rows `hits` it hits, all on `sheet`: unchanged for one or none,
    /// the whole-words row when exactly one is those words whole, else refused naming each
    /// row's id. The one rule behind [`Pick::resolve_in`] and the playtest verbs.
    pub(crate) fn sole_among(&self, hits: &[&str], sheet: &Path) -> Result<Pick> {
        if hits.len() < 2 {
            return Ok(self.clone());
        }
        if let Pick::Words(q) = self {
            let whole: Vec<&&str> = hits.iter().filter(|l| md::task_key(l) == *q).collect();
            if let [one] = whole[..] {
                return Ok(Pick::Exact(one.trim_end().to_string()));
            }
        }
        let named: Vec<String> = hits
            .iter()
            .map(|l| {
                let text: String = md::task_text(l).chars().take(70).collect();
                format!(
                    "  {}  {text}",
                    md::row_id(l).unwrap_or_else(|| "(no id)".into())
                )
            })
            .collect();
        bail!(
            "'{self}' matches {} open rows in {}, so nothing was written; name one by its id or pass --exact with its whole line (twin lines: edit one by hand):\n{}",
            hits.len(),
            sheet.display(),
            named.join("\n")
        )
    }
}

/// The task sheet a ptask verb on `name` and `lane` reads, if the project has one.
pub(crate) fn sheet_of(p: &Profile, name: &str, lane: Lane) -> Result<Option<PathBuf>> {
    Ok(task_sheet(&lane_dir(p, name, lane)?))
}

impl std::fmt::Display for Pick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Pick::Words(q) | Pick::Id(q) | Pick::Exact(q) => f.write_str(q),
        }
    }
}

/// `notes ptask <name> epics`: the open epics on the human sheet, the only sheet that holds one,
/// in every release, as `list` prints a row. `list` leaves them out.
pub fn list_epics(p: &Profile, name: &str) -> Result<i32> {
    let dir = lane_dir(p, name, Lane::Human)?;
    let Some(path) = task_sheet(&dir) else {
        return Ok(0);
    };
    let content = fs::read_to_string(&path)?;
    let file = path.display();
    for (n, l) in sheet::open_rows(&content) {
        if crate::epics::is_epic(l) {
            println!("{file}\t{n}\t{}\t{}", md::task_key(l), l.trim_end());
        }
    }
    Ok(0)
}

/// `notes ptask <name> list [--version vX.Y.Z | --all]` - TSV of OPEN tasks.
///
/// Bare `list` is the open version and emits exactly the four columns it always has -
/// `path<TAB>line<TAB>key<TAB>text` - because the cockpit parses it. A version SELECTOR adds a
/// fifth column (the row's version, `-` when the sheet has none) rather than changing the
/// first four, so a reader that only wants `$1..$4` is unaffected either way.
pub fn list(p: &Profile, name: &str, version: Option<&str>, all: bool, lane: Lane) -> Result<i32> {
    let dir = lane_dir(p, name, lane)?;
    let Some(path) = task_sheet(&dir) else {
        return Ok(0);
    };
    let content = fs::read_to_string(&path)?;
    let file = path.display();
    let cur = version_in(&dir, &content);

    // Tasks only: an epic is a deliverable, listed by `list_epics`.
    if !all && version.is_none() {
        for (n, l) in sheet::current_rows(&content, cur) {
            if crate::epics::is_epic(l) {
                continue;
            }
            println!("{file}\t{n}\t{}\t{}", md::task_key(l), l.trim_end());
        }
        return Ok(0);
    }

    let want = version.map(parse_to).transpose()?;
    for (n, l) in sheet::open_rows(&content) {
        if crate::epics::is_epic(l) {
            continue;
        }
        let v = sheet::version_of(l, cur);
        if want.is_some() && v != want {
            continue;
        }
        println!(
            "{file}\t{n}\t{}\t{}\t{}",
            md::task_key(l),
            l.trim_end(),
            v.map_or_else(|| "-".to_string(), projects::fmt_version)
        );
    }
    Ok(0)
}

/// `notes ptask <name> add <text> [--to vX.Y.Z]` - add `- [ ] <text>` to `## Tasks`, creating
/// the task sheet if the project has none. `--to` tags it for that release, which is the whole
/// roadmap-forward loop: plan into `v1.14.0` while `v1.13.0` is still running.
///
/// `want` is the channel a human's want came in by ([`projects::WANT_CHANNELS`]): an agent-lane
/// row then gets `#requested` from this writer, so no caller composes the tag, and the ingest
/// event names the channel. A human-lane row is the human's by its sheet, so it takes no tag.
///
/// The row is stamped as README "The task row" says: its created tag (`#cMMDD`), the default
/// priority when it has none, and its id (`<!-- id:<code>-<n> -->`, [`next_id`]) when the
/// registry gives the project a `code`. Each of `details` becomes an indented line under it,
/// after any later lines of a multi-line `text`, whose first line alone is the row.
///
/// On the human sheet, text with no `type(area): ` prefix is the human's own words, so it goes
/// to `## Inbox` as typed (plus the `--to` tag), unstamped, for the triager to file
/// ([`file`]). Nothing raw lands on the board. Agent-lane adds are typed by their writers.
///
/// A typed leaf with no `#of/` whose area is one of the project's systems goes under that
/// system's standing epic ([`link_standing`]), filed after every refusal and before the row.
///
/// A typed add by any automated writer but a hand session, an ingest runner (inbox-triage,
/// inbox-plan) or a runner's ingest-bypass red ([`Writer`]) is no row, on either lane and an epic
/// too: it goes to the outbox as `[#agent] #p:<name> #from/<writer> [#want/<channel>] <text>` and the
/// command exits [`EXIT_INBOXED`], whatever `--origin` it passes, while inbox-triage reads the
/// outbox; with it off the writer files the row itself ([`Writer::self_files`]). A hand session files only after
/// [`self_check`], exiting [`EXIT_SHORTLIST`] until it names every similar row it is shown, unless it
/// runs a tool the process vouches for (`agent-queue add`, a plan's phases).
/// Twin refusals (exit 3) come first; a hand session's or triage's epic names a system.
#[allow(clippy::too_many_arguments)]
pub fn add(
    p: &Profile,
    log: &Logger,
    name: &str,
    text: &str,
    details: &[String],
    to: Option<&str>,
    want: Option<&str>,
    lane: Lane,
    writer: &Writer,
) -> Result<i32> {
    add_via(
        p,
        log,
        name,
        text,
        details,
        to,
        want,
        lane,
        writer,
        Some(crate::standing::SYSTEMS_BIN),
    )
}

/// [`add`] with the systems command named (a test points it at a stub), or None once the row
/// has its link, so the second pass never looks it up again.
#[allow(clippy::too_many_arguments)]
pub(crate) fn add_via(
    p: &Profile,
    log: &Logger,
    name: &str,
    text: &str,
    details: &[String],
    to_arg: Option<&str>,
    want_arg: Option<&str>,
    lane: Lane,
    writer: &Writer,
    systems: Option<&str>,
) -> Result<i32> {
    let typed = text.trim();
    // A writer filing its own row while triage is off puts an epic on the human sheet, where
    // triage would have filed it (`inbox_followup` drops its `#agent`).
    let lane = if writer.self_files() && crate::epics::is_epic(typed) {
        Lane::Human
    } else {
        lane
    };
    filing::refuse_carried_origin(typed)?;
    // A stamped row's text is its first line and any later lines go before its details, so
    // the tags and id marker land on the row line, the only line a pick or the board reads.
    let (text, more) = typed.split_once('\n').unwrap_or((typed, ""));
    let text = text.trim_end();
    if text.is_empty() {
        bail!("nothing to add (provide task text)");
    }
    let mut row_details = details.to_vec();
    if !more.trim().is_empty() {
        row_details.insert(0, md::dedent(more));
    }
    let want = want_arg.map(projects::want_channel).transpose()?;
    let proj_dir = projects::project_dir(p, name)?;
    let to = to_arg.map(parse_to).transpose()?;
    let cur = open_version_for(&lane.dir(&proj_dir));
    if let Some(v) = to {
        refuse_behind(v, cur)?;
    }
    // Who writes decides first: a row from an inboxing writer, on either lane and an epic too,
    // is a proposal for inbox-triage, and only a direct agent-lane write is refused an epic.
    let inbox = writer.inboxes();
    if !inbox {
        refuse_epic_on_board(lane, &[text])?;
    }
    if lane == Lane::Agent && !projects::is_typed(text) {
        bail!("'{text}' is not `type(area): title` (README \"The task row\"); the agent board takes typed rows only, so nothing was added");
    }
    let path = ensure_lane_sheet(p, &proj_dir, name, lane)?;
    let content = fs::read_to_string(&path)?;
    if lane == Lane::Human && !projects::is_typed(text) {
        let mut line = format!("- [ ] {typed}");
        if let Some(v) = to {
            line = md::add_tag(&line, &projects::fmt_version(v));
        }
        let mut block = vec![line];
        block.extend(md::detail_lines("", details));
        let path = inbox_put(p, &proj_dir, name, &block)?;
        log.info("ptask", &format!("inboxed in {} ({name})", path.display()));
        let mut ev = crate::ingest::Event::row("added", name, "", lane.name(), &block[0]);
        ev.want = want.map(str::to_string);
        crate::ingest::record(p, &ev);
        println!("inbox: {}", block.join("\n"));
        return Ok(0);
    }
    if refuse_twin(&path, &content, text, writer.key.as_deref()) {
        // A human's want that joins an open row must still mark it, and the ingest record must say whose
        // words it is: dropped here the row counted against the project share (ar-6060).
        if want.is_some_and(crate::projects::human_channel) && lane == Lane::Agent {
            if let Err(e) = stamp_twin_requested(p, &path, &content, text, name, lane, want) {
                eprintln!("could not mark the open row #requested: {e}");
            }
        }
        return Ok(3);
    }
    let mut block = new_rows(
        name,
        &proj_dir,
        &[text.to_string()],
        to,
        cur,
        &[],
        &row_details,
    )?;
    if want.is_some() && lane == Lane::Agent {
        block[0] = md::add_tag(&block[0], WANT_TAG);
    }
    // A hand session's row is held to the board's grammar (type, title length, id), as triage's is.
    let grammar = writer.self_checks() && lane == Lane::Agent;
    if let Some(why) = projects::row_findings(&block.join("\n"), grammar).first() {
        bail!("{why}, so nothing was added");
    }
    note_refused(writer, inbox);
    // A keyed filer proposes its key once, as on the outbox path: an open outbox line or a
    // recent triage drop under it holds a self-filed row too.
    if let Some(k) = writer.key.as_deref().filter(|_| writer.self_files()) {
        if proposed_earlier(p, name, k)? {
            println!("inboxed earlier: {text}");
            return Ok(EXIT_INBOXED);
        }
    }
    // A session's row is no row yet: the outbox holds it for inbox-triage, which checks it
    // against the board. Only the writers `Writer` lets through file now; a `--want` rides on
    // the outbox line and lets no automated writer past.
    if inbox {
        if to.is_some() {
            bail!("--to is not kept on a follow-up that goes to the outbox, so nothing was added");
        }
        return inbox_followup(p, log, writer, name, lane, text, want, &row_details);
    }
    let canon = proj_dir
        .file_name()
        .map_or(name.into(), |n| n.to_string_lossy());
    if writer.checks_epic_system() {
        refuse_unknown_system(text, &canon, systems)?;
    }
    let mut checked = Vec::new();
    if let Some(rc) = intake_refusal(p, &canon, &block[0], writer, lane, want)? {
        return Ok(rc);
    }
    if writer.self_checks() {
        match self_check(p, name, text, &block[0], &writer.checked)? {
            Ok(shown) => checked = shown,
            Err(rc) => return Ok(rc),
        }
    }
    if let Some(bin) = systems {
        if let Some(linked) = link_standing(p, log, name, &proj_dir, &[text.to_string()], bin)? {
            return add_via(
                p,
                log,
                name,
                &linked[0],
                &row_details,
                to_arg,
                want_arg,
                lane,
                writer,
                None,
            );
        }
    }
    // A frozen release window takes a new row only through its interrupt lane (window::route).
    let block = crate::window::admit(&proj_dir, cur, block);
    let new = md::insert_under_heading(&content, sheet::TASKS, &block);
    write_sheet(&path, &new)?;
    note_ids(&proj_dir, &block)?;
    log.info("ptask", &format!("added to {} ({name})", path.display()));
    let mut ev = crate::ingest::Event::row("added", name, "", lane.name(), &block[0]);
    ev.want = want.map(str::to_string);
    ev.origin = writer.name.clone().filter(|_| lane == Lane::Agent);
    ev.why = writer.added_why();
    ev.checked = checked;
    crate::ingest::record(p, &ev);
    for l in &block {
        println!("{l}");
    }
    Ok(0)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod inbox_tests;
