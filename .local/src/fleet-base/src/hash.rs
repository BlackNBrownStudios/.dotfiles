// The one hash of a source tree, shared by build.rs (what the binary was built from) and the front
// (what the checkout holds now), so the two can never hash differently.

use std::path::Path;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325; // mechanism: FNV-1a 64
const FNV_PRIME: u64 = 0x0100_0000_01b3; // mechanism: FNV-1a 64

fn fnv(mut h: u64, bytes: &[u8]) -> u64 {
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(FNV_PRIME);
    }
    h
}

/// FNV-1a 64 over each file's name relative to `root`, a NUL, its bytes and a NUL, in the order
/// given, so a rename or a moved byte changes it. `files` must be sorted by the caller.
pub fn tree_hash(root: &Path, files: &[std::path::PathBuf]) -> std::io::Result<String> {
    let mut h = FNV_OFFSET;
    for f in files {
        let rel = f.strip_prefix(root).unwrap_or(f);
        h = fnv(h, rel.to_string_lossy().as_bytes());
        h = fnv(h, &[0]);
        h = fnv(h, &std::fs::read(f)?);
        h = fnv(h, &[0]);
    }
    Ok(format!("{h:016x}"))
}

/// A bash tool's sources under `dir` (`.local/src/<tool>`, the entry named like the folder): the
/// entry, then every `*.sh` beside it and in `lib/`, sorted. A missing entry is an error, never an
/// empty tree.
pub fn bash_files(dir: &Path) -> std::io::Result<Vec<std::path::PathBuf>> {
    let name = dir
        .file_name()
        .ok_or_else(|| std::io::Error::other("a tool folder has a name"))?;
    let entry = dir.join(name);
    std::fs::metadata(&entry)?;
    let mut files = vec![entry];
    let mut rest = Vec::new();
    for d in [dir.to_path_buf(), dir.join("lib")] {
        let Ok(entries) = std::fs::read_dir(&d) else {
            if d == dir {
                return Err(std::io::Error::other("unreadable tool folder"));
            }
            continue;
        };
        rest.extend(
            entries
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "sh")),
        );
    }
    rest.sort();
    files.extend(rest);
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::{bash_files, tree_hash};
    use crate::test_util::{tool_checkout, write, Scratch};
    use std::fs;
    use std::path::Path;

    fn hash_of(dir: &Path) -> String {
        tree_hash(dir, &bash_files(dir).unwrap()).unwrap()
    }

    #[test]
    fn bash_files_is_the_entry_then_sorted_shell_libs() {
        let s = Scratch::new("files");
        let (dir, _) = tool_checkout(&s.0);
        let names: Vec<_> = bash_files(&dir)
            .unwrap()
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().display().to_string())
            .collect();
        assert_eq!(names, ["fleet-bench", "lib/a.sh", "lib/b.sh"]);
    }

    #[test]
    fn a_missing_entry_is_an_error_not_an_empty_tree() {
        let s = Scratch::new("noentry");
        fs::create_dir_all(s.0.join("lib")).unwrap();
        assert!(bash_files(&s.0).is_err());
    }

    #[test]
    #[allow(clippy::disallowed_methods, reason = "the test renames a source file")]
    fn the_hash_moves_on_an_edit_a_rename_and_a_new_lib_and_not_on_another_file() {
        let s = Scratch::new("hash");
        let (dir, _) = tool_checkout(&s.0);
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
        assert_eq!(
            hash_of(&tool_checkout(&a.0).0),
            hash_of(&tool_checkout(&b.0).0)
        );
    }

    #[test]
    fn a_tool_hashes_the_shell_beside_its_entry_as_well_as_its_libs() {
        let s = Scratch::new("top");
        let dir = s.0.join("claude-acct");
        write(&dir.join("claude-acct"), "entry\n");
        write(&dir.join("park-ci.sh"), "p\n");
        write(&dir.join("lib/core.sh"), "c\n");
        write(&dir.join("README.md"), "docs\n");
        let names: Vec<_> = bash_files(&dir)
            .unwrap()
            .iter()
            .map(|p| p.strip_prefix(&dir).unwrap().display().to_string())
            .collect();
        assert_eq!(names, ["claude-acct", "lib/core.sh", "park-ci.sh"]);
    }
}
