//! The relative link stow writes (stow-link.sh) and the crate links of `.local/bin` (crate-links.sh).

use super::{basename, dirname, is_link, link_text, phys_dir};
use std::path::Path;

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
