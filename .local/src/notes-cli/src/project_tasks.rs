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
use crate::md::{self, is_match};
use crate::project_sweep;
use crate::projects;
use crate::sheet::{self, V};
use agent_core::cli::Logger;
use anyhow::{bail, Context, Result};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

mod row_edit;
pub(crate) use row_edit::*;

mod settle;
pub use settle::*;

mod filing;
pub use filing::*;

mod new_rows;
use new_rows::*;

mod continues;
use continues::*;

mod inbox_line;
pub(crate) use inbox_line::*;

mod inbox_verbs;
pub use inbox_verbs::*;

mod joining;
use joining::*;

mod self_filing;
pub(crate) use self_filing::*;

mod cause;
pub use cause::*;

mod proposed;
use proposed::*;

mod similar;
pub use similar::*;

mod closest;
use closest::*;

mod overlap;
pub(crate) use overlap::*;

mod owner;
use owner::*;

pub(crate) mod intake;

mod decision;
pub(crate) use decision::{ask_if_decision, file_decision, ASK_RUNNER};

mod ready;
pub(crate) use ready::unready;
use ready::*;

mod brief_limit;
use brief_limit::*;

mod closing;
pub use closing::*;

mod unfile;
pub use unfile::*;

mod release;
pub use release::*;

mod release_proof;
use release_proof::*;

mod wait;
pub use wait::*;

mod split;
pub use split::*;

mod sweep;
pub use sweep::*;

mod show;
pub use show::*;

/// The version a directory's rows are read against: its own sheet's `Version:` line, else, for
/// a game the playground versions, the playground's ([`projects::version_parent_dir`]).
pub(crate) fn open_version_for(dir: &Path) -> Option<V> {
    let content = task_sheet(dir)
        .and_then(|s| fs::read_to_string(s).ok())
        .unwrap_or_default();
    version_in(dir, &content)
}

/// [`open_version_for`] for a caller already holding the sheet's text.
fn version_in(dir: &Path, content: &str) -> Option<V> {
    projects::sheet_version(content)
        .or_else(|| open_version_for(&projects::version_parent_dir(dir)?))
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
pub(crate) fn ensure_task_sheet(dir: &Path, name: &str) -> Result<PathBuf> {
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
    /// ([`project_sweep::old_done`]), aged by the day the sweep last had its chance at
    /// ([`project_sweep::swept_day`]).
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
        done_old: project_sweep::old_done_at(
            &content,
            cur,
            jiff::ZonedDateTime::now().datetime(),
            crate::config::sheet_shape(),
        ),
    })
}

/// The sheet and its text, for a named project. `None` when the project has no task sheet yet
/// (a read verb then lists nothing).
fn sheet_and_content(p: &Profile, name: &str) -> Result<Option<(PathBuf, String)>> {
    let dir = projects::project_dir(p, name)?;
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

    /// The pick for a line of a store (an inbox, the outbox, the captures), never resolved against
    /// the board's rows: its words, or with `exact` its whole line or whole words.
    pub(crate) fn line(query: &str, exact: bool) -> Result<Pick> {
        if !exact {
            return Pick::new(query, false);
        }
        let whole = query.trim();
        if whole.is_empty() {
            bail!("which line? (--exact takes the whole line or its whole words)");
        }
        Ok(Pick::Exact(whole.to_string()))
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

    /// The lines of `## Tasks`, then of `## Waiting`, this pick hits: every row a verb could act
    /// on. None when the sheet has neither section.
    fn hits_in<'a>(&self, content: &'a str) -> Option<Vec<&'a str>> {
        let lines: Vec<&str> = content.lines().collect();
        let spans: Vec<_> = sheet::LIVE
            .into_iter()
            .filter_map(|h| md::section_span(&lines, h))
            .collect();
        (!spans.is_empty()).then(|| {
            spans
                .into_iter()
                .flatten()
                .map(|i| lines[i])
                .filter(|l| self.hits(l))
                .collect()
        })
    }

    /// The pick a verb on `sheet` acts on, refused when it could act on the wrong row.
    /// [`Pick::sole_in`] refuses twin exact lines. Words that hit more than one open row of
    /// `## Tasks` or `## Waiting` are refused with each row's id, unless exactly one of them is those
    /// words whole (its [`md::task_key`]), which is picked by its line. An id on two open rows is
    /// refused. A missing sheet passes: the verb itself reports that.
    pub(crate) fn resolve_in(self, sheet: &Path) -> Result<Pick> {
        if let Pick::Exact(_) = self {
            self.sole_in(sheet)?;
            return Ok(self);
        }
        let Ok(content) = fs::read_to_string(sheet) else {
            return Ok(self);
        };
        let Some(rows) = self.hits_in(&content) else {
            return Ok(self);
        };
        self.sole_among(&rows, sheet)
    }

    /// [`Pick::resolve_in`] for the rows `lane` owns: words pick among them, and the one they
    /// hit becomes its line, so the verb cannot act on an earlier row of the other owner. An id
    /// or a line names one row already.
    /// The row it settles on is held by its id, when it has one ([`Pick::by_id`]).
    pub(crate) fn resolve_owned(self, sheet: &Path, lane: Lane) -> Result<Pick> {
        Ok(self.owned_in(sheet, lane)?.by_id(sheet))
    }

    /// An exact pick of an open row whose id no other open row has, as that id: closing the
    /// row's children can rewrite its line (their `#after/` comes off), and the verb must still
    /// find it. A line that is not there stays exact, so a changed row is still a miss.
    fn by_id(self, sheet: &Path) -> Pick {
        let Pick::Exact(raw) = &self else { return self };
        let Some(id) = md::row_id(raw).map(Pick::Id) else {
            return self;
        };
        let content = fs::read_to_string(sheet).unwrap_or_default();
        let rows = id.hits_in(&content).unwrap_or_default();
        match rows[..] {
            [row] if self.hits(row) => id,
            _ => self,
        }
    }

    /// The row of [`Pick::resolve_owned`], as the words, id or line that picked it.
    fn owned_in(self, sheet: &Path, lane: Lane) -> Result<Pick> {
        if !matches!(self, Pick::Words(_)) {
            return self.resolve_in(sheet);
        }
        let Ok(content) = fs::read_to_string(sheet) else {
            return Ok(self);
        };
        let Some(hits) = self.hits_in(&content) else {
            return Ok(self);
        };
        let owned: Vec<&str> = hits
            .iter()
            .copied()
            .filter(|l| crate::agent_sheet::owner(l) == lane)
            .collect();
        match owned[..] {
            [] if !hits.is_empty() => bail!(
                "'{self}' matches no open {} row, only the other owner's: name it by its id",
                lane.owner_tag()
            ),
            [] => Ok(self),
            [row] => {
                let exact = Pick::Exact(row.trim_end().to_string());
                exact.sole_in(sheet)?;
                Ok(exact)
            }
            _ => self.sole_among(&owned, sheet),
        }
    }

    /// The pick for the open rows `hits` it hits, all on `sheet`: unchanged for one or none,
    /// the whole-words row when exactly one is those words whole, else refused naming each
    /// row's id. The rule behind [`Pick::resolve_in`].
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

/// The task sheet a ptask verb on `name` reads, if the project has one.
pub(crate) fn sheet_of(p: &Profile, name: &str) -> Result<Option<PathBuf>> {
    Ok(task_sheet(&projects::project_dir(p, name)?))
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
pub fn list_epics(p: &Profile, name: &str, lane: Lane) -> Result<i32> {
    if matches!(lane, Lane::Agent) {
        bail!("epics live on the human sheet only: drop --owner agent");
    }
    let dir = projects::project_dir(p, name)?;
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
///
/// `--all` is how a machine finds a row by its id or cause, so it reads the rows `add`'s twin
/// check reads ([`sheet::identity_rows`]), a `## Waiting` one included. Read from Tasks alone, a
/// gated red has no row to fleet-triage and a twin to `add`, and every pass fails.
pub fn list(p: &Profile, name: &str, version: Option<&str>, all: bool, lane: Lane) -> Result<i32> {
    let dir = projects::project_dir(p, name)?;
    let Some(path) = task_sheet(&dir) else {
        return Ok(0);
    };
    let content = fs::read_to_string(&path)?;
    let file = path.display();
    let cur = version_in(&dir, &content);
    // Each owner lists the rows it owns.
    let other = |l: &str| crate::agent_sheet::owner(l) != lane;

    // Tasks only: an epic is a deliverable, listed by `list_epics`.
    if !all && version.is_none() {
        for (n, l) in sheet::current_rows(&content, cur) {
            if crate::epics::is_epic(l) || other(l) {
                continue;
            }
            println!("{file}\t{n}\t{}\t{}", md::task_key(l), l.trim_end());
        }
        return Ok(0);
    }

    let want = version.map(parse_to).transpose()?;
    let open = if all {
        sheet::identity_rows(&content)
    } else {
        sheet::open_rows(&content)
    };
    for (n, l) in open {
        if crate::epics::is_epic(l) || other(l) {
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
/// The row is stamped as notes-cli docs/board.md, "The task row" says: its created tag (`#cMMDD`), the default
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
/// Every add goes through [`intake::file`], the one writer of a board row: see there for
/// who files now, who waits in the outbox, and the checks each meets.
pub fn add(p: &Profile, log: &Logger, row: &intake::Intake) -> Result<i32> {
    intake::file(p, log, row, Some(crate::standing::SYSTEMS_BIN))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) mod inbox_tests;
