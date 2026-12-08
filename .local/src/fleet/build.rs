// Embeds two hashes in every binary: FLEET_SRC_HASH, of this crate's own sources, and
// FLEET_BASH_HASH, of the bash agent-queue it was built against (the front compares the latter to
// the checkout's at run time). Paths are relative to the crate, so a build anywhere hashes the same.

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

fn main() {
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let mut src = vec![crate_dir.join("Cargo.toml"), crate_dir.join("build.rs")];
    rs_files(&crate_dir.join("src"), &mut src);
    let bash_dir = crate_dir.join("../agent-queue");
    let bash = hash::bash_files(&bash_dir)
        .unwrap_or_else(|e| panic!("the bash agent-queue at {}: {e}", bash_dir.display()));

    for f in src.iter().chain(&bash) {
        println!("cargo:rerun-if-changed={}", f.display());
    }
    // A lib added to or removed from the bash tool changes the set, not only a file in it.
    println!("cargo:rerun-if-changed={}", bash_dir.join("lib").display());
    println!("cargo:rerun-if-changed={}", crate_dir.join("src").display());

    let src_hash = hash::tree_hash(&crate_dir, &src).expect("hash the crate sources");
    let bash_hash = hash::tree_hash(&bash_dir, &bash).expect("hash the bash sources");
    println!("cargo:rustc-env=FLEET_SRC_HASH={src_hash}");
    println!("cargo:rustc-env=FLEET_BASH_HASH={bash_hash}");
}
