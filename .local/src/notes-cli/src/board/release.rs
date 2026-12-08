//! release views and version rows

use super::*;
use std::collections::HashSet;

/// The rows of one sheet that belong to the release `want`, open and closed, when the sheet's
/// open version is `cur`. The same rule `notes projects --release` gates on and freezes by: a
/// row's release is its tag when that is ahead of `cur`, else `cur`, so an untagged row is in
/// the open version and a closed row aimed later waits for its own release.
pub(super) fn release_rows(content: &str, cur: Option<V>, want: V) -> (Vec<String>, Vec<String>) {
    let ours = |l: &str| sheet::version_of(l, cur) == Some(want);
    let open = sheet::open_rows(content)
        .into_iter()
        .filter(|(_, l)| ours(l))
        .map(|(_, l)| l.trim_end().to_string())
        .collect();
    let lines: Vec<&str> = content.lines().collect();
    let span = md::section_span(&lines, sheet::TASKS).unwrap_or(0..0);
    let closed = project_tasks::done_rows(content)
        .into_iter()
        .filter(|r| span.contains(&r.start) && ours(lines[r.start]))
        .map(|r| lines[r.start].trim_end().to_string())
        .collect();
    (open, closed)
}

/// The top-level closed rows of a frozen note, or none when it does not exist.
pub(super) fn frozen_rows(note: &std::path::Path) -> Vec<String> {
    note_rows(note, |_| true)
}

/// The closed rows of a version note whose place `keep` accepts: `true` for a row under the
/// human sheet's `## Sheet done rows`, `false` for any other.
pub(super) fn note_rows(note: &std::path::Path, keep: impl Fn(bool) -> bool) -> Vec<String> {
    let Ok(content) = fs::read_to_string(note) else {
        return Vec::new();
    };
    let lines: Vec<&str> = content.lines().collect();
    let sheet_span = md::section_span(&lines, project_tasks::SHEET_DONE_ROWS);
    project_tasks::done_rows(&content)
        .into_iter()
        .filter(|r| keep(sheet_span.as_ref().is_some_and(|s| s.contains(&r.start))))
        .map(|r| lines[r.start].trim_end().to_string())
        .collect()
}

/// Rows with the lane each came from.
pub(super) type LaneRows = Vec<(Lane, String)>;

/// One project's release `want` across both lanes: the live sheets' rows aimed at it, plus the
/// rows already frozen into `versions/<want>.md` (or the tag note it froze under, `frozen_note`)
/// or archived into `agent/versions/<want>.md`.
/// Each row carries its lane. Empty when nothing on this project is aimed at `want`.
pub(super) fn release_view(dir: &std::path::Path, want: V) -> (LaneRows, LaneRows) {
    let ver = crate::projects::fmt_version(want);
    let (mut open, mut closed) = (Vec::new(), Vec::new());
    // On one sheet a row's lane is its owner ([`crate::agent_sheet::row_lane`]).
    let one = crate::agent_sheet::one_sheet(dir);
    let tag = |lane: Lane| move |l: String| (crate::agent_sheet::row_lane(&l, lane, one), l);
    for lane in [Lane::Human, Lane::Agent] {
        let ldir = lane.dir(dir);
        let live = lane == Lane::Human || !one;
        if let Some(c) = project_tasks::task_sheet(&ldir)
            .filter(|_| live)
            .and_then(|s| fs::read_to_string(s).ok())
        {
            let (o, d) = release_rows(&c, project_tasks::open_version_for(&ldir), want);
            open.extend(o.into_iter().map(tag(lane)));
            closed.extend(d.into_iter().map(tag(lane)));
        }
        // The agent note holds both lanes' rolled-off rows, each under its own section.
        let agent_note = crate::projects::agent_note_path(dir, &ver);
        let rows = match lane {
            Lane::Human => {
                let mut r = frozen_rows(&crate::projects::frozen_note(dir, &ver));
                r.extend(note_rows(&agent_note, |sheet| sheet));
                r
            }
            Lane::Agent => note_rows(&agent_note, |sheet| !sheet),
        };
        closed.extend(rows.into_iter().map(tag(lane)));
    }
    (open, closed)
}

/// One release-view row: the board's text, then the lane when it is the agents', then the
/// PRs on a closed row or `dropped` for one closed undelivered.
pub(super) fn release_line(lane: Lane, line: &str) -> String {
    let mark = if md::is_checked(line) { 'x' } else { ' ' };
    let mut s = format!("- [{mark}] {}", render(line));
    if lane == Lane::Agent {
        s.push_str(" (agent)");
    }
    if md::is_dropped(line) {
        s.push_str(" (dropped)");
    } else {
        let prs = md::pr_refs(line);
        if !prs.is_empty() {
            s.push_str(&format!(" (pr:{})", prs.join(" pr:")));
        }
    }
    s
}

/// One row of the release view as `--version --json` prints it: the fields a version page draws.
#[derive(Debug, serde::Serialize, PartialEq)]
pub(super) struct VersionRow {
    pub(super) id: Option<String>,
    pub(super) text: String,
    /// `open`, `doing`, `done`, or `dropped` (closed undelivered).
    pub(super) state: &'static str,
    pub(super) priority: &'static str,
    /// The PRs its marker names, as written (`owner/repo#N`, a bare `N`).
    pub(super) prs: Vec<String>,
}

impl VersionRow {
    pub(super) fn of(line: &str) -> VersionRow {
        VersionRow {
            id: md::row_id(line),
            text: md::task_text(line),
            state: if md::is_dropped(line) {
                "dropped"
            } else if md::is_checked(line) {
                "done"
            } else if md::is_in_progress(line) {
                "doing"
            } else {
                "open"
            },
            priority: md::priority_word(line),
            prs: md::pr_refs(line),
        }
    }
}

/// One project's share of a release in `--version --json`: its rows, open first, and the days
/// of the window its version committed to, when one was recorded (`window::read`).
#[derive(Debug, serde::Serialize)]
pub(super) struct VersionProject {
    pub(super) project: String,
    pub(super) opened: Option<String>,
    pub(super) due: Option<String>,
    pub(super) rows: Vec<VersionRow>,
}

impl VersionProject {
    pub(super) fn of(project: &str, dir: &std::path::Path, want: V) -> Option<Self> {
        let (open, closed) = release_view(dir, want);
        if open.is_empty() && closed.is_empty() {
            return None;
        }
        let snap = crate::window::read(dir, want);
        Some(VersionProject {
            project: project.to_string(),
            opened: snap.as_ref().map(|s| s.opened.to_string()),
            due: snap.and_then(|s| s.due).map(|d| d.to_string()),
            rows: open
                .iter()
                .chain(&closed)
                .map(|(_, r)| VersionRow::of(r))
                .collect(),
        })
    }
}

/// One agent row as `notes board --weigh` prints it: its project (the directory the sheet
/// sits in), id, state and weight by the one rule every rollup uses ([`crate::projects::size_weight`]).
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Weighed {
    pub project: String,
    pub id: String,
    /// `open` (started or not), `done`, or `dropped` (closed undelivered: [`md::is_dropped`]).
    pub state: &'static str,
    pub weight: u32,
}

/// Where one `git grep` line of a project's sheet or a version note it rolled rows into sits,
/// `[<rev>:]<dir>/<project>/[agent/]README.md:<line>` or `.../[agent/]versions/<v>.md:<line>`:
/// the project dir (rev included), the lane of the file, and the rest from `README.md:` or
/// `versions/` on. The path ends at the first such suffix, so `/README.md:` or `/versions/` in
/// the row text does not move it; an `agent` dir right before it is the agent sheet's unless it
/// is the project dir itself (`projects/current/agent`).
fn place(entry: &str) -> Option<(&str, Lane, &str)> {
    let at = ["/README.md:", "/versions/"]
        .iter()
        .filter_map(|s| entry.find(s))
        .min()?;
    let (dir, file) = match entry[..at]
        .strip_suffix("/agent")
        .filter(|d| !d.ends_with("/projects/current"))
    {
        Some(dir) => (dir, Lane::Agent),
        None => (&entry[..at], Lane::Human),
    };
    Some((dir, file, &entry[at + 1..]))
}

/// The project dirs of `input` (lines as [`weigh`] takes them) on one sheet, as
/// [`crate::agent_sheet::one_sheet`] reads a project: its sheet carries the
/// [`crate::agent_sheet::ONE_SHEET`] line (the grep must match it too) and no agent sheet row is
/// in the input.
pub fn one_sheet_dirs(input: &str) -> HashSet<&str> {
    let (mut marked, mut two) = (HashSet::new(), HashSet::new());
    for (dir, file, rest) in input.lines().filter_map(place) {
        match (file, rest.strip_prefix("README.md:")) {
            (Lane::Human, Some(l)) if l.trim() == crate::agent_sheet::ONE_SHEET => {
                marked.insert(dir);
            }
            (Lane::Agent, Some(_)) => {
                two.insert(dir);
            }
            _ => {}
        }
    }
    marked.retain(|d| !two.contains(d));
    marked
}

/// One line as [`place`] reads it, as a [`Weighed`] when the row is the agent's by the lane rule
/// `notes board --json` reads ([`crate::agent_sheet::row_lane`]): the file's lane, or on a
/// project in `one` (from [`one_sheet_dirs`]) its `#owner/`, so a row the one-sheet move carried
/// into `README.md` stays on the agent board. None for a line that is not a row with an id, or the
/// human's. A version note's rows carry no checkbox and are all closed, so a row done and rolled
/// off in one day still reads done.
pub fn weigh(entry: &str, one: &HashSet<&str>) -> Option<Weighed> {
    let (dir, file, rest) = place(entry)?;
    let (closed, line) = if let Some(line) = rest.strip_prefix("README.md:") {
        if !md::is_task(line) {
            return None;
        }
        (md::is_checked(line), line)
    } else {
        let (file, line) = rest.strip_prefix("versions/")?.split_once(':')?;
        if file.contains('/') || !file.ends_with(".md") || !line.trim_start().starts_with("- ") {
            return None;
        }
        (true, line)
    };
    if crate::agent_sheet::row_lane(line, file, one.contains(dir)) != Lane::Agent {
        return None;
    }
    let project = dir.rsplit(['/', ':']).next()?.to_string();
    let state = match (closed, md::is_dropped(line)) {
        (false, _) => "open",
        (true, false) => "done",
        (true, true) => "dropped",
    };
    Some(Weighed {
        project,
        id: md::row_id(line)?,
        state,
        weight: crate::projects::size_weight(line),
    })
}

/// `notes board --weigh`: `git grep` lines of project sheets on stdin (any commit, so a reader of
/// the notes history weighs rows as notes does), one [`Weighed`] JSON object per agent row on stdout.
pub fn print_weigh(input: &str) -> Result<()> {
    let one = one_sheet_dirs(input);
    for w in input.lines().filter_map(|l| weigh(l, &one)) {
        println!("{}", serde_json::to_string(&w)?);
    }
    Ok(())
}

/// `notes board --version vX.Y.Z [--project N]... [--json]` - print every row aimed at that
/// release, across every profile and both lanes: open rows first, then closed ones with their
/// PRs. With `--json`, the same rows as `{version, projects: [VersionProject]}`, the feed the
/// hub's version page reads (hub-core `version_page`).
///
/// READ-ONLY, like `--agent`: a release is a filter over the one list, so this is a view of the
/// sheets and the frozen notes, never a store. It shows what `notes projects --release` would
/// gate on (the open rows) and freeze (the closed ones). Exits 0 with no rows.
pub fn print_version(version: &str, projects: &[String], json: bool) -> Result<i32> {
    let want = crate::projects::parse_version(version.trim())
        .ok_or_else(|| anyhow::anyhow!("--version wants vX.Y.Z, got '{version}'"))?;
    let ver = crate::projects::fmt_version(want);
    let wanted: Vec<String> = projects.iter().map(|p| p.to_lowercase()).collect();
    let mut feed: Vec<VersionProject> = Vec::new();
    let mut out = String::new();
    let (mut n_open, mut n_closed) = (0, 0);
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
            if json {
                feed.extend(VersionProject::of(&proj, dir, want));
                continue;
            }
            let (open, closed) = release_view(dir, want);
            if open.is_empty() && closed.is_empty() {
                continue;
            }
            n_open += open.len();
            n_closed += closed.len();
            out.push_str(&format!(
                "\n## {name}/{proj} - {} open, {} closed\n",
                open.len(),
                closed.len()
            ));
            for (lane, l) in open.iter().chain(&closed) {
                out.push_str(&release_line(*lane, l));
                out.push('\n');
            }
        }
    }
    if json {
        println!(
            "{}",
            serde_json::json!({ "version": ver, "projects": feed })
        );
        return Ok(0);
    }
    println!("# {ver} - {n_open} open, {n_closed} closed");
    if out.is_empty() {
        println!("\n_(no row is aimed at {ver})_");
    } else {
        print!("{out}");
    }
    Ok(0)
}
