use super::*;
use crate::junit::Case;
use crate::releases::Level;

const REPO: &str = "o/game";
const WF: &str = ".github/workflows/test.yml";

fn run(id: u64, started: i64) -> PickRun {
    PickRun {
        repo: REPO.into(),
        id,
        attempt: 1,
        branch: "main".into(),
        sha: format!("sha{id}"),
        title: crate::display::Shown::name("Tests (all)"),
        state: "green".into(),
        level: Level::Ok,
        started,
        prs: vec![],
        url: String::new(),
        path: WF.into(),
        event: "schedule".into(),
        rank: 0,
        artifacts: vec![],
        store: None,
    }
}

fn suite(name: &str, results: &[&str]) -> Suite {
    let cases = results
        .iter()
        .enumerate()
        .map(|(i, r)| Case {
            test: format!("t{i}"),
            result: r.to_string(),
            ..Default::default()
        })
        .collect();
    Suite::new("playmode", name, cases)
}

fn night(id: u64, suites: Vec<Suite>) -> (Night, Vec<Suite>) {
    let infra = is_infra(&suites);
    (
        Night {
            run: id,
            started: id as i64,
            sha: String::new(),
            infra,
        },
        suites,
    )
}

fn row<'a>(l: &'a LaneHistory, class: &str) -> &'a Row {
    l.rows.iter().find(|r| r.class == class).unwrap()
}

#[test]
fn a_class_green_every_night_is_clean_with_a_zero_rate() {
    let nights = (1..=4)
        .map(|i| night(i, vec![suite("A", &["passed"])]))
        .collect();
    let r = fold(WF, nights);
    let a = row(&r, "A");
    assert_eq!((a.runs, a.passes, a.fails, a.clean), (4, 4, 0, 4));
    assert_eq!(
        (a.rate, a.kind, a.glyphs.as_str()),
        (0.0, Kind::Clean, "....")
    );
}

#[test]
fn a_class_failing_one_night_has_a_quarter_rate() {
    let mk = |i, res: &str| night(i, vec![suite("A", &[res]), suite("B", &["passed"])]);
    // a fail that is not the newest night and is followed by a pass, after a pass, is two flips
    let r = fold(
        WF,
        vec![
            mk(1, "passed"),
            mk(2, "failed"),
            mk(3, "passed"),
            mk(4, "passed"),
        ],
    );
    let a = row(&r, "A");
    assert_eq!((a.runs, a.passes, a.fails), (4, 3, 1));
    assert_eq!(
        (a.rate, a.kind, a.clean, a.glyphs.as_str()),
        (0.25, Kind::Flaky, 2, ".F..")
    );
    assert_eq!(a.history, ["passed", "failed", "passed", "passed"]);
    // a fail at the start that stayed fixed is one flip
    let r = fold(
        WF,
        vec![
            mk(1, "failed"),
            mk(2, "passed"),
            mk(3, "passed"),
            mk(4, "passed"),
        ],
    );
    let a = row(&r, "A");
    assert_eq!(
        (a.rate, a.kind, a.clean, a.glyphs.as_str()),
        (0.25, Kind::Fixed, 3, "F...")
    );
    // the worst class lists first
    assert_eq!(r.rows[0].class, "A");
}

#[test]
fn a_class_missing_from_a_night_is_absent_and_not_a_fail() {
    let r = fold(
        WF,
        vec![
            night(1, vec![suite("A", &["passed"]), suite("B", &["passed"])]),
            night(2, vec![suite("A", &["passed"])]),
            night(3, vec![suite("A", &["passed"]), suite("B", &["failed"])]),
        ],
    );
    let b = row(&r, "B");
    assert_eq!(b.glyphs, ".-F");
    assert_eq!((b.runs, b.fails, b.rate), (2, 1, 0.5));
    assert_eq!(b.history[1], "absent");
    // the absent night neither adds to the clean streak nor ends it
    let a = row(&r, "A");
    assert_eq!((a.clean, a.runs), (3, 3));
}

#[test]
fn a_wholly_skipped_class_has_no_verdict_but_one_with_passes_passed() {
    let r = fold(
        WF,
        vec![
            night(
                1,
                vec![suite("S", &["skipped"]), suite("M", &["passed", "skipped"])],
            ),
            night(
                2,
                vec![suite("S", &["skipped"]), suite("M", &["passed", "skipped"])],
            ),
        ],
    );
    let s = row(&r, "S");
    assert_eq!(
        (s.glyphs.as_str(), s.runs, s.rate, s.kind),
        ("--", 0, 0.0, Kind::Clean)
    );
    assert_eq!(s.history, ["skipped", "skipped"]);
    assert_eq!(row(&r, "M").glyphs, "..");
}

#[test]
fn a_quarantined_failure_is_known_and_counts_as_a_pass() {
    let r = fold(
        WF,
        vec![
            night(1, vec![suite("Q", &["passed", "quarantined"])]),
            night(2, vec![suite("Q", &["passed"])]),
        ],
    );
    let q = row(&r, "Q");
    assert_eq!(
        (q.glyphs.as_str(), q.fails, q.kind, q.clean),
        ("k.", 0, Kind::Known, 2)
    );
}

#[test]
fn the_kind_reads_the_order_of_the_nights() {
    use Mark::{Fail as F, Pass as P};
    assert_eq!(stats(&[P, F, P, F, P]).4, Kind::Flaky);
    assert_eq!(stats(&[P, P, F, F]).4, Kind::Red);
    assert_eq!(stats(&[F, P, P]).4, Kind::Fixed);
    assert_eq!(stats(&[P, F]).4, Kind::Red);
    let (fails, runs, rate, clean, _) = stats(&[F, P, Mark::Absent, P, Mark::Absent]);
    assert_eq!((fails, runs, clean), (1, 3, 2));
    assert!((rate - 1.0 / 3.0).abs() < 1e-9);
}

#[test]
fn a_starved_slot_night_is_flagged_infra_and_still_counted() {
    // 20 classes, 5 failing (25%, over the 10% share): one runner event
    let all = |res: &str| {
        (0..20)
            .map(|i| suite(&format!("C{i}"), &[if i < 5 { res } else { "passed" }]))
            .collect()
    };
    let r = fold(
        WF,
        vec![
            night(1, all("passed")),
            night(2, all("failed")),
            night(3, all("passed")),
        ],
    );
    assert_eq!(
        r.nights.iter().map(|n| n.infra).collect::<Vec<_>>(),
        [false, true, false]
    );
    // the script counted it, so the rate does
    assert_eq!(row(&r, "C0").glyphs, ".F.");
    assert_eq!(row(&r, "C0").rate, 1.0 / 3.0);
    // a small run is never infra
    assert!(!is_infra(&[
        suite("A", &["failed"]),
        suite("B", &["failed"])
    ]));
}

fn nightly(id: u64) -> PickRun {
    run(id, id as i64 * 100)
}

#[test]
fn the_window_is_main_nights_newest_per_lane_without_quarantine_only_runs() {
    let mut other = nightly(4);
    other.path = "multi.yml".into();
    other.rank = 1;
    let mut pr = nightly(5);
    pr.branch = "feat".into();
    let mut push = nightly(6);
    push.event = "push".into();
    let mut quarantine = nightly(7);
    quarantine.title = crate::display::Shown::name("Tests, all red");
    let mut dispatch = nightly(8);
    dispatch.event = "workflow_dispatch".into();
    let mut elsewhere = nightly(9);
    elsewhere.repo = "o/other".into();
    let runs = vec![
        nightly(1),
        nightly(2),
        nightly(3),
        other,
        pr,
        push,
        quarantine,
        dispatch,
        elsewhere,
    ];
    let w = window(&runs, REPO, 3);
    let ids: Vec<(&str, Vec<u64>)> = w
        .iter()
        .map(|(l, r)| (*l, r.iter().map(|r| r.id).collect()))
        .collect();
    assert_eq!(ids, [(WF, vec![8, 3, 2]), ("multi.yml", vec![4])]);
}

#[test]
fn read_drops_a_night_with_no_results_and_reports_a_run_it_could_not_read() {
    let runs = vec![nightly(1), nightly(2), nightly(3), nightly(4)];
    let report = read(&runs, REPO, 14, &mut |r| match r.id {
        1 => Ok(Loaded {
            suites: vec![suite("A", &["passed"]), suite("B", &["passed"])],
            ..Default::default()
        }),
        // no suite: no entry, and B is not read as absent from it
        2 => Ok(Loaded::default()),
        3 => Err("store down".into()),
        _ => Ok(Loaded {
            suites: vec![suite("A", &["failed"])],
            ..Default::default()
        }),
    });
    assert_eq!(report.errors, [format!("{WF} 3: store down").as_str()]);
    let l = &report.lanes[0];
    assert_eq!(
        (l.window, l.nights.len(), l.no_results.clone()),
        (4, 2, vec![2])
    );
    assert_eq!(l.nights.iter().map(|n| n.run).collect::<Vec<_>>(), [1, 4]);
    assert_eq!(row(l, "A").glyphs, ".F");
    assert_eq!(row(l, "B").glyphs, ".-");
}

#[test]
fn a_report_that_could_not_be_read_is_an_error_not_a_night() {
    let runs = vec![nightly(1)];
    let report = read(&runs, REPO, 14, &mut |_| {
        Ok(Loaded {
            suites: vec![suite("A", &["passed"])],
            errors: vec![crate::display::Shown::note("playmode: cut short")],
            note: None,
        })
    });
    assert!(report.lanes[0].nights.is_empty());
    assert_eq!(report.errors.len(), 1);
}

#[test]
fn the_table_lists_only_what_did_not_always_pass_unless_all() {
    let nights = vec![
        night(
            1,
            vec![suite("Good", &["passed"]), suite("Bad", &["failed"])],
        ),
        night(
            2,
            vec![suite("Good", &["passed"]), suite("Bad", &["passed"])],
        ),
    ];
    let report = Report {
        repo: REPO.into(),
        lanes: vec![fold(WF, nights)],
        errors: vec![],
    };
    let t = report.says(false, None);
    assert!(t.contains("Bad") && !t.contains("Good"), "{t}");
    assert!(t.contains("  50%"), "{t}");
    assert!(report.says(true, None).contains("Good"));
    assert!(report.says(false, Some("Good")).contains("Good"));
}

#[test]
fn a_repo_is_named_by_its_slug_or_its_name_and_an_unknown_one_lists_the_repos() {
    let runs = vec![nightly(1)];
    assert_eq!(resolve_repo(&runs, None, "o/game").unwrap(), REPO);
    assert_eq!(resolve_repo(&runs, None, "GAME").unwrap(), REPO);
    let e = resolve_repo(&runs, None, "nope").unwrap_err();
    assert!(e.contains("repos with runs: o/game"), "{e}");
}

#[test]
fn two_repos_of_one_name_are_ambiguous_unless_the_slug_is_exact() {
    let mut other = nightly(2);
    other.repo = "p/game".into();
    let runs = vec![nightly(1), other];
    assert_eq!(resolve_repo(&runs, None, "p/game").unwrap(), "p/game");
    let e = resolve_repo(&runs, None, "game").unwrap_err();
    assert!(
        e.contains("ambiguous") && e.contains("o/game") && e.contains("p/game"),
        "{e}"
    );
}

#[test]
fn each_lane_prints_under_its_own_workflow() {
    let lane = |w: &str| fold(w, vec![night(1, vec![suite("A", &["failed"])])]);
    let report = Report {
        repo: REPO.into(),
        lanes: vec![lane("test.yml"), lane("multi.yml")],
        errors: vec![],
    };
    let t = report.says(false, None);
    let (t1, m1) = (
        t.find("\ntest.yml\n").unwrap(),
        t.find("\nmulti.yml\n").unwrap(),
    );
    assert!(t1 < m1 && t[t1..m1].contains(" A "), "{t}");
}
