//! CI's builds, kept on this host (ar-13295): each landing asked whether a tests.yml run kept its `fleet-bin` and
//! downloaded it again, 2019 artifact reads and 158 downloads of about 60 runs in the hour to 22:20 on 2026-12-31, and
//! every one spent the App's calls. A build never changes once its run uploads it, so the first gate to fetch one
//! leaves its agent-core and fleet-bin.ids under ROOT/fleet-bin/<run id>, and a gate that finds them asks GitHub nothing.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use super::{gh_in, Conf};
use crate::land::gate::ctx::out_or_why;

/// The directory under the gate's cache. Not `overlay*`, which the gate's sweep takes.
pub(super) const DIR: &str = "fleet-bin";
/// Stable host lock, kept outside the expiring run entries.
const DOWNLOAD_LOCK: &str = "download.lock";
/// What a gate reads of the artifact: the rest is not kept.
const FILES: [&str; 2] = ["agent-core", "fleet-bin.ids"];
/// How long a build no gate has asked for stays.
const KEEP: Duration = Duration::from_secs(12 * 3600); // mechanism: about 400 runs at 9 MB each, 4 GB of cache

fn place(root: &Path, id: &str) -> PathBuf {
    root.join(DIR).join(id)
}

/// Run ID's build when this host keeps it, its age starting over.
pub(super) fn kept(root: &Path, id: &str) -> Option<PathBuf> {
    let dir = place(root, id);
    let used = std::fs::File::open(&dir).and_then(|d| d.set_modified(SystemTime::now()));
    used.is_ok().then_some(dir)
}

/// Run ID's build, downloaded through SCRATCH, this gate's own dir, when the host keeps none. One gate downloads it
/// while the others wait. Different runs share one host download lock; cached runs need neither download nor host lock.
pub(super) fn fetch(conf: &Conf, scratch: &Path, id: &str) -> Result<PathBuf, String> {
    if let Some(dir) = kept(&conf.root, id) {
        return Ok(dir);
    }
    let dir = place(&conf.root, id);
    let making = |e: std::io::Error| format!("keeping its fleet-bin in {}: {e}", dir.display());
    std::fs::create_dir_all(conf.root.join(DIR)).map_err(making)?;
    let _lock = agent_core::files::flock(&dir.with_extension("lock")).map_err(making)?;
    if let Some(dir) = kept(&conf.root, id) {
        return Ok(dir);
    }
    let host = agent_core::files::flock(&conf.root.join(DIR).join(DOWNLOAD_LOCK))
        .map_err(|e| format!("locking the host fleet-bin download: {e}"))?;
    let got = download(conf, scratch, id);
    host.unlock()
        .map_err(|e| format!("unlocking the host fleet-bin download: {e}"))?;
    let got = got?;
    #[allow(
        clippy::disallowed_methods,
        reason = "moves a whole downloaded build into the kept ones, so no gate sees half of one"
    )]
    std::fs::rename(&got, &dir).map_err(making)?;
    Ok(dir)
}

/// Run ID's artifact in SCRATCH/ci.<id>, only FILES of it, its agent-core proven to run when built for this machine.
fn download(conf: &Conf, scratch: &Path, id: &str) -> Result<PathBuf, String> {
    let all = scratch.join(format!("all.{id}"));
    let _ = std::fs::remove_dir_all(&all);
    // gh stages the artifact as gh-artifact.*.zip in $TMPDIR and leaves it there (41 zips, 6.6G in the tmpfs
    // /tmp, which failed agent-land on #8020 with ENOSPC, ar-13054), so its TMPDIR is this gate's own dir,
    // removed after the download and, at any other end, with the gate's dir (`Drop`, `sweep`).
    let tmp = scratch.join(format!("tmp.{id}"));
    std::fs::create_dir_all(&tmp)
        .map_err(|e| format!("making {} for its download: {e}", tmp.display()))?;
    let to = all.display().to_string();
    let args = [
        "run",
        "download",
        id,
        "-R",
        &conf.repo,
        "-n",
        "fleet-bin",
        "-D",
        &to,
    ];
    let done = gh_in(&tmp, &args);
    let _ = std::fs::remove_dir_all(&tmp);
    done.map_err(|e| format!("downloading its fleet-bin: {e}"))?;
    let core = all.join(FILES[0]);
    std::fs::set_permissions(&core, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("its agent-core: {e}"))?;
    let got = scratch.join(format!("ci.{id}"));
    let _ = std::fs::remove_dir_all(&got);
    std::fs::create_dir_all(&got).map_err(|e| format!("making {}: {e}", got.display()))?;
    for f in FILES {
        #[allow(
            clippy::disallowed_methods,
            reason = "moves a downloaded file out of the artifact, whose rest is dropped"
        )]
        std::fs::rename(all.join(f), got.join(f))
            .map_err(|_| format!("its fleet-bin has no {f}"))?;
    }
    let _ = std::fs::remove_dir_all(&all);
    // Kept, a build that does not run would refuse every landing of its run until KEEP (ar-13078). One built for another
    // machine is kept: it is refused the same way however often it is downloaded.
    if built_here(&ids(&got)?).is_ok() {
        runs(&got)?;
    }
    Ok(got)
}

/// The fleet-bin.ids of the build in DIR.
pub(super) fn ids(dir: &Path) -> Result<String, String> {
    std::fs::read_to_string(dir.join(FILES[1]))
        .map_err(|_| "its fleet-bin has no fleet-bin.ids".to_string())
}

/// Whether IDS (`fleet-bin.sh ids`, its first line the machine) were built for this machine; Err says where they were.
pub(super) fn built_here(ids: &str) -> Result<(), String> {
    let arch = ids
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default()
        .trim();
    if arch == std::env::consts::ARCH {
        Ok(())
    } else {
        Err(format!("built on {arch}, not {}", std::env::consts::ARCH))
    }
}

/// The agent-core of the build in DIR, once its `--version` runs.
pub(super) fn runs(dir: &Path) -> Result<PathBuf, String> {
    let core = dir.join(FILES[0]);
    out_or_why(Command::new(&core).arg("--version"))
        .map_err(|e| format!("its agent-core --version failed: {e}"))?;
    Ok(core)
}

/// Removes each build, and each lock, that no gate has asked for in KEEP.
pub(super) fn sweep(root: &Path) {
    for e in std::fs::read_dir(root.join(DIR))
        .into_iter()
        .flatten()
        .flatten()
    {
        // Never unlink the host lock: a waiter must lock the same inode as a new gate.
        if e.file_name() == DOWNLOAD_LOCK {
            continue;
        }
        let used = e.metadata().and_then(|m| m.modified()).ok();
        if used.is_some_and(|t| t.elapsed().is_ok_and(|age| age > KEEP)) {
            let _ = std::fs::remove_dir_all(e.path()).or_else(|_| std::fs::remove_file(e.path()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_build_goes_once_no_gate_has_asked_for_it_in_its_time_and_asking_starts_it_over() {
        let root = agent_core::files::private_temp_dir("fleet-bin-sweep").expect("a temp dir");
        for id in ["11", "12"] {
            let d = place(&root, id);
            std::fs::create_dir_all(&d).expect("a build");
            let old = SystemTime::now() - KEEP - Duration::from_secs(60);
            std::fs::File::open(&d)
                .and_then(|f| f.set_modified(old))
                .expect("an old build");
        }
        let lock = agent_core::files::flock(&root.join(DIR).join(DOWNLOAD_LOCK)).unwrap();
        lock.set_modified(SystemTime::now() - KEEP - Duration::from_secs(60))
            .unwrap();
        assert_eq!(kept(&root, "11"), Some(place(&root, "11")));
        sweep(&root);
        let other = std::fs::File::open(root.join(DIR).join(DOWNLOAD_LOCK)).unwrap();
        assert!(matches!(
            other.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        lock.unlock().unwrap();
        assert!(place(&root, "11").is_dir());
        assert_eq!(kept(&root, "12"), None);
        std::fs::remove_dir_all(&root).expect("the temp dir goes");
    }
}
