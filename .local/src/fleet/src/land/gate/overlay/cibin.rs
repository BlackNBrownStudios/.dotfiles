//! One download of a CI run's fleet-bin a machine, shared by every overlay gate that lands on it. Why: three landings of
//! one run each downloaded its 217 MB fleet-bin at once on 2026-12-31 (#7955, ar-13078). Different runs share one
//! host download lock so concurrent cache misses cannot divide the link (ar-13211).

use std::path::Path;
use std::time::{Duration, SystemTime};

/// The directory under the gate's root that keeps one fleet-bin a run, outside the `overlay.*` entries `sweep` removes.
pub const DIR: &str = "ci-bin";
/// How long a kept fleet-bin stays after its download. mechanism: the landings of one run come within hours of its
/// build, and one past this downloads it again.
const KEEP: Duration = Duration::from_secs(24 * 3600);

/// Run ID's fleet-bin in INTO, hard links to the machine's one copy under ROOT/ci-bin/ID, which DOWNLOAD fills (given an
/// empty directory) when no gate has, and kept only when DOWNLOAD says it is whole. Each run has its own lock for
/// readers and writers; a host lock serializes downloads of different runs. Cache hits need only the run lock.
pub fn fetch(
    root: &Path,
    id: &str,
    into: &Path,
    download: &dyn Fn(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let dir = root.join(DIR);
    std::fs::create_dir_all(&dir).map_err(|e| format!("making {}: {e}", dir.display()))?;
    prune(&dir, id);
    let _held = agent_core::files::flock(&dir.join(format!("{id}.lock")))
        .map(Held)
        .map_err(|e| format!("locking the kept fleet-bin of run {id}: {e}"))?;
    let kept = dir.join(id);
    if !kept.join("fleet-bin.ids").is_file() {
        let _download = agent_core::files::flock(&dir.join("download.lock"))
            .map(Held)
            .map_err(|e| format!("locking the host fleet-bin download: {e}"))?;
        let _ = std::fs::remove_dir_all(&kept);
        let part = dir.join(format!("{id}.part.{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&part);
        std::fs::create_dir_all(&part).map_err(|e| format!("making {}: {e}", part.display()))?;
        // A real move: the whole download becomes the kept copy at once, so no gate links a half-written one.
        #[allow(clippy::disallowed_methods)]
        let keep = |()| std::fs::rename(&part, &kept).map_err(|e| format!("keeping it: {e}"));
        if let Err(e) = download(&part).and_then(keep) {
            let _ = std::fs::remove_dir_all(&part);
            return Err(e);
        }
    }
    let _ = std::fs::remove_dir_all(into);
    link(&kept, into).map_err(|e| format!("linking the kept fleet-bin of run {id}: {e}"))
}

/// A run's lock or the host's download lock, unlocked when it drops. Why: a close alone leaves it held while a child another thread forked still has
/// the descriptor (until its exec), and `prune` then skipped a copy no gate was reading (ar-13078).
struct Held(std::fs::File);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// FROM's files hard-linked into TO, which it makes; a fleet-bin is flat.
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        std::fs::hard_link(e.path(), to.join(e.file_name()))?;
    }
    Ok(())
}

/// Every kept fleet-bin in DIR but ID's older than `KEEP`, and a part a dead gate left, each removed only when its lock is
/// free, so a gate reading one never loses it.
fn prune(dir: &Path, id: &str) {
    let old = |p: &Path| {
        p.metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > KEEP)
    };
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let run = name.split('.').next().unwrap_or_default().to_string();
        if run == id || name.ends_with(".lock") || !old(&e.path()) {
            continue;
        }
        let Ok(lock) = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join(format!("{run}.lock")))
        else {
            continue;
        };
        if lock.try_lock().is_ok() {
            // What cannot be removed is tried again by the next gate.
            let _ = std::fs::remove_dir_all(e.path());
            let _ = std::fs::remove_file(dir.join(format!("{run}.lock")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Barrier};

    fn fill(d: &Path) -> Result<(), String> {
        std::fs::write(d.join("agent-core"), "core").unwrap();
        std::fs::write(d.join("fleet-bin.ids"), "x86_64\n").unwrap();
        Ok(())
    }

    #[test]
    fn three_landings_of_one_run_at_once_download_its_fleet_bin_once() {
        // ar-13078: #7955's three landings each downloaded the run's 217 MB fleet-bin.
        let s = Scratch::new("cibin-three");
        let root = s.0.join("agent-land");
        let downloads = Arc::new(AtomicUsize::new(0));
        let start = Arc::new(Barrier::new(3));
        let gates: Vec<_> = (0..3)
            .map(|n| {
                let (root, downloads, start) = (root.clone(), downloads.clone(), start.clone());
                std::thread::spawn(move || {
                    let into = root.join(format!("overlay.{n}/ci.11"));
                    start.wait();
                    fetch(&root, "11", &into, &|d| {
                        downloads.fetch_add(1, Ordering::SeqCst);
                        fill(d)
                    })
                    .map(|()| into)
                })
            })
            .collect();
        for g in gates {
            let into = g.join().unwrap().unwrap();
            assert_eq!(
                std::fs::read_to_string(into.join("agent-core")).unwrap(),
                "core"
            );
            assert!(into.join("fleet-bin.ids").is_file());
        }
        assert_eq!(downloads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn different_runs_hold_the_same_host_lock_through_their_downloads() {
        let s = Scratch::new("cibin-host");
        let root = s.0.join("agent-land");
        let active = AtomicUsize::new(0);
        let start = Barrier::new(3);
        std::thread::scope(|scope| {
            for id in ["11", "12", "13"] {
                let (root, active, start) = (&root, &active, &start);
                scope.spawn(move || {
                    start.wait();
                    fetch(root, id, &root.join(format!("overlay.{id}/ci")), &|d| {
                        let other = std::fs::File::open(root.join(DIR).join("download.lock"))
                            .expect("the host lock exists before downloading");
                        assert!(other.try_lock().is_err(), "another run could download now");
                        assert_eq!(active.fetch_add(1, Ordering::SeqCst), 0);
                        fill(d)?;
                        assert_eq!(active.fetch_sub(1, Ordering::SeqCst), 1);
                        Ok(())
                    })
                    .unwrap();
                });
            }
        });
    }

    #[test]
    fn a_cached_run_does_not_wait_for_another_runs_download() {
        let s = Scratch::new("cibin-hit");
        let root = s.0.join("agent-land");
        fetch(&root, "11", &root.join("overlay.1/ci.11"), &fill).unwrap();
        let _held = agent_core::files::flock(&root.join(DIR).join("download.lock")).unwrap();
        let into = root.join("overlay.2/ci.11");
        fetch(&root, "11", &into, &|_| {
            panic!("a cached run downloaded again")
        })
        .unwrap();
        assert!(into.join("agent-core").is_file());
    }

    #[test]
    fn a_failed_download_keeps_nothing_and_the_next_gate_downloads_again() {
        let s = Scratch::new("cibin-failed");
        let root = s.0.join("agent-land");
        let into = root.join("overlay.1/ci.11");
        let got = fetch(&root, "11", &into, &|d| {
            std::fs::write(d.join("agent-core"), "half").unwrap();
            Err("cut".into())
        });
        assert_eq!(got, Err("cut".into()));
        let kept: Vec<_> = std::fs::read_dir(root.join(DIR))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(kept.len(), 2);
        assert!(kept.contains(&"11.lock".to_string()));
        assert!(kept.contains(&"download.lock".to_string()));
        let downloads = AtomicUsize::new(0);
        fetch(&root, "11", &into, &|d| {
            downloads.fetch_add(1, Ordering::SeqCst);
            fill(d)
        })
        .unwrap();
        assert_eq!(downloads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_dropped_lock_is_free_though_a_forked_child_still_has_its_descriptor() {
        let s = Scratch::new("cibin-held");
        let path = s.0.join("10.lock");
        let held = Held(agent_core::files::flock(&path).unwrap());
        // A clone shares the lock's open file, as a fork's copy does.
        let _child = held.0.try_clone().unwrap();
        drop(held);
        assert!(std::fs::File::open(&path).unwrap().try_lock().is_ok());
    }

    #[test]
    fn a_kept_fleet_bin_past_its_day_goes_when_another_run_is_fetched() {
        let s = Scratch::new("cibin-prune");
        let root = s.0.join("agent-land");
        fetch(&root, "10", &root.join("overlay.1/ci.10"), &fill).unwrap();
        let old = SystemTime::now() - KEEP - Duration::from_secs(60);
        std::fs::File::open(root.join(DIR).join("10"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        fetch(&root, "11", &root.join("overlay.1/ci.11"), &fill).unwrap();
        assert!(!root.join(DIR).join("10").exists());
        assert!(root.join(DIR).join("11/agent-core").is_file());
        // The gate's own link outlives the kept copy.
        assert!(root.join("overlay.1/ci.10/agent-core").is_file());
    }
}
