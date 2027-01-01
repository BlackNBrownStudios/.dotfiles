//! ar-13251: an agent-core download `timeout` cut while GitHub is rate limited holds the land with the reset, and ar-13238: a read the
//! spent budget failed is said as that read.

use super::flow::{core_head, g, no_ci, put, script, Fx};
use crate::land::gate::ctx::cut;

#[test]
fn an_agent_core_download_cut_by_the_guard_while_github_is_rate_limited_holds_with_the_reset_not_a_timeout(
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
    s.ok("actions/artifacts?name=agent-core", &format!("{head} 11"));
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

#[test]
fn an_artifact_read_that_fails_is_said_as_the_failed_read_never_as_a_build_ci_did_not_keep() {
    // ar-13238: with the App's budget spent, a failed artifact read was taken as "kept no build".
    let mut f = Fx::new("ov-ci-budget");
    core_head(&f);
    let s = script();
    let head = g(&f.public, &["rev-parse", "HEAD"]);
    let spent = "gh: the GitHub App's budget for o is rate limited, backing off until 21:10:08";
    s.ok(&format!("runs?head_sha={head}"), "11");
    s.on("runs/11/artifacts", 75, "", spent);
    no_ci(&s);
    let why = f.refused();
    let want = format!(
        "reading the agent-core artifacts for {}: {spent}",
        cut(&head)
    );
    assert!(why.contains(&want), "{why}");
    assert!(!why.contains("no tests.yml run on"), "{why}");
    assert_eq!(s.count("run download"), 0);
}
