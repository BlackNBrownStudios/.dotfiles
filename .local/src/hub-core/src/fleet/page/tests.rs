use super::*;
use crate::fleet::runner::{ConfLine, Day, PageCalls, Watch};
use crate::fleet::{Calls, JudgeWeek, Verdict};
use crate::jobs::Source;
use crate::view::markdown::markdown;

const NOW: i64 = 1_793_661_428;

fn who(kind: &str, name: &str, state: &str) -> Who {
    Who {
        tier: 2,
        kind: kind.into(),
        who: name.into(),
        state: state.into(),
        since: Some(NOW - 600),
        cost_24h: Some(4.5),
        cost_estimated: false,
        purpose: Shown::note(&format!("{name} for")),
        doing: Shown::note(&format!("{name} doing")),
        under: Shown::sub(""),
    }
}

fn fleet() -> Fleet {
    Fleet {
        at: NOW,
        errors: vec![Shown::note("dispatch: unreadable")],
        legend: Shown::notes(["lead runs the sessions", "observe reports"]),
        who: vec![
            who("lead", "dream", "failed"),
            who("observe", "ask-judge", "held"),
            who("observe", "inbox-triage", "working"),
        ],
        ..Default::default()
    }
}

/// The answer judge's cells: one live, one still pending.
fn judge_cells() -> Vec<super::super::Cell> {
    vec![
        super::super::Cell {
            kind: "ship_deploy".into(),
            level: "repo".into(),
            verdicts: 4,
            scored: 3,
            pending: 1,
            precision: Some(66.7),
            precision_lo: Some(20.8),
            precision_hi: Some(93.9),
            live: true,
            audited: 3,
            level_raised_pct: Some(25.0),
        },
        super::super::Cell {
            verdicts: 2,
            pending: 2,
            ..Default::default()
        },
    ]
}

fn judge() -> Judge {
    Judge {
        agree: 3,
        disagree: 1,
        deferred: 2,
        pending: 1,
        unscored: 5,
        precision: Some(75.0),
        kappa: Some(0.2),
        prompt_sha: "60c840b".into(),
        week: JudgeWeek {
            live_pct: Some(25.0),
            coverage: Some(40.0),
            precision: Some(91.0),
        },
        verdicts: vec![
            AskVerdict {
                id: "abc".into(),
                project: "dotfiles".into(),
                question: Shown::note("land the fleet tab now?"),
                kind: "ship_deploy".into(),
                judge_rule: "ship_deploy".into(),
                state: "would answer".into(),
                judge: Shown::note("yes"),
                reason: Shown::note("tests pass"),
                evidence: Shown::note("CI green"),
                you: Shown::note("wait"),
                score: "wrong".into(),
                at: Some(NOW - 60),
            },
            AskVerdict {
                id: "def".into(),
                project: "trader".into(),
                question: Shown::note("which login?"),
                judge_rule: "knowledge".into(),
                state: "passed".into(),
                reason: Shown::note("only you know it"),
                you: Shown::note("pending"),
                score: "pending".into(),
                at: Some(NOW - 120),
                ..Default::default()
            },
        ],
        cells: judge_cells(),
        ..Default::default()
    }
}

/// dream's registry: 24h of calls and a per-rule eval.
fn dream_registry() -> Registry {
    Registry {
        kind: "oneshot".into(),
        trigger: Shown::sub("*-*-* 03:00:00"),
        role: "curate".into(),
        caps: Shown::note("write yes, task no, bash yes, mcp none"),
        model: "claude-opus-5-5".into(),
        prompt_path: "/home/k/.config/dream/prompt.md".into(),
        calls: Calls {
            n_24h: 14,
            errors_24h: 1,
            cost_24h: Some(0.12),
            tokens_24h: 864_905,
            p95_ms: Some(7_100),
            prompt_sha: "3fa1c2d".into(),
            recent: vec![Call {
                id: "c1".into(),
                at: NOW - 60,
                ms: 3_200,
                ok: true,
                link: "https://lf/project/P/sessions/s1".into(),
                ..Default::default()
            }],
        },
        eval: Some(Eval {
            prompt_sha: "3fa1c2d".into(),
            rules: vec![Score {
                judge_rule: "ship_deploy".into(),
                verdicts: 9,
                scored: 6,
                precision: Some(100.0),
                live: true,
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// dream's calls in both windows, the week a floor.
fn page_calls() -> PageCalls {
    PageCalls {
        day: Totals {
            calls: 14,
            errors: 1,
            tokens: 864_905,
            cost: Some(0.12),
            p50_ms: Some(3_200),
        },
        week: Totals {
            calls: 90,
            errors: 2,
            tokens: 5_000_000,
            cost: Some(0.8),
            p50_ms: Some(3_000),
        },
        partial: true,
        recent: vec![Call {
            id: "c2".into(),
            at: NOW - 30,
            ms: 2_900,
            ok: true,
            ..Default::default()
        }],
    }
}

/// The dispatch judge's verdicts, as dream's extras block.
fn dispatch_extras() -> Extras {
    Extras::DispatchVerdicts {
        dispatch: Box::new(Dispatch {
            recent: vec![Verdict {
                project: "dotfiles".into(),
                key: "fix the flaky bats test".into(),
                verdict: "dispatch".into(),
                reason: Shown::note("clear and small"),
                tier: Some(3.0),
                clear: Some(true),
                ts: NOW - 120,
                ..Default::default()
            }],
            counts_24h: [("dispatch".to_string(), 2)].into(),
            counts_7d: [("dispatch".to_string(), 9), ("skip".to_string(), 4)].into(),
            partial: true,
            log_24h: [("started".to_string(), 2), ("reaped".to_string(), 1)].into(),
            table: None,
        }),
    }
}

/// dream's page: two runs (one failed), a status with a retry in its detail, an activity line,
/// calls in both windows, its registry with a per-rule eval, and the dispatch judge's verdicts.
fn runner() -> Runner {
    let run = |at: i64, ok: bool, result: &str| Job {
        ok: Some(ok),
        result: result.into(),
        started: Some(at),
        secs: Some(95),
        ..Job::new(Source::Agentctl, "dream", State::Done)
    };
    Runner {
        at: NOW,
        runner: "dream".into(),
        lane: "memory".into(),
        description: Shown::note("nightly memory consolidation"),
        enabled: true,
        state: "idle".into(),
        next: Some(NOW + 3_600),
        registry: dream_registry(),
        conf: vec![ConfLine {
            key: "DETAIL".into(),
            setting: "dispatch-verdicts".into(),
        }],
        status: [
            ("detail".to_string(), "retry 17:30".to_string()),
            ("next".to_string(), (NOW + 3_600).to_string()),
        ]
        .into(),
        activity: vec![Outcome {
            verdict: "WORKED".into(),
            ok: Some(true),
            at: Some(NOW - 7_200),
            text: Shown::note("promoted 3 lessons"),
        }],
        runs: vec![
            run(NOW - 7_200, true, "WORKED"),
            run(NOW - 93_600, false, "FAILED"),
        ],
        runs_total: 2,
        failed_total: 1,
        days: vec![Day {
            day: "11-06".into(),
            runs: 2,
            failed: 1,
        }],
        calls: page_calls(),
        extras: dispatch_extras(),
        ..Default::default()
    }
}

fn page(r: &Runner) -> Vec<Section> {
    runner_page(r, &RunnerOpts::default(), NOW)
}

fn text(r: &Runner) -> String {
    markdown(&page(r))
}

/// Every part of a page, folds opened.
fn parts(page: &[Section]) -> Vec<&Part> {
    fn walk<'a>(ps: &'a [Part], out: &mut Vec<&'a Part>) {
        for p in ps {
            out.push(p);
            if let Part::Fold { parts, .. } = p {
                walk(parts, out);
            }
        }
    }
    let mut out = vec![];
    for s in page {
        walk(&s.parts, &mut out);
    }
    out
}

fn tables(page: &[Section]) -> Vec<&Table> {
    parts(page)
        .into_iter()
        .filter_map(|p| match p {
            Part::Table(t) => Some(&**t),
            _ => None,
        })
        .collect()
}

fn table<'a>(page: &'a [Section], id: &str) -> &'a Table {
    tables(page)
        .into_iter()
        .find(|t| t.id == id)
        .unwrap_or_else(|| panic!("no table {id}"))
}

#[test]
fn the_list_is_one_table_of_every_runner_under_the_reload_errors_and_legend() {
    let page = runners_page(&fleet(), &View::default(), NOW);
    let t = table(&page, RUNNERS_ID);
    assert_eq!(t.pre, RUNNERS_PRE);
    assert_eq!(t.rows.len(), 3);
    assert_eq!(t.rows[0].key.as_deref(), Some("dream"));
    assert_eq!(t.rows[0].cells[3].value, "$4.50");
    assert_eq!(t.rows[0].cells[4].value, "10m");
    let s = markdown(&page);
    for want in [
        "dispatch: unreadable",
        "lead runs the sessions",
        "observe reports",
    ] {
        assert!(s.contains(want), "{want:?} missing from\n{s}");
    }
    assert!(matches!(page[0].parts[0], Part::Ctl(ref c) if c.ctl == RELOAD_CTL));
}

#[test]
fn a_held_runner_is_red_like_a_failed_one_and_working_is_plain() {
    let page = runners_page(&fleet(), &View::default(), NOW);
    let state = |i: usize| table(&page, RUNNERS_ID).rows[i].cells[2].tone;
    assert_eq!(state(0), Tone::Bad);
    assert_eq!(state(1), state(0));
    assert_eq!(state(2), Tone::Plain);
}

#[test]
fn the_sessions_no_lead_oversees_are_a_line_to_sessions() {
    let mut f = fleet();
    let s = markdown(&runners_page(&f, &View::default(), NOW));
    assert!(!s.contains("no lead oversees"), "none unled, no line");
    f.unled = Shown::note("2 sessions no lead oversees");
    let page = runners_page(&f, &View::default(), NOW);
    let line = parts(&page).into_iter().find_map(|p| match p {
        Part::Line { runs } if runs[0].text.full() == "2 sessions no lead oversees" => {
            Some((runs[0].tone, runs[0].href.clone()))
        }
        _ => None,
    });
    assert_eq!(
        line.expect("the line shows"),
        (
            Tone::Warn,
            Some(Link::to(Kind::Section, "sessions/sessions").href())
        )
    );
}

#[test]
fn a_search_narrows_the_list_and_an_empty_fleet_says_so() {
    let f = fleet();
    let view = View {
        q: "inbox".into(),
        ..View::default()
    };
    let page = runners_page(&f, &view, NOW);
    let t = table(&page, RUNNERS_ID);
    assert_eq!(t.rows.len(), 1);
    assert_eq!(t.view.as_ref().map(|v| v.total), Some(3));
    let s = markdown(&runners_page(&Fleet::default(), &View::default(), NOW));
    assert!(s.contains("No runner without a timer"), "{s}");
}

#[test]
fn a_runner_page_puts_its_summary_first_then_runs_status_calls_registry_extras_and_conf() {
    let page = page(&runner());
    let ids: Vec<&str> = page.iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        ["runner", "runs", "status", "calls", "registry", "dispatch", "conf"]
    );
    let s = markdown(&page);
    let at = |want: &str| {
        s.find(want)
            .unwrap_or_else(|| panic!("{want:?} missing from\n{s}"))
    };
    let order = [
        "## dream",
        "nightly memory consolidation",
        "- STATE: idle",
        "- RUNS 14D: 2, 1 failed",
        "Status: retry 17:30",
        "## Runs (2)",
        "runs/failed by day: 11-06 2/1",
        "WORKED",
        "FAILED",
        "## Status and activity",
        "promoted 3 lessons",
        "## Calls",
        "7d is a floor",
        "## Registry",
        "trigger *-*-* 03:00:00",
        "### Per rule, under its current prompt",
        "## Dispatch judge",
        "fix the flaky bats test",
        "## Conf",
        "dispatch-verdicts",
    ];
    let seen: Vec<usize> = order.iter().map(|w| at(w)).collect();
    assert!(
        seen.windows(2).all(|x| x[0] < x[1]),
        "out of order {seen:?}\n{s}"
    );
    assert!(
        s.contains("| 7d | 90+ | 2+ |"),
        "the 7d row is a floor\n{s}"
    );
    assert!(!s.contains("no run in 14 days"), "{s}");
}

#[test]
fn a_runs_result_is_its_pill_green_when_passed_and_red_when_failed() {
    let mut r = runner();
    r.runs.insert(
        0,
        Job {
            started: Some(NOW - 60),
            ..Job::new(Source::Agentctl, "dream", State::Running)
        },
    );
    let page = page(&r);
    let t = table(&page, "runner-ur");
    let result: Vec<(&str, Tone)> = t
        .rows
        .iter()
        .map(|r| (r.cells[2].value.as_str(), r.cells[2].tone))
        .collect();
    assert_eq!(
        result,
        [
            ("running", Tone::Dim),
            ("WORKED", Tone::Ok),
            ("FAILED", Tone::Bad)
        ]
    );
    assert_eq!(t.rows[1].key, Some(jobs::page::key(&r.runs[1])));
    assert_eq!(runs_shown(&r, &RunnerOpts::default()).len(), 3);
}

#[test]
fn a_running_row_is_not_counted_as_an_older_run() {
    let mut r = runner();
    assert!(!text(&r).contains("older"));
    r.runs_older = 3;
    assert!(text(&r).contains("+3 older"));
}

#[test]
fn a_runner_with_no_runs_says_no_run_in_14_days_not_an_error() {
    let r = Runner {
        runner: "dream".into(),
        enabled: true,
        state: "idle".into(),
        ..Default::default()
    };
    let s = text(&r);
    assert!(s.contains("no run in 14 days"), "{s}");
    assert!(s.contains("No status file."), "{s}");
    assert!(
        !s.contains("by day"),
        "a quiet fortnight draws no day line\n{s}"
    );
    let call = Runner {
        registry: Registry {
            kind: "call".into(),
            trigger: Shown::sub("called by fleet-dispatch"),
            ..Default::default()
        },
        ..Default::default()
    };
    let page = page(&call);
    assert!(markdown(&page)
        .contains("no run in 14 days (called by fleet-dispatch; its calls are below)"));
    assert!(
        parts(&page)
            .iter()
            .any(|p| matches!(p, Part::Ctl(c) if c.ctl == RELOAD_CTL)),
        "a called runner has no run or stop"
    );
}

#[test]
fn a_runner_whose_conf_names_no_kind_has_no_run_or_stop() {
    let ctl = |kind: &str| {
        let r = Runner {
            registry: Registry {
                kind: kind.into(),
                ..Default::default()
            },
            ..Default::default()
        };
        let page = page(&r);
        let found = parts(&page).iter().find_map(|p| match p {
            Part::Ctl(c) => Some(c.ctl.to_string()),
            _ => None,
        });
        found.unwrap()
    };
    assert_eq!(ctl(""), RELOAD_CTL);
    assert_eq!(ctl("oneshot"), RUNNER_CTL);
}

#[test]
fn an_off_runner_does_not_blame_its_conf() {
    // The settings override turns a runner off too, whatever its conf says.
    let r = Runner {
        runner: "dream".into(),
        state: "off".into(),
        ..Default::default()
    };
    let s = text(&r);
    assert!(s.contains("off") && !s.contains("in its conf"), "{s}");
}

#[test]
fn a_lanes_instructions_come_last_kept_as_written() {
    assert!(!text(&runner()).contains("Instructions"));
    let r = Runner {
        prompt_md: "=== dream ===\nmodel: sonnet\n".into(),
        ..runner()
    };
    let page = page(&r);
    let last = page.last().unwrap();
    assert_eq!(last.id, "conf");
    let Some(Part::Fold { parts, .. }) = last.parts.last() else {
        panic!("the instructions fold is last");
    };
    assert!(matches!(&parts[1], Part::Pre { text } if text == &r.prompt_md));
}

#[test]
fn sentinels_page_counts_its_watches_and_sends_the_tripped_to_alerts() {
    let mut r = runner();
    let watch = |state: &str| Watch {
        watch: "dream".into(),
        state: state.into(),
        ..Default::default()
    };
    r.extras = Extras::sentinel(vec![watch("TRIP"), watch("OK")]);
    let page = page(&r);
    let s = page.iter().find(|s| s.id == "watches").unwrap();
    let h = s.head.as_ref().unwrap();
    assert_eq!((h.count.as_deref(), h.tone), (Some("2"), Tone::Warn));
    let Part::Tiles { tiles } = &s.parts[0] else {
        panic!("a tripped tile");
    };
    assert_eq!(
        (tiles[0].label.full(), tiles[0].value.full(), tiles[0].tone),
        ("TRIPPED", "1", Tone::Warn)
    );
    assert_eq!(
        tiles[0].href,
        Some(Link::to(Kind::Section, "alerts/watches").href())
    );
}

#[test]
fn the_answer_judges_page_tables_each_cell_then_what_it_said_and_why() {
    let mut r = runner();
    r.extras = Extras::AskJudge {
        judge: Box::new(judge()),
    };
    let page = page(&r);
    let cells = table(&page, "runner-uj");
    let row: Vec<&str> = cells.rows[0]
        .cells
        .iter()
        .map(|c| c.value.as_str())
        .collect();
    assert_eq!(
        row,
        [
            "ship_deploy",
            "repo",
            "4",
            "3",
            "66.7% [20.8-93.9]",
            "1",
            "yes",
            "3",
            "25%"
        ]
    );
    assert_eq!(cells.rows[1].cells[0].value, "(no type)");
    let s = markdown(&page);
    for want in [
        "Answered 7d: 25%",
        "Would answer 7d: 40%",
        "Right 7d: 91%",
        "\"CI green\" tests pass",
        "knowledge: only you know it",
        "which login?",
    ] {
        assert!(s.contains(want), "{want:?} missing from\n{s}");
    }
    let v = table(&page, VERDICTS_ID);
    assert_eq!(v.pre, VERDICTS_PRE);
    assert_eq!(v.rows[0].cells[6].tone, Tone::Bad, "a wrong call is red");

    let mut j = judge();
    j.cells.clear();
    j.prompt_sha.clear();
    let v0 = j.verdicts[0].clone();
    j.verdicts = vec![v0; PAGE_ROWS + 3];
    r.extras = Extras::AskJudge { judge: Box::new(j) };
    let page = runner_page(&r, &RunnerOpts::default(), NOW);
    let s = markdown(&page);
    assert!(s.contains("No verdicts under prompt none."), "{s}");
    assert_eq!(table(&page, VERDICTS_ID).rows.len(), PAGE_ROWS);
}

#[test]
fn the_dispatch_judges_tiles_count_each_verdict_and_its_table_heads_defined() {
    let page = page(&runner());
    let s = markdown(&page);
    for want in [
        "- dispatch: 2, 9+ in 7d",
        "- skip: 0, 4+ in 7d",
        "- STARTED: 2, sessions, 24h",
        "| defined |",
    ] {
        assert!(s.contains(want), "{want:?} missing from\n{s}");
    }
}

#[test]
fn a_page_cuts_each_list_to_its_page_under_its_keys() {
    let mut r = runner();
    r.runs = (0..25)
        .map(|i| Job {
            ok: Some(true),
            result: "WORKED".into(),
            started: Some(NOW - i * 60),
            ..Job::new(Source::Agentctl, "dream", State::Done)
        })
        .collect();
    let q = [("urpg".to_string(), "2".to_string())].into();
    let o = RunnerOpts::of(&q, 10);
    let page = runner_page(&r, &o, NOW);
    let t = table(&page, "runner-ur");
    assert_eq!(t.rows.len(), 10);
    assert_eq!(t.view.as_ref().map(|v| v.total), Some(25));
    assert_eq!(runs_shown(&r, &o)[0].started, Some(NOW - 600));
}

#[test]
fn each_tables_columns_are_its_rows_columns() {
    // A view's chips, sorts and facets name a row's COLUMNS; the web keeps only the columns it
    // names, so a table's keys must be its row's.
    let mut r = runner();
    r.extras = Extras::AskJudge {
        judge: Box::new(judge()),
    };
    let f = fleet();
    let list = runners_page(&f, &View::default(), NOW);
    let mut page = runner_page(&r, &RunnerOpts::default(), NOW);
    r.extras = Extras::Ingest {
        counts_7d: [("filed".to_string(), 3)].into(),
        steps: vec![Step {
            ts: "2026-11-06T09:00:00Z".into(),
            verb: "filed".into(),
            from: "inbox".into(),
            text: Shown::note("a scheduled docker prune"),
            ..Default::default()
        }],
        partial: false,
    };
    page.extend(runner_page(&r, &RunnerOpts::default(), NOW));
    page.extend(list);
    let want: [(&str, &[&str]); 8] = [
        (RUNNERS_ID, Who::COLUMNS),
        ("runner-ur", Job::COLUMNS),
        ("runner-ua", Outcome::COLUMNS),
        ("runner-uc", Call::COLUMNS),
        ("runner-ue", Score::COLUMNS),
        ("runner-uj", super::super::Cell::COLUMNS),
        ("runner-us", Step::COLUMNS),
        (VERDICTS_ID, AskVerdict::COLUMNS),
    ];
    for (id, columns) in want {
        let t = table(&page, id);
        for c in &t.cols {
            assert!(
                columns.contains(&c.key),
                "{id}: {} is not a column of {columns:?}",
                c.key
            );
        }
    }
    let viewed: Vec<&str> = tables(&page)
        .iter()
        .filter(|t| t.view.is_some())
        .map(|t| t.id)
        .collect();
    for id in viewed {
        assert!(
            want.iter().any(|(w, _)| *w == id),
            "{id} has a view and no check"
        );
    }
}

#[test]
fn every_table_with_no_view_has_a_lead_so_a_phone_draws_it_as_cards() {
    // The web draws a view-less table as phone cards only when a column leads (`lead` or the
    // role PhoneTable::roled gives), so one with none scrolls sideways on a phone.
    let mut r = runner();
    let mut page = runner_page(&r, &RunnerOpts::default(), NOW);
    r.extras = Extras::AskJudge {
        judge: Box::new(judge()),
    };
    page.extend(runner_page(&r, &RunnerOpts::default(), NOW));
    page.extend(runners_page(&fleet(), &View::default(), NOW));
    for t in tables(&page)
        .iter()
        .filter(|t| t.view.is_none() && !t.rows.is_empty())
    {
        let keys: Vec<&str> = t.cols.iter().map(|c| c.key).collect();
        assert!(
            t.cols.iter().any(|c| c.lead || c.role == "lead"),
            "table {:?} (columns {keys:?}) has no view and no lead column",
            t.id
        );
    }
}

#[test]
fn an_intake_steps_id_and_the_row_it_became_open_the_task_page() {
    let filed = Step {
        verb: "filed".into(),
        text: Shown::note("fix the thing"),
        id: Some("ar-9".into()),
        row: Some(Shown::name("fix the thing on the hub")),
        ..Default::default()
    };
    let r = step_row(&filed, NOW);
    let href = |run: &Run| run.href.clone();
    assert_eq!(
        href(&r.cells[1].more[0]).as_deref(),
        Some("#projects/rows/ar-9")
    );
    assert_eq!(
        href(&r.cells[3].more[0]).as_deref(),
        Some("#projects/rows/ar-9")
    );
    let left = Step {
        verb: "left".into(),
        text: Shown::note("a line"),
        row: Some(Shown::name("a row")),
        ..Default::default()
    };
    assert!(
        step_row(&left, NOW).cells[3].more[0].href.is_none(),
        "no id links nothing"
    );
}

#[test]
fn runner_read_errors_and_partial_call_coverage_are_tiles() {
    let r = Runner {
        errors: vec![Shown::note("runs: unreadable")],
        ..runner()
    };
    let summary = summary(&r, NOW);
    let Part::Tiles { tiles } = &summary.parts[0] else {
        panic!("read errors have a tile");
    };
    assert_eq!(tiles[0].tone, Tone::Warn);
    assert_eq!(tiles[0].value.full(), "Error");
    assert_eq!(tiles[0].sub[0].text.full(), r.errors[0].full());
    let calls = calls(&r, &RunnerOpts::default(), NOW);
    let Part::Tiles { tiles } = &calls.parts[0] else {
        panic!("partial coverage has a tile");
    };
    assert_eq!(tiles[0].label.full(), "7d coverage");
    assert_eq!(tiles[0].tone, Tone::Warn);
    assert_eq!(tiles[0].value.full(), "Partial");
}
