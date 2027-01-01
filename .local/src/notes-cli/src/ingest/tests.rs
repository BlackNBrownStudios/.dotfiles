use super::*;
use std::fs;
use std::io::Write;

/// One byte that is not UTF-8 in the record: an import stops with the record as it was, since
/// read as empty it would add every line a second time; a reader skips that line, reports it
/// and reads the rest.
#[test]
fn a_bad_byte_in_the_record_stops_an_import_and_costs_a_reader_one_line() {
    let dir = std::env::temp_dir().join(format!("ingest-bad-byte-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let p = crate::config::test_profile(dir.to_str().unwrap());
    let ev = Event::new("filed", "outbox", "nc", "a row");
    record(&p, &ev);
    let mut bad = format!("{{\"ts\":\"{}\",\"text\":\"caf", ev.ts).into_bytes();
    bad.extend(b"\xe9\"}\n");
    fs::OpenOptions::new()
        .append(true)
        .open(path(&p))
        .unwrap()
        .write_all(&bad)
        .unwrap();
    record(&p, &Event::new("filed", "outbox", "nc", "after it"));
    let before = fs::read(path(&p)).unwrap();
    let line = String::from_utf8_lossy(&before)
        .lines()
        .next()
        .unwrap()
        .to_string();
    let err = import(&p, &format!("{line}\n")).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(fs::read(path(&p)).unwrap(), before, "nothing added twice");
    let (events, rejects) = read_since(&p, 1);
    let texts: Vec<&str> = events.iter().map(|e| e.text.as_str()).collect();
    assert_eq!(texts, ["a row", "after it"]);
    assert_eq!(rejects.len(), 1);
    assert_eq!(rejects[0].reject, "a record line that is not UTF-8");
    assert_eq!(rejects[0].ts, ev.ts, "dated by the event before it");
    let _ = fs::remove_dir_all(&dir);
}

/// A rewind mark that does not read heals to 0, a whole re-read, and never stops the import.
#[test]
fn a_bad_rewind_mark_heals_to_zero() {
    let dir = std::env::temp_dir().join(format!("ingest-bad-mark-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let record = dir.join("ingest.jsonl");
    let mark = record.with_extension("rewound");
    rewound(&record, 50).unwrap();
    rewound(&record, 80).unwrap();
    assert_eq!(
        fs::read_to_string(&mark).unwrap(),
        "50\n",
        "the lowest kept"
    );
    fs::write(&mark, b"4\xff\n").unwrap();
    rewound(&record, 50).unwrap();
    assert_eq!(fs::read_to_string(&mark).unwrap(), "0\n");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_import_takes_every_line_it_lacks_row_writes_too_and_reports_the_newest_instant() {
    let line = |ts: &str, item: Option<&str>| {
        serde_json::to_string(&Event {
            ts: ts.to_string(),
            item: item.map(str::to_string),
            ..Event::new("item-moved", "ar", "done", "t")
        })
        .unwrap()
    };
    let held = line("2026-11-23T12:00:00-08:00", Some("a"));
    let new = line("2026-11-23T12:05:00-08:00", Some("a"));
    // A row write (a reopen, no item) is taken too: the worker's sync carries its sheet, not
    // this record (tr-550, ar-6525).
    let itemless = line("2026-11-23T12:09:00-08:00", None);
    let input = format!("{held}\n{new}\n{itemless}\nnot json\n");
    let have = std::collections::HashSet::from([held.as_str()]);
    let (take, newest) = lines_to_import(&have, &input);
    assert_eq!(take, vec![new.as_str(), itemless.as_str()]);
    assert_eq!(
        newest.as_deref(),
        Some("2026-11-23T10:09:00.000000000-08:00")
    );
    let (again, _) = lines_to_import(
        &std::collections::HashSet::from([held.as_str(), new.as_str(), itemless.as_str()]),
        &input,
    );
    assert!(again.is_empty());
    // The same line twice in one input is taken once.
    let doubled = format!("{new}\n{new}\n");
    let (twice, _) = lines_to_import(&Default::default(), &doubled);
    assert_eq!(twice.len(), 1);
}

#[test]
fn a_catch_up_import_goes_in_at_its_stamps_and_marks_the_byte_it_rewrote_from() {
    let dir = std::env::temp_dir().join(format!("ingest-catch-up-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let p = crate::config::test_profile(dir.to_str().unwrap());
    fs::create_dir_all(path(&p).parent().unwrap()).unwrap();
    let line = |hm: &str| {
        serde_json::to_string(&Event {
            ts: format!("2026-12-16T{hm}:00-08:00"),
            ..Event::new("item-moved", "ar", "done", hm)
        })
        .unwrap()
    };
    let mark = || fs::read_to_string(path(&p).with_extension("rewound")).ok();
    let texts = || -> Vec<String> {
        fs::read_to_string(path(&p))
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str::<Event>(l).unwrap().text)
            .collect()
    };
    let head = format!("{}\n", line("08:00"));
    fs::write(
        path(&p),
        format!(
            "{head}{}\n{}\n{}\n",
            line("12:00"),
            line("13:00"),
            line("14:00")
        ),
    )
    .unwrap();
    // NEGATIVE CONTROL: a line within the overlap of the newest is appended, and nothing is marked.
    import(&p, &line("12:30")).unwrap();
    assert_eq!(texts(), ["08:00", "12:00", "13:00", "14:00", "12:30"]);
    assert_eq!(mark(), None);
    // A worker out of reach since 09:00 comes back: its lines go in at their stamps, every line
    // from the first one stamped after its oldest is in stamp order, and the bytes before stay.
    import(&p, &format!("{}\n{}\n", line("09:00"), line("13:30"))).unwrap();
    let after = [
        "08:00", "09:00", "12:00", "12:30", "13:00", "13:30", "14:00",
    ];
    assert_eq!(texts(), after);
    assert!(fs::read_to_string(path(&p)).unwrap().starts_with(&head));
    assert_eq!(
        mark().as_deref(),
        Some(format!("{}\n", head.len()).as_str())
    );
    // In stamp order, hub-core record_day's backward read reaches 08:00 for a window from 10:00.
    // A later catch-up from further on keeps the lower mark for the reader that has not taken it.
    import(&p, &line("11:00")).unwrap();
    assert_eq!(texts()[2], "11:00");
    assert_eq!(
        mark().as_deref(),
        Some(format!("{}\n", head.len()).as_str())
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_trace_follows_a_line_to_its_row_and_the_item_it_became() {
    let ev = |action: &str, text: &str, id: Option<&str>, item: Option<&str>| Event {
        id: id.map(str::to_string),
        item: item.map(str::to_string),
        ..Event::new(action, "outbox", "demo", text)
    };
    let record = vec![
        ev("moved", "The menu Flickers", None, None),
        ev("filed", "The menu Flickers", Some("de-4"), None),
        ev("filed", "an unrelated line", Some("de-5"), None),
        ev("started", "fix(ui): no flicker", Some("de-4"), None),
        ev("item-added", "no flicker", Some("de-4"), Some("fix-menu")),
        ev("merged", "PR 12", None, Some("fix-menu")),
        ev("merged", "PR 13", None, Some("other")),
    ];
    let actions = |words: &str| -> Vec<String> {
        traced(&record, words)
            .iter()
            .map(|e| format!("{} {}", e.action, e.text))
            .collect()
    };
    let path = [
        "moved The menu Flickers",
        "filed The menu Flickers",
        "started fix(ui): no flicker",
        "item-added no flicker",
        "merged PR 12",
    ];
    assert_eq!(actions("menu flickers"), path);
    assert_eq!(actions("de-4"), path);
    assert!(actions("  ").is_empty());
    assert!(actions("nothing like it").is_empty());
}

#[test]
fn a_write_belongs_to_the_queue_item_then_the_session_then_the_runner_then_the_human() {
    let r = Some("inbox-triage");
    assert_eq!(by(Some("fix-menu"), Some("6e736295-7629"), r), "fix-menu");
    assert_eq!(by(None, Some("6e736295-7629"), r), "6e736295");
    assert_eq!(by(None, None, r), "inbox-triage");
    assert_eq!(by(Some(" "), None, Some("")), "human");
    assert_eq!(by(None, None, None), "human");
}

#[test]
fn a_row_write_is_the_backlog_stage_and_done_carries_its_pr_and_sha() {
    let e = Event::row("done", "ar", "", "agent", "- [x] a <!-- id:ar-1 -->")
        .proof("pr:1080 commit:becad5bb1234");
    assert_eq!(e.stage.as_deref(), Some("backlog"));
    assert_eq!(e.id.as_deref(), Some("ar-1"));
    let capture = Event::row("added", "outbox", "", "", "- [ ] a capture");
    assert_eq!(capture.stage.as_deref(), Some("intake"));
    assert_eq!(
        (e.pr.as_deref(), e.sha.as_deref()),
        (Some("1080"), Some("becad5bb1234"))
    );
    let u = Event::row("done", "ar", "", "agent", "- [x] a").proof("unverified: no PR");
    assert_eq!((u.pr, u.sha), (None, None));
}

#[test]
fn only_intake_and_row_writes_are_intake() {
    let mut e = Event::new("filed", "outbox", "ar", "t");
    assert!(e.is_intake());
    e.stage = None;
    assert!(e.is_intake(), "a line from before stage");
    let reg = crate::stages::Registry::fixture();
    let chain: Vec<&str> = reg.ledger_stages().filter(|s| *s != "intake").collect();
    assert_eq!(chain, ["promote", "dispatch", "land", "queue"]);
    for s in chain {
        e.stage = Some(s.into());
        assert!(!e.is_intake(), "{s}");
    }
    e.stage = Some("backlog".into());
    assert!(e.is_intake(), "a row write");
    let json = serde_json::to_string(&Event::new("left", "a", "", "t")).unwrap();
    assert!(
        !json.contains("\"pr\""),
        "unset chain fields stay off the line: {json}"
    );
}

#[test]
fn a_line_from_before_by_still_parses() {
    let old = r#"{"ts":"2026-11-05T10:53:09-08:00","action":"filed","from":"a","text":"t"}"#;
    assert_eq!(serde_json::from_str::<Event>(old).unwrap().by, "");
}

#[test]
fn a_log_line_says_what_where_who_and_why() {
    let mut e = Event::row(
        "rehomed",
        "ucp",
        "home-config",
        "agent",
        "- [ ] fix(runners): a pool #low <!-- id:ar-302 -->",
    );
    e.ts = "2026-11-05T11:14:50-08:00".into();
    e.by = "6e736295".into();
    e.why = Some("hosts live there".into());
    assert_eq!(
        log_line(&e),
        "2026-11-05 11:14 rehomed ar-302 ucp -> home-config (agent) by 6e736295: \
             fix(runners): a pool [hosts live there]"
    );
}

#[test]
fn a_filter_matches_either_end_of_a_move_and_narrows_on_each_field() {
    let e = Event::row("rehomed", "ucp", "hc", "agent", "- [ ] a <!-- id:ucp-1 -->");
    let f = |project: Option<&str>, id: Option<&str>| Filter {
        project: project.map(Into::into),
        id: id.map(Into::into),
        ..Default::default()
    };
    assert!(f(None, None).hits(&e));
    let mut q = e.clone();
    q.item = Some("p5".into());
    let it = |i: &str| Filter {
        item: Some(i.into()),
        ..Default::default()
    };
    assert!(it("p5").hits(&q) && !it("p6").hits(&q) && !it("p5").hits(&e));
    assert!(f(Some("ucp"), None).hits(&e));
    assert!(f(Some("hc"), Some("ucp-1")).hits(&e));
    assert!(!f(Some("other"), None).hits(&e));
    assert!(!f(None, Some("ucp-2")).hits(&e));
}

#[test]
fn a_json_trace_that_matches_nothing_is_an_empty_stream_and_exit_0_the_text_one_fails() {
    // plan_epic_verdicts reads `--trace --json` by its exit code: a no-match exit 1 there was
    // read by its words, and when #5294 reworded them every `epic: new` plan read unknown.
    let dir = std::env::temp_dir().join(format!("ingest-trace-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let p = crate::config::test_profile(dir.to_str().unwrap());
    record(&p, &Event::new("added", "outbox", "", "an unrelated line"));
    assert_eq!(trace(&p, "#plan/never-proposed", true).unwrap(), 0);
    assert_eq!(trace(&p, "#plan/never-proposed", false).unwrap(), 1);
    assert_eq!(trace(&p, "unrelated", true).unwrap(), 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn events_round_trip_and_read_back_by_day() {
    let dir = std::env::temp_dir().join(format!("ingest-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let p = crate::config::test_profile(dir.to_str().unwrap());
    let mut ev = Event::new("filed", "outbox", "dodginballs", " the gun sound is late ");
    ev.lane = "human".into();
    ev.id = Some("db-12".into());
    record(&p, &ev);
    let mut old = Event::new("left", "nc", "", "a thought");
    old.ts = "2026-01-01T09:00:00-08:00".into();
    record(&p, &old);
    let got = on_day(&p, &ev.ts[..10]);
    assert_eq!(
        got,
        vec![Event {
            text: "the gun sound is late".into(),
            key: Some("the gun sound is late".into()),
            ..ev
        }]
    );
    assert_eq!(on_day(&p, "2026-01-01").len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_prune_whose_kept_days_still_run_over_keeps_only_the_newest_bytes() {
    let dir = std::env::temp_dir().join(format!("ingest-prune-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let p = crate::config::test_profile(dir.to_str().unwrap());
    for n in 0..10 {
        record(
            &p,
            &Event::new("filed", "outbox", "nc", &format!("row {n}")),
        );
    }
    let before = fs::read_to_string(path(&p)).unwrap();
    // The newest three lines exactly: a stamp's fraction is trimmed, so lines differ in length.
    let target: usize = before.lines().rev().take(3).map(|l| l.len() + 1).sum();
    prune(&path(&p), target).unwrap();
    let after = fs::read_to_string(path(&p)).unwrap();
    assert!(after.len() <= target, "cut under the target");
    let texts: Vec<String> = after
        .lines()
        .map(|l| serde_json::from_str::<Event>(l).unwrap().text)
        .collect();
    assert_eq!(
        texts,
        ["row 7", "row 8", "row 9"],
        "the newest kept, in order"
    );
    prune(&path(&p), usize::MAX).unwrap();
    assert_eq!(
        fs::read_to_string(path(&p)).unwrap(),
        after,
        "under the target, nothing goes"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_record_a_day_past_keep_days_is_pruned_on_its_next_append_however_small() {
    let dir = std::env::temp_dir().join(format!("ingest-prune-age-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let p = crate::config::test_profile(dir.to_str().unwrap());
    fs::create_dir_all(path(&p).parent().unwrap()).unwrap();
    let line = |days: i64, t: &str| {
        let mut e = Event::new("item-moved", "ar", "review", t);
        e.ts = (chrono::Local::now().fixed_offset() - chrono::Duration::hours(days * 24))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
        serde_json::to_string(&e).unwrap() + "\n"
    };
    // NEGATIVE CONTROL: a first line inside KEEP_DAYS and a day leaves a small record whole.
    let young = line(KEEP_DAYS, "edge") + &line(1, "kept");
    fs::write(path(&p), &young).unwrap();
    assert!(!outlived(&path(&p)));
    // A worker's record far under MAX_BYTES whose first line is 12 days old: a worker-era move
    // whose close only the old lease holder wrote (ar-7910).
    let old = line(12, "worker-era") + &line(1, "kept");
    fs::write(path(&p), &old).unwrap();
    assert!(outlived(&path(&p)));
    record(&p, &Event::new("filed", "outbox", "nc", "new"));
    let texts: Vec<String> = fs::read_to_string(path(&p))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Event>(l).unwrap().text)
        .collect();
    assert_eq!(
        texts,
        ["kept", "new"],
        "the days past KEEP_DAYS go, the rest stays"
    );
    assert!(
        !outlived(&path(&p)),
        "a pruned record waits a day for the next"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_prune_keeps_a_record_of_keep_days_at_normal_volume_whole() {
    let dir = std::env::temp_dir().join(format!("ingest-prune-days-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let p = crate::config::test_profile(dir.to_str().unwrap());
    fs::create_dir_all(path(&p).parent().unwrap()).unwrap();
    // The top day measured (2026-11-24..25), as one line an hour back to KEEP_DAYS ago. Under the
    // old 16 MB cut this kept the newest day and a third and lost the rest (ar-5881).
    let normal_day = 12 * 1024 * 1024;
    let hours = KEEP_DAYS * 24 - 1;
    let pad = "x".repeat(normal_day / 24);
    let now = chrono::Local::now().fixed_offset();
    let text: String = (0..=hours)
        .rev()
        .map(|h| {
            let mut e = Event::new("item-set", "ar", "", &pad);
            e.ts = (now - chrono::Duration::hours(h))
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
            serde_json::to_string(&e).unwrap() + "\n"
        })
        .collect();
    assert!(
        text.len() as u64 <= MAX_BYTES,
        "a normal week does not trip a prune by itself"
    );
    fs::write(path(&p), &text).unwrap();
    prune(&path(&p), PRUNE_TO_BYTES).unwrap();
    let after = fs::read_to_string(path(&p)).unwrap();
    assert_eq!(after.lines().count() as i64, hours + 1, "every hour kept");
    assert_eq!(
        after.lines().next().and_then(stamp),
        text.lines().next().and_then(stamp),
        "the first day intact"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_prune_cuts_by_stamp_so_an_imported_older_block_goes_before_newer_local_lines() {
    let dir = std::env::temp_dir().join(format!("ingest-prune-order-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let p = crate::config::test_profile(dir.to_str().unwrap());
    fs::create_dir_all(path(&p).parent().unwrap()).unwrap();
    // This machine stamps in its own zone (-08:00 here), a worker's import in UTC: compared as
    // text, 2026-11-25T01:00-08:00 sorts before 2026-11-25T03:00Z though it is six hours later.
    let pst = chrono::FixedOffset::west_opt(8 * 3600).unwrap();
    let line = |h: i64, utc: bool, t: &str| {
        let at = chrono::Utc::now() - chrono::Duration::hours(h);
        let mut e = Event::new("filed", "outbox", "nc", t);
        e.ts = if utc {
            at.format("%Y-%m-%dT%H:%M:%SZ").to_string()
        } else {
            at.with_timezone(&pst)
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
        };
        serde_json::to_string(&e).unwrap()
    };
    // This machine's lines, then a worker's older block appended by import, as the record holds them.
    let text = [
        line(3, false, "local a"),
        line(2, false, "local b"),
        line(1, false, "local c"),
        line(5, true, "worker x"),
        line(4, true, "worker y"),
    ]
    .join("\n")
        + "\n";
    fs::write(path(&p), &text).unwrap();
    let three: usize = text.lines().take(3).map(|l| l.len() + 1).sum();
    prune(&path(&p), three).unwrap();
    let texts: Vec<String> = fs::read_to_string(path(&p))
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Event>(l).unwrap().text)
        .collect();
    // A cut by place (the code before ar-4902) kept local c and the worker's block; one by stamp text
    // kept the worker's UTC lines over this machine's newer -08:00 ones.
    assert_eq!(
        texts,
        ["local a", "local b", "local c"],
        "the newest by stamp, in stamp order"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_torn_line_is_a_reject_dated_by_the_event_before_it() {
    let dir = std::env::temp_dir().join(format!("ingest-torn-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let p = crate::config::test_profile(dir.to_str().unwrap());
    let ev = Event::new("filed", "outbox", "nc", "a row");
    record(&p, &ev);
    let day = &ev.ts[..10];
    let torn = format!("{{\"ts\":\"{day}T23:59:00-08:00\",\"action\":\"fi");
    let mut f = fs::OpenOptions::new().append(true).open(path(&p)).unwrap();
    writeln!(f, "{torn}").unwrap();
    let (events, rejects) = read_since(&p, 1);
    assert_eq!(events.len(), 1);
    assert_eq!(rejects.len(), 1);
    assert_eq!(
        (rejects[0].ts.as_str(), rejects[0].text.as_str()),
        (ev.ts.as_str(), torn.as_str())
    );
    assert!(read_day(&p, day).1.len() == 1, "the day read keeps it too");
    assert_eq!(all(&p).len(), 1, "callers that want events see only events");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_capture_its_move_its_filing_and_a_row_write_share_one_key_and_a_chain_step_has_none() {
    let dir = std::env::temp_dir().join(format!("ingest-key-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let p = crate::config::test_profile(dir.to_str().unwrap());
    record(
        &p,
        &Event::new("added", "outbox", "", "#agent Fix the flaky test #p:ar"),
    );
    record(
        &p,
        &Event::new("moved", "outbox", "ar", "Fix the flaky test #p:ar"),
    );
    record(
        &p,
        &Event {
            id: Some("ar-1".into()),
            ..Event::new("filed", "ar", "ar", "fix the flaky test")
        },
    );
    record(
        &p,
        &Event {
            id: Some("ar-1".into()),
            stage: Some("backlog".into()),
            ..Event::new("refused", "ar", "", "Fix the flaky test")
        },
    );
    record(
        &p,
        &Event {
            stage: Some("queue".into()),
            ..Event::new("item-added", "ar", "running", "fix the flaky test")
        },
    );
    let evs = all(&p);
    let keys: Vec<Option<&str>> = evs.iter().map(|e| e.key.as_deref()).collect();
    assert_eq!(
        keys,
        [
            Some("fix the flaky test"),
            Some("fix the flaky test"),
            Some("fix the flaky test"),
            Some("fix the flaky test"),
            None
        ]
    );
    assert_eq!(
        evs[4].line_key(),
        "fix the flaky test",
        "an unkeyed event folds its text"
    );
    let _ = fs::remove_dir_all(&dir);
}
