//! The checkout's Cargo workspace and the links it tracks into its build, as the steps read them on
//! disk or at a rev. The bash twin is `.local/lib/crate-links.sh`, which the pull and build (bootstrap)
//! keep; this reads the same files by the same rules.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Whether a `.local/bin` link's text points into a crate's release build (crate_target).
pub(super) fn crate_target(t: &str) -> bool {
    !t.starts_with("../../")
        && t.strip_prefix("../")
            .is_some_and(|rest| rest.contains("/target/release/"))
}

/// The built binary a crate link's text names under `checkout`.
fn link_path(checkout: &Path, t: &str) -> PathBuf {
    checkout.join(".local").join(t.trim_start_matches("../"))
}

/// "(name, built path)" per link the checkout has in `.local/bin` into a crate's build (crate_links).
pub(super) fn crate_links(checkout: &Path) -> Vec<(String, PathBuf)> {
    super::entries(&checkout.join(".local/bin"), false)
        .into_iter()
        .filter_map(|l| {
            let t = std::fs::read_link(&l).ok()?;
            let t = t.to_string_lossy();
            if !crate_target(&t) {
                return None;
            }
            Some((
                l.file_name()?.to_string_lossy().into_owned(),
                link_path(checkout, &t),
            ))
        })
        .collect()
}

/// [`crate_links`] for the links `rev` tracks, whatever is checked out (crate_links_at).
pub(super) fn crate_links_at(checkout: &Path, rev: &str) -> Vec<(String, PathBuf)> {
    let git = |args: &[&str]| {
        let mut c = Command::new("git");
        c.arg("-C").arg(checkout).args(args);
        super::quiet(&mut c)
    };
    let (ok, tree) = git(&["ls-tree", rev, "--", ".local/bin/"]);
    if !ok {
        return Vec::new();
    }
    tree.lines()
        .filter_map(|row| {
            let (meta, path) = row.split_once('\t')?;
            let mut m = meta.split(' ');
            if m.next()? != "120000" {
                return None;
            }
            let sha = m.nth(1)?;
            let (ok, t) = git(&["cat-file", "blob", sha]);
            let name = path.rsplit('/').next()?;
            (ok && crate_target(&t)).then(|| (name.to_string(), link_path(checkout, &t)))
        })
        .collect()
}

/// The workspace members `.local/src/Cargo.toml` lists, one quoted name a line.
fn members(checkout: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(checkout.join(".local/src/Cargo.toml")).unwrap_or_default();
    text.lines().filter_map(member_line).collect()
}

/// A members line, `    "fleet",`, as its name.
fn member_line(line: &str) -> Option<String> {
    let s = line.trim_start();
    let s = s.strip_suffix(',').unwrap_or(s);
    let name = s.strip_prefix('"')?.strip_suffix('"')?;
    (!name.contains('"')).then(|| name.to_string())
}

/// Whether `.local/src/<name>` is a member the workspace lists (ws_member).
pub(super) fn ws_member(checkout: &Path, name: &str) -> bool {
    members(checkout).iter().any(|m| m == name)
}

/// Whether a crate manifest declares `[[bin]]` `bin`.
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

/// The member dir (relative to the checkout) whose manifest declares `[[bin]]` `bin` (bin_crate).
pub(super) fn bin_crate(checkout: &Path, bin: &str) -> Option<String> {
    members(checkout).into_iter().find_map(|d| {
        let m = std::fs::read_to_string(checkout.join(".local/src").join(&d).join("Cargo.toml"))
            .ok()?;
        declares_bin(&m, bin).then(|| format!(".local/src/{d}"))
    })
}

/// The path a home link's target builds at now (moved_target): a binary in a workspace member's own
/// old target builds in the workspace's one target; one in a crate outside the workspace stays; one
/// whose bin no member declares any more is nothing to build.
pub(super) fn moved_target(public: &Path, t: &str) -> Option<String> {
    let bin = t.rsplit('/').next()?;
    let dir = t.rsplit_once("/target/release/").map_or(t, |(d, _)| d);
    if bin_crate(public, bin).is_some() {
        Some(format!(
            "{}/.local/src/target/release/{bin}",
            public.display()
        ))
    } else if !ws_member(public, dir.rsplit('/').next().unwrap_or(dir)) {
        Some(t.to_string())
    } else {
        None
    }
}

/// Whether `t` is a binary in a member's own target under `public`: `<public>/.local/src/*/target/release/*`.
pub(super) fn in_member_target(public: &str, t: &str) -> bool {
    t.strip_prefix(&format!("{public}/.local/src/"))
        .is_some_and(|rest| rest.contains("/target/release/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crate_link_points_into_a_release_build_inside_local() {
        assert!(crate_target("../src/target/release/agent-queue"));
        assert!(crate_target("../src/timebox/target/release/timebox"));
        assert!(!crate_target("../../elsewhere/target/release/x"));
        assert!(!crate_target("../lib/notes/notes"));
        assert!(!crate_target("/abs/target/release/x"));
    }

    #[test]
    fn members_and_bins_read_as_the_bash_reads_them() {
        assert_eq!(member_line("    \"fleet\","), Some("fleet".into()));
        assert_eq!(member_line("\"hub-core\""), Some("hub-core".into()));
        assert_eq!(member_line("members = ["), None);
        let m = "[package]\nname = \"fleet\"\n\n[[bin]]\nname = \"q\"\n";
        assert!(declares_bin(m, "q"));
        assert!(!declares_bin(m, "fleet"), "the package name is no bin");
    }

    #[test]
    fn a_member_target_is_one_under_the_checkouts_src() {
        assert!(in_member_target(
            "/h/.dotfiles",
            "/h/.dotfiles/.local/src/hub-tui/target/release/hub"
        ));
        assert!(!in_member_target(
            "/h/.dotfiles",
            "/h/.dotfiles/.local/bin/hub"
        ));
        assert!(!in_member_target(
            "/h/.dotfiles",
            "/other/.local/src/x/target/release/y"
        ));
    }

    #[test]
    fn moved_target_follows_the_workspace() {
        let d = std::env::temp_dir().join(format!("autopull-moved-{}", std::process::id()));
        std::fs::create_dir_all(d.join(".local/src/hub-tui")).unwrap();
        std::fs::write(
            d.join(".local/src/Cargo.toml"),
            "[workspace]\nmembers = [\n    \"hub-tui\",\n    \"hub-core\",\n]\n",
        )
        .unwrap();
        std::fs::write(
            d.join(".local/src/hub-tui/Cargo.toml"),
            "[package]\nname = \"hub-tui\"\n\n[[bin]]\nname = \"hub\"\n",
        )
        .unwrap();
        let p = d.display().to_string();
        assert_eq!(
            moved_target(&d, &format!("{p}/.local/src/hub-tui/target/release/hub")),
            Some(format!("{p}/.local/src/target/release/hub"))
        );
        let tb = format!("{p}/.local/src/timebox/target/release/timebox");
        assert_eq!(moved_target(&d, &tb), Some(tb.clone()));
        assert_eq!(
            moved_target(
                &d,
                &format!("{p}/.local/src/hub-core/target/release/agent-action")
            ),
            None
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
