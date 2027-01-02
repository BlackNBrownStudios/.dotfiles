use super::asks::trace_of;
use super::*;
use jiff::tz::TimeZone;

#[test]
fn the_waiting_total_adds_the_reds_needs_and_asks_and_a_bare_record_waits_on_nothing() {
    let rec = serde_json::json!({"waiting": {"main": ["a"], "needs": ["b", "c"], "asks": ["d"], "other": ["e"]}});
    assert_eq!(waiting_total(&rec), 4);
    assert_eq!(waiting_total(&serde_json::json!({})), 0);
}

#[test]
fn the_day_counts_are_the_arrays_lengths_and_the_distinct_repos_and_a_bare_record_has_none() {
    let rec = serde_json::json!({
            "merged": [{"repo": "a"}, {"repo": "a"}, {"repo": "b"}],
            "open": [{"repo": "a"}],
            "waiting": {"main": ["x"], "needs": ["y"], "asks": ["p", "q"]}});
    let want = DayCounts {
        merged: 3,
        repos: 2,
        open: 1,
        nightly: 1,
        asks: 2,
    };
    assert_eq!(day_counts(&rec), want);
    assert_eq!(day_counts(&serde_json::json!({})), DayCounts::default());
}

#[test]
fn merges_by_hour_counts_each_project_per_local_hour_busiest_first() {
    let rec = serde_json::json!({"merged": [
        {"repo": ".dotfiles", "project": "dotfiles", "merged_at": "2026-11-05T16:10:00Z"},
        {"repo": ".dotfiles", "project": "dotfiles", "merged_at": "2026-11-05T16:50:00Z"},
        {"repo": "unity-core-playground", "project": "unity-core-playground", "merged_at": "2026-11-05T18:05:00Z"},
        {"repo": "freqtrade_trading_attempt", "project": "trader", "merged_at": "2026-11-05T18:30:00Z"},
        {"repo": ".dotfiles", "project": "dotfiles", "merged_at": "not a time"},
    ]});
    let pst = TimeZone::fixed(jiff::tz::offset(-8));
    let g = merges_by_hour(&rec, &pst);
    assert_eq!(g.hours, vec![8, 9, 10]);
    assert_eq!(g.total, vec![2, 0, 2]);
    let rows: Vec<_> = g
        .rows
        .iter()
        .map(|r| (r.project.as_str(), r.counts.clone(), r.total))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("dotfiles", vec![2, 0, 0], 2),
            ("trader", vec![0, 0, 1], 1),
            ("unity-core-playground", vec![0, 0, 1], 1),
        ]
    );
}

#[test]
fn merges_by_hour_uses_the_given_zone_across_midnight_utc() {
    // 07:30Z is 23:30 the evening before at UTC-8, and 07:30 at UTC.
    let rec =
        serde_json::json!({"merged": [{"repo": "game", "merged_at": "2026-11-05T07:30:00Z"}]});
    let pst = TimeZone::fixed(jiff::tz::offset(-8));
    assert_eq!(merges_by_hour(&rec, &pst).hours, vec![23]);
    assert_eq!(merges_by_hour(&rec, &TimeZone::UTC).hours, vec![7]);
}

/// America/Los_Angeles by its rule, so a test needs no zone files.
fn la() -> TimeZone {
    TimeZone::posix("PST8PDT,M3.2.0,M11.1.0").unwrap()
}

#[test]
fn merges_by_hour_follows_the_zone_across_a_clock_change() {
    // 2026-11-01 has 01:00 to 02:00 twice: 08:30Z and 09:30Z are both 01:30, 10:30Z is 02:30.
    let merged: Vec<_> = ["08:30", "09:30", "10:30"]
        .iter()
        .map(|t| serde_json::json!({"repo": "game", "merged_at": format!("2026-11-01T{t}:00Z")}))
        .collect();
    let g = merges_by_hour(&serde_json::json!({"merged": merged}), &la());
    assert_eq!((g.hours, g.total), (vec![1, 2], vec![2, 1]));
}

#[test]
fn a_record_from_before_the_project_field_counts_by_repo_without_the_dot() {
    let rec = serde_json::json!({"merged": [
        {"repo": ".dotfiles-private", "merged_at": "2026-11-05T16:10:00Z"},
        {"repo": "", "merged_at": "2026-11-05T16:10:00Z"},
    ]});
    let g = merges_by_hour(&rec, &TimeZone::UTC);
    let names: Vec<_> = g.rows.iter().map(|r| r.project.as_str()).collect();
    assert_eq!(names, vec!["dotfiles-private", "other"]);
}

#[test]
fn nothing_merged_is_an_empty_grid() {
    assert_eq!(
        merges_by_hour(&serde_json::json!({}), &TimeZone::UTC),
        HourGrid::default()
    );
    assert_eq!(
        merges_by_hour(&serde_json::json!({"merged": []}), &TimeZone::UTC),
        HourGrid::default()
    );
}

#[test]
fn phases_are_keyed_by_target_and_skip_a_plan_with_no_checklist() {
    let state = serde_json::json!({"sessions": [
        {"target": "lab/a:1", "phases_done": 3, "phases_total": 6, "next_phase": "4: weight tags", "eta": "18:20 p150", "eta_epoch": 1793900000, "overdue": {"phase": "phase 4/6", "age_min": 90}},
        {"target": "lab/b:1", "phases_done": 2, "phases_total": 2, "next_phase": null, "overdue": null},
        {"target": "lab/c:1", "phases_done": null, "phases_total": null},
    ]});
    let p = phases(&state);
    assert_eq!(p.len(), 2);
    assert_eq!(
        p["lab/a:1"],
        Phases {
            done: 3,
            total: 6,
            next: Some(crate::display::Shown::next("4: weight tags")),
            eta: Some(crate::display::Shown::note("18:20 p150")),
            eta_epoch: Some(1793900000),
            overdue: Some(serde_json::json!({"phase": "phase 4/6", "age_min": 90})),
        }
    );
    assert_eq!(p["lab/a:1"].shown(), "3/6");
    let wire = serde_json::to_value(&p["lab/a:1"]).unwrap();
    assert_eq!(
        (wire["shown"].as_str(), wire["done"].as_u64()),
        (Some("3/6"), Some(3))
    );
    let bare = serde_json::to_value(&p["lab/b:1"]).unwrap();
    assert!(
        bare.get("eta").is_none() && bare.get("overdue").is_none(),
        "{bare}"
    );
    assert_eq!(p["lab/b:1"].next, None);
    assert_eq!(p["lab/b:1"].overdue, None, "a null verdict is not overdue");
    assert_eq!(
        p["lab/b:1"].eta, None,
        "no estimate is none, not an empty string"
    );
    assert!(phases(&Value::Null).is_empty());
}

#[test]
fn rundowns_come_newest_first_with_same_minute_records_in_order() {
    let dir = std::env::temp_dir().join(format!("hub-core-rundowns-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, title: &str| {
        let text = format!("# {title}\n\n2026-11-03 12:01 UTC\n\nline one\n\nline two\n");
        std::fs::write(dir.join(name), text).unwrap();
    };
    write("2026-11-02T2359Z.md", "yesterday");
    write("2026-11-03T1201Z.md", "first");
    write("2026-11-03T1201Z-2.md", "second");
    write("2026-11-03T1201Z-10.md", "tenth");
    std::fs::write(dir.join("2026-11-03T1300Z.md.tmp"), "half written").unwrap();
    let got = rundowns(&dir, 10);
    let titles: Vec<&str> = got.iter().map(|r| r.title.text()).collect();
    assert_eq!(titles, vec!["tenth", "second", "first", "yesterday"]);
    assert_eq!(got[0].stamp, "2026-11-03 12:01 UTC");
    assert_eq!(got[0].body_md, "line one\n\nline two");
    assert_eq!(rundowns(&dir, 1).len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(rundowns(&dir, 5).is_empty(), "a missing dir is no rundowns");
}

#[test]
fn a_rundown_in_another_shape_keeps_its_text() {
    let r = parse_rundown("x.md", "just some notes\nwith no heading\n");
    assert_eq!(r.title, "x.md");
    assert_eq!(r.stamp, "");
    assert_eq!(r.body_md, "just some notes\nwith no heading");
}

#[test]
fn parses_a_stage_change() {
    let t = parse_transition(
            "2026-10-29 11:19  unity-core-playground-agent-26:1  stage WORKING -> STALLED (PR #1180 green, not merged)",
        )
        .unwrap();
    assert_eq!(t.ts, "2026-10-29 11:19");
    assert_eq!(t.target, "unity-core-playground-agent-26:1");
    assert_eq!(t.kind, "change");
    assert_eq!(t.from.as_deref(), Some("WORKING"));
    assert_eq!(t.to.as_deref(), Some("STALLED"));
    assert_eq!(t.fields, vec!["stage"]);
}

#[test]
fn parses_several_cells_on_one_line() {
    let t = parse_transition(
        "2026-10-29 11:22  dotfiles:2  sync 8 behind -> 12 behind, ci pending -> pass",
    )
    .unwrap();
    assert_eq!(t.fields, vec!["sync", "ci"]);
    assert_eq!(t.to, None);
}

#[test]
fn parses_new_and_gone() {
    let n = parse_transition(
        "2026-10-29 11:17  dotfiles:2  new: UNCLEAR (clean, nothing on the branch, no plan file)",
    )
    .unwrap();
    assert_eq!((n.kind, n.to.as_deref()), ("new", Some("UNCLEAR")));
    let g = parse_transition("2026-10-29 10:52  dotfiles:5  gone").unwrap();
    assert_eq!((g.kind, g.sid), ("gone", None));
}

#[test]
fn new_and_gone_rows_carry_their_session_id_apart_from_the_text() {
    let n = parse_transition("2026-10-29 11:17  dotfiles:2  new: WORKING (busy) sid=c5f42bb7-69d2")
        .unwrap();
    assert_eq!((n.kind, n.to.as_deref()), ("new", Some("WORKING")));
    assert_eq!(n.sid.as_deref(), Some("c5f42bb7-69d2"));
    assert_eq!(n.log_line, "new: WORKING (busy)");
    let g = parse_transition("2026-10-29 10:52  dotfiles:5  gone sid=abc").unwrap();
    assert_eq!(
        (g.kind, g.sid.as_deref(), g.log_line.as_str()),
        ("gone", Some("abc"), "gone")
    );
    // a change row is never read for an id
    let c = parse_transition("2026-10-29 10:52  dotfiles:5  stage A -> B (x sid=abc)").unwrap();
    assert_eq!((c.kind, c.sid), ("change", None));
}

#[test]
fn skips_lines_that_are_not_transitions() {
    assert_eq!(parse_transition(""), None);
    assert_eq!(parse_transition("2026-10-29 11:22  dotfiles:2"), None);
    assert_eq!(parse_transition("garbage  x  y"), None);
}

/// The feed reads the log from before segments, a sealed segment and two machines' live ones as one
/// log in time order.
#[test]
fn transitions_span_every_segment_in_time_order() {
    let d = agent_core::scratch::Scratch::new("boards-watch-log");
    let log = agent_core::seglog::watch_log(&d.0);
    std::fs::write(d.join("watch.log"), "2026-12-30 09:00  a:1  gone\n").unwrap();
    for (host, at) in [("razer", "09:01"), ("razer", "09:03"), ("ctl", "09:02")] {
        log.append(host, format!("2026-12-30 {at}  {host}:1  gone"), 1)
            .unwrap();
    }
    let seen: Vec<String> = transitions(&log).into_iter().map(|t| t.ts).collect();
    let want = ["09:00", "09:01", "09:02", "09:03"].map(|at| format!("2026-12-30 {at}"));
    assert_eq!(seen, want);
}

#[test]
fn day_names_are_strict() {
    assert!(is_day("2026-10-29"));
    assert!(!is_day("2026-10-2"));
    assert!(!is_day("../x/10-29"));
    assert!(!is_day("2026-10-29.json"));
    assert!(!is_day("2026/10/29"));
}

#[test]
fn day_row_counts_areas_repos_and_spend() {
    let rec: Value = serde_json::json!({
        "live": true,
        "merged": [
            {"repo": "a", "area": "Games"},
            {"repo": "a", "area": "Games"},
            {"repo": "b", "area": "Fleet tooling"},
            {"repo": "b"}
        ],
        "usage": [
            {"project": "a", "sessions": 3, "tokens": 10, "cost_usd": 1.5},
            {"project": "TOTAL", "sessions": 5, "tokens": 20, "cost_usd": 2.25}
        ]
    });
    let r = day_row("2026-10-29", &rec);
    assert_eq!(r.merged, 4);
    assert_eq!(r.repos, 2);
    assert_eq!(r.areas["Games"], 2);
    assert_eq!(r.areas["other"], 1);
    assert_eq!(r.sessions, Some(5));
    assert!(r.live);
}

#[test]
fn day_row_tolerates_an_old_or_partial_record() {
    let r = day_row("2026-10-14", &serde_json::json!({"schema": 1}));
    assert_eq!((r.merged, r.repos, r.sessions, r.live), (0, 0, None, false));
    assert_eq!(r.ci, None);
}

#[test]
fn day_row_sums_ci_hours_over_the_repos_ci_cost_measured() {
    let cost = |pool: f64, gate: f64, runs: u64, n: u64, p50: f64| {
        serde_json::json!({"runs": runs, "hours": {"pool": pool, "gate": gate},
                "gate": {"wall": {"n": n, "p50": p50, "p90": p50 * 3.0}}})
    };
    // 2026-11-11's record: one repo measured, the other repos carry no cost.
    let rec: Value = serde_json::json!({"ci": {"repos": {
        "org/game": {"runs": 959, "cost": cost(186.6, 161.02, 204, 131, 22.0)},
        "org/tools": {"runs": 40, "cost": null},
        "org/engine": {"runs": 3}
    }}});
    assert_eq!(
        day_row("2026-11-11", &rec).ci,
        Some(CiDay {
            pool_h: 186.6,
            gate_h: 161.02,
            runs: 204,
            gate_p50_min: Some(22.0)
        })
    );
    // Two measured repos: hours and runs add, the median is the busier gate's.
    let rec: Value = serde_json::json!({"ci": {"repos": {
        "a": {"cost": cost(10.0, 4.0, 5, 3, 30.0)},
        "b": {"cost": cost(1.5, 1.0, 2, 9, 12.5)}
    }}});
    assert_eq!(
        day_row("2026-11-11", &rec).ci,
        Some(CiDay {
            pool_h: 11.5,
            gate_h: 5.0,
            runs: 7,
            gate_p50_min: Some(12.5)
        })
    );
    // A live day before ci-cost ran has an empty ci section; a cost without pool hours
    // is not a measured zero.
    assert_eq!(
        day_row("2026-11-12", &serde_json::json!({"ci": {}})).ci,
        None
    );
    let partial = serde_json::json!({"ci": {"repos": {"a": {"cost": {"runs": 3}}}}});
    assert_eq!(day_row("2026-11-12", &partial).ci, None);
}

#[test]
fn history_reads_days_in_order_and_skips_bad_files() {
    let dir = std::env::temp_dir().join(format!("agent-web-daylog-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("2026-10-29.json"), r#"{"merged":[{"repo":"a"}]}"#).unwrap();
    std::fs::write(dir.join("2026-10-28.json"), r#"{"merged":[]}"#).unwrap();
    std::fs::write(dir.join("2026-10-27.json"), "{not json").unwrap();
    std::fs::write(dir.join(".lock"), "").unwrap();
    std::fs::write(dir.join("notes.json"), "{}").unwrap();
    let h = history(&dir, 30);
    let last = history(&dir, 1);
    let latest = record(&dir, None);
    let missing = record(&dir, Some("2026-01-01"));
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        h.iter().map(|r| r.date.as_str()).collect::<Vec<_>>(),
        ["2026-10-28", "2026-10-29"]
    );
    assert_eq!(h[1].merged, 1);
    assert_eq!(last.len(), 1);
    assert_eq!(latest.unwrap()["merged"][0]["repo"], "a");
    assert_eq!(missing, None);
}

/// A runner whose asks are the store at its path (none for None), and runs nothing else.
struct Fixed(Option<PathBuf>);
impl Runner for Fixed {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        // The janitor's topic: quiet, so these tests read asks alone.
        if argv[0] == "curl" {
            return Ok(String::new());
        }
        panic!("unexpected command: {}", argv.join(" "))
    }
    fn asks(&self) -> Option<PathBuf> {
        self.0.clone()
    }
}

#[test]
fn a_needs_session_keeps_the_dialog_its_row_carries() {
    let mut s = json!({"sessions": [
        {"bucket": "NEEDS", "session_id": "p", "cwd": "/gone", "dialog": "plan"},
        {"bucket": "NEEDS", "session_id": "q", "cwd": "/gone", "dialog": "choice"},
        {"bucket": "WORKING", "session_id": "w", "cwd": "/w", "dialog": "choice"},
        {"bucket": "NEEDS", "session_id": "n", "cwd": "/w"},
    ]});
    dialogs(&mut s);
    assert_eq!(s["sessions"][0]["dialog"], "plan");
    assert_eq!(s["sessions"][0]["reason"], PLAN_WAITING);
    assert_eq!(s["sessions"][1]["dialog"], "choice", "no transcript here");
    assert_eq!(s["sessions"][2]["dialog"], Value::Null, "only NEEDS rows");
    assert_eq!(s["sessions"][3]["dialog"], Value::Null);
}

#[test]
fn state_reads_asks_live_and_drops_the_snapshots_unreadable_flag() {
    let dir = std::env::temp_dir().join(format!("hub-core-state-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("state.json");
    // The snapshot holds an ask already answered and lacks one filed since; the flag its own
    // asks read left is moot, as the asks are read live.
    std::fs::write(
        &f,
        r#"{"asks":[{"id":"old"}],"unreadable":["agent-ask","agent-queue"],"sessions":[]}"#,
    )
    .unwrap();
    let tsv = "new\tdotfiles\t\tpending\tquestion\tWhich one?\ta|b\t\t\t\ta\t\
                   2026-11-05T14:00:00-0800\tdotfiles-agent-1\t\t\t\ttake-recommend\n";
    std::fs::create_dir_all(dir.join("surface")).unwrap();
    let signals = crate::signals::Paths {
        comms: dir.clone(),
        confs: dir.clone(),
        agentctl: dir.clone(),
        holds: dir.join("holds"),
        epic_idle: dir.join("epic-idle.json"),
        janitor_topic: Some("http://ntfy.test/janitor/json".into()),
    };
    let state = |f: &Path, r: &Fixed| state_with(f, r, &signals, 0, (vec![], vec![]));
    let store = test_asks("state", tsv);
    let s = state(&f, &Fixed(Some(store.0.clone())));
    assert_eq!(s["asks"].as_array().unwrap().len(), 1);
    assert_eq!(s["asks"][0]["id"], "new");
    assert_eq!(s["asks"][0]["question"]["text"], "Which one?");
    assert_eq!(s["asks"][0]["created"], 1_793_916_000);
    assert_eq!(s["asks"][0]["session"], "dotfiles-agent-1");
    assert_eq!(s["asks"][0]["task"], "");
    assert_eq!(s["asks"][0]["recommend"], "a");
    assert_eq!(s["asks"][0]["judge"], "take-recommend");
    assert_eq!(s["answered_asks"], json!([]));
    assert_eq!(s["parked"], json!([]));
    assert_eq!(s["unreadable"], json!(["agent-queue", "epic-idle"]));
    let s = state(&f, &Fixed(None));
    assert_eq!(s["asks"], json!([]));
    assert_eq!(s["answered_asks"], json!([]));
    assert_eq!(s["parked"], json!([]));
    std::fs::write(
        &f,
        r#"{"sessions":[{"target":"hub/a:1","bucket":"NEEDS"}]}"#,
    )
    .unwrap();
    let answered = (vec![live("hub/a:1", '~', None)], vec![]);
    let s = state_with(&f, &Fixed(Some(store.0.clone())), &signals, 0, answered);
    assert_eq!(s["sessions"][0]["bucket"], "WORKING");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn state_splits_one_open_read_into_pending_and_parked() {
    let dir = std::env::temp_dir().join(format!("hub-core-split-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("surface")).unwrap();
    let f = dir.join("state.json");
    std::fs::write(&f, r#"{"sessions":[]}"#).unwrap();
    let signals = crate::signals::Paths {
        comms: dir.clone(),
        confs: dir.clone(),
        agentctl: dir.clone(),
        holds: dir.join("holds"),
        epic_idle: dir.join("epic-idle.json"),
        janitor_topic: Some("http://ntfy.test/janitor/json".into()),
    };
    let ruled = "R1\tbnb\t\tpending\tquestion\tWhich?\ta|b\t\t\t\ta\t\t\t\t\t\thuman\tjudge\t\t\t\ttaste\tonly you know\tin session: b\t\t";
    // R2 is parked, R1 is not.
    let tsv = format!(
        "{ruled}\n{}\t2099-01-01T00:00:00Z\n",
        ruled.replacen("R1", "R2", 1)
    );
    let store = test_asks("split", &tsv);
    let s = state_with(
        &f,
        &Fixed(Some(store.0.clone())),
        &signals,
        0,
        (vec![], vec![]),
    );
    let ids = |k: &str| -> Vec<String> {
        s[k].as_array()
            .unwrap()
            .iter()
            .map(|a| a["id"].as_str().unwrap().into())
            .collect()
    };
    assert_eq!(
        (ids("asks"), ids("parked")),
        (vec!["R1".into()], vec!["R2".into()])
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

fn live(target: &str, glyph: char, ask: Option<&str>) -> Agent {
    Agent {
        target: target.into(),
        glyph,
        status: if glyph == '!' { "waiting" } else { "busy" }.into(),
        ask: ask.map(String::from),
        ..Agent::default()
    }
}

fn waits(rows: Value, agents: Vec<Agent>, gaps: Gaps) -> Value {
    let mut st = json!({ "sessions": rows });
    live_waits(&mut st, (agents, gaps));
    st
}

#[test]
fn an_answered_dialog_stops_being_needs_before_the_next_pass() {
    let st = waits(
        json!([{"target": "hub/a:1", "bucket": "NEEDS", "reason": PLAN_WAITING}]),
        vec![live("hub/a:1", '~', None)],
        vec![],
    );
    assert_eq!(st["sessions"][0]["bucket"], "WORKING");
}

#[test]
fn a_dialog_opened_since_the_pass_is_needs_with_or_without_a_row() {
    let st = waits(
        json!([{"target": "hub/a:1", "bucket": "WORKING", "reason": "busy"}]),
        vec![live("hub/a:1", '!', None), live("hub/new:1", '!', None)],
        vec![],
    );
    for (i, target) in ["hub/a:1", "hub/new:1"].iter().enumerate() {
        assert_eq!(st["sessions"][i]["target"], *target);
        assert_eq!(st["sessions"][i]["bucket"], "NEEDS");
        assert_eq!(st["sessions"][i]["reason"], AT_PROMPT);
    }
}

#[test]
fn a_row_with_a_pending_ask_or_no_live_agent_keeps_what_the_pass_said() {
    let rows = json!([
        {"target": "hub/a:1", "bucket": "NEEDS", "reason": "1 pending ask(s)"},
        {"target": "mini@hub/b:1", "bucket": "NEEDS", "reason": PLAN_WAITING},
    ]);
    let st = waits(rows.clone(), vec![live("hub/a:1", '~', Some("id"))], vec![]);
    assert_eq!(st["sessions"], rows);
}

#[test]
fn a_row_whose_every_ask_is_parked_stays_needs_though_the_live_agent_has_no_ask() {
    // agent-core skips a parked ask, so the live agent shows none; the pass's NEEDS stands.
    let rows = json!([{"target": "hub/a:1", "bucket": "NEEDS", "asks": 1, "parked_asks": 1}]);
    let st = waits(rows.clone(), vec![live("hub/a:1", '~', None)], vec![]);
    assert_eq!(st["sessions"], rows);
    // negative control: one of two asks parked, the agent has none live, so it was answered
    let rows = json!([{"target": "hub/a:1", "bucket": "NEEDS", "asks": 2, "parked_asks": 1}]);
    let st = waits(rows, vec![live("hub/a:1", '~', None)], vec![]);
    assert_eq!(st["sessions"][0]["bucket"], "WORKING");
}

#[test]
fn a_row_held_by_another_sessions_ask_stays_needs_though_the_live_agent_has_no_ask() {
    // Agent.ask marks only the session that filed it, so the PR's own session shows none (ar-13235).
    let held = |asks: u64, parked: u64| json!([{"target": "hub/a:1", "bucket": "NEEDS", "activity": "idle", "asks": asks, "parked_asks": parked, "outside_asks": 1}]);
    for rows in [held(1, 0), held(2, 1)] {
        let st = waits(rows.clone(), vec![live("hub/a:1", '-', None)], vec![]);
        assert_eq!(st["sessions"], rows);
    }
    // negative controls: its own ask beside the outside one was answered, and so was its own dialog
    let st = waits(held(2, 0), vec![live("hub/a:1", '-', None)], vec![]);
    assert_eq!(st["sessions"][0]["bucket"], "WORKING");
    let mut rows = held(1, 0);
    rows[0]["reason"] = AT_PROMPT.into();
    rows[0]["activity"] = "waiting".into();
    let st = waits(rows, vec![live("hub/a:1", '~', None)], vec![]);
    assert_eq!(st["sessions"][0]["bucket"], "WORKING");
}

#[test]
fn a_handed_over_ask_does_not_bring_a_finished_session_back() {
    let rows = json!([{"target": "hub/a:1", "bucket": "DONE", "reason": "handed off"}]);
    let st = waits(rows.clone(), vec![live("hub/a:1", '-', Some("id"))], vec![]);
    assert_eq!(st["sessions"], rows);
}

#[test]
fn a_partial_read_is_named_and_still_applies_to_what_it_saw() {
    let st = waits(
        json!([{"target": "hub/a:1", "bucket": "NEEDS", "reason": AT_PROMPT}]),
        vec![live("hub/a:1", '~', None)],
        vec!["hub: list-panes failed".into()],
    );
    assert_eq!(st["unreadable"], json!(["agent-panel"]));
    let mut again = st.clone();
    unreadable(&mut again, "agent-panel");
    assert_eq!(again["unreadable"], json!(["agent-panel"]));
    assert_eq!(st["sessions"][0]["bucket"], "WORKING");
}

fn tr(line: &str) -> Transition {
    parse_transition(line).unwrap()
}

// 2026-11-28 12:00 UTC, in ms.
const NOON: i64 = 1_795_867_200_000;

#[test]
fn a_lane_time_in_a_repeated_hour_is_the_first_of_the_two() {
    // 2026-11-01 01:30 is 08:30Z (PDT) and 09:30Z (PST); noon PST is 20:00Z.
    let noon = 1_793_563_200_000;
    let state = json!({"vocab": {"buckets": ["WORKING"]}, "sessions": [
            {"target": "hub/a:1", "bucket": "WORKING", "age_min": 600}]});
    let trs = [tr("2026-11-01 01:30  a:1  new: WORKING (asked) sid=x")];
    let l = lanes(&state, &trs, noon, &la());
    let seg = &l.lanes[0].segs[0];
    assert_eq!(seg.a, noon - (11 * 60 + 30) * 60_000);
    assert_eq!(seg.clock_range, "01:30-12:00");
}

#[test]
fn a_lane_runs_from_its_first_bucket_to_the_one_state_shows_now() {
    let state = json!({"vocab": {"buckets": ["WAITING", "WORKING"]}, "sessions": [
            {"target": "hub/a:1", "bucket": "WORKING", "age_min": 600},
            {"target": "hub/b:2", "bucket": "WAITING", "age_min": 30}]});
    let trs = [
        tr("2026-11-28 09:00  a:1  new: WAITING (asked) sid=x"),
        tr("2026-11-28 10:00  a:1  stage WAITING -> WORKING (answered)"),
        tr("2026-11-28 11:00  old:3  gone sid=y"),
    ];
    let l = lanes(&state, &trs, NOON, &TimeZone::UTC);
    assert_eq!(l.until, NOON);
    assert_eq!(l.t0, NOON - 24 * 3_600_000);
    let names: Vec<_> = l
        .lanes
        .iter()
        .map(|x| (x.target.as_str(), x.gone))
        .collect();
    assert_eq!(names, [("b:2", false), ("a:1", false), ("old:3", true)]);
    let a = &l.lanes[1];
    let keys: Vec<_> = a
        .segs
        .iter()
        .map(|g| (g.key.as_str(), g.clock_range.as_str()))
        .collect();
    assert_eq!(
        keys,
        [("WAITING", "09:00-10:00"), ("WORKING", "10:00-12:00")]
    );
    assert_eq!(a.segs[1].b, NOON);
    // b has no transition: its lane starts where its age says.
    assert_eq!(l.lanes[0].segs[0].a, NOON - 30 * 60_000);
}

#[test]
fn a_first_stage_change_in_the_window_means_the_from_bucket_held_before_it() {
    let state = json!({"sessions": [{"target": "hub/a:1", "bucket": "DONE", "age_min": 5}]});
    let trs = [tr("2026-11-28 11:00  a:1  stage WORKING -> DONE (merged)")];
    let l = lanes(&state, &trs, NOON, &TimeZone::UTC);
    let segs = &l.lanes[0].segs;
    assert_eq!((segs[0].key.as_str(), segs[0].a), ("WORKING", l.t0));
    assert_eq!(segs[1].key, "DONE");
    // A line older than the window is not drawn.
    let old = [tr("2026-11-26 11:00  z:9  new: WORKING (x) sid=q")];
    assert!(lanes(&json!({}), &old, NOON, &TimeZone::UTC)
        .lanes
        .is_empty());
}

#[test]
fn watch_survives_missing_files() {
    let w = watch(
        Path::new("/nonexistent/state.json"),
        &agent_core::seglog::watch_log(Path::new("/nonexistent")),
        &Fixed(None),
    );
    assert_eq!(w.state, Value::Null);
    assert!(w.transitions.is_empty());
}

#[test]
fn due_reads_the_shepherd_ledger_and_an_empty_dir_reads_as_nothing() {
    let dir = std::env::temp_dir().join(format!("hub-core-due-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(due(&dir), Due::default());
    std::fs::write(
        dir.join(".due"),
        "nudge STALLED: a:1\tshepherd\t1000\tunhandled: nudge STALLED: a:1 idle 30m\n\
             pace: HOLD\tfleet-pace\t2000\tpace: HOLD\n\
             legacy key only\n",
    )
    .unwrap();
    std::fs::write(dir.join(".lease"), "runner 4000\n").unwrap();
    let d = due(&dir);
    assert_eq!(d.due.len(), 3);
    assert_eq!(
        d.due[0],
        DueLine {
            key: "nudge STALLED: a:1".into(),
            role: "shepherd".into(),
            first_seen: 1000,
            ledger_line: "nudge STALLED: a:1 idle 30m".into(),
            unhandled: true,
        }
    );
    assert!(!d.due[1].unhandled);
    assert_eq!(
        (
            d.due[2].ledger_line.as_str(),
            d.due[2].role.as_str(),
            d.due[2].first_seen
        ),
        ("legacy key only", "", 0)
    );
    assert_eq!(
        (d.lease_holder.as_deref(), d.lease_at),
        (Some("runner"), Some(4000))
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// An approval is batched like any ask the judge levelled below critical; critical and unlevelled
/// ones still page.
#[test]
fn a_levelled_approval_is_batchable_and_a_critical_or_unlevelled_one_is_not() {
    let ask = |lv: &str, audit_of: &str| Ask {
        kind: "approval".into(),
        judge_level: lv.into(),
        audit_of: audit_of.into(),
        ..Ask::default()
    };
    for lv in ["self", "repo", "fleet"] {
        assert!(ask(lv, "").batchable(), "{lv}");
        assert!(!ask(lv, "d1").batchable(), "an audit of {lv}");
    }
    assert!(!ask("critical", "").batchable());
    assert!(!ask("", "").batchable());
    // One that takes something away waits a day like another human rule, but Take
    // all picks never answers it, nor an approval.
    let ruled = |rule: &str, kind: &str| Ask {
        judge_rule: rule.into(),
        kind: kind.into(),
        ..ask("fleet", "")
    };
    assert!(ruled("takes-away", "question").batchable());
    assert!(ruled("fleet-scope", "question").batchable());
    assert!(!ruled("takes-away", "question").bulk_takes());
    assert!(!ruled("fleet-scope", "approval").bulk_takes());
    assert!(ruled("fleet-scope", "question").bulk_takes());
}

#[test]
fn parses_ask_rows() {
    let tsv = "Y3g\tbnb\t\tpending\tgate\tShip it?\tapprove|hold\t\t\t\tapprove\nshort\trow\n";
    let asks = parse_asks(tsv);
    assert_eq!(asks.len(), 1);
    assert_eq!(asks[0].choices, vec!["approve", "hold"]);
    assert_eq!(asks[0].recommended, "approve");
    assert_eq!(
        (asks[0].kind.as_str(), asks[0].status.as_str()),
        ("gate", "pending")
    );
    assert_eq!(asks[0].judge_call, "");
    let judged = "J1\tbnb\t\tpending\tquestion\tWhich?\ta|b\t\t\t\ta\t\t\t\t\tsid\tanswer:b\t\n";
    assert_eq!(parse_asks(judged)[0].judge_call, "answer:b");
    let full = "F1\tbnb\t\tpending\tquestion\tShip it? CI is green.\ta|b\ttr-50\t\t\ta\t2026-11-05T05:51:30-0800\tshepherd\t\t\tsid\t\t\n";
    let a = &parse_asks(full)[0];
    assert_eq!(
        (a.title.text(), a.body_md.as_str()),
        ("Ship it?", "CI is green.")
    );
    assert_eq!(
        (
            a.created,
            a.session.as_str(),
            a.claude_session.as_str(),
            a.queue_item.as_str()
        ),
        (Some(1_793_886_690), "shepherd", "sid", "tr-50")
    );
    assert_eq!(asks[0].created, None);
    let q = format!("{}fix? More after it.", "which ".repeat(30));
    let a = &parse_asks(&format!("L1\tbnb\t\tpending\tquestion\t{q}\ta|b\n"))[0];
    assert_eq!((a.title.full(), a.body_md.as_str()), (q.as_str(), ""));
    // option_notes, context and recommend_why trail the row (agent-ask list appends only).
    let noted = "N1\tbnb\t\tpending\tquestion\tWhich?\ta|b\t\t\t\ta\t\t\t\t\t\t\t\tdo a|do b\tthe background\tit is cheaper\n";
    let a = &parse_asks(noted)[0];
    assert_eq!(a.notes, vec!["do a", "do b"]);
    assert_eq!(
        (a.context_md.as_str(), a.why.text()),
        ("the background", "it is cheaper")
    );
    // judge_rule, judge_reason and answer_note after them, for the Details fold.
    let ruled = "R1\tbnb\t\tpending\tquestion\tWhich?\ta|b\t\t\t\ta\t\t\t\t\t\thuman\tjudge\t\t\t\ttaste\tonly you know\tin session: b\n";
    let a = &parse_asks(ruled)[0];
    assert_eq!(
        (
            a.judge_call.as_str(),
            a.answered_by.as_str(),
            a.judge_rule.as_str(),
            a.reason.text(),
            a.answer_note.text()
        ),
        ("human", "judge", "taste", "only you know", "in session: b")
    );
    assert_eq!(parse_asks(noted)[0].judge_rule, "");
    // assume_at after them, for the card's deadline.
    let armed = format!("{}\t2026-11-06T14:30:00-0800\n", ruled.trim_end());
    assert_eq!(parse_asks(&armed)[0].assume_at, "2026-11-06T14:30:00-0800");
    assert_eq!(parse_asks(ruled)[0].assume_at, "");
    // parked_until is the last column, after resume.
    let parked = format!("{}\t\t2026-11-18T02:00:00Z\n", armed.trim_end_matches('\n'));
    assert_eq!(parse_asks(&parked)[0].parked_until, "2026-11-18T02:00:00Z");
    assert_eq!(parse_asks(&armed)[0].parked_until, "");
    // previews trail delivery, delivery_note, answer and delivery_answer, as file names.
    let shown = format!(
        "{}\t\t\t\t\t/o/dodge/files/x/shot.png|/o/dodge/files/x/b.jpg\n",
        parked.trim_end_matches('\n')
    );
    assert_eq!(parse_asks(&shown)[0].previews, ["shot.png", "b.jpg"]);
    assert!(parse_asks(&parked)[0].previews.is_empty());
    // judge_level is the last column, after audit_of; only a level below critical batches.
    let levelled = |lv: &str, kind: &str| {
        let mut a = parse_asks(&format!("{}\t\t{lv}\n", shown.trim_end_matches('\n')));
        a[0].kind = kind.into();
        a.remove(0)
    };
    assert_eq!(levelled("fleet", "question").judge_level, "fleet");
    assert!(levelled("fleet", "question").batchable());
    assert!(levelled("self", "gate").batchable());
    assert!(!levelled("critical", "question").batchable());
    assert!(!levelled("", "question").batchable());
    assert!(levelled("fleet", "approval").batchable());
    // state() writes the asks to JSON and home::ask_need reads them back: the round trip keeps
    // the title and the level, so a levelled question stays a decision.
    let a = levelled("fleet", "question");
    let back: Ask = serde_json::from_value(serde_json::to_value(&a).unwrap()).unwrap();
    assert_eq!(back.title, a.title);
    assert!(back.batchable());
    // A title long enough to be cut is written with its `full`, and reads back with it.
    let mut long = a.clone();
    long.title = crate::display::Shown::name(&"word ".repeat(80));
    assert_ne!(long.title.text(), long.title.full());
    let back: Ask = serde_json::from_value(serde_json::to_value(&long).unwrap()).unwrap();
    assert_eq!(back.title, long.title);
}

#[test]
fn an_ask_says_what_the_judge_did_or_would_do() {
    let ask = |judge: &str, by: &str| Ask {
        judge_call: judge.into(),
        answered_by: by.into(),
        recommended: "a".into(),
        ..Ask::default()
    };
    assert_eq!(ask("", "").judge_words(), "");
    assert_eq!(ask("human", "").judge_words(), "Judge: deferred");
    assert_eq!(
        ask("take-recommend", "").judge_words(),
        "Judge: would take the recommendation, type not proven"
    );
    assert_eq!(
        ask("take-recommend", "judge").judge_words(),
        "Judge: answered"
    );
    assert_eq!(
        ask("answer:b", "judge").judge_words(),
        "Judge: answered \"b\""
    );
    assert_eq!(
        ask("answer:b", "").judge_words(),
        "Judge: would answer \"b\", type not proven"
    );
    let mut armed = ask("take-recommend", "");
    armed.assume_at = "2026-11-06T14:30:00-0800".into();
    armed.judge_rule = "taste".into();
    armed.reason = crate::display::Shown::note("cheap");
    assert_eq!(
        armed.judge_words(),
        "Judge: assumes \"a\" at 14:30 unless you reply (taste) - cheap"
    );
    // A deferral armed by a grace row (GRACE_RULES) says when its recommendation goes out.
    let mut grace = ask("human", "");
    grace.assume_at = "2026-11-06T14:30:00-0800".into();
    grace.judge_rule = "knowledge".into();
    assert_eq!(
        grace.judge_words(),
        "Judge: deferred, assumes \"a\" at 14:30 unless you reply (knowledge)"
    );
    let a = &parse_asks(
        "J1\tbnb\t\tpending\tquestion\tWhich?\ta|b\t\t\t\ta\t\t\t\t\tsid\tanswer:b\t\n",
    )[0];
    assert_eq!(a.judge_line, "Judge: would answer \"b\", type not proven");
}

#[test]
fn a_read_takes_the_set_it_wants_from_the_store_and_none_without_one() {
    let now = fleet_base::clock::local_iso(agent_core::now());
    let row = |id: &str, status: &str, answered: &str, parked: &str| {
        let mut c = vec![""; fleet_tools::ask::list::COLUMNS.len()];
        let (i, p) = (
            |k: &str| {
                fleet_tools::ask::list::COLUMNS
                    .iter()
                    .position(|c| *c == k)
                    .unwrap()
            },
            "bnb",
        );
        c[i("id")] = id;
        c[i("project")] = p;
        c[i("status")] = status;
        c[i("question")] = "Which?";
        c[i("answered_at")] = answered;
        c[i("parked_until")] = parked;
        c.join("\t")
    };
    let tsv = [
        row("A", "pending", "", ""),
        row("B", "pending", "", "2099-01-01T00:00:00Z"),
        row("C", "answered", &now, ""),
        row("D", "answered", "2020-01-01T00:00:00-0800", ""),
        row("E", "cancelled", "", ""),
    ]
    .join("\n");
    let store = test_asks("sets", &tsv);
    let r = Fixed(Some(store.0.clone()));
    let ids = |set| {
        let mut v: Vec<String> = ask_list(&r, set).into_iter().map(|a| a.id).collect();
        v.sort();
        v
    };
    assert_eq!(ids(AskSet::Pending), ["A"]);
    assert_eq!(ids(AskSet::Open), ["A", "B"]);
    assert_eq!(ids(AskSet::Parked), ["B"]);
    assert_eq!(
        ids(AskSet::Answered),
        ["C"],
        "an answer older than the window is cut"
    );
    assert_eq!(ids(AskSet::All), ["A", "B", "C", "D", "E"]);
    let parked = ask_list(&r, AskSet::Open)
        .into_iter()
        .find(|a| a.id == "B")
        .unwrap();
    assert_eq!(parked.parked_until, "2099-01-01T00:00:00Z");
    assert!(ask_list(&Fixed(None), AskSet::All).is_empty());
}

#[test]
fn a_trace_is_worded_in_rows_and_a_missing_call_says_none() {
    let bare = trace_of(r#"{"events":[{"at":"2026-11-05T14:00:07-0800","event":"filed","detail":"d"}],"call":null}"#).unwrap();
    assert_eq!(
        bare.timeline,
        [("11-05 14:00:07 filed".to_string(), "d".to_string())]
    );
    assert!(bare.call.is_none() && bare.langfuse.is_none());
    let full = trace_of(r#"{"events":[],"langfuse":"https://lf/x","call":{"id":"c1","gen_ai.request.model":"m","duration_ms":1500,"cost_usd":0.034,"gen_ai.usage.input_tokens":10,"gen_ai.usage.output_tokens":2,"prompt":"judge","prompt_sha":"abcdef0123","exit":0,"raw":"ok"}}"#).unwrap();
    let call: Vec<String> = full
        .call
        .unwrap()
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    assert_eq!(
        call,
        [
            "call=c1",
            "model=m",
            "time=1.5s",
            "cost=$0.03",
            "tokens=10 in / 2 out",
            "prompt=judge abcdef0",
            "exit=0"
        ]
    );
    assert_eq!(
        (full.langfuse.as_deref(), full.call_json.as_str()),
        (Some("https://lf/x"), "ok")
    );
    let javascript =
        trace_of(r#"{"events":[],"langfuse":"javascript:alert(1)","call":null}"#).unwrap();
    assert!(
        javascript.langfuse.is_none(),
        "only an http link is offered"
    );
    assert!(trace_of("not json").is_err());
}

#[test]
fn the_budget_is_read_from_the_synced_store_not_this_machines_state() {
    // The tools lease holder writes it and the fleet holder's Costs tab reads it: a per-machine
    // file beside fleet-state left one of them stale.
    assert_eq!(
        budget(),
        agent_core::store::root().join("budget").join("budget.json")
    );
    assert_ne!(budget().parent(), fleet_state().parent());
}

/// Needs you's headline over `doc` as a machine whose live agents are `agents` counts it: the
/// Needs you card's big number, `Home::waiting`'s count (`cards::needs`).
fn headline(mut doc: Value, agents: Vec<Agent>) -> usize {
    live_waits(&mut doc, (agents, vec![]));
    crate::home::build(Some(&doc), None, None, None, 0)
        .waiting()
        .count
}

#[test]
fn one_fleet_reads_one_needs_count_from_the_holder_and_from_a_worker() {
    // Each machine has a session at a dialog, one holding a pending ask and one at work; the holder
    // also has one whose last turn asked the human (idle, no dialog, no ask), as lab/home-config-agent-5
    // did when the bar read 14 and the hub 11. The holder's state.json names its own rows bare and
    // the worker's `w1@`, the copy it pushes to w1 the other way round (the fleet crate's
    // worker_view). Each machine sees only its own agents live, each as the pass read it.
    let row = |t: String, bucket: &str, activity: &str, asks: u64| json!({"target": t, "bucket": bucket, "activity": activity, "asks": asks});
    let own = |m: &str, pre: &str| {
        let mut v = vec![
            row(format!("{pre}hub/{m}-dialog:1"), "NEEDS", "waiting", 0),
            row(format!("{pre}hub/{m}-ask:1"), "NEEDS", "idle", 1),
            row(format!("{pre}hub/{m}-busy:1"), "WORKING", "busy", 0),
        ];
        if m == "h" {
            v.push(row(format!("{pre}hub/h-asked:1"), "NEEDS", "idle", 0));
        }
        v
    };
    let doc = |a: Vec<Value>, b: Vec<Value>| {
        let sessions = [a, b].concat();
        json!({ "sessions": sessions })
    };
    let agent = |t: String, status: &str, ask: Option<&str>| Agent {
        status: status.into(),
        glyph: if status == "waiting" { '!' } else { '-' },
        ..live(&t, '-', ask)
    };
    let agents = |m: &str| {
        let mut v = vec![
            agent(format!("hub/{m}-dialog:1"), "waiting", None),
            agent(format!("hub/{m}-ask:1"), "idle", Some("id")),
            agent(format!("hub/{m}-busy:1"), "busy", None),
        ];
        if m == "h" {
            v.push(agent("hub/h-asked:1".into(), "idle", None));
        }
        v
    };
    let holder = headline(doc(own("h", ""), own("w", "w1@")), agents("h"));
    let worker = headline(doc(own("w", ""), own("h", "h@")), agents("w"));
    assert_eq!((holder, worker), (5, 5));
    // negative control: the human replied to the asked turn, so the holder reads it moved on
    let mut replied = agents("h");
    replied[3].status = "busy".into();
    assert_eq!(headline(doc(own("h", ""), own("w", "w1@")), replied), 4);
}
