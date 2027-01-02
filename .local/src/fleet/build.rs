// Embeds FLEET_SRC_HASH, the hash of this crate's own sources and fleet-base's, in every front (the `front`
// feature). Paths are relative to the crate, so a build anywhere hashes the same. Always embeds the settings
// Rust shares with a bash lib (bash_vals): BOARD_KEYS and CPU_TEMP.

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

/// Embeds each `(variable, name)` of the bash lib `lib` as FLEET_<name>, as the lib sets it with none of them in the
/// environment, so that file stays their one home. A lib that leaves one empty fails the build.
// A build script cannot reach the lib's busy_retry, and the bash it runs is never a fresh stub.
#[allow(clippy::disallowed_methods)]
fn bash_vals(lib: &Path, vals: &[(&str, &str)]) {
    watch(lib);
    let out = std::process::Command::new("bash")
        .args(["--noprofile", "--norc", "-c"])
        .arg(r#"lib=$1; shift; unset "$@"; . "$lib" && for n; do printf '%s\n' "${!n}"; done"#)
        .arg("build")
        .arg(lib)
        .args(vals.iter().map(|(var, _)| var))
        .output()
        .unwrap_or_else(|e| panic!("run bash on {}: {e}", lib.display()));
    let text = String::from_utf8(out.stdout).expect("a bash lib's settings are UTF-8");
    let set: Vec<&str> = text.lines().collect();
    assert!(
        out.status.success() && set.len() == vals.len() && set.iter().all(|v| !v.is_empty()),
        "{} did not give {vals:?}: {}",
        lib.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    for ((_, name), v) in vals.iter().zip(set) {
        println!("cargo:rustc-env=FLEET_{name}={v}");
    }
}

/// board-keys.sh's board, and its watch, row-key and shape EREs (board_keys.rs).
const BOARD_KEYS: [(&str, &str); 6] = [
    ("KPI_BOARD", "KPI_BOARD"),
    ("WATCH_KEY_ERE", "WATCH_KEY_ERE"),
    ("WATCH_ROW_RESERVED_ERE", "WATCH_ROW_RESERVED_ERE"),
    ("BOARD_KEY_ERE", "BOARD_KEY_ERE"),
    ("BOARD_TAGS_ERE", "BOARD_TAGS_ERE"),
    ("SHAPE_TAG_ERE", "SHAPE_TAG_ERE"),
];
/// cpu-temp.sh's throttle point (checks::boot_cause): boot-cause has no bash to source it.
const CPU_TEMP: [(&str, &str); 1] = [("FLEET_HOT_TCTL", "HOT_TCTL")];

fn main() {
    // set-by: cargo, for a build script
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    bash_vals(&crate_dir.join("../../lib/board-keys.sh"), &BOARD_KEYS);
    bash_vals(&crate_dir.join("../../lib/cpu-temp.sh"), &CPU_TEMP);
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
