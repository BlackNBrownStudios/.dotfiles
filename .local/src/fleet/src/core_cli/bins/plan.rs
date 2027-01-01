//! What a checkout builds: its crate links, the tools a head deletes the bash entry of, the member a bin
//! lives in, and the installer's list. The link and member rules are `deploy/stow.rs`'s.

use super::{print_lines, stdin_text, usage};
use crate::deploy::{git, stow};
use std::path::Path;

pub(super) fn crate_links(a: &[&str]) -> i32 {
    let links = match a {
        [checkout] => stow::crate_links(Path::new(checkout)),
        [checkout, rev] => stow::crate_links_at(Path::new(checkout), rev),
        _ => return usage("bins crate-links <checkout> [<rev>]"),
    };
    print_lines(
        links
            .into_iter()
            .map(|(n, p)| format!("{n}\t{}", p.display())),
    )
}

/// The built binary of each tool whose bash entry (`.local/src/<tool>/<tool>`) `rev` deletes, when a
/// workspace member at `rev` still builds it. The old binary is a front that needs that entry and exits 78
/// once a fast-forward deletes it, so the pass stages its native build first (ar-11572).
pub(super) fn gone_list(checkout: &str, rev: &str) -> Vec<String> {
    let Some(out) = git(
        checkout,
        &[
            "diff",
            "--name-only",
            "--no-renames",
            "--diff-filter=D",
            "HEAD",
            rev,
            "--",
            ".local/src",
        ],
    ) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|path| {
            let t = path.strip_prefix(".local/src/")?;
            let (dir, file) = t.split_once('/')?;
            (dir == file && stow::bin_crate_at(checkout, dir, Some(rev)).is_some())
                .then(|| format!("{checkout}/.local/src/target/release/{dir}"))
        })
        .collect()
}

pub(super) fn gone_entries(a: &[&str]) -> i32 {
    let [checkout, rev] = a else {
        return usage("bins gone-entries <checkout> <rev>");
    };
    print_lines(gone_list(checkout, rev))
}

pub(super) fn bin_crate(a: &[&str]) -> i32 {
    let (checkout, bin, rev) = match a {
        [c, b] => (c, b, None),
        [c, b, r] => (c, b, Some(*r)),
        _ => return usage("bins bin-crate <checkout> <bin> [<rev>]"),
    };
    match stow::bin_crate_at(checkout, bin, rev) {
        Some(m) => print_lines([m]),
        None => 1,
    }
}

/// The `[package]` name in a manifest: the third field of its `name` line, quotes dropped.
fn package_name(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for l in manifest.lines() {
        if l.starts_with('[') {
            in_package = l == "[package]";
            continue;
        }
        let f: Vec<&str> = l.split_whitespace().collect();
        if in_package && f.first() == Some(&"name") && f.len() >= 3 {
            return Some(f[2].replace('"', ""));
        }
    }
    None
}

/// The package names, space separated, of the members in the third field of each rust_crates line on
/// stdin, as each member's Cargo.toml at `rev` names it (notes-cli builds the package notes).
pub(super) fn member_pkgs(a: &[&str]) -> i32 {
    let [checkout, rev] = a else {
        return usage("bins member-pkgs <checkout> <rev>");
    };
    let names: Vec<String> = stdin_text()
        .lines()
        .filter_map(|l| l.split('\t').nth(2).filter(|m| !m.is_empty()))
        .filter_map(|m| {
            package_name(&stow::file_at(
                checkout,
                &format!("{m}/Cargo.toml"),
                Some(rev),
            ))
        })
        .collect();
    print_lines([names.join(" ")])
}

/// The dir a build of a bin runs in: its workspace member's, so cargo selects that package alone and no other
/// member's features unify into it (ar-10965); `root` for a crate outside the workspace.
pub(super) fn bin_build_dir(a: &[&str]) -> i32 {
    let [checkout, root, bin] = a else {
        return usage("bins bin-build-dir <checkout> <root> <bin>");
    };
    match stow::bin_crate(checkout, bin) {
        Some(m) => print_lines([format!("{checkout}/{m}")]),
        None => print_lines([root.to_string()]),
    }
}

/// `(name, built binary path)` per tool of installation_scripts/local-rust-tools.list, the list
/// fleet-node ready reads.
pub(super) fn installer_list(checkout: &str) -> Vec<(String, String)> {
    let list = std::fs::read_to_string(format!(
        "{checkout}/.local/src/installation_scripts/local-rust-tools.list"
    ))
    .unwrap_or_default();
    list.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let name = l.split(':').next().unwrap_or(l);
            (
                name.to_string(),
                format!("{checkout}/.local/src/target/release/{name}"),
            )
        })
        .collect()
}

pub(super) fn installer_tools(a: &[&str]) -> i32 {
    let [checkout] = a else {
        return usage("bins installer-tools <checkout>");
    };
    print_lines(
        installer_list(checkout)
            .into_iter()
            .map(|(n, p)| format!("{n}\t{p}")),
    )
}

pub(super) fn borrow(a: &[&str]) -> i32 {
    let [from, to] = a else {
        return usage("bins borrow <from checkout> <to checkout>");
    };
    i32::from(!stow::crate_borrow(Path::new(from), Path::new(to)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_package_name_is_the_one_in_the_package_section() {
        let m = "[lib]\nname = \"x\"\n[package]\nversion = \"1\"\nname = \"notes\"\n[[bin]]\nname = \"n\"\n";
        assert_eq!(package_name(m).as_deref(), Some("notes"));
        assert_eq!(package_name("[lib]\nname = \"x\"\n"), None);
    }
}
