//! One download of a run's fleet-bin a host, shared by every gate on it. Each gate fetched its own copy: on 2026-12-31
//! six ran at once over one 11 MB/s link, three of them for the same run, so each 217M artifact neared the guard
//! (`CI_TIMEOUT`) and #8072 and #8075 were refused four times with green checks. Now one gate downloads at a time and
//! the next that wants that run links what it left.

use std::path::{Path, PathBuf};

use super::gh_in;

/// What the gate reads of the artifact: the program and the git ids of the inputs it was built from.
pub const CORE: &str = "agent-core";
pub const IDS: &str = "fleet-bin.ids";

/// How many runs' agent-core stay for the next gate, newest first. Gates ask for the newest runs of main and of a head.
const KEEP: usize = 20; // mechanism: a bound on the cache's disk

fn dir(root: &Path) -> PathBuf {
    root.join("fleet-bin")
}

/// Puts run ID's agent-core and ids in GOT: linked from the host's copy, else by FETCH, which fills GOT and says why
/// when what it got is no use, so only a build that runs here is shared. The lock is held across FETCH, which bounds
/// itself, and the kernel drops it with a killed gate.
pub fn take(
    root: &Path,
    id: &str,
    got: &Path,
    fetch: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let dir = dir(root);
    let at = |e: std::io::Error| format!("sharing its fleet-bin in {}: {e}", dir.display());
    std::fs::create_dir_all(&dir).map_err(at)?;
    let held = std::fs::File::create(dir.join("lock")).map_err(at)?;
    held.lock().map_err(at)?;
    let ours = dir.join(id);
    if ours.join(IDS).is_file() {
        return link(&ours, got).map_err(at);
    }
    fetch()?;
    link(got, &ours).map_err(at)?;
    prune(&dir).map_err(at)
}

/// The two files of FROM as hard links in a fresh TO, so a pruned copy stays whole for the gate that took it. The ids
/// go last: a copy that has them is complete.
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        std::fs::remove_dir_all(to)?;
    }
    std::fs::create_dir_all(to)?;
    for f in [CORE, IDS] {
        std::fs::hard_link(from.join(f), to.join(f))?;
    }
    Ok(())
}

/// Removes every run in DIR but the `KEEP` shared last.
fn prune(dir: &Path) -> std::io::Result<()> {
    let mut runs = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let e = e?;
        let meta = e.metadata()?;
        if meta.is_dir() {
            runs.push((meta.modified()?, e.path()));
        }
    }
    runs.sort();
    let old = runs.len().saturating_sub(KEEP);
    runs[..old]
        .iter()
        .try_for_each(|(_, run)| std::fs::remove_dir_all(run))
}

/// Run ID's fleet-bin from REPO into GOT. gh stages the artifact as gh-artifact.*.zip in $TMPDIR and leaves it there (41
/// zips, 6.6G in the tmpfs /tmp, which failed agent-land on #8020 with ENOSPC, ar-13054), so its TMPDIR is TMP, a dir
/// of the gate's own, removed after the download and, at any other end, with the gate's dir (`Drop`, `sweep`).
pub fn download(repo: &str, id: &str, got: &Path, tmp: &Path) -> Result<(), String> {
    let _ = std::fs::remove_dir_all(got);
    std::fs::create_dir_all(tmp)
        .map_err(|e| format!("making {} for its download: {e}", tmp.display()))?;
    let to = got.display().to_string();
    let args = [
        "run",
        "download",
        id,
        "-R",
        repo,
        "-n",
        "fleet-bin",
        "-D",
        &to,
    ];
    let done = gh_in(Some(tmp), &args);
    let _ = std::fs::remove_dir_all(tmp);
    done.map(|_| ())
        .map_err(|e| format!("downloading its fleet-bin: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    /// A download that leaves a build in GOT.
    fn build(got: &Path) -> Result<(), String> {
        std::fs::create_dir_all(got).unwrap();
        std::fs::write(got.join(CORE), "core").unwrap();
        std::fs::write(got.join(IDS), "ids").unwrap();
        Ok(())
    }

    #[test]
    fn a_second_gate_takes_the_first_ones_download_and_keeps_it_when_the_shared_copy_goes() {
        let s = Scratch::new("share-once");
        let root = s.0.join("root");
        let (a, b) = (root.join("overlay.1/ci.11"), root.join("overlay.2/ci.11"));
        take(&root, "11", &a, || build(&a)).unwrap();
        take(&root, "11", &b, || panic!("run 11 was downloaded twice")).unwrap();
        std::fs::remove_dir_all(dir(&root)).unwrap();
        assert_eq!(std::fs::read_to_string(b.join(CORE)).unwrap(), "core");
        assert_eq!(std::fs::read_to_string(b.join(IDS)).unwrap(), "ids");
    }

    #[test]
    fn one_gate_downloads_at_a_time() {
        let s = Scratch::new("share-lock");
        let root = s.0.join("root");
        let got = root.join("overlay.1/ci.11");
        let other = || std::fs::File::open(dir(&root).join("lock")).unwrap();
        take(&root, "11", &got, || {
            assert!(
                other().try_lock().is_err(),
                "another gate could download now"
            );
            build(&got)
        })
        .unwrap();
        assert!(other().try_lock().is_ok(), "the lock outlived the download");
    }

    #[test]
    fn a_download_that_failed_is_not_shared() {
        let s = Scratch::new("share-failed");
        let root = s.0.join("root");
        let got = root.join("overlay.1/ci.11");
        let why = take(&root, "11", &got, || {
            build(&got)?;
            Err("built on another arch".into())
        });
        assert_eq!(why, Err("built on another arch".to_string()));
        assert!(!dir(&root).join("11").exists());
        take(&root, "11", &got, || build(&got)).unwrap();
        assert!(dir(&root).join("11").join(IDS).is_file());
    }

    #[test]
    fn only_the_newest_runs_stay() {
        let s = Scratch::new("share-prune");
        let root = s.0.join("root");
        for n in 0..KEEP + 2 {
            let run = dir(&root).join(n.to_string());
            std::fs::create_dir_all(&run).unwrap();
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(n as u64);
            std::fs::File::open(&run).unwrap().set_modified(at).unwrap();
        }
        let got = root.join("overlay.1/ci.new");
        take(&root, "new", &got, || build(&got)).unwrap();
        let has = |id: &str| dir(&root).join(id).is_dir();
        assert!(!has("2") && has("3") && has("new"));
        let runs = std::fs::read_dir(dir(&root)).unwrap().flatten();
        assert_eq!(runs.filter(|e| e.path().is_dir()).count(), KEEP);
    }
}
