//! The gate's download of CI's agent-core: one small artifact, and a download its guard cuts says so (ar-13023).

use super::*;

#[test]
fn a_head_whose_ci_run_built_agent_core_from_its_inputs_takes_that_build_builds_nothing_here_and_lands(
) {
    // ar-11875
    let mut f = Fx::new("ov-ci");
    core_head(&f);
    let s = script();
    ci_build(&f, &s, None);
    let said = f.passed();
    assert!(
        said.contains("is tests.yml run 11's build of the same inputs, so it builds nothing here"),
        "{said}"
    );
    assert!(
        said.contains("the queue doc suites pass with #42"),
        "{said}"
    );
    // ar-13023: the small artifact alone, never all of fleet-bin.
    assert_eq!(s.count("run download 11 -R o/r -n fleet-core -D "), 1);
    assert_eq!(s.count("fleet-bin"), 0);
    // ar-13150: one artifact list names the run, so no run is asked for by its sha or the branch.
    assert_eq!(s.count("actions/artifacts?name=fleet-core"), 1);
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    assert_eq!(s.count(&format!("runs?head_sha={head}")), 0);
    assert_eq!(s.count("runs?status=success"), 0);
}

#[test]
fn a_download_the_guard_cuts_is_refused_saying_it_timed_out_never_with_an_empty_reason() {
    // ar-13023: `timeout` exits 124 and prints nothing, so #7998 was refused three times with
    // "downloading its fleet-bin: " and no reason.
    let mut f = Fx::new("ov-ci-timeout");
    core_head(&f);
    let s = script();
    // No rate limit is marked, whatever the machine the test runs on has marked (`gh_wrap::limited_until`).
    s.env("GH_CALLS_DIR", &format!("{}/gh-calls", f.s.0.display()));
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    s.ok("actions/artifacts?name=fleet-core", &format!("{head} 11"));
    s.on("run download 11 -R o/r -n fleet-core -D ", 124, "", "");
    s.ok("actions/workflows/tests.yml", "");
    let (got, _) = f.land();
    let why = "run 11: downloading its fleet-core: it timed out (exit 124) and printed nothing";
    assert_eq!(got, Err(Stop::Die(no_build(&head, why))));
}
