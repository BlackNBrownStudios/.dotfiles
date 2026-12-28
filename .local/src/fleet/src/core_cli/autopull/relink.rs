//! `relink`: the home links of what the after round built. A tool the installer builds with no link
//! is linked once built, each link into a workspace member's old target moves to the workspace's build,
//! and those old targets go once nothing points into them.

use std::path::{Path, PathBuf};

use super::{crates, entries, Ctx};

/// `input` is the bash's unlinked_tools: "<name><TAB><built path>" per installer tool with nothing at
/// ~/.local/bin/<name>.
pub(super) fn run(c: &Ctx, input: &str) {
    link_unlinked(c, input);
    relink_moved(c);
    prune_member_targets(c);
}

/// One line per tool it linked into ~/.local/bin, as build_local_rust_tools links it, or could not;
/// one with no built binary yet (a failed or cut build) waits for a later pass. #6321 added kblab to
/// the installer's list, and with no link nothing built it on any home (ar-10550).
fn link_unlinked(c: &Ctx, input: &str) {
    for line in input.lines() {
        let Some((name, target)) = line.split_once('\t') else {
            continue;
        };
        if name.is_empty() || !agent_core::paths::executable(Path::new(target)) {
            continue;
        }
        let ok = std::fs::create_dir_all(&c.bin_dir).is_ok()
            && std::os::unix::fs::symlink(target, c.bin_dir.join(name)).is_ok();
        if ok {
            c.announce(&format!(
                "~: linked {name} into ~/.local/bin, a tool the installer builds (local_rust_tools)"
            ));
        } else {
            c.announce(&format!(
                "~: {name} is built but could not be linked into ~/.local/bin"
            ));
        }
    }
}

/// The links in ~/.local/bin: (link, its raw target text).
fn home_links(c: &Ctx) -> Vec<(PathBuf, String)> {
    entries(&c.bin_dir, false)
        .into_iter()
        .filter_map(|l| {
            let t = std::fs::read_link(&l).ok()?;
            Some((l, t.to_string_lossy().into_owned()))
        })
        .collect()
}

/// Point `link` at `target`, replacing it in one rename so no read finds it missing.
fn relink(link: &Path, target: &str) -> std::io::Result<()> {
    let name = link
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = link.with_file_name(format!(".{name}.relink-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    std::os::unix::fs::symlink(target, &tmp)?;
    std::fs::rename(&tmp, link).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// One line per link in ~/.local/bin it moved from a workspace member's old target to the
/// workspace's built binary (moved_target), once that binary is in place.
fn relink_moved(c: &Ctx) {
    let public = c.public.to_string_lossy().into_owned();
    for (link, target) in home_links(c) {
        if target.starts_with(&format!("{public}/.local/src/target/"))
            || !crates::in_member_target(&public, &target)
        {
            continue;
        }
        let Some(new) = crates::moved_target(&c.public, &target) else {
            continue;
        };
        if new == target || !agent_core::paths::executable(Path::new(&new)) {
            continue;
        }
        let name = link
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if relink(&link, &new).is_ok() {
            c.announce(&format!(
                "~: {name} now runs the workspace build (.local/src/target/release)"
            ));
        } else {
            c.announce(&format!(
                "~: {name} could not be moved to the workspace build, it stays on {}",
                c.tilde(Path::new(&target))
            ));
        }
    }
}

/// One line per workspace member's own target/ it deleted from the public checkout and from both
/// build trees' caches (staged and after): build output from before the one workspace (ar-10965), 52
/// GB across 8 crates on the workstation. A checkout's is deleted only once every tracked link's build
/// is in place and no link, tracked or in ~/.local/bin, points into it, so no command loses its binary.
fn prune_member_targets(c: &Ctx) {
    let mut used = Vec::new();
    for (_, t) in crates::crate_links(&c.public) {
        if !agent_core::paths::executable(&t) {
            return;
        }
        used.push(t.to_string_lossy().into_owned());
    }
    used.extend(home_links(c).into_iter().map(|(_, t)| t));
    for dir in entries(&c.public.join(".local/src"), false) {
        if !dir.join("Cargo.toml").is_file() {
            continue;
        }
        let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let doomed = [
            dir.join("target"),
            c.build_dir.join("target/.local/src").join(&name),
            c.build_dir.join("after/target/.local/src").join(&name),
        ];
        if !doomed.iter().any(|d| d.is_dir()) || !crates::ws_member(&c.public, &name) {
            continue;
        }
        let inside = format!("{}/target/", dir.display());
        if used.iter().any(|u| u.starts_with(&inside)) {
            continue;
        }
        let gone = doomed
            .iter()
            .all(|d| !d.exists() || std::fs::remove_dir_all(d).is_ok());
        if gone {
            c.announce(&format!(
                "~: deleted {name}'s own target/, built output from before the one Cargo workspace"
            ));
        }
    }
}
