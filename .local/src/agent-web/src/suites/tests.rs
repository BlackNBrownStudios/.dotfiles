use super::*;
use hub_core::quarantine::Lane;

fn suite(tier: &str, name: &str, results: &[&str]) -> Suite {
    let cases = results
        .iter()
        .enumerate()
        .map(|(i, r)| Case {
            test: format!("test {i}"),
            result: r.to_string(),
            ..Default::default()
        })
        .collect();
    Suite::new(tier, name, cases)
}

fn pick(id: u64) -> PickRun {
    PickRun {
        repo: "Org/app".into(),
        id,
        attempt: 1,
        branch: "main".into(),
        sha: "abc1234".into(),
        title: Default::default(),
        state: "green".into(),
        level: Default::default(),
        started: 0,
        prs: vec![],
        url: String::new(),
        path: String::new(),
        event: String::new(),
        rank: 0,
        artifacts: vec![],
        store: None,
    }
}

/// `get` without the reads: the page for `runs`, the repo and runs asked for, and the
/// workflows the registry declares, each lane's results from `load`.
fn page(
    b: &Builds,
    runs: &[PickRun],
    repo_q_trun: (&str, &str),
    declared: &[&str],
    load: impl Fn(&PickRun) -> Option<Loaded>,
    q: &Query,
) -> serde_json::Value {
    page_with(b, runs, repo_q_trun, declared, load, q, &Reading::default())
}

fn page_with(
    b: &Builds,
    runs: &[PickRun],
    (repo_q, trun): (&str, &str),
    declared: &[&str],
    load: impl Fn(&PickRun) -> Option<Loaded>,
    q: &Query,
    flake: &Reading,
) -> serde_json::Value {
    let ids = run_ids(trun);
    let (repo, why) = choose_repo(runs, repo_q, &ids);
    let in_repo: Vec<PickRun> = runs
        .iter()
        .filter(|r| Some(r.repo.as_str()) == repo)
        .cloned()
        .collect();
    let lanes = junit::lanes(&in_repo);
    let declared: Vec<String> = declared.iter().map(|d| d.to_string()).collect();
    let (chosen, lost) = choose_lanes(&lanes, &declared, &ids);
    let read = chosen
        .into_iter()
        .map(|(workflow, lane)| {
            let run = lane.map(|l| shown_run(l, &ids));
            LaneRead {
                workflow,
                runs: lane.map_or(&[], |l| l.runs.as_slice()),
                run,
                pinned: run.is_some_and(|r| ids.contains(&r.id)),
                loaded: run.and_then(&load).map(Arc::new),
                errors: vec![],
            }
        })
        .collect();
    let r = Read {
        builds: b,
        at: Some(b.at),
        flake,
        runs,
        repo,
        lanes: read,
        errors: why.into_iter().chain(lost).collect(),
    };
    serde_json::from_str(&render(&r, q)).unwrap()
}

fn body(l: Option<&Loaded>, q: Query) -> serde_json::Value {
    let b = Builds {
        at: 300,
        ..Default::default()
    };
    page(&b, &[pick(7), pick(6)], ("", ""), &[], |_| l.cloned(), &q)
}

/// The first lane of a page: the one most tests read.
fn lane(v: &serde_json::Value) -> &serde_json::Value {
    &v["lanes"][0]
}

fn red() -> Loaded {
    Loaded {
        suites: vec![
            suite("unit", "a.bats", &["passed", "failed"]),
            suite("unit", "b.bats", &["passed"]),
            suite("ui", "c.bats", &["passed", "skipped"]),
        ],
        ..Default::default()
    }
}

#[test]
fn the_plain_view_lists_every_suite_and_says_what_the_run_found() {
    let v = body(Some(&red()), Query::default());
    assert_eq!(lane(&v)["table"]["rows"].as_array().unwrap().len(), 3);
    assert_eq!(lane(&v)["fold"], serde_json::Value::Null);
    assert_eq!(lane(&v)["table"]["head"]["tone"], "bad");
    assert_eq!(v["totals"]["failed_suites"], 1);
    assert_eq!(lane(&v)["runs"].as_array().unwrap().len(), 2);
    assert_eq!(v["stale_after"], STALE_SECS);
}

#[test]
fn a_chip_and_the_tier_filter_keep_the_totals_of_the_whole_run() {
    let v = body(
        Some(&red()),
        Query {
            ts: "failed".into(),
            ..Default::default()
        },
    );
    assert_eq!(lane(&v)["table"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(lane(&v)["table"]["rows"][0]["cells"][0]["v"], "a.bats");
    assert_eq!(lane(&v)["table"]["view"]["total"], 3);
    let v = body(
        Some(&red()),
        Query {
            tq: "tier:ui".into(),
            ..Default::default()
        },
    );
    assert_eq!(lane(&v)["table"]["rows"][0]["cells"][0]["v"], "c.bats");
    assert_eq!(v["table"]["facets"][0]["key"], "tier");
    assert!(
        lane(&v)["table"]["view"]["facets"]
            .as_array()
            .unwrap()
            .is_empty(),
        "the bar draws the facets once"
    );
    assert_eq!(
        v["table"]["facets"][0]["values"].as_array().unwrap().len(),
        2
    );
}

#[test]
fn a_green_run_folds_to_one_line_until_a_chip_asks_for_the_rows() {
    let green = Loaded {
        suites: vec![suite("unit", "a.bats", &["passed"])],
        ..Default::default()
    };
    let v = body(Some(&green), Query::default());
    assert!(lane(&v)["table"]["rows"].as_array().unwrap().is_empty());
    assert_eq!(
        lane(&v)["fold"],
        "All green: 1 test in 1 suite: 0 failed, 0 skipped, 1 passed"
    );
    let v = body(
        Some(&green),
        Query {
            ts: "passed".into(),
            ..Default::default()
        },
    );
    assert_eq!(lane(&v)["table"]["rows"].as_array().unwrap().len(), 1);
    assert_eq!(lane(&v)["fold"], serde_json::Value::Null);
}

#[test]
fn a_long_run_pages_at_the_tests_size_and_tpg_picks_the_page() {
    let per = layout::page_rows("tests");
    let l = Loaded {
        suites: (0..per + 5)
            .map(|i| suite("unit", &format!("s{i}.bats"), &["failed"]))
            .collect(),
        ..Default::default()
    };
    let v = body(Some(&l), Query::default());
    assert_eq!(lane(&v)["table"]["rows"].as_array().unwrap().len(), per);
    assert_eq!(lane(&v)["table"]["view"]["pager"]["pages"], 2);
    assert_eq!(
        lane(&v)["table"]["view"]["shown"],
        per + 5,
        "the summary counts every page"
    );
    let v = body(
        Some(&l),
        Query {
            tpg: "2".into(),
            ..Default::default()
        },
    );
    assert_eq!(lane(&v)["table"]["rows"].as_array().unwrap().len(), 5);
    assert_eq!(lane(&v)["table"]["view"]["pager"]["page"], 2);
    assert!(v.get("more").is_none());
    // negative control: a run that fits on one page sends no pager.
    let v = body(Some(&red()), Query::default());
    assert!(lane(&v)["table"].get("pager").is_none());
}

#[test]
fn a_run_without_results_says_why_and_no_run_says_so() {
    let none = Loaded {
        note: Some(hub_core::display::Shown::note("no artifacts")),
        ..Default::default()
    };
    let v = body(Some(&none), Query::default());
    assert_eq!(lane(&v)["note"], "no artifacts");
    let b = Builds::default();
    let v = page(&b, &[], ("", ""), &[], |_| None, &Query::default());
    assert!(v["lanes"].as_array().unwrap().is_empty());
    assert_eq!(v["table"]["total"], 0);
}

fn in_lane(id: u64, workflow: &str, rank: usize, event: &str) -> PickRun {
    PickRun {
        path: workflow.into(),
        rank,
        event: event.into(),
        started: 1000 + id as i64,
        ..pick(id)
    }
}

/// A project with two declared lanes, the second with a nightly behind two newer runs.
fn two_lanes() -> Vec<PickRun> {
    vec![
        in_lane(9, "unit.yml", 0, "pull_request"),
        in_lane(8, "unit.yml", 0, "schedule"),
        in_lane(7, "play.yml", 1, "pull_request"),
        in_lane(6, "play.yml", 1, "pull_request"),
        in_lane(5, "play.yml", 1, "schedule"),
    ]
}

fn ran(id: u64) -> Loaded {
    Loaded {
        suites: vec![suite(
            "unit",
            &format!("run{id}.bats"),
            &["passed", "failed"],
        )],
        ..Default::default()
    }
}

#[test]
fn a_project_with_two_lanes_draws_two_lanes_each_on_its_latest_nightly() {
    let b = Builds::default();
    let v = page(
        &b,
        &two_lanes(),
        ("", ""),
        &["unit.yml", "play.yml"],
        |r| Some(ran(r.id)),
        &Query::default(),
    );
    let lanes = v["lanes"].as_array().unwrap();
    assert_eq!(lanes.len(), 2);
    assert_eq!(lanes[0]["workflow"], "unit.yml");
    assert_eq!(
        lanes[0]["run"]["id"], 8,
        "the nightly, not the newest pull request run"
    );
    assert_eq!(lanes[1]["workflow"], "play.yml");
    assert_eq!(lanes[1]["run"]["id"], 5);
    assert_eq!(
        lanes[1]["runs"].as_array().unwrap().len(),
        3,
        "each lane lists its own runs"
    );
    assert_eq!(lanes[1]["table"]["rows"][0]["cells"][0]["v"], "run5.bats");
    assert_eq!(v["totals"]["suites"], 2, "the totals add the lanes up");
    assert_eq!(v["totals"]["failed"], 2);
    assert_eq!(v["table"]["total"], 2, "the bar counts every lane's suites");
}

#[test]
fn a_run_asked_for_moves_only_its_own_lane() {
    let b = Builds::default();
    let v = page(
        &b,
        &two_lanes(),
        ("", "6"),
        &["unit.yml", "play.yml"],
        |r| Some(ran(r.id)),
        &Query::default(),
    );
    assert_eq!(v["lanes"][0]["run"]["id"], 8);
    assert_eq!(v["lanes"][1]["run"]["id"], 6);
    assert_eq!(
        (
            v["lanes"][0]["pinned"].as_bool(),
            v["lanes"][1]["pinned"].as_bool()
        ),
        (Some(false), Some(true)),
        "only the lane the human picked in is pinned"
    );
    let v = page(
        &b,
        &two_lanes(),
        ("", "9,6"),
        &["unit.yml", "play.yml"],
        |r| Some(ran(r.id)),
        &Query::default(),
    );
    assert_eq!(
        (
            v["lanes"][0]["run"]["id"].as_u64(),
            v["lanes"][1]["run"]["id"].as_u64()
        ),
        (Some(9), Some(6)),
        "one id a lane"
    );
    // a run that aged out falls back to every default, with a word
    let v = page(
        &b,
        &two_lanes(),
        ("", "99"),
        &["unit.yml", "play.yml"],
        |r| Some(ran(r.id)),
        &Query::default(),
    );
    assert_eq!(v["lanes"][1]["run"]["id"], 5);
    assert!(v["errors"][0].as_str().unwrap().contains("run 99"));
}

#[test]
fn a_declared_lane_with_no_finished_run_keeps_its_name_and_a_note_not_an_error() {
    let b = Builds::default();
    let runs = vec![in_lane(9, "unit.yml", 0, "schedule")];
    let v = page(
        &b,
        &runs,
        ("", ""),
        &["unit.yml", "play.yml"],
        |r| Some(ran(r.id)),
        &Query::default(),
    );
    let lanes = v["lanes"].as_array().unwrap();
    assert_eq!(lanes.len(), 2);
    assert_eq!(lanes[1]["workflow"], "play.yml");
    assert_eq!(lanes[1]["run"], serde_json::Value::Null);
    assert!(lanes[1]["table"]["empty"]["text"]
        .as_str()
        .unwrap()
        .contains("play.yml: no finished run"));
    assert!(lanes[1]["table"]["rows"].as_array().unwrap().is_empty());
    assert!(lanes[1]["errors"].as_array().unwrap().is_empty());
    assert!(v["errors"].as_array().unwrap().is_empty());
    assert_eq!(
        lanes[0]["note"],
        serde_json::Value::Null,
        "a lane's run left its artifacts"
    );
}

#[test]
fn the_repo_asked_for_scopes_the_lanes_else_the_newest_runs_repo() {
    let mut quiet = pick(3);
    quiet.repo = "Org/quiet".into();
    let runs = [pick(7), pick(6), quiet];
    assert_eq!(choose_repo(&runs, "org/QUIET", &[]).0, Some("Org/quiet"));
    assert_eq!(
        choose_repo(&runs, "", &[3]).0,
        Some("Org/quiet"),
        "a run names its repo"
    );
    assert_eq!(
        choose_repo(&runs, "Org/app", &[3]).0,
        Some("Org/app"),
        "the repo asked for wins"
    );
    let (r, why) = choose_repo(&runs, "Org/gone", &[]);
    assert_eq!(r, Some("Org/app"));
    assert!(why.unwrap().contains("Org/gone has no finished test runs"));
    assert!(choose_repo(&[], "Org/gone", &[5]).0.is_none());
    // the body offers every repo and only the chosen repo's lanes
    let b = Builds::default();
    let v = page(
        &b,
        &runs,
        ("Org/quiet", ""),
        &[],
        |_| None,
        &Query::default(),
    );
    assert_eq!(v["repos"], serde_json::json!(["Org/app", "Org/quiet"]));
    assert_eq!(v["repo"], "Org/quiet");
    assert_eq!(v["lanes"][0]["runs"].as_array().unwrap().len(), 1);
}

fn quarantined_builds() -> Builds {
    use hub_core::quarantine::{Held, Nightly, OwnerRow, Report};
    let held = |test: &str, row: &str, days_left: i64| Held {
        test: test.into(),
        ends: "2026-11-20".into(),
        row_id: row.into(),
        owner: format!("{row} fix: it"),
        days_left,
    };
    Builds {
        at: 300,
        quarantine: vec![Lane {
            repo: "org/APP".into(),
            report: Some(Report {
                entries: 3,
                rows: vec![OwnerRow {
                    row_id: "ucp-2".into(),
                    entries: 1,
                    ends: "2026-11-11".into(),
                    days_left: -1,
                }],
                tests: vec![
                    held("A.t1", "ucp-1", 8),
                    held("A.gone", "ucp-2", -1),
                    held("B.t0", "", 2),
                ],
            }),
            nightly: Some(Nightly {
                url: Some("https://github.com/org/APP/actions/runs/9".into()),
                known: 2,
                now_passing: Some(1),
                now_passing_tests: vec!["B.t0".into()],
                ..Default::default()
            }),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn held_body(l: &Loaded, q: Query) -> serde_json::Value {
    let b = quarantined_builds();
    page(&b, &[pick(7)], ("", ""), &[], |_| Some(l.clone()), &q)
}

#[test]
fn a_failure_the_runs_repo_holds_in_quarantine_is_amber_not_red() {
    let mut a = suite("playmode", "A", &["passed", "failed"]);
    a.cases[1].fullname = "A.t1".into();
    let mut gone = suite("playmode", "G", &["failed"]);
    gone.cases[0].fullname = "A.gone".into();
    let l = Loaded {
        suites: vec![
            Suite::new("playmode", "A", a.cases),
            Suite::new("playmode", "G", gone.cases),
        ],
        ..Default::default()
    };
    let v = held_body(&l, Query::default());
    let row = |name: &str| {
        lane(&v)["table"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["cells"][0]["v"] == name)
            .cloned()
            .unwrap()
    };
    assert_eq!(row("A")["cells"][1]["v"], "quarantined");
    assert_eq!(row("A")["cells"][1]["tone"], "warn");
    assert_eq!(row("A")["cells"][5]["v"], "1");
    assert_eq!(
        row("G")["cells"][1]["v"],
        "failed",
        "a test past its end is red again"
    );
    assert_eq!(v["totals"]["failed"], 1);
    assert_eq!(v["totals"]["quarantined"], 1);
    assert_eq!(v["totals"]["failed_suites"], 1);
    let chip = v["table"]["states"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "quarantined")
        .cloned()
        .unwrap();
    assert_eq!(chip["n"], 1);
    // negative control: the same results with no quarantine are both red
    let v = body(Some(&l), Query::default());
    assert_eq!(v["totals"]["failed"], 2);
    assert_eq!(v["totals"]["quarantined"], 0);
}

#[test]
fn the_quarantine_table_lists_each_held_test_with_its_lane_tile() {
    let v = held_body(&Loaded::default(), Query::default());
    let q = &v["quarantine"];
    let tile = &q["parts"][0]["tiles"][0];
    assert_eq!(tile["href"], "https://github.com/org/APP/actions/runs/9");
    assert_eq!(tile["tone"], "bad");
    assert!(tile["sub"][0]["text"]["text"]
        .as_str()
        .unwrap()
        .contains("2 known red"));
    let t = qtable(&v);
    let tests: Vec<&str> = t["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["cells"][0]["v"].as_str().unwrap())
        .collect();
    assert_eq!(tests, ["A.gone", "B.t0", "A.t1"], "the soonest end first");
    assert_eq!(t["rows"][1]["cells"][5]["v"], "now passing");
    assert_eq!(t["rows"][0]["cells"][4]["v"], "ended");
    assert_eq!(t["view"]["total"], 3);
    assert_eq!(t["rows"][0]["cells"][2]["href"], "#projects/rows/ucp-2");
    let shown = |q: Query| {
        let v = held_body(&Loaded::default(), q);
        qtable(&v)["rows"].as_array().unwrap().len()
    };
    assert_eq!(
        shown(Query {
            qs: "ended".into(),
            ..Default::default()
        }),
        1
    );
    assert_eq!(
        shown(Query {
            qq: "nightly:failing".into(),
            ..Default::default()
        }),
        2
    );
    // the suites' view keys leave the Quarantine table alone
    assert_eq!(
        shown(Query {
            ts: "failed".into(),
            ..Default::default()
        }),
        3
    );
    // no file: no section
    let v = body(None, Query::default());
    assert_eq!(v["quarantine"], serde_json::Value::Null);
}

/// The Quarantine section's table: its last part.
fn qtable(v: &serde_json::Value) -> &serde_json::Value {
    let parts = v["quarantine"]["parts"].as_array().unwrap();
    let t = parts.last().unwrap();
    assert_eq!(t["kind"], "table");
    t
}

/// A `flake.json` of the picked repo (`pick`s `Org/app`): three flagged cases and a stable one,
/// scored `age` seconds ago, over a gate window past its budget.
fn scored(age: i64) -> Reading {
    let at = jobs::now() - age;
    let case = |n: &str, f: u32, flips: u32, o: u32, up: f64, v: &str| {
        format!(
            r#""{n}":{{"fullname":"{n}","class":"C","cause":"clock","patterns":["wait"],"pooled":{{"n":100,"f":{f},"flips":{flips},"order_flips":{o},"upper":{up},"verdict":"{v}"}}}}"#
        )
    };
    let cases = [
        case("A.Locks", 100, 0, 0, 1.0, "broken"),
        case("A.Opens", 9, 3, 1, 0.14, "flaky"),
        case("A.Shuts", 4, 2, 0, 0.08, "flaky"),
        case("A.Holds", 0, 0, 0, 0.03, "stable"),
    ]
    .join(",");
    let text = format!(
        r#"{{"generated_at":{at},"repos":{{"Org/App":{{"generated_at":{at},"false_red_window":{{"days":7,"budget":0.005,"runs":1015,"false_red":22,"rate":0.0217,"over":true}},"cases":{{{cases}}}}}}}}}"#
    );
    Reading {
        file: Some(Arc::new(flake_read::parse(&text).unwrap())),
        ..Default::default()
    }
}

fn flake_body(r: &Reading, q: Query) -> serde_json::Value {
    let b = Builds {
        at: 300,
        ..Default::default()
    };
    page_with(&b, &[pick(7)], ("", ""), &[], |_| None, &q, r)["flake"].clone()
}

#[test]
fn the_flake_table_lists_the_flagged_cases_worst_first_under_the_gate_line() {
    let v = flake_body(&scored(60), Query::default());
    let rows = v["rows"].as_array().unwrap();
    let cases: Vec<&str> = rows.iter().map(|r| r["case"].as_str().unwrap()).collect();
    assert_eq!(
        cases,
        ["A.Locks", "A.Opens", "A.Shuts"],
        "the stable case is not flagged"
    );
    assert_eq!(rows[1]["verdict"], "flaky");
    assert_eq!(rows[1]["fails"]["text"], "9/100");
    assert_eq!(rows[1]["bound"]["text"], "14.0%");
    assert_eq!(rows[1]["flips"]["text"], "3o");
    assert_eq!(rows[1]["cause"], "clock");
    assert_eq!(v["repo"], "Org/App");
    assert_eq!(v["cases"], 4);
    assert_eq!(
        v["gate"]["says"],
        "gate false-red, 7 days: 22 of 1,015 (2.2%)  budget 0.5%"
    );
    assert_eq!(v["gate"]["level"], "bad");
    assert_eq!(v["stale"], serde_json::Value::Null);
    assert_eq!(v["error"], serde_json::Value::Null);
    let columns: Vec<&str> = v["table"]["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        columns,
        ["case", "verdict", "fails", "bound", "flips", "cause", "patterns"]
    );
}

#[test]
fn the_flake_keys_filter_and_leave_the_other_tables_alone() {
    let all = flake_body(
        &scored(60),
        Query {
            fs: "all".into(),
            ..Default::default()
        },
    );
    assert_eq!(all["rows"].as_array().unwrap().len(), 4);
    let one = flake_body(
        &scored(60),
        Query {
            fq: "verdict:broken".into(),
            ..Default::default()
        },
    );
    assert_eq!(one["rows"].as_array().unwrap().len(), 1);
    // the suites' and quarantine's keys do not touch it
    let other = flake_body(
        &scored(60),
        Query {
            tq: "x".into(),
            qs: "ended".into(),
            ..Default::default()
        },
    );
    assert_eq!(other["rows"].as_array().unwrap().len(), 3);
}

#[test]
fn a_stale_score_shows_the_stale_line_and_still_lists_its_rows() {
    let v = flake_body(&scored(40 * 3600), Query::default());
    assert!(
        v["stale"]
            .as_str()
            .unwrap()
            .starts_with("flake.json is 40 h old (over 36 h)"),
        "{}",
        v["stale"]
    );
    assert_eq!(v["rows"].as_array().unwrap().len(), 3);
}

#[test]
fn a_malformed_file_shows_the_parse_error_and_a_missing_one_draws_nothing() {
    let dir = std::env::temp_dir().join(format!("suites-flake-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("flake.json");
    std::fs::write(&p, "{\"repos\": [").unwrap();
    let v = flake_body(&flake_read::read(&p), Query::default());
    assert!(
        v["error"]["text"]
            .as_str()
            .unwrap()
            .starts_with("flake.json: "),
        "{v}"
    );
    assert!(v["rows"].as_array().unwrap().is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
    let v = flake_body(&Reading::default(), Query::default());
    assert_eq!(v["error"], serde_json::Value::Null);
    assert_eq!(v["repo"], serde_json::Value::Null);
    assert!(v["rows"].as_array().unwrap().is_empty());
}

type Counter = Arc<std::sync::atomic::AtomicUsize>;

type Draw = std::pin::Pin<Box<dyn std::future::Future<Output = Drawn> + Send>>;

/// A draw that counts itself when it runs (not when `shown` builds it), settled or not as asked.
fn counted(n: &Counter, settled: bool) -> impl FnOnce(Sources, Query) -> Draw + use<> {
    let n = n.clone();
    move |_, _| {
        Box::pin(async move {
            let body = format!(
                r#"{{"n":{}}}"#,
                n.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            );
            Drawn { body, settled }
        })
    }
}

thread_local! {
    static LAST: Mutex<Option<Arc<FromBuilds>>> = const { Mutex::new(None) };
}

fn sources(b: Builds) -> Sources {
    Sources {
        from: LAST.with(|last| interned(last, FromBuilds::of(&b, None))),
        builds: Arc::new(b),
        flake: Reading::default(),
        registry: None,
    }
}

fn pass(at: i64) -> Builds {
    Builds {
        at,
        ..Default::default()
    }
}

#[tokio::test]
async fn a_ledger_pass_that_changes_nothing_the_view_reads_is_not_drawn_again() {
    use std::sync::atomic::Ordering::SeqCst;
    let cache: ViewCache<Drawn, KEPT_VIEW_SECS, ShownKey> = ViewCache::new("test");
    let drawn = Counter::default();
    let q = Query::default();
    let first = shown(&cache, sources(pass(1)), q.clone(), counted(&drawn, true)).await;
    let again = shown(&cache, sources(pass(1)), q.clone(), counted(&drawn, true)).await;
    assert_eq!(
        (first.as_str(), again.as_str()),
        (r#"{"at":1,"n":0}"#, r#"{"at":1,"n":0}"#)
    );
    // The collector's next pass: a new read, a new `at`, the same runs and quarantine.
    let next = shown(&cache, sources(pass(2)), q.clone(), counted(&drawn, true)).await;
    assert_eq!(
        next, r#"{"at":2,"n":0}"#,
        "the kept draw, with the new read's age"
    );
    assert_eq!(
        drawn.load(SeqCst),
        1,
        "a pass that changes nothing draws once"
    );
}

/// The runs come through `from_builds`, as a request's do: two ledger reads that derive the same
/// runs are one view key, a quarantine change is another.
#[tokio::test]
async fn two_ledger_reads_with_the_same_runs_draw_the_view_once() {
    use std::sync::atomic::Ordering::SeqCst;
    let (from, cache) = (FromCache::new("test-from"), ViewCache::new("test"));
    let drawn = Counter::default();
    let q = Query::default();
    let mut bodies = vec![];
    for (at, quarantine) in [(1, vec![]), (2, vec![]), (3, vec![Lane::default()])] {
        let b = Arc::new(Builds {
            at,
            quarantine,
            ..Default::default()
        });
        let src = Sources {
            from: from_builds(&from, &b, None).await.unwrap(),
            builds: b,
            flake: Reading::default(),
            registry: None,
        };
        bodies.push(shown(&cache, src, q.clone(), counted(&drawn, true)).await);
        assert_eq!(drawn.load(SeqCst), if at < 3 { 1 } else { 2 });
    }
    assert_eq!(bodies[1], r#"{"at":2,"n":0}"#, "the kept draw, the new age");
}

/// NEGATIVE CONTROLS for the test above: a quarantine change is a new key, and an unsettled
/// draw (a lane that failed to load) is shown and drawn again behind the next request.
#[tokio::test]
async fn a_quarantine_change_draws_again_and_an_unsettled_body_is_redrawn_behind() {
    use std::sync::atomic::Ordering::SeqCst;
    let cache: ViewCache<Drawn, KEPT_VIEW_SECS, ShownKey> = ViewCache::new("test");
    let drawn = Counter::default();
    let q = Query::default();
    shown(&cache, sources(pass(1)), q.clone(), counted(&drawn, true)).await;
    let held = || Builds {
        at: 3,
        quarantine: vec![Lane {
            repo: "Org/app".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    assert_eq!(
        shown(&cache, sources(held()), q.clone(), counted(&drawn, false)).await,
        r#"{"at":3,"n":1}"#
    );
    assert_eq!(drawn.load(SeqCst), 2, "a quarantine change draws again");
    let (tx, behind) = tokio::sync::oneshot::channel();
    let redraw = move |_: Sources, _: Query| async move {
        let _ = tx.send(());
        Drawn {
            body: "{}".into(),
            settled: true,
        }
    };
    let late = shown(&cache, sources(held()), q.clone(), redraw).await;
    assert_eq!(
        late, r#"{"at":3,"n":1}"#,
        "the unsettled body is answered once more"
    );
    // a refresh never started drops the sender, so this fails rather than hangs
    behind
        .await
        .expect("an unsettled body is drawn again behind the request");
}

#[tokio::test]
async fn a_ledger_read_is_walked_once_however_many_requests_read_it() {
    const TESTS: &str = ".github/workflows/tests.yml";
    let registry = Arc::new(
        project_map::Registry::parse(
            r#"{"trackers": {"app": {"github": "Org/app", "testWorkflows": [".github/workflows/tests.yml"]}}}"#,
        )
        .unwrap(),
    );
    let run = |id: u64| hub_core::builds::Run {
        forge: "github".into(),
        repo: "Org/app".into(),
        id,
        attempt: 1,
        path: TESTS.into(),
        state: "green".into(),
        ..Default::default()
    };
    let read = |at: i64, ids: &[u64]| {
        Arc::new(Builds {
            at,
            rows: ids.iter().map(|&id| run(id)).collect(),
            ..Default::default()
        })
    };
    let cache = FromCache::new("test");
    let b = read(1, &[2, 1]);
    let first = from_builds(&cache, &b, Some(registry.clone()))
        .await
        .unwrap();
    let again = from_builds(&cache, &b, Some(registry.clone()))
        .await
        .unwrap();
    assert!(
        Arc::ptr_eq(&first, &again),
        "the same read answers the kept runs"
    );
    assert_eq!(first.runs.len(), 2, "the fixture's runs are pickable");
    // the collector's next pass is a new read, walked again, and the view key still finds it
    // equal when nothing it reads changed
    let next = from_builds(&cache, &read(2, &[2, 1]), Some(registry.clone()))
        .await
        .unwrap();
    assert!(
        Arc::ptr_eq(&first, &next),
        "a new ledger read that derives the same runs answers the same Arc, so the view key is a pointer compare"
    );
    // negative control: a run that finished since is a new view key
    let landed = from_builds(&cache, &read(3, &[3, 2, 1]), Some(registry))
        .await
        .unwrap();
    assert!(
        !Arc::ptr_eq(&first, &landed),
        "a new finished run is a new view key"
    );
    assert_eq!(landed.runs.len(), 3);
}

#[test]
fn a_kept_body_takes_each_reads_age_first() {
    assert_eq!(with_at(5, r#"{"lanes":[]}"#), r#"{"at":5,"lanes":[]}"#);
    assert_eq!(with_at(5, "{}"), r#"{"at":5}"#);
    assert_eq!(with_at(5, "not json"), "not json", "no object, no age");
}
