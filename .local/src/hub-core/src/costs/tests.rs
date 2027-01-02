use super::*;

const NOW: i64 = 1_800_000_000;

#[test]
fn the_file_read_sums_the_snapshots_into_tokens_and_names_one_that_does_not_parse() {
    let d = std::env::temp_dir().join(format!("hub-costs-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let paths = Paths {
        calls: d.join("calls.jsonl"),
        tokens: d.clone(),
        notes_state: d.clone(),
        headroom: d.join("headroom.json"),
        fleet_cost: d.join("fleet-cost.json"),
        budget: d.join("budget.json"),
        gateway: d.join("gateway.json"),
        cpu: d.join("cpu.jsonl"),
    };
    std::fs::write(&paths.calls, "").unwrap();
    // Negative control: no snapshot, no tokens and no error.
    let mut c = Costs::default();
    read_files(&mut c, &paths, NOW);
    assert!(c.tokens.is_none() && c.errors.is_empty(), "{:?}", c.errors);
    let doc = r#"{"generated_at":"2027-01-15T00:00:00Z","errors":[],"totals":{"responses":10,"context":1000,"carried_tokens":150},"by_tool":[{"tool":"Bash","calls":4,"chars":100,"carried_tokens":100}]}"#;
    std::fs::write(d.join("2027-01-14.json"), doc).unwrap();
    std::fs::write(d.join("2027-01-15.json"), "not json").unwrap();
    let mut c = Costs::default();
    read_files(&mut c, &paths, NOW);
    let t = c.tokens.as_ref().expect("the good day still counts");
    assert_eq!((t.date.as_str(), t.week.context), ("2027-01-14", 1000));
    assert_eq!(c.snapshots.len(), 1, "one parse, kept for the tool cut");
    assert_eq!(c.errors, ["tokens: 2027-01-15.json does not parse"]);
    crate::assert_reads_back(&c);
    let b = board(
        &c,
        DEFAULT_CUT,
        DEFAULT_WINDOW,
        "",
        "",
        "desc",
        Keys::default(),
        &Default::default(),
    );
    assert!(b.tokens.is_some() && b.errors.len() == 1);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_card_read_runs_no_fleet_bench_and_names_only_the_cards_errors() {
    use std::cell::RefCell;
    struct Spy(RefCell<Vec<String>>);
    impl Runner for Spy {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.borrow_mut().push(argv.join(" "));
            Err("not here".into())
        }
    }
    let d = std::env::temp_dir().join(format!("hub-costs-card-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let paths = Paths {
        calls: d.join("calls.jsonl"),
        tokens: d.clone(),
        notes_state: d.clone(),
        headroom: d.join("headroom.json"),
        fleet_cost: d.join("fleet-cost.json"),
        budget: d.join("budget.json"),
        gateway: d.join("gateway.json"),
        cpu: d.join("cpu.jsonl"),
    };
    let spy = Spy(RefCell::default());
    let c = read_card(&paths, NOW);
    assert!(
        c.errors
            .iter()
            .all(|e| !e.full().starts_with("fleet-bench")),
        "{:?}",
        c.errors
    );
    // Every error the card read raised is a card error, and the files only the tab draws are not
    // read: calls.jsonl is missing here and names nothing.
    assert_eq!(c.errors, c.card_errors);
    assert!(c.errors.iter().all(|e| !e.full().contains("calls.jsonl")));
    // Negative control: the full read names the missing calls ledger, and fleet-bench's failure,
    // under `errors` only.
    let full = read(&spy, &paths, NOW);
    assert!(full
        .errors
        .iter()
        .any(|e| e.full().starts_with("fleet-bench models")));
    assert!(full.errors.iter().any(|e| e.full().contains("calls.jsonl")));
    assert!(full
        .card_errors
        .iter()
        .all(|e| !e.full().starts_with("fleet-bench")));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn the_amber_sections_are_the_ones_that_need_a_look() {
    let amber_of = |c: &Costs| {
        board(
            c,
            DEFAULT_CUT,
            DEFAULT_WINDOW,
            "",
            "",
            "desc",
            Keys::default(),
            &Default::default(),
        )
        .amber
    };
    let mut c = Costs::default();
    assert!(amber_of(&c).is_empty(), "nothing read is not amber");
    c.burn.level = "ok".into();
    assert!(amber_of(&c).is_empty());
    c.burn.level = "warn".into();
    assert_eq!(amber_of(&c), ["burn"]);
    c.burn.level = "bad".into();
    assert_eq!(amber_of(&c), ["burn"]);
    // A Consumers input that could not be read needs a look on its own.
    c.consumers.errors.note("agentctl list --json: not found");
    assert_eq!(amber_of(&c), ["burn", "consumers"]);
}

#[test]
fn the_board_carries_the_sections_block_under_its_own_sort() {
    let c = Costs {
        at: NOW,
        sections: sections::parse(
            r#"{"days":7,"all":{"prs":3,"with_session":1,"gate_h":9},"sections":[
                {"section":"a","prs":1,"gate_h":5},{"section":"b","prs":2,"gate_h":4}]}"#,
        )
        .unwrap(),
        ..Costs::default()
    };
    let names = |sort, dir| {
        board(
            &c,
            "model",
            "7d",
            "",
            "cost",
            "asc",
            Keys {
                sort,
                dir,
                ..Keys::default()
            },
            &Default::default(),
        )
        .sections
        .rows
        .iter()
        .map(|r| r[0].clone())
        .collect::<Vec<_>>()
    };
    assert_eq!(names("", ""), ["a", "b"], "fleet-bench's order");
    assert_eq!(names("prs", "desc"), ["b", "a"]);
    assert_eq!(names("prs", "asc"), ["a", "b"]);
    let b = board(
        &c,
        "model",
        "7d",
        "",
        "cost",
        "asc",
        Keys {
            sort: "prs",
            dir: "asc",
            ..Keys::default()
        },
        &Default::default(),
    );
    assert_eq!(b.table.sort, "cost", "the main table's sort is its own");
    assert_eq!(b.sections.all_cells[0], "All PRs");
    assert!(board(
        &Costs::default(),
        "model",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default()
    )
    .sections
    .table
    .is_none());
}

#[test]
fn a_hold_needs_a_kind_and_nothing_runnable_is_not_one() {
    let dir = std::env::temp_dir().join(format!("hub-held-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("headroom.json");
    let held = |j: &str| {
        std::fs::write(&p, j).unwrap();
        crate::capacity::held(&p)
    };
    assert_eq!(
        held(r#"{"held":"load 42 on 24 cores","held_kind":"machine"}"#).as_deref(),
        Some("load 42 on 24 cores")
    );
    assert_eq!(
        held(r#"{"held":"nothing runnable","held_kind":null}"#),
        None
    );
    assert_eq!(held(r#"{"held":null,"held_kind":null}"#), None);
    assert_eq!(held("not json"), None);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(crate::capacity::held(&p), None, "a missing file is no hold");
}

use crate::spend_history::{Day, Sess};
use std::sync::Arc;

/// A fleet-cost session row: `by` is its dollars by model, whose sum is its cost.
fn sess(id: &str, project: &str, harness: &str, origin: &str, by: &[(&str, f64)]) -> Sess {
    Sess {
        sid: id.into(),
        usd: by.iter().map(|x| x.1).sum(),
        origin: Some(origin.into()),
        harness: Some(harness.into()),
        agent: (origin == "runner").then(|| "dream".into()),
        project: Some(project.into()),
        title: Some(crate::display::Shown::name(&format!("{id} title"))),
        models: by.iter().map(|(m, v)| (m.to_string(), *v)).collect(),
        tokens: Some(1000.0),
        ..Sess::default()
    }
}

/// A nightly day whose fleet figure is its rows' sum.
fn day(date: &str, rows: Vec<Sess>) -> Day {
    Day {
        date: date.into(),
        usd: rows.iter().map(|s| s.usd).sum(),
        estimated: 0.0,
        sessions: Arc::new(rows),
        ..Day::default()
    }
}

fn s1() -> Sess {
    sess(
        "s1",
        "dotfiles",
        "claude",
        "interactive",
        &[("claude-opus-5-5", 8.0), ("claude-haiku-4-5", 2.0)],
    )
}

pub(super) fn costs() -> Costs {
    let live = Day {
        date: crate::spend_history::LIVE.into(),
        ..day("", vec![s1()])
    };
    Costs {
        at: NOW,
        // NOW is 2027-01-15: s4's day is 20 days back, outside 7d and inside 30d.
        spend_days: vec![
            day(
                "2026-12-26",
                vec![sess(
                    "s4",
                    "_runner",
                    "claude-lazer",
                    "runner",
                    &[("claude-sonnet-5-5", 0.5)],
                )],
            ),
            day(
                "2027-01-12",
                vec![sess(
                    "s3",
                    "dotfiles",
                    "codex",
                    "interactive",
                    &[("gpt-5.4", 1.5)],
                )],
            ),
            day(
                "2027-01-13",
                vec![sess(
                    "s2",
                    "playground",
                    "claude",
                    "queue",
                    &[("claude-opus-5-5", 4.0)],
                )],
            ),
            day("2027-01-14", vec![s1()]),
        ],
        live: Some(live),
        evals: vec![Eval {
            model: "opus".into(),
            harnesses: vec!["claude".into()],
            done: 12,
            landed: 9,
            landed_n: 10,
            redo: 1,
            work_usd: Some(45.0),
            priced: 9,
            source: "list".into(),
            ..Eval::default()
        }],
        calls: vec![
            Call {
                runner: "dream".into(),
                model: "claude-opus-5-5".into(),
                at: NOW - 60,
                cost: Some(0.8),
                tokens: 100,
            },
            Call {
                runner: "dream".into(),
                model: "claude-opus-5-5".into(),
                at: NOW - 2 * DAY,
                cost: Some(0.2),
                tokens: 50,
            },
            Call {
                runner: "ask-judge".into(),
                model: "claude-sonnet-5-5".into(),
                at: NOW - 120,
                cost: Some(0.1),
                tokens: 10,
            },
        ],
        snapshots: vec![Snapshot {
            date: "2027-01-14".into(),
            generated_at: Some(NOW - 3600),
            tools: vec![
                ToolDay {
                    tool: "Bash".into(),
                    calls: 30,
                    carried_tokens: 900,
                    allocated_cost_usd: Some(7.0),
                    ..Default::default()
                },
                ToolDay {
                    tool: "Read".into(),
                    calls: 5,
                    carried_tokens: 100,
                    allocated_cost_usd: Some(2.0),
                    ..Default::default()
                },
            ],
            unallocated_usd: Some(1.0),
            ..Default::default()
        }],
        ..Costs::default()
    }
}

/// agent-web keeps the read across a restart (`cache/kept.rs`): every field reads back, the
/// card's errors and the spend days included, which a skipped field once dropped.
#[test]
fn a_whole_read_reads_back_for_a_restart() {
    let mut c = costs();
    c.tokens = crate::tokens::from_snapshots(&c.snapshots, NOW);
    c.errors = vec![Shown::note("prometheus: down")];
    c.card_errors = c.errors.clone();
    assert!(c.tokens.is_some() && c.live.is_some() && !c.spend_days.is_empty());
    crate::assert_reads_back(&c);
}

fn names(b: &Board, col: &str) -> Vec<String> {
    b.rows
        .iter()
        .map(|r| match r.val(col) {
            Val::Text(t) => t,
            Val::Num(n) => n.to_string(),
            Val::None => "-".into(),
        })
        .collect()
}

#[test]
fn the_totals_are_the_nightly_days_fleet_figure_per_window() {
    let mut c = costs();
    let t = totals(&c);
    let got: Vec<(&str, f64, usize, usize)> = t
        .iter()
        .map(|t| (t.window, t.usd, t.sessions, t.days))
        .collect();
    assert_eq!(got, [("7d", 15.5, 3, 3), ("30d", 16.0, 4, 4)]);
    assert_eq!(
        t[0].through, "2027-01-14",
        "the newest day, not the live 24h"
    );
    let b = board(
        &c,
        "session",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(b.totals[0].usd, b.shown_usd, "the tile and the table agree");
    // A day's figure past its rows (the gateway, helper calls) is in the tile, not the table.
    Arc::make_mut(&mut c.spend_days[3].sessions).clear();
    c.spend_days[3].usd = 3.0;
    assert_eq!(totals(&c)[0].usd, 8.5);
    // Negative control: a day older than the window is not in it, however few there are.
    c.spend_days.drain(1..);
    assert_eq!((totals(&c)[0].usd, totals(&c)[0].days), (0.0, 0));
}

#[test]
fn the_model_cut_splits_a_session_by_its_cost_by_model_and_joins_the_evaluation() {
    let b = board(
        &costs(),
        "model",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&b, "model"), ["opus-5-5", "haiku-4-5", "gpt-5.4"]);
    let opus = &b.rows[0];
    assert!((opus.cost - 12.0).abs() < 1e-9, "8 of s1 and all of s2");
    assert_eq!(opus.sessions, Some(2));
    assert_eq!(opus.landed, Some(0.9));
    assert_eq!(opus.per_pr, Some(5.0));
    assert_eq!(opus.src.as_deref(), Some("list"));
    assert_eq!(b.rows[2].landed, None, "codex has no fleet-bench row");
    // Every cut of the session rows sums to the window's total.
    assert!((b.shown_usd - 15.5).abs() < 1e-9);
    let share: f64 = b.rows.iter().map(|r| r.share).sum();
    assert!((share - 1.0).abs() < 1e-9);
}

#[test]
fn a_row_with_no_harness_is_claude_and_on_the_gateway_claude_lazer() {
    let mut c = costs();
    c.spend_days.drain(..2);
    Arc::make_mut(&mut c.spend_days[1].sessions)[0].harness = None;
    let gw = &mut Arc::make_mut(&mut c.spend_days[0].sessions)[0];
    gw.harness = Some(" ".into());
    gw.account = Some(agent_core::account::GATEWAY.into());
    let b = board(
        &c,
        "harness",
        "30d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&b, "harness"), ["claude", "claude-lazer"]);
}

#[test]
fn each_cut_groups_by_its_own_key() {
    let c = costs();
    let b = board(
        &c,
        "session",
        "30d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&b, "session"), ["s1", "s2", "s3", "s4"]);
    assert_eq!(b.rows[0].model.as_deref(), Some("opus-5-5, haiku-4-5"));
    assert_eq!(b.rows[0].title.as_ref().map(|t| t.full()), Some("s1 title"));
    assert_eq!(names(&b, "runner"), ["-", "-", "-", "dream"]);
    // 24h is the live file: s1 alone, though yesterday's day has it too.
    let b = board(
        &c,
        "session",
        "24h",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(
        (names(&b, "session"), b.shown_usd),
        (vec!["s1".into()], 10.0)
    );
    let b = board(
        &c,
        "harness",
        "30d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&b, "harness"), ["claude", "codex", "claude-lazer"]);
    assert_eq!(b.rows[0].landed, Some(0.9));
    let b = board(
        &c,
        "project",
        "30d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&b, "project"), ["dotfiles", "playground", "_runner"]);
    let b = board(
        &c,
        "kind",
        "30d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&b, "kind"), ["human", "automated"]);
    let b = board(
        &c,
        "runner",
        "24h",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&b, "runner"), ["dream", "ask-judge"]);
    assert_eq!(
        b.rows[0].calls,
        Some(1),
        "the 2-day-old call is outside 24h"
    );
    assert_eq!(b.rows[0].model.as_deref(), Some("opus-5-5"));
    let b = board(
        &c,
        "tool",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&b, "tool"), ["Bash", "Read", "(no tool)"]);
    assert!(
        (b.shown_usd - 10.0).abs() < 1e-9,
        "allocations and the rest sum to the cost"
    );
    assert!(b.unpriced.is_none());
    let mut old = c.clone();
    for t in &mut old.snapshots[0].tools {
        t.allocated_cost_usd = None;
    }
    old.snapshots[0].unallocated_usd = None;
    assert!(
        board(
            &old,
            "tool",
            "7d",
            "",
            "",
            "",
            Keys::default(),
            &Default::default()
        )
        .unpriced
        .is_some(),
        "a snapshot from before the allocation"
    );
    let mut stale = costs();
    stale.snapshots[0].date = "2026-12-01".into();
    let b = board(
        &stale,
        "tool",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert!(
        b.rows.is_empty(),
        "a snapshot from before the window is not in it"
    );
}

#[test]
fn a_sort_goes_both_ways_and_the_default_is_the_costliest_first() {
    let c = costs();
    let up = board(
        &c,
        "project",
        "30d",
        "",
        "cost",
        "asc",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&up, "project"), ["_runner", "playground", "dotfiles"]);
    let down = board(
        &c,
        "project",
        "30d",
        "",
        "cost",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(
        names(&down, "project"),
        ["dotfiles", "playground", "_runner"]
    );
    let by_name = board(
        &c,
        "project",
        "30d",
        "",
        "project",
        "asc",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(
        names(&by_name, "project"),
        ["_runner", "dotfiles", "playground"]
    );
    // A column the cut does not show sorts nothing.
    let off = board(
        &c,
        "project",
        "30d",
        "",
        "landed",
        "asc",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(off.table.sort, "");
    assert!(off
        .table
        .columns
        .iter()
        .all(|c| columns("project").contains(&&*c.key)));
}

#[test]
fn the_query_filters_the_slices_before_they_are_grouped() {
    let c = costs();
    let b = board(
        &c,
        "project",
        "7d",
        "harness:codex",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&b, "project"), ["dotfiles"]);
    assert!((b.shown_usd - 1.5).abs() < 1e-9, "only s3's cost");
    assert_eq!(
        (b.table.shown, b.table.total),
        (1, 2),
        "rows of the cut, not slices"
    );
    let b = board(
        &c,
        "model",
        "7d",
        "-model:opus",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(names(&b, "model"), ["haiku-4-5", "gpt-5.4"]);
    let b = board(
        &c,
        "session",
        "7d",
        "-model:opus",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert!(
        (b.rows[0].cost - 2.0).abs() < 1e-9,
        "s1 without its opus share"
    );
    assert!(b.table.facets.iter().any(|f| f.key == "harness"));
}

#[test]
fn a_query_with_no_match_is_an_empty_table_that_says_so() {
    let b = board(
        &costs(),
        "model",
        "7d",
        "harness:nope",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert!(b.rows.is_empty());
    assert_eq!(b.table.shown, 0);
    assert!(b.table.total > 0, "the surfaces say no match, not no data");
    assert_eq!(b.shown_usd, 0.0);
}

#[test]
fn a_stale_link_opens_the_default_view() {
    let b = board(
        &costs(),
        "nope",
        "1y",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(
        (b.by.as_str(), b.window.as_str()),
        (DEFAULT_CUT, DEFAULT_WINDOW)
    );
}

#[test]
fn a_row_with_no_models_books_its_whole_cost_unrecorded() {
    let mut row = sess("x", "p", "claude", "queue", &[]);
    row.usd = 3.0;
    let d = day("2027-01-14", vec![row.clone()]);
    let v = slices(&Costs::default(), &[&d]);
    assert_eq!(
        (v.len(), v[0].model.as_str(), v[0].cost),
        (1, "unrecorded", 3.0)
    );
    assert_eq!(v[0].kind, "automated", "a queue item's session");
    row.models.insert("claude-opus-5-5".into(), 0.0);
    let d = day("2027-01-14", vec![row]);
    assert_eq!(
        slices(&Costs::default(), &[&d])[0].model,
        "unrecorded",
        "a model with no dollars splits nothing"
    );
    let odd = sess(
        "y",
        "p",
        "codex",
        "interactive",
        &[("<synthetic>", 1.0), ("gpt-5.4+gpt-5.4-mini", 4.0)],
    );
    let d = day("2027-01-14", vec![odd]);
    let v = slices(&Costs::default(), &[&d]);
    assert_eq!(
        (v.len(), v[0].model.as_str(), v[0].alias.as_str(), v[0].cost),
        (1, "gpt-5.4+gpt-5.4-mini", "", 5.0),
        "a <synthetic> name is no model, and a joined name takes the whole row with no alias"
    );
    assert_eq!(alias("claude-opus-5-5"), "opus");
    assert_eq!(alias("gpt-5.4"), "gpt-5.4");
    let sol = Eval {
        model: "sol".into(),
        ..Eval::default()
    };
    assert!(names_eval(&sol, "gpt-5.6-sol", "gpt-5.6-sol"));
    let none = Eval {
        model: "unrecorded".into(),
        ..Eval::default()
    };
    assert!(!names_eval(&none, "unrecorded", "unrecorded"));
    let claude = Eval {
        run_type: "claude".into(),
        harnesses: vec!["claude".into(), "claude-lazer".into()],
        ..Eval::default()
    };
    assert!(
        takes(&claude, "claude-lazer") && !takes(&claude, "codex"),
        "a session's harness finds the run type that takes it"
    );
    assert!(
        !takes(&Eval::default(), ""),
        "an unprofiled row takes no harness"
    );
}

#[test]
fn the_sources_say_how_old_they_are() {
    let mut c = costs();
    let s = sources(&c);
    assert_eq!(s[0].name, "token snapshot");
    assert!(!s[0].stale, "a snapshot an hour old");
    c.snapshots.clear();
    assert!(sources(&c)[0].stale, "no snapshot at all is stale");
}

#[test]
fn the_skill_cut_sums_each_skills_spans_and_closes_on_the_sessions_with_no_response() {
    let mut c = costs();
    let snap = snapshot(
            "2027-01-14",
            r#"{"by_skill":[{"skill":"one-shot","spans":2,"sessions":2,"responses":9,"context":900,"output":30,"allocated_cost_usd":6.0},{"skill":"(no skill)","spans":0,"sessions":3,"responses":4,"context":400,"output":10,"allocated_cost_usd":3.0}],"by_skill_unallocated_usd":1.0}"#,
        )
        .unwrap();
    c.snapshots[0].skills = snap.skills;
    c.snapshots[0].skill_unallocated_usd = snap.skill_unallocated_usd;
    let b = board(
        &c,
        "skill",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(b.columns, columns("skill"));
    assert_eq!(
        names(&b, "skill"),
        ["one-shot", "(no skill)", "(no response)"]
    );
    assert_eq!(
        (b.rows[0].calls, b.rows[0].sessions, b.rows[0].tokens),
        (Some(2), Some(2), Some(930.0))
    );
    assert!(
        (b.shown_usd - 10.0).abs() < 1e-9,
        "the rows sum to the cost"
    );
    assert!(b.unpriced.is_none());
    // Negative control: a snapshot from before by_skill has no rows and says it is unpriced.
    let old = costs();
    let b = board(
        &old,
        "skill",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert!(b.rows.is_empty() && b.unpriced.is_some());
}

#[test]
fn the_readers_take_the_lines_they_understand() {
    let snap = snapshot(
            "2027-01-14",
            r#"{"generated_at":"2027-01-15T03:40:00-08:00","by_tool":[{"tool":"Bash","calls":3,"chars":9,"carried_tokens":40,"allocated_cost_usd":1.25}],"by_tool_unallocated_usd":0.5}"#,
        )
        .unwrap();
    assert_eq!(snap.tools[0].allocated_cost_usd, Some(1.25));
    assert_eq!(snap.unallocated_usd, Some(0.5));
    let line = r#"{"id":"c","agent":"dream","at":"2027-01-15T03:40:00-08:00","duration_ms":5,"exit":0,"gen_ai.request.model":"claude-opus-5-5","cost_usd":0.4,"gen_ai.usage.input_tokens":2}"#;
    let c = calls(line, 0);
    assert_eq!((c[0].runner.as_str(), c[0].cost), ("dream", Some(0.4)));
    assert!(calls(line, i64::MAX).is_empty());
}

#[test]
fn the_fleet_block_reads_its_file_and_history_reads_the_snapshots() {
    let d = std::env::temp_dir().join(format!("hub-costs-fleet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let paths = Paths {
        calls: d.join("calls.jsonl"),
        tokens: d.clone(),
        notes_state: d.clone(),
        headroom: d.join("headroom.json"),
        fleet_cost: d.join("fleet-cost.json"),
        budget: d.join("budget.json"),
        gateway: d.join("gateway.json"),
        cpu: d.join("cpu.jsonl"),
    };
    std::fs::write(&paths.calls, "").unwrap();
    // Negative control: no file says so, and shows no figure.
    let mut c = Costs::default();
    read_files(&mut c, &paths, NOW);
    assert!(c
        .fleet_cost
        .why
        .as_ref()
        .unwrap()
        .full()
        .starts_with("nothing read: "));
    assert!(c.live.is_none(), "no file, no live day");
    std::fs::write(
        d.join("2027-01-14.json"),
        r#"{"errors":[],"fleet_cost":{"total":{"usd":738.4}}}"#,
    )
    .unwrap();
    std::fs::write(d.join("2027-01-13.json"), r#"{"errors":[]}"#).unwrap();
    std::fs::write(
            &paths.fleet_cost,
            format!(
                r#"{{"as_of_epoch":{NOW},"total":{{"usd":5.0,"measured":5.0}},"by_session":[{{"sid":"s1","usd":5.0,"measured":5.0,"origin":"queue"}}]}}"#
            ),
        )
        .unwrap();
    let mut c = Costs::default();
    read_files(&mut c, &paths, NOW);
    let f = &c.fleet_cost;
    assert_eq!(
        (f.why.is_none(), f.usd.text(), f.as_of),
        (true, "$5.00", Some(NOW))
    );
    let days: Vec<_> = c.history.rows.iter().filter(|r| r.kind == "day").collect();
    assert_eq!(
        (days.len(), days[0].when.as_str(), days[0].total.as_str()),
        (1, "01-14", "$738"),
        "a day with no fitted rate is not a $0 day"
    );
    let live = c
        .live
        .as_ref()
        .expect("the file's session rows are the live day");
    assert_eq!((live.date.as_str(), live.sessions.len()), ("24h", 1));
    std::fs::remove_dir_all(&d).unwrap();
}

/// An opencode row on `provider` costing `usd`.
fn oc(id: &str, provider: &str, usd: f64) -> Sess {
    Sess {
        provider: Some(provider.into()),
        ..sess(
            id,
            "_unscoped",
            "opencode",
            "interactive",
            &[("claude-haiku-4.5", usd)],
        )
    }
}

/// A nightly day with its session rows and its unpriced list.
fn day_with(date: &str, rows: Vec<Sess>, unpriced: Vec<Sess>) -> Day {
    Day {
        unpriced: Arc::new(unpriced),
        ..day(date, rows)
    }
}

#[test]
fn direct_lazer_sums_this_months_nightly_lazer_deltas_and_counts_the_unpriced_ones() {
    // NOW is 2027-01-15: this month's days are from 2027-01-01
    assert_eq!(month_first(NOW), "2027-01-01");
    let days = [
        day("2026-12-31", vec![oc("old", "lazer", 9.0)]),
        day_with(
            "2027-01-12",
            vec![oc("a", "lazer", 0.5), oc("gw", "litellm", 4.0)],
            vec![oc("flip", "lazer", 0.0)],
        ),
        day("2027-01-13", vec![oc("flip", "lazer", 0.25)]),
        // a's rows are per-day deltas: 0.5 on 01-12 and 0.75 on 01-14 are 1.25 spent
        day_with(
            "2027-01-14",
            vec![oc("a", "lazer", 0.75)],
            vec![oc("b", "lazer", 0.0), oc("cx", "codex", 0.0)],
        ),
    ];
    let d = direct(&days, NOW);
    assert_eq!((d.usd, d.unpriced, d.note), (1.5, 1, DIRECT_NOTE));
    // negative control: no session on Lazer direct is $0 over none, not a missing figure
    let d = direct(&[day("2027-01-14", vec![oc("gw", "litellm", 4.0)])], NOW);
    assert_eq!((d.usd, d.unpriced), (0.0, 0));
    assert!(d.usd.is_sign_positive(), "{}", d.usd);
}

#[test]
fn the_board_carries_direct_lazer_beside_the_live_tile() {
    let mut c = costs();
    Arc::make_mut(&mut c.spend_days[3].sessions).push(oc("oc-direct", "lazer", 2.5));
    // the live 24h overlaps the newest nightly day, so it never adds to direct
    let live = c.live.as_mut().unwrap();
    Arc::make_mut(&mut live.sessions).push(oc("oc-live", "lazer", 7.0));
    let b = board(
        &c,
        "harness",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!((b.direct.usd, b.direct.unpriced), (2.5, 0));
    let j = serde_json::to_value(&b).unwrap();
    assert_eq!(j["direct"]["note"], DIRECT_NOTE);
    assert!(j["fleet_cost"]["usd"]["text"].is_string(), "a Shown: {j}");
}

#[test]
fn the_tiles_say_what_each_window_covers_and_what_direct_cannot_see() {
    let c = costs();
    let b = board(
        &c,
        "harness",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    let page = page_of(&b, &Opts::default(), &["totals"]);
    let j = serde_json::to_value(&page).unwrap().to_string();
    let t7 = b.totals.iter().find(|t| t.window == "7d").unwrap();
    assert!(t7.days > 0, "the fixture has nightly days");
    let cover = format!("{}d to {}", t7.days, &t7.through[5..]);
    for want in [cover.as_str(), DIRECT_NOTE, TOTALS_NOTE] {
        assert!(j.contains(want), "{want} missing: {j}");
    }
}

#[test]
fn every_costs_section_the_layout_names_has_a_builder() {
    // agent-web and the TUI wrap each section in its inner tab by the id the page gives it, so a
    // layout id with no builder would vanish from both hubs without an error.
    let c = costs();
    let b = board(
        &c,
        "harness",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    let ids = crate::layout::resolve("costs").expect("costs").sections;
    for id in ids {
        assert!(
            super::page::build(&b, &Opts::default(), id).is_some(),
            "{id} has no builder"
        );
    }
    assert!(super::page::build(&b, &Opts::default(), "nosuch").is_none());
}

#[test]
fn the_models_read_takes_a_row_fleet_bench_could_not_price() {
    // fleet-bench writes `"work_usd": null` for a run type with no cost source.
    let doc = r#"{"days":30,"models":[
        {"model":"opus","run_type":"oneshot","landed":4,"landed_n":5,"cost_usd":26.0,"work_usd":20.0,"priced":4,"source":"list"},
        {"model":"opus","run_type":"review","landed":2,"landed_n":2,"cost_usd":null,"work_usd":null,"priced":0,"source":"-"}]}"#;
    let e: Evals = serde_json::from_str(doc).expect("a null cost is a row, not a failed read");
    assert_eq!(e.models[1].work_usd, None, "unpriced is not $0");
    let mut l = Line::default();
    evaluate(&mut l, &e.models.iter().collect::<Vec<_>>());
    // $20 of work over 4 PRs: the row's other $6 is canary spend.
    assert_eq!((l.landed, l.per_pr), (Some(6.0 / 7.0), Some(5.0)));
    // Negative control: the unpriced row alone gives no $/PR.
    let mut l = Line::default();
    evaluate(&mut l, &[&e.models[1]]);
    assert_eq!(l.per_pr, None);
    // A null cost that still counts priced items does not lower the others' $/PR.
    let mut odd = e.models[1].clone();
    odd.priced = 3;
    let mut l = Line::default();
    evaluate(&mut l, &[&e.models[0], &odd]);
    assert_eq!(l.per_pr, Some(5.0));
}

/// A done queue item's facts for the work cut.
fn done_item(board: &str, tags: &[&str], rows: &[&str], plan: bool, landed: bool) -> Facts {
    Facts {
        board: board.into(),
        tags: tags.iter().map(|s| s.to_string()).collect(),
        row_tags: rows.iter().map(|s| s.to_string()).collect(),
        plan,
        done: true,
        landed,
        landed_on: None,
    }
}

/// A $`usd` session with `origin` that worked `slug`.
fn worked(id: &str, origin: &str, slug: Option<&str>, usd: f64) -> Sess {
    Sess {
        queue_item: slug.map(String::from),
        ..sess(id, "p", "claude", origin, &[("claude-opus-5-5", usd)])
    }
}

/// A $47 day with one session per work class, "(no class)" being a hand run whose item the
/// queue read did not find, and the items the others name.
fn work_costs() -> Costs {
    let rows = vec![
        worked("a", "interactive", None, 1.0),
        worked("b", "queue", Some("prod"), 2.0),
        worked("b2", "queue", Some("prod2"), 2.0),
        worked("c", "queue", Some("alarm"), 3.0),
        worked("d", "queue", Some("fault"), 4.0),
        worked("e", "queue", Some("phase"), 5.0),
        worked("f", "queue", Some("infra"), 6.0),
        worked("g", "resume", Some("prod"), 7.0),
        worked("h", "runner", None, 8.0),
        worked("i", "hand", Some("gone"), 9.0),
    ];
    let items = [
        ("prod", done_item("shop", &[], &[], false, true)),
        ("prod2", done_item("shop", &[], &[], false, false)),
        (
            "alarm",
            done_item(
                "agent-runtime",
                &["watch"],
                &["why/firing-alert"],
                false,
                true,
            ),
        ),
        (
            "fault",
            done_item("agent-runtime", &[], &["why/runtime-fault"], false, true),
        ),
        ("phase", done_item("agent-runtime", &[], &[], true, true)),
        ("infra", done_item("home-config", &[], &[], false, false)),
    ];
    Costs {
        at: NOW,
        spend_days: vec![day("2027-01-14", rows)],
        items: items.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
        ..Costs::default()
    }
}

/// The work cut: one session per class, each class a line, and the lines sum to the day total.
/// Its landed rate is a class's landed items over its done ones, and $ per PR its cost over them.
#[test]
fn the_work_cut_classes_each_session_by_its_item_and_sums_to_the_total() {
    let b = board(
        &work_costs(),
        "work",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    assert_eq!(b.columns, columns("work"));
    let mut got = names(&b, "work");
    got.sort();
    let want = [
        "(no class)",
        "fleet alarm check",
        "fleet fix",
        "fleet plan phase",
        "infra",
        "product",
        "resume or nudge",
        "runner",
        "you",
    ];
    assert_eq!(got, want);
    assert!(
        (b.shown_usd - 47.0).abs() < 1e-9,
        "the work lines sum to the day total"
    );
    let line = |w: &str| {
        b.rows
            .iter()
            .find(|r| r.work.as_deref() == Some(w))
            .unwrap()
    };
    assert_eq!(
        (
            line("product").sessions,
            line("product").landed,
            line("product").per_pr
        ),
        (Some(2), Some(0.5), Some(4.0)),
        "two done items, one landed: the class's $4 over its one PR"
    );
    let infra = line("infra");
    assert_eq!(
        (infra.landed, infra.per_pr),
        (Some(0.0), None),
        "none landed: no $ per PR"
    );
    assert_eq!(
        line("resume or nudge").per_pr,
        Some(7.0),
        "a resume of a landed item counts its PR"
    );
}

/// Three nightly days: one outside the 30d the queue read covers, product work whose item landed
/// the next day, and a fleet fix that landed that day beside the human's own session.
fn work_days() -> Costs {
    let on = |s: Sess, item: &str| Sess {
        queue_item: Some(item.into()),
        ..s
    };
    let landed = |board: &str, day: &str| Facts {
        board: board.into(),
        done: true,
        landed: true,
        landed_on: Some(day.into()),
        ..Facts::default()
    };
    Costs {
        at: NOW,
        spend_days: vec![
            // outside the 30d the queue read covers
            day(
                "2026-11-01",
                vec![sess(
                    "old",
                    "dotfiles",
                    "claude",
                    "interactive",
                    &[("opus", 3.0)],
                )],
            ),
            // product work whose item landed the next day
            day(
                "2027-01-12",
                vec![on(
                    sess("p", "unity", "claude", "run", &[("opus", 2.0)]),
                    "pr2",
                )],
            ),
            // a fleet fix that landed that day, and the human's own session
            day(
                "2027-01-13",
                vec![
                    on(
                        sess("f", "dotfiles", "claude", "queue", &[("opus", 4.0)]),
                        "fx",
                    ),
                    sess("you", "dotfiles", "claude", "interactive", &[("opus", 6.0)]),
                ],
            ),
        ],
        items: [
            ("fx".to_string(), landed("agent-runtime", "2027-01-13")),
            ("pr2".to_string(), landed("unity-core", "2027-01-13")),
        ]
        .into_iter()
        .collect(),
        ..Costs::default()
    }
}

/// The History day rows: each landed item on the day it finished, the day's $ over them, and the
/// `fleet ...` classes' share of the day; `-` on a month row and on a day the queue read missed.
#[test]
fn the_day_rows_count_landed_items_and_the_fleet_share_of_the_day() {
    let mut c = work_days();
    c.history = crate::spend_history::build(&c.spend_days, "2027-01-14");
    day_work(&mut c, true);
    crate::assert_reads_back(&c.history);
    let row = |when: &str| {
        let r = c.history.rows.iter().find(|r| r.when == when).unwrap();
        (r.landed.text(), r.per_pr.text(), r.fleet.text())
    };
    let five = agent_core::fmt::usd_est(5.0);
    assert_eq!(row("01-13"), ("2", five.as_str(), "40%"));
    assert_eq!(row("01-12"), ("0", "-", "0%"));
    assert_eq!(row("11-01"), ("-", "-", "-"), "a day the queue read missed");
    assert_eq!(row("2027-01"), ("-", "-", "-"), "a month row");
}

/// A failed queue read, the memo's or the older one, leaves each day's landed and $ per PR unknown
/// and is named in `errors`; the fleet share still shows.
#[test]
fn a_failed_queue_read_leaves_the_day_rows_landed_unknown() {
    use std::cell::RefCell;
    /// Answers each run with the next of its replies.
    struct Replies(RefCell<std::vec::IntoIter<Result<String, String>>>);
    impl Runner for Replies {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            let next = self.0.borrow_mut().next();
            next.unwrap_or_else(|| panic!("one run too many: {argv:?}"))
        }
    }
    let ok = || Ok(String::new());
    let err = || Err("not here".to_string());
    // (the runs' replies, whether the items are already held so no older list runs, landed on 01-13)
    for (replies, held, want) in [
        // NEGATIVE CONTROL: a read that worked still counts.
        (vec![ok()], true, "2"),
        (vec![err()], true, "-"),
        (vec![ok(), err()], false, "-"),
    ] {
        let case = format!("{replies:?}");
        let mut c = work_days();
        c.history = crate::spend_history::build(&c.spend_days, "2027-01-14");
        if !held {
            c.items.clear();
        }
        let queue_read = read_work(&mut c, &Replies(RefCell::new(replies.into_iter())));
        day_work(&mut c, queue_read);
        let row = |when: &str| c.history.rows.iter().find(|r| r.when == when).unwrap();
        assert_eq!(row("01-13").landed.text(), want, "{case}");
        assert_eq!(row("01-13").per_pr.text() == "-", want == "-", "{case}");
        assert_ne!(row("01-13").fleet.text(), "-", "{case}");
        assert_eq!(row("01-12").landed.text() == "-", want == "-", "{case}");
        let errors: &[&str] = match want {
            "-" => &["agent-queue list: not here"],
            _ => &[],
        };
        assert_eq!(c.errors, errors, "{case}");
    }
}

/// The older list is kept for the day, so it never overwrites the memo's fresher read of an item
/// both hold: an item that landed after the older list was read still reads landed.
#[test]
fn the_older_list_fills_only_the_items_the_memo_missed() {
    let item = |slug: &str, landed: bool| queue::Item {
        slug: slug.into(),
        project: "p".into(),
        state: if landed {
            queue::State::Done
        } else {
            queue::State::Running
        },
        result: landed.then(|| "landed".into()),
        ..queue::Item::default()
    };
    let named: BTreeSet<String> = ["now", "old"].iter().map(|s| s.to_string()).collect();
    let mut items = Items::new();
    take_named(
        &mut items,
        &[item("now", true), item("other", true)],
        &named,
    );
    take_named(&mut items, &[item("now", false), item("old", true)], &named);
    assert!(items["now"].landed, "the memo's landed read stands");
    assert!(
        items["old"].landed,
        "the older list fills what the memo missed"
    );
    assert!(
        !items.contains_key("other"),
        "an item no row names is not kept"
    );
}

#[test]
fn a_sessions_model_key_is_the_name_its_item_and_its_lane_use() {
    for (said, asked, want) in [
        ("gpt-5.6-sol", "sol", "sol"),
        ("claude-opus-5-5", "", "opus"),
        ("claude-opus-5-5", "opus", "opus"),
        ("", "sol", "sol"),
        ("", "", ""),
        // NEGATIVE CONTROLS: the model it ran wins over the one it was asked for, and a name that
        // only ends in the same letters is not that model.
        ("claude-sonnet-5-5", "opus", "sonnet"),
        ("gpt-consol", "sol", "gpt-consol"),
    ] {
        assert_eq!(keyed(said, asked), want, "{said:?} asked {asked:?}");
    }
}

/// The token window's three tiles as `(value, tone)`.
fn token_figures(b: &Board) -> Vec<(String, crate::view::Tone)> {
    page_of(b, &Opts::default(), &["tokens"])[0]
        .parts
        .iter()
        .find_map(|p| match p {
            crate::view::Part::Tiles { tiles } if tiles[0].label.full() == "Context" => Some(tiles),
            _ => None,
        })
        .expect("the token window is three figures")
        .iter()
        .map(|t| (t.value.full().to_string(), t.tone))
        .collect()
}

#[test]
fn token_figures_are_tiles_and_partial_coverage_warns() {
    use crate::view::Tone;
    let mut b = board(
        &costs(),
        "harness",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    let week = crate::tokens::Split {
        days: 7,
        partial: 1,
        context: 2000,
        per_response: 100,
        carried_share: 0.15,
        ..Default::default()
    };
    let want = |tone| {
        vec![
            (agent_core::fmt::tokens(Some(2000.0)), Tone::Plain),
            (agent_core::fmt::tokens(Some(100.0)), Tone::Plain),
            ("15.0%".to_string(), tone),
        ]
    };
    let t = b.tokens.insert(crate::tokens::Tokens {
        week,
        ..Default::default()
    });
    t.date = "2027-01-14".into();
    assert_eq!(token_figures(&b), want(Tone::Warn), "partial coverage");
    b.tokens.as_mut().unwrap().week.partial = 0;
    assert_eq!(token_figures(&b), want(Tone::Plain), "complete coverage");
}

#[test]
fn cost_read_errors_keep_their_reason_in_the_error_panel() {
    use crate::view::{Part, Tone};
    let c = costs();
    let mut b = board(
        &c,
        "harness",
        "7d",
        "",
        "",
        "",
        Keys::default(),
        &Default::default(),
    );
    b.errors = vec![Shown::note_kept("tokens: snapshot does not parse")];
    let page = page_of(&b, &Opts::default(), &["totals"]);
    let error = page[0]
        .parts
        .iter()
        .find_map(|p| match p {
            Part::Tiles { tiles } => tiles.iter().find(|t| t.label.full() == "Read"),
            _ => None,
        })
        .expect("a failed source must remain visible");
    assert_eq!(error.value.full(), crate::reading::NOT_READ);
    assert_eq!(error.sub[0].text.full(), "tokens: snapshot does not parse");
    assert_eq!(error.tone, Tone::Warn);
}
