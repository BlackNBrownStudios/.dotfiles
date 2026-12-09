// Embeds the hashes in every binary: FLEET_SRC_HASH, of this crate's own sources, and one
// FLEET_BASH_HASH_<TOOL> per tool, of the bash tool it was built against (a front compares its own
// tool's to the checkout's at run time). Paths are relative to the crate, so a build anywhere
// hashes the same. TOOLS is the one list: front::bash_hash names the same tools.

#[path = "src/hash.rs"]
mod hash;

use std::path::{Path, PathBuf};

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

const TOOLS: [&str; 4] = ["agent-queue", "claude-acct", "agent-ask", "fleet-sessions"];

fn main() {
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let mut src = vec![crate_dir.join("Cargo.toml"), crate_dir.join("build.rs")];
    rs_files(&crate_dir.join("src"), &mut src);
    let bash_dirs: Vec<(&str, PathBuf, Vec<PathBuf>)> = TOOLS
        .iter()
        .map(|t| {
            let dir = crate_dir.join("..").join(t);
            let files = hash::bash_files(&dir)
                .unwrap_or_else(|e| panic!("the bash {t} at {}: {e}", dir.display()));
            (*t, dir, files)
        })
        .collect();

    for f in src
        .iter()
        .chain(bash_dirs.iter().flat_map(|(_, _, files)| files))
    {
        println!("cargo:rerun-if-changed={}", f.display());
    }
    // A source added to or removed from a bash tool changes the set, not only a file in it.
    for (_, dir, _) in &bash_dirs {
        println!("cargo:rerun-if-changed={}", dir.display());
        println!("cargo:rerun-if-changed={}", dir.join("lib").display());
    }
    println!("cargo:rerun-if-changed={}", crate_dir.join("src").display());

    let src_hash = hash::tree_hash(&crate_dir, &src).expect("hash the crate sources");
    println!("cargo:rustc-env=FLEET_SRC_HASH={src_hash}");
    for (tool, dir, files) in &bash_dirs {
        let h = hash::tree_hash(dir, files).expect("hash the bash sources");
        let var = tool.to_uppercase().replace('-', "_");
        println!("cargo:rustc-env=FLEET_BASH_HASH_{var}={h}");
    }
}
