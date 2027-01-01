//! What a pass builds at a rev: the built binary path of each Rust tool, once (`targets`), grouped by the crate
//! that builds them (`crates`), and the two homes that add to it (`notes-live`, `unlinked-tools`).
//!
//! targets <checkout> <rev> [staged|after]: each crate link <rev> tracks (agent-queue) first, since it dangles until
//! its crate is built and the build budget is shared, then a link in ~/.local/bin into <checkout>/.local/src/target/
//! release/<bin> (one still into a workspace member's old target lists the workspace path), then notes when
//! notes-live finds its published copy. With a class, only its tools. Staged: a tool bash is pinned to, so it is built
//! before the fast-forward and installed right after it, under the pass lock and its budget: one a link <rev> tracks
//! points into (the fleet fronts, whose --version refuses a bash they were not built against, ar-9873), notes
//! (ar-10323) and each tool whose bash entry <rev> deletes, linked or not. After: every other crate, built once the
//! pass lets the lock go, since under it a fleet change rebuilt hub-core, hub-tui and agent-web past the budget on
//! ctl-hel1 every pass, and the next pass started the cut build over (ar-10369). After also takes a tracked link's
//! tool with no binary here at all: another tool or a hand pull may bring its link. With DOTFILES_AUTOPULL_BUILD_NAMES
//! (--build), only the tools it names, of the tracked links and the installer's list.

use super::plan::{gone_list, installer_list};
use super::{print_lines, usage};
use crate::deploy::{phys_dir, stow};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// ~/.local/bin, where build_local_rust_tools links each tool.
fn bin_dir() -> PathBuf {
    crate::env_set("DOTFILES_AUTOPULL_BIN").map_or_else(
        || PathBuf::from(fleet_base::var("HOME")).join(".local/bin"),
        PathBuf::from,
    )
}

fn build_names() -> Vec<String> {
    crate::env_set("DOTFILES_AUTOPULL_BUILD_NAMES")
        .map(|v| v.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default()
}

fn notes_target(checkout: &str) -> String {
    format!("{checkout}/.local/src/target/release/notes")
}

/// The published copy ~/.local/bin/notes links (~/.local/lib/notes/notes, notes-bootstrap's install), so a branch build in
/// the checkout never redeploys it; None when the link is absent or points into the checkout's own builds.
pub(super) fn notes_live(checkout: &str) -> Option<String> {
    let link = bin_dir().join("notes");
    if !crate::deploy::is_link(&link) {
        return None;
    }
    let live = resolve_link(&link)?.to_string_lossy().into_owned();
    let phys = phys_dir(checkout)?;
    let own = format!("{phys}/.local/src/");
    let inside = live.strip_prefix(&own).is_some_and(|rest| {
        rest.starts_with("target/release/") || rest.contains("/target/release/")
    });
    (!live.is_empty() && !inside).then_some(live)
}

/// `readlink -f` of a link: the canonical path, kept when only the last component is missing (a published copy deleted
/// or half-replaced), so the pass still rebuilds and restores it.
fn resolve_link(link: &Path) -> Option<PathBuf> {
    if let Ok(p) = std::fs::canonicalize(link) {
        return Some(p);
    }
    let target = std::fs::read_link(link).ok()?;
    let full = if target.is_absolute() {
        target
    } else {
        link.parent()?.join(target)
    };
    Some(
        std::fs::canonicalize(full.parent()?)
            .ok()?
            .join(full.file_name()?),
    )
}

/// The installer's tools with nothing at ~/.local/bin/<name> here, but agent-web: only the holder serves it and the
/// fleet-worker play installs it, so a home without it builds none. The after round builds each, and
/// `agent-core autopull relink` links it once built: #6321 added kblab to that list, and with no link nothing built it on
/// any home, so every lease home read not ready (ar-10550).
pub(super) fn unlinked(checkout: &str) -> Vec<(String, String)> {
    let dir = bin_dir();
    installer_list(checkout)
        .into_iter()
        .filter(|(n, _)| n != "agent-web" && std::fs::symlink_metadata(dir.join(n)).is_err())
        .collect()
}

/// The `targets` lines: dedupe, the names filter and the class, as the pass's awk did.
fn select(lines: Vec<String>, staged: &[String], names: &[String], class: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    lines
        .into_iter()
        .filter(|l| seen.insert(l.clone()))
        .filter(|l| names.is_empty() || names.iter().any(|n| l.rsplit('/').next() == Some(n)))
        .filter(|l| class.is_empty() || staged.contains(l) == (class == "staged"))
        .collect()
}

/// Where a link into a workspace member's old target builds now: the workspace's one target, when a member still
/// declares the bin; nothing otherwise.
fn moved(checkout: &str, target: &str) -> Option<String> {
    let bin = target.rsplit('/').next()?;
    stow::bin_crate(checkout, bin)?;
    Some(format!("{checkout}/.local/src/target/release/{bin}"))
}

pub(super) fn targets(checkout: &str, rev: &str, class: &str) -> Vec<String> {
    let tracked: Vec<String> = stow::crate_links_at(Path::new(checkout), rev)
        .into_iter()
        .map(|(_, p)| p.display().to_string())
        .collect();
    let gone = gone_list(checkout, rev);
    let names = build_names();
    let mut staged = vec![notes_target(checkout)];
    staged.extend(gone.iter().cloned());
    staged.extend(
        tracked
            .iter()
            .filter(|t| class != "after" || Path::new(t).exists())
            .cloned(),
    );
    let mut lines: Vec<String> = tracked.into_iter().chain(gone).collect();
    if !names.is_empty() {
        lines.extend(installer_list(checkout).into_iter().map(|(_, p)| p));
        return select(lines, &staged, &names, class);
    }
    let (release, members) = (
        format!("{checkout}/.local/src/target/release/"),
        format!("{checkout}/.local/src/"),
    );
    let mut links: Vec<PathBuf> = std::fs::read_dir(bin_dir())
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    links.sort();
    for link in links.iter().filter(|l| crate::deploy::is_link(l)) {
        let Ok(t) = std::fs::read_link(link) else {
            continue;
        };
        let t = t.to_string_lossy().into_owned();
        if t.starts_with(&release) {
            lines.push(t);
        } else if t
            .strip_prefix(&members)
            .is_some_and(|r| r.contains("/target/release/"))
        {
            lines.extend(moved(checkout, &t));
        }
    }
    if notes_live(checkout).is_some() {
        lines.push(notes_target(checkout));
    }
    lines.extend(unlinked(checkout).into_iter().map(|(_, p)| p));
    select(lines, &staged, &names, class)
}

/// `(root, bins, member)` per crate of `targets`, in first-seen order: the dir a build runs in (the target's dir above
/// `/target/release/`), the bins it builds, and for the workspace the member dir at `rev` that declares them (empty for a
/// crate outside it).
pub(super) fn crates(checkout: &str, rev: &str, class: &str) -> Vec<(String, String, String)> {
    let workspace = format!("{checkout}/.local/src");
    let mut order: Vec<(String, String)> = Vec::new();
    let mut bins: Vec<Vec<String>> = Vec::new();
    for t in targets(checkout, rev, class) {
        let root = t
            .rfind("/target/release/")
            .map_or(t.as_str(), |i| &t[..i])
            .to_string();
        let bin = t.rsplit('/').next().unwrap_or_default().to_string();
        let member = if root == workspace {
            stow::bin_crate_at(checkout, &bin, Some(rev)).unwrap_or_default()
        } else {
            String::new()
        };
        match order
            .iter()
            .position(|k| *k == (root.clone(), member.clone()))
        {
            Some(i) => bins[i].push(bin),
            None => {
                order.push((root, member));
                bins.push(vec![bin]);
            }
        }
    }
    order
        .into_iter()
        .zip(bins)
        .map(|((root, member), b)| (root, b.join(" "), member))
        .collect()
}

pub(super) fn run(verb: &str, a: &[&str]) -> i32 {
    match (verb, a) {
        ("targets", [c, r]) => print_lines(targets(c, r, "")),
        ("targets", [c, r, class]) => print_lines(targets(c, r, class)),
        ("crates", [c, r]) => print_crates(c, r, ""),
        ("crates", [c, r, class]) => print_crates(c, r, class),
        ("notes-live", [c]) => notes_live(c).map_or(1, |l| print_lines([l])),
        ("live-paths", [c]) => print_lines(live_paths(c, &super::stdin_text())),
        ("unlinked-tools", [c]) => print_lines(unlinked(c).into_iter().map(|(n, p)| format!("{n}\t{p}"))),
        _ => usage(&format!("bins {verb}: targets|crates <checkout> <rev> [class], notes-live|unlinked-tools|live-paths <checkout>")),
    }
}

/// `autopull restart`'s lines for the binary paths in `text`: notes goes with the published copy it runs, a tab apart.
fn live_paths(checkout: &str, text: &str) -> Vec<String> {
    let notes = notes_target(checkout);
    text.lines()
        .filter(|l| !l.is_empty())
        .map(|l| match notes_live(checkout).filter(|_| l == notes) {
            Some(live) => format!("{l}\t{live}"),
            None => l.to_string(),
        })
        .collect()
}

fn print_crates(checkout: &str, rev: &str, class: &str) -> i32 {
    print_lines(
        crates(checkout, rev, class)
            .into_iter()
            .map(|(r, b, m)| format!("{r}\t{b}\t{m}")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &[&str]) -> Vec<String> {
        s.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn select_dedupes_and_splits_by_class() {
        let lines = v(&["/r/a", "/r/b", "/r/a", "/r/c"]);
        let staged = v(&["/r/a", "/r/c"]);
        assert_eq!(
            select(lines.clone(), &staged, &[], ""),
            ["/r/a", "/r/b", "/r/c"]
        );
        assert_eq!(
            select(lines.clone(), &staged, &[], "staged"),
            ["/r/a", "/r/c"]
        );
        assert_eq!(select(lines.clone(), &staged, &[], "after"), ["/r/b"]);
        assert_eq!(select(lines, &staged, &v(&["b", "c"]), "staged"), ["/r/c"]);
    }

    #[test]
    fn resolve_link_keeps_a_missing_last_component() {
        let d = std::env::temp_dir().join(format!("resolve-link-{}", std::process::id()));
        std::fs::create_dir_all(d.join("lib")).unwrap();
        let link = d.join("notes");
        std::os::unix::fs::symlink("lib/notes", &link).unwrap();
        let want = std::fs::canonicalize(d.join("lib")).unwrap().join("notes");
        assert_eq!(resolve_link(&link), Some(want));
        std::fs::remove_dir_all(&d).unwrap();
    }
}
