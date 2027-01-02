// Embeds FLEET_SRC_HASH, the hash of this crate's own sources and fleet-base's, in every front (the `front`
// feature). Paths are relative to the crate, so a build anywhere hashes the same.

#[path = "../fleet-base/src/hash.rs"]
mod hash;

use std::path::{Path, PathBuf};

/// Has cargo run this again when `p` changes, and fails the build when there is no `p`: cargo reads a missing path as
/// changed on every build. Why: agent-usage lost its lib/, so every autopull pass compiled this crate anew at 961 MiB (ar-11029).
fn watch(p: &Path) {
    assert!(
        p.exists(),
        "build.rs watches {}, which is not there",
        p.display()
    );
    println!("cargo:rerun-if-changed={}", p.display());
}

/// Every file under `dir`: the `.rs` files and the data they `include_str!` (ask/defaults.conf,
/// ask/usage.txt, queue/usage.txt), so an edit to either changes FLEET_SRC_HASH.
fn src_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            src_files(&p, out);
        } else {
            out.push(p);
        }
    }
}

fn main() {
    // set-by: cargo, for a build script
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    // set-by: cargo, when the front feature is on
    if std::env::var_os("CARGO_FEATURE_FRONT").is_some() {
        src_hash(&crate_dir);
    }
}

/// FLEET_SRC_HASH, each source watched, for the fronts only.
fn src_hash(crate_dir: &Path) {
    let base = crate_dir.join("../fleet-base");
    let mut src = vec![
        crate_dir.join("Cargo.toml"),
        crate_dir.join("build.rs"),
        base.join("Cargo.toml"),
    ];
    src_files(&crate_dir.join("src"), &mut src);
    src_files(&base.join("src"), &mut src);
    for f in &src {
        watch(f);
    }
    // A source added changes the set, not only a file in it; cargo reads a directory with all below it.
    watch(&crate_dir.join("src"));
    watch(&base.join("src"));
    let hash = hash::tree_hash(crate_dir, &src).expect("hash the crate sources");
    println!("cargo:rustc-env=FLEET_SRC_HASH={hash}");
}
