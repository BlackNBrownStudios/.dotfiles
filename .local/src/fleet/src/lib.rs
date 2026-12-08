//! The fleet tools in Rust. Each tool keeps its old name as a `[[bin]]` and is ported verb by verb
//! (the strangler plan, `~/.agent/plans/_live/plesa-wlak-me-through-expressive-hamster.md`): its
//! front runs a ported verb natively and execs the bash entry for every other.

pub mod clock;
pub mod hash;
pub mod json;
pub mod queue;

pub mod front {
    use std::path::{Path, PathBuf};

    /// FNV-1a of this crate's sources at build time.
    pub const SRC_HASH: &str = env!("FLEET_SRC_HASH");
    /// FNV-1a of the bash agent-queue (entry plus `lib/*.sh`) this binary was built against.
    pub const BASH_HASH: &str = env!("FLEET_BASH_HASH");

    /// `<tool> <version> src <hash> bash <hash>`: what `--version` prints, one line, so a node's
    /// build can be read and compared without running a verb.
    pub fn version_line(tool: &str) -> String {
        format!(
            "{tool} {} src {SRC_HASH} bash {BASH_HASH}",
            env!("CARGO_PKG_VERSION")
        )
    }

    /// The bash tool's folder for a binary at `<root>/.local/src/fleet/target/release/<bin>`:
    /// `<root>/.local/src/<tool>`. Resolved from the binary itself, never from a path baked in at
    /// build time, so a CI artifact built in one checkout runs in another. `exe` is canonical.
    pub fn bash_dir(exe: &Path, tool: &str) -> Result<PathBuf, String> {
        let src = exe.ancestors().nth(4).ok_or_else(|| {
            format!(
                "{} is not under <checkout>/.local/src/fleet/target/release",
                exe.display()
            )
        })?;
        let dir = src.join(tool);
        if dir.join(tool).is_file() {
            Ok(dir)
        } else {
            Err(format!(
                "no bash entry at {}: this binary runs only from <checkout>/.local/src/fleet/target/release",
                dir.join(tool).display()
            ))
        }
    }

    /// `Some(now)` when the checkout's bash agent-queue in `dir` hashes to `now`, not to the
    /// `BASH_HASH` this binary was built against; `None` when they match. A native verb refuses on
    /// `Some`, since its port matches the bash it was built beside and no other.
    pub fn skew(dir: &Path) -> Result<Option<String>, String> {
        let files = crate::hash::bash_files(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let now =
            crate::hash::tree_hash(dir, &files).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok((now != BASH_HASH).then_some(now))
    }

    /// The command that rebuilds this binary against the checkout `dir` sits in.
    pub fn rebuild_hint(dir: &Path) -> String {
        format!(
            "cargo build --release --locked --manifest-path {}",
            dir.join("../fleet/Cargo.toml").display()
        )
    }
}

#[cfg(test)]
pub(crate) mod test_util {
    use std::fs;
    use std::path::{Path, PathBuf};

    /// A fresh scratch dir per test, removed on drop; `name` is unique per test.
    pub struct Scratch(pub PathBuf);
    impl Scratch {
        pub fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("fleet-test-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Scratch(p.canonicalize().unwrap())
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub fn write(p: &Path, body: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::test_util::{write, Scratch};
    use super::{front, hash};
    use std::fs;
    use std::path::{Path, PathBuf};

    /// `<root>/.local/src/agent-queue/{agent-queue,lib/a.sh,lib/b.sh}`, and the path the binary
    /// would have in the same checkout.
    fn checkout(root: &Path) -> (PathBuf, PathBuf) {
        let dir = root.join(".local/src/agent-queue");
        write(&dir.join("agent-queue"), "#!/usr/bin/env bash\n");
        write(&dir.join("lib/b.sh"), "b\n");
        write(&dir.join("lib/a.sh"), "a\n");
        write(&dir.join("lib/notes.md"), "not a source\n");
        let exe = root.join(".local/src/fleet/target/release/agent-queue");
        write(&exe, "");
        (dir, exe)
    }

    fn hash_of(dir: &Path) -> String {
        hash::tree_hash(dir, &hash::bash_files(dir).unwrap()).unwrap()
    }

    #[test]
    fn bash_files_is_the_entry_then_sorted_shell_libs() {
        let s = Scratch::new("files");
        let (dir, _) = checkout(&s.0);
        let names: Vec<_> = hash::bash_files(&dir)
            .unwrap()
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().display().to_string())
            .collect();
        assert_eq!(names, ["agent-queue", "lib/a.sh", "lib/b.sh"]);
    }

    #[test]
    fn a_missing_entry_is_an_error_not_an_empty_tree() {
        let s = Scratch::new("noentry");
        fs::create_dir_all(s.0.join("lib")).unwrap();
        assert!(hash::bash_files(&s.0).is_err());
    }

    #[test]
    fn the_hash_moves_on_an_edit_a_rename_and_a_new_lib_and_not_on_another_file() {
        let s = Scratch::new("hash");
        let (dir, _) = checkout(&s.0);
        let base = hash_of(&dir);
        write(&dir.join("lib/notes.md"), "edited, still not a source\n");
        assert_eq!(hash_of(&dir), base, "a non-.sh file is not a source");
        write(&dir.join("lib/a.sh"), "a2\n");
        let edited = hash_of(&dir);
        assert_ne!(edited, base);
        fs::rename(dir.join("lib/a.sh"), dir.join("lib/c.sh")).unwrap();
        assert_ne!(hash_of(&dir), edited, "a rename changes the hash");
        write(&dir.join("lib/d.sh"), "");
        let four = hash_of(&dir);
        fs::remove_file(dir.join("lib/d.sh")).unwrap();
        assert_ne!(hash_of(&dir), four, "an empty new lib changes the hash");
    }

    #[test]
    fn the_hash_is_the_same_in_any_checkout() {
        let a = Scratch::new("same-a");
        let b = Scratch::new("same-b");
        assert_eq!(hash_of(&checkout(&a.0).0), hash_of(&checkout(&b.0).0));
    }

    #[test]
    fn bash_dir_is_found_from_the_binary_in_its_checkout() {
        let s = Scratch::new("dir");
        let (dir, exe) = checkout(&s.0);
        assert_eq!(front::bash_dir(&exe, "agent-queue").unwrap(), dir);
    }

    #[test]
    fn bash_dir_refuses_a_binary_outside_a_checkout() {
        let s = Scratch::new("outside");
        let exe = s.0.join("bin/agent-queue");
        write(&exe, "");
        let err = front::bash_dir(&exe, "agent-queue").unwrap_err();
        assert!(err.contains("no bash entry"), "{err}");
    }

    #[test]
    fn skew_is_none_only_for_the_bash_this_crate_was_built_against() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../agent-queue");
        assert_eq!(front::skew(&here).unwrap(), None);
        let s = Scratch::new("skew");
        let (dir, _) = checkout(&s.0);
        assert_eq!(front::skew(&dir).unwrap(), Some(hash_of(&dir)));
    }

    #[test]
    fn version_line_names_both_hashes() {
        let v = front::version_line("agent-queue");
        assert!(v.starts_with("agent-queue "), "{v}");
        assert!(v.contains(&format!(" src {} ", front::SRC_HASH)), "{v}");
        assert!(v.ends_with(&format!(" bash {}", front::BASH_HASH)), "{v}");
        assert_eq!(front::SRC_HASH.len(), 16);
        assert_eq!(front::BASH_HASH.len(), 16);
    }
}
