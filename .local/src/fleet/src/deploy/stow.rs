//! The relative link stow writes (stow-link.sh) and the crate links of `.local/bin`:
//! the one home of the crate-link rules, which dotfiles-autopull (`agent-core bins`) and fleet-node read too.

use super::{basename, dirname, git, link_text, phys_dir};
use crate::fs_path::is_link;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The text of the relative link stow writes at `link` for `src`: up from link's physical dir to
/// the longest common prefix, then down to src. None when either parent dir does not resolve.
pub fn link_text_for(link: &str, src: &str) -> Option<String> {
    let from = phys_dir(dirname(link))?;
    let to = format!("{}/{}", phys_dir(dirname(src))?, basename(src));
    let to = to.replacen("//", "/", 1);
    let mut common = from;
    let mut up = String::new();
    while common != "/" && !to.starts_with(&format!("{common}/")) {
        common = match common.rfind('/') {
            Some(0) | None => "/".into(),
            Some(i) => common[..i].to_string(),
        };
        up.insert_str(0, "../");
    }
    let rest = if common == "/" {
        to.trim_start_matches('/').to_string()
    } else {
        to[common.len() + 1..].to_string()
    };
    Some(format!("{up}{rest}"))
}

/// `ln -sfn <stow's text> link`: false when the text cannot be worked out or the link not written.
pub fn link(link: &str, src: &str) -> bool {
    let Some(text) = link_text_for(link, src) else {
        return false;
    };
    let p = Path::new(link);
    // -n: a link to a dir is replaced, never followed into
    if is_link(p) || p.is_file() {
        if std::fs::remove_file(p).is_err() {
            return false;
        }
    } else if p.is_dir() {
        // ln -sfn onto a real dir puts the link inside it, which no caller wants: refuse
        return false;
    }
    std::os::unix::fs::symlink(&text, p).is_ok()
}

/// A link text that points into a crate's build: `../<x>/target/release/<bin>`, never out of `.local`.
pub fn crate_target(text: &str) -> bool {
    !text.starts_with("../../")
        && text
            .strip_prefix("../")
            .is_some_and(|r| r.contains("/target/release/"))
}

/// `<bin> --version`, its stderr kept for the refusal [`crate_borrow`] names.
fn run_version(bin: &Path) -> std::io::Result<std::process::Output> {
    fleet_base::output(
        Command::new(bin)
            .arg("--version")
            .stdin(Stdio::null())
            .stderr(Stdio::piped()),
    )
}

/// The line `<bin> --version` prints, when it exits 0.
fn version_line(bin: &Path) -> Option<String> {
    run_version(bin)
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// [`crate_borrow`] keeps the tree's build `built` over `src`: it runs, and either checks a bash or
/// `src` offers no build that runs with another line, never trading one that runs for one that refuses.
fn keeps(built: &Path, src: &Path) -> bool {
    version_line(built).is_some_and(|own| {
        !own.ends_with(" bash none") || version_line(src).is_none_or(|l| l == own)
    })
}

/// Give `to` a working build of each of its crate links (`agent-core bins borrow`, which
/// tests/fail-before.sh calls, and whose keep rule it mirrors in bash). A build whose `--version` exits 0 fits its checkout's bash
/// (the front's contract, which fleet-node ready reads too) and is kept, unless it checks no bash
/// (its line ends `bash none`, so exit 0 proves nothing) and `from`'s build runs with another line; any other, or
/// none, is replaced by a copy of `from`'s. Why: a tree kept a fleet-shepherd from before
/// `.githooks/post-checkout` linked to it, which failed every checkout there (ar-11282). A copy,
/// never a link: the front finds its bash entry from its own
/// canonical path, so the copy runs `to`'s bash. Names each tool it could not give a working build on
/// stderr (no build in `from`, a failed copy, or a copy whose --version refuses, as when `from`'s
/// build predates `to`'s bash) and returns false.
pub fn crate_borrow(from: &Path, to: &Path) -> bool {
    let mut all = true;
    for (name, built) in crate_links(to) {
        let Ok(rel) = built.strip_prefix(to) else {
            continue;
        };
        let src = from.join(rel);
        if keeps(&built, &src) {
            continue;
        }
        if !src.is_file() {
            eprintln!(
                "crate_borrow: {name}: {} has no build to copy",
                from.display()
            );
            all = false;
            continue;
        }
        // Through the one temp-and-rename, so a binary a process still runs is replaced, never
        // written into.
        let copied = built
            .parent()
            .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
            && std::fs::read(&src).is_ok_and(|bytes| {
                let mode =
                    std::fs::metadata(&src).map_or(0o755, |m| m.permissions().mode() & 0o7777);
                agent_core::files::replace_mode(&built, &bytes, mode).is_ok()
            });
        if !copied {
            eprintln!("crate_borrow: {name}: could not copy {}", src.display());
            all = false;
            continue;
        }
        match run_version(&built) {
            Ok(o) if o.status.success() => {}
            o => {
                let out = o.map_or_else(
                    |e| e.to_string(),
                    |o| {
                        let mut s = String::from_utf8_lossy(&o.stdout).into_owned();
                        s.push_str(&String::from_utf8_lossy(&o.stderr));
                        s.trim_end().replace('\n', "; ")
                    },
                );
                eprintln!("crate_borrow: {name}: the copy's --version refused: {out}");
                all = false;
            }
        }
    }
    all
}

/// `path` in `checkout` is a crate link: `.local/bin/<name>`, a link into a crate's build.
pub fn is_crate_link(checkout: &str, path: &str) -> bool {
    let Some(name) = path.strip_prefix(".local/bin/") else {
        return false;
    };
    !name.is_empty()
        && !name.contains('/')
        && link_text(format!("{checkout}/{path}")).is_some_and(|t| crate_target(&t))
}

/// Some crate in the checkout builds the binary the crate link at `path` names: a workspace member
/// with that `[[bin]]` for `../src/target/release/<bin>`, else `.local/<root>/Cargo.toml`.
pub fn crate_link_builds(checkout: &str, path: &str) -> bool {
    let Some(t) = link_text(format!("{checkout}/{path}")) else {
        return false;
    };
    let root = t.find("/target/release/").map_or(t.as_str(), |i| &t[..i]);
    if root == "../src" {
        return bin_crate(checkout, basename(&t)).is_some();
    }
    Path::new(&format!(
        "{checkout}/.local/{}/Cargo.toml",
        root.strip_prefix("../").unwrap_or(root)
    ))
    .is_file()
}

/// The built binary a crate link's text names under `checkout`: `.local/<text without its ../>`.
pub fn crate_link_path(checkout: &Path, text: &str) -> PathBuf {
    checkout.join(".local").join(text.trim_start_matches("../"))
}

/// "(name, built path)" per link `checkout` has in `.local/bin` into a crate's build, built or not,
/// sorted by name (crate_links; a glob, so no dot file).
pub fn crate_links(checkout: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(checkout.join(".local/bin")) else {
        return Vec::new();
    };
    let mut v: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let t = link_text(e.path()).filter(|t| !name.starts_with('.') && crate_target(t))?;
            Some((name, crate_link_path(checkout, &t)))
        })
        .collect();
    v.sort();
    v
}

/// [`crate_links`] for the links `rev` tracks, whatever is checked out (crate_links_at): autopull
/// builds an incoming head's links before it moves the checkout.
pub fn crate_links_at(checkout: &Path, rev: &str) -> Vec<(String, PathBuf)> {
    let dir = checkout.to_string_lossy();
    let Some(tree) = git(&dir, &["ls-tree", rev, "--", ".local/bin/"]) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&tree)
        .lines()
        .filter_map(|row| {
            let (meta, path) = row.split_once('\t')?;
            let mut m = meta.split(' ');
            if m.next()? != "120000" {
                return None;
            }
            let t = git(&dir, &["cat-file", "blob", m.nth(1)?])?;
            let t = String::from_utf8_lossy(&t);
            let name = path.rsplit('/').next()?;
            crate_target(&t).then(|| (name.to_string(), crate_link_path(checkout, &t)))
        })
        .collect()
}

/// The members `.local/src/Cargo.toml` lists, one quoted name a line (`    "fleet",`).
pub fn members(checkout: &str) -> Vec<String> {
    members_at(checkout, None)
}

/// A file of `checkout` as `git show <rev>:<path>` reads it when `rev` is given, else from disk.
pub fn file_at(checkout: &str, path: &str, rev: Option<&str>) -> String {
    match rev {
        Some(r) => git(checkout, &["show", &format!("{r}:{path}")])
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default(),
        None => std::fs::read_to_string(format!("{checkout}/{path}")).unwrap_or_default(),
    }
}

/// The workspace members, as `members` but read at `rev` when given (a pull builds a head whose members the
/// checkout lacks yet).
pub fn members_at(checkout: &str, rev: Option<&str>) -> Vec<String> {
    file_at(checkout, ".local/src/Cargo.toml", rev)
        .lines()
        .filter_map(member_line)
        .collect()
}

fn member_line(line: &str) -> Option<String> {
    let l = line.trim();
    let l = l.strip_suffix(',').unwrap_or(l);
    let name = l.strip_prefix('"')?.strip_suffix('"')?;
    (!name.contains('"')).then(|| name.to_string())
}

/// Whether `.local/src/<name>` is a member the workspace lists (ws_member).
pub fn ws_member(checkout: &str, name: &str) -> bool {
    members(checkout).iter().any(|m| m == name)
}

/// Whether a crate manifest declares `[[bin]]` `bin` (the package name is no bin).
fn declares_bin(manifest: &str, bin: &str) -> bool {
    let want = format!("\"{bin}\"");
    let mut in_bin = false;
    manifest.lines().any(|l| {
        if l.starts_with('[') {
            in_bin = l == "[[bin]]";
            return false;
        }
        let f: Vec<&str> = l.split_whitespace().collect();
        in_bin && f.first() == Some(&"name") && f.get(2) == Some(&want.as_str())
    })
}

/// The workspace member (`.local/src/<d>`) whose Cargo.toml has a `[[bin]]` named `bin`.
pub fn bin_crate(checkout: &str, bin: &str) -> Option<String> {
    bin_crate_at(checkout, bin, None)
}

/// `bin_crate` at `rev` when given.
pub fn bin_crate_at(checkout: &str, bin: &str, rev: Option<&str>) -> Option<String> {
    members_at(checkout, rev)
        .into_iter()
        .find(|d| {
            declares_bin(
                &file_at(checkout, &format!(".local/src/{d}/Cargo.toml"), rev),
                bin,
            )
        })
        .map(|d| format!(".local/src/{d}"))
}
