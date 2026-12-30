//! The relative link stow writes (stow-link.sh) and the crate links of `.local/bin` (crate-links.sh).

use super::{basename, dirname, is_link, link_text, phys_dir};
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

/// The built binary a crate link's text names under `checkout`.
pub fn link_path(checkout: &Path, t: &str) -> PathBuf {
    checkout.join(".local").join(t.trim_start_matches("../"))
}

/// "(name, built path)" per link the checkout has in `.local/bin` into a crate's build, built or
/// not (crate-links.sh's crate_links), sorted by name.
pub fn crate_links(checkout: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = std::fs::read_dir(checkout.join(".local/bin")) else {
        return Vec::new();
    };
    let mut v: Vec<(String, PathBuf)> = rd
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                return None;
            }
            let t = std::fs::read_link(e.path()).ok()?;
            let t = t.to_string_lossy();
            crate_target(&t).then(|| (name, link_path(checkout, &t)))
        })
        .collect();
    v.sort();
    v
}

/// Give `to` a working build of each of its crate links (crate-links.sh's crate_borrow, whose twin
/// tests/fail-before.sh keeps in bash). A build whose `--version` exits 0 fits its checkout's bash
/// (the front's contract, which fleet-node ready reads too) and is kept; any other, or none, is
/// replaced by a copy of `from`'s. A copy, never a link: the front finds its bash entry from its own
/// canonical path, so the copy runs `to`'s bash. Names each tool it could not give a working build on
/// stderr (no build in `from`, a failed copy, or a copy whose --version refuses, as when `from`'s
/// build predates `to`'s bash) and returns false.
pub fn crate_borrow(from: &Path, to: &Path) -> bool {
    let version = |bin: &Path| {
        crate::output(
            Command::new(bin)
                .arg("--version")
                .stdin(Stdio::null())
                .stderr(Stdio::piped()),
        )
    };
    let mut all = true;
    for (name, built) in crate_links(to) {
        if version(&built).is_ok_and(|o| o.status.success()) {
            continue;
        }
        let Ok(rel) = built.strip_prefix(to) else {
            continue;
        };
        let src = from.join(rel);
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
        match version(&built) {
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
        return bin_crate(checkout, &basename(&t)).is_some();
    }
    Path::new(&format!(
        "{checkout}/.local/{}/Cargo.toml",
        root.strip_prefix("../").unwrap_or(root)
    ))
    .is_file()
}

/// The workspace member (`.local/src/<d>`) whose Cargo.toml has a `[[bin]]` named `bin`.
pub fn bin_crate(checkout: &str, bin: &str) -> Option<String> {
    let ws = std::fs::read_to_string(format!("{checkout}/.local/src/Cargo.toml")).ok()?;
    let want = format!("\"{bin}\"");
    ws.lines()
        .filter_map(|l| {
            let l = l.trim();
            let l = l.strip_suffix(',').unwrap_or(l);
            (l.len() >= 2
                && l.starts_with('"')
                && l.ends_with('"')
                && !l[1..l.len() - 1].contains('"'))
            .then(|| l[1..l.len() - 1].to_string())
        })
        .find(|d| {
            let Ok(toml) = std::fs::read_to_string(format!("{checkout}/.local/src/{d}/Cargo.toml"))
            else {
                return false;
            };
            let mut in_bin = false;
            toml.lines().any(|l| {
                if l.starts_with('[') {
                    in_bin = l == "[[bin]]";
                    return false;
                }
                let f: Vec<&str> = l.split_whitespace().collect();
                in_bin && f.len() >= 3 && f[0] == "name" && f[2] == want
            })
        })
        .map(|d| format!(".local/src/{d}"))
}
