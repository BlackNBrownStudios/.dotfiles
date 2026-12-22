//! Where this binary's checkout is, found from the binary itself, and the settings of that checkout.

use std::path::{Path, PathBuf};

/// This binary's own path, canonical. `/proc/self/exe` reads `<path> (deleted)` once a rebuild
/// replaces the file under a running process, so the suffix goes and the path names the new build.
#[allow(clippy::disallowed_methods)] // the one reader of current_exe, which strips the suffix
pub fn own_exe() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    let text = exe.to_string_lossy();
    PathBuf::from(text.strip_suffix(" (deleted)").unwrap_or(&text)).canonicalize()
}

/// `<checkout>/.local`, from this binary at `<checkout>/.local/src/target/release/<bin>`:
/// the shared bash libs sit in its `lib/`. Resolved from the binary, as `bash_dir` resolves a tool.
pub fn local() -> Result<PathBuf, String> {
    local_of(&own_exe().map_err(|e| format!("cannot resolve its own path: {e}"))?)
}

/// [`local`] of the binary at `exe`.
pub fn local_of(exe: &Path) -> Result<PathBuf, String> {
    match exe.ancestors().nth(4) {
        Some(l) if l.join("lib").is_dir() => Ok(l.to_path_buf()),
        _ => Err(format!(
            "{} is not under <checkout>/.local/src/target/release, so no shared lib can be found",
            exe.display()
        )),
    }
}

/// The settings layer of this binary's checkout; Err says why.
pub fn settings() -> Result<agent_core::settings::Settings, String> {
    agent_core::settings::Settings::from_env(&agent_core::settings::checkout(&local()?))
}
