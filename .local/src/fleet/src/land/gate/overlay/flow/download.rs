//! The gate's download of a CI run's fleet-bin: its limit, its temp dir, and what is kept of it.

use super::*;

#[test]
fn a_download_the_guard_cut_is_refused_naming_the_limit_never_with_an_empty_error() {
    // ar-13078: #7955 was refused 3 times with "downloading its fleet-bin: " and nothing after it.
    let mut f = Fx::new("ov-ci-cut");
    core_head(&f);
    let s = script();
    // No rate-limit mark, so the cut is the guard's own (`limited.rs` has the other case).
    s.env(
        "GH_CALLS_DIR",
        &f.s.0.join("gh-calls").display().to_string(),
    );
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    s.ok(&format!("runs?head_sha={head}"), "11");
    s.ok("runs/11/artifacts", "5");
    s.on("run download 11 ", 124, "", "");
    s.ok("actions/workflows/tests.yml", "");
    let why = f.refused();
    assert!(
        why.contains(&format!("run 11: downloading its fleet-bin: cut by the overlay gate's {DOWNLOAD_TIMEOUT} s limit on a gh call")),
        "{why}"
    );
    assert!(f.clones_gone());
}

#[test]
fn the_fleet_bin_download_stages_its_zip_in_a_per_run_cache_dir_that_is_gone_once_the_gate_ends() {
    // ar-13054: gh left gh-artifact.*.zip in the tmpfs /tmp, 6.6G of them, and #8020 failed with ENOSPC
    let mut f = Fx::new("ov-ci-tmp");
    core_head(&f);
    let s = script();
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    let fleet = g(&f.public, &["rev-parse", "HEAD:.local/src/fleet"]);
    s.ok(&format!("runs?head_sha={head}"), "11");
    s.ok("runs/11/artifacts", "5");
    s.ok("actions/workflows/tests.yml", "");
    let root = f.root();
    let staged = Rc::new(RefCell::new(None));
    let seen = Rc::clone(&staged);
    s.effect("run download 11 ", move |args| {
        let d = args.last().unwrap();
        let tmp = root
            .join(format!("overlay.{}", std::process::id()))
            .join("tmp.11");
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
fn a_short_download_is_never_kept_for_the_next_landing() {
    // ar-13078 review: gh can exit 0 with fleet-bin.ids and no agent-core (ar-12659); kept, it would refuse every
    // landing of its run for a day.
    let mut f = Fx::new("ov-ci-short");
    core_head(&f);
    let s = script();
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    s.ok(&format!("runs?head_sha={head}"), "11");
    s.ok("runs/11/artifacts", "5");
    s.effect("run download 11 ", |args| {
        let ids = format!("{}\n", std::env::consts::ARCH);
        put(&format!("{}/fleet-bin.ids", args.last().unwrap()), &ids);
    });
    s.ok("actions/workflows/tests.yml", "");
    let why = f.refused();
    assert!(why.contains("run 11: its agent-core: "), "{why}");
    f.refused();
    assert_eq!(s.count("run download 11 "), 2);
    assert!(!f.root().join(cibin::DIR).join("11").exists());
}

#[test]
fn the_download_command_sets_gh_s_tmpdir_to_the_dir_given() {
    let cmd = gh_cmd(
        Some(Path::new("/c/agent-land/overlay.9/tmp.11")),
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
    assert_eq!(cmd.get_args().next().unwrap(), DOWNLOAD_TIMEOUT);
    assert!(DOWNLOAD_TIMEOUT.parse::<u64>().unwrap() > 204);
    let read = gh_cmd(None, &["api", "x"]);
    assert_eq!(read.get_envs().count(), 0);
    assert_eq!(read.get_args().next().unwrap(), CI_TIMEOUT);
}
