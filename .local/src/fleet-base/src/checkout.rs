//! Where this binary's checkout is, found from the binary itself, and the settings of that checkout.

use std::path::{Path, PathBuf};

/// This binary's file, to run it again: Err once a deploy removed it, so a caller can fall back
/// to the tool on PATH. A caller that only finds its checkout by the path reads [`own_path`].
pub fn own_exe() -> std::io::Result<PathBuf> {
    own_path()?.canonicalize()
}

/// Where this binary is or was, canonical: how a run finds its checkout. A deploy can remove the
/// file under a long run, which must still find it (ar-11429: a merge queue wait whose target
/// folder went could not write its item).
#[allow(clippy::disallowed_methods)] // the one reader of current_exe, which strips the suffix
pub fn own_path() -> std::io::Result<PathBuf> {
    exe_path(&std::env::current_exe()?)
}

/// The path in `/proc/self/exe`'s text, which reads `<path> (deleted)` once the file is replaced
/// or removed under a running process. That path is canonical already and may name nothing now.
fn exe_path(exe: &Path) -> std::io::Result<PathBuf> {
    match exe.to_string_lossy().strip_suffix(" (deleted)") {
        Some(gone) => Ok(PathBuf::from(gone)),
        None => exe.canonicalize(),
    }
}

/// `<checkout>/.local`, from this binary at `<checkout>/.local/src/target/release/<bin>`:
/// the shared bash libs sit in its `lib/`. Resolved from the binary, never from
/// a path baked in at build time, so a CI artifact built in one checkout runs in another.
pub fn local() -> Result<PathBuf, String> {
    local_of(&own_path().map_err(|e| format!("cannot resolve its own path: {e}"))?)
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

#[cfg(test)]
mod tests {
    use super::{exe_path, local_of};
    use crate::test_util::{write, Scratch};
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn a_binary_deleted_under_its_run_still_names_its_path_and_checkout() {
        let s = Scratch::new("deleted");
        let exe = s.0.join(".local/src/target/release/fleet-bench");
        write(&exe, "");
        fs::create_dir_all(s.0.join(".local/lib")).unwrap();
        assert_eq!(exe_path(&exe).unwrap(), exe);
        fs::remove_dir_all(s.0.join(".local/src/target")).unwrap();
        let gone = PathBuf::from(format!("{} (deleted)", exe.display()));
        assert_eq!(exe_path(&gone).unwrap(), exe);
        assert_eq!(local_of(&exe).unwrap(), s.0.join(".local"));
        // NEGATIVE CONTROL: a path the kernel does not call deleted must exist
        assert!(exe_path(&exe).is_err());
    }
}
