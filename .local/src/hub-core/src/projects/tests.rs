#[test]
fn queueable_projects_are_the_unique_map_values() {
    let map = r#"{"paths":{"/a":"dotfiles","/b":"notes-cockpit","/c":"dotfiles","/d":"-x"},"trackers":{}}"#;
    let reg = project_map::Registry::parse(map).unwrap();
    assert_eq!(
        queueable(&reg, "personal", &[]),
        ["dotfiles", "notes-cockpit"]
    );
}

#[test]
fn a_work_repo_is_queueable_only_on_its_work_machine() {
    let map = r#"{"clients":{"acme":{"profile":"acmework"}},
            "paths":{"/a":"dotfiles","/w":"acme-platform"},
            "trackers":{"acme-platform":{"client":"acme"}}}"#;
    let reg = project_map::Registry::parse(map).unwrap();
    assert_eq!(queueable(&reg, "personal", &[]), ["dotfiles"]);
    assert_eq!(
        queueable(&reg, "acmework", &[]),
        ["acme-platform", "dotfiles"]
    );
}

#[test]
fn a_draft_project_is_not_queueable_unless_another_profile_has_it_past_draft() {
    let card = |profile: &str, name: &str, stage: &str| Card {
        profile: profile.into(),
        project: name.into(),
        stage: stage.into(),
        ..Default::default()
    };
    let cards = [
        card("home", "dotfiles", "prod"),
        card("home", "sketch", "draft"),
        card("home", "twin", "draft"),
        card("work", "twin", "alpha"),
    ];
    let drafts = draft_names(&cards);
    assert_eq!(drafts, ["sketch"]);
    let map = r#"{"paths":{"/a":"dotfiles","/b":"sketch","/c":"twin"},"trackers":{}}"#;
    let reg = project_map::Registry::parse(map).unwrap();
    assert_eq!(queueable(&reg, "personal", &drafts), ["dotfiles", "twin"]);
}

use super::*;
use crate::tasks::{Project, Row};
use serde_json::json;

#[test]
fn a_status_note_is_a_headline_over_its_labelled_lines_in_the_written_order() {
    let stats: Stats = serde_json::from_value(json!({
            "name": "demo",
            "status": "Waves are landing.",
            "status_parts": {"done": "AI skins (#412).", "doing": "", "next": "morality meter.", "needs": "nothing."},
        }))
        .unwrap();
    let s = Status::of(&stats.status, &stats.status_parts);
    assert_eq!(s.headline.as_ref().unwrap().text(), "Waves are landing.");
    let rows: Vec<(&str, &str)> = s
        .rows
        .iter()
        .map(|f| (f.label.text(), f.value.text()))
        .collect();
    // A label with no words is no row.
    assert_eq!(
        rows,
        [
            ("Done", "AI skins (#412)."),
            ("Next", "morality meter."),
            ("Needs you", "nothing.")
        ]
    );
    // No headline and no lines is no note: a project the writer never reached.
    let none = Status::of("", &StatusParts::default());
    assert!(none.is_empty());
    let mut card = Card::default();
    assert_eq!(note_says(&card), "none");
    // A note of labelled lines alone still is one, and a search finds the words in it.
    card.status = Status::of("", &stats.status_parts);
    assert!(!card.status.is_empty());
    assert!(crate::table::Row::text(&card).contains("morality meter"));
    // The roles ride in the JSON both surfaces draw: a chip for each label, a note for the headline.
    let walk = serde_json::to_value(&s).unwrap();
    assert_eq!(walk["rows"][0]["label"]["role"], "chip");
    assert_eq!(walk["headline"]["role"], "note");
}

#[test]
fn the_note_folds_to_one_labelled_line_and_none_says_none() {
    let stats: Stats = serde_json::from_value(json!({
        "status": "Waves are landing.",
        "status_date": "2026-11-05",
        "status_parts": {"done": "AI skins (#412).", "needs": "nothing."},
    }))
    .unwrap();
    let mut card = Card {
        status: Status::of(&stats.status, &stats.status_parts),
        status_date: stats.status_date.clone(),
        ..Default::default()
    };
    let line = note_line(&card, 80);
    // One line: the head, then the headline, and none of the labelled lines.
    assert_eq!(
        line,
        "Agent note (model-written, 2026-11-05)  Waves are landing."
    );
    assert!(!line.contains("Done") && !line.contains("Needs you") && !line.contains('\n'));
    // The headline gives way to the width; a width with no room for it keeps the head.
    assert_eq!(
        note_line(&card, 50),
        "Agent note (model-written, 2026-11-05)  Waves a..."
    );
    assert_eq!(
        note_line(&card, 20),
        "Agent note (model-written, 2026-11-05)"
    );
    // Labelled lines alone fold to the head.
    card.status = Status::of("", &stats.status_parts);
    assert_eq!(
        note_line(&card, 80),
        "Agent note (model-written, 2026-11-05)"
    );
    // No note: the negative control.
    card.status = Status::default();
    assert_eq!(note_line(&card, 80), "Agent note none");
}

#[test]
fn a_search_reads_the_whole_goal_past_its_cut() {
    use crate::table::Row as _;
    let card = Card {
        project: "trader".into(),
        goal: Shown::note(&format!("{}zebra", "word ".repeat(80))),
        ..Default::default()
    };
    assert_ne!(card.goal.text(), card.goal.full(), "the goal is cut");
    assert!(card.text().contains("zebra"));
}

#[test]
fn an_unlinked_line_keeps_a_commit_type_project_and_cleans_its_title_once() {
    let line = |p, t| unlinked(p, Shown::title(t).full()).text().to_string();
    assert_eq!(line("docs", "fix(book): /book Do d"), "docs: /book Do d");
}

#[test]
fn the_list_sorts_filters_and_searches_on_the_one_view() {
    use crate::table::View;
    let card = |name: &str, stage: &str, prio: &str, version: &str, closed: u32| Card {
        profile: "personal".into(),
        project: name.into(),
        stage: stage.into(),
        prio: prio.into(),
        version: Some(version.into()),
        goal: Shown::note(&format!("{name} goal")),
        progress: Progress {
            closed_28d: closed,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut cards = vec![
        card("low", "alpha", "low", "v0.10.0", 10),
        card("normal", "beta", "", "v0.9.0", 2),
        card("focus", "alpha", "focus", "v0.2.0", 0),
        Card {
            project: "bare".into(),
            ..Default::default()
        },
    ];
    cards[1].waiting = 1;
    cards[2].running = vec![Running {
        slug: "s1".into(),
        title: Shown::name("wire it"),
        project: "focus".into(),
        started: None,
        target: None,
        phases: None,
        ..Default::default()
    }];
    let names = |q: &str, s: &str, sort: &str, dir: &str| -> Vec<String> {
        View::new::<Card>(q, s, sort, dir)
            .apply(&cards)
            .iter()
            .map(|c| c.project.clone())
            .collect()
    };
    assert_eq!(cards[0].pace(), 2.5, "28-day closes over 4 weeks");
    assert_eq!(card("", "", "", "", 1).pace(), 0.3, "a tie rounds up, once");
    assert_eq!(
        names("pace:0.5", "", "", ""),
        ["normal"],
        "the figure shown"
    );
    assert_eq!(names("", "", "", ""), ["low", "normal", "focus", "bare"]);
    assert_eq!(names("", "in flight", "", ""), ["normal", "focus"]);
    assert_eq!(names("", "waiting", "", ""), ["normal"]);
    assert_eq!(names("stage:alpha", "", "", ""), ["low", "focus"]);
    assert_eq!(names("-stage:alpha normal", "", "", ""), ["normal"]);
    assert_eq!(
        names("", "", "prio", ""),
        ["focus", "normal", "bare", "low"],
        "focus outranks no focus; a retired ladder word (low) has no rank and sorts last"
    );
    assert_eq!(
        names("stage:alpha", "", "version", ""),
        ["low", "focus"],
        "v0.10.0 is newer than v0.2.0"
    );
    assert_eq!(names("", "", "pace", "")[0], "low");
}

#[test]
fn the_list_opens_without_drafts_and_shows_them_one_chip_away() {
    use crate::table::View;
    let card = |name: &str, stage: &str, waiting: usize| Card {
        project: name.into(),
        stage: stage.into(),
        waiting,
        ..Default::default()
    };
    let with_draft = [
        card("normal", "beta", 1),
        card("bare", "", 0),
        card("sketch", "draft", 1),
    ];
    let chip = |s: &str| -> Vec<String> {
        View::new::<Card>("", s, "", "")
            .apply(&with_draft)
            .iter()
            .map(|c| c.project.clone())
            .collect()
    };
    assert_eq!(
        chip(""),
        ["normal", "bare"],
        "the opening chip leaves a draft out"
    );
    assert_eq!(chip("waiting"), ["normal"], "so does every work chip");
    assert_eq!(chip("drafts"), ["sketch"]);
    assert_eq!(chip("all"), ["normal", "bare", "sketch"]);
}

#[test]
fn running_areas_count_by_epic_system_most_first_and_no_epic_last() {
    let run = |area: Option<&str>| Running {
        area: area.map(Into::into),
        ..Default::default()
    };
    let c = Card {
        running: vec![
            run(None),
            run(Some("views")),
            run(Some("dispatch")),
            run(None),
            run(Some("dispatch")),
            run(Some("ci")),
            run(None),
        ],
        ..Default::default()
    };
    // NEGATIVE CONTROL: 3 items under no epic outnumber every system, and still go last.
    let wire = to_json(&Projects {
        cards: vec![c],
        ..Default::default()
    });
    assert_eq!(
        wire["cards"][0]["running_areas"],
        json!([{"area": "dispatch", "n": 2}, {"area": "ci", "n": 1},
                   {"area": "views", "n": 1}, {"area": "no epic", "n": 3}])
    );
    let idle = to_json(&Projects {
        cards: vec![Card::default()],
        ..Default::default()
    });
    assert_eq!(idle["cards"][0]["running_areas"], json!([]));
}

#[test]
fn a_card_sends_its_in_flight_as_a_count_linking_to_its_queue_never_a_table() {
    let run = |slug: &str| Running {
        slug: slug.into(),
        title: Shown::name(&format!("work {slug}")),
        project: "focus".into(),
        row_id: Some("ar-1".into()),
        ..Default::default()
    };
    let mut c = Card {
        project: "focus".into(),
        running: vec![run("b"), run("a")],
        ..Default::default()
    };
    let l = flight_line(&c);
    assert_eq!(l.says, "In flight: 2 running -> Flow (project:focus)");
    assert_eq!(l.n, Some(2));
    assert_eq!(l.href, "#flow?q=project:focus");
    let wire = to_json(&Projects {
        cards: vec![c.clone()],
        ..Default::default()
    });
    assert_eq!(wire["cards"][0]["flight"]["n"], 2);
    assert_eq!(wire["cards"][0]["flight"]["href"], "#flow?q=project:focus");
    assert!(wire["cards"][0].get("running_table").is_none());
    assert_eq!(wire["cards"][0]["running"][0]["slug"], "b");
    c.running.clear();
    let none = to_json(&Projects {
        cards: vec![c],
        ..Default::default()
    });
    assert_eq!(none["cards"][0]["flight"]["n"], 0);
}

#[test]
fn each_card_carries_the_summary_the_tui_prints() {
    let c = Card {
        project: "demo".into(),
        version: Some("v0.1.0".into()),
        progress: Progress {
            open: 1,
            done: 1,
            open_weight: 3,
            done_weight: 1,
            ..Default::default()
        },
        window: Some(Window {
            due: Some("2026-11-22".into()),
            committed: 4,
            delivered: 1,
            open: 3,
            days_left: Some(4),
            ..Default::default()
        }),
        ..Default::default()
    };
    let v = to_json(&Projects {
        cards: vec![c.clone()],
        ..Default::default()
    });
    assert_eq!(v["cards"][0]["summary"], summary(&c));
    assert!(v["cards"][0]["summary"]
        .as_str()
        .unwrap()
        .starts_with("v0.1.0 window 1/4 rows, due 11-22 (4 days left)"));
    assert_eq!(v["cards"][0]["window_says"], "1/4 due 11-22");
    assert_eq!(
        v["cards"][0]["window_share"], 25,
        "the bar fill surfaces draw, counted once here"
    );
    assert_eq!(v["cards"][0]["window"]["committed"], 4);
    // NEGATIVE CONTROL: a window recorded at a cut runs no sprint.
    assert_eq!(v["cards"][0]["sprint_says"], Value::Null);
    let mut locked = c.clone();
    if let Some(w) = locked.window.as_mut() {
        w.version = "v0.1.0".into();
        w.locked = Some("2026-11-19T18:05".into());
    }
    assert_eq!(
        sprint_says(&locked).as_deref(),
        Some("v0.1.0 1/4 due 11-22, locked 18:05"),
        "a sprint lock reads as a running sprint"
    );
    assert_eq!(v["cards"][0]["in_flight"], false);
    assert_eq!(
        v["cards"][0]["counts"],
        "0 running, 0 waiting, 0 queued; 0 rows #requested, 0 in the inbox"
    );
}

struct Argv(std::cell::RefCell<Vec<String>>);
impl Runner for Argv {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        *self.0.borrow_mut() = argv.to_vec();
        Ok(String::new())
    }
}

#[test]
fn the_prio_key_cycles_and_writes_through_the_cli_only() {
    assert_eq!(next_prio(""), "focus");
    assert_eq!(next_prio("focus"), "normal");
    let r = Argv(Default::default());
    set_prio(&r, "bnb", "shape-city", "focus", None).unwrap();
    assert_eq!(
        *r.0.borrow(),
        [
            "notes",
            "projects",
            "--prio",
            "shape-city",
            "--profile",
            "bnb",
            "--set",
            "focus"
        ]
    );
    // nothing that could read as a flag, and no value outside the vocabulary, reaches argv
    r.0.borrow_mut().clear();
    assert!(set_prio(&r, "bnb", "--all", "focus", None).is_err());
    assert!(set_prio(&r, "bnb", "demo", "urgent", None).is_err());
    // the retired ladder's words are refused: focus is the one project tag left
    assert!(set_prio(&r, "bnb", "demo", "high", None).is_err());
    assert!(set_prio(&r, "bnb", "demo", "low", None).is_err());
    // hours go with a focus only; their range is notes' to refuse
    assert!(set_prio(&r, "bnb", "demo", "normal", Some(2)).is_err());
    assert!(r.0.borrow().is_empty(), "a refused write runs nothing");
    set_prio(&r, "bnb", "demo", "focus", Some(2)).unwrap();
    assert_eq!(r.0.borrow()[8..], ["--hours", "2"]);
}

#[test]
fn the_intake_key_toggles_and_writes_through_the_cli_only() {
    assert_eq!(next_intake(""), "paused");
    assert_eq!(next_intake("open"), "paused");
    assert_eq!(next_intake("paused"), "open");
    let r = Argv(Default::default());
    set_switch(&r, "bnb", "shape-city", "intake", "paused").unwrap();
    assert_eq!(
        *r.0.borrow(),
        [
            "notes",
            "projects",
            "--intake",
            "shape-city",
            "--profile",
            "bnb",
            "--set",
            "paused"
        ]
    );
    r.0.borrow_mut().clear();
    assert!(set_switch(&r, "bnb", "--all", "intake", "paused").is_err());
    assert!(set_switch(&r, "bnb", "demo", "intake", "stopped").is_err());
    assert!(set_switch(&r, "bnb", "demo", "prio", "focus").is_err());
    assert!(r.0.borrow().is_empty(), "a refused write runs nothing");
}

#[test]
fn the_other_switches_take_their_own_words_and_a_share_a_percent() {
    let r = Argv(Default::default());
    for (field, value) in [
        ("inbox", "off"),
        ("dispatch", "on"),
        ("dispatch", "backfill"),
        ("dispatch", "core"),
        ("share", "30"),
        ("share", "none"),
    ] {
        set_switch(&r, "bnb", "demo", field, value).unwrap();
    }
    assert_eq!(r.0.borrow()[2], "--share");
    r.0.borrow_mut().clear();
    for (field, value) in [
        ("inbox", "paused"),
        ("dispatch", "maybe"),
        ("share", "0"),
        ("share", "101"),
        ("share", "-5"),
        ("share", "30.5"),
        ("share", "on"),
    ] {
        assert!(
            set_switch(&r, "bnb", "demo", field, value).is_err(),
            "{field} {value}"
        );
    }
    assert!(r.0.borrow().is_empty(), "a refused write runs nothing");
}

#[test]
fn the_focus_strip_names_each_focus_and_its_end_and_offers_every_project() {
    let card = |name: &str, prio: &str, until: Option<&str>| Card {
        profile: "bnb".into(),
        project: name.into(),
        prio: prio.into(),
        focus_until: until.map(str::to_string),
        ..Default::default()
    };
    let f = focus_json(&[
        card("a", "focus", Some("2026-11-23 18:00 -0800")),
        card("b", "high", None),
    ]);
    assert_eq!(f["on"][0]["until"], "11-23 18:00");
    assert!(
        f["says"]
            .as_str()
            .unwrap()
            .starts_with("On focus: a until 11-23 18:00."),
        "{f}"
    );
    // A project on focus stays in the picker, so its end can be set again.
    assert_eq!(f["all"].as_array().unwrap().len(), 2);
    // NEGATIVE CONTROL: no focus says so, and offers every project.
    let f = focus_json(&[card("b", "high", None)]);
    assert!(f["on"].as_array().unwrap().is_empty());
    assert!(
        f["says"]
            .as_str()
            .unwrap()
            .starts_with("No project is on focus"),
        "{f}"
    );
}

#[test]
fn a_card_carries_the_sheet_prio() {
    let s: Vec<Stats> = serde_json::from_value(
        json!([{"profile": "bnb", "name": "a", "prio": "focus"}, {"profile": "bnb", "name": "b"}]),
    )
    .unwrap();
    let p = build(&s, None, &json!({}), None, chrono::Utc::now());
    let prio = |n: &str| {
        p.cards
            .iter()
            .find(|c| c.project == n)
            .unwrap()
            .prio
            .clone()
    };
    assert_eq!(prio("a"), "focus");
    assert_eq!(prio("b"), "");
}

fn prog(open_w: u32, done_w: u32, closed_28: u32) -> Progress {
    Progress {
        open: open_w,
        done: done_w,
        open_weight: open_w,
        done_weight: done_w,
        closed_28d: closed_28,
        closed_weight_28d: closed_28,
        ..Progress::default()
    }
}

#[test]
fn the_card_scores_its_window_and_never_the_backlog() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 19).unwrap();
    let window = |due: Option<&str>, delivered, interrupted| Window {
        version: "v0.5.3".into(),
        opened: "2026-11-18".into(),
        due: due.map(String::from),
        committed: 84,
        delivered,
        open: 84 - delivered,
        interrupted,
        ..Window::default()
    };
    let stats = |w: Option<Window>| Stats {
        project: "ucp".into(),
        version: Some("v0.5.3".into()),
        progress: prog(990, 30, 12),
        window: w,
        ..Stats::default()
    };
    // NEGATIVE CONTROL: 990 open and 30 done read 2% as a backlog percent; with no snapshot
    // the card says `no window`, and no percent is anywhere in its JSON.
    let c = Card::from_stats(&stats(None), today);
    assert_eq!(
        (window_short(&c), window_words(&c)),
        ("no window".into(), "no window".into())
    );
    assert_eq!(window_share(&c), None);
    assert_eq!(
        (window_cell(&c), due_cell(&c)),
        ("no window".into(), "-".into())
    );
    let j = to_json(&Projects {
        cards: vec![c],
        ..Projects::default()
    });
    let text = j.to_string();
    assert!(
        !text.contains("percent") && !text.contains("eta_days") && !text.contains("2%"),
        "{text}"
    );
    assert_eq!(j["cards"][0]["window"], Value::Null);

    let c = Card::from_stats(&stats(Some(window(Some("2026-11-22"), 21, 0))), today);
    assert_eq!(c.window.as_ref().unwrap().days_left, Some(3));
    assert_eq!(window_short(&c), "21/84 due 11-22");
    assert_eq!(window_words(&c), "21/84 rows, due 11-22 (3 days left)");
    assert_eq!(window_share(&c), Some(25));
    assert_eq!(
        (window_cell(&c), due_cell(&c)),
        ("21/84".into(), "3d".into())
    );
    let c = Card::from_stats(&stats(Some(window(Some("2026-11-19"), 84, 1))), today);
    assert_eq!(
        window_words(&c),
        "84/84 rows, due 11-19 (due today), 1 interrupt"
    );
    let c = Card::from_stats(&stats(Some(window(Some("2026-11-16"), 0, 2))), today);
    assert_eq!(
        window_words(&c),
        "0/84 rows, due 11-16 (3 days over), 2 interrupts"
    );
    assert_eq!(due_cell(&c), "3d over");
    let c = Card::from_stats(&stats(Some(window(None, 0, 0))), today);
    assert_eq!(
        (window_short(&c), window_words(&c)),
        ("0/84".into(), "0/84 rows, no due day".into())
    );
    assert_eq!(c.window.as_ref().unwrap().days_left, None);
}

const STATE_DAY: (i32, u32, u32) = (2026, 11, 19);

fn state_today() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(STATE_DAY.0, STATE_DAY.1, STATE_DAY.2).unwrap()
}

/// A v0.2.0 window of 20 rows opened 11-10, due `due`, with `open` still open.
fn state_window(due: &str, open: u32) -> Window {
    Window {
        version: "v0.2.0".into(),
        opened: "2026-11-10".into(),
        due: Some(due.into()),
        committed: 20,
        delivered: 20 - open,
        open,
        open_weight: open,
        ..Window::default()
    }
}

/// A card on `state_today()` with 990 open and 30 done, `closed_28` closes in the last 28
/// days and its newest close on `last`.
fn state_card(stage: &str, w: Option<Window>, closed_28: u32, last: Option<&str>) -> Card {
    let mut progress = prog(990, 30, closed_28);
    progress.last_closed = last.map(String::from);
    Card::from_stats(
        &Stats {
            project: "game".into(),
            stage: stage.into(),
            version: Some("v0.2.0".into()),
            progress,
            window: w,
            idle_days: 28,
            ..Stats::default()
        },
        state_today(),
    )
}

const TEN_DAYS_AGO: Option<&str> = Some("2026-11-09");

fn with_target(c: &Card, target_on: &str, on_time: &'static str) -> Card {
    let mut c = c.clone();
    c.on_time = Some(OnTime {
        target_on: target_on.into(),
        state: on_time.into(),
        ..OnTime::default()
    });
    c
}

#[test]
fn each_state_row_matches_first_and_the_backlog_never_sets_one() {
    let today = state_today();
    let late = state_card(
        "alpha",
        Some(state_window("2026-11-18", 4)),
        280,
        TEN_DAYS_AGO,
    );
    // 28 weight closed in 28 days closes 3 in the 3 days left: 4 open is at risk, 3 is not.
    let short = state_card(
        "alpha",
        Some(state_window("2026-11-22", 4)),
        28,
        TEN_DAYS_AGO,
    );
    let on_track = state_card(
        "alpha",
        Some(state_window("2026-11-22", 3)),
        28,
        TEN_DAYS_AGO,
    );
    let target_past = with_target(&on_track, "2026-11-18", "on track");
    let never = with_target(&on_track, "2026-12-01", NEVER);
    let no_window = state_card("alpha", None, 0, TEN_DAYS_AGO);
    let mut waiting = state_card("draft", None, 0, None);
    waiting.waiting = 1;
    let idle = state_card("alpha", None, 0, Some("2026-10-22"));
    let parked = state_card("draft", None, 0, None);
    let got: Vec<&str> = [
        &late,
        &target_past,
        &short,
        &never,
        &on_track,
        &no_window,
        &waiting,
        &idle,
        &parked,
    ]
    .iter()
    .map(|c| state(c, today))
    .collect();
    assert_eq!(
        got,
        [LATE, LATE, AT_RISK, AT_RISK, ON_TRACK, FLOW, FLOW, IDLE, PARKED],
        "the last close 28 days back is idle; a waiting item is in flight"
    );
    let mut zero = idle.clone();
    zero.idle_days = 0;
    assert_eq!(
        state(&zero, today),
        IDLE,
        "idle_days 0 reads every quiet project idle"
    );
    // The rate is net of filings: 14 of the 28 refilled closes 1 in 3 days, short of 3.
    let mut filing = on_track.clone();
    filing.progress.filed_weight_28d = 14;
    assert_eq!(state(&filing, today), AT_RISK, "filings slow the rate");
    filing.progress.filed_weight_28d = 28;
    assert_eq!(
        state(&filing, today),
        AT_RISK,
        "filing as fast as closing closes none"
    );
    // It is weight against weight: one open row of 8 points outweighs the 3 that 3 days close.
    let mut heavy = state_card(
        "alpha",
        Some(state_window("2026-11-22", 1)),
        28,
        TEN_DAYS_AGO,
    );
    assert_eq!(
        state(&heavy, today),
        ON_TRACK,
        "NEGATIVE CONTROL: one unsized row fits"
    );
    heavy.window.as_mut().unwrap().open_weight = 8;
    assert_eq!(state(&heavy, today), AT_RISK, "an 8-point row does not");
    // A notes that sends no open_weight still reads at risk: each open row weighs at least 1.
    let mut unweighed = short.clone();
    unweighed.window.as_mut().unwrap().open_weight = 0;
    assert_eq!(
        state(&unweighed, today),
        AT_RISK,
        "the row count floors the weight"
    );
    assert_eq!(state_level(PARKED), None, "parked draws grey");
    assert_eq!(state_level(FLOW), None, "flow is no warning");
    let short = Card {
        state: AT_RISK.into(),
        ..short
    };
    assert_eq!(state_says(&short), "at risk, 16/20 due 11-22");
    // A target past with no window keeps the cause; a flowing card says its state alone.
    let late = Card {
        state: LATE.into(),
        window: None,
        ..short
    };
    assert_eq!(state_says(&late), "late, no window");
}

#[test]
fn a_delivered_window_is_not_late() {
    let today = state_today();
    let delivered = state_card(
        "alpha",
        Some(state_window("2026-11-18", 0)),
        0,
        TEN_DAYS_AGO,
    );
    assert_eq!(
        state(&delivered, today),
        ON_TRACK,
        "every row delivered past the due day waits on the cut"
    );
    let delivered = with_target(&delivered, "2026-11-18", "on track");
    assert_eq!(
        state(&delivered, today),
        ON_TRACK,
        "and past the target day"
    );
}

#[test]
fn an_unread_queue_states_no_card() {
    // An active project is never called idle on a guess.
    let s = Stats {
        project: "game".into(),
        stage: "alpha".into(),
        idle_days: 28,
        ..Stats::default()
    };
    let at = chrono::Utc::now();
    let state_with = |q: Option<&Queue>| {
        build(std::slice::from_ref(&s), None, &Value::Null, q, at).cards[0]
            .state
            .clone()
    };
    assert_eq!(state_with(None), "");
    let broken = Queue {
        errors: vec![Shown::note("agent-queue: not found")],
        ..Queue::default()
    };
    assert_eq!(state_with(Some(&broken)), "");
    assert_eq!(
        state_with(Some(&Queue::default())),
        IDLE,
        "NEGATIVE CONTROL: a read empty queue states the card"
    );
}

#[test]
fn the_backlog_sets_no_state_and_a_flowing_card_says_flow_alone() {
    // NEGATIVE CONTROL: 990 open and 30 done set no state of their own; the card with no
    // window that closed lately is `flow`, uncoloured, its JSON carries no percent, and its
    // window cell still says `no window`.
    let no_window = state_card("alpha", None, 0, TEN_DAYS_AGO);
    let j = to_json(&Projects {
        cards: vec![Card {
            state: state(&no_window, state_today()).into(),
            ..no_window
        }],
        ..Projects::default()
    });
    assert_eq!(
        (
            &j["cards"][0]["state"],
            &j["cards"][0]["state_level"],
            &j["cards"][0]["state_says"]
        ),
        (&json!("flow"), &Value::Null, &json!("flow")),
        "`flow` is said alone, in no hue"
    );
    assert_eq!(j["cards"][0]["window_cell"], "no window");
    assert!(!j.to_string().contains("percent"), "{j}");
}

#[test]
fn state_words_are_the_stages_md_table() {
    let doc = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../docs/stages.md"));
    let section = doc
        .split("\n## ")
        .find(|s| s.starts_with("Project state"))
        .expect("stages.md has a Project state section");
    let words: Vec<&str> = section
        .lines()
        .filter_map(|l| l.strip_prefix("| `")?.split('`').next())
        .collect();
    assert_eq!(
        words, STATES,
        "the table's states, in the order state() tries them"
    );
}

#[test]
fn stats_parse_the_window_notes_emits() {
    let s: Vec<Stats> = serde_json::from_value(json!([{
            "name": "trader",
            "window": {"version": "v0.1.3", "opened": "2026-11-18", "due": "2026-11-22",
                       "committed": 105, "delivered": 2, "open": 103, "open_weight": 160,
                       "dropped": 0, "interrupted": 1},
            "last_window": {"version": "v0.1.2", "line": "delivered 3 of 4"}
        }, {"name": "bare", "window": null, "last_window": null}]))
    .unwrap();
    let w = s[0].window.as_ref().unwrap();
    assert_eq!(
        (
            w.committed,
            w.delivered,
            w.open,
            w.open_weight,
            w.interrupted
        ),
        (105, 2, 103, 160, 1)
    );
    assert_eq!(w.days_left, None, "the card dates it, notes does not");
    assert_eq!(s[0].last_window.as_ref().unwrap().line, "delivered 3 of 4");
    assert_eq!(
        (s[1].window.clone(), s[1].last_window.clone()),
        (None, None)
    );
}

fn st(name: &str, closed_7d: u32) -> Stats {
    Stats {
        profile: "personal".into(),
        project: name.into(),
        version: Some("v0.0.1".into()),
        progress: Progress {
            closed_7d,
            ..prog(4, 4, 4)
        },
        ..Stats::default()
    }
}

fn item(slug: &str, state: State, project: &str, row: Option<&str>) -> Item {
    Item {
        slug: slug.into(),
        state,
        project: project.into(),
        item_text: format!("Do {slug}."),
        row_id: row.map(String::from),
        ..Default::default()
    }
}

#[test]
fn queue_items_join_by_ledger_row_or_shared_name_and_the_rest_are_unlinked() {
    let stats = [
        st("agent-runtime", 1),
        st("notes-cockpit", 9),
        st("trader", 0),
    ];
    let q = Queue {
        items: vec![
            item("a", State::Running, "dotfiles", Some("agent-runtime:ar-1")),
            item("b", State::Running, "trader", None),
            Item {
                tags: "ask:a1".into(),
                ..item("c", State::Queued, "freqtrade", Some("trader:tr-2"))
            },
            item("d", State::Queued, "dotfiles", None),
            item("f", State::Queued, "freqtrade", None),
            item("e", State::Done, "trader", None),
        ],
        ..Queue::default()
    };
    let feed = Feed {
        projects: vec![Project {
            profile: "personal".into(),
            project: "trader".into(),
            inbox: 2,
            agent_open: 75,
            epic_open: 3,
            epic_backlog: 9,
            tiers: Some("Today 75 | Release epics 3 | Epic backlog 9".into()),
            ..Project::default()
        }],
        rows: vec![Row {
            profile: "personal".into(),
            project: Some("trader".into()),
            requested: true,
            ..Row::default()
        }],
        totals: Some(crate::tasks::Totals {
            open: 80,
            agent: 75,
            ..Default::default()
        }),
        ..Feed::default()
    };
    let p = build(
        &stats,
        Some(&feed),
        &json!({}),
        Some(&q),
        chrono::Utc::now(),
    );
    let names: Vec<&str> = p.cards.iter().map(|c| c.project.as_str()).collect();
    // trader runs one and waits one; agent-runtime runs one; notes-cockpit closed most.
    assert_eq!(names, ["trader", "agent-runtime", "notes-cockpit"]);
    let trader = &p.cards[0];
    assert_eq!(
        (trader.running.len(), trader.waiting, trader.queued),
        (1, 1, 0)
    );
    assert_eq!((trader.inbox, trader.requested), (2, 1));
    // The agent board and feature epic counts in the CLI's words, which every surface uses; the
    // strip's Board is the agent board (totals.agent, the Today count), never every lane's open.
    assert!(counts(trader).ends_with("; Today 75 | Release epics 3 | Epic backlog 9"));
    assert_eq!(trader.agent_tiers.as_ref().map(|t| t.board), Some(75));
    assert_eq!(p.board_open, Some(75));
    assert!(
        !counts(&p.cards[2]).contains("Today"),
        "no feed project, no tiers"
    );
    assert_eq!(p.cards[1].running[0].slug, "a");
    assert_eq!(
        p.unlinked,
        ["dotfiles: Do d", "freqtrade: Do f"],
        "no row and no lab of that name: unlinked, never guessed from the repo"
    );
    assert!(p.cards[0].in_flight() && !p.cards[2].in_flight());
}

#[test]
fn a_card_counts_its_board_slice_and_its_queue_slice() {
    use chrono::TimeZone;
    let now = chrono::Utc.with_ymd_and_hms(2026, 11, 7, 20, 0, 0).unwrap();
    let ago = |h: i64| (now - chrono::Duration::hours(h)).to_rfc3339();
    // Queued 50h ago, released from its hold 30h ago: it has been ready 30h.
    let mut ready_old = item("r1", State::Queued, "trader", None);
    ready_old.filed = Some(ago(50));
    ready_old.ready = Some(ago(30));
    let mut ready_new = item("r2", State::Queued, "trader", None);
    ready_new.filed = Some(ago(2));
    let mut today = item("t", State::Done, "trader", None);
    // An older minute stamp, no seconds and no zone, still reads as UTC.
    today.finished = Some(
        (now - chrono::Duration::minutes(30))
            .format("%Y-%m-%dT%H:%M")
            .to_string(),
    );
    today.status = Some("ok".into());
    today.merged = Some("abc123".into());
    today.result = Some("landed".into());
    // Closed today too: a check (ok, no merge) and a failed run with a merge, which counts
    // in neither.
    let mut check = item("k", State::Done, "trader", None);
    (check.finished, check.status) = (Some(ago(0)), Some("ok".into()));
    let mut failed = item("f", State::Done, "trader", None);
    (failed.finished, failed.status) = (Some(ago(0)), Some("failed".into()));
    failed.merged = Some("def456".into());
    failed.result = Some("failed".into());
    let mut before = item("y", State::Done, "trader", None);
    before.finished = Some(ago(48));
    let q = Queue {
        items: vec![ready_old, ready_new, today, check, failed, before],
        ..Queue::default()
    };
    let row = |state: &str, priority: &str| Row {
        profile: "personal".into(),
        project: Some("trader".into()),
        state: state.into(),
        priority: priority.into(),
        ..Row::default()
    };
    let feed = Feed {
        rows: vec![
            row("open", "high"),
            row("doing", "urgent"),
            row("doing", "low"),
            row("open", ""),
            row("done", "high"),
            Row {
                version: Some("v0.1.0".into()),
                ..row("doing", "high")
            },
        ],
        ..Feed::default()
    };
    let p = build(&[st("trader", 3)], Some(&feed), &json!({}), Some(&q), now);
    let c = &p.cards[0];
    assert_eq!(
        (c.doing, c.hot),
        (2, 2),
        "a done or later-release row counts neither"
    );
    assert_eq!(
        (c.queued, c.today),
        (
            2,
            crate::queue::DoneToday {
                shipped: 1,
                checks: 1
            }
        )
    );
    assert_eq!(
        c.oldest_ready_min,
        Some(30 * 60),
        "ready since its release, not since it was queued"
    );
    assert_eq!(wait_word(c.oldest_ready_min), "30h");
    assert_eq!(wait_word(None), "-");
    let j = to_json(&p);
    assert_eq!(j["cards"][0]["oldest"], "30h");
    assert!(j["cards"][0].get("held").is_none(), "no held count");
}

#[test]
fn the_summary_line_says_the_window_or_that_there_is_none() {
    let mut c = Card {
        version: Some("v0.0.1".into()),
        progress: prog(276, 314, 239),
        ..Card::default()
    };
    c.progress.closed_7d = 103;
    assert_eq!(
        summary(&c),
        "v0.0.1 no window, closed 103 in 7d, 239 in 28d; no target"
    );
    c.last_window = Some(LastWindow {
        version: "v0.0.0".into(),
        line: Shown::note("delivered 3 of 4"),
    });
    assert_eq!(
        summary(&c),
        "v0.0.1 no window (last v0.0.0: delivered 3 of 4), closed 103 in 7d, 239 in 28d; \
             no target"
    );
    c.window = Some(Window {
        due: Some("2026-11-22".into()),
        committed: 84,
        delivered: 1,
        days_left: Some(1),
        ..Window::default()
    });
    assert_eq!(
        summary(&c),
        "v0.0.1 window 1/84 rows, due 11-22 (1 day left), closed 103 in 7d, 239 in 28d; \
             no target"
    );
}

#[test]
fn the_summary_line_is_cut_at_the_sub_cap() {
    let c = Card {
        version: Some("v0.0.1".into()),
        last_window: Some(LastWindow {
            version: "v0.0.0".into(),
            line: Shown::note("delivered 3 of 4 rows and the rest moved to the next window by hand after the review of the cut"),
        }),
        progress: prog(276, 314, 239),
        ..Card::default()
    };
    let cap = crate::display::Role::Sub.caps().chars;
    let s = summary(&c);
    assert!(s.chars().count() <= cap, "{} chars: {s}", s.chars().count());
    assert!(s.contains("(last v0.0.0: delivered 3 of 4 rows"), "{s}");
    assert!(s.contains("..."), "{s}");
    assert!(
        s.ends_with("; no target"),
        "the verdict survives the cut: {s}"
    );
    assert_eq!(
        to_json(&Projects {
            cards: vec![c],
            ..Projects::default()
        })["cards"][0]["summary"],
        s
    );
}

#[test]
fn the_version_eta_nets_out_scope_growth() {
    // 276 open, 239 closed and 99 filed in 28 days: 140 net, so 55.2 days, rounded up.
    assert_eq!(net_eta(276, 239, 99), Some(56));
    // NEGATIVE CONTROL: the close rate alone says 33 days.
    assert_eq!(net_eta(276, 239, 0), Some(33));
    // Filing as fast as it closes, or faster (dodginballs files 2x), never closes.
    for filed in [239, 478] {
        assert_eq!(net_eta(276, 239, filed), None, "filed {filed}");
    }
    assert_eq!(
        net_eta(0, 239, 478),
        Some(0),
        "nothing open is done, whatever is filed"
    );
}

fn targeted(on: &str, open: u32, closed: u32, filed: u32) -> Stats {
    Stats {
        target_version: Some("v0.3.0".into()),
        target_on: Some(on.into()),
        target_work: Some(TargetWork {
            open_weight: open,
            closed_weight_28d: closed,
            filed_weight_28d: filed,
        }),
        ..Stats::default()
    }
}

#[test]
fn a_target_reads_on_track_late_never_or_no_target() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let card = |s: &Stats| Card::from_stats(s, today);
    // 28 open at 28 net per 28 days: 28 days, so 12-16.
    let on = card(&targeted("2026-12-16", 28, 40, 12));
    assert_eq!(on.on_time.as_ref().unwrap().state, "on track");
    assert_eq!(
        on_time_words(&on),
        "target v0.3.0 by 12-16: on track (ETA ~12-16)"
    );
    let late = card(&targeted("2026-12-07", 28, 40, 12));
    assert_eq!(
        (
            &*late.on_time.as_ref().unwrap().state,
            late.on_time.as_ref().unwrap().late_days
        ),
        ("late", 9)
    );
    assert_eq!(
        on_time_words(&late),
        "target v0.3.0 by 12-07: late 9 days (ETA ~12-16)"
    );
    let never = card(&targeted("2026-12-16", 28, 20, 40));
    assert_eq!(never.on_time.as_ref().unwrap().state, NEVER);
    assert_eq!(
        on_time_words(&never),
        "target v0.3.0 by 12-16: never at this rate"
    );
    // A promise already past with nothing open is late by the days since: it was not cut.
    let past = card(&targeted("2026-11-15", 0, 0, 0));
    assert_eq!(
        on_time_words(&past),
        "target v0.3.0 by 11-15: late 3 days (ETA ~11-18)"
    );
    // NEGATIVE CONTROL: no target, no verdict; an older notes with no target_work is
    // unread, never a guessed on track.
    assert_eq!(card(&Stats::default()).on_time, None);
    assert_eq!(on_time_words(&card(&Stats::default())), "no target");
    let old = Stats {
        target_work: None,
        ..targeted("2026-12-16", 0, 0, 0)
    };
    assert_eq!(card(&old).on_time.unwrap().state, "unread");
    let j = to_json(&Projects {
        cards: vec![late],
        ..Projects::default()
    });
    assert_eq!(j["cards"][0]["on_time"]["state"], "late");
    assert_eq!(j["cards"][0]["on_time"]["late_days"], 9);
}

#[test]
fn room_is_what_the_net_rate_closes_by_the_target_less_the_work_aimed_at_it() {
    let today = chrono::NaiveDate::from_ymd_opt(2026, 11, 18).unwrap();
    let room = |s: &Stats| Card::from_stats(s, today).on_time.unwrap().room_weight;
    // 28 net per 28 days for 28 days closes 28; 10 is aimed already, so 18 fits.
    assert_eq!(room(&targeted("2026-12-16", 10, 40, 12)), Some(18));
    // Rounded down: 27 days at 30 net per 28 close 28 (28.9).
    assert_eq!(room(&targeted("2026-12-15", 0, 42, 12)), Some(28));
    // The aimed work alone overruns the target: negative, so nothing more fits.
    assert_eq!(room(&targeted("2026-12-07", 28, 40, 12)), Some(-9));
    // A target already past closes nothing more.
    assert_eq!(room(&targeted("2026-11-15", 3, 40, 12)), Some(-3));
    // NEGATIVE CONTROL: filing as fast as closing leaves no room to plan into, even with
    // nothing open, and an unread target has none either.
    assert_eq!(room(&targeted("2026-12-16", 0, 20, 20)), None);
    assert_eq!(room(&targeted("2026-12-16", 28, 20, 40)), None);
    let old = Stats {
        target_work: None,
        ..targeted("2026-12-16", 0, 0, 0)
    };
    assert_eq!(room(&old), None);
    let j = to_json(&Projects {
        cards: vec![Card::from_stats(&targeted("2026-12-16", 10, 40, 12), today)],
        ..Projects::default()
    });
    assert_eq!(j["cards"][0]["on_time"]["room_weight"], 18);
}

#[test]
fn a_version_line_sums_its_feature_epics_and_leaves_standing_ones_out() {
    let e = |id: &str, title: &str, system: &str, version: &str, open: u32, done: u32| EpicRollup {
        id: id.into(),
        title: Shown::title(title),
        system: system.into(),
        version: version.into(),
        open_weight: open,
        done_weight: done,
        ..EpicRollup::default()
    };
    let epics = [
        e("g-1", "pause menu", "ui", "v0.10.0", 8, 2),
        e("g-2", "net code", "net", "v0.3.0", 5, 5),
        e("g-3", "save slots", "save", "v0.3.0", 10, 0),
        // NEGATIVE CONTROL: standing upkeep and an epic spanning releases are in no line.
        e("g-4", "ui to standard", "ui", "v0.3.0", 50, 50),
        e("g-5", "big idea", "core", "", 9, 9),
    ];
    let v = version_epics(&epics);
    let words: Vec<String> = v.iter().map(version_words).collect();
    assert_eq!(
        words,
        [
            "v0.3.0: 2 open epics, 5 of 20 points done",
            "v0.10.0: 1 open epic, 2 of 10 points done"
        ],
        "earliest release first, by number, not by text"
    );
    let j = to_json(&Projects {
        cards: vec![Card {
            versions: v,
            ..Card::default()
        }],
        ..Projects::default()
    });
    assert_eq!(j["cards"][0]["version_lines"][1], words[1]);
}

#[test]
fn net7d_reads_the_boards_flow_signed_amber_only_above_zero_and_a_dash_when_unread() {
    use crate::board_flow::{BoardFlow, Flows};
    use crate::table::{Row, Val};
    let flow = |net: i64| BoardFlow {
        opened: net.max(0),
        done: (-net).max(0),
        dropped: 0,
        net,
    };
    let named = |n: &str| Card {
        project: n.into(),
        ..Card::default()
    };
    let mut p = Projects {
        cards: vec![
            named("grew"),
            named("shrank"),
            named("flat"),
            named("quiet"),
        ],
        ..Projects::default()
    };
    let flows = Flows {
        fleet: Some(flow(30)),
        by_project: [
            ("grew".to_string(), flow(120)),
            ("shrank".into(), flow(-900)),
        ]
        .into_iter()
        .collect(),
    };
    attach_board_flow(&mut p, &flows);
    let cells: Vec<(String, bool)> = p.cards.iter().map(|c| (net_cell(c), c.growing())).collect();
    assert_eq!(
        cells,
        [
            ("+120".to_string(), true),
            ("-900".to_string(), false),
            // A project with no row moving reads 0, which is not growth.
            ("0".to_string(), false),
            ("0".to_string(), false)
        ]
    );
    assert_eq!(p.cards[1].val("net7d"), Val::Num(-900.0));
    assert_eq!(p.board_7d, Some(flow(30)));
    // NEGATIVE CONTROL: with no reading at all every cell is a dash, never a 0.
    attach_board_flow(&mut p, &Flows::default());
    assert!(p.cards.iter().all(|c| net_cell(c) == "-" && !c.growing()));
    assert_eq!(p.cards[0].val("net7d"), Val::None);
    let j = to_json(&Projects {
        cards: vec![Card {
            board_7d: Some(flow(120)),
            ..Card::default()
        }],
        ..Projects::default()
    });
    assert_eq!(
        (
            j["cards"][0]["net7d_cell"].as_str(),
            j["cards"][0]["growing"].as_bool()
        ),
        (Some("+120"), Some(true))
    );
    assert_eq!(j["cards"][0]["board_7d"]["in"], 120);
}

#[test]
fn the_board_splits_into_running_queued_and_waiting_with_epics_apart() {
    let mut p = Projects::default();
    p.set_board(Some(crate::tasks::Totals {
        open: 80,
        agent: 75,
        agent_running: 10,
        agent_queued: 20,
        epic_open: 3,
        epic_backlog: 9,
        human: 5,
        profiles: vec![crate::tasks::ProfileTotal {
            profile: "bnb".into(),
            agent: 75,
            human: 5,
        }],
        ..Default::default()
    }));
    assert_eq!(
        (p.board_open, p.board_running, p.board_queued),
        (Some(75), Some(10), Some(20))
    );
    assert_eq!(
        p.board_human,
        Some(5),
        "the human sheets' rows ride beside the agent board's"
    );
    assert_eq!(p.board_profiles[0].profile, "bnb");
    assert_eq!(
        (p.board_waiting, p.board_epics),
        (Some(45), Some(12)),
        "waiting is what is left of the board, and epics are never in it"
    );
    // A failed feed states no figure, so a surface draws ? and never a 0 that reads as idle.
    p.set_board(None);
    assert_eq!(
        (
            p.board_open,
            p.board_running,
            p.board_queued,
            p.board_waiting,
            p.board_epics
        ),
        (None, None, None, None, None)
    );
    assert_eq!((p.board_human, p.board_profiles.len()), (None, 0));
}

#[test]
fn the_projects_board_count_is_the_chains_board_node_from_one_snapshot() {
    use crate::flow::tests::{pipe, queue, stages};
    use crate::flow::Rail;
    let read = Ok(Some(pipe(0.5)));
    let st = stages();
    let chain = crate::chain::Chain::strip(
        &Rail::build(Some(&queue()), Some(&read), &st, 1_794_000_000),
        &st,
        &queue(),
        1_794_000_000,
    );
    let node = chain
        .nodes
        .iter()
        .find(|n| n.key == "backlog")
        .expect("backlog node");
    let mut p = Projects::default();
    p.set_backlog(read.as_ref().ok().and_then(|o| o.as_ref()));
    let j = serde_json::to_value(&p).unwrap();
    assert_eq!(
        j["board_backlog"].as_u64().map(|n| n.to_string()),
        node.count,
        "the chip's agent count and the chain's Board node are one figure"
    );
    assert_eq!(p.board_backlog, Some(312));
    // The open rows are the board's other number and never the chip's: running and queued rows
    // add to them, so a totals feed that says 616 leaves the Board count at the snapshot's.
    p.set_board(Some(crate::tasks::Totals {
        agent: 616,
        agent_running: 100,
        agent_queued: 138,
        ..Default::default()
    }));
    assert_eq!((p.board_open, p.board_backlog), (Some(616), Some(312)));
    // NEGATIVE CONTROL: an unread snapshot, or one with no backlog step, is no count, never 0.
    p.set_backlog(None);
    assert_eq!(p.board_backlog, None);
}

#[test]
fn a_built_page_reads_back_the_same_so_a_restart_can_load_it() {
    let mut stats: Stats = serde_json::from_value(json!({
        "profile": "personal",
        "name": "trader",
        "version": "v0.2.0",
        "status": "Waves are landing, and the long headline goes on past what a note role holds in one line of the card.",
        "status_parts": {"done": "AI skins (#412).", "doing": "the meter", "next": "", "needs": "nothing."},
        "epics": [{"id": "g-1", "title": "pause menu", "system": "ui", "version": "v0.3.0", "open_weight": 8, "done_weight": 2}],
    }))
    .unwrap();
    stats.window = Some(state_window("2026-11-30", 4));
    stats.target_version = targeted("2026-12-16", 28, 40, 12).target_version;
    stats.target_on = Some("2026-12-16".into());
    stats.target_work = targeted("2026-12-16", 28, 40, 12).target_work;
    let q = Queue {
        items: vec![item("a", State::Running, "trader", Some("trader:tr-1"))],
        ..Queue::default()
    };
    let mut p = build(&[stats], None, &json!({}), Some(&q), chrono::Utc::now());
    let c = &mut p.cards[0];
    assert!(c.window.as_ref().unwrap().days_left.is_some() && c.on_time.is_some());
    assert!(c.status.headline.is_some() && !c.status.rows.is_empty() && !c.versions.is_empty());
    c.dept_tabs = vec!["engineering".into(), "ops".into()];
    c.running[0].phases = Some(crate::boards::Phases {
        done: 2,
        total: 4,
        next: Some(Shown::next("P3 the cut")),
        eta: Some(Shown::note("21:40 p50")),
        eta_epoch: Some(1_794_002_400),
        overdue: None,
    });
    c.board_7d = Some(crate::board_flow::BoardFlow {
        opened: 5,
        done: 3,
        dropped: 1,
        net: 1,
    });
    p.board_profiles = vec![crate::tasks::ProfileTotal {
        profile: "personal".into(),
        agent: 4,
        human: 1,
    }];
    crate::assert_reads_back(&p);
}

/// agent-web keeps the board's `notes projects --stats` read across a restart: a written row
/// loads back whole, its epics' titles and STATUS parts included.
#[test]
fn stats_read_back_whole() {
    let rows: Vec<Stats> = serde_json::from_value(serde_json::json!([{
        "profile": "personal", "name": "db", "stage": "beta", "prio": "focus",
        "share": 40, "focus_until": "2026-12-09 10:00", "version": "v1.2.0", "goal": "ship",
        "progress": {"open": 3, "done": 5, "open_weight": 4, "done_weight": 6, "last_closed": "2026-12-07"},
        "status": "On track", "status_date": "2026-12-07",
        "status_parts": {"done": "AI skins (#412).", "needs": "nothing."},
        "epics": [{"id": "db-1", "title": "feat(data): /book passes the gate", "system": "data",
            "open": 2, "done": 1, "open_weight": 3, "done_weight": 1}],
        "target_version": "v1.3.0", "target_on": "2026-12-20",
        "target_work": {"open_weight": 9, "closed_weight_28d": 4, "filed_weight_28d": 2},
        "window": {"version": "v1.2.0", "opened": "2026-12-01", "committed": 5},
        "last_window": {"version": "v1.1.0", "line": "4 of 5"}, "idle_days": 7
    }]))
    .unwrap();
    crate::assert_reads_back(&rows);
}
