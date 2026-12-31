use super::*;
use std::path::{Path, PathBuf};

use crate::junit::{self, PickRun};

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hub-cases-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn pick(id: u64) -> PickRun {
    PickRun {
        repo: "o/r".into(),
        id,
        attempt: 1,
        branch: "main".into(),
        sha: "abcdef0".into(),
        title: crate::display::Shown::name("Tests (all)"),
        state: "green".into(),
        level: crate::releases::Level::Ok,
        started: 1_000_000,
        prs: vec![],
        url: String::new(),
        path: "t.yml".into(),
        event: "schedule".into(),
        rank: 0,
        artifacts: vec!["test-results-*".into()],
        store: None,
    }
}

/// An NUnit file of `(class, name, result)` tests; a `Failed` one carries a message.
fn nunit(cases: &[(&str, &str, &str)]) -> String {
    let mut x = String::from("<test-run start-time=\"2026-11-28 01:00:00Z\">\n");
    for (c, n, r) in cases {
        let body = if *r == "Failed" {
            "<failure><message><![CDATA[Timed out at Host()\nsecond line]]></message></failure>"
        } else {
            ""
        };
        x.push_str(&format!(
                "<test-case name=\"{n}\" fullname=\"{c}.{n}\" classname=\"{c}\" result=\"{r}\" duration=\"0.5\">{body}</test-case>\n"
            ));
    }
    x.push_str("</test-run>\n");
    x
}

fn put(art: &Path, dir: &str, xml: &str) {
    std::fs::create_dir_all(art.join(dir)).unwrap();
    std::fs::write(art.join(dir).join("results.xml"), xml).unwrap();
}

fn meta(art: &Path, runs: &[(&str, &str)]) {
    let runs: Vec<String> = runs
            .iter()
            .map(|(d, r)| format!("{{\"dir\":\"{d}\",\"role\":\"{r}\",\"platform\":\"PlayMode\",\"seed\":null,\"repeat_iterations\":0}}"))
            .collect();
    let m = format!(
            "{{\"sha\":\"1234567890abcdef\",\"tier\":\"playmode\",\"shard\":\"3\",\"lane\":\"full\",\"frame_ms\":250,\"host\":\"h1\",\"runs\":[{}]}}",
            runs.join(",")
        );
    std::fs::write(art.join("meta.json"), m).unwrap();
}

fn rows_of_run(dir: &Path) -> Vec<Row> {
    match load_run(dir, &pick(7), false) {
        Outcome::Rows(r, _) => r,
        o => panic!("not rows: {o:?}"),
    }
}

#[test]
fn a_batch_fail_and_its_solo_pass_are_two_rows_keeping_role_and_run_facts() {
    let d = scratch("roles");
    let art = d.join("test-results-playmode-3");
    put(
        &art,
        "01-PlayMode",
        &nunit(&[("A", "t1", "Failed"), ("B", "t2", "Passed")]),
    );
    put(&art, "02-PlayMode", &nunit(&[("A", "t1", "Passed")]));
    meta(&art, &[("01-PlayMode", "batch"), ("02-PlayMode", "solo")]);
    let rows = rows_of_run(&d);
    let a: Vec<_> = rows.iter().filter(|r| r.fullname == "A.t1").collect();
    assert_eq!(a.len(), 2);
    assert_eq!(
        (a[0].role.as_str(), a[0].result.as_str()),
        ("batch", "failed")
    );
    assert_eq!(
        (a[1].role.as_str(), a[1].result.as_str()),
        ("solo", "passed")
    );
    assert_eq!(
        a[0].sha, "1234567890abcdef",
        "the tested commit, not the run's head"
    );
    assert_eq!(
        (
            a[0].lane.as_str(),
            a[0].frame_ms.as_str(),
            a[0].host.as_str()
        ),
        ("full", "250", "h1")
    );
    assert_eq!(
        a[0].message, "Timed out at Host()",
        "the failure's first line only"
    );
    assert_eq!(a[0].source, "results");
    assert_eq!(a[0].tier, "playmode");
}

#[test]
fn a_skipped_case_a_cancelled_one_and_a_file_cut_short_leave_no_row() {
    let d = scratch("left");
    let art = d.join("test-results-playmode-3");
    let cancelled = "<test-run><test-case name=\"c\" fullname=\"C.c\" classname=\"C\" result=\"Failed\" label=\"Cancelled\" duration=\"1\"/></test-run>";
    put(
        &art,
        "01-PlayMode",
        &nunit(&[("A", "ok", "Passed"), ("A", "skip", "Skipped")]),
    );
    put(&art, "02-PlayMode", cancelled);
    put(
        &art,
        "03-PlayMode",
        "<test-run><test-case name=\"x\" fullname=\"X.x\" classname=\"X\" result=\"Passed\"",
    );
    meta(
        &art,
        &[
            ("01-PlayMode", "solo"),
            ("02-PlayMode", "solo"),
            ("03-PlayMode", "solo"),
        ],
    );
    let Outcome::Rows(rows, left) = load_run(&d, &pick(7), false) else {
        panic!("rows")
    };
    assert_eq!(
        rows.iter().map(|r| r.fullname.as_str()).collect::<Vec<_>>(),
        ["A.ok"]
    );
    assert_eq!(left, Left { cases: 2, files: 1 });
}

#[test]
fn repeat_iterations_are_one_row_each() {
    let d = scratch("repeat");
    let art = d.join("test-results-playmode-3");
    let xml = "<test-run><test-case name=\"t\" fullname=\"A.t\" classname=\"A\" result=\"Passed\" duration=\"1\"><properties><property name=\"repeatIteration\" value=\"0\" /></properties></test-case><test-case name=\"t\" fullname=\"A.t\" classname=\"A\" result=\"Failed\" duration=\"1\"><properties><property name=\"repeatIteration\" value=\"1\" /></properties><failure><message>boom</message></failure></test-case></test-run>";
    put(&art, "01-PlayMode", xml);
    meta(&art, &[("01-PlayMode", "repeat")]);
    let rows = rows_of_run(&d);
    assert_eq!(
        rows.iter()
            .map(|r| (r.repeat, r.result.as_str()))
            .collect::<Vec<_>>(),
        [(Some(0), "passed"), (Some(1), "failed")]
    );
}

/// `n` classes, the first `failed` of them failing, as one batch run.
fn many(n: usize, failed: usize) -> String {
    let cases: Vec<(String, String, &str)> = (0..n)
        .map(|i| {
            (
                format!("C{i}"),
                "t".to_string(),
                if i < failed { "Failed" } else { "Passed" },
            )
        })
        .collect();
    nunit(
        &cases
            .iter()
            .map(|(c, n, r)| (c.as_str(), n.as_str(), *r))
            .collect::<Vec<_>>(),
    )
}

#[test]
fn a_run_failing_over_the_share_of_its_classes_is_infra_and_adds_no_row() {
    let d = scratch("mass");
    let art = d.join("test-results-playmode-3");
    put(&art, "01-PlayMode", &many(30, 5));
    meta(&art, &[("01-PlayMode", "batch")]);
    assert!(matches!(load_run(&d, &pick(7), false), Outcome::Infra(w) if w.contains("5 of 30")));
    // the negative control: the same shape under the share is read
    let ok = scratch("mass-ok");
    let art = ok.join("test-results-playmode-3");
    put(&art, "01-PlayMode", &many(30, 3));
    meta(&art, &[("01-PlayMode", "batch")]);
    assert_eq!(
        rows_of_run(&ok)
            .iter()
            .filter(|r| r.result == "failed")
            .count(),
        3
    );
    // and a run of too few classes has no share
    let small = scratch("mass-small");
    let art = small.join("test-results-playmode-3");
    put(&art, "01-PlayMode", &many(10, 10));
    meta(&art, &[("01-PlayMode", "batch")]);
    assert_eq!(rows_of_run(&small).len(), 10);
}

#[test]
fn a_batch_red_that_its_solo_run_cleared_is_not_a_failed_class() {
    let d = scratch("solo-clears");
    let art = d.join("test-results-playmode-3");
    put(&art, "01-PlayMode", &many(30, 6));
    let solos: Vec<(String, String, &str)> = (0..6)
        .map(|i| (format!("C{i}"), "t".into(), "Passed"))
        .collect();
    put(
        &art,
        "02-PlayMode",
        &nunit(
            &solos
                .iter()
                .map(|(c, n, r)| (c.as_str(), n.as_str(), *r))
                .collect::<Vec<_>>(),
        ),
    );
    meta(&art, &[("01-PlayMode", "batch"), ("02-PlayMode", "solo")]);
    let rows = rows_of_run(&d);
    assert_eq!(
        rows.iter().filter(|r| r.result == "failed").count(),
        6,
        "the batch reds stay rows"
    );
}

#[test]
fn unity_results_with_no_meta_json_are_refused_loudly() {
    let d = scratch("nometa");
    put(
        &d.join("test-results-playmode-3"),
        "01-PlayMode",
        &nunit(&[("A", "t", "Passed")]),
    );
    assert!(
        matches!(load_run(&d, &pick(7), false), Outcome::Refused(w) if w.contains("no meta.json"))
    );
}

#[test]
fn a_meta_json_with_no_sha_or_an_escaping_folder_is_refused() {
    let d = scratch("badmeta");
    let art = d.join("test-results-playmode-3");
    put(&art, "01-PlayMode", &nunit(&[("A", "t", "Passed")]));
    std::fs::write(art.join("meta.json"), "{\"sha\":\"\",\"runs\":[]}").unwrap();
    assert!(
        matches!(load_run(&d, &pick(7), false), Outcome::Refused(w) if w.contains("tested commit"))
    );
    std::fs::write(
        art.join("meta.json"),
        "{\"sha\":\"ab\",\"runs\":[{\"dir\":\"../x\",\"role\":\"solo\"}]}",
    )
    .unwrap();
    assert!(
        matches!(load_run(&d, &pick(7), false), Outcome::Refused(w) if w.contains("not a folder name"))
    );
}

#[test]
fn a_bundle_with_no_meta_json_reads_when_a_back_fill_allows_it_with_roles_from_its_classes() {
    let d = scratch("bundle");
    let art = d.join("test-runs-playmode-3");
    put(
        &art,
        "01-PlayMode",
        &nunit(&[("A", "t", "Passed"), ("B", "t", "Failed")]),
    );
    put(&art, "02-PlayMode", &nunit(&[("B", "t", "Passed")]));
    put(&art, "03-EditMode", &nunit(&[("E", "t", "Passed")]));
    let mut run = pick(7);
    run.artifacts = vec!["test-runs-*".into()];
    let Outcome::Rows(rows, _) = load_run(&d, &run, true) else {
        panic!("rows")
    };
    let by = |f: &str| rows.iter().find(|r| r.fullname == f).unwrap();
    assert_eq!(
        (by("A.t").role.as_str(), by("A.t").source.as_str()),
        ("batch", "bundle")
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r.fullname == "B.t")
            .map(|r| r.role.as_str())
            .collect::<Vec<_>>(),
        ["batch", "solo"]
    );
    assert_eq!(by("E.t").tier, "editmode");
    assert_eq!(
        by("A.t").sha,
        "abcdef0",
        "the run's head: a bundle has no tested commit"
    );
}

#[test]
fn a_bats_report_reads_with_no_meta_json() {
    let d = scratch("bats");
    let art = d.join("junit-unit-1");
    std::fs::create_dir_all(&art).unwrap();
    std::fs::write(art.join("report.xml"), "<testsuites><testsuite name=\"a.bats\" time=\"1\"><testcase classname=\"a.bats\" name=\"ok\" time=\"0.1\"/><testcase classname=\"a.bats\" name=\"bad\" time=\"0.1\"><failure message=\"nope\"/></testcase></testsuite></testsuites>").unwrap();
    let mut run = pick(7);
    run.artifacts = vec![];
    let Outcome::Rows(rows, _) = load_run(&d, &run, false) else {
        panic!("rows")
    };
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (
            rows[1].result.as_str(),
            rows[1].source.as_str(),
            rows[1].tier.as_str()
        ),
        ("failed", "report", "unit")
    );
    assert_eq!(rows[1].fullname, "a.bats.bad");
}

#[test]
fn a_bats_run_is_never_mass_red() {
    let d = scratch("bats-share");
    let art = d.join("junit-unit-1");
    std::fs::create_dir_all(&art).unwrap();
    let suites: String = (0..25)
        .map(|i| {
            let t = if i < 3 {
                "<failure message=\"x\"/>"
            } else {
                ""
            };
            format!("<testsuite name=\"f{i}.bats\"><testcase name=\"t\">{t}</testcase></testsuite>")
        })
        .collect();
    std::fs::write(
        art.join("report.xml"),
        format!("<testsuites>{suites}</testsuites>"),
    )
    .unwrap();
    let mut run = pick(7);
    run.artifacts = vec![];
    let Outcome::Rows(rows, _) = load_run(&d, &run, false) else {
        panic!("rows")
    };
    assert_eq!(rows.iter().filter(|r| r.result == "failed").count(), 3);
}

#[test]
fn a_rerun_attempt_drops_the_rows_an_earlier_attempt_holds() {
    let root = scratch("attempts");
    let a1 = pick(9);
    let shard = |t: &str, time: f64| Row {
        run: 9,
        attempt: 1,
        tier: "playmode".into(),
        shard: t.into(),
        class: "A".into(),
        fullname: format!("A.t{t}"),
        result: "passed".into(),
        time,
        ..Default::default()
    };
    write_rows(&root, &a1, &[shard("3", 1.0), shard("4", 2.0)]).unwrap();
    let a2 = PickRun {
        attempt: 2,
        ..pick(9)
    };
    let rerun = |r: Row| Row { attempt: 2, ..r };
    // shard 4 comes back unchanged, shard 3 ran again with a new time
    let kept = without_earlier_attempts(
        &root,
        &a2,
        vec![rerun(shard("3", 1.7)), rerun(shard("4", 2.0))],
    );
    assert_eq!(
        kept.iter().map(|r| r.shard.as_str()).collect::<Vec<_>>(),
        ["3"]
    );
    // another run's rows are not an earlier attempt of this one
    let other = pick(90);
    assert_eq!(
        without_earlier_attempts(&root, &other, vec![shard("4", 2.0)]).len(),
        1
    );
}

#[test]
fn a_row_survives_a_round_trip_through_the_gzipped_file() {
    let root = scratch("roundtrip");
    let run = pick(9);
    let r = Row {
        run: 9,
        attempt: 1,
        started: 5,
        sha: "s".into(),
        fullname: "A.t".into(),
        class: "A".into(),
        result: "failed".into(),
        repeat: Some(2),
        time: 1.5,
        message: Shown::note_lines("a\tb\nc"),
        ..Default::default()
    };
    write_rows(&root, &run, std::slice::from_ref(&r)).unwrap();
    let back = read_file(&repo_dir(&root, "o/r").join("9-1.tsv.gz")).unwrap();
    assert_eq!(
        back,
        [Row {
            message: Shown::note_lines("a b c"),
            ..r
        }]
    );
    assert!(done(&root, &run));
    assert_eq!(files(&root, "o/r").len(), 1);
}

#[test]
fn a_pass_reads_each_run_once_and_marks_what_leaves_no_rows() {
    let root = scratch("pass-root");
    let src = scratch("pass-src");
    let ok = src.join("1");
    let art = ok.join("test-results-playmode-3");
    put(&art, "01-PlayMode", &nunit(&[("A", "t", "Passed")]));
    meta(&art, &[("01-PlayMode", "solo")]);
    let mass = src.join("2");
    let art = mass.join("test-results-playmode-3");
    put(&art, "01-PlayMode", &many(30, 9));
    meta(&art, &[("01-PlayMode", "batch")]);
    let bad = src.join("3");
    put(
        &bad.join("test-results-playmode-3"),
        "01-PlayMode",
        &nunit(&[("A", "t", "Passed")]),
    );
    let mut runs: Vec<PickRun> = (1..=4).map(pick).collect();
    for (i, r) in runs.iter_mut().enumerate() {
        r.started = 1_000_000 - i as i64; // 1 newest
    }
    let now = 1_000_000 + 10 * 3600;
    let opts = Opts {
        days: 30,
        ..Default::default()
    };
    let mut asked = vec![];
    let mut fetch = |r: &PickRun| -> Result<Option<PathBuf>, String> {
        asked.push(r.id);
        match r.id {
            1..=3 => Ok(Some(src.join(r.id.to_string()))),
            _ => Ok(None),
        }
    };
    let rep = ingest(&root, runs.clone(), &opts, now, &mut fetch);
    assert_eq!((rep.ingested, rep.rows, rep.none), (1, 1, 1));
    assert_eq!((rep.infra.len(), rep.refused.len()), (1, 1));
    assert!(
        rep.infra[0].full().contains("9 of 30") && rep.refused[0].full().contains("no meta.json")
    );
    // the second pass asks about none of them
    let mut again = vec![];
    let rep2 = ingest(&root, runs, &opts, now, &mut |r| {
        again.push(r.id);
        Ok(None)
    });
    assert!(again.is_empty(), "{again:?}");
    assert_eq!(rep2.ingested, 0);
    assert_eq!(asked, [1, 2, 3, 4]);
}

#[test]
fn a_run_with_no_results_yet_is_asked_again_and_a_fetch_error_is_not_a_mark() {
    let root = scratch("fresh-root");
    let mut run = pick(1);
    run.started = 1_000_000;
    run.store = Some(Ok("tools/art.py".into()));
    let opts = Opts {
        days: 30,
        ..Default::default()
    };
    let fresh = ingest(
        &root,
        vec![run.clone()],
        &opts,
        1_000_000 + 600,
        &mut |_| Ok(None),
    );
    assert_eq!(fresh.none, 0);
    assert!(!done(&root, &run), "its last put may still be coming");
    let err = ingest(
        &root,
        vec![run.clone()],
        &opts,
        1_000_000 + 600,
        &mut |_| Err("store down".into()),
    );
    assert_eq!(err.errors.len(), 1);
    assert!(!done(&root, &run));
}

/// Asked again every pass for days, such runs spent the App's hourly budget (2026-12-28).
#[test]
fn a_finished_github_run_with_no_results_is_marked_the_first_time() {
    let root = scratch("github-none");
    let mut run = pick(1);
    run.started = 1_000_000;
    let opts = Opts::default();
    let rep = ingest(&root, vec![run.clone()], &opts, 1_000_600, &mut |_| {
        Ok(None)
    });
    assert_eq!(rep.none, 1);
    assert!(done(&root, &run));
}

#[test]
fn one_owners_spent_budget_leaves_the_other_owners_and_the_store_runs_to_read() {
    let root = scratch("owners");
    let mut runs: Vec<PickRun> = (1..=4).map(pick).collect();
    for (i, r) in runs.iter_mut().enumerate() {
        r.started = 1_000_000 - i as i64;
    }
    runs[2].repo = "Other/app".into();
    runs[3].store = Some(Ok("tools/art.py".into()));
    let mut asked = vec![];
    let opts = Opts {
        cap: 3,
        ..Default::default()
    };
    let rep = ingest(&root, runs, &opts, 1_000_600, &mut |r| {
        asked.push(r.id);
        match r.id {
            1 => Err(format!("{}: spent", junit::DEFERRED)),
            _ => Ok(None),
        }
    });
    assert_eq!(asked, [1, 3, 4], "a run skipped is not one of the cap");
    assert_eq!((rep.deferred, rep.pending), (true, 2));
}

#[test]
fn a_none_mark_stands_until_the_repos_globs_change() {
    let root = scratch("globs");
    let mut run = pick(1);
    run.started = 1_000_000;
    let opts = Opts::default();
    ingest(&root, vec![run.clone()], &opts, 1_000_600, &mut |_| {
        Ok(None)
    });
    assert!(done(&root, &run));
    run.artifacts = vec!["results-*".into()];
    assert!(!done(&root, &run), "the corrected globs are asked for");
    let src = scratch("globs-src");
    let art = src.join("results-unit-1");
    std::fs::create_dir_all(&art).unwrap();
    std::fs::write(art.join("report.xml"), "<testsuites><testsuite name=\"a.bats\" time=\"1\"><testcase classname=\"a.bats\" name=\"ok\" time=\"0.1\"/></testsuite></testsuites>").unwrap();
    let rep = ingest(&root, vec![run.clone()], &opts, 1_000_600, &mut |_| {
        Ok(Some(src.clone()))
    });
    assert_eq!((rep.ingested, rep.none), (1, 0));
    let mark = repo_dir(&root, &run.repo).join(format!("{}.none", stem(&run)));
    assert!(done(&root, &run) && !mark.exists());
    run.id = 2;
    let mark = repo_dir(&root, &run.repo).join(format!("{}.none", stem(&run)));
    std::fs::write(&mark, "no results artifact\n").unwrap();
    assert!(done(&root, &run), "an older mark names no globs and stands");
}

#[test]
fn the_cap_stops_a_pass_and_the_budget_wait_ends_it() {
    let root = scratch("cap-root");
    let mut runs: Vec<PickRun> = (1..=5).map(pick).collect();
    for (i, r) in runs.iter_mut().enumerate() {
        r.started = 1_000_000 - i as i64;
    }
    let now = 1_000_000 + 10 * 3600;
    let opts = Opts {
        days: 30,
        cap: 2,
        ..Default::default()
    };
    let mut asked = vec![];
    let rep = ingest(&root, runs.clone(), &opts, now, &mut |r| {
        asked.push(r.id);
        Ok(None)
    });
    assert_eq!(asked, [1, 2], "newest first");
    assert_eq!(rep.pending, 3);
    let mut n = 0;
    let rep = ingest(
        &scratch("cap-root2"),
        runs,
        &Opts { cap: 5, ..opts },
        now,
        &mut |_| {
            n += 1;
            Err(format!("{}: the budget is spent", junit::DEFERRED))
        },
    );
    assert!(rep.deferred);
    assert_eq!(n, 1, "one deferred read ends the owner's");
    assert!(rep.errors.is_empty());
}

#[test]
fn a_back_fill_reads_main_nightlies_and_proof_runs_and_falls_back_to_the_bundle() {
    let mut night = pick(1);
    night.event = "schedule".into();
    let mut proof = pick(2);
    proof.event = "workflow_dispatch".into();
    proof.branch = "fix/x".into();
    proof.title = crate::display::Shown::name("Tests (affected, all red, frame 250 ms)");
    let mut gate = pick(3);
    gate.event = "workflow_dispatch".into();
    gate.branch = "fix/x".into();
    gate.title = crate::display::Shown::name("Tests (affected)");
    assert!(in_backfill(&night) && in_backfill(&proof) && !in_backfill(&gate));
    let root = scratch("bf-root");
    let src = scratch("bf-src");
    let art = src.join("test-runs-playmode-3");
    put(&art, "01-PlayMode", &nunit(&[("A", "t", "Passed")]));
    let opts = Opts {
        days: 30,
        backfill: true,
        bundle: vec!["test-runs-*".into()],
        ..Default::default()
    };
    let mut globs = vec![];
    let rep = ingest(
        &root,
        vec![night, proof, gate],
        &opts,
        1_000_000 + 3600,
        &mut |r| {
            globs.push((r.id, r.artifacts.clone()));
            Ok(if r.artifacts == ["test-runs-*"] {
                Some(src.clone())
            } else {
                None
            })
        },
    );
    assert_eq!(rep.ingested, 2);
    assert_eq!(
        globs.iter().filter(|(id, _)| *id == 3).count(),
        0,
        "a plain gate run is not back-filled"
    );
    assert_eq!(
        read_file(&repo_dir(&root, "o/r").join("1-1.tsv.gz")).unwrap()[0].source,
        "bundle"
    );
}
