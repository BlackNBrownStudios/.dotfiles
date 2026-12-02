//! migrating sprints, past windows, frozen windows and routing

use super::*;

/// The last cut's score as `--stats --json` emits it.
#[derive(Debug, serde::Serialize)]
pub(crate) struct LastWindow {
    pub version: String,
    pub line: String,
}

/// What [`migrate_sprints`] moved: committed sections, scores, and sprint files it left alone
/// because one already existed.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Migrated {
    pub committed: usize,
    pub scores: usize,
    pub kept: Vec<String>,
}

/// Move a project's windows into `sprints/`: each `## Committed` out of an agent note
/// (`agent/versions/<v>.md`) and each `## Window` out of a frozen note (`versions/<v>.md`, where
/// a link takes its place). Never overwrites a sprint file's section, and a note that moved
/// nothing is not rewritten, so it is idempotent.
pub(crate) fn migrate_sprints(dir: &Path) -> Result<Migrated> {
    let project = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let mut m = Migrated::default();
    let agent = projects::agent_dir(dir).join("versions");
    for (v, path) in projects::version_notes(&agent) {
        let note = fs::read_to_string(&path)?;
        let lines: Vec<&str> = note.lines().collect();
        let Some(span) = md::section_span(&lines, COMMITTED) else {
            continue;
        };
        let ver = projects::fmt_version(v);
        let target = sprint_path(dir, v);
        if read(dir, v).is_some() {
            m.kept
                .push(format!("{ver}: sprints/{ver}.md already has its window"));
            continue;
        }
        let body = format!(
            "## {COMMITTED}\n{}\n",
            lines[span.clone()].join("\n").trim()
        );
        put_section(&target, project, &ver, COMMITTED, &body)?;
        let rest = [&lines[..span.start - 1], &lines[span.end..]].concat();
        md::write_atomic(&path, &format!("{}\n", rest.join("\n").trim_end()))?;
        m.committed += 1;
    }
    for (v, path) in projects::version_notes(&dir.join("versions")) {
        let note = fs::read_to_string(&path)?;
        let lines: Vec<&str> = note.lines().collect();
        let Some(at) = lines
            .iter()
            .position(|l| l.strip_prefix("## ").is_some_and(|h| h.trim() == "Window"))
        else {
            continue;
        };
        let end = lines[at + 1..]
            .iter()
            .position(|l| {
                l.trim().is_empty() || l.trim_start().starts_with("<!--") || l.starts_with("## ")
            })
            .map_or(lines.len(), |n| at + 1 + n);
        let score = lines[at + 1..end].join("\n");
        if score.trim().is_empty() {
            continue;
        }
        let ver = projects::fmt_version(v);
        let target = sprint_path(dir, v);
        let has_score = fs::read_to_string(&target)
            .ok()
            .is_some_and(|t| md::section_text(&t, SCORE).is_some());
        if has_score {
            m.kept
                .push(format!("{ver}: sprints/{ver}.md already has its score"));
            continue;
        }
        put_section(
            &target,
            project,
            &ver,
            SCORE,
            &format!("## {SCORE}\n{score}\n"),
        )?;
        let link = frozen_link(v);
        let out = [&lines[..at], &[link.trim()], &lines[end..]].concat();
        md::write_atomic(&path, &format!("{}\n", out.join("\n").trim_end()))?;
        m.scores += 1;
    }
    Ok(m)
}

/// How many windows of project `dir` still sit outside `sprints/`: an agent note holding a
/// `## Committed` or a frozen note holding a `## Window`, with no such section in its sprint file
/// yet. What `notes projects --migrate` moves.
pub(crate) fn unmigrated(dir: &Path) -> usize {
    let has = |path: PathBuf, heading: &str| {
        fs::read_to_string(path).is_ok_and(|n| {
            n.lines()
                .any(|l| l.strip_prefix("## ").is_some_and(|h| h.trim() == heading))
        })
    };
    // A window whose sprint file already holds the section is one `migrate_sprints` leaves.
    let scored = |v: V| {
        fs::read_to_string(sprint_path(dir, v)).is_ok_and(|t| md::section_text(&t, SCORE).is_some())
    };
    let agent = projects::agent_dir(dir).join("versions");
    let committed = projects::version_notes(&agent)
        .into_iter()
        .filter(|(v, p)| read(dir, *v).is_none() && has(p.clone(), COMMITTED));
    let windows = projects::version_notes(&dir.join("versions"))
        .into_iter()
        .filter(|(v, p)| !scored(*v) && has(p.clone(), "Window"));
    committed.count() + windows.count()
}

/// One scored window, as `notes projects --sprints` lists it: the numbers its `## Score` line
/// holds, and the line itself.
#[derive(Debug, PartialEq, serde::Serialize)]
pub(crate) struct Past {
    pub version: String,
    pub opened: Option<String>,
    /// The day the cut ran.
    pub cut: Option<String>,
    pub committed: usize,
    pub delivered: usize,
    pub carried: usize,
    pub dropped: usize,
    pub interrupted: usize,
    /// `on time` or `late by N days` against the window's due day; `None` for a window with none.
    pub timing: Option<String>,
    pub line: String,
}

impl Past {
    pub(super) fn parse(version: String, line: String) -> Self {
        let n = |w: &str| count_of(&line, w).unwrap_or(0);
        let after = |k: &str| {
            let (_, rest) = line.split_once(k)?;
            Some(rest.get(..10)?.to_string())
        };
        let timing = line
            .split_once(", cut ")
            .and_then(|(_, r)| r.split_once(" ("))
            .and_then(|(_, r)| r.split_once(')'))
            .map(|(t, _)| t.to_string());
        Past {
            version,
            opened: after("opened "),
            cut: after(", cut "),
            committed: n("committed"),
            delivered: n("delivered"),
            carried: n("carried"),
            dropped: n("dropped"),
            interrupted: n("interrupted"),
            timing,
            line,
        }
    }
}

/// Every scored window of project `dir`, oldest cut first (the higher version on a tie): the
/// sprint files that hold a `## Score`. A window still running, or queued, has none, and a
/// version that never recorded a window has no file.
pub(crate) fn history(dir: &Path) -> Vec<Past> {
    let mut found: Vec<(Option<NaiveDate>, V, Past)> =
        projects::version_notes(&dir.join(SPRINTS_DIR))
            .into_iter()
            .filter_map(|(v, path)| {
                let note = fs::read_to_string(path).ok()?;
                let line = md::section_text(&note, SCORE)?.lines().next()?.to_string();
                let past = Past::parse(projects::fmt_version(v), line);
                Some((cut_day(&past.line), v, past))
            })
            .collect();
    found.sort_by_key(|(day, v, _)| (*day, *v));
    found.into_iter().map(|(_, _, p)| p).collect()
}

/// The most recent cut's `## Score` line: the scored window with the latest `cut` day, the higher
/// version on a tie. The number alone is not the order: `--renumber` cuts a version above the one
/// it opens.
pub(crate) fn last(dir: &Path) -> Option<LastWindow> {
    history(dir).pop().map(|p| LastWindow {
        version: p.version,
        line: p.line,
    })
}

/// The `cut` day a [`cut_line`] records, `None` when the line has none.
pub(super) fn cut_day(line: &str) -> Option<NaiveDate> {
    let (_, rest) = line.split_once(", cut ")?;
    NaiveDate::parse_from_str(rest.get(..10)?, "%Y-%m-%d").ok()
}

/// Whether a project's windows are sprints: it is `#prio/focus`, or its open window is a sprint
/// lock (`--commit --hours`) still before its cut, so any project may lock one. Only then does its
/// open window freeze new rows ([`frozen_window`]) and show as a sprint on the board
/// (`board::sprint_lines`); any other project's window still opens, scores its cut and sets its
/// state word.
pub(crate) fn runs_sprints(dir: &Path) -> bool {
    projects::prio_of(dir) == "focus" || lock_runs(dir, chrono::Local::now().naive_local())
}

/// Whether project `dir`'s open window is a sprint lock whose cut is still ahead of `now`: a
/// lock runs its project as a sprint until its cut, as it holds a focus project's focus that long
/// (`projects::extend_focus`).
pub(crate) fn lock_runs(dir: &Path, now: chrono::NaiveDateTime) -> bool {
    projects::open_version(dir)
        .and_then(|v| read(dir, v))
        .is_some_and(|s| s.locked.is_some() && s.cut.is_some_and(|c| c > now))
}

/// The open version of a project whose window is frozen: a [`runs_sprints`] project whose open
/// version has its snapshot. Only then does a new row default to the next window. One read per
/// filing, so a caller routing many rows checks once.
pub(super) fn frozen_window(dir: &Path, cur: Option<V>) -> Option<V> {
    let home = home(dir);
    cur.filter(|c| runs_sprints(&home) && read(&home, *c).is_some())
}

/// The rule a refused change to an open sprint names.
pub(super) const FROZEN_RULE: &str = "the cut carries open rows, and only the human, from their own terminal, moves, reprioritizes or relocks a sprint's rows; done and drop still work, and a new row joins as #interrupt";

/// Refuse `writer` changing `line` (`what` names the change: moving it out of the version or to
/// another project, or its priority) when the line is a row the open sprint of project `dir`
/// holds ([`holds`]) at its open version `cur`, and the writer is not a person at a terminal. A
/// row aimed past the open version, a project whose open window is not frozen ([`frozen_window`]), or a person passes.
pub(crate) fn refuse_held(
    dir: &Path,
    cur: Option<V>,
    line: &str,
    writer: &project_tasks::Writer,
    what: &str,
) -> Result<()> {
    if writer.is_person() {
        return Ok(());
    }
    let Some(c) = frozen_window(dir, cur) else {
        return Ok(());
    };
    let held = read(&home(dir), c).is_some_and(|s| holds(&s.keys, line));
    anyhow::ensure!(
        !held || sheet::is_later(line, Some(c)),
        "refused: {what} '{}', a row of the open {} sprint: {FROZEN_RULE}",
        md::task_text(line),
        projects::fmt_version(c)
    );
    Ok(())
}

/// Refuse `writer` taking `line` out of its version (`what` names the move) when that version is
/// a sprint queued behind project `dir`'s open one ([`is_queued`], [`queue_sprint`]) whose
/// snapshot commits the row, and the writer is not a person at a terminal: the snapshot would
/// still commit it after the move. A person passes with a note that only a relock drops it.
pub(crate) fn refuse_queued(
    dir: &Path,
    line: &str,
    writer: &project_tasks::Writer,
    what: &str,
) -> Result<()> {
    let home = home(dir);
    let Some(q) = sheet::target(line).filter(|&t| is_queued(&home, t)) else {
        return Ok(());
    };
    if !read(&home, q).is_some_and(|s| s.keys.contains(&key(line))) {
        return Ok(());
    }
    let (text, v) = (md::task_text(line), projects::fmt_version(q));
    let project = home
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let relock = format!("notes projects --commit {project} --hours <H> --queue {v}");
    anyhow::ensure!(
        writer.is_person(),
        "refused: {what} '{text}', a row the queued {v} sprint commits: its snapshot would still commit it, so a human relocks {v} ({relock}): {FROZEN_RULE}"
    );
    eprintln!(
        "note: the queued {v} sprint still commits '{text}'; only a relock drops it: {relock}"
    );
    Ok(())
}

/// Refuse `writer` relocking version `v` of project `dir` when `v` already holds a window
/// snapshot (an open or queued sprint, or a window recorded at its cut) and the writer is not a
/// person at a terminal: a relock replaces the rows a sprint committed to.
pub(crate) fn refuse_relock(dir: &Path, v: V, writer: &project_tasks::Writer) -> Result<()> {
    anyhow::ensure!(
        writer.is_person() || read(dir, v).is_none(),
        "refused: {} already has a window snapshot, and a relock replaces its rows: {FROZEN_RULE}",
        projects::fmt_version(v)
    );
    Ok(())
}

/// Where a new row goes.
#[derive(Debug, PartialEq)]
pub(crate) enum Route {
    /// The open version, as before: no frozen window, an epic, or a row aimed later.
    Open,
    /// The open version through the interrupt lane, tagged [`INTERRUPT`].
    Interrupt,
    /// The next window.
    Next(V),
}

/// Route a new row `line` into `window`, the [`frozen_window`] of its project. Only the row says
/// it is an interrupt: `#interrupt`, `#urgent`, or aimed at the open version by hand. Who files it
/// does not: a `#high #requested` want from the human's capture joined a locked CI-and-release
/// window that way (ucp-2807, 2026-11-20, ar-3940), so every other new row goes to the next window.
///
/// A row aimed later keeps its aim, and one aimed at the open version by hand is pushed into
/// the window, so it goes in as an interrupt the score counts. An urgent row that `waits` (it
/// is [`waiting`] at the window's end) goes to the next window unless aimed at the open one by
/// hand: a wait would only carry it at the cut, so it ranks in the window it can ship in (ar-3833).
pub(super) fn route(window: Option<V>, line: &str, waits: bool) -> Route {
    let Some(c) = window else {
        return Route::Open;
    };
    if sheet::is_later(line, window) || crate::epics::is_epic(line) {
        return Route::Open;
    }
    let next = Route::Next(projects::next_version(Some(c), projects::Bump::Patch));
    let aimed = sheet::target(line) == Some(c);
    let urgent = md::task_priority(line) == Some("#urgent");
    if urgent && waits && !aimed {
        next
    } else if aimed || has_interrupt(line) || urgent {
        Route::Interrupt
    } else {
        next
    }
}

/// `line` routed: tagged for the interrupt lane or aimed at the next window, where it is no
/// interrupt ([`holds`] keeps every `#interrupt` row in the open window) and not urgent (`retag`).
pub(super) fn apply(line: &str, route: &Route) -> String {
    match route {
        Route::Open => line.to_string(),
        Route::Interrupt => md::add_tag(line, INTERRUPT),
        Route::Next(v) => crate::project_sweep::retag(&md::drop_tag(line, INTERRUPT), *v, false).0,
    }
}

/// `block` as project `dir` (open version `cur`) takes it: in a frozen window each open row is
/// tagged for the interrupt lane when [`route`] says so, else aimed at the next window.
pub(crate) fn admit(dir: &Path, cur: Option<V>, block: Vec<String>) -> Vec<String> {
    let window = frozen_window(dir, cur);
    // What a row waits on, read once a filing: the window's end and the rows open on its sheets.
    let ends = window.map(|c| {
        let now = chrono::Local::now().naive_local();
        let home = home(dir);
        let end = read(&home, c).and_then(|s| s.end()).unwrap_or(now);
        (now.date(), end, open_ids(&home))
    });
    let none = HashSet::new();
    block
        .into_iter()
        .map(|l| {
            if md::is_open_task(&l) {
                let waits = ends
                    .as_ref()
                    .is_some_and(|(today, end, open)| waiting(&l, *today, *end, open, &none));
                apply(&l, &route(window, &l, waits))
            } else {
                l
            }
        })
        .collect()
}
