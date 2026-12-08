use super::*;

#[test]
fn a_done_item_is_dated_by_its_done_directory() {
    let items = parse(SNAPSHOT);
    let days: Vec<_> = items.iter().map(done_day).collect();
    assert_eq!(
        days,
        [
            None,
            None,
            Some("2026-11-22"),
            Some("2026-11-21"),
            Some("2026-11-16"),
            None
        ]
    );
    let under_done =
        parse(r#"{"slug":"x","state":"done","file":"/srv/done/q/done/2026-11-22/x.md"}"#);
    assert_eq!(
        done_day(&under_done[0]),
        Some("2026-11-22"),
        "a queue root under a done dir"
    );
}

#[test]
fn one_since_read_serves_today_the_tab_and_the_active_items() {
    let items = parse(SNAPSHOT);
    // `list --state all`: every active item and today's done ones.
    assert_eq!(slugs(&done_since(&items, "2026-11-22")), ["r", "q", "d22"]);
    // The tab's week.
    assert_eq!(
        slugs(&done_since(&items, "2026-11-16")),
        ["r", "q", "d22", "d21", "d16"]
    );
    // `list --state active`.
    assert_eq!(slugs(&active(&items)), ["r", "q"]);
}

#[test]
fn add_defaults_to_a_high_oneshot_from_the_human_with_the_task_after_dashes() {
    let args = add_argv(&add_of("dotfiles", "", "", "", " --slug x\n")).unwrap();
    assert_eq!(
            args.join(" "),
            "agent-queue add --from human --project dotfiles --mode oneshot --priority high -- --slug x"
        );
    let args = add_argv(&add_of("dotfiles", "plan", "high", "night at:02:30", "x")).unwrap();
    assert_eq!(
        args[args.len() - 4..],
        ["--tags", "night at:02:30", "--", "x"]
    );
    let fake = Fake::default();
    add(&fake, &add_of("dotfiles", "", "", "", "do it")).unwrap();
    assert!(fake.calls.borrow()[0].ends_with("-- do it"));
}

#[test]
fn a_job_add_carries_its_run_and_needs_no_task() {
    let job = |run: &str, task: &str| Add {
        project: "unity-core-playground".into(),
        mode: "job".into(),
        priority: "normal".into(),
        tags: "night".into(),
        run: run.into(),
        task: task.into(),
        ..Add::default()
    };
    let args = add_argv(&job("game-build  cut 0.5.6 abc1234", "")).unwrap();
    assert_eq!(
            args.join(" "),
            "agent-queue add --from human --project unity-core-playground --mode job --priority normal --run game-build cut 0.5.6 abc1234 --tags night"
        );
    assert_eq!(
        args[args.iter().position(|a| a == "--run").unwrap() + 1],
        "game-build cut 0.5.6 abc1234"
    );
    assert!(add_argv(&job("game-build cut 0.5.6", "a note"))
        .unwrap()
        .ends_with(&["--".into(), "a note".into()]));
    assert!(add_argv(&job("", "")).is_err(), "a job with no run");
    assert!(add_argv(&job("--x", "")).is_err(), "the runner is a name");
    assert!(add_argv(&job("game-build cut 0.5.6; rm", "")).is_err());
    assert!(add_argv(&job("game-build --untested", "")).is_err());
    let mut task = add_of("dotfiles", "oneshot", "", "", "x");
    task.run = "game-build cut 0.5.6".into();
    assert!(add_argv(&task).is_err(), "a run is only a job's");
}

#[test]
fn add_holds_after_items() {
    let mut a = add_of("dotfiles", "", "", "", "x");
    a.after = "ar-7149, 20261130-fix-x".into();
    let args = add_argv(&a).unwrap();
    assert_eq!(
        args[args.len() - 6..],
        [
            "--priority",
            "high",
            "--after",
            "ar-7149,20261130-fix-x",
            "--",
            "x"
        ]
    );
    a.after = "ar-1 --force".into();
    assert!(add_argv(&a).is_err(), "an option in after");
}

// A board row is queued by promote (the Start list), never by an add: agent-queue refuses a bare
// --row (ar-7240), so the hub's Add has no row to send, and a client that sends one is refused.
#[test]
fn add_takes_no_board_row() {
    let r: Result<Add, _> =
        serde_json::from_str(r#"{"project":"dotfiles","task":"x","row":"ar-7155"}"#);
    assert!(r.is_err(), "row is not a field of Add");
}

#[test]
fn an_add_agent_queue_held_is_its_answer() {
    struct Held;
    impl Runner for Held {
        fn run(&self, _: &[String]) -> Result<String, String> {
            Err("agent-queue: exit status: 5".into())
        }
        fn run_ok(&self, _: &[String], ok: &[i32]) -> Result<String, String> {
            if ok.contains(&5) {
                Ok("held x -> agent-runtime:ar-9".into())
            } else {
                self.run(&[])
            }
        }
    }
    let a = add_of("dotfiles", "", "", "", "x");
    assert_eq!(add(&Held, &a).unwrap(), "held x -> agent-runtime:ar-9");
}

#[test]
fn a_slug_is_one_word() {
    assert!(is_slug("20261103-fix-the-menu"));
    assert!(!is_slug("-rf"));
    assert!(!is_slug("a b"));
    assert!(!is_slug("../x"));
    assert!(!is_slug(""));
}

#[test]
fn add_refuses_what_would_reach_argv_as_an_option() {
    assert!(add_argv(&add_of("--slug", "", "", "", "x")).is_err());
    assert!(add_argv(&add_of("", "", "", "", "x")).is_err());
    assert!(add_argv(&add_of("dotfiles", "wave", "", "", "x")).is_err());
    assert!(add_argv(&add_of("dotfiles", "", "now", "", "x")).is_err());
    assert!(add_argv(&add_of("dotfiles", "", "", "--after x", "x")).is_err());
    assert!(add_argv(&add_of("dotfiles", "", "", "a;b", "x")).is_err());
    assert!(add_argv(&add_of("dotfiles", "", "", "", "  \n")).is_err());
    let fake = Fake::default();
    assert!(add(&fake, &add_of("", "", "", "", "x")).is_err());
    assert!(
        fake.calls.borrow().is_empty(),
        "a refused task runs nothing"
    );
}

#[test]
fn list_types_each_item_and_skips_a_line_that_is_not_one() {
    let fake = Fake {
        list: Some(LIST),
        ..Fake::default()
    };
    let items = list(&fake, "all").unwrap();
    assert_eq!(
        fake.calls.borrow()[0],
        "agent-queue list --json --state all"
    );
    let slugs: Vec<&str> = items.iter().map(|i| i.slug.as_str()).collect();
    assert_eq!(slugs, ["w", "q", "d"], "no state is not an item");
    let (w, q, d) = (&items[0], &items[1], &items[2]);
    assert_eq!(w.state, State::Waiting);
    assert_eq!(w.session.as_deref(), Some("lab:game-agent-2"));
    assert_eq!(w.title(), "Pick a side");
    assert_eq!(q.tag_list().collect::<Vec<_>>(), ["night", "at:02:30"]);
    assert_eq!(
        q.extra["hold"], "after w",
        "an old hold line is kept, unread"
    );
    assert_eq!(d.status.as_deref(), Some("cancelled"));
    assert_eq!(d.pr.as_deref(), Some("812"));
}

#[test]
fn an_item_links_its_session_project_row_and_each_prs_page_and_ci_runs() {
    let i = Item {
        slug: "ops-center-p6".into(),
        project: "dotfiles".into(),
        row: Some("agent-runtime:ar-1726".into()),
        session: Some("lab:dotfiles-agent-21".into()),
        pr: Some("Kblack0610/.dotfiles#1930 https://github.com/o/r/pull/7 812".into()),
        ..Item::default()
    };
    let got: Vec<(&str, String, String)> = i
        .links()
        .into_iter()
        .map(|l| (l.what, l.text, l.link.href()))
        .collect();
    let want = |w, t: &str, h: &str| (w, t.to_string(), h.to_string());
    assert_eq!(
        got,
        [
            want(
                "session",
                "lab:dotfiles-agent-21",
                "#sessions/sessions/ops-center-p6"
            ),
            want("project", "dotfiles", "#projects/dotfiles"),
            want("row", "ar-1726", "#projects/all?q=id:=ar-1726"),
            want(
                "pr",
                ".dotfiles#1930",
                "https://github.com/Kblack0610/.dotfiles/pull/1930"
            ),
            want(
                "ci",
                "CI runs of kblack0610/.dotfiles#1930",
                "#infra/runs?bq=pr:=kblack0610%2F.dotfiles%231930"
            ),
            want("pr", "#7", "https://github.com/o/r/pull/7"),
            want("ci", "CI runs of o/r#7", "#infra/runs?bq=pr:=o%2Fr%237"),
        ],
        "a bare 812 names no repo: no page, no runs"
    );
    let row = QueueRow {
        item: &i,
        timing: Timing::default(),
        start: None,
        session: Seen::NotRead,
        stuck: None,
        today: false,
    };
    use crate::table::Row;
    assert_eq!(
        row.link("project"),
        Some(Link::to(Kind::Project, "dotfiles"))
    );
    assert_eq!(
        row.link("pr"),
        None,
        "queue.js draws the PR cell from the item"
    );
    assert!(Item::default().links().is_empty());
}

#[test]
fn the_harness_is_the_items_agent_else_claude_with_its_model_alias() {
    let item = |kv: &[(&str, &str)]| Item {
        model: kv
            .iter()
            .find(|(k, _)| *k == "model")
            .map(|(_, v)| v.to_string()),
        extra: kv
            .iter()
            .filter(|(k, _)| *k != "model")
            .map(|(k, v)| (k.to_string(), Value::from(*v)))
            .collect(),
        ..Item::default()
    };
    assert_eq!(
        item(&[]).harness(),
        "claude",
        "an item naming no agent ran claude"
    );
    assert_eq!(item(&[("agent", " ")]).harness_label(), "claude");
    assert_eq!(
        item(&[("agent", "codex"), ("model", "sol")]).harness_label(),
        "codex sol"
    );
    let lazer = item(&[("agent", "claude-lazer"), ("model", "")]);
    assert_eq!(
        (lazer.harness(), lazer.harness_label().as_str()),
        ("claude-lazer", "claude-lazer"),
        "an empty model adds nothing"
    );
}

#[test]
fn a_title_is_the_header_or_the_tasks_first_sentence_with_paths_as_names() {
    let item = |title: &str, task: &str| Item {
        header: title.into(),
        task: task.into(),
        ..Item::default()
    };
    assert_eq!(item("Fix the page", "long task").title(), "Fix the page");
    assert_eq!(
        item(
            "",
            "\nDodginBalls epic, P4 (game: verified join). The plan is /a/b.md: read it."
        )
        .title(),
        "DodginBalls epic, P4 (game: verified join)"
    );
    assert_eq!(
        item(
            "",
            "Phase 4 of the plan /home/k/.agent/plans/x/rewards-admin.md: Game. Read it"
        )
        .title(),
        "Phase 4 of the plan rewards-admin: Game"
    );
    assert_eq!(item("", "is ~/x/y.sh ok? yes").title(), "is y ok?");
    let long = item(&"word ".repeat(40), "").title();
    assert!(
        long.ends_with("word...") && long.chars().count() <= TITLE_MAX + 3,
        "{long}"
    );
    let parsed = parse(r#"{"slug":"s","state":"queued","title":"From the header","task":"x"}"#);
    assert_eq!(parsed[0].title.text(), "From the header");
}

#[test]
fn a_legacy_phase_title_with_no_plan_file_still_leads_with_its_words() {
    let one = |title: &str| {
        let line =
            serde_json::json!({"slug": "s", "state": "running", "title": title, "task": "x"});
        parse(&line.to_string()).remove(0)
    };
    let got = one("zz-no-plan-file P6: re-measure every tab");
    assert_eq!(
        (got.title.text(), got.plan_label.as_deref()),
        ("re-measure every tab", Some("zz-no-plan-file P6"))
    );
    let labelled = one("feat(recovery): zz-no-plan-either P5+6: Draft the worksheets");
    assert_eq!(
        (labelled.title.text(), labelled.plan_label.as_deref()),
        ("Draft the worksheets", Some("zz-no-plan-either P5+6"))
    );
    let plain = one("Fix the page: now");
    assert_eq!(
        (plain.title.text(), plain.plan_label.as_deref()),
        ("Fix the page: now", None)
    );
}

#[test]
fn a_parsed_plan_items_title_is_capped_and_an_untitled_one_uses_its_task() {
    let dir = std::env::temp_dir().join(format!("queue-plan-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let plan = dir.join("snuggly-bachman.md");
    std::fs::write(&plan, "# Systems you can see, every task\n").unwrap();
    // worklog's plan test covers the shapes; these are the cap and the untitled item.
    let bare = serde_json::json!({"slug": "p6", "state": "queued", "phases": "6",
            "plan": plan.to_str().unwrap(), "task": "Sixth thing. Read the plan."});
    let bare = parse(&bare.to_string()).remove(0);
    assert_eq!(
        (bare.title(), bare.plan_label.as_deref()),
        ("Sixth thing".into(), Some("Systems you can see P6")),
        "an item with no title header is titled by its task, its plan and phase beside it"
    );
    let long = serde_json::json!({"slug": "p5", "state": "queued", "phases": "5",
            "plan": plan.to_str().unwrap(), "title": "word ".repeat(40)});
    let long = parse(&long.to_string()).remove(0);
    assert_eq!(long.plan_label.as_deref(), Some("Systems you can see P5"));
    let long = long.title();
    assert!(
        long.starts_with("word") && long.chars().count() <= TITLE_MAX + 3,
        "a plan title is capped like any other, its label not in it: {long}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn list_since_passes_a_date_and_refuses_anything_else() {
    let fake = Fake {
        list: Some(LIST),
        ..Fake::default()
    };
    assert_eq!(list_since(&fake, "all", "2026-10-30").unwrap().len(), 3);
    assert_eq!(
        fake.calls.borrow()[0],
        "agent-queue list --json --state all --since 2026-10-30"
    );
    assert!(list_since(&fake, "all", "--state").is_err());
    // Points are joined only in a process that draws them (join_points, ar-7707).
    assert_eq!(
        list_argv(true, &["--state", "all"]),
        [
            "agent-queue",
            "list",
            "--json",
            "--points",
            "--state",
            "all"
        ]
    );
    assert_eq!(
        list_argv(false, &["--state", "all"]),
        ["agent-queue", "list", "--json", "--state", "all"]
    );
    assert_eq!(days_ago(0).len(), 10);
}

#[test]
fn an_item_hands_on_every_key_agent_queue_printed() {
    let items = parse(LIST);
    let back = serde_json::to_value(&items[0]).unwrap();
    let mut orig: Value = serde_json::from_str(LIST.lines().next().unwrap()).unwrap();
    orig["title"] = serde_json::to_value(&items[0].title).unwrap();
    assert_eq!(items[0].title.full(), "Pick a side");
    assert_eq!(
        back, orig,
        "agent and file ride in extra; parse adds the title"
    );
    let q = serde_json::to_value(&items[1]).unwrap();
    assert_eq!(
        q["tags"], "night at:02:30",
        "tags stay one string for the page"
    );
    assert!(
        q.get("session").is_none(),
        "an absent key is not written as null"
    );
}

#[test]
fn read_keeps_what_it_could_and_says_what_it_could_not() {
    let fake = Fake {
        list: Some(LIST),
        stats: Some(
            r#"{"since":"2026-10-27","active":{"queued":1},"done":{"ok":3},"wait_minutes_median":12,"wait_minutes_p90":130,"started_at_once":4,"run_minutes_median":null,"to_pr_minutes_median":95,"sitting":{"queued":3,"runnable":1,"held":2,"held_by":{"after":1,"pr":1},"runnable_age_minutes_median":200,"oldest_runnable":[{"slug":"q1","project":"game","minutes":200}]},"added_per_day":{"2026-11-03":4},"per_day":{"2026-11-03":3},"by_project":{"game":{"done":3,"ok":3,"failed":0,"cancelled":0,"prs":2,"wait_minutes_median":12,"to_pr_minutes_median":95}},"by_source":{},"done_by_tag":{}}"#,
        ),
        ..Fake::default()
    };
    let q = Queue::read(&fake);
    assert!(q.errors.is_empty(), "{:?}", q.errors);
    assert_eq!(q.count(State::Queued), 1);
    let s = q.stats.unwrap();
    assert_eq!(s.to_pr_minutes_median, Some(95));
    assert_eq!(s.run_minutes_median, None);
    assert_eq!(s.by_project["game"].prs, 2);
    assert_eq!(s.wait_minutes_median, Some(12));

    let q = Queue::read(&Fake::default());
    assert!(q.items.is_empty() && q.stats.is_none());
    assert_eq!(q.errors.len(), 2, "{:?}", q.errors);
}

#[test]
fn bump_is_agent_queue_argv_and_refuses_an_option() {
    let fake = Fake::default();
    bump(&fake, "q", "urgent").unwrap();
    assert!(bump(&fake, "--all", "high").is_err());
    assert!(bump(&fake, "a b", "high").is_err());
    assert!(bump(&fake, "q", "now").is_err());
    assert_eq!(*fake.calls.borrow(), ["agent-queue bump q urgent"]);
}

#[test]
fn a_promote_that_keeps_the_mtime_is_a_new_snapshot() {
    let dir = std::env::temp_dir().join(format!("hc-cands-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("candidates.jsonl");
    std::fs::write(&f, "a\n").unwrap();
    let before = snapshot_key(&f).unwrap();
    let t = dir.join("candidates.jsonl.1");
    std::fs::write(&t, "").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&t)
        .unwrap()
        .set_modified(before.0)
        .unwrap();
    std::fs::rename(&t, &f).unwrap();
    let after = snapshot_key(&f).unwrap();
    assert_eq!(after.0, before.0, "touch -r kept the pass's mtime");
    assert_ne!(after, before, "the rename is still a new key");
    assert_eq!(snapshot_key(&dir.join("none")), None);
    std::fs::remove_file(&f).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[test]
fn candidates_type_the_snapshot_lines_in_rank_order() {
    let dir = std::env::temp_dir().join(format!("hub-cands-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("candidates.jsonl");
    let e = candidates(&f).unwrap_err();
    assert!(e.contains("next dispatch pass"), "no file yet: {e}");
    std::fs::write(&f, SUGGEST).unwrap();
    let c = candidates(&f).unwrap();
    let now = chrono::Local::now();
    assert_eq!(
        c.as_of(now).len(),
        5,
        "stamped HH:MM today: {}",
        c.as_of(now)
    );
    let day = now + chrono::Duration::days(1);
    assert!(
        c.as_of(day).contains(' '),
        "worded when served, so a kept parse names the day once it is old: {}",
        c.as_of(day)
    );
    assert_eq!((c.rows.len(), c.auto, c.more()), (2, 1, 0));
    let c = c.rows;
    assert_eq!((c[0].rank, c[1].rank), (1, 2), "a bad line takes no rank");
    let keys: Vec<&str> = c.iter().map(|c| c.key.as_str()).collect();
    assert_eq!(keys, ["bar-17", "backtest report"], "a bad line is skipped");
    assert!(c[1].lane == "human");
    assert_eq!(c[0].title(), "fix the jump arc");
    assert_eq!(c[1].title(), "backtest report");
    assert_eq!(c[0].start_label(), "auto dispatch");
    assert_eq!(c[1].start_label(), "man held", "unjudged is not shown");
    std::fs::write(&f, "").unwrap();
    let c = candidates(&f).unwrap();
    assert!(c.rows.is_empty(), "an empty snapshot is no rows");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn as_of_names_the_day_once_it_is_not_today() {
    use chrono::TimeZone;
    let at = |d, h| {
        chrono::Local
            .with_ymd_and_hms(2026, 11, d, h, 7, 0)
            .unwrap()
    };
    assert_eq!(as_of(at(9, 8), at(9, 9)), "08:07");
    assert_eq!(as_of(at(8, 23), at(9, 9)), "Nov 8 23:07");
}

#[test]
fn candidates_count_each_blocked_reason_over_every_row() {
    let row = |key: &str, prio: u8, blocked: &str, active: bool, project: &str| {
        let b: Vec<&str> = blocked.split('|').filter(|s| !s.is_empty()).collect();
        serde_json::json!({"key": key, "project": project, "prio": prio, "blocked": b,
                "active": active, "why": "alpha"})
        .to_string()
    };
    let mut lines: Vec<String> = (0..CANDIDATES_SHOWN)
        .map(|i| row(&format!("top-{i}"), 2, "", false, "game"))
        .collect();
    lines.push(row("skip-a", 2, "judge: skip, too vague", false, "game"));
    lines.push(row(
        "skip-b",
        0,
        "judge: skip, a dupe|size/l: too big for a pick",
        false,
        "game",
    ));
    lines.push(row(
        "gap",
        2,
        "night only: no day worker covers ar",
        true,
        "ar",
    ));
    lines.push(row(
        "gap-old",
        2,
        "no worker covers trader",
        false,
        "trader",
    ));
    lines.push(row("taken", 0, "", false, "game"));
    let c = parse_candidates(&lines.join("\n"));
    assert_eq!(
        (c.rows.len(), c.shown().len(), c.more()),
        (CANDIDATES_SHOWN + 5, CANDIDATES_SHOWN, 5),
        "every row is kept; the TUI lists the first"
    );
    assert_eq!(
        c.reasons()[0],
        ("judge: skip".to_string(), 2),
        "a judge's reason is one chip"
    );
    assert_eq!(c.reasons().len(), 4);
    let mut facet: Vec<(String, usize)> = crate::table::View::default()
        .facets(&c.rows)
        .into_iter()
        .filter(|f| f.key == "blocked")
        .flat_map(|f| f.values)
        .map(|v| (v.value, v.n))
        .collect();
    facet.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    assert_eq!(
        c.reasons(),
        facet,
        "the TUI's chips count what the blocked facet counts"
    );
    assert_eq!(
        c.urgent_blocked, 1,
        "an urgent row a worker takes is not counted"
    );
    assert_eq!(
        c.uncovered,
        ["ar"],
        "a gap with no commit in a day is not a gap in cover"
    );
    assert_eq!(
        c.rows[CANDIDATES_SHOWN + 1].why_line(),
        "alpha; blocked: judge: skip, a dupe; size/l: too big for a pick"
    );
    assert_eq!(c.rows[0].why_line(), "alpha");
}

#[test]
fn the_candidates_table_searches_every_row_and_facets_each_reason() {
    use crate::table::View;
    let mut lines: Vec<String> = (0..3 * CANDIDATES_SHOWN)
        .map(|i| format!(r#"{{"key":"k-{i}","project":"game","text":"- [ ] row {i}"}}"#))
        .collect();
    lines.push(
            r#"{"key":"deep","project":"trader","text":"- [ ] the far one","why":"alpha","blocked":["judge: skip, a dupe","size/l: too big"]}"#
                .into(),
        );
    let c = parse_candidates(&lines.join("\n"));
    let keys = |q: &str, s: &str| -> Vec<String> {
        View::new::<Candidate>(q, s, "", "")
            .apply(&c.rows)
            .iter()
            .map(|r| r.key.clone())
            .collect()
    };
    assert_eq!(
        keys("far", ""),
        ["deep"],
        "a word finds a row past the first page"
    );
    assert_eq!(
        keys("dupe", ""),
        ["deep"],
        "the search reads each reason in full"
    );
    assert_eq!(keys("project:trader", ""), ["deep"]);
    assert_eq!(keys("", "blocked"), ["deep"]);
    assert_eq!(keys("", "clear").len(), 3 * CANDIDATES_SHOWN);
    assert_eq!(
        keys(r#"blocked:"size/l: too big""#, ""),
        ["deep"],
        "a row is under each of its reasons"
    );
    assert_eq!(keys(r#"blocked:"judge: skip""#, ""), ["deep"]);
    assert!(keys("-project:game", "clear").is_empty(), "the control");
    let (_, s) = View::new::<Candidate>("", "", "", "").summary(&c.rows);
    let reasons = s.facets.iter().find(|f| f.key == "blocked").unwrap();
    let values: Vec<(&str, usize)> = reasons
        .values
        .iter()
        .map(|v| (v.value.as_str(), v.n))
        .collect();
    assert_eq!(values, [("judge: skip", 1), ("size/l: too big", 1)]);
    assert_eq!(
        s.states.iter().map(|c| (c.name, c.n)).collect::<Vec<_>>(),
        [("agent", 91), ("clear", 90), ("blocked", 1), ("all", 91)]
    );
    assert_eq!(s.links[90]["project"], "#projects/trader");
}

#[test]
fn candidates_count_every_row_and_list_the_first_shown() {
    let line = r#"{"key":"k","auto":true,"blocked":["tier 3: past the ceiling"]}"#;
    let c = parse_candidates(&vec![line; CANDIDATES_SHOWN + 8].join("\n"));
    assert_eq!(
        (c.rows.len(), c.auto, c.shown().len()),
        (38, 38, CANDIDATES_SHOWN)
    );
    assert_eq!(c.more(), 8);
    assert_eq!(
        c.reasons(),
        [("tier 3: past the ceiling".to_string(), CANDIDATES_SHOWN + 8)]
    );
    assert_eq!(c.urgent_blocked, 0, "a row with no prio is not urgent");
}

#[test]
fn the_backlog_leads_and_is_what_the_heading_the_fold_and_the_table_count() {
    let row = |k: &str, lane: &str| format!(r#"{{"key":"{k}","lane":"{lane}"}}"#);
    let mut lines = vec![row("h-1", "human")];
    lines.extend((0..CANDIDATES_SHOWN + 2).map(|i| row(&format!("a-{i}"), "agent")));
    lines.push(row("h-2", "human"));
    let c = parse_candidates(&lines.join("\n"));
    assert_eq!(c.backlog(), CANDIDATES_SHOWN + 2);
    assert_eq!(
        (c.rows[0].key.as_str(), c.rows[0].rank),
        ("a-0", 2),
        "rank is still its line"
    );
    assert!(c.shown().iter().all(Candidate::in_backlog));
    assert_eq!(
        c.shown().len() + c.more(),
        c.backlog(),
        "the fold never counts h-1 or h-2"
    );
    let (_, s) = crate::table::View::new::<Candidate>("", "", "", "").summary(&c.rows);
    let n = |name: &str| s.states.iter().find(|x| x.name == name).map(|x| x.n);
    assert_eq!(
        (n("agent"), n("all")),
        (Some(c.backlog()), Some(c.rows.len()))
    );
}

#[test]
fn a_candidate_starts_through_the_boards_start() {
    let c = parse_candidates(SUGGEST).rows;
    assert_eq!(
        crate::tasks::argv(&c[0].start()).unwrap(),
        [
            "fleet-dispatch",
            "promote",
            "--project",
            "shape-city",
            "--profile",
            "bnb",
            "--agent",
            "--raw",
            "- [ ] fix the jump arc #high #size/s <!-- id:bar-17 -->"
        ]
    );
    // NEGATIVE CONTROL: a human-lane row is promoted without --agent.
    let human = crate::tasks::argv(&c[1].start()).unwrap();
    assert!(!human.contains(&"--agent".to_string()), "{human:?}");
    assert_eq!(
        human.last().map(String::as_str),
        Some("- [ ] backtest report")
    );
}

/// The repo a hold scopes: the first ref that names one, its forge name as written.
#[test]
fn an_items_repo_is_its_first_refs_forge_name() {
    let pr = |p: &str| Item {
        pr: Some(p.into()),
        ..Default::default()
    };
    assert_eq!(pr("Kblack0610/.dotfiles#1225").repo(), Some(".dotfiles"));
    assert_eq!(pr("o/home-config#3 o/game#4").repo(), Some("home-config"));
    assert_eq!(
        pr("7 https://forge.example/o/game/pulls/12").repo(),
        Some("game")
    );
    // Negative control: an older item's bare number names no repo.
    assert_eq!(pr("1796").repo(), None);
}

#[test]
fn a_done_item_shows_its_pr_its_cost_and_whether_anything_proves_it() {
    let item = |j: &str| parse(j).remove(0);
    let landed = item(
        r#"{"slug":"a","state":"done","status":"ok","outcome":"landed","pr":"Kblack0610/.dotfiles#1225","merged":"abc","cost_usd":"6.1","task":"t"}"#,
    );
    assert_eq!(
        landed.pr_link(),
        Some((
            ".dotfiles#1225".into(),
            Some("https://github.com/Kblack0610/.dotfiles/pull/1225".into())
        ))
    );
    assert!(landed.merged() && landed.landed() && !landed.unproven());
    assert_eq!(landed.cost(), Some(6.1));
    // An older item carries a bare number: a label, no link, and no merge recorded.
    let bare = item(
        r#"{"slug":"b","state":"done","status":"ok","outcome":"landed","pr":"1796","task":"t"}"#,
    );
    assert_eq!(bare.pr_link(), Some(("#1796".into(), None)));
    // One PR per repo: the first one's label and page, and how many more.
    let many = Item {
        pr: Some("kblack0610/home-config#875 Kblack0610/.dotfiles-private#844, o/r#7".into()),
        ..Default::default()
    };
    assert_eq!(
        many.pr_link(),
        Some((
            "home-config#875 +2".into(),
            Some("https://github.com/kblack0610/home-config/pull/875".into())
        ))
    );
    // A ref written twice is one PR, not a second.
    let twice = Item {
        pr: Some("o/r#7, o/r#7 o/r#7".into()),
        ..Default::default()
    };
    assert_eq!(
        twice.pr_link(),
        Some(("r#7".into(), Some("https://github.com/o/r/pull/7".into())))
    );
    assert!(!bare.merged() && !bare.unproven());
    assert_eq!(bare.pr_words().unwrap(), "PR #1796 merge not recorded");
    assert_eq!(landed.pr_words().unwrap(), "PR .dotfiles#1225 merged");
    // Nothing odd reaches a link: no number is a bare label, a slash is trimmed.
    let odd = |pr: &str| {
        item(&format!(
            r#"{{"slug":"x","state":"done","pr":"{pr}","task":"t"}}"#
        ))
        .pr_link()
    };
    assert_eq!(odd("o/r#"), Some(("#o/r#".into(), None)));
    assert_eq!(
        odd("https://h/o/r/pull/7/"),
        Some(("#7".into(), Some("https://h/o/r/pull/7/".into())))
    );
    assert_eq!(
        odd("javascript:alert(1)"),
        Some(("#javascript:alert(1)".into(), None))
    );
    // Outcome no-pr with no report is flagged; a report, an unrated close (a canary, a check
    // that cleared) or a failure is not.
    let flagged = item(r#"{"slug":"c","state":"done","status":"ok","outcome":"no-pr","task":"t"}"#);
    assert!(flagged.unproven());
    let reported = item(
        r#"{"slug":"c","state":"done","status":"ok","outcome":"no-pr","report":"https://x/y","task":"t"}"#,
    );
    assert!(!reported.unproven());
    let canary = item(
        r#"{"slug":"c","state":"done","status":"ok","outcome":"unrated","from":"canary","task":"t"}"#,
    );
    assert!(!canary.unproven());
    assert!(!item(
        r#"{"slug":"d","state":"done","status":"failed","outcome":"failed","task":"t"}"#
    )
    .unproven());
    assert!(!item(r#"{"slug":"e","state":"running","task":"t"}"#).unproven());
}

#[test]
fn the_board_row_is_the_items_row_else_the_row_it_was_promoted_from() {
    let mut i = Item {
        from: Some("board:trader:tr-9".into()),
        ..Default::default()
    };
    assert_eq!(i.board_row(), Some(("trader", "tr-9")));
    i.row = Some("agent-runtime:ar-1".into());
    assert_eq!(i.board_row(), Some(("agent-runtime", "ar-1")));
    // An empty row falls back; a promotion from anything but a board row is no row.
    i.row = Some(String::new());
    i.from = Some("ask:abc".into());
    assert_eq!(i.board_row(), None);
    i.from = Some("board:tr-9".into());
    assert_eq!(i.board_row(), None, "a row names its project");
}

#[test]
fn a_cost_of_zero_or_none_is_unknown_and_a_gateway_cost_wins() {
    let item = |j: &str| parse(j).remove(0);
    assert_eq!(
        item(r#"{"slug":"a","state":"done","cost_usd":"0","task":"t"}"#).cost(),
        None
    );
    assert_eq!(
        item(r#"{"slug":"a","state":"done","task":"t"}"#).cost(),
        None
    );
    assert_eq!(
        item(r#"{"slug":"a","state":"done","cost_usd":"junk","task":"t"}"#).cost(),
        None
    );
    assert_eq!(
        item(r#"{"slug":"a","state":"done","cost_usd":2.5,"task":"t"}"#).cost(),
        Some(2.5)
    );
    assert_eq!(
        item(r#"{"slug":"a","state":"done","cost_usd":"2.5","gateway_cost_usd":"9.1","task":"t"}"#)
            .cost(),
        Some(9.1)
    );
}

#[test]
fn a_day_totals_what_finished_what_failed_and_what_is_priced() {
    let items = parse(concat!(
        r#"{"slug":"a","state":"done","status":"ok","cost_usd":"6.10","task":"t"}"#,
        "\n",
        r#"{"slug":"b","state":"done","status":"failed","cost_usd":"3.02","task":"t"}"#,
        "\n",
        r#"{"slug":"c","state":"done","status":"ok","cost_usd":"0","task":"t"}"#,
        "\n",
    ));
    let t = DayTotal::of(&items);
    assert_eq!((t.done, t.failed, t.unpriced), (3, 1, 1));
    assert!((t.cost - 9.12).abs() < 1e-9);
    assert_eq!(t.line(), "3 done, 1 failed, $9.12, 1 unpriced");
    assert_eq!(
        DayTotal::of(&items[..0]).line(),
        "0 done",
        "no cost is never $0"
    );
}

#[test]
fn done_days_total_each_local_day_by_when_the_item_finished() {
    let items = parse(concat!(
        r#"{"slug":"a","state":"done","status":"ok","cost_usd":"1","finished":"2026-11-06T12:00:00Z","task":"t"}"#,
        "\n",
        r#"{"slug":"b","state":"done","status":"failed","cost_usd":"2","finished":"2026-11-06T12:30:00Z","task":"t"}"#,
        "\n",
        r#"{"slug":"c","state":"done","status":"ok","cost_usd":"4","finished":"2026-11-04T12:00:00Z","task":"t"}"#,
        "\n",
        r#"{"slug":"d","state":"done","status":"ok","cost_usd":"8","task":"t"}"#,
        "\n",
        r#"{"slug":"e","state":"running","cost_usd":"16","task":"t"}"#,
        "\n",
    ));
    let days = done_days(&items);
    assert_eq!(
        days.len(),
        2,
        "no finished stamp, no day; a running item is no day's"
    );
    let d = &days[&day_of("2026-11-06T12:00:00Z").unwrap()];
    assert_eq!((d.done, d.failed, d.cost), (2, 1, 3.0));
    assert_eq!(day_of("not a time"), None);
    assert_eq!(day_label(&days_ago(0)), "Today");
    assert_eq!(day_label(&days_ago(1)), "Yesterday");
    assert_eq!(day_label("2026-11-04"), "Wed 4 Nov");
}

#[test]
fn bump_steps_along_the_scale_and_stops_at_its_ends() {
    let mut i = Item {
        priority: "high".into(),
        ..Item::default()
    };
    assert_eq!(i.bumped(true), Some("urgent"));
    assert_eq!(i.bumped(false), Some("normal"));
    i.priority = "normal".into();
    assert_eq!(i.bumped(true), Some("high"));
    assert_eq!(i.bumped(false), Some("low"));
    i.priority = "urgent".into();
    assert_eq!(i.bumped(true), None);
    i.priority = "low".into();
    assert_eq!(i.bumped(false), None);
    // NEGATIVE CONTROL: a word agent-queue does not take (the retired medium) does not step.
    i.priority = "medium".into();
    assert_eq!(i.bumped(true), None);
    i.priority = "asap".into();
    assert_eq!(i.bumped(true), None);
}
