//! ar-13170: a head with no run of its own takes an earlier green main build of the same inputs.

use super::flow::{artifact, core_head, g, script, Fx};

#[test]
fn a_head_with_no_run_of_its_own_takes_an_earlier_green_main_build_of_the_same_inputs_and_lands() {
    // ar-13170: main moved faster than tests.yml, so each tip's run was cancelled and nothing fit.
    let mut f = Fx::new("ov-main-run");
    core_head(&f);
    let s = script();
    let fleet = g(&f.public, &["rev-parse", "HEAD:.local/src/fleet"]);
    // Run 34's failed artifact read does not lose run 33 (ar-13238).
    s.ok("runs?status=success&per_page=40", "34\n33");
    s.on("runs/34/artifacts", 1, "", "HTTP 502");
    s.ok("runs/33/artifacts?name=agent-core", "5");
    s.effect("run download 33 ", move |args| {
        artifact(args.last().unwrap(), &fleet);
    });
    s.ok("actions/artifacts?name=agent-core", "");
    s.ok("actions/workflows/tests.yml", "");
    let said = f.passed();
    assert!(
        said.contains("is tests.yml run 33's build of the same inputs, so it builds nothing here"),
        "{said}"
    );
    assert_eq!(s.count("dispatches"), 0);
    // ar-13150: read once for both trees the gate builds
    assert_eq!(s.count("runs?status=success"), 1);
}

#[test]
fn an_earlier_main_build_of_other_inputs_fits_nothing_and_the_head_is_still_refused() {
    let mut f = Fx::new("ov-main-run-other");
    core_head(&f);
    let s = script();
    s.ok("runs?status=success&per_page=40", "33");
    s.ok("runs/33/artifacts", "5");
    s.effect("run download 33 ", |args| {
        artifact(
            args.last().unwrap(),
            "0000000000000000000000000000000000000000",
        );
    });
    s.ok("actions/artifacts?name=agent-core", "");
    s.ok("actions/workflows/tests.yml", "");
    let why = f.refused();
    assert!(why.contains("run 33:"), "{why}");
}
