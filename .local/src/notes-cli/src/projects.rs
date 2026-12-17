//! `notes projects` — the indexed projects that back the daily note's `## Current
//! Projects` block, exposed for a picker. No arg lists every project as
//! `name<TAB>summary-path<TAB>status`; `<name>` lists that project's note files as
//! `path<TAB>label` (summary first) for a drill-down.
//!
//! Read-only and on-demand, exactly like `notes tags`: nothing is written and there
//! is no index file to go stale. Discovery mirrors `notes today`'s precedence — the
//! project index `## Current` lane, else the `projects` dir scan (`daily`).

use crate::config::{self, Profile, ProjectType};
use crate::daily;
use crate::md;
use crate::project_tasks;
use crate::sheet::{self, V};
use agent_core::cli::Logger;
use anyhow::{bail, Result};
use project_map::Registry;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

mod fields;
pub use fields::*;

mod shape;
pub use shape::*;

mod versions;
pub use versions::*;

mod release;
pub use release::*;

mod renumber;
use renumber::*;

mod layout;
pub use layout::*;

mod stats;
pub use stats::*;

/// `(name, summary_path)` for every indexed project, mirroring `notes today`'s
/// precedence: the project index `## Current` lane, else the `projects` dir scan.
fn indexed(p: &Profile) -> Vec<(String, PathBuf)> {
    match from_index(p) {
        Some(list) if !list.is_empty() => list,
        _ => daily::discover_project_dirs(p),
    }
}

/// Parse the `## Current` lane of the project index into `(name, summary_path)` pairs.
/// Each entry is a wikilink `[[<target>|<name>]]` (alias optional) with a vault-root-
/// relative `<target>`, so the path is `root/<target>.md`. Blank / placeholder lines
/// are skipped. `None` when the index is unset/absent or the lane has no entries.
fn from_index(p: &Profile) -> Option<Vec<(String, PathBuf)>> {
    let content = fs::read_to_string(p.project_index.as_ref()?).ok()?;
    Some(current_lane(p, &content)).filter(|l| !l.is_empty())
}

/// The wikilinked entries of `content`'s `## Current` lane, the ones [`from_index`] lists.
fn current_lane(p: &Profile, content: &str) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for l in md::section_lines(content, "Current").unwrap_or_default() {
        let t = l.trim();
        if t.is_empty() || t == "-" || (t.starts_with('_') && t.ends_with('_')) {
            continue;
        }
        if let Some((target, name)) = parse_wikilink(t) {
            let mut path = p.root.join(&target);
            if path.extension().is_none() {
                path.set_extension("md");
            }
            out.push((name, path));
        }
    }
    out
}

/// Extract `(target, name)` from a line containing `[[target|name]]` (or bare
/// `[[target]]`). Without an explicit alias the name is the target's last path
/// segment — and when that segment is the generic `summary`, its parent dir instead
/// (so `[[…/myapp/summary]]` still names the project `myapp`).
fn parse_wikilink(line: &str) -> Option<(String, String)> {
    let start = line.find("[[")? + 2;
    let end = line[start..].find("]]")? + start;
    let inner = &line[start..end];
    let (target, name) = match inner.split_once('|') {
        Some((t, n)) => (t.trim().to_string(), n.trim().to_string()),
        None => {
            let t = inner.trim().trim_end_matches(".md").to_string();
            let segs: Vec<&str> = t.split('/').filter(|s| !s.is_empty()).collect();
            let name = match segs.as_slice() {
                [.., parent, "summary"] => parent.to_string(),
                [.., last] => last.to_string(),
                [] => t.clone(),
            };
            (t, name)
        }
    };
    Some((target, name))
}

/// `notes projects` — print `"<name>\t<summary-path>\t<status>\t<version>"` per indexed
/// project. `<status>` is the agent-written note in the summary's `STATUS:START`/`STATUS:END`
/// block (empty when unwritten); `<version>` is the sheet's `Version:` line, else the highest
/// version note (empty when neither).
pub fn list(p: &Profile) -> Result<()> {
    for (name, summary) in indexed(p) {
        let status = fs::read_to_string(&summary)
            .ok()
            .and_then(|c| status_line(&c))
            .unwrap_or_default();
        let version = summary.parent().map(version_str).unwrap_or_default();
        println!("{}\t{}\t{}\t{}", name, summary.display(), status, version);
    }
    Ok(())
}

/// The project's OPEN version as a display string (`"v0.0.1"`), or "" when it has none.
/// `dir` is the project directory (the summary's parent).
///
/// Open, not shipped — the cockpit puts this beside the project name, and what belongs
/// there is the batch in flight. A sheet-model project has always shown that (its
/// `Version:` line names the open version while `versions/` holds the frozen ones); a
/// legacy changelog-only project used to show its last RELEASE in the same slot, so one
/// column meant two different things depending on which model a project happened to be on.
fn version_str(dir: &Path) -> String {
    open_version(dir).map(fmt_version).unwrap_or_default()
}

/// The agents' half of a project: `<project>/agent/`.
///
/// ONE name for it, so no caller spells the directory itself. Named `agent` rather than `ai`
/// because it holds the agents' WORK, not a category of technology, and because everything
/// under it mirrors the human's side of the project one level down: a live sheet at
/// `agent/README.md`, frozen versions in `agent/versions/`.
pub fn agent_dir(dir: &Path) -> PathBuf {
    dir.join("agent")
}

/// A project's frozen agent note for `ver`: `<project>/agent/versions/<vX.Y.Z>.md`.
///
/// ONE resolver, so no writer guesses the path. The agents' evidence for a version used to
/// live only on the runtime axis (`~/.agent/plans/<app>/wave-<ver>-report.md`), where the
/// human never sees it and where it is eventually archived; this puts it in the lab dir
/// beside the frozen version note it belongs to. Version-named, so a release moves nothing.
///
/// Under `agent/versions/` rather than flat, because the live agent sheet moves in beside
/// it next: a dir mixing one live file with N frozen ones can only tell them apart by
/// parsing names. The human's side is already `README.md` beside `versions/`; this is that
/// shape, not a second convention.
pub(crate) fn agent_note_path(dir: &Path, ver: &str) -> PathBuf {
    agent_dir(dir).join("versions").join(format!("{ver}.md"))
}

/// The agent note for `ver`, created (with its `## Notes` log) if absent.
pub(crate) fn ensure_agent_note(dir: &Path, project: &str, ver: &str) -> Result<PathBuf> {
    let path = agent_note_path(dir, ver);
    if path.exists() {
        return Ok(path);
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        &path,
        format!(
            "# {project} {ver} - agent notes\n\n\
             What the agents did for this version. The human's task list is the sheet \
             (`README.md`), and each closed row carries its own proof; this is the working \
             log underneath it.\n\n\
             ## Notes\n"
        ),
    )?;
    Ok(path)
}

/// `notes projects --agent-note <name> [--version vX.Y.Z]` - print the path to a version's
/// agent note, creating it if absent. The seam every other writer goes through instead of building the path themselves.
pub fn show_agent_note(p: &Profile, name: &str, version: Option<&str>) -> Result<()> {
    let dir = project_dir(p, name)?;
    let ver = match version {
        Some(v) => {
            let parsed = parse_version(v.trim())
                .ok_or_else(|| anyhow::anyhow!("not a version: '{v}' (want vX.Y.Z)"))?;
            fmt_version(parsed)
        }
        None => fmt_version(open_version(&dir).unwrap_or((0, 0, 1))),
    };
    let path = ensure_agent_note(&dir, name, &ver)?;
    println!("{}", path.display());
    Ok(())
}

/// `notes projects --archived` — list archived projects in the same
/// `name<TAB>summary<TAB>status` shape as `list`, so a picker can restore from it.
pub fn list_archived(p: &Profile) -> Result<()> {
    let Some(root) = archived_dir(p) else {
        return Ok(());
    };
    let Ok(entries) = fs::read_dir(&root) else {
        return Ok(());
    };
    let mut names: Vec<(String, PathBuf)> = Vec::new();
    for e in entries.flatten() {
        let dir = e.path();
        if !dir.is_dir() {
            continue;
        }
        let summary = dir.join("summary.md");
        if summary.exists() {
            let name = dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_string();
            if !name.is_empty() && !name.starts_with('_') {
                names.push((name, summary));
            }
        }
    }
    names.sort();
    for (name, summary) in names {
        let status = fs::read_to_string(&summary)
            .ok()
            .and_then(|c| status_line(&c))
            .unwrap_or_default();
        let version = summary.parent().map(version_str).unwrap_or_default();
        println!("{}\t{}\t{}\t{}", name, summary.display(), status, version);
    }
    Ok(())
}

/// Collect a project's note files: top-level `.md` files (label = file stem) plus one
/// level into a `changelog/` dir (label = `changelog/<stem>`).
fn collect_project_files(dir: &Path, out: &mut Vec<(PathBuf, String)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            // The version record lives in these. `changelog/` is the pre-consolidation
            // location, listed while any project still has one; without `versions/` and
            // `agent/` here the browser shows a project's whole version history as empty.
            //
            // `agent/` gets a second level because its frozen notes sit in
            // `agent/versions/`, mirroring the human's side. Everything else is flat.
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            match name {
                "versions" | "changelog" | "sprints" => collect_md(&path, name, out),
                "agent" => {
                    collect_md(&path, name, out);
                    collect_md(&path.join("versions"), "agent/versions", out);
                }
                _ => {}
            }
        } else if path.extension().and_then(|x| x.to_str()) == Some("md") {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            out.push((path, stem));
        }
    }
}

/// Every `.md` directly in `dir`, labelled `<prefix>/<stem>`. A missing dir is no files,
/// not an error: most projects have neither `changelog/` nor a frozen agent note yet.
fn collect_md(dir: &Path, prefix: &str, out: &mut Vec<(PathBuf, String)>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("md") {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            out.push((p.clone(), format!("{prefix}/{stem}")));
        }
    }
}

#[cfg(test)]
mod roll_tests;

#[cfg(test)]
mod stage_tag_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod move_layout_tests;

#[cfg(test)]
mod stats_tests;

#[cfg(test)]
mod shape_tests;
