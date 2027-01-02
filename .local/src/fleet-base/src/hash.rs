// The hash of a source tree, by which build.rs names what a binary was built from.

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

#[cfg(test)]
mod tests {
    use super::tree_hash;
    use crate::test_util::{write, Scratch};

    /// The hash of a tree of `files`, each a name and its text, in a folder of its own.
    fn hash_of(tag: &str, files: &[(&str, &str)]) -> String {
        let s = Scratch::new(tag);
        let paths: Vec<_> = files
            .iter()
            .map(|(name, text)| {
                let p = s.0.join(name);
                write(&p, text);
                p
            })
            .collect();
        tree_hash(&s.0, &paths).unwrap()
    }

    #[test]
    fn the_hash_moves_on_an_edit_a_rename_and_an_empty_new_file_and_not_on_the_folder() {
        let base = hash_of("hash-a", &[("a.rs", "a"), ("b.rs", "b")]);
        assert_eq!(hash_of("hash-b", &[("a.rs", "a"), ("b.rs", "b")]), base);
        assert_ne!(hash_of("hash-c", &[("a.rs", "a2"), ("b.rs", "b")]), base);
        assert_ne!(hash_of("hash-d", &[("a.rs", "a"), ("c.rs", "b")]), base);
        let more = [("a.rs", "a"), ("b.rs", "b"), ("d.rs", "")];
        assert_ne!(hash_of("hash-e", &more), base);
    }
}
