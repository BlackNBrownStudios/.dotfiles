use super::*;
use crate::boards::{day_row, merges_by_hour};
use serde_json::json;

fn record() -> Value {
    json!({
        "date": "2026-11-03", "live": true,
        "gathered_at": "2026-11-03T12:26:03-0800", "unreadable": [],
        "merged": [
            {"repo": ".dotfiles", "project": "dotfiles", "merged_at": "2026-11-03T18:07:38Z", "area": "Agent runtime"},
            {"repo": "unity-core-playground", "project": "game", "merged_at": "2026-11-03T17:04:06Z", "area": "Games"}
        ],
        "open": [{"repo": "x", "number": 1}],
        "waiting": {"main": [{"repo": "r"}], "needs": [{"who": "d"}], "asks": [{"id": "a"}]},
        "fleet": {"sessions": {"working": 27, "need_you": 8, "stalled": 0, "ready_to_close": "?", "chat": 2},
                  "holds": [{"resource": "gpu", "since": "2026-11-03T12:00:00-0800", "by": "a"}], "unity_runs": 3},
        "bench": {"headline": "bench 24h: 108 sessions",
                  "sessions": [{"target": "hub/dotfiles:1", "phase": "6/6", "working_h": 18.3,
                                "waiting_h": 0.6, "prs_merged": 7, "ci_reds": 0}]},
        "usage": [{"project": "TOTAL", "sessions": 65}],
        "timeline": ["2026-11-03 11:50  hub/dotfiles:1  new: NEEDS",
                     "2026-11-03 12:06  lab/agent-10:1  stage NEEDS -> WORKING"]
    })
}

// 2026-11-03 20:30Z
const NOW: i64 = 1_793_737_800;

fn page(rec: &Value) -> Value {
    let g = merges_by_hour(rec, &jiff::tz::TimeZone::UTC);
    serde_json::to_value(day(Some(rec), &g, NOW)).unwrap()
}

#[test]
fn a_day_is_its_head_figures_sessions_hours_and_timeline_in_that_order() {
    let p = page(&record());
    let ids: Vec<&str> = p
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["day", "sessions", "hours", "timeline"]);
    let text = p.to_string();
    assert!(
        text.contains("Tue 2026-11-03") && text.contains("live, gathered"),
        "{text}"
    );
    let tiles = &p[0]["parts"][0]["tiles"];
    let values: Vec<String> = tiles
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["value"].to_string())
        .collect();
    assert!(
        values[0].contains('2') && values[2].contains('3') && values[3].contains("65"),
        "{values:?}"
    );
    assert!(
        !text.contains("since ?") && !text.contains("gathered ?"),
        "the record's own stamps, whose offset has no colon, are read: {text}"
    );
    assert!(text.contains("bench 24h: 108 sessions"), "{text}");
    // The sessions table: the main column never hides, the target loses its window.
    let t = &p[1]["parts"][0];
    let r = record();
    let secs = day(Some(&r), &merges_by_hour(&r, &jiff::tz::TimeZone::UTC), NOW);
    let Part::Table(lb) = &secs[1].parts[0] else {
        panic!("sessions is a table")
    };
    assert_eq!((lb.cols[0].drop, lb.cols[0].flex), (0, 16));
    assert_eq!(t["rows"][0]["cells"][8]["v"], "dotfiles", "{t}");
    // Newest timeline line first, the date dropped.
    let tl = p[3]["parts"].to_string();
    assert!(
        tl.find("stage NEEDS").unwrap() < tl.find("new: NEEDS").unwrap(),
        "{tl}"
    );
    assert!(!tl.contains("2026-11-03 12:06"), "{tl}");
}

#[test]
fn the_fleet_counts_and_holds_are_tiles_never_a_line_of_small_text() {
    let p = page(&record());
    let text = p.to_string();
    let parts = p[0]["parts"].as_array().unwrap();
    let fleet = parts
        .iter()
        .filter(|x| x["kind"] == "tiles")
        .nth(1)
        .expect("a second tile row: the fleet's");
    let pairs: Vec<String> = fleet["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| format!("{} {}", t["label"]["text"], t["value"]["text"]).replace('"', ""))
        .collect();
    assert_eq!(
        pairs,
        [
            "working 27",
            "need you 8",
            "stalled 0",
            "ready ?",
            "chat 2",
            "unity runs 3",
            "gpu hold held"
        ],
        "{fleet}"
    );
    let hold = &fleet["tiles"][6];
    assert_eq!(hold["tone"], "warn", "{hold}");
    assert!(hold["sub"].to_string().contains("since"), "{hold}");
    assert!(
        parts
            .iter()
            .filter(|x| x["kind"] == "line")
            .all(|l| !l.to_string().contains("working") && !l.to_string().contains("gpu")),
        "{text}"
    );
}

#[test]
fn the_open_tile_counts_the_old_prs_and_waiting_links_home() {
    let mut rec = record();
    let pr = |at: &str| json!({"repo": "x", "updated_at": at});
    rec["open"] = json!([
        pr("2026-11-03T09:00:00Z"),
        pr("2026-10-20T09:00:00Z"),
        pr("2026-10-01T09:00:00Z")
    ]);
    let tiles = |rec: &Value, now: i64| {
        let g = merges_by_hour(rec, &jiff::tz::TimeZone::UTC);
        let p = serde_json::to_value(day(Some(rec), &g, now)).unwrap();
        p[0]["parts"][0]["tiles"].clone()
    };
    let t = tiles(&rec, NOW);
    let open = t[1].to_string();
    assert!(open.contains("2 older than 7 days"), "{open}");
    let waits = t[2]["sub"].to_string();
    assert!(
        waits.contains("Home answers them") && waits.contains("#home"),
        "{waits}"
    );
    // Both hubs join runs with a space, so a run of its own for the comma reads "asks , Home".
    assert!(waits.contains("asks,\""), "{waits}");
    // A past day keeps the count it had: its age is measured from when it was gathered.
    let past = tiles(&rec, NOW + 60 * 86_400);
    assert_eq!(past[1], t[1]);
    assert_eq!(past[2]["value"], t[2]["value"]);
    assert!(
        !past[2].to_string().contains("#home"),
        "Home lists only now"
    );
    rec["waiting"] = json!({});
    rec["open"] = json!([]);
    let none = tiles(&rec, NOW);
    assert!(!none[1].to_string().contains("older"));
    assert!(!none[2].to_string().contains("#home"));
}

#[test]
fn a_past_day_says_it_is_past_and_no_record_says_who_writes_one() {
    let mut r = record();
    r["live"] = false.into();
    assert!(page(&r)
        .to_string()
        .contains("past day, last gathered 2026-11-03 12:26"));
    let none = serde_json::to_value(day(None, &HourGrid::default(), NOW)).unwrap();
    assert!(none.to_string().contains("day-log.timer"));
}

#[test]
fn merges_by_hour_are_a_bar_per_hour_and_none_when_nothing_merged() {
    let c = by_hour(&merges_by_hour(&record(), &jiff::tz::TimeZone::UTC)).unwrap();
    assert_eq!(c.bars.len(), 24);
    assert_eq!(c.bars[18].segs[0].v, 1.0, "dotfiles first by name at a tie");
    assert!(
        c.bars[17].tip.full().contains("17:00 1 merged\ngame 1"),
        "{:?}",
        c.bars[17].tip
    );
    assert!(by_hour(&HourGrid::default()).is_none());
}

#[test]
fn history_is_a_bar_per_day_by_area_and_ci_hours_with_a_gap_for_an_unmeasured_day() {
    let mut old = record();
    old["merged"] = json!([]);
    old["ci"] =
        json!({"repos": {"a": {"cost": {"runs": 204, "hours": {"pool": 186.6, "gate": 161.02}}}}});
    let rows = vec![
        day_row("2026-11-02", &old),
        day_row("2026-11-03", &record()),
    ];
    let s = history(&rows, "2026-11-03").unwrap();
    let [Part::Chart(merged), Part::Chart(ci)] = &s.parts[..] else {
        panic!("{s:?}")
    };
    assert_eq!(merged.sel, "2026-11-03");
    assert!(merged.bars[1]
        .tip
        .full()
        .contains("Tue 2026-11-03: 2 merged in 2 repo(s)"));
    assert!(ci.bars[0].tip.full().contains("186.6 h on the pool"));
    assert!(ci.bars[1].none);
    assert!(history(&[], "").is_none(), "the day's section says it once");
}
