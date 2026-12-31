// Embeds the hashes in every front (the `front` feature): FLEET_SRC_HASH, of this crate's own
// sources and fleet-store's and fleet-base's, and one FLEET_BASH_HASH_<TOOL> per tool, of the bash tool it was built against (a front
// compares its own tool's to the checkout's at run time). Paths are relative to the crate, so a
// build anywhere hashes the same. TOOLS is the one list: front::bash_hash names the same tools.
// Without `front` (hub-core's lib) none are embedded or watched, so a bash edit leaves that build
// alone. Always embeds the settings Rust shares with a bash lib (bash_vals): PR_CI, PROJECT_NAME and CPU_TEMP;
// fleet-store's build.rs embeds BOARD_KEYS.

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

const TOOLS: [&str; 3] = ["fleet-bench", "fleet-dispatch", "fleet-triage"];

/// pr-ci.sh's settings for the reading of a PR's checks (pr_ci.rs): fleet-sessions and agent-land have no bash to export them.
const PR_CI: [(&str, &str); 3] = [
    ("PR_CI_NO_VERDICT", "PR_CI_NO_VERDICT"),
    ("REVIEW_CONTEXT", "REVIEW_CONTEXT"),
    ("PR_CI_HOOK_CUT_S", "PR_CI_HOOK_CUT_S"),
];
/// project-name.sh's first day of the release notes (release_state::refresh's facts).
const PROJECT_NAME: [(&str, &str); 1] = [("RELEASE_NOTES_SINCE", "RELEASE_NOTES_SINCE")];
/// cpu-temp.sh's throttle point (checks::boot_cause): boot-cause has no bash to source it.
const CPU_TEMP: [(&str, &str); 1] = [("FLEET_HOT_TCTL", "HOT_TCTL")];

fn main() {
    // set-by: cargo, for a build script
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    bash_vals(&crate_dir.join("../../lib/pr-ci.sh"), &PR_CI);
    bash_vals(
        &crate_dir.join("../../../.config/shared-hooks/project-name.sh"),
        &PROJECT_NAME,
    );
    bash_vals(&crate_dir.join("../../lib/cpu-temp.sh"), &CPU_TEMP);
    // set-by: cargo, when the front feature is on
    if std::env::var_os("CARGO_FEATURE_FRONT").is_some() {
        front_hashes(&crate_dir);
    }
}

/// FLEET_SRC_HASH and one FLEET_BASH_HASH_<TOOL> per tool, each watched, for the fronts only.
fn front_hashes(crate_dir: &Path) {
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
        watch(f);
    }
    // A source added to a bash tool changes the set, not only a file in it; cargo reads a directory with all below it.
    for (_, dir, _) in &bash_dirs {
        watch(dir);
    }
    watch(&crate_dir.join("src"));
    watch(&base.join("src"));
    watch(&base.join("build"));
    watch(&store.join("src"));

    let src_hash = hash::tree_hash(crate_dir, &src).expect("hash the crate sources");
    println!("cargo:rustc-env=FLEET_SRC_HASH={src_hash}");
    for (tool, dir, files) in &bash_dirs {
        let h = hash::tree_hash(dir, files).expect("hash the bash sources");
        let var = tool.to_uppercase().replace('-', "_");
        println!("cargo:rustc-env=FLEET_BASH_HASH_{var}={h}");
    }
}
