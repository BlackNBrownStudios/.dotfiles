//! The download of a run's agent-core: where gh stages it, and that one gate's copy serves the next.

use super::*;

#[test]
fn the_agent_core_download_stages_its_zip_in_a_per_run_cache_dir_that_is_gone_once_the_gate_ends() {
    // ar-13054: gh left gh-artifact.*.zip in the tmpfs /tmp, 6.6G of them, and #8020 failed with ENOSPC
    let mut f = Fx::new("ov-ci-tmp");
    core_head(&f);
    let s = script();
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    let fleet = g(&f.public, &["rev-parse", "HEAD:.local/src/fleet"]);
    s.ok("actions/artifacts?name=agent-core", &format!("{head} 11"));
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
