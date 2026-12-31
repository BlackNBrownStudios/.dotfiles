// The build-script helpers fleet's and fleet-store's build.rs share, each taking it by `#[path]`: a
// build script cannot depend on a lib crate it ships with.

use std::path::Path;

/// Has cargo run this again when `p` changes, and fails the build when there is no `p`: cargo reads a missing path as
/// changed on every build. Why: agent-usage lost its lib/, so every autopull pass compiled this crate anew at 961 MiB (ar-11029).
pub fn watch(p: &Path) {
    assert!(
        p.exists(),
        "build.rs watches {}, which is not there",
        p.display()
    );
    println!("cargo:rerun-if-changed={}", p.display());
}

/// Embeds each `(variable, name)` of the bash lib `lib` as FLEET_<name>, as the lib sets it with none of them in the
/// environment, so that file stays their one home. A lib that leaves one empty fails the build.
// A build script cannot reach the lib's busy_retry, and the bash it runs is never a fresh stub.
#[allow(clippy::disallowed_methods)]
pub fn bash_vals(lib: &Path, vals: &[(&str, &str)]) {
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
