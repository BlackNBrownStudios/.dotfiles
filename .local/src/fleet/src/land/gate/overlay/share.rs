//! One download of a run's fleet-bin a host, shared by every gate on it. Each gate fetched its own copy: on 2026-12-31
//! six ran at once over one 11 MB/s link, three of them for the same run, so each 217M artifact neared its guard and
//! #8072 and #8075 were refused with green checks. Now one gate downloads at a time and the next that wants that run
//! links what it left.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::{gh_in, stopped, Conf, DOWNLOAD_TIMEOUT};

/// What the gate reads of the artifact: the program and the git ids of the inputs it was built from.
pub const CORE: &str = "agent-core";
pub const IDS: &str = "fleet-bin.ids";

/// How many runs' agent-core stay for the next gate, newest first. Gates ask for the newest runs of main and of a head.
const KEEP: usize = 20; // mechanism: a bound on the cache's disk

fn dir(root: &Path) -> PathBuf {
    root.join("fleet-bin")
}

/// Puts run ID's agent-core and ids in GOT: linked from the host's copy when that passes CHECK, which reads GOT, else by
/// FETCH, which fills GOT, and shared once CHECK passes. So a broken copy is replaced by the next gate, and a gate whose
/// run is here never waits. The lock is held across FETCH, which bounds itself, and the kernel drops it with a killed
/// gate. A gate that waited through a download stopped at its guard takes that answer: on a stalled link each gate in
/// the line would else spend the guard again.
pub fn take(
    conf: &Conf,
    id: &str,
    got: &Path,
    check: impl Fn() -> Result<(), String>,
    fetch: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let dir = dir(&conf.root);
    let at = |e: std::io::Error| format!("sharing its fleet-bin in {}: {e}", dir.display());
    let ours = dir.join(id);
    let here = || ours.join(IDS).is_file() && link(&ours, got).is_ok() && check().is_ok();
    if here() {
        return Ok(());
    }
    std::fs::create_dir_all(&dir).map_err(at)?;
    let lock = std::fs::File::create(dir.join("lock")).map_err(at)?;
    let asked = SystemTime::now();
    if lock.try_lock().is_err() {
        conf.say(format!(
            "overlay: another landing is downloading a CI build, so run {id}'s waits for it"
        ));
        lock.lock().map_err(at)?;
    }
    if here() {
        return Ok(());
    }
    let stop = dir.join("stopped");
    if stop
        .metadata()
        .and_then(|m| m.modified())
        .is_ok_and(|t| t >= asked)
    {
        let why = std::fs::read_to_string(&stop).map_err(at)?;
        return Err(format!("waited for another landing's download: {why}"));
    }
    let done = fetch().and_then(|()| check());
    if let Err(why) = &done {
        if why.contains(&stopped(DOWNLOAD_TIMEOUT)) {
            std::fs::write(&stop, why).map_err(at)?;
        }
    }
    done?;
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
    use super::super::flow::conf;
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::time::Duration;

    /// A gate's conf under S, and the dir it takes run 11 in.
    fn gate(s: &Scratch, n: u32) -> (Conf, PathBuf) {
        let root = s.0.join("root");
        let got = root.join(format!("overlay.{n}/ci.11"));
        (conf("", "", root), got)
    }

    /// A download that leaves a build in GOT.
    fn build(got: &Path) -> Result<(), String> {
        std::fs::create_dir_all(got).unwrap();
        std::fs::write(got.join(CORE), "core").unwrap();
        std::fs::write(got.join(IDS), "ids").unwrap();
        Ok(())
    }

    /// GOT holds a whole build.
    fn whole(got: &Path) -> Result<(), String> {
        match std::fs::read_to_string(got.join(CORE)) {
            Ok(core) if core == "core" => Ok(()),
            other => Err(format!("a broken build: {other:?}")),
        }
    }

    #[test]
    fn a_second_gate_takes_the_first_ones_download_with_no_wait_and_keeps_it_when_the_shared_copy_goes(
    ) {
        let s = Scratch::new("share-once");
        let ((c, a), (_, b)) = (gate(&s, 1), gate(&s, 2));
        take(&c, "11", &a, || whole(&a), || build(&a)).unwrap();
        // Another gate downloads some other run meanwhile; a take that asked for the lock would hang here.
        let busy = std::fs::File::open(dir(&c.root).join("lock")).unwrap();
        busy.lock().unwrap();
        take(&c, "11", &b, || whole(&b), || panic!("downloaded twice")).unwrap();
        std::fs::remove_dir_all(dir(&c.root)).unwrap();
        assert_eq!(whole(&b), Ok(()));
        assert!(b.join(IDS).is_file());
    }

    #[test]
    fn one_gate_downloads_at_a_time() {
        let s = Scratch::new("share-lock");
        let (c, got) = gate(&s, 1);
        let other = || std::fs::File::open(dir(&c.root).join("lock")).unwrap();
        let fetch = || {
            assert!(other().try_lock().is_err(), "another could download now");
            build(&got)
        };
        take(&c, "11", &got, || whole(&got), fetch).unwrap();
        assert!(other().try_lock().is_ok(), "the lock outlived the download");
    }

    #[test]
    fn a_broken_shared_copy_is_downloaded_again_and_replaced() {
        let s = Scratch::new("share-broken");
        let (c, got) = gate(&s, 1);
        let ours = dir(&c.root).join("11");
        for core in [Some(""), None] {
            let _ = std::fs::remove_dir_all(&ours);
            build(&ours).unwrap();
            match core {
                Some(text) => std::fs::write(ours.join(CORE), text).unwrap(),
                None => std::fs::remove_file(ours.join(CORE)).unwrap(),
            }
            take(&c, "11", &got, || whole(&got), || build(&got)).unwrap();
            assert_eq!(whole(&ours), Ok(()));
        }
    }

    #[test]
    fn a_build_that_fails_its_check_is_not_shared() {
        let s = Scratch::new("share-failed");
        let (c, got) = gate(&s, 1);
        let why = take(
            &c,
            "11",
            &got,
            || Err("another arch".into()),
            || build(&got),
        );
        assert_eq!(why, Err("another arch".to_string()));
        assert!(!dir(&c.root).join("11").exists());
    }

    #[test]
    fn a_gate_that_waited_through_a_stopped_download_takes_its_answer_and_a_later_one_tries_again()
    {
        let s = Scratch::new("share-stopped");
        let (c, got) = gate(&s, 1);
        let stop = dir(&c.root).join("stopped");
        let why = take(
            &c,
            "11",
            &got,
            || whole(&got),
            || Err(stopped(DOWNLOAD_TIMEOUT)),
        );
        assert_eq!(why, Err(stopped(DOWNLOAD_TIMEOUT)));
        let stamp = |t: SystemTime| {
            let f = std::fs::File::options().write(true).open(&stop).unwrap();
            f.set_modified(t).unwrap();
        };
        // Stopped after this gate asked, as it is for one that waited.
        stamp(SystemTime::now() + Duration::from_secs(600));
        let why = take(&c, "11", &got, || whole(&got), || panic!("tried again"));
        assert!(why.unwrap_err().contains(&stopped(DOWNLOAD_TIMEOUT)));
        stamp(SystemTime::now() - Duration::from_secs(600));
        take(&c, "11", &got, || whole(&got), || build(&got)).unwrap();
    }

    #[test]
    fn only_the_newest_runs_stay() {
        let s = Scratch::new("share-prune");
        let (c, got) = gate(&s, 1);
        for n in 0..KEEP + 2 {
            let run = dir(&c.root).join(n.to_string());
            std::fs::create_dir_all(&run).unwrap();
            let at = SystemTime::UNIX_EPOCH + Duration::from_secs(n as u64);
            std::fs::File::open(&run).unwrap().set_modified(at).unwrap();
        }
        take(&c, "new", &got, || whole(&got), || build(&got)).unwrap();
        let has = |id: &str| dir(&c.root).join(id).is_dir();
        assert!(!has("2") && has("3") && has("new"));
        let runs = std::fs::read_dir(dir(&c.root)).unwrap().flatten();
        assert_eq!(runs.filter(|e| e.path().is_dir()).count(), KEEP);
    }
}
