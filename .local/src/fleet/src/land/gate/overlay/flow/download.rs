//! The download of a run's fleet-bin: where gh stages it, and that one gate's copy serves the next.

use super::*;

#[test]
fn the_fleet_bin_download_stages_its_zip_in_a_per_run_cache_dir_that_is_gone_once_the_gate_ends() {
    // ar-13054: gh left gh-artifact.*.zip in the tmpfs /tmp, 6.6G of them, and #8020 failed with ENOSPC
    let mut f = Fx::new("ov-ci-tmp");
    core_head(&f);
    let s = script();
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    let fleet = g(&f.public, &["rev-parse", "HEAD:.local/src/fleet"]);
    s.ok("actions/artifacts?name=fleet-bin", &format!("{head} 11"));
    s.ok("actions/workflows/tests.yml/runs", "");
    let root = f.root();
    let staged = Rc::new(RefCell::new(None));
    let seen = Rc::clone(&staged);
    s.effect("run download 11 ", move |args| {
        let d = args.last().unwrap();
        let tmp = Path::new(d).parent().unwrap().join("tmp.11");
        assert!(tmp.is_dir(), "no per-run tmp dir {} for gh", tmp.display());
        assert!(
            tmp.starts_with(&root),
            "{} is not under the cache {}",
            tmp.display(),
            root.display()
        );
        let zip = tmp.join("gh-artifact.123.zip");
        put(&zip.display().to_string(), "zip");
        *seen.borrow_mut() = Some(zip);
        artifact(d, &fleet);
    });
    f.passed();
    let zip = staged.borrow().clone().expect("the download ran");
    assert!(!zip.exists(), "{} outlived the gate", zip.display());
    assert!(f.clones_gone());
}

#[test]
fn a_build_an_earlier_gate_kept_on_this_host_is_neither_asked_about_nor_downloaded_again() {
    // ar-13295: 2019 artifact reads and 158 downloads of about 60 runs in an hour, all on the App's calls
    let mut f = Fx::new("ov-ci-kept");
    core_head(&f);
    let s = script();
    ci_build_off_the_list(&f, &s);
    f.passed();
    let (read, got) = ("runs/11/artifacts", "run download 11 ");
    assert_eq!((s.count(read), s.count(got)), (1, 1));
    let kept = f.root().join(fleet_bin::DIR).join("11");
    let mut names = agent_core::files::names(&kept);
    names.sort();
    assert_eq!(names, ["agent-core", "fleet-bin.ids"]);
    f.passed();
    assert_eq!((s.count(read), s.count(got)), (1, 1));
}

#[test]
fn the_download_command_sets_gh_s_tmpdir_to_the_dir_given() {
    let cmd = gh_cmd(
        Some(("TMPDIR", "/c/agent-land/overlay.9/tmp.11".as_ref())),
        &["run", "download", "11"],
    );
    let env: Vec<_> = cmd.get_envs().collect();
    assert_eq!(
        env,
        [(
            std::ffi::OsStr::new("TMPDIR"),
            Some(std::ffi::OsStr::new("/c/agent-land/overlay.9/tmp.11"))
        )]
    );
    assert_eq!(gh_cmd(None, &["api", "x"]).get_envs().count(), 0);
}

#[test]
fn different_runs_hold_one_host_lock_through_their_downloads() {
    use std::sync::{Arc, Barrier};

    let s = Scratch::new("ov-download-host");
    let start = Arc::new(Barrier::new(3));
    std::thread::scope(|scope| {
        for id in ["11", "12", "13"] {
            let root = s.0.clone();
            let start = Arc::clone(&start);
            scope.spawn(move || {
                let calls = script();
                let check = root.clone();
                calls.effect(&format!("run download {id} "), move |args| {
                    let other =
                        std::fs::File::open(check.join(fleet_bin::DIR).join("download.lock"))
                            .expect("a host lock before downloading");
                    assert!(matches!(
                        other.try_lock(),
                        Err(std::fs::TryLockError::WouldBlock)
                    ));
                    artifact(args.last().unwrap(), "fleet");
                });
                let c = conf("", "", root.clone());
                let scratch = root.join(format!("gate.{id}"));
                start.wait();
                let got = fleet_bin::fetch(&c, &scratch, id).unwrap();
                assert!(got.join("agent-core").is_file());
                assert!(got.join("fleet-bin.ids").is_file());
                assert_eq!(calls.count("run download"), 1);
            });
        }
    });
}

#[test]
fn a_cached_run_does_not_wait_for_another_runs_download() {
    let s = Scratch::new("ov-download-hit");
    let c = conf("", "", s.0.clone());
    let kept = s.0.join(fleet_bin::DIR).join("11");
    artifact(kept.to_str().unwrap(), "fleet");
    let held = agent_core::files::flock(&s.0.join(fleet_bin::DIR).join("download.lock")).unwrap();
    let calls = script();
    assert_eq!(fleet_bin::fetch(&c, &s.0.join("gate"), "11"), Ok(kept));
    assert_eq!(calls.count("run download"), 0);
    held.unlock().unwrap();
}

#[test]
fn a_failed_download_releases_the_host_lock_and_another_run_can_download() {
    let s = Scratch::new("ov-download-failed");
    let c = conf("", "", s.0.clone());
    let calls = script();
    calls.on("run download 11 ", 1, "", "download failed");
    let got = fleet_bin::fetch(&c, &s.0.join("gate.11"), "11");
    assert!(got.unwrap_err().contains("download failed"));
    assert!(!s.0.join(fleet_bin::DIR).join("11").exists());
    let other = std::fs::File::open(s.0.join(fleet_bin::DIR).join("download.lock")).unwrap();
    other
        .try_lock()
        .expect("a failed download releases the lock");
    other.unlock().unwrap();
    calls.effect("run download 12 ", |args| {
        artifact(args.last().unwrap(), "fleet");
    });
    let got = fleet_bin::fetch(&c, &s.0.join("gate.12"), "12").unwrap();
    assert!(got.join("agent-core").is_file());
}

#[test]
fn downloads_have_room_above_measured_p99_and_api_reads_keep_their_guard() {
    let download = gh_cmd(None, &["run", "download", "11"]);
    let args: Vec<_> = download.get_args().collect();
    let guard: u64 = args[0].to_str().unwrap().parse().unwrap();
    assert!(guard > 204, "download guard {guard} is below measured p99");
    assert_eq!(&args[1..], ["gh", "run", "download", "11"]);
    let api = gh_cmd(None, &["api", "x"]);
    assert_eq!(api.get_args().next().unwrap(), "120");
}
