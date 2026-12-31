//! Where a home link into a crate's build points once the one workspace moved it. The crate-link
//! rules themselves (the links, the members, which member builds a bin) are `deploy/stow.rs`'s.

use std::path::Path;

use crate::deploy::stow::bin_crate;

/// The path a home link's target builds at now (moved_target): a binary in a crate's own old target
/// (a member's from before the one workspace, timebox's from before it joined, ar-12375) builds in the
/// workspace's one target; one whose bin no member declares any more is nothing to build.
pub(super) fn moved_target(public: &Path, t: &str) -> Option<String> {
    let bin = t.rsplit('/').next()?;
    bin_crate(&public.to_string_lossy(), bin)?;
    Some(format!(
        "{}/.local/src/target/release/{bin}",
        public.display()
    ))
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
        // A crate's own target from before it joined: no member declares the bin, so nothing builds it.
        assert_eq!(
            moved_target(
                &d,
                &format!("{p}/.local/src/timebox/target/release/timebox")
            ),
            None
        );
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
