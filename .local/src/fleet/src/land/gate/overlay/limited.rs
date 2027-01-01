//! ar-13251: a fleet-bin download `timeout` cut while GitHub is rate limited holds the land with the reset.

use super::flow::{core_head, g, put, script, Fx};

#[test]
fn a_fleet_bin_download_cut_by_the_guard_while_github_is_rate_limited_holds_with_the_reset_not_a_timeout(
) {
    // ar-13251: #8057 held 5 runs: the wrapper waited out the App's back-off past the 120s guard, `timeout` exited 124
    // with no word, and the gate said "no CI build". The wrapper's mark names the reset.
    let mut f = Fx::new("ov-ci-limited");
    core_head(&f);
    let reset = fleet_base::clock::now() + 1800;
    let calls = format!("{}/gh-calls", f.s.0.display());
    std::fs::create_dir_all(&calls).unwrap();
    put(
        &format!("{calls}/app-spent-o-core"),
        &format!("{reset} 240\n"),
    );
    let s = script();
    s.env("GH_CALLS_DIR", &calls);
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    s.ok(
        "actions/artifacts?name=fleet-bin",
        &format!("{head} 11 false"),
    );
    s.on("run download 11 ", 124, "", "");
    s.ok("actions/workflows/tests.yml", "");
    let why = f.refused();
    let until = fleet_base::clock::local_clock(reset);
    assert!(
        why.contains(&format!("GitHub is marked rate limited until {until}")),
        "{why}"
    );
    assert!(why.contains("exit 124"), "{why}");
}
