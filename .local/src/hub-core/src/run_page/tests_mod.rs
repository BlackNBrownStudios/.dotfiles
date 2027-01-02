use super::*;
use fleet_base::clock::utc_z;

const FILE: &str = r#"
name: Tests (affected)
on:
  workflow_run:
    workflows: ["Checks", 'Build, all']
    types: [completed]
jobs:
  plan:
    runs-on: ubuntu-latest
    steps:
      - run: echo
  shard:
    name: Shard
    needs: plan   # the picker
    strategy:
      matrix:
        n: [1, 2]
  unit:
    name: "Unit ${{ matrix.v }}"
    needs: [plan]
  report:
    needs:
      - shard
      - unit
    if: always()
"#;

fn job(name: &str, conclusion: Option<&str>, start: i64) -> Job {
    Job {
        id: start as u64 + 1,
        job: name.into(),
        result: conclusion.map(String::from),
        started_at: Some(utc_z(1_800_000_000 + start)),
        completed_at: conclusion.map(|_| utc_z(1_800_000_000 + start + 60)),
        url: Some(format!("https://example.test/jobs/{start}")),
        ..Default::default()
    }
}

#[test]
fn the_scanner_reads_needs_names_and_the_upstream_workflows() {
    let w = parse_workflow(FILE);
    assert_eq!(w.upstream, ["Checks", "Build, all"]);
    let got: Vec<(&str, Option<&str>, Vec<&str>)> = w
        .jobs
        .iter()
        .map(|j| {
            (
                j.id.as_str(),
                j.job.as_deref(),
                j.deps.iter().map(String::as_str).collect(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("plan", None, vec![]),
            ("shard", Some("Shard"), vec!["plan"]),
            ("unit", Some("Unit ${{ matrix.v }}"), vec!["plan"]),
            ("report", None, vec!["shard", "unit"]),
        ]
    );
}

#[test]
fn jobs_draw_as_columns_by_their_depth_and_a_matrix_job_finds_its_file_job() {
    let jobs = [
        job("report", Some("failure"), 300),
        job("Shard (2)", Some("success"), 100),
        job("Shard (1)", Some("success"), 90),
        job("plan", Some("success"), 0),
        job("Unit 3.12", Some("failure"), 95),
        job("stranger", None, 400),
    ];
    let s = stages(&jobs, Ok(&parse_workflow(FILE)), "archive");
    let cols: Vec<(String, Vec<&str>)> = s
        .columns
        .iter()
        .map(|c| {
            (
                c.label.full().to_string(),
                c.jobs.iter().map(|j| j.job.as_str()).collect(),
            )
        })
        .collect();
    assert_eq!(
        cols,
        [
            ("Stage 1".to_string(), vec!["plan"]),
            (
                "Stage 2".to_string(),
                vec!["Shard (1)", "Unit 3.12", "Shard (2)"]
            ),
            ("Stage 3".to_string(), vec!["report"]),
            ("Not in the file".to_string(), vec!["stranger"]),
        ]
    );
    assert_eq!(s.columns[2].jobs[0].state, "red");
    assert!(s.columns[3].jobs[0].state == "open" && !s.columns[3].jobs[0].log);
}

#[test]
fn a_failing_step_and_an_unfinished_job_read_as_they_are() {
    let mut j = job("plan", Some("failure"), 0);
    j.steps = vec![
        crate::run_detail::Step {
            step: "checkout".into(),
            result: Some("success".into()),
            ..Default::default()
        },
        crate::run_detail::Step {
            step: "PlayMode".into(),
            result: Some("failure".into()),
            ..Default::default()
        },
    ];
    let sj = stage_job(&j);
    assert_eq!((sj.step.as_str(), sj.log), ("PlayMode", true));
    let live = Job {
        status: Some("in_progress".into()),
        started_at: Some(utc_z(1_800_000_000)),
        ..Default::default()
    };
    assert_eq!(state_of(&live), "running");
    assert!(!stage_job(&live).log, "a running job has no log yet");
}

#[test]
fn with_no_file_the_jobs_are_one_column_that_says_why() {
    let jobs = [job("a", Some("success"), 0)];
    let s = stages(&jobs, Err("no clone of o/r on this machine"), "live");
    assert_eq!(s.columns.len(), 1);
    assert_eq!(s.columns[0].label, "Jobs");
    assert!(s.note.full().contains("no clone") && s.note.full().ends_with("stages unknown"));
    let none = stages(
        &[job("zzz", Some("success"), 0)],
        Ok(&parse_workflow(FILE)),
        "archive",
    );
    assert!(none.note.full().contains("no job of this run matches"));
}

#[test]
fn a_cycle_in_needs_ends_instead_of_looping() {
    let w = parse_workflow("jobs:\n  a:\n    needs: b\n  b:\n    needs: a\n");
    let s = stages(
        &[job("a", Some("success"), 0), job("b", Some("success"), 1)],
        Ok(&w),
        "archive",
    );
    assert!(!s.columns.is_empty());
}

use std::cell::RefCell;
use std::path::PathBuf;

const NOW: i64 = 1_800_000_000;

struct Fake {
    calls: RefCell<Vec<String>>,
    reply: Result<String, String>,
}

impl Fake {
    fn new(reply: Result<&str, &str>) -> Fake {
        Fake {
            calls: RefCell::new(vec![]),
            reply: reply.map(String::from).map_err(String::from),
        }
    }
    fn count(&self) -> usize {
        self.calls.borrow().len()
    }
}

impl Runner for Fake {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.calls.borrow_mut().push(argv.join(" "));
        self.reply.clone()
    }
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("run-page-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn paths(d: &Path) -> Paths {
    Paths {
        ledger: d.join("runs.jsonl"),
        sync: d.join("sync"),
        fleet: d.join("fleet"),
        prs: d.join("prs"),
        jobs: d.join("jobs").into(),
        quarantine: d.join("quarantine"),
        run_tags: d.join("tags"),
    }
}

fn run_of(id: u64, sha: &str, state: &str, started: i64) -> Run {
    Run {
        forge: "github".into(),
        repo: "o/r".into(),
        id,
        attempt: 1,
        workflow: "Tests".into(),
        branch: "main".into(),
        sha: sha.into(),
        state: state.into(),
        started,
        ..Default::default()
    }
}

fn env<'a>(
    b: &'a Builds,
    p: &'a Paths,
    cache: &'a Path,
    r: &'a dyn Runner,
    reg: Option<&'a Registry>,
) -> Env<'a> {
    Env {
        builds: b,
        paths: p,
        cache,
        runner: r,
        registry: reg,
        now: NOW,
    }
}

const JOBS: &str = r#"{"jobs":[{"id":5,"name":"a","status":"completed","conclusion":"success","html_url":"https://github.com/o/r/actions/runs/9/job/5"}]}"#;
const OPEN_JOBS: &str = r#"{"jobs":[{"id":5,"name":"a","status":"in_progress"}]}"#;

#[test]
fn a_live_read_is_kept_for_the_ttl_while_open_and_for_good_once_final() {
    let d = scratch("live");
    let (p, b) = (paths(&d), Builds::default());
    let running = run_of(9, "abc1234", "running", NOW - 100);
    let gh = Fake::new(Ok(OPEN_JOBS));
    let at = |now: i64| Env {
        now,
        ..env(&b, &p, &d, &gh, None)
    };
    let first = live_record(&at(NOW), &running).unwrap();
    assert_eq!(
        (first.source.as_str(), first.complete, first.jobs.len()),
        (LIVE_SOURCE, false, 1)
    );
    assert!(gh.calls.borrow()[0].contains("repos/o/r/actions/runs/9/attempts/1/jobs"));
    live_record(&at(NOW + LIVE_TTL_SECS - 1), &running).unwrap();
    assert_eq!(gh.count(), 1, "inside the ttl the cache answers");
    live_record(&at(NOW + LIVE_TTL_SECS), &running).unwrap();
    assert_eq!(gh.count(), 2, "past the ttl a still-open run is read again");

    let done = run_of(10, "abc1234", "green", NOW - 100);
    let gh = Fake::new(Ok(JOBS));
    let at = |now: i64| Env {
        now,
        ..env(&b, &p, &d, &gh, None)
    };
    let rec = live_record(&at(NOW), &done).unwrap();
    assert_eq!(
        rec.jobs[0].url.as_deref(),
        Some("https://github.com/o/r/actions/runs/9/job/5")
    );
    live_record(&at(NOW + 86_400), &done).unwrap();
    assert_eq!(
        gh.count(),
        1,
        "a finished run with every job ended is final"
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_live_read_refuses_what_it_cannot_ask_gh_about() {
    let d = scratch("refuse");
    let (p, b) = (paths(&d), Builds::default());
    let gh = Fake::new(Err("gh: not logged in"));
    let o = env(&b, &p, &d, &gh, None);
    let mut forgejo = run_of(1, "abc1234", "green", 0);
    forgejo.forge = "forgejo".into();
    assert!(live_record(&o, &forgejo)
        .unwrap_err()
        .contains("only GitHub"));
    let mut odd = run_of(1, "abc1234", "green", 0);
    odd.repo = "../x".into();
    assert!(live_record(&o, &odd)
        .unwrap_err()
        .contains("not a repository name"));
    assert_eq!(gh.count(), 0);
    assert_eq!(
        live_record(&o, &run_of(1, "abc1234", "green", 0)).unwrap_err(),
        "gh: not logged in"
    );
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_job_is_only_found_among_the_jobs_of_the_run() {
    let d = scratch("jobof");
    let (p, b) = (paths(&d), Builds::default());
    let gh = Fake::new(Ok(JOBS));
    let o = env(&b, &p, &d, &gh, None);
    let r = run_of(9, "abc1234", "green", 0);
    let job_of =
        |rec: Option<&Record>, id| record_of(&o, &r, rec).and_then(|held| job_in(held, &r, id));
    assert_eq!(job_of(None, 5).unwrap().job, "a");
    assert_eq!(job_of(None, 6).unwrap_err(), "job 6 is not a job of run 9");
    let rec = Record {
        jobs: vec![job("z", Some("success"), 9)],
        ..Default::default()
    };
    let calls = gh.count();
    assert_eq!(job_of(Some(&rec), 10).unwrap().job, "z");
    assert_eq!(gh.count(), calls, "an archive record answers without gh");
    let _ = std::fs::remove_dir_all(&d);
}

const A: &str = "aaaaaaa1111111111111111111111111111111aa";
const B: &str = "bbbbbbb2222222222222222222222222222222bb";

#[test]
fn changes_are_the_commits_since_the_last_run_of_the_workflow_on_the_branch_with_their_prs() {
    let d = scratch("changes");
    let p = paths(&d);
    std::fs::create_dir_all(&p.prs).unwrap();
    std::fs::write(
            p.prs.join("o_r.jsonl"),
            format!(
                "{}\n",
                serde_json::json!({"forge": "github", "repo": "o/r", "number": 12, "state": "MERGED",
                    "title": "fix the gate", "url": "https://github.com/o/r/pull/12", "merge_sha": B})
            ),
        )
        .unwrap();
    let prev = run_of(8, A, "green", NOW - 600);
    let mut me = run_of(9, B, "red", NOW - 100);
    me.prs = vec![12];
    let other_branch = Run {
        branch: "x".into(),
        ..run_of(7, "ccccccc", "green", NOW - 50)
    };
    let b = Builds {
        rows: vec![me.clone(), other_branch, prev],
        ..Default::default()
    };
    let reg = Registry::parse(&format!(
        r#"{{"paths": {{"{}": "t"}}, "trackers": {{"t": {{"github": "o/r"}}}}}}"#,
        d.display()
    ))
    .unwrap();
    let git = Fake::new(Ok(&format!(
        "{B}\tfix(gate): stop the retry\n{A}\told thing"
    )));
    let c = changes(&env(&b, &p, &d, &git, Some(&reg)), &me);
    assert_eq!(c.since, "#8 (aaaaaaa, green)");
    assert_eq!(c.commits.len(), 2);
    assert_eq!(
        (c.commits[0].sha.as_str(), c.commits[0].pr),
        ("bbbbbbb", Some(12))
    );
    assert_eq!(c.commits[1].pr, None);
    assert_eq!(
        c.prs,
        vec![ChangePr {
            number: 12,
            title: Shown::title("fix the gate"),
            url: "https://github.com/o/r/pull/12".into()
        }]
    );
    assert!(git.calls.borrow()[0].ends_with(&format!("{A}..{B}")));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn changes_say_why_they_are_empty() {
    let d = scratch("nochanges");
    let p = paths(&d);
    let git = Fake::new(Err("fatal: bad revision"));
    let me = run_of(9, B, "red", NOW - 100);
    let alone = Builds {
        rows: vec![me.clone()],
        ..Default::default()
    };
    assert!(changes(&env(&alone, &p, &d, &git, None), &me)
        .note
        .full()
        .starts_with("no earlier run of Tests on main"));
    let rerun = Builds {
        rows: vec![me.clone(), run_of(8, B, "green", NOW - 600)],
        ..Default::default()
    };
    assert!(changes(&env(&rerun, &p, &d, &git, None), &me)
        .note
        .full()
        .contains("same commit as #8"));
    let moved = Builds {
        rows: vec![me.clone(), run_of(8, A, "green", NOW - 600)],
        ..Default::default()
    };
    assert_eq!(
        changes(&env(&moved, &p, &d, &git, None), &me).note,
        "no project map"
    );
    let reg = Registry::parse(r#"{"paths": {}}"#).unwrap();
    assert!(changes(&env(&moved, &p, &d, &git, Some(&reg)), &me)
        .note
        .full()
        .contains("no clone of o/r"));
    let reg = Registry::parse(&format!(
        r#"{{"paths": {{"{}": "t"}}, "trackers": {{"t": {{"github": "o/r"}}}}}}"#,
        d.display()
    ))
    .unwrap();
    let note = changes(&env(&moved, &p, &d, &git, Some(&reg)), &me).note;
    assert!(
        note.full().contains("failed in the clone") && note.full().contains("fatal: bad revision"),
        "{note}"
    );
    // Another owner's repo of the same name finds no clone, and the clone's git never runs.
    let foreign: Vec<Run> = moved
        .rows
        .iter()
        .cloned()
        .map(|mut r| {
            r.repo = "x/r".into();
            r
        })
        .collect();
    let elsewhere = Builds {
        rows: foreign.clone(),
        ..Default::default()
    };
    let calls = git.calls.borrow().len();
    let note = changes(&env(&elsewhere, &p, &d, &git, Some(&reg)), &foreign[0]).note;
    assert!(note.full().contains("no clone of x/r"), "{note}");
    assert_eq!(git.calls.borrow().len(), calls);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_needs_list_level_with_its_key_is_read() {
    let w = parse_workflow(
        "jobs:\n  a:\n    runs-on: x\n  b:\n    needs:\n    - a\n    - c\n  c:\n    runs-on: x\n",
    );
    let b = w.jobs.iter().find(|j| j.id == "b").unwrap();
    assert_eq!(b.deps, vec!["a".to_string(), "c".to_string()]);
    assert_eq!(w.jobs.len(), 3);
}

#[test]
fn pages_of_a_live_read_are_joined_and_more_than_thirty_commits_are_counted() {
    let d = scratch("pages");
    let (p, b) = (paths(&d), Builds::default());
    let two = format!(
        "{}{}",
        r#"{"total_count":2,"jobs":[{"id":1,"name":"a","conclusion":"success"}]}"#,
        r#"{"total_count":2,"jobs":[{"id":2,"name":"b","conclusion":"success"}]}"#
    );
    let gh = Fake::new(Ok(&two));
    let rec = live_record(
        &env(&b, &p, &d, &gh, None),
        &run_of(9, "abc1234", "green", 0),
    )
    .unwrap();
    assert_eq!(
        rec.jobs.iter().map(|j| j.id).collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert!(gh.calls.borrow()[0].contains("--paginate"));

    let log: String = (0..200)
        .map(|n| format!("{n:040x}\tcommit {n}\n"))
        .collect();
    let git = Fake::new(Ok(&log));
    let prev = run_of(8, A, "green", NOW - 600);
    let me = run_of(9, B, "red", NOW - 100);
    let bs = Builds {
        rows: vec![me.clone(), prev],
        ..Default::default()
    };
    let reg = Registry::parse(&format!(
        r#"{{"paths": {{"{}": "t"}}, "trackers": {{"t": {{"github": "o/r"}}}}}}"#,
        d.display()
    ))
    .unwrap();
    let c = changes(&env(&bs, &p, &d, &git, Some(&reg)), &me);
    assert_eq!((c.commits.len(), c.more), (COMMITS_MAX, 200 - COMMITS_MAX));
    let _ = std::fs::remove_dir_all(&d);
}

/// Answers `gh api` and the store's lister apart, so a run reading both says which it asked.
struct Both {
    gh: Result<String, String>,
    store: Result<String, String>,
    calls: RefCell<Vec<String>>,
}

impl Runner for Both {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.calls.borrow_mut().push(argv.join(" "));
        if argv[0] == "gh" {
            self.gh.clone()
        } else {
            self.store.clone()
        }
    }
}

const BUILD: &str = ".github/workflows/release.yml";
const GH_ARTS: &str = r#"{"total_count":2,"artifacts":[
        {"name":"release-g-mac","size_in_bytes":5242880,"expired":false,"expires_at":"2027-02-01T00:00:00Z"},
        {"name":"old","size_in_bytes":10,"expired":true,"expires_at":"2020-01-01T00:00:00Z"}]}"#;

fn build_run(id: u64, state: &str) -> Run {
    Run {
        workflow: "Release builds".into(),
        path: BUILD.into(),
        ..run_of(id, "abc1234", state, NOW - 100)
    }
}

fn build_reg(d: &Path, store: bool) -> Registry {
    Registry::parse(&format!(
            r#"{{"paths": {{"{}": "t"}}, "trackers": {{"t": {{"github": "o/r", "buildWorkflows": ["{BUILD}"]{} }}}}}}"#,
            d.display(),
            if store { r#", "artifactStore": "tools/art.py""# } else { "" }
        ))
        .unwrap()
}

#[test]
fn a_build_runs_artifacts_come_from_github_and_the_store_expired_ones_last() {
    let d = scratch("arts");
    let (p, b) = (paths(&d), Builds::default());
    let reg = build_reg(&d, true);
    let both = Both {
            gh: Ok(GH_ARTS.into()),
            store: Ok("release-g-server 9 2027-03-01T19:15:04Z 81182720\nrelease-g-mac-logs 9 2027-01-16T00:00:00Z 1048576\nnoise\n".into()),
            calls: RefCell::new(vec![]),
        };
    let run = build_run(9, "green");
    let a = artifacts(&env(&b, &p, &d, &both, Some(&reg)), &run);
    let names: Vec<_> = a
        .items
        .iter()
        .map(|x| (x.artifact.as_str(), x.source.as_str(), x.expired))
        .collect();
    assert_eq!(
        names,
        [
            ("release-g-mac", "github", false),
            ("release-g-mac-logs", "store", false),
            ("release-g-server", "store", false),
            ("old", "github", true),
        ]
    );
    assert_eq!(a.items[0].size_text, "5.0M");
    assert_eq!(a.says, "4 artifacts, 83M live");
    assert!(a.errors.is_empty() && a.note.is_empty());
    let calls = both.calls.borrow();
    assert!(calls[0].contains("repos/o/r/actions/runs/9/artifacts"));
    assert!(
        calls[1].starts_with("env GITHUB_REPOSITORY=o/r python3 "),
        "{}",
        calls[1]
    );
    assert!(calls[1].ends_with("tools/art.py ls  --run 9"));
    drop(calls);
    // a finished run is kept for good: a day later neither source is asked again.
    let later = Env {
        now: NOW + 86_400,
        ..env(&b, &p, &d, &both, Some(&reg))
    };
    let again = artifacts(&later, &run);
    assert_eq!(both.calls.borrow().len(), 2);
    assert!(
        again.items.iter().filter(|x| x.expired).count() == 2,
        "the clock expires the one that was live"
    );
    assert_eq!(again.says, "4 artifacts, 82M live");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn artifacts_say_why_they_are_empty_and_a_failed_source_is_named_and_asked_again() {
    let d = scratch("arts-empty");
    let (p, b) = (paths(&d), Builds::default());
    let gh = Fake::new(Ok(r#"{"total_count":0,"artifacts":[]}"#));
    let reg = build_reg(&d, false);
    // negative control: a workflow no registry entry calls a build.
    let tests = run_of(1, "abc1234", "green", NOW);
    assert!(artifacts(&env(&b, &p, &d, &gh, Some(&reg)), &tests)
        .note
        .full()
        .starts_with("no declared builds:"));
    assert!(artifacts(&env(&b, &p, &d, &gh, None), &tests)
        .note
        .full()
        .contains("no project map"));
    assert_eq!(gh.count(), 0);
    let done = artifacts(&env(&b, &p, &d, &gh, Some(&reg)), &build_run(2, "green"));
    assert!(done.note.full().contains("retention"), "{}", done.note);
    let open = artifacts(&env(&b, &p, &d, &gh, Some(&reg)), &build_run(3, "running"));
    assert!(
        open.note.full().contains("as the jobs end"),
        "{}",
        open.note
    );
    // a failed read is not kept: the next open asks again, and the page names the source.
    let down = Fake::new(Err("gh: HTTP 502"));
    let run = build_run(4, "green");
    let a = artifacts(&env(&b, &p, &d, &down, Some(&reg)), &run);
    assert_eq!(a.errors, ["GitHub: gh: HTTP 502"]);
    assert!(a.note.is_empty() && a.items.is_empty());
    artifacts(&env(&b, &p, &d, &down, Some(&reg)), &run);
    assert_eq!(down.count(), 2);
    // a running run's list is read again past the ttl, not before.
    let at = |now: i64| Env {
        now,
        ..env(&b, &p, &d, &gh, Some(&reg))
    };
    let before = gh.count();
    artifacts(&at(NOW + LIVE_TTL_SECS - 1), &build_run(3, "running"));
    assert_eq!(gh.count(), before);
    artifacts(&at(NOW + LIVE_TTL_SECS), &build_run(3, "running"));
    assert_eq!(gh.count(), before + 1);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_store_lister_is_a_path_inside_the_clone() {
    let d = scratch("arts-path");
    let (p, b) = (paths(&d), Builds::default());
    let both = Both {
        gh: Ok("{}".into()),
        store: Ok(String::new()),
        calls: RefCell::new(vec![]),
    };
    let reg = Registry::parse(&format!(
            r#"{{"paths": {{"{}": "t"}}, "trackers": {{"t": {{"github": "o/r", "buildWorkflows": ["{BUILD}"], "artifactStore": "../x.py"}}}}}}"#,
            d.display()
        ))
        .unwrap();
    let a = artifacts(&env(&b, &p, &d, &both, Some(&reg)), &build_run(5, "green"));
    assert!(
        a.errors[0]
            .full()
            .starts_with("store: artifactStore ../x.py"),
        "{:?}",
        a.errors
    );
    assert_eq!(both.calls.borrow().len(), 1, "the lister never ran");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_rerun_reads_its_own_list_an_empty_finished_list_is_asked_again_and_a_lister_in_a_new_format_is_named(
) {
    let d = scratch("arts-keep");
    let (p, b) = (paths(&d), Builds::default());
    let reg = build_reg(&d, true);
    let both = Both {
        gh: Ok(GH_ARTS.into()),
        store: Ok("a 9 2027-03-01T00:00:00Z 1\n".into()),
        calls: RefCell::new(vec![]),
    };
    let first = build_run(9, "green");
    artifacts(&env(&b, &p, &d, &both, Some(&reg)), &first);
    let again = Run {
        attempt: 2,
        ..first.clone()
    };
    artifacts(&env(&b, &p, &d, &both, Some(&reg)), &again);
    assert_eq!(
        both.calls.borrow().len(),
        4,
        "attempt 2 is not served attempt 1's list"
    );

    // an upload the store had not indexed yet leaves an empty list, which is not kept for good.
    let empty = Both {
        gh: Ok("{}".into()),
        store: Ok(String::new()),
        calls: RefCell::new(vec![]),
    };
    let run = build_run(10, "green");
    artifacts(&env(&b, &p, &d, &empty, Some(&reg)), &run);
    let later = Env {
        now: NOW + LIVE_TTL_SECS,
        ..env(&b, &p, &d, &empty, Some(&reg))
    };
    artifacts(&later, &run);
    assert_eq!(empty.calls.borrow().len(), 4);

    let odd = Both {
        gh: Ok("{}".into()),
        store: Ok("a b c\nd e f g\n".into()),
        calls: RefCell::new(vec![]),
    };
    let a = artifacts(&env(&b, &p, &d, &odd, Some(&reg)), &build_run(11, "green"));
    assert!(
        a.errors[0]
            .full()
            .starts_with("store: 2 lines of the lister's answer"),
        "{:?}",
        a.errors
    );
    let _ = std::fs::remove_dir_all(&d);
}
