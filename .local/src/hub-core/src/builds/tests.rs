use super::*;
use crate::job_archive::Held;

const NOW: i64 = 1_794_000_000;

fn iso(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .unwrap()
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

fn line(id: u64, status: &str, conclusion: Option<&str>, age: i64, branch: &str) -> String {
    let created = iso(NOW - age);
    let ended = conclusion.map(|_| iso(NOW - age + 90));
    serde_json::json!({
        "forge": "github", "repo": "Org/app", "id": id, "attempt": 1,
        "workflow": "Tests", "title": "t", "branch": branch, "event": "pull_request",
        "sha": "abc", "status": status, "conclusion": conclusion,
        "created_at": created, "started_at": created, "ended_at": ended,
        "prs": [7], "url": format!("https://github.com/Org/app/actions/runs/{id}"),
    })
    .to_string()
}

#[test]
fn a_run_is_its_last_line_and_a_run_past_the_window_is_dropped() {
    let text = [
        line(1, "in_progress", None, 600, "feat/a"),
        line(1, "completed", Some("failure"), 600, "feat/a"),
        line(2, "completed", Some("success"), 300, "feat/b"),
        line(3, "completed", Some("success"), 31 * 86400, "feat/old"),
        "not json".to_string(),
    ]
    .join("\n");
    let (rows, bad) = parse(&text, NOW);
    assert_eq!(bad, 1);
    assert_eq!(rows.len(), 2);
    let one = rows.iter().find(|r| r.id == 1).unwrap();
    assert_eq!((one.state.as_str(), one.took), ("red", Some(90)));
    assert_eq!(one.level, Level::Bad);
}

#[test]
fn a_run_is_found_by_its_id_and_its_pr_and_opens_its_record() {
    use crate::table::View;
    let text = [
        line(41, "completed", Some("success"), 100, "a"),
        line(4, "completed", Some("failure"), 50, "b"),
    ]
    .join("\n");
    let (mut rows, _) = parse(&text, NOW);
    for r in &mut rows {
        r.prs = vec![7];
    }
    let ids = |q: &str| -> Vec<u64> {
        View::new::<Run>(q, "", "", "")
            .apply(&rows)
            .iter()
            .map(|r| r.id)
            .collect()
    };
    assert_eq!(ids("id:=4"), [4], "exact: 41 is another run");
    assert_eq!(ids("pr:=org/app#7").len(), 2, "both built PR 7");
    assert!(ids("pr:=Org/app#70").is_empty());
    let r = &rows[0];
    assert_eq!(r.pr_refs(), ["Org/app#7"]);
    let page = format!("{}/{}", r.project(), r.id);
    assert_eq!(
        r.link("workflow"),
        Some(Link::to(Kind::CiRun, page.clone()))
    );
    assert_eq!(ids(&run_query(&page)), [r.id], "its repo and id");
    assert!(
        ids(&run_query("Other/app/41")).is_empty(),
        "another repo's run 41 is not this one"
    );
    assert_eq!(run_query(" 4 "), "id:=4");
    assert_eq!(r.link("repo"), Some(Link::to(Kind::Project, r.project())));
    assert_eq!(r.link("branch"), None);
}

#[test]
fn live_runs_come_first_then_the_newest() {
    let text = [
        line(1, "completed", Some("success"), 100, "a"),
        line(2, "completed", Some("failure"), 50, "b"),
        line(3, "queued", None, 900, "c"),
        line(4, "in_progress", None, 800, "d"),
    ]
    .join("\n");
    let (rows, _) = parse(&text, NOW);
    let ids: Vec<u64> = rows.iter().map(|r| r.id).collect();
    assert_eq!(ids, [4, 3, 2, 1]);
    assert_eq!(rows[0].took, Some(800), "a running run's time so far");
    assert_eq!(rows[1].took, Some(900), "a queued run's wait");
}

#[test]
fn counts_say_what_they_counted() {
    let text = [
        line(1, "in_progress", None, 10, "a"),
        line(2, "completed", Some("failure"), 20, "b"),
        line(3, "completed", Some("cancelled"), 30, "c"),
    ]
    .join("\n");
    let (rows, _) = parse(&text, NOW);
    let c = Counts::of(&rows, NOW);
    assert_eq!(c.says(), "3 runs in 30 days: 1 running, 0 queued, 1 red");
    let red = rows.iter().find(|r| r.id == 2).unwrap().started;
    assert_eq!(c.level(), Level::Bad, "a red run begun within the day");
    let later = Counts::of(&rows, red + RECENT_SECS + 1);
    assert_eq!(
        (later.red, later.level()),
        (1, Level::Ok),
        "an old red is history"
    );
    // A recent red or an unread ledger puts a count on Infra's CI inner tab; an old red does
    // not.
    let builds = |counts| Builds {
        counts,
        ..Default::default()
    };
    let look = |b: Builds| b.needs_look(Scope::All);
    assert!(look(builds(c)) && !look(builds(later)));
    let unread = Builds {
        errors: vec![Shown::note("runs.jsonl: unreadable")],
        ..Default::default()
    };
    assert!(unread.needs_look(Scope::Release));
    assert_eq!(rows.iter().find(|r| r.id == 3).unwrap().state, "other");
}

#[test]
fn a_branch_with_a_session_has_an_owner_and_a_hand_pushed_one_shows_nothing() {
    let state = serde_json::json!({"sessions": [
        {"target": "lab/dotfiles-agent-32:1", "branch": "feat/a"},
        {"target": "lab/dotfiles-agent-33:1", "branch": "feat/a"},
        {"target": "hub/dotfiles:2", "branch": "main"},
        {"target": "lab/x:1", "branch": ""},
    ]});
    let o = crate::release_graph::live(&state);
    assert_eq!(o["feat/a"], "dotfiles-agent-32, dotfiles-agent-33");
    assert_eq!(o.len(), 1, "main and an empty branch are nobody's");
    let (rows, _) = parse(&line(1, "queued", None, 5, "by-hand"), NOW);
    assert_eq!(rows[0].val("owner"), Val::None);
}

#[test]
fn the_sync_record_names_each_repo_it_could_not_read() {
    let (at, errors) = synced(
        r#"{"generated_at":"2026-11-08T14:16:22Z","repos":{
                "github:a/b":{"error":null},"github:c/d":{"error":"403 rate limited"}}}"#,
    )
    .unwrap();
    assert!(at > 0);
    assert_eq!(errors, ["github:c/d: 403 rate limited"]);
    assert!(synced("nope").is_err());
}

#[test]
fn repos_that_share_an_error_read_as_one_line() {
    let (_, errors) = synced(
        r#"{"generated_at":"2026-11-08T14:16:22Z","repos":{
                "github:o/a":{"error":"GitHub API rate limit hit"},
                "github:p/b":{"error":"GitHub API rate limit hit"},
                "github:o/c":{"error":"HTTP 502"}}}"#,
    )
    .unwrap();
    assert_eq!(
        errors,
        [
            "GitHub API rate limit hit (2 repos: o/a, p/b)",
            "github:o/c: HTTP 502"
        ]
    );
}

/// An empty PR store beside the ledger.
fn store(d: &Path) -> PathBuf {
    let p = d.join("prs");
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn the_streamed_ledger_reads_as_its_whole_text_does() {
    let d = std::env::temp_dir().join(format!("hub-builds-stream-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("runs.jsonl");
    let first = line(7, "in_progress", None, 600, "x");
    let text = [
        first.clone(),
        String::new(),
        "not json".into(),
        line(7, "completed", Some("success"), 600, "x") + "\r",
        line(8, "completed", Some("failure"), 60, "y"),
    ]
    .join("\n");
    std::fs::write(&f, &text).unwrap();
    let (streamed, bad) = read_ledger(&f, NOW).unwrap();
    let (whole, whole_bad) = parse(&text, NOW);
    assert_eq!((bad, whole_bad), (1, 1));
    let keys = |rows: &[Run]| -> Vec<_> { rows.iter().map(|r| (r.id, r.state.clone())).collect() };
    assert_eq!(keys(&streamed), keys(&whole));
    assert_eq!(streamed.len(), 2, "a run's last line wins");
    let mut bytes = text.clone().into_bytes();
    bytes.splice(0..0, *b"\xff\n");
    std::fs::write(&f, bytes).unwrap();
    let (rows, bad) = read_ledger(&f, NOW).unwrap();
    assert_eq!(
        (keys(&rows), bad),
        (keys(&whole), 2),
        "a line that is not UTF-8 is one bad line, and the runs after it still read"
    );
    std::fs::remove_dir_all(&d).unwrap();
    assert!(read_ledger(&f, NOW).unwrap_err().contains("runs.jsonl"));
}

#[test]
fn a_missing_ledger_is_an_error_and_the_rest_still_reads() {
    let d = std::env::temp_dir().join(format!("hub-builds-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("sync.json"),
        r#"{"generated_at":"2026-11-08T14:16:22Z","repos":{}}"#,
    )
    .unwrap();
    let p = Paths {
        ledger: d.join("runs.jsonl"),
        sync: d.join("sync.json"),
        fleet: d.join("state.json"),
        prs: store(&d),
        jobs: d.join("jobs.jsonl").into(),
        quarantine: d.join("quarantine.json"),
        run_tags: d.join("run-tags.jsonl"),
    };
    let b = read(&p, None, NOW);
    std::fs::remove_dir_all(&d).unwrap();
    assert!(b.rows.is_empty());
    assert!(b.errors[0].full().contains("runs.jsonl"), "{:?}", b.errors);
    assert!(b
        .errors
        .iter()
        .any(|e| e.full().starts_with("owner session")));
    assert!(b.at > 0);
}

#[test]
fn a_log_is_looked_up_by_key_and_a_forgejo_run_points_at_itself() {
    let d = std::env::temp_dir().join(format!("hub-builds-log-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let fj = line(5, "completed", Some("failure"), 60, "x")
        .replace("\"github\"", "\"forgejo\"")
        .replace("https://github.com", "https://git.example");
    std::fs::write(d.join("runs.jsonl"), fj).unwrap();
    let p = Paths {
        ledger: d.join("runs.jsonl"),
        sync: d.join("sync.json"),
        fleet: d.join("state.json"),
        prs: store(&d),
        jobs: d.join("jobs.jsonl").into(),
        quarantine: d.join("quarantine.json"),
        run_tags: d.join("run-tags.jsonl"),
    };
    let key = |id| RunKey {
        forge: "forgejo".into(),
        repo: "Org/app".into(),
        id,
        attempt: 1,
    };
    let got = log(&p, &jobs::Paths::from_env(), &key(5), NOW);
    let missing = log(&p, &jobs::Paths::from_env(), &key(6), NOW);
    std::fs::remove_dir_all(&d).unwrap();
    assert!(got
        .unwrap()
        .contains("https://git.example/Org/app/actions/runs/5"));
    assert!(missing.unwrap_err().contains("not in the ledger"));
}

#[test]
fn a_re_run_attempt_does_not_show_the_latest_attempts_log() {
    let d = std::env::temp_dir().join(format!("hub-builds-attempt-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let first = line(7, "completed", Some("failure"), 600, "x");
    let second = first.replace("\"attempt\":1", "\"attempt\":2");
    std::fs::write(d.join("runs.jsonl"), format!("{first}\n{second}\n")).unwrap();
    let p = Paths {
        ledger: d.join("runs.jsonl"),
        sync: d.join("sync.json"),
        fleet: d.join("state.json"),
        prs: store(&d),
        jobs: d.join("jobs.jsonl").into(),
        quarantine: d.join("quarantine.json"),
        run_tags: d.join("run-tags.jsonl"),
    };
    let key = RunKey {
        forge: "github".into(),
        repo: "Org/app".into(),
        id: 7,
        attempt: 1,
    };
    let got = log(&p, &jobs::Paths::from_env(), &key, NOW);
    std::fs::remove_dir_all(&d).unwrap();
    let got = got.unwrap();
    assert!(
        got.contains("Attempt 1 was re-run") && got.contains("/attempts/1"),
        "{got}"
    );
}

#[test]
fn the_quarantine_rides_the_read_silent_when_absent_and_red_when_unreadable() {
    let (d, p) = opened("quar", &[], "");
    assert!(
        p.is_ledger_file(&p.quarantine),
        "a new quarantine wakes the section"
    );
    let none = read(&p, None, NOW);
    assert!(none.quarantine.is_empty());
    assert_eq!(none.quarantine_error, None);
    std::fs::write(
        &p.quarantine,
        r#"{"repos":[{"repo":"Org/app","base":"main","report":{"entries":3,"rows":[]}}]}"#,
    )
    .unwrap();
    let some = read(&p, None, NOW);
    std::fs::write(&p.quarantine, "{").unwrap();
    let bad = read(&p, None, NOW);
    std::fs::remove_dir_all(&d).unwrap();
    assert_eq!(some.quarantine[0].repo, "Org/app");
    assert_eq!(some.quarantine[0].report.as_ref().unwrap().entries, 3);
    assert!(bad.quarantine.is_empty());
    assert!(
        bad.quarantine_error
            .as_ref()
            .is_some_and(|e| e.full().starts_with("quarantine.json:")),
        "{:?}",
        bad.quarantine_error
    );
    assert!(
        !bad.errors.iter().any(|e| e.full().contains("quarantine")),
        "the runs stay clean: {:?}",
        bad.errors
    );
}

/// A run ledger and job archive in a fresh directory, and the paths that read them.
fn opened(name: &str, runs: &[String], jobs: &str) -> (PathBuf, Paths) {
    let d = std::env::temp_dir().join(format!("hub-builds-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("runs.jsonl"), runs.join("\n")).unwrap();
    std::fs::write(d.join("jobs.jsonl"), jobs).unwrap();
    let p = Paths {
        ledger: d.join("runs.jsonl"),
        sync: d.join("sync.json"),
        fleet: d.join("state.json"),
        prs: store(&d),
        jobs: d.join("jobs.jsonl").into(),
        quarantine: d.join("quarantine.json"),
        run_tags: d.join("run-tags.jsonl"),
    };
    (d, p)
}

/// A runner for a test that must touch no git, gh or release-state: every call fails.
struct NoIo;

impl crate::session_actions::Runner for NoIo {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        Err(format!("no io in this test: {}", argv.join(" ")))
    }
}

/// `detail` over the ledger at `p`, joined with no queue and no releases.
fn det(p: &Paths, key: &RunKey) -> Result<RunDetail, String> {
    let b = read(p, None, NOW);
    let cache = p.ledger.with_file_name("cache");
    let o = run_page::Env {
        builds: &b,
        paths: p,
        cache: &cache,
        runner: &NoIo,
        registry: None,
        now: NOW,
    };
    detail(&o, key)
}

fn job(name: &str, runner: &str, start: i64, secs: i64) -> serde_json::Value {
    serde_json::json!({
        "id": start, "name": name, "conclusion": "success", "runner_name": runner,
        "labels": ["self-hosted", "unity"], "created_at": iso(start - 60),
        "started_at": iso(start), "completed_at": iso(start + secs), "url": "https://x/job",
        "steps": [{"number": 1, "name": "checkout", "conclusion": "success",
                   "started_at": iso(start), "completed_at": iso(start + 2)}],
    })
}

fn record(id: u64, complete: bool, jobs: Vec<serde_json::Value>) -> String {
    serde_json::json!({
        "forge": "github", "repo": "Org/app", "run_id": id, "attempt": 1,
        "source": "exporter", "complete": complete, "fetched_at": iso(NOW - 60), "jobs": jobs,
    })
    .to_string()
}

fn key(id: u64) -> RunKey {
    RunKey {
        forge: "github".into(),
        repo: "Org/app".into(),
        id,
        attempt: 1,
    }
}

#[test]
fn an_opened_run_reads_its_jobs_from_local_files_only() {
    let start = NOW - 3000;
    let mut jobs = vec![
        job("shard 2", "aws-burst-1-unity-pool-3", start, 32 * 60 + 45),
        job("report", "hp-victus-light-1", start + 10, 12),
        job("plan", "razer-laptop-light-2", start, 84),
    ];
    jobs[2]["labels"] = serde_json::json!(["self-hosted", "light"]);
    let (d, p) = opened(
        "detail",
        &[line(9, "completed", Some("failure"), 3060, "b")],
        &record(9, true, jobs),
    );
    // Only the paths go in: no Prometheus base, no GitHub token, no fetch.
    let got = det(&p, &key(9));
    let missing = det(&p, &key(10));
    std::fs::remove_dir_all(&d).unwrap();
    let got = got.unwrap();
    assert!(missing.unwrap_err().contains("not in the ledger"));
    assert_eq!(got.coverage_state, "complete");
    assert_eq!(got.jobs.len(), 3);
    let shard = &got.jobs[0];
    assert_eq!(
        (shard.class.as_str(), shard.took_text.full()),
        ("pool", "32m45")
    );
    assert_eq!(got.jobs[2].class, "light");
    assert_eq!(shard.steps_text.full(), "checkout 2s");
    assert!(
        got.header
            .full()
            .starts_with("end to end 33m45 | before first job 1m |"),
        "{}",
        got.header
    );
    assert!(
        got.header.full().ends_with("| tested abc | complete"),
        "{}",
        got.header
    );
    assert_eq!(got.attempts, [1]);
}

#[test]
fn an_interrupted_fetch_reads_partial_and_a_run_without_a_record_pending_then_unavailable() {
    let runs = [
        line(1, "completed", Some("success"), 600, "b"),
        line(2, "completed", Some("success"), 600, "b"),
        line(3, "completed", Some("success"), 7200, "b"),
    ];
    let (d, p) = opened(
        "cover",
        &runs,
        &record(1, false, vec![job("a", "x-1", NOW - 600, 60)]),
    );
    let got: Vec<String> = [1, 2, 3]
        .map(|id| det(&p, &key(id)).unwrap().coverage_state)
        .into();
    std::fs::remove_dir_all(&d).unwrap();
    // Run 2 ended 90s after it began 600s ago: the next import can still bring it.
    assert_eq!(got, ["partial", "pending", "unavailable"]);
}

#[test]
fn a_run_of_130_jobs_reads_every_one() {
    let jobs: Vec<serde_json::Value> = (0..130)
        .map(|i| {
            job(
                &format!("shard {i}"),
                "razer-laptop-unity-pool-1",
                NOW - 3000 + i,
                60,
            )
        })
        .collect();
    let (d, p) = opened(
        "many",
        &[line(4, "completed", Some("success"), 3060, "b")],
        &record(4, true, jobs),
    );
    let got = det(&p, &key(4));
    std::fs::remove_dir_all(&d).unwrap();
    let got = got.unwrap();
    assert_eq!(got.jobs.len(), 130);
    assert_eq!(got.jobs[129].job, "shard 129");
}

#[test]
fn release_runs_are_the_runs_the_graph_tied_to_a_release() {
    let runs: Vec<String> = (1..=3).map(|i| timed(i, "Tests", "success", 60)).collect();
    let (d, p) = opened("rel", &runs, "");
    let mut b = read(&p, None, NOW);
    std::fs::remove_dir_all(&d).unwrap();
    b.rows[1].release = Some(crate::release_graph::RunRelease {
        project: "app".into(),
        tag: "v1.2.0".into(),
    });
    b.released = Counts::of(b.rows_in(Scope::Release), NOW);
    let r = b.scoped(Scope::Release);
    assert_eq!(r.rows.len(), 1);
    assert_eq!(r.counts.total, 1);
    let all = b.scoped(Scope::All);
    assert_eq!((all.rows.len(), all.counts.total), (3, 3));
    assert_eq!(r.rows[0].val("release"), Val::Text("v1.2.0".into()));
    assert!(r.rows[0].text().contains("v1.2.0"));
    assert_eq!(b.rows[0].val("release"), Val::None);
}

#[test]
fn the_release_footer_counts_what_infra_runs_lists_with_the_release_facet() {
    let runs: Vec<String> = (1..=4)
        .map(|i| timed(i, "Tests", if i == 3 { "failure" } else { "success" }, 60))
        .collect();
    let (d, p) = opened("relline", &runs, "");
    let mut b = read(&p, None, NOW);
    std::fs::remove_dir_all(&d).unwrap();
    for i in [1, 2] {
        b.rows[i].release = Some(crate::release_graph::RunRelease {
            project: "app".into(),
            tag: "v1.2.0".into(),
        });
    }
    b.released = Counts::of(b.rows_in(Scope::Release), NOW);
    // agent-web keeps the read across a restart: every joined and worded field reads back.
    b.rows[1].prs = vec![7];
    b.rows[1].owner = "s1".into();
    assert!(b.rows[1].usual.is_some() && !b.class_totals.is_empty());
    crate::assert_reads_back(&b);
    // The Runs table's own query, as the footer's link carries it.
    let view = crate::table::View::new::<Run>("release:*", "", "", "");
    let (listed, _) = view.summary(&b.rows);
    let red = listed.iter().filter(|r| r.state == "red").count();
    let line = b.release_line();
    assert_eq!(
        line.says(),
        format!(
            "Release runs: {} in {KEEP_DAYS}d, {red} failed",
            listed.len()
        )
    );
    assert_eq!(listed.len(), 2);
    assert_eq!(line.n, Some(listed.len()));
    assert_eq!(line.href, "#infra/runs?bq=release:*");
}

#[test]
fn a_ledger_that_cannot_be_read_says_not_read_on_the_release_footer_never_zero() {
    let p = Paths {
        ledger: "/nonexistent/runs.jsonl".into(),
        ..Paths::from_env()
    };
    let b = read(&p, None, NOW);
    assert!(b.unread);
    let line = b.release_line();
    assert_eq!(line.says(), "Release runs: not read");
    assert_eq!(line.n, None);
    assert!(!line.says().contains('0'));
}

/// A finished run of `workflow` that took `secs`, begun an hour before `NOW`.
fn timed(id: u64, workflow: &str, conclusion: &str, secs: i64) -> String {
    let start = NOW - 3600 - id as i64;
    serde_json::json!({
        "forge": "github", "repo": "Org/app", "id": id, "attempt": 1,
        "workflow": workflow, "path": ".github/workflows/test.yml", "branch": "b",
        "status": "completed", "conclusion": conclusion, "created_at": iso(start),
        "started_at": iso(start), "ended_at": iso(start + secs),
    })
    .to_string()
}

fn running(id: u64, workflow: &str, age: i64) -> String {
    serde_json::json!({
        "forge": "github", "repo": "Org/app", "id": id, "attempt": 1,
        "workflow": workflow, "path": ".github/workflows/test.yml", "branch": "b",
        "status": "in_progress", "created_at": iso(NOW - age), "started_at": iso(NOW - age),
    })
    .to_string()
}

fn timed_rows(lines: &[String]) -> (Vec<Run>, Vec<RunTime>) {
    let (mut rows, bad) = parse(&lines.join("\n"), NOW);
    assert_eq!(bad, 0);
    let times = time(&mut rows);
    (rows, times)
}

#[test]
fn a_workflow_is_timed_by_median_and_p90_of_its_finished_runs_only() {
    let mut lines: Vec<String> = (1..=10)
        .map(|i| {
            timed(
                i,
                "Tests (affected)",
                if i <= 7 { "success" } else { "failure" },
                i as i64 * 60,
            )
        })
        .collect();
    // Cancelled and skipped runs stop early: counted, they would pull the median to a minute.
    for i in 11..=20 {
        lines.push(timed(i, "Tests (affected)", "cancelled", 5));
    }
    lines.push(timed(21, "Tests (affected)", "skipped", 1));
    // A Forgejo run whose job no runner took ends when the job was cancelled, a day on.
    lines.push(timed(22, "Tests (affected)", "abandoned", 27 * 3600));
    let (_, times) = timed_rows(&lines);
    assert_eq!(times.len(), 1);
    let t = &times[0];
    assert_eq!(t.runs, 10, "cancelled, skipped and abandoned are left out");
    assert_eq!(
        t.usual,
        Some(Usual {
            median: 300,
            p90: 540
        })
    );
    assert_eq!((t.longest, t.pass), (600, 70));
}

#[test]
fn the_pass_rate_counts_each_finished_attempt_and_leaves_out_runs_that_said_neither() {
    let mut lines: Vec<String> = [
        (1, "success"),
        (2, "failure"),
        (3, "timed_out"),
        (4, "startup_failure"),
        (5, "cancelled"),
        (6, "skipped"),
        (7, "neutral"),
        (8, "action_required"),
    ]
    .iter()
    .map(|(i, c)| timed(*i, "Tests", c, 60))
    .collect();
    lines.push(running(9, "Tests", 60));
    // A red re-run to green: two runs, one of each.
    let rerun = |attempt: u32, c: &str| {
        let mut v: Value = serde_json::from_str(&timed(10, "Tests", c, 60)).unwrap();
        v["attempt"] = attempt.into();
        v.to_string()
    };
    lines.push(rerun(1, "failure"));
    lines.push(rerun(2, "success"));
    // Another branch, and a run before the window.
    let mut other: Value = serde_json::from_str(&timed(11, "Lint", "success", 60)).unwrap();
    other["branch"] = "main".into();
    lines.push(other.to_string());
    let mut old: Value = serde_json::from_str(&timed(12, "Tests", "failure", 60)).unwrap();
    old["created_at"] = iso(NOW - 3 * 86400).into();
    lines.push(old.to_string());
    let (rows, times) = timed_rows(&lines);
    let all = pass_by_repo(&rows, NOW - 86400, NOW, None);
    let app = &all["github:Org/app"];
    assert_eq!(
        (app.all.runs, app.all.green, app.all.pass),
        (7, 3, Some(0.4286))
    );
    assert_eq!(
        (app.workflows["Tests"].runs, app.workflows["Tests"].green),
        (6, 2)
    );
    let main = pass_by_repo(&rows, NOW - 86400, NOW, Some("main"));
    assert_eq!(
        main["github:Org/app"].all.counted,
        Pass {
            runs: 1,
            green: 1,
            pass: Some(1.0)
        }
    );
    // Run times read the same verdict: 2 of 7 finished Tests runs in the 30 days, 28%.
    let tests = times.iter().find(|t| t.workflow == "Tests").unwrap();
    assert_eq!(tests.pass, 28);
    // The startup failure counts as red but is not timed: 6 of the 7 have a time.
    assert_eq!(tests.runs, 6);
    assert_eq!(agent_core::ci::verdict(None), None);
}

#[test]
fn a_cancel_is_left_out_of_the_rate_and_shown_as_its_share_beside_it() {
    let lines: Vec<String> = [
        (1, "Tests", "success"),
        (2, "Tests", "failure"),
        (3, "Tests", "cancelled"),
        (4, "Tests", "cancelled"),
        (5, "Lint", "success"),
    ]
    .iter()
    .map(|(i, w, c)| timed(*i, w, c, 60))
    .collect();
    let (rows, _) = timed_rows(&lines);
    let app = &pass_by_repo(&rows, NOW - 86400, NOW, None)["github:Org/app"];
    // 2 of 5 finished runs were cancelled; the rate stays 2 of the 3 that said pass or fail.
    assert_eq!((app.all.cancelled, app.all.cancelled_share), (2, Some(0.4)));
    assert_eq!((app.all.runs, app.all.green), (3, 2));
    let tests = &app.workflows["Tests"];
    assert_eq!((tests.cancelled, tests.cancelled_share), (2, Some(0.5)));
    assert_eq!((tests.runs, tests.green), (2, 1));
    // The control: a workflow with no cancel has a share of zero, not none.
    assert_eq!(app.workflows["Lint"].cancelled_share, Some(0.0));
    // A workflow whose only runs were skipped has no share at all, not zero.
    let mut lines = lines;
    lines.push(timed(6, "Docs", "skipped", 60));
    let (rows, _) = timed_rows(&lines);
    let app = &pass_by_repo(&rows, NOW - 86400, NOW, None)["github:Org/app"];
    assert_eq!(app.workflows["Docs"].cancelled_share, None);
    let none = pass_by_repo(&rows, NOW + 1, NOW + 2, None);
    assert!(none.is_empty(), "no run in the window, no repo row");
}

#[test]
fn a_hosts_pass_is_its_slots_last_jobs_before_the_cut_counted_by_verdict() {
    let at = |id: u64, runner: &str, conclusion: &str, done: i64| {
        let mut j = job("shard", runner, done - 60, 60);
        j["id"] = id.into();
        j["conclusion"] = conclusion.into();
        j
    };
    let pool = "aws-burst-1-unity-pool";
    let mut first = vec![
        // The oldest of five counted jobs falls out of the last 4: its red is not counted.
        at(1, &format!("{pool}-1"), "failure", NOW - 900),
        at(2, &format!("{pool}-2"), "success", NOW - 800),
        at(3, &format!("{pool}-1"), "timed_out", NOW - 700),
        at(4, &format!("{pool}-3"), "cancelled", NOW - 650),
        at(5, &format!("{pool}-2"), "success", NOW - 600),
        at(6, &format!("{pool}-1"), "success", NOW - 500),
        // At the cut: the next day's.
        at(7, &format!("{pool}-1"), "failure", NOW),
        at(8, "aws-burst-1-light-1", "failure", NOW - 400),
        at(9, "mac-mini-mac", "success", NOW - 400),
        at(10, "GitHub Actions 1000004941", "failure", NOW - 400),
        at(11, "", "failure", NOW - 400),
    ];
    // A pool job's labels name no self-hosted: it is still the host's.
    let mut gate = at(12, "deskslim-2-unity-pool-1", "failure", NOW - 400);
    gate["labels"] = serde_json::json!(["unity", "unity-gate"]);
    first.push(gate);
    // A run's last line is its record: the first write's red on job 13 is gone.
    let text = [
        record(
            1,
            false,
            vec![at(13, "ms-a2-heavy-1", "failure", NOW - 300)],
        ),
        record(1, true, vec![at(13, "ms-a2-heavy-1", "success", NOW - 300)]),
        record(2, true, first),
    ]
    .join("\n");
    let archive = Held::new(text);
    let got = pass_by_runner(&archive, None, NOW, 4).unwrap();
    assert_eq!(
        got.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "aws-burst-1-light",
            pool,
            "deskslim-2-unity-pool",
            "mac-mini-mac",
            "ms-a2-heavy"
        ]
    );
    assert_eq!(
        got[pool],
        Pass {
            runs: 4,
            green: 3,
            pass: Some(0.75)
        }
    );
    assert_eq!(got["aws-burst-1-light"].pass, Some(0.0));
    assert_eq!(got["ms-a2-heavy"].pass, Some(1.0));
    // With a since, a group whose newest counted job is older is a retired host and is left
    // out (the pool's is NOW - 500); one job at or after it keeps the whole group, its older
    // jobs counted too.
    let retired = pass_by_runner(&archive, Some(NOW - 450), NOW, 4).unwrap();
    assert_eq!(
        retired.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "aws-burst-1-light",
            "deskslim-2-unity-pool",
            "mac-mini-mac",
            "ms-a2-heavy"
        ]
    );
    let kept = pass_by_runner(&archive, Some(NOW - 550), NOW, 4).unwrap();
    assert_eq!(kept[pool], got[pool]);
    // A job that completed at the since itself is inside it.
    let at_since = pass_by_runner(&archive, Some(NOW - 500), NOW, 4).unwrap();
    assert_eq!(at_since[pool], got[pool]);
    assert_eq!(
        slots_of("razer-laptop-unity-pool-12"),
        "razer-laptop-unity-pool"
    );
    assert_eq!(slots_of("m1-playground-mac"), "m1-playground-mac");
    // An ARC pod is its scale set's; a host slot ending in five characters is not a pod.
    assert_eq!(
        slots_of("arc-repo-dotfiles-runner-xzsf2"),
        "arc-repo-dotfiles-runner"
    );
    assert_eq!(
        slots_of("arc-org-light-runner-grwsn"),
        "arc-org-light-runner"
    );
    assert_eq!(slots_of("deskslim-2-light-12345"), "deskslim-2-light");
}

#[test]
fn a_hosts_pass_fails_on_a_broken_line_mid_archive_and_not_on_a_torn_last_one() {
    let (one, two) = (record(1, true, vec![]), record(2, true, vec![]));
    let broken = Held::new(format!("{one}\nnot json\n{two}"));
    assert_eq!(
        pass_by_runner(&broken, None, NOW, 4).unwrap_err(),
        format!("{}: job archive lines that do not parse: 1", *broken)
    );
    let torn = Held::new(format!("{one}\n{{\"forge\""));
    assert!(pass_by_runner(&torn, None, NOW, 4).is_ok());
}

#[test]
fn a_bracket_drops_the_runs_arguments_and_keeps_a_workflows_own_items() {
    let args = "Tests (affected, only P.ShapeCityPlayTests P.HubPlayTests, all red, frame 250 ms)";
    assert_eq!(timed_as(args, "x"), "Tests (affected)");
    let delta = "Tests (delta of 42614501160, only P.Yard)";
    assert_eq!(timed_as(delta, "x"), "Tests (delta)");
    assert_eq!(
        timed_as("Tests (affected, frame 250 ms)", "x"),
        "Tests (affected)"
    );
    // the controls: items with no argument shape, and a comma outside a bracket, stay
    assert_eq!(timed_as("Deploy (eu, us)", "x"), "Deploy (eu, us)");
    assert_eq!(timed_as("Lint, then build", "x"), "Lint, then build");
}

#[test]
fn a_run_id_in_the_name_and_dependabots_updates_pool_under_one_name() {
    assert_eq!(
        timed_as("Tests (delta of 42614501160)", "x"),
        "Tests (delta)"
    );
    assert_eq!(timed_as("Tests (delta of 3f2a9c1d)", "x"), "Tests (delta)");
    assert_eq!(timed_as("Multi (named)", "x"), "Multi (named)");
    assert_eq!(timed_as("Release builds", "x"), "Release builds");
    assert_eq!(
        timed_as("Release builds of v0.5.0-dodginballs7", "x"),
        "Release builds"
    );
    assert_eq!(
        timed_as("Phone release of web-v1.1.0", "x"),
        "Phone release"
    );
    assert_eq!(timed_as("Proof of concept", "x"), "Proof of concept");
    assert_eq!(
        timed_as("Steam (dodginballs of 43026871395)", "x"),
        "Steam (dodginballs)"
    );
    assert_eq!(
        timed_as("Deploy v2", "x"),
        "Deploy v2",
        "a tag folds only after of"
    );
    assert_eq!(
        timed_as(
            "Cut v0.5.8 at 5ea684e11e97ff430e709e6268ec1169e43f065a",
            "x"
        ),
        "Cut"
    );
    assert_eq!(timed_as("Cut v0.5.9", "x"), "Cut");
    assert_eq!(timed_as("Cut", "x"), "Cut");
    assert_eq!(
        timed_as(
            "github_actions in / for actions/checkout - Update #1687367140",
            "dynamic/dependabot/dependabot-updates"
        ),
        "Dependabot (github_actions)"
    );
    let lines = [
        timed(1, "Tests (delta of 42614501160)", "success", 60),
        timed(2, "Tests (delta of 42718497697)", "success", 120),
        timed(3, "Tests (delta of 42862038016)", "failure", 180),
    ];
    let (rows, times) = timed_rows(&lines);
    assert!(
        rows.iter().all(|r| r.timed_as == "Tests (delta)"),
        "each row is named as it pools"
    );
    assert_eq!(times.len(), 1);
    assert_eq!(
        (times[0].workflow.as_str(), times[0].runs),
        ("Tests (delta)", 3)
    );
}

#[test]
fn a_running_run_gets_an_eta_and_turns_amber_past_its_p90() {
    let mut lines: Vec<String> = (1..=10)
        .map(|i| timed(i, "Tests", "success", i as i64 * 60))
        .collect();
    lines.push(running(30, "Tests", 120));
    lines.push(running(31, "Tests", 900));
    let (rows, _) = timed_rows(&lines);
    let on_time = rows.iter().find(|r| r.id == 30).unwrap();
    assert_eq!(on_time.eta, Some(NOW - 120 + 300));
    assert_eq!(on_time.level, Level::Ok);
    let late = rows.iter().find(|r| r.id == 31).unwrap();
    assert_eq!(late.level, Level::Warn, "900s is past the 540s p90");
    let done = rows.iter().find(|r| r.id == 1).unwrap();
    assert_eq!((done.usual.map(|u| u.median), done.eta), (Some(300), None));
}

#[test]
fn below_three_finished_runs_there_is_no_usual_and_no_eta() {
    let lines = [
        timed(1, "Soak", "success", 600),
        timed(2, "Soak", "success", 700),
        running(3, "Soak", 60),
    ];
    let (rows, times) = timed_rows(&lines);
    assert_eq!(
        (times[0].runs, times[0].usual, times[0].running),
        (2, None, 1)
    );
    assert!(rows.iter().all(|r| r.usual.is_none() && r.eta.is_none()));
    let (_, only) = timed_rows(&[running(4, "Brand new", 60)]);
    assert_eq!(
        (only[0].runs, only[0].running, only[0].pass),
        (0, 1, 0),
        "a workflow only running is still listed"
    );
}

#[test]
fn the_cap_says_how_many_it_left_out() {
    let rows: Vec<Run> = (0..LIST_ROWS as u64 + 3)
        .map(|id| Run {
            id,
            ..Default::default()
        })
        .collect();
    let (shown, more) = cap(rows.iter().collect());
    assert_eq!((shown.len(), more), (LIST_ROWS, 3));
}

#[test]
fn a_forgejo_job_index_is_the_end_of_its_page_url() {
    let at = |u| forgejo_job_index(u);
    assert_eq!(
        at("https://git.example/o/r/actions/runs/12/jobs/3"),
        Some(3)
    );
    assert_eq!(at("https://git.example/o/r/actions/runs/12/jobs/x"), None);
    assert_eq!(at("https://git.example/o/r/actions/runs/12"), None);
}

#[test]
fn a_run_row_carries_its_class_and_cost_as_a_filterable_column() {
    let mut a: serde_json::Value =
        serde_json::from_str(&line(1, "completed", Some("success"), 600, "a")).unwrap();
    a["class"] = "gate".into();
    a["cost_min"] = 12.into();
    a["cost_usd"] = 0.096.into();
    let b = line(2, "completed", Some("success"), 300, "b");
    let (rows, _) = parse(&format!("{a}\n{b}"), NOW);
    let by = |id| rows.iter().find(|r| r.id == id).unwrap();
    assert_eq!(
        (by(1).class.as_str(), by(1).cost_min, by(1).cost_usd),
        ("gate", Some(12.0), Some(0.096))
    );
    assert_eq!(
        (by(2).val("class"), by(2).val("cost")),
        (Val::Text("unclassed".into()), Val::None),
        "no class is unclassed and no cost is unknown, not $0"
    );
    assert_eq!(
        (by(1).val("class"), by(1).val("cost")),
        (Val::Text("gate".into()), Val::Num(0.096))
    );
    assert!(
        by(1).text().contains("gate"),
        "a bare word searches the class"
    );
}

#[test]
fn the_read_totals_each_class_and_the_opened_run_names_its_class_and_cost() {
    let start = NOW - 3000;
    let mut gate: serde_json::Value =
        serde_json::from_str(&line(9, "completed", Some("failure"), 3060, "b")).unwrap();
    gate["class"] = "gate".into();
    gate["cost_min"] = 35.into();
    // One job of the run has no rate, so the ledger leaves the run's own dollars null.
    gate["cost_usd"] = serde_json::Value::Null;
    let mut priced = job("shard", "GitHub Actions 3", start, 90);
    priced["billed_min"] = 2.into();
    priced["cost_usd"] = 0.016.into();
    let mut unpriced = job("pool", "x-unity-pool-1", start, 33 * 60);
    unpriced["billed_min"] = 33.into();
    unpriced["cost_usd"] = serde_json::Value::Null;
    let (d, p) = opened(
        "totals",
        &[gate.to_string()],
        &record(9, true, vec![priced, unpriced]),
    );
    let read = read(&p, None, NOW);
    let got = det(&p, &key(9));
    std::fs::remove_dir_all(&d).unwrap();
    assert_eq!(read.class_totals.len(), 1);
    assert_eq!(read.class_totals[0].class, "gate");
    assert_eq!(
        read.class_totals[0].month.words(),
        "1 run, 0.6h, 35m no rate"
    );
    let got = got.unwrap();
    assert_eq!(got.class, "gate");
    let cells: Vec<&str> = got.jobs.iter().map(|j| j.cost_text.full()).collect();
    assert_eq!(cells, ["$0.02", "33m no rate"]);
    assert_eq!(got.billed_min, 35.0);
    assert_eq!(got.cost_text.full(), "$0.02 + 33m no rate");
    assert!(
        got.header
            .full()
            .contains("| class gate | cost $0.02 + 33m no rate | tested"),
        "{}",
        got.header
    );
}

#[test]
fn the_runs_table_draws_the_columns_the_view_sorts_and_filters() {
    // The page's columns are `Run::COLUMNS` less the five a query alone names: `forge` and
    // `event` are dropdowns, `id`, `pr` and `cost` a search's (a run's record `id:=`, a PR's runs `pr:=`).
    let all = <Run as Row>::COLUMNS;
    let keys: Vec<&str> = page::cols().iter().map(|c| c.key).collect();
    assert_eq!(keys, all[..all.len() - 5]);
    assert_eq!(all[all.len() - 5..], ["forge", "event", "id", "pr", "cost"]);
}

#[test]
fn the_runs_page_is_one_section_holding_the_own_table_with_a_key_per_run() {
    use crate::table::View;
    use crate::view::{Part, Tone};
    let text = [
        line(1, "completed", Some("failure"), 600, "feat/a"),
        line(2, "completed", Some("success"), 300, "feat/b"),
    ]
    .join("\n");
    let (rows, _) = parse(&text, NOW);
    let b = Builds {
        at: NOW,
        rows: rows.clone(),
        ..Builds::default()
    };
    let (kept, table) = View::new::<Run>("state:red", "", "", "").summary(&b.rows);
    let sections = runs_page(&b, Scope::All, &kept, table, 0, "Runs", NOW);
    assert_eq!(sections.len(), 1);
    let s = &sections[0];
    assert_eq!(s.id, "runs");
    assert_eq!(s.head.as_ref().unwrap().count.as_deref(), Some("1 of 2"));
    let Some(Part::Table(t)) = s
        .parts
        .iter()
        .find(|p| matches!(p, Part::Table(t) if t.pre.is_empty()))
    else {
        panic!("no own table");
    };
    assert_eq!((t.id, t.hint), (page::ID, page::HINT));
    assert_eq!(t.rows.len(), 1);
    assert_eq!(t.rows[0].key.as_deref(), Some("github|Org/app|1|1"));
    assert_eq!(t.rows[0].cells[1].value, "red");
    assert_eq!(t.rows[0].cells[1].tone, Tone::Bad);
    assert_eq!(t.cols.len(), t.rows[0].cells.len());
}

#[test]
fn an_opened_run_is_summary_then_jobs_and_a_run_with_no_page_has_no_other_section() {
    let (rows, _) = parse(&line(5, "completed", Some("failure"), 600, "feat/a"), NOW);
    let d = run_detail::build(&rows[0], None, vec![1, 2], NOW);
    let sections = run_sections(&rows[0], &d, &[], None);
    let ids: Vec<&str> = sections.iter().map(|s| s.id).collect();
    assert_eq!(ids, ["summary", "jobs"]);
}

#[test]
fn a_past_eta_reads_how_far_over_it_is() {
    assert_eq!(eta_text(None, NOW), "-");
    assert_eq!(eta_text(Some(NOW - 720), NOW), "+12m");
}

#[test]
fn a_run_waiting_on_approval_is_queued_never_red() {
    assert_eq!(state_of("completed", Some("action_required")), "queued");
    assert_eq!(state_of("completed", Some("startup_failure")), "red");
    // NEGATIVE CONTROL: a cancel is neither red nor waiting.
    assert_eq!(state_of("completed", Some("cancelled")), "other");
}

#[test]
fn a_graph_with_no_stages_says_they_are_unknown_not_that_a_read_failed() {
    use crate::view::{Part, Tone};
    let why = "the workflow file lists no jobs: stages unknown";
    let parts = page::stages(&run_page::Stages {
        note: Shown::note(why),
        ..Default::default()
    });
    let Part::Tiles { tiles } = &parts[0] else {
        panic!("the reason is a tile")
    };
    assert_eq!(
        (tiles[0].label.full(), tiles[0].value.full(), tiles[0].tone),
        ("Stages", "Unknown", Tone::Warn)
    );
    assert_eq!(tiles[0].sub[0].text.full(), why);
    // NEGATIVE CONTROL: stages read from the file draw no such tile.
    let known = page::stages(&run_page::Stages::default());
    assert!(known.iter().all(|p| !matches!(p, Part::Tiles { .. })));
}
