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
