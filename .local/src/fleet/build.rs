// Embeds FLEET_SRC_HASH, the hash of this crate's own sources and fleet-store's and fleet-base's, in every front (the
// `front` feature). Paths are relative to the crate, so a build anywhere hashes the same. Always embeds the settings
// Rust shares with a bash lib (bash_vals): CPU_TEMP; fleet-store's build.rs embeds BOARD_KEYS.

#[path = "../fleet-base/build/bash_vals.rs"]
mod bash_vals;
#[path = "../fleet-base/src/hash.rs"]
mod hash;

use bash_vals::{bash_vals, watch};

use std::path::{Path, PathBuf};

/// Every file under `dir`: the `.rs` files and the data they `include_str!` (ask/defaults.conf,
/// ask/usage.txt, fleet-store's queue/usage.txt), so an edit to either changes FLEET_SRC_HASH.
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

/// cpu-temp.sh's throttle point (checks::boot_cause): boot-cause has no bash to source it.
const CPU_TEMP: [(&str, &str); 1] = [("FLEET_HOT_TCTL", "HOT_TCTL")];

fn main() {
    // set-by: cargo, for a build script
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    bash_vals(&crate_dir.join("../../lib/cpu-temp.sh"), &CPU_TEMP);
    // set-by: cargo, when the front feature is on
    if std::env::var_os("CARGO_FEATURE_FRONT").is_some() {
        src_hash(&crate_dir);
    }
}

/// FLEET_SRC_HASH, each source watched, for the fronts only.
fn src_hash(crate_dir: &Path) {
    let base = crate_dir.join("../fleet-base");
    let store = crate_dir.join("../fleet-store");
    let mut src = vec![
        crate_dir.join("Cargo.toml"),
        crate_dir.join("build.rs"),
        base.join("Cargo.toml"),
        store.join("Cargo.toml"),
        store.join("build.rs"),
    ];
    src_files(&crate_dir.join("src"), &mut src);
    src_files(&base.join("src"), &mut src);
    src_files(&base.join("build"), &mut src);
    src_files(&store.join("src"), &mut src);
    for f in &src {
        watch(f);
    }
    // A source added changes the set, not only a file in it; cargo reads a directory with all below it.
    watch(&crate_dir.join("src"));
    watch(&base.join("src"));
    watch(&base.join("build"));
    watch(&store.join("src"));
    let hash = hash::tree_hash(crate_dir, &src).expect("hash the crate sources");
    println!("cargo:rustc-env=FLEET_SRC_HASH={hash}");
}
