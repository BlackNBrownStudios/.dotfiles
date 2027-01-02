use super::*;
use crate::agent_lanes::Lane;
use crate::view::markdown::markdown;
use serde_json::{json, Value};

/// `fleet-bench bottleneck --json`, cut to three rows, one unreadable.
const BOTTLENECK: &str = r#"{"rows":[
  {"key":"pool:light","what":"Pool queue: light","h":6.9077,"unit":"job-hours","detail":"1070 jobs in 24h waited a mean 0.4m","jobs":1070},
  {"key":"runs","what":"Local runs not passed","h":null,"unit":"editor-hours","detail":null},
  {"key":"waiting","what":"Sessions waiting on you","h":303.2,"unit":"session-hours","detail":"hub:3 23.8h"}
],"branches":[{"branch":"a","not_passed":2,"h":1.0},{"branch":"b","not_passed":9,"h":4.25}]}"#;

/// `fleet-bench queue --json`, the fields the line and the table read.
const QUEUE: &str = r#"{"since":"2026-12-23","active":{"running":1,"queued":4,"review":1},
  "done":{"ok":3,"failed":1,"cancelled":1},
  "wait_minutes_median":12,"wait_minutes_p90":150,"started_at_once":3,"to_pr_minutes_median":95,
  "by_project":{
    "app":{"done":2,"ok":1,"failed":0,"cancelled":1,"prs":0,"wait_minutes_median":30,"to_pr_minutes_median":null},
    "game":{"done":3,"ok":2,"failed":1,"cancelled":0,"prs":2,"wait_minutes_median":10,"to_pr_minutes_median":95}}}"#;

struct Fake {
    bottleneck: Result<&'static str, &'static str>,
    queue: Result<&'static str, &'static str>,
}

impl Runner for Fake {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        let r = match a.as_slice() {
            ["fleet-bench", "bottleneck", "--json"] => self.bottleneck,
            ["fleet-bench", "queue", "--json"] => self.queue,
            _ => panic!("unexpected argv {a:?}"),
        };
        r.map(str::to_string).map_err(str::to_string)
    }
}

fn metric(name: &str, labels: Value, v: f64) -> Value {
    let mut m = labels;
    m["__name__"] = json!(name);
    json!({"metric": m, "value": [0, v.to_string()]})
}

/// One vital past its limit and one other KPI past its own.
fn gauges() -> Infra {
    let rows = vec![
        metric(
            "agent_bench_vital",
            json!({"question": "you", "kpi": "buzzes_per_day"}),
            0.0,
        ),
        metric(
            "agent_bench_kpi",
            json!({"kpi": "buzzes_per_day", "window": "7d"}),
            61.3,
        ),
        metric(
            "agent_bench_kpi_limit",
            json!({"kpi": "buzzes_per_day"}),
            15.0,
        ),
        metric(
            "agent_bench_kpi_past",
            json!({"kpi": "buzzes_per_day"}),
            1.0,
        ),
        metric(
            "agent_bench_kpi",
            json!({"kpi": "ci_minutes", "window": "7d"}),
            30.0,
        ),
        metric("agent_bench_kpi_limit", json!({"kpi": "ci_minutes"}), 20.0),
        metric("agent_bench_kpi_past", json!({"kpi": "ci_minutes"}), 1.0),
    ];
    let mut i = Infra {
        ok: true,
        ..Default::default()
    };
    let flat =
        crate::prom::flatten(&json!({"status": "success", "data": {"result": rows}})).unwrap();
    i.instant.insert("bench", flat);
    i
}

fn lanes() -> Lanes {
    Lanes {
        at: 1,
        errors: vec![],
        work_days: Some(7),
        rows: vec![
            Lane {
                harness: "claude".into(),
                model: "opus".into(),
                items: Some(10),
                landed: Some(0.75),
                redo: Some(2),
                per_pr: Some(5.0),
                ..Lane::default()
            },
            Lane {
                harness: "opencode".into(),
                model: "glm".into(),
                ..Lane::default()
            },
        ],
    }
}

fn card(fake: Fake, bench: Result<Infra, String>, lanes: Lanes) -> Scorecard {
    of(&fake, bench, lanes, 1)
}

fn whole() -> Scorecard {
    card(
        Fake {
            bottleneck: Ok(BOTTLENECK),
            queue: Ok(QUEUE),
        },
        Ok(gauges()),
        lanes(),
    )
}

#[test]
fn the_page_is_five_sections_in_the_layouts_order() {
    let ids: Vec<&str> = page(&whole()).iter().map(|s| s.id).collect();
    assert_eq!(ids, crate::layout::sections("scorecard"));
    assert_eq!(ids, ["front", "past", "bottlenecks", "queue", "models"]);
    assert!(whole().errors().is_empty());
}

#[test]
fn the_markdown_says_each_section_as_the_hubs_draw_it() {
    let md = markdown(&page(&whole()));
    for want in [
        "## Front page\n\n1 of 1 off target\n\n- You: 61.3, buzzes a day, limit 15",
        // The vital's own KPI stays on the front page; the other one past its limit is listed.
        "## Past their limit (1)\n\n- KPI: Past limit, ci minutes 30, limit 20",
        "## Bottlenecks (3)\n\nHours lost over the last 24h",
        // Most hours first, an unreadable row last as `?`.
        "| Sessions waiting on you | 303.2 | session-hours | hub:3 23.8h |\n| Pool queue: light | 6.9 | job-hours | 1070 jobs in 24h waited a mean 0.4m |\n| Local runs not passed | ? | editor-hours |  |",
        "| b | 9 | 4.3 |\n| a | 2 | 1 |",
        "## Queue\n\nqueue 7d: 5 done (3 ok, 1 failed, 1 cancelled), 2 with a PR",
        "- queued: 4\n- review: 1\n- running: 1",
        "| game | 3 | 2 | 1 | 0 | 2 | 10m | 95m |\n| app | 2 | 1 | 0 | 1 | 0 | 30m | - |",
        "## Models (2)",
        "| claude | opus | 10 | 75% | 2 | $5.00 |\n| opencode | glm | - | - | - | - |",
    ] {
        assert!(md.contains(want), "missing {want:?} in\n{md}");
    }
}

#[test]
fn a_failed_read_says_unread_in_its_own_section_and_counts_as_an_error() {
    let mut l = lanes();
    l.errors = vec![Shown::note("fleet-bench models: exit 1")];
    let c = card(
        Fake {
            bottleneck: Err("exit 2"),
            queue: Ok("not json"),
        },
        Err("prometheus down".into()),
        l,
    );
    let md = markdown(&page(&c));
    for want in [
        "## Front page\n\nunread: prometheus down",
        "## Past their limit\n\nunread: prometheus down",
        "## Bottlenecks\n\nunread: exit 2",
        "## Queue\n\nunread: ",
        "## Models\n\nunread: fleet-bench models: exit 1",
    ] {
        assert!(md.contains(want), "missing {want:?} in\n{md}");
    }
    // The gauges are one read for two sections, so one error.
    assert_eq!(c.errors().len(), 4);
}

#[test]
fn no_other_kpi_past_its_limit_says_so_and_is_no_error() {
    let mut i = gauges();
    i.instant
        .get_mut("bench")
        .unwrap()
        .retain(|s| s.label("kpi") != "ci_minutes");
    let c = card(
        Fake {
            bottleneck: Ok(BOTTLENECK),
            queue: Ok(QUEUE),
        },
        Ok(i),
        lanes(),
    );
    let md = markdown(&page(&c));
    assert!(
        md.contains("## Past their limit\n\nevery KPI outside the front page is within its limit")
    );
}
