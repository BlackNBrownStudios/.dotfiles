use super::fetch::{
    from_github, matches, none_note, part_dir, run_dir, told, GH_DEFERRED, NONE_MARK,
};
use super::*;
use crate::builds::{Builds, Run};
use crate::session_actions::Runner;
use project_map::Registry;
use std::path::{Path, PathBuf};

const REPORT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<testsuites time="1.5">
<testsuite name="a.bats" tests="4" failures="1" errors="0" skipped="1" time="1.25" timestamp="2026-11-10T00:00:00" hostname="h">
    <testcase classname="a.bats" name="passes &amp; more" time="0.10">
    </testcase>
    <testcase classname="a.bats" name="fails here" time="0.20">
        <failure type="failure">(in test file a.bats, line 2)
  `[ &quot;$x&quot; -gt 1 ]&apos; failed &lt;here&gt;
</failure>
    </testcase>
    <testcase classname="a.bats" name="skipped one" time="0.00">
        <skipped>not on CI</skipped>
    </testcase>
    <testcase classname="a.bats" name="bare" time="0.01"/>
</testsuite>
<testsuite name="b.bats" tests="1" failures="0" errors="0" skipped="0" time="0.5">
    <testcase classname="b.bats" name="ok" time="0.5"></testcase>
</testsuite>
</testsuites>
"#;

#[test]
fn a_report_reads_into_suites_with_each_tests_result() {
    let s = parse(REPORT, "unit").unwrap();
    assert_eq!(s.len(), 2);
    let a = &s[0];
    assert_eq!((a.suite.as_str(), a.tier.as_str()), ("a.bats", "unit"));
    assert_eq!((a.tests, a.passed, a.failed, a.skipped), (4, 2, 1, 1));
    assert_eq!((a.state.as_str(), a.level), ("failed", Level::Bad));
    assert_eq!(a.time, 1.25);
    assert_eq!(a.cases[0].test, "passes & more");
    let f = &a.cases[1];
    assert_eq!(f.result, "failed");
    assert!(
        f.failure_log.contains("[ \"$x\" -gt 1 ]' failed <here>"),
        "{}",
        f.failure_log
    );
    assert_eq!(a.cases[2].failure_log, "not on CI");
    assert_eq!(a.cases[3].result, "passed");
    assert_eq!(s[1].state, "passed");
}

#[test]
fn a_message_attribute_and_cdata_are_the_failure_text() {
    let x = r#"<testsuites><testsuite name="t"><testcase name="x"><failure message="a &gt; b"><![CDATA[ <raw> & text ]]></failure></testcase></testsuite></testsuites>"#;
    let s = parse(x, "ui").unwrap();
    assert_eq!(s[0].cases[0].failure_log, "a > b\n <raw> & text".trim());
}

#[test]
fn a_suite_named_by_its_ci_container_path_reads_as_its_path_in_the_repo() {
    let x = r#"<testsuites><testsuite name="/__w/.dotfiles/.dotfiles/tests/unit/x.bats"><testcase classname="/__w/.dotfiles/.dotfiles/tests/unit/x.bats" name="y"><failure>(in test file /__w/.dotfiles/.dotfiles/tests/unit/x.bats, line 4)</failure></testcase></testsuite></testsuites>"#;
    let s = parse(x, "unit").unwrap();
    assert_eq!(s[0].suite, "tests/unit/x.bats");
    assert_eq!(
        s[0].cases[0].failure_log,
        "(in test file tests/unit/x.bats, line 4)"
    );
}

#[test]
fn a_truncated_report_is_an_error_not_a_short_run() {
    let cut = &REPORT[..REPORT.find("fails here").unwrap()];
    assert!(parse(cut, "unit").is_err());
    assert!(parse("<testsuites><testsuite name=\"a\" ", "unit").is_err());
    assert_eq!(parse("<testsuites/>", "unit").unwrap(), vec![]);
}

#[test]
fn a_long_failure_is_clipped() {
    let big = "x".repeat(MESSAGE_BYTES * 2);
    let x = format!(
            "<testsuite name=\"t\"><testcase name=\"x\"><failure>{big}</failure></testcase></testsuite>"
        );
    let m = &parse(&x, "unit").unwrap()[0].cases[0].failure_log;
    assert!(m.len() < MESSAGE_BYTES + 8 && m.ends_with("..."));
}

#[test]
fn the_tier_is_the_first_word_after_the_globs_prefix() {
    let junit = ["junit-*"];
    assert_eq!(tier_of("junit-unit-1", &junit), "unit");
    assert_eq!(tier_of("junit-integ-0", &junit), "integ");
    assert_eq!(tier_of("junit-ui-tmux-3.8", &junit), "ui");
    let unity = ["test-runs-*", "junit-*"];
    assert_eq!(tier_of("test-runs-playmode-3", &unity), "playmode");
    assert_eq!(tier_of("junit-unit-1", &unity), "unit");
    // a name no glob prefixes is its own first word
    assert_eq!(tier_of("editmode-2", &junit), "editmode");
}

/// A trimmed Unity results file: one passed, one failed with a message, stack trace and output,
/// one skipped, one inconclusive, one parameterized.
const NUNIT: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<test-run id="2" testcasecount="5" result="Failed" total="5" passed="2" failed="1" inconclusive="1" skipped="1" start-time="2026-11-12 12:17:48Z" end-time="2026-11-12 12:31:16Z" duration="20.5">
  <test-suite type="TestSuite" id="5210" name="unity-core-playground" fullname="unity-core-playground" result="Failed">
    <properties>
      <property name="platform" value="PlayMode" />
    </properties>
    <failure>
      <message><![CDATA[One or more child tests had errors]]></message>
    </failure>
    <test-suite type="TestFixture" id="1" name="AI3DPlayTests" fullname="Playground.PlayTests.AI3DPlayTests" classname="Playground.PlayTests.AI3DPlayTests" result="Failed">
      <test-case id="1030" name="ABeastGoesDown" fullname="Playground.PlayTests.AI3DPlayTests.ABeastGoesDown" methodname="ABeastGoesDown" classname="Playground.PlayTests.AI3DPlayTests" runstate="Runnable" seed="1" result="Passed" start-time="2026-11-12 12:17:50Z" end-time="2026-11-12 12:18:03Z" duration="13.25" asserts="0">
        <properties />
        <output><![CDATA[a log line that is not a failure]]></output>
      </test-case>
      <test-case id="1031" name="ABotAims" fullname="Playground.PlayTests.AI3DPlayTests.ABotAims" methodname="ABotAims" classname="Playground.PlayTests.AI3DPlayTests" result="Failed" label="Error" duration="2.5" asserts="0">
        <properties />
        <failure>
          <message><![CDATA[Expected: 3
  But was:  0
]]></message>
          <stack-trace><![CDATA[at Playground.PlayTests.AI3DPlayTests.ABotAims () [0x00000] in AI3DPlayTests.cs:42
at line two
at line three
at line four
at line five
at line six
at line seven
at line eight
at line nine
]]></stack-trace>
        </failure>
        <output><![CDATA[Unity log noise]]></output>
        <assertions>
          <assertion result="Failed"><message><![CDATA[a repeat of the message]]></message></assertion>
        </assertions>
      </test-case>
    </test-suite>
    <test-suite type="TestFixture" id="2" name="YardGamesPlayTests" fullname="Playground.PlayTests.YardGamesPlayTests" result="Passed">
      <test-case id="2001" name="EachGameStandsUpInItsYard(&quot;shapecity.hub&quot;)" fullname="Playground.PlayTests.YardGamesPlayTests.EachGameStandsUpInItsYard(&quot;shapecity.hub&quot;)" classname="Playground.PlayTests.YardGamesPlayTests" result="Passed" duration="4.75" />
      <test-case id="2002" name="SkippedOne" fullname="Playground.PlayTests.YardGamesPlayTests.SkippedOne" classname="Playground.PlayTests.YardGamesPlayTests" result="Skipped" label="Ignored" duration="0">
        <reason>
          <message><![CDATA[not on CI]]></message>
        </reason>
      </test-case>
      <test-case id="2003" name="NotSure" fullname="Playground.PlayTests.YardGamesPlayTests.NotSure" classname="Playground.PlayTests.YardGamesPlayTests" result="Inconclusive" duration="0" />
    </test-suite>
  </test-suite>
</test-run>
"#;

#[test]
fn an_nunit_file_reads_one_suite_per_class_with_each_tests_result() {
    let s = parse(NUNIT, "playmode").unwrap();
    let names: Vec<&str> = s.iter().map(|s| s.suite.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "Playground.PlayTests.AI3DPlayTests",
            "Playground.PlayTests.YardGamesPlayTests"
        ]
    );
    let ai = &s[0];
    assert_eq!(ai.tier, "playmode");
    assert_eq!((ai.tests, ai.passed, ai.failed, ai.skipped), (2, 1, 1, 0));
    assert_eq!((ai.state.as_str(), ai.level), ("failed", Level::Bad));
    assert_eq!(ai.time, 15.75);
    assert_eq!(ai.cases[0].failure_log, "", "output is not a failure");
    let f = &ai.cases[1];
    assert_eq!(f.fullname, "Playground.PlayTests.AI3DPlayTests.ABotAims");
    assert!(
        f.failure_log
            .starts_with("Expected: 3\n  But was:  0\nat Playground"),
        "{}",
        f.failure_log
    );
    assert!(
        f.failure_log.ends_with("at line eight"),
        "the trace is cut at STACK_LINES: {}",
        f.failure_log
    );
    assert!(!f.failure_log.contains("noise") && !f.failure_log.contains("repeat"));
    let yard = &s[1];
    assert_eq!((yard.tests, yard.passed, yard.skipped), (3, 1, 2));
    assert_eq!(yard.state, "skipped");
    assert_eq!(
        yard.cases[0].test,
        "EachGameStandsUpInItsYard(\"shapecity.hub\")"
    );
    assert_eq!(yard.cases[1].failure_log, "not on CI");
    assert_eq!(
        yard.cases[2].result, "skipped",
        "inconclusive counts as skipped"
    );
    // the JUnit path is untouched by the format check
    assert_eq!(parse(REPORT, "unit").unwrap().len(), 2);
}

#[test]
fn a_truncated_nunit_file_is_an_error() {
    let cut = &NUNIT[..NUNIT.find("<stack-trace>").unwrap()];
    assert!(parse(cut, "playmode").is_err());
}

#[test]
fn a_test_rerun_in_a_later_file_of_the_tier_is_the_later_result() {
    let run = |at: &str, result: &str| {
        format!(
            r#"<test-run start-time="{at}"><test-case name="t" fullname="C.t" classname="C" result="{result}" duration="2"/><test-case name="{at}" fullname="C.{at}" classname="C" result="Passed" duration="1"/></test-run>"#
        )
    };
    let mut all = parse(&run("2026-11-12 12:30:00Z", "Passed"), "playmode").unwrap();
    all.extend(parse(&run("2026-11-12 12:10:00Z", "Failed"), "playmode").unwrap());
    let m = merged(all);
    assert_eq!(m.len(), 1);
    assert_eq!(
        (m[0].tests, m[0].passed, m[0].failed),
        (3, 3, 0),
        "{:?}",
        m[0].cases
    );
    assert_eq!(m[0].time, 4.0, "the kept tests' time, not both files'");
    let mut all = parse(&run("2026-11-12 12:10:00Z", "Passed"), "playmode").unwrap();
    all.extend(parse(&run("2026-11-12 12:30:00Z", "Failed"), "playmode").unwrap());
    assert_eq!(merged(all)[0].failed, 1);
}

#[test]
fn each_result_has_its_hue_and_a_skip_is_grey() {
    let hue = |r: &str| suite("unit", "A", &[r]).cases[0].level();
    assert_eq!(
        ["failed", "quarantined", "passed", "skipped"].map(hue),
        [Level::Bad, Level::Warn, Level::Ok, Level::Neutral]
    );
}

#[test]
fn a_held_failure_is_quarantined_amber_and_not_counted_as_failed() {
    let mut held_suite = suite("playmode", "A", &["passed", "failed"]);
    held_suite.cases[1].fullname = "A.t1".into();
    held_suite.settle();
    let mut red = suite("playmode", "B", &["failed", "failed"]);
    red.cases[0].fullname = "B.t0".into();
    red.cases[1].fullname = "B.t1".into();
    red.settle();
    let loaded = Loaded {
        suites: vec![red, held_suite],
        ..Default::default()
    };
    let held: HashSet<&str> = ["A.t1", "B.t0"].into();
    let q = loaded.quarantined(&held);
    let a = q.suites.iter().find(|s| s.suite == "A").unwrap();
    assert_eq!((a.failed, a.quarantined), (0, 1));
    assert_eq!((a.state.as_str(), a.level), ("quarantined", Level::Warn));
    let b = q.suites.iter().find(|s| s.suite == "B").unwrap();
    assert_eq!(
        (b.failed, b.quarantined, b.state.as_str()),
        (1, 1, "failed")
    );
    assert_eq!(q.suites[0].suite, "B", "a real failure still lists first");
    let t = totals(&q.suites);
    assert_eq!((t.failed, t.quarantined, t.failed_suites), (1, 2, 1));
    assert_eq!(
        t.says(),
        "4 tests in 2 suites: 1 failed, 2 quarantined, 0 skipped, 1 passed"
    );
    let (cases, _) = q.cases("playmode", "B", &View::default()).unwrap();
    assert_eq!(cases[0].result, "failed");
    // a quarantined-only run does not fold to "All green"
    let only: Vec<Suite> = vec![a.clone()];
    let plain = View::new::<Suite>("", "", "", "");
    assert!(fold(&plain, only.iter().collect(), &totals(&only))
        .1
        .is_none());
    // negative control: no held names leaves every failure red
    assert_eq!(
        totals(&loaded.quarantined(&HashSet::new()).suites).failed,
        3
    );
}

#[test]
fn failed_lists_each_failed_test_with_its_suite_tier_and_text_and_no_quarantined_one() {
    let loaded = Loaded {
        suites: parse(REPORT, "unit").unwrap(),
        ..Default::default()
    };
    let f = loaded.failed();
    assert_eq!(f.len(), 1, "{f:?}");
    let (s0, c0) = f[0];
    assert_eq!(
        (s0.tier.as_str(), s0.suite.as_str(), c0.test.as_str()),
        ("unit", "a.bats", "fails here")
    );
    assert!(
        c0.failure_log.contains("failed <here>"),
        "{}",
        c0.failure_log
    );
    // negative control: a held failure is quarantined, not failed
    let mut s = suite("playmode", "A", &["failed"]);
    s.cases[0].fullname = "A.t0".into();
    let held = Loaded {
        suites: vec![s],
        ..Default::default()
    };
    assert_eq!(held.failed().len(), 1);
    assert!(held.quarantined(&["A.t0"].into()).failed().is_empty());
}

fn suite(tier: &str, name: &str, results: &[&str]) -> Suite {
    let mut s = Suite {
        tier: tier.into(),
        suite: name.into(),
        ..Default::default()
    };
    s.cases = results
        .iter()
        .enumerate()
        .map(|(i, r)| Case {
            test: format!("t{i}"),
            result: r.to_string(),
            ..Default::default()
        })
        .collect();
    s.settle();
    s
}

#[test]
fn the_chips_and_the_tier_dropdown_count_what_they_filter() {
    let rows = vec![
        suite("unit", "a.bats", &["passed", "failed"]),
        suite("unit", "b.bats", &["passed", "skipped"]),
        suite("ui", "c.bats", &["passed"]),
    ];
    let (shown, t) = View::new::<Suite>("tier:ui", "", "", "").summary(&rows);
    assert_eq!(shown.len(), 1);
    let n = |name: &str| t.states.iter().find(|c| c.state == name).map(|c| c.n);
    assert_eq!(
        (
            n("all"),
            n("failed"),
            n("quarantined"),
            n("skipped"),
            n("passed")
        ),
        (Some(1), Some(0), Some(0), Some(0), Some(1))
    );
    let failed = View::new::<Suite>("", "failed", "", "").apply(&rows);
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].suite, "a.bats");
    // a bare word finds the suite holding that test
    assert_eq!(View::new::<Suite>("t1", "", "", "").apply(&rows).len(), 2);
}

#[test]
fn a_suites_tests_come_whole_worst_first_with_tiles_counting_every_one() {
    let mut results = vec!["passed"; 5];
    results.extend(["failed"; 310]);
    let mut s = suite("unit", "big.bats", &results);
    s.cases[8].failure_log = "Timed out waiting".into();
    s.cases[312].fullname = "Ns.Big.Slow".into();
    let got = Loaded {
        suites: vec![s],
        ..Default::default()
    };
    let all = View::new::<Case>("", "", "", "");
    let (cases, t) = got.cases("unit", "big.bats", &all).unwrap();
    assert_eq!((cases.len(), t.total, t.shown), (315, 315, 315));
    assert_eq!(
        (cases[0].result.as_str(), cases[314].result.as_str()),
        ("failed", "passed")
    );
    let n = |name: &str| t.states.iter().find(|c| c.state == name).map(|c| c.n);
    assert_eq!((n("failed"), n("passed")), (Some(310), Some(5)));
    let passed = View::new::<Case>("", "passed", "", "");
    let (cases, _) = got.cases("unit", "big.bats", &passed).unwrap();
    assert_eq!(cases.len(), 5);
    // a word finds a test by its failure's text or its full name
    let by = |q: &str| {
        got.cases("unit", "big.bats", &View::new::<Case>(q, "", "", ""))
            .unwrap()
            .0
    };
    assert_eq!(by("timed out")[0].test, "t8");
    assert_eq!(by("ns.big")[0].test, "t312");
}

#[test]
fn a_run_with_no_failure_folds_until_asked() {
    let rows = vec![suite("unit", "a.bats", &["passed", "skipped"])];
    let t = totals(&rows);
    let plain = View::new::<Suite>("", "", "", "");
    let (shown, line) = fold(&plain, rows.iter().collect(), &t);
    assert!(shown.is_empty());
    assert_eq!(
        line.as_deref(),
        Some("All green: 2 tests in 1 suite: 0 failed, 1 skipped, 1 passed")
    );
    let chip = View::new::<Suite>("", "passed", "", "");
    assert!(fold(&chip, rows.iter().collect(), &t).1.is_none());
    let red = vec![suite("unit", "a.bats", &["failed"])];
    assert!(fold(&plain, red.iter().collect(), &totals(&red))
        .1
        .is_none());
}

const TESTS: &str = ".github/workflows/tests.yml";

fn registry() -> Registry {
    Registry::parse(
            r#"{"trackers": {"app": {"github": "Org/app", "testWorkflows": [".github/workflows/tests.yml"]},
                "other": {"github": "Org/other"}}}"#,
        )
        .unwrap()
}

fn ledger_run(id: u64, attempt: u32, path: &str, state: &str) -> Run {
    Run {
        forge: "github".into(),
        repo: "Org/app".into(),
        id,
        attempt,
        path: path.into(),
        state: state.into(),
        sha: "0123456789".into(),
        ..Default::default()
    }
}

#[test]
fn the_picker_lists_finished_runs_of_the_declared_workflow_once_each() {
    let mut undeclared = ledger_run(6, 1, TESTS, "green");
    undeclared.repo = "Org/other".into();
    let b = Builds {
        rows: vec![
            undeclared,
            ledger_run(5, 1, TESTS, "running"),
            ledger_run(4, 1, TESTS, "red"),
            ledger_run(4, 2, TESTS, "green"),
            ledger_run(3, 1, ".github/workflows/other.yml", "green"),
            ledger_run(2, 1, TESTS, "other"),
            ledger_run(1, 1, TESTS, "green"),
        ],
        ..Default::default()
    };
    let reg = registry();
    let p = pickable(&b, Some(&reg));
    let ids: Vec<(u64, u32)> = p.iter().map(|r| (r.id, r.attempt)).collect();
    assert_eq!(ids, vec![(4, 2), (1, 1)]);
    assert_eq!(p[0].sha, "0123456");
    // negative control: with no registry no repo declares a workflow.
    assert!(pickable(&b, None).is_empty());
}

#[test]
fn each_repo_keeps_its_own_pick_runs_so_a_busy_repo_never_hides_a_quiet_one() {
    let reg = Registry::parse(
            r#"{"trackers": {"app": {"github": "Org/app", "testWorkflows": [".github/workflows/tests.yml"]},
                "quiet": {"github": "Org/quiet", "testWorkflows": [".github/workflows/tests.yml"]}}}"#,
        )
        .unwrap();
    let mut rows: Vec<Run> = (0..PICK_RUNS as u64 + 5)
        .rev()
        .map(|i| ledger_run(100 + i, 1, TESTS, "green"))
        .collect();
    let mut quiet = ledger_run(1, 1, TESTS, "red");
    quiet.repo = "Org/quiet".into();
    rows.push(quiet);
    let p = pickable(
        &Builds {
            rows,
            ..Default::default()
        },
        Some(&reg),
    );
    assert_eq!(repos(&p), ["Org/app", "Org/quiet"]);
    let busy = p.iter().filter(|r| r.repo == "Org/app").count();
    assert_eq!(busy, PICK_RUNS, "the busy repo keeps its newest PICK_RUNS");
    assert_eq!(
        p.last().map(|r| r.id),
        Some(1),
        "the quiet repo's run is still offered"
    );
}

const NIGHTLY: &str = ".github/workflows/nightly.yml";

fn two_lanes() -> Registry {
    Registry::parse(&format!(
            r#"{{"trackers": {{"app": {{"github": "Org/app", "testWorkflows": ["{NIGHTLY}", "{TESTS}"]}}}}}}"#
        ))
        .unwrap()
}

fn event(mut r: Run, event: &str) -> Run {
    r.event = event.into();
    r
}

#[test]
fn a_repo_with_two_test_workflows_lists_a_lane_each_in_declaration_order() {
    let b = Builds {
        rows: vec![
            event(ledger_run(9, 1, TESTS, "green"), "pull_request"),
            event(ledger_run(8, 1, NIGHTLY, "red"), "schedule"),
            ledger_run(7, 1, ".github/workflows/other.yml", "green"),
        ],
        ..Default::default()
    };
    let p = pickable(&b, Some(&two_lanes()));
    let got: Vec<(&str, usize)> = lanes(&p)
        .iter()
        .map(|l| (l.workflow, l.runs.len()))
        .collect();
    assert_eq!(got, vec![(NIGHTLY, 1), (TESTS, 1)]);
    // negative control: a registry that declares only one of them has one lane
    let one = pickable(&b, Some(&registry()));
    assert_eq!(lanes(&one).len(), 1);
}

#[test]
fn a_lane_opens_on_its_latest_nightly_not_its_newest_run() {
    let b = Builds {
        rows: vec![
            event(ledger_run(12, 1, TESTS, "green"), "push"),
            event(ledger_run(11, 1, TESTS, "red"), "schedule"),
            event(ledger_run(10, 1, TESTS, "green"), "schedule"),
            event(ledger_run(9, 1, TESTS, "green"), "push"),
        ],
        ..Default::default()
    };
    let p = pickable(&b, Some(&registry()));
    let l = lanes(&p);
    assert_eq!(l[0].default.id, 11, "the newest schedule run");
    assert_eq!(l[0].runs.len(), 4, "every run stays listed");
    assert_eq!(default_of(&p, "Org/app").map(|r| r.id), Some(11));
    // negative control: a lane with no schedule run opens on its newest run
    let b = Builds {
        rows: vec![
            event(ledger_run(12, 1, TESTS, "green"), "push"),
            event(ledger_run(9, 1, TESTS, "green"), "push"),
        ],
        ..Default::default()
    };
    let p = pickable(&b, Some(&registry()));
    assert_eq!(default_of(&p, "Org/app").map(|r| r.id), Some(12));
    assert!(default_of(&p, "Org/none").is_none());
}

#[test]
fn a_nightly_past_the_artifact_retention_is_not_the_default_and_one_past_the_cap_stays() {
    let at = |r: Run, days: i64| {
        let mut p = PickRun::of(&r);
        p.started = 100 * 86400 - days * 86400;
        p
    };
    let stale = vec![
        at(event(ledger_run(12, 1, TESTS, "green"), "push"), 0),
        at(event(ledger_run(5, 1, TESTS, "green"), "schedule"), 20),
    ];
    assert_eq!(default_of(&stale, "Org/app").map(|r| r.id), Some(12));
    let fresh = vec![
        at(event(ledger_run(12, 1, TESTS, "green"), "push"), 0),
        at(event(ledger_run(5, 1, TESTS, "green"), "schedule"), 3),
    ];
    assert_eq!(default_of(&fresh, "Org/app").map(|r| r.id), Some(5));
    // the nightly 40 PR runs back is still listed, so the lane can open on it
    let mut rows: Vec<Run> = (0..PICK_RUNS as u64 + 10)
        .rev()
        .map(|i| event(ledger_run(100 + i, 1, TESTS, "green"), "pull_request"))
        .collect();
    rows.push(event(ledger_run(1, 1, TESTS, "green"), "schedule"));
    let p = pickable(
        &Builds {
            rows,
            ..Default::default()
        },
        Some(&registry()),
    );
    assert_eq!(p.len(), PICK_RUNS + 1);
    assert_eq!(default_of(&p, "Org/app").map(|r| r.id), Some(1));
}

#[test]
fn a_repo_opens_on_its_first_declared_lane_with_a_run() {
    let rows = vec![
        event(ledger_run(9, 1, TESTS, "green"), "push"),
        event(ledger_run(5, 1, NIGHTLY, "green"), "schedule"),
    ];
    let b = Builds {
        rows,
        ..Default::default()
    };
    let p = pickable(&b, Some(&two_lanes()));
    assert_eq!(default_of(&p, "Org/app").map(|r| r.id), Some(5));
    // a declared first lane with no finished run is skipped
    let only = Builds {
        rows: vec![event(ledger_run(9, 1, TESTS, "green"), "push")],
        ..Default::default()
    };
    let p = pickable(&only, Some(&two_lanes()));
    assert_eq!(default_of(&p, "Org/app").map(|r| r.id), Some(9));
}

#[test]
fn a_busy_workflow_never_pushes_a_quiet_nightly_out_of_its_repo() {
    let mut rows: Vec<Run> = (0..PICK_RUNS as u64 + 5)
        .rev()
        .map(|i| event(ledger_run(100 + i, 1, TESTS, "green"), "pull_request"))
        .collect();
    rows.push(event(ledger_run(1, 1, NIGHTLY, "green"), "schedule"));
    let p = pickable(
        &Builds {
            rows,
            ..Default::default()
        },
        Some(&two_lanes()),
    );
    let l = lanes(&p);
    assert_eq!(l.len(), 2);
    assert_eq!(l[0].default.id, 1);
    assert_eq!(l[1].runs.len(), PICK_RUNS, "each lane keeps its own cap");
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("junit-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn pick() -> PickRun {
    PickRun::of(&ledger_run(9, 1, TESTS, "green"))
}

#[test]
fn kept_artifacts_are_read_by_tier_without_asking_github() {
    let cache = scratch("kept");
    let dir = run_dir(&cache, "Org/app", 9, 1, &["junit-*"]);
    for (art, sub, name) in [
        ("junit-unit-0", "unit", "z.bats"),
        ("junit-unit-1", "unit", "a.bats"),
        ("junit-ui-tmux-3.8", "ui", "u.bats"),
    ] {
        std::fs::create_dir_all(dir.join(art).join(sub)).unwrap();
        let x = format!(
                "<testsuites><testsuite name=\"{name}\"><testcase name=\"t\"></testcase></testsuite></testsuites>"
            );
        std::fs::write(dir.join(art).join(sub).join("report.xml"), x).unwrap();
    }
    let got = load(&cache, &pick(), &Never).unwrap();
    let names: Vec<(&str, &str)> = got
        .suites
        .iter()
        .map(|s| (s.tier.as_str(), s.suite.as_str()))
        .collect();
    assert_eq!(
        names,
        vec![("ui", "u.bats"), ("unit", "a.bats"), ("unit", "z.bats")]
    );
    assert!(got.errors.is_empty() && got.note.is_none());
    let (cases, _) = got.cases("unit", "a.bats", &View::default()).unwrap();
    assert_eq!(cases.len(), 1);
    assert!(got.cases("unit", "nope.bats", &View::default()).is_none());
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn a_repos_own_artifacts_are_read_as_nunit_by_the_tier_after_its_glob() {
    let reg = Registry::parse(
            r#"{"trackers": {"ucp": {"github": "Org/app", "testWorkflows": [".github/workflows/tests.yml"],
                "testArtifacts": ["test-runs-*"]}}}"#,
        )
        .unwrap();
    let b = Builds {
        rows: vec![ledger_run(9, 1, TESTS, "red")],
        ..Default::default()
    };
    let run = pickable(&b, Some(&reg)).remove(0);
    assert_eq!(run.artifacts, ["test-runs-*"]);
    assert_eq!(
        pick().globs(),
        ["junit-*"],
        "no registry entry reads junit-*"
    );
    let cache = scratch("nunit");
    // new globs are a new dir: the junit-* download of the same run is never read for them
    assert_ne!(
        run_dir(&cache, "Org/app", 9, 1, &run.globs()),
        run_dir(&cache, "Org/app", 9, 1, &["junit-*"])
    );
    let dir = run_dir(&cache, "Org/app", 9, 1, &run.globs());
    let shard = dir.join("test-runs-playmode-3/20261112T121422Z-PlayMode");
    std::fs::create_dir_all(shard.join("xdg")).unwrap();
    std::fs::write(shard.join("results.xml"), NUNIT).unwrap();
    // Unity's own copy of the same file is not read twice
    std::fs::write(shard.join("xdg/TestResults.xml"), NUNIT).unwrap();
    let got = load(&cache, &run, &Never).unwrap();
    let _ = std::fs::remove_dir_all(&cache);
    assert!(got.errors.is_empty(), "{:?}", got.errors);
    let t = totals(&got.suites);
    assert_eq!((t.suites, t.tests, t.failed, t.skipped), (2, 5, 1, 2));
    assert!(got.suites.iter().all(|s| s.tier == "playmode"));
    let held: HashSet<&str> = ["Playground.PlayTests.AI3DPlayTests.ABotAims"].into();
    let t = totals(&got.quarantined(&held).suites);
    assert_eq!((t.failed, t.quarantined, t.failed_suites), (0, 1, 0));
}

#[test]
fn a_run_marked_as_having_no_artifacts_says_why_and_a_bad_report_is_named() {
    let cache = scratch("none");
    let dir = run_dir(&cache, "Org/app", 9, 1, &["junit-*"]);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(NONE_MARK), "").unwrap();
    let got = load(&cache, &pick(), &Never).unwrap();
    assert_eq!(
        got.note.as_ref().map(|n| n.full().to_string()),
        Some(none_note(&["junit-*"], false))
    );
    assert!(got.suites.is_empty());
    std::fs::create_dir_all(dir.join("junit-integ-0")).unwrap();
    std::fs::write(
        dir.join("junit-integ-0/report.xml"),
        "<testsuite name=\"x\"",
    )
    .unwrap();
    let got = load(&cache, &pick(), &Never).unwrap();
    assert_eq!(got.errors.len(), 1);
    assert!(got.errors[0].full().starts_with("junit-integ-0: "));
    let _ = std::fs::remove_dir_all(&cache);
}

#[test]
fn two_runs_of_a_dotted_repo_never_share_a_download_dir() {
    let cache = Path::new("/c");
    let a = part_dir(&run_dir(
        cache,
        "Kblack0610-lab/.dotfiles",
        1,
        1,
        &["junit-*"],
    ));
    let b = part_dir(&run_dir(
        cache,
        "Kblack0610-lab/.dotfiles",
        2,
        1,
        &["junit-*"],
    ));
    assert_ne!(a, b);
    assert!(a.ends_with("Kblack0610-lab_.dotfiles-1-1.part"));
}

#[test]
fn a_repo_name_that_is_not_owner_slash_name_is_never_passed_to_gh() {
    assert!(safe_repo("Kblack0610-lab/.dotfiles"));
    assert!(safe_repo("Kblack0610/dotfiles"));
    for bad in ["", "a", "a/b/c", "../x", "a/..", "a/ b", "a/b;c", "-r/x"] {
        assert!(!safe_repo(bad), "{bad}");
    }
}

#[test]
fn a_tier_uploaded_twice_lists_each_file_once_with_both_runs_tests() {
    let case = |n: &str, r: &str| Case {
        test: n.into(),
        result: r.into(),
        ..Default::default()
    };
    let one = |r: &str| {
        let mut s = Suite {
            tier: "ui".into(),
            suite: "a.bats".into(),
            time: 1.0,
            cases: vec![case("t", r)],
            ..Default::default()
        };
        s.settle();
        s
    };
    let m = merged(vec![one("passed"), one("failed")]);
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].tests, m[0].failed, m[0].passed), (2, 1, 1));
    assert_eq!(m[0].state, "failed");
    assert_eq!(m[0].time, 2.0);
}

/// A runner a test that never leaves the cache hands `load`: any call fails the test.
struct Never;

impl Runner for Never {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        panic!("ran {argv:?}")
    }
}

/// The store's lister: `ls` prints `listed` (or fails with it), `get` writes an NUnit file into
/// its `--dir`, the way `artifact.py get` extracts a tar.
struct Store {
    listed: Result<String, String>,
    calls: std::cell::RefCell<Vec<Vec<String>>>,
}

impl Store {
    fn new(listed: Result<&str, &str>) -> Store {
        Store {
            listed: listed.map(str::to_string).map_err(str::to_string),
            calls: Default::default(),
        }
    }

    fn verbs(&self) -> Vec<String> {
        let calls = self.calls.borrow();
        calls.iter().map(|a| a[4..6].join(" ")).collect()
    }
}

impl Runner for Store {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.calls.borrow_mut().push(argv.to_vec());
        match argv[4].as_str() {
            "ls" => self.listed.clone(),
            "get" => {
                let at = argv.iter().position(|a| a == "--dir").unwrap();
                let dir = Path::new(&argv[at + 1]).join("20261121T000000Z-PlayMode");
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join("results.xml"), NUNIT).unwrap();
                Ok(String::new())
            }
            v => panic!("lister verb {v}"),
        }
    }
}

fn store_run(d: &Path, script: &str) -> PickRun {
    let reg = Registry::parse(&format!(
            r#"{{"paths": {{"{}": "ucp"}}, "trackers": {{"ucp": {{"github": "Org/app", "testWorkflows": ["{TESTS}"],
                "testArtifacts": ["test-runs-*"], "artifactStore": "{script}"}}}}}}"#,
            d.display()
        ))
        .unwrap();
    let b = Builds {
        rows: vec![ledger_run(9, 1, TESTS, "red")],
        ..Default::default()
    };
    pickable(&b, Some(&reg)).remove(0)
}

const LISTED: &str = "test-runs-playmode-3 9 2026-12-05T00:00:00Z 100\n\
        playmode-shard-3 9 2026-12-05T00:00:00Z 7\n\
        test-runs-editmode 9 2026-12-05T00:00:00Z 50\n\
        test-runs-editmode 9 2026-11-24T00:00:00Z 50\n";

#[test]
fn a_store_repos_results_come_from_its_store_alone_and_are_kept() {
    let d = scratch("store");
    let run = store_run(&d, "tools/art.py");
    assert_eq!(run.store, Some(Ok(d.join("tools/art.py"))));
    let store = Store::new(Ok(LISTED));
    let got = load(&d, &run, &store).unwrap();
    assert!(got.errors.is_empty(), "{:?}", got.errors);
    let tiers: HashSet<&str> = got.suites.iter().map(|s| s.tier.as_str()).collect();
    assert_eq!(tiers, ["playmode", "editmode"].into());
    // only the names the globs match are fetched, each once, and never from gh
    assert_eq!(
        store.verbs(),
        [
            "ls test-runs-",
            "get test-runs-editmode",
            "get test-runs-playmode-3"
        ]
    );
    let calls = store.calls.borrow().clone();
    assert!(calls.iter().all(|a| a[..4]
        == [
            "env".to_string(),
            "GITHUB_REPOSITORY=Org/app".into(),
            "python3".into(),
            d.join("tools/art.py").display().to_string()
        ]));
    assert_eq!(calls[0][6..], ["--run", "9"]);
    let part = part_dir(&run_dir(&d, "Org/app", 9, 1, &["test-runs-*"]));
    assert_eq!(calls[1][6..9], ["--run", "9", "--dir"]);
    let into = &calls[1][9];
    assert!(
        into.starts_with(&format!("{}-{}-", part.display(), std::process::id()))
            && into.ends_with("/test-runs-editmode"),
        "{into}"
    );
    // the kept download dir is keyed as before, and a second read asks nothing
    assert!(run_dir(&d, "Org/app", 9, 1, &["test-runs-*"]).is_dir());
    load(&d, &run, &Never).unwrap();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_store_with_nothing_for_the_run_is_asked_again_and_a_github_none_is_replaced_by_the_store() {
    let d = scratch("store-none");
    let run = store_run(&d, "tools/art.py");
    let dir = run_dir(&d, "Org/app", 9, 1, &run.globs());
    // read from GitHub before the repo moved its results: GitHub had none
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(NONE_MARK), "").unwrap();
    let store = Store::new(Ok("playmode-shard-3 9 2026-12-05T00:00:00Z 7\n"));
    let got = load(&d, &run, &store).unwrap();
    assert_eq!(
        got.note.as_ref().map(|n| n.full().to_string()),
        Some(none_note(&["test-runs-*"], true))
    );
    // the store's none is not kept: a read as the run ends may precede its last put
    load(&d, &run, &store).unwrap();
    assert_eq!(store.verbs(), ["ls test-runs-", "ls test-runs-"]);
    let late = Store::new(Ok(LISTED));
    let got = load(&d, &run, &late).unwrap();
    assert!(got.note.is_none() && !got.suites.is_empty());
    assert!(!dir.join(NONE_MARK).exists(), "GitHub's none was replaced");
    let siblings: Vec<_> = std::fs::read_dir(d.join("junit"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(siblings.len(), 1, "no staging dir is left: {siblings:?}");
    load(&d, &run, &Never).unwrap();
    // negative control: a repo with no store keeps GitHub's none without asking
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(NONE_MARK), "").unwrap();
    let github = PickRun {
        store: None,
        ..run.clone()
    };
    let got = load(&d, &github, &Never).unwrap();
    assert_eq!(
        got.note.as_ref().map(|n| n.full().to_string()),
        Some(none_note(&["test-runs-*"], false))
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_store_that_fails_is_the_runs_error_and_never_a_read_of_github() {
    let d = scratch("store-down");
    let run = store_run(&d, "tools/art.py");
    let down = Store::new(Err("artifact: no artifact store answered its health check"));
    let e = load(&d, &run, &down).unwrap_err();
    assert!(
        e.starts_with("artifact store: artifact: no artifact store"),
        "{e}"
    );
    let dir = run_dir(&d, "Org/app", 9, 1, &run.globs());
    let left = std::fs::read_dir(d.join("junit")).map_or(0, |r| r.count());
    assert!(!dir.exists() && left == 0, "a failed read keeps nothing");
    let odd = Store::new(Ok("a b c\n"));
    assert!(load(&d, &run, &odd).unwrap_err().contains("not `<name>"));
    let bad = Store::new(Ok(
        "test-runs--x 9 2026-12-05T00:00:00Z 1\ntest-runs-../x 9 2026-12-05T00:00:00Z 1\n",
    ));
    let e = load(&d, &run, &bad).unwrap_err();
    assert!(e.contains("not an artifact name: test-runs-../x"), "{e}");
    // a glob the store read cannot match is named, not read as a run with nothing
    let class = PickRun {
        artifacts: vec!["test-runs-[ep]*".into()],
        ..run.clone()
    };
    let e = load(&d, &class, &Never).unwrap_err();
    assert!(e.starts_with("testArtifacts test-runs-[ep]*"), "{e}");
    // a lister outside the clone is refused before anything runs
    let outside = store_run(&d, "../x.py");
    let e = load(&d, &outside, &Never).unwrap_err();
    assert!(e.starts_with("artifactStore ../x.py"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_store_glob_takes_star_and_question_mark() {
    assert!(matches("test-runs-*", "test-runs-playmode-3"));
    assert!(matches("test-runs-*", "test-runs-"));
    assert!(matches("junit-?", "junit-1"));
    assert!(matches("*-logs", "soak-logs"));
    assert!(!matches("test-runs-*", "hd-test-runs"));
    assert!(!matches("junit-?", "junit-12"));
}

/// What the default run's read asks gh for, when gh gives each of `answers` in turn.
fn asked(tag: &str, run: &PickRun, answers: &[(i32, &str)]) -> (Vec<String>, Result<bool, String>) {
    let part = scratch(tag);
    let asks = std::cell::RefCell::new(vec![]);
    let got = from_github(&part, run, &|args| {
        assert_eq!(args[..2], ["run", "download"]);
        assert_eq!(args[args.len() - 2..], ["-D", part.to_str().unwrap()]);
        let mut asks = asks.borrow_mut();
        let (code, stderr) = answers[asks.len()];
        asks.push(args[5..args.len() - 2].join(" "));
        told(Some(code), stderr)
    });
    let none = part.join(NONE_MARK).exists();
    let _ = std::fs::remove_dir_all(&part);
    (asks.into_inner(), got.map(|()| none))
}

const NO_MATCH: &str = "no artifact matches any of the names or patterns provided";

#[test]
fn a_github_run_is_read_by_its_one_bundle_and_shard_by_shard_only_without_it() {
    let run = PickRun {
        attempt: 2,
        ..pick()
    };
    let (asks, none) = asked("bundle", &run, &[(0, "")]);
    assert_eq!((asks, none), (vec!["-n junit.2".to_string()], Ok(false)));
    let (asks, none) = asked("shards", &run, &[(1, NO_MATCH), (0, "")]);
    assert_eq!(asks, ["-n junit.2", "-p junit-*"]);
    assert_eq!(none, Ok(false));
    // a repo that names its own artifacts has no such bundle
    let own = PickRun {
        artifacts: vec!["test-runs-*".into(), "logs-*".into()],
        ..run
    };
    let (asks, _) = asked("own", &own, &[(0, "")]);
    assert_eq!(asks, ["-p test-runs-* -p logs-*"]);
}

#[test]
fn a_run_that_uploaded_only_other_artifacts_has_none_as_one_that_uploaded_nothing_does() {
    let run = pick();
    let (asks, none) = asked("other", &run, &[(1, NO_MATCH), (1, NO_MATCH)]);
    assert_eq!((asks.len(), none), (2, Ok(true)));
    let empty = "no valid artifacts found to download";
    let (asks, none) = asked("empty", &run, &[(1, empty)]);
    assert_eq!((asks.len(), none), (1, Ok(true)));
    // any other failure is an error, not a none
    let (_, none) = asked("down", &run, &[(1, "HTTP 502: Bad Gateway")]);
    assert_eq!(none, Err("gh run download: HTTP 502: Bad Gateway".into()));
}

#[test]
fn a_read_the_gh_wrapper_defers_says_so_whichever_budget_is_spent() {
    for words in [
        "gh: the GitHub App's budget for Org is spent until 11:59; hub-cases waits",
        "gh: 400 REST calls left, under the 1000 kept for gates and merges",
    ] {
        let (asks, none) = asked("deferred", &pick(), &[(GH_DEFERRED, words)]);
        assert_eq!(asks.len(), 1, "it asks no more");
        assert!(none.unwrap_err().starts_with(DEFERRED));
        assert!(!told(Some(1), words).unwrap_err().starts_with(DEFERRED));
    }
}
