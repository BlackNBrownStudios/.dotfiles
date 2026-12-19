// Embeds the hashes in every front (the `front` feature): FLEET_SRC_HASH, of this crate's own
// sources, and one FLEET_BASH_HASH_<TOOL> per tool, of the bash tool it was built against (a front
// compares its own tool's to the checkout's at run time). Paths are relative to the crate, so a
// build anywhere hashes the same. TOOLS is the one list: front::bash_hash names the same tools.
// Without `front` (hub-core's lib) none are embedded or watched, so a bash edit leaves that build
// alone. Always embeds board-keys.sh's two watch EREs (watch_eres), which bench::routes reads.

#[path = "src/hash.rs"]
mod hash;

use std::path::{Path, PathBuf};

/// Every file under `dir`: the `.rs` files and the data they `include_str!` (ask/defaults.conf,
/// ask/usage.txt), so an edit to either changes FLEET_SRC_HASH.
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

const TOOLS: [&str; 6] = [
    "agent-land",
    "agent-queue",
    "claude-acct",
    "fleet-bench",
    "fleet-dispatch",
    "fleet-sessions",
];

/// FLEET_WATCH_KEY_ERE and FLEET_WATCH_ROW_RESERVED_ERE: board-keys.sh's two EREs as bash expands
/// them, so that file stays their one home (routes::WATCH_KEY_ERE).
// A build script cannot reach the lib's busy_retry, and the bash it runs is never a fresh stub.
#[allow(clippy::disallowed_methods)]
fn watch_eres(keys: &Path) {
    println!("cargo:rerun-if-changed={}", keys.display());
    let out = std::process::Command::new("bash")
        .args(["--noprofile", "--norc", "-c"])
        .arg(r#". "$1" && printf '%s\n%s\n' "$WATCH_KEY_ERE" "$WATCH_ROW_RESERVED_ERE""#)
        .arg("build")
        .arg(keys)
        .output()
        .unwrap_or_else(|e| panic!("run bash on {}: {e}", keys.display()));
    let text = String::from_utf8(out.stdout).expect("board-keys.sh EREs are UTF-8");
    let eres: Vec<&str> = text.lines().collect();
    assert!(
        out.status.success() && eres.len() == 2 && eres.iter().all(|e| !e.is_empty()),
        "{} gave no WATCH_KEY_ERE and WATCH_ROW_RESERVED_ERE: {}",
        keys.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    println!("cargo:rustc-env=FLEET_WATCH_KEY_ERE={}", eres[0]);
    println!("cargo:rustc-env=FLEET_WATCH_ROW_RESERVED_ERE={}", eres[1]);
}

fn main() {
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    watch_eres(&crate_dir.join("../../lib/board-keys.sh"));
    if std::env::var_os("CARGO_FEATURE_FRONT").is_some() {
        front_hashes(&crate_dir);
    }
}

/// FLEET_SRC_HASH and one FLEET_BASH_HASH_<TOOL> per tool, each watched, for the fronts only.
fn front_hashes(crate_dir: &Path) {
    let mut src = vec![crate_dir.join("Cargo.toml"), crate_dir.join("build.rs")];
    src_files(&crate_dir.join("src"), &mut src);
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

    let src_hash = hash::tree_hash(crate_dir, &src).expect("hash the crate sources");
    println!("cargo:rustc-env=FLEET_SRC_HASH={src_hash}");
    for (tool, dir, files) in &bash_dirs {
        let h = hash::tree_hash(dir, files).expect("hash the bash sources");
        let var = tool.to_uppercase().replace('-', "_");
        println!("cargo:rustc-env=FLEET_BASH_HASH_{var}={h}");
    }
}
