//! `wt`'s picker: the repos it lists, their linked worktrees, one row each and the preview pane.
//! Ported from worktree-rows.sh's wt_scan_repos, wt_worktrees_of, wt_row, cmd_list and cmd_preview
//! (P7c, ar-12271). A row is `path TAB name TAB branch TAB state TAB label`: the label is last so
//! `--with-nth` can hide the rest, and the state is one word the tests assert on.

use super::merged::{self, Scan};
use super::repo::{self, Masks};
use super::state;
use agent_core::forge::remote::main_checkout;
use std::path::Path;

/// The worktree root: `WT_ROOT`, else `$HOME/.worktrees` (the rule `agent-core project wt-root` answers).
pub(crate) fn root() -> String {
    fleet_base::env_set("WT_ROOT")
        .unwrap_or_else(|| format!("{}/.worktrees", fleet_base::var("HOME")))
}

/// Every main repo worth listing, one path each, sorted and unique: the main checkout of each
/// directory under the root, and of each path the project map registers.
pub fn scan_repos(root: &str, map: &Path) -> Vec<String> {
    let mut dirs: Vec<String> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().to_string_lossy().into_owned())
        .collect();
    dirs.extend(
        project_map::Registry::from_path(map)
            .map(|r| r.checkout_paths())
            .unwrap_or_default(),
    );
    let mut mains: Vec<String> = dirs
        .into_iter()
        .filter(|d| Path::new(d).is_dir())
        .filter_map(|d| main_checkout(&d))
        .map(|m| m.to_string_lossy().into_owned())
        .collect();
    mains.sort();
    mains.dedup();
    mains
}

/// The repos `wt` lists, by its own root and project map (`WT_PROJECT_MAP`, else the registry's path).
pub fn scan_repos_env() -> Vec<String> {
    let map = fleet_base::env_set("WT_PROJECT_MAP").map_or_else(fleet_store::map_path, Into::into);
    scan_repos(&root(), &map)
}

/// `(path, branch)` of every LINKED worktree of `main`. The main is the first record, skipped by
/// position: in a submodule git names it by its .git/modules dir, which matches no checkout path.
pub fn worktrees_of(main: &str) -> Vec<(String, String)> {
    let Some(out) = agent_core::forge::remote::git(main, &["worktree", "list", "--porcelain"])
    else {
        return Vec::new();
    };
    let mut rows = Vec::new();
    for (i, rec) in out.split("\n\n").enumerate() {
        let (mut path, mut branch) = ("", String::new());
        for l in rec.lines() {
            if let Some(p) = l.strip_prefix("worktree ") {
                path = p;
            } else if let Some(b) = l.strip_prefix("branch ") {
                branch = b.strip_prefix("refs/heads/").unwrap_or(b).to_string();
            } else if l == "detached" {
                branch = "(detached)".into();
            }
        }
        if i > 0 && !path.is_empty() {
            rows.push((path.to_string(), branch));
        }
    }
    rows
}

/// Whether a colour is wanted: the panel palette's own switch (`PANEL_NO_COLOR`, else `NO_COLOR`).
fn colour() -> bool {
    fleet_base::env_set("PANEL_NO_COLOR")
        .or_else(|| fleet_base::env_set("NO_COLOR"))
        .is_none()
}

/// The panel palette (panel-palette.sh): SGR codes in ANSI 0-7 and 90 only, so a theme swap recolours them.
pub(super) struct Palette {
    pub(super) off: &'static str,
    pub(super) dim: &'static str,
    cyan: &'static str,
    pub(super) green: &'static str,
    yellow: &'static str,
    pub(super) red: &'static str,
    head: &'static str,
}

impl Palette {
    pub(super) fn get() -> Palette {
        if colour() {
            Palette {
                off: "\x1b[0m",
                dim: "\x1b[90m",
                cyan: "\x1b[36m",
                green: "\x1b[1;32m",
                yellow: "\x1b[1;33m",
                red: "\x1b[1;31m",
                head: "\x1b[1;37m",
            }
        } else {
            Palette {
                off: "",
                dim: "",
                cyan: "",
                green: "",
                yellow: "",
                red: "",
                head: "",
            }
        }
    }
}

/// One row of `path`'s tree on `base`. `live` is the names of the live sessions.
pub fn row(path: &str, branch: &str, base: &str, live: &[String], scan: &Scan) -> String {
    let p = Palette::get();
    let name = path.rsplit('/').next().unwrap_or(path);
    // A gone directory has no status to fail; it reads as not landed.
    let dirty = if Path::new(path).is_dir() {
        repo::dirty_count(path, &Masks::default())
    } else {
        Ok(0)
    };
    let (state, mut glyph, mut note) = match dirty {
        Err(e) => ("dirty", ("!", p.red), format!("git status fails: {e}")),
        Ok(n) if n > 0 => ("dirty", ("!", p.red), format!("{n} uncommitted")),
        Ok(_) if !merged::landed(path, base, scan) => {
            ("unlanded", ("·", p.dim), "not landed".into())
        }
        Ok(_) => ("reapable", ("✓", p.green), "reapable".into()),
    };
    // A live session is the loudest fact about a worktree you are choosing between, so it wins the
    // glyph, not the state, which is about whether the work is safe to throw away.
    if live.iter().any(|s| s == name) {
        glyph = ("~", p.yellow);
        note.push_str(", session live");
    }
    format!(
        "{path}\t{name}\t{branch}\t{state}\t{}{}{} {name:<28} {}{branch}{}  {}{note}{}",
        glyph.1, glyph.0, p.off, p.cyan, p.off, p.dim, p.off
    )
}

/// Every row `wt --list` shows.
pub fn list() -> Vec<String> {
    let live = state::live_sessions();
    let scan = Scan::from_env();
    let mut out = Vec::new();
    for main in scan_repos_env() {
        let Some(base) = repo::default_branch(&main).and_then(|d| repo::base_ref(&main, &d)) else {
            continue;
        };
        for (path, branch) in worktrees_of(&main) {
            out.push(row(&path, &branch, &base, &live, &scan));
        }
    }
    out
}

/// The preview pane of `path`: its branch, whether reap would take it, its status and commits.
pub fn preview(path: &str) -> Vec<String> {
    let p = Palette::get();
    let head = |t: &str| format!("{}── {t} ──{}", p.head, p.off);
    let name = path.rsplit('/').next().unwrap_or(path);
    let mut out = vec![
        head(name),
        format!("{}{path}{}", p.dim, p.off),
        String::new(),
    ];
    if !Path::new(path).is_dir() {
        out.push(format!("{}  directory is gone{}", p.dim, p.off));
        return out;
    }
    let branch =
        agent_core::forge::remote::git(path, &["branch", "--show-current"]).unwrap_or_default();
    out.push(format!("{}branch{}  {branch}", p.dim, p.off));
    out.push(match state::reap_reason(path) {
        None => format!("{}reap{}    {}eligible{}", p.dim, p.off, p.green, p.off),
        Some(r) => format!("{}reap{}    {}held: {r}{}", p.dim, p.off, p.yellow, p.off),
    });
    out.extend([String::new(), head("status")]);
    out.extend(
        agent_core::forge::remote::git(path, &["status", "--short"])
            .unwrap_or_default()
            .lines()
            .take(20)
            .map(str::to_string),
    );
    out.extend([String::new(), head("commits")]);
    out.extend(
        agent_core::forge::remote::git(path, &["log", "--oneline", "-8"])
            .unwrap_or_default()
            .lines()
            .map(str::to_string),
    );
    out
}
