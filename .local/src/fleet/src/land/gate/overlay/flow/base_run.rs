//! A base tip no CI build fits: the gate names its tests.yml run or starts one (`Trees::base_run`), on main and on a
//! port branch.

use super::*;

/// The runs API's answer for a base tip's tests.yml runs, newest first: (id, event, status, conclusion, "" for null).
fn tip_runs(runs: &[(u64, &str, &str, &str)]) -> String {
    let runs: Vec<String> = runs
        .iter()
        .map(|(id, event, status, conclusion)| {
            let conclusion = if conclusion.is_empty() {
                "null".to_string()
            } else {
                format!("\"{conclusion}\"")
            };
            format!(
                r#"{{"id":{id},"event":"{event}","status":"{status}","conclusion":{conclusion}}}"#
            )
        })
        .collect();
    format!(
        r#"{{"total_count":{},"workflow_runs":[{}]}}"#,
        runs.len(),
        runs.join(",")
    )
}

#[test]
fn a_main_tip_with_no_build_of_its_own_gets_tests_yml_started_on_main_or_its_running_build_named() {
    // ar-12958: main's tip merged around the queue had no tests.yml run when main-fronts.yml found its fronts cached, and
    // the gate refused #7809 three times asking for a merge queue build that nothing starts. Once that run is green it
    // fits the tip, and the head behind lands on it (`a_head_behind_main_lands_the_base_tips_ci_build_...`).
    let pr = (7, "pull_request", "completed", "success");
    let started = "the gate started tests.yml on main (workflow_dispatch), which builds its tip {t}: re-run agent-land once it is green (`gh run list -R o/r -w tests.yml -b main`); to wait without a session, `agent-queue return hc-x --why \"main has no build\" --gate ci/o/r/tests.yml/{base}`";
    for (runs, remedy) in [
        (vec![], started),
        // A pull request's run built a merge with main, never the tip, so it is skipped.
        (vec![pr], started),
        // A schedule run building the tip is named past the newer pull request's, and none is started.
        (vec![pr, (31, "schedule", "in_progress", "")], "tests.yml run 31 on main is building its tip {t} (in_progress): re-run agent-land once it is green; to wait without a session, `agent-queue return hc-x --why \"main has no build\" --gate ci/o/r/tests.yml/{base}`"),
        // A green run whose fleet-core fits nothing is named with a rerun, never a second dispatch or a ci gate it passes.
        (vec![(31, "workflow_dispatch", "completed", "success")], "tests.yml run 31 on main built its tip {t} green but left no fleet-core that fits: `gh run rerun 31 -R o/r`, then re-run agent-land once it is green"),
    ] {
        let answer = tip_runs(&runs);
        let mut f = Fx::new("ov-main-nobuild");
        core_head(&f);
        let base = main_takes(
            &f,
            &[
                (".local/src/fleet/Cargo.toml", "[package]\n"),
                ("other", "main moves\n"),
            ],
        );
        let s = script();
        s.ok("runs?branch=", &answer).ok("runs/31/artifacts", "");
        s.ok("tests.yml/dispatches", "");
        no_ci(&s);
        let t = short(&base);
        let want = format!(
            "overlay: agent-core at {t} has no CI build of the same inputs (no tests.yml run on {t}, the base tip or the PR's head kept a {ARTIFACT} artifact), and the gate builds none here, nothing touched: {}",
            remedy.replace("{t}", t).replace("{base}", &base)
        );
        assert_eq!(f.refused(), want);
        // The landing waits on a run that builds the tip, and on no run that ended.
        let waits = remedy == started || remedy.contains("is building");
        assert_eq!(f.building, waits.then(|| base.clone()));
        assert_eq!(
            s.count("api -X POST repos/o/r/actions/workflows/tests.yml/dispatches -f ref=main"),
            usize::from(remedy == started)
        );
        assert!(f.clones_gone());
    }
}

/// The PR goes onto port/x, a port branch that holds the fleet crate and the suite that runs agent-core (`core_head`),
/// and the head is one commit on from its tip, which it returns. The first rule added answers, so a test adds the
/// branch's run read before the tip's runs (`port_runs`).
fn onto_port(f: &mut Fx) -> String {
    core_head(f);
    g(&f.public, &["push", "-q", "origin", "HEAD:port/x"]);
    let tip = g(&f.public, &["rev-parse", "HEAD"]);
    f.head_has("other", "the head moves\n");
    f.c.base = "port/x".into();
    tip
}

/// The port tip's only tests.yml run with a fleet-core is 21, its own PR's, which built it merged with main (#7745);
/// the head has none, and a workflow_dispatch the gate starts is answered.
fn port_runs(s: &Script, tip: &str) {
    ci_run_on(s, tip, "21", "0".repeat(40));
    s.ok("tests.yml/dispatches", "");
}

/// The refusal for the port tip TIP, which run 21 does not fit, naming REMEDY.
fn port_refusal(f: &Fx, tip: &str, remedy: &str) -> String {
    let fleet = g(
        &f.public,
        &["rev-parse", &format!("{tip}:.local/src/fleet")],
    );
    format!(
        "overlay: agent-core at {t} has no CI build of the same inputs (run 21: .local/src/fleet is {fleet} here, CI built {z}), and the gate builds none here, nothing touched: {remedy}",
        t = short(tip),
        z = "0".repeat(40)
    )
}

#[test]
fn a_pr_onto_a_port_branch_whose_tip_has_only_its_own_prs_run_starts_tests_yml_on_it_and_names_that_run(
) {
    // ar-12663: tests.yml has no push trigger, so port/dispatch-switch's tip had only its PR's run, merged with main,
    // and every PR onto it was refused with no remedy that could work.
    let mut f = Fx::new("ov-port");
    let tip = onto_port(&mut f);
    let s = script();
    s.ok("runs?branch=", &tip_runs(&[]));
    port_runs(&s, &tip);
    let remedy = format!("the gate started tests.yml on port/x (workflow_dispatch), which builds its tip {}: re-run agent-land once it is green (`gh run list -R o/r -w tests.yml -b port/x`)", short(&tip));
    assert_eq!(f.refused(), port_refusal(&f, &tip, &remedy));
    assert_eq!(
        s.count("api -X POST repos/o/r/actions/workflows/tests.yml/dispatches -f ref=port/x"),
        1
    );
    assert!(f.clones_gone());
}

#[test]
fn a_port_tip_whose_dispatched_run_is_building_or_failed_is_named_and_none_is_started_again() {
    for (run, remedy) in [
        ((31, "workflow_dispatch", "in_progress", ""), "tests.yml run 31 on port/x is building its tip {t} (in_progress): re-run agent-land once it is green"),
        ((31, "workflow_dispatch", "completed", "failure"), "tests.yml run 31 on port/x built its tip {t} and ended failure: fix it or `gh run rerun 31 -R o/r`, then re-run agent-land once it is green"),
    ] {
        let mut f = Fx::new("ov-port-run");
        let tip = onto_port(&mut f);
        let s = script();
        s.ok("runs?branch=", &tip_runs(&[run]))
            .ok("runs/31/artifacts", "");
        port_runs(&s, &tip);
        let remedy = remedy.replace("{t}", short(&tip));
        assert_eq!(f.refused(), port_refusal(&f, &tip, &remedy));
        assert_eq!(s.count("tests.yml/dispatches"), 0);
    }
}

#[test]
fn a_pr_onto_a_port_branch_lands_on_the_dispatched_build_of_its_tip_and_builds_nothing() {
    // ar-12663: once the run the gate started is green, its build fits the tip and the head that changes no input.
    let mut f = Fx::new("ov-port-built");
    let tip = onto_port(&mut f);
    let s = script();
    let fleet = g(
        &f.public,
        &["rev-parse", &format!("{tip}:.local/src/fleet")],
    );
    ci_run_on(&s, &tip, "22", fleet);
    let said = f.passed();
    assert_eq!(
        said.matches("is tests.yml run 22's build of the same inputs, so it builds nothing here")
            .count(),
        2,
        "{said}"
    );
    assert_eq!(s.count("dispatches"), 0);
}
