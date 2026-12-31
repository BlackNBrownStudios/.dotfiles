//! What a project shipped and what owns its version number: project-name.sh's
//! `project_release_version`, `project_release_tags_since`, `project_version_owner` and
//! `project_checkout_missing`. The shell keeps its own for fleet-node: a change to one rule there
//! changes it here in the same PR (tests/unit/project_name.bats pins the shell's).

use super::{scope, tags};
use fleet_base::json::Value;
use project_map::Registry;
use std::path::Path;

/// What owns a project's version number (`.local/src/docs/stages.md`, "Versions").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// A release tag ships it, and the sheet follows the tag.
    Tag,
    /// No tag of its own, and notes reads its version from another project (`version_parent`).
    Parent,
    /// release-cut cuts it but no checkout of it is here, so its tags cannot be read: neither the
    /// sheet nor "no tag" may be taken to own it (ar-10536).
    Unread,
    /// No release tag: the sheet's counter, cut on its stage's cadence.
    Sheet,
}

/// `project_release_version`: `v<version>` of the project's newest shipped tag, empty when it has
/// shipped nothing or has no checkout here.
pub fn shipped(reg: &Registry, proj: &str) -> String {
    let Some(s) = scope::tag_scope(reg, proj) else {
        return String::new();
    };
    match tags::latest_tag(&s.repo, proj, s.scoped, &s.glob).as_str() {
        "" => String::new(),
        t => format!("v{}", tags::tag_version(t)),
    }
}

/// `project_release_tags_since`: `v<version>` of each release tag (vX.Y.Z) of the project created on
/// `RELEASE_NOTES_SINCE` or after, lowest first; none with no checkout here.
pub fn tags_since(reg: &Registry, proj: &str) -> Vec<String> {
    let Some(s) = scope::tag_scope(reg, proj) else {
        return Vec::new();
    };
    let since = fleet_base::env_set("RELEASE_NOTES_SINCE")
        .unwrap_or_else(|| env!("FLEET_RELEASE_NOTES_SINCE").to_string());
    tags::tags_since(&s.repo, proj, s.scoped, &s.glob, &since)
        .iter()
        .map(|t| format!("v{}", tags::tag_version(t)))
        .filter(|v| tags::release(v))
        .collect()
}

/// `project_version_owner`: `shipped` is [`shipped`]'s answer, `parented` whether the
/// project has a `version_parent`, `cuts` the release-cut registry ([`scope::cut_rows`]).
pub fn owner(reg: &Registry, cuts: &Value, proj: &str, shipped: &str, parented: bool) -> Owner {
    if !shipped.is_empty() {
        Owner::Tag
    } else if parented {
        Owner::Parent
    } else if cuts.get(proj).is_some() && checkout_missing(reg, proj) {
        Owner::Unread
    } else {
        Owner::Sheet
    }
}

/// `project_checkout_missing`: no git checkout of the project at its registry path. A worktree's
/// `.git` file is a checkout.
fn checkout_missing(reg: &Registry, proj: &str) -> bool {
    let d = scope::repo_path(reg, proj);
    d.is_empty() || !Path::new(&d).join(".git").exists()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owner_is_the_tag_then_the_parent_then_a_cut_with_no_checkout() {
        let s = fleet_base::test_util::Scratch::new("version-owner");
        let here = s.0.join("here");
        std::fs::create_dir_all(&here).unwrap();
        std::fs::write(here.join(".git"), "gitdir: x\n").unwrap();
        let reg = Registry::parse(&format!(
            r#"{{"paths": {{"{}": "here", "{}": "gone"}}, "trackers": {{}}}}"#,
            here.display(),
            s.0.join("gone").display()
        ))
        .unwrap();
        let cuts = fleet_base::json::parse(r#"{"here": {}, "gone": {}, "unmapped": {}}"#).unwrap();
        let own = |p: &str, shipped: &str, parented: bool| owner(&reg, &cuts, p, shipped, parented);
        assert_eq!(own("gone", "v1.0.0", true), Owner::Tag);
        assert_eq!(own("gone", "", true), Owner::Parent);
        assert_eq!(own("gone", "", false), Owner::Unread);
        assert_eq!(own("unmapped", "", false), Owner::Unread);
        // NEGATIVE CONTROL: a checkout (a worktree's .git file too), or no cut lane, is the sheet's
        assert_eq!(own("here", "", false), Owner::Sheet);
        assert_eq!(own("notes-only", "", false), Owner::Sheet);
        assert_eq!(owner(&reg, &Value::Null, "gone", "", false), Owner::Sheet);
    }
}
