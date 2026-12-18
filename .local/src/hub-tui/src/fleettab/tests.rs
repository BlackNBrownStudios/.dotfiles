use super::*;
use crate::fit::plain;
use hub_core::display::Shown;
use hub_core::fleet::{Call, Calls, JudgeWeek, Outcome, RunnerScore, Score, Verdict, Worker};

pub const NOW: i64 = 1_793_661_428;

fn who_row(tier: u8, name: &str, state: &str, under: &str) -> Who {
    Who {
        tier,
        kind: if tier == 1 { "lead" } else { "observe" }.into(),
        who: name.into(),
        state: state.into(),
        since: Some(NOW - 600),
        cost_24h: Some(4.5),
        cost_estimated: false,
        purpose: Shown::note(&format!("{name} for")),
        doing: Shown::note(&format!("{name} doing")),
        under: Shown::sub(under),
    }
}

/// The dispatch judge as the fleet reads show it.
fn dispatch_fixture() -> Dispatch {
    Dispatch {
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
    }
}

pub fn fixture() -> Fleet {
    Fleet {
        at: NOW,
        errors: vec![hub_core::display::Shown::note("dispatch: unreadable")],
        legend: Shown::notes(["lead runs the sessions", "observe reports"]),
        unled: Shown::default(),
        workers: vec![
            Worker {
                runner: "dream".into(),
                lane: "memory".into(),
                enabled: true,
                state: "idle".into(),
                last: Some(Outcome {
                    verdict: "FAILED".into(),
                    ok: Some(false),
                    at: Some(NOW - 600),
                    text: Shown::default(),
                }),
                runs_24h: 3,
                failed_24h: 1,
                why: Some(Outcome {
                    verdict: "FAILED".into(),
                    ok: Some(false),
                    at: Some(NOW - 600),
                    text: Shown::note("claude exited 1"),
                }),
                next: Some(NOW + 3600),
                score: Some(RunnerScore {
                    text: Shown::chip("81% kept"),
                    title: Shown::note("7d, 34 of 42 right, 0 pending, lessons-kept"),
                }),
                registry: Registry {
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
                        rules: vec![
                            Score {
                                judge_rule: "ship_deploy".into(),
                                verdicts: 9,
                                scored: 6,
                                precision: Some(100.0),
                                live: true,
                                ..Default::default()
                            },
                            Score {
                                judge_rule: "taste".into(),
                                verdicts: 31,
                                scored: 28,
                                false_defer_pct: Some(18.0),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                ..Default::default()
            },
            Worker {
                runner: "idle-one".into(),
                enabled: false,
                ..Default::default()
            },
        ],
        who: vec![
            who_row(1, "dream", "failed", "1 sessions"),
            who_row(2, "idle-one", "off", ""),
            who_row(2, "inbox-triage", "working", ""),
        ],
        dispatch: dispatch_fixture(),
        judge: Judge {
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
            cells: vec![
                hub_core::fleet::Cell {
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
                hub_core::fleet::Cell {
                    verdicts: 2,
                    pending: 2,
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
    }
}

fn lines(f: &Fleet, t: &DataTable, w: usize) -> Vec<String> {
    page(f, t, Palette { no_color: true }, NOW, w)
        .0
        .iter()
        .map(plain)
        .collect()
}

/// Both judges' counts and lists, as their runner pages' extras draw them; `filter` is one of `ASK_FILTERS`, for the answer judge's.
pub fn verdicts(f: &Fleet, filter: &str, p: Palette, now: i64, w: usize) -> Vec<Line<'static>> {
    let mut out = vec![dispatch_head(&f.dispatch, p, w)];
    out.extend(dispatch_list(&f.dispatch, p, now, w));
    out.push(Line::raw(""));
    out.push(judge_head(&f.judge, p, w));
    out.extend(judge_list(&f.judge, filter, FOLD_ROWS, p, now, w));
    out
}

/// The Runners table, then both judges' verdict lists drawn from the same read.
fn text(f: &Fleet, w: usize) -> String {
    let p = Palette { no_color: true };
    lines(f, &DataTable::default(), w)
        .into_iter()
        .chain(verdicts(f, "all", p, NOW, w).iter().map(plain))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_page_shows_the_one_table_and_no_accounts() {
    let s = text(&fixture(), 160);
    let runners = format!("RUNNERS  3 of 3 rows, {}", hub_core::costs::spend_badge());
    for want in [
        "dispatch: unreadable",
        runners.as_str(),
        "all 3  lead 1  deliver 0  observe 2  learn 0  maintain 0",
        "KIND",
        "FOR",
        "COST 24H",
        "$4.50",
        "dream for",
        "lead runs the sessions | observe reports",
        "1 sessions",
        "inbox-triage",
        "dispatch 2 (9+ in 7d)  skip 0 (4+ in 7d)  started 2  reaped 1",
        "prompt 60c840b  agree 3 (75% precision)",
        "land the fleet tab now?",
    ] {
        assert!(s.contains(want), "{want:?} missing from\n{s}");
    }
    // The accounts and the token folds are Costs' now (coststab.rs, tokens.rs).
    for gone in [
        "CLAUDE ACCOUNTS",
        "WHERE THE TOKENS GO",
        "WHAT LANGFUSE SEES",
    ] {
        assert!(!s.contains(gone), "{gone:?} is still on Runners\n{s}");
    }
    // The sessions are the Sessions inner tab's, so the runners table has no session columns.
    let head = s.lines().find(|l| l.starts_with("KIND")).unwrap();
    for gone in ["PROJECT", "ACTIVITY"] {
        assert!(
            !head.contains(gone),
            "{gone:?} is still a Runners column: {head}"
        );
    }
}

#[test]
fn a_search_narrows_the_runners() {
    let f = fixture();
    let names =
        |t: &DataTable| -> Vec<String> { shown(&f, t).iter().map(|r| r.who.clone()).collect() };
    assert_eq!(
        names(&DataTable::default()),
        ["dream", "idle-one", "inbox-triage"]
    );
    let mut q = DataTable::default();
    q.view.q = "inbox".into();
    assert_eq!(names(&q), ["inbox-triage"]);
}

#[test]
fn the_shepherd_page_shows_the_lease_and_each_line_due() {
    use hub_core::boards::DueLine;
    let d = Due {
        due: vec![
            DueLine {
                key: "k1".into(),
                role: "shepherd".into(),
                first_seen: (NOW - 900) as u64,
                ledger_line: "dotfiles-agent-3 stalled 40m".into(),
                unhandled: true,
            },
            DueLine {
                key: "k2".into(),
                role: String::new(),
                first_seen: 0,
                ledger_line: "trader-agent-1 landed #12".into(),
                unhandled: false,
            },
        ],
        lease_holder: Some("runner".into()),
        lease_at: Some((NOW - 120) as u64),
    };
    let card = || Card {
        flags: vec![Shown::note("stuck")],
        why: Shown::note("no pass for 3h"),
        now: Shown::note("pass 01234567 working, 5m:"),
        attach: "tmux attach -t sh".into(),
        last: Shown::note("last verdict WORKED for pass abcdefgh, 2h00m ago"),
        totals: Shown::note("last 24h: 4 passes"),
    };
    let p = Palette { no_color: true };
    let s = shepherd_page(&d, Some(&Ok(card())), p, NOW, 120)
        .iter()
        .map(plain)
        .collect::<Vec<_>>()
        .join("\n");
    for want in [
        "SHEPHERD  2 due, lease runner, taken 2m ago",
        "ROLE",
        "unhandled: dotfiles-agent-3 stalled 40m",
        "15m",
        "trader-agent-1 landed #12",
        "Reports > Rundowns",
        "PASS",
        "stuck",
        "no pass for 3h",
        "pass 01234567 working, 5m: tmux attach -t sh",
        "last verdict WORKED for pass abcdefgh, 2h00m ago",
        "last 24h: 4 passes",
    ] {
        assert!(s.contains(want), "{want:?} missing from\n{s}");
    }
    let none = shepherd_page(&Due::default(), None, p, NOW, 120)
        .iter()
        .map(plain)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        none.contains("0 due, no pass holds the lease")
            && none.contains("Nothing due.")
            && none.contains("Reading fleet-shepherd stats."),
        "{none}"
    );
    let failed = shepherd_page(&Due::default(), Some(&Err("exit 1".into())), p, NOW, 120)
        .iter()
        .map(plain)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        failed.contains("fleet-shepherd stats gave nothing: exit 1."),
        "{failed}"
    );
}

#[test]
fn a_held_runner_is_red_like_a_failed_one() {
    let p = Palette::default();
    let mut f = fixture();
    f.who[1] = who_row(2, "ask-judge", "held", "");
    let (out, _) = page(&f, &DataTable::default(), p, NOW, 160);
    let span = |word: &str| {
        out.iter()
            .flat_map(|l| l.spans.iter())
            .find(|s| s.content.trim() == word)
            .map(|s| s.style)
            .unwrap()
    };
    assert_eq!(span("held"), p.bad());
    assert_eq!(span("failed"), span("held"));
}

#[test]
fn the_selected_row_is_the_reversed_one() {
    let p = Palette { no_color: true };
    let f = fixture();
    let t = DataTable {
        sel: 1,
        ..Default::default()
    };
    let (out, sel) = page(&f, &t, p, NOW, 160);
    let at = out
        .iter()
        .position(|l| plain(l).contains("idle-one"))
        .unwrap();
    assert_eq!(out[at].style, p.sel());
    assert_ne!(out[at - 1].style, p.sel());
    assert_eq!(sel, Some(at), "the line it names is the reversed one");
}

#[test]
fn the_sessions_no_lead_oversees_are_a_line_over_the_table() {
    let mut f = fixture();
    assert!(
        !text(&f, 100).contains("no lead oversees"),
        "none unled, no line"
    );
    f.unled = Shown::note("2 sessions no lead oversees (no tier 1 runner has OVERSEES=sessions); the Sessions table lists them");
    let l = lines(&f, &DataTable::default(), 40);
    let at = l
        .iter()
        .position(|x| x.starts_with("2 sessions no lead"))
        .expect("the line shows");
    assert!(
        l[at + 1].starts_with("oversees") || l[at].contains("oversees"),
        "wrapped, not clipped: {l:?}"
    );
    assert!(l.iter().any(|x| x.contains("table lists them")), "{l:?}");
}

#[test]
fn the_selected_line_counts_the_wrapped_legend_and_chips_above_the_rows() {
    // A narrow pane wraps the legend and the chip line onto several lines each: the line the
    // page names for the selection is still the reversed row's.
    let p = Palette { no_color: true };
    let mut f = fixture();
    f.legend = (0..6)
        .map(|i| Shown::note(&format!("kind{i} means a long thing")))
        .collect();
    let t = DataTable {
        sel: 2,
        ..Default::default()
    };
    let (out, sel) = page(&f, &t, p, NOW, 40);
    let at = sel.expect("rows");
    assert_eq!(out[at].style, p.sel());
    assert!(at > 6, "the wrapped legend sits above: {at}");
    let mut none = DataTable::default();
    none.view.q = "nothing-matches".into();
    assert_eq!(page(&f, &none, p, NOW, 40).1, None, "no row, no line");
}

#[test]
fn a_narrow_runners_page_fits() {
    for l in lines(&fixture(), &DataTable::default(), 40) {
        assert!(l.chars().count() <= 40, "{l:?}");
    }
}

#[test]
fn a_search_that_keeps_nothing_says_so() {
    let mut t = DataTable::default();
    t.view.q = "nothing-matches".into();
    let l = lines(&fixture(), &t, 160);
    assert!(l.iter().any(|l| l.contains("No runner matches")), "{l:#?}");
}

#[test]
fn an_empty_fleet_says_so() {
    let s = text(&Fleet::default(), 100);
    for want in [
        "No runners without a timer",
        "No verdicts yet.",
        "No verdicts here.",
        "agree 0  disagree 0",
    ] {
        assert!(s.contains(want), "{want:?} missing from\n{s}");
    }
}

#[test]
fn the_verdict_list_says_what_the_judge_said_and_why_under_each_filter() {
    let p = Palette { no_color: true };
    let list = |filter| {
        verdicts(&fixture(), filter, p, NOW, 200)
            .iter()
            .map(plain)
            .collect::<Vec<_>>()
            .join("\n")
    };
    let all = list("all");
    for want in [
        "7d: 25% answered, 40% would answer, 91% right",
        "[all] answered would answer passed wrong",
        "ship_deploy",
        "\"CI green\" tests pass",
        "knowledge: only you know it",
    ] {
        assert!(all.contains(want), "{want:?} missing from\n{all}");
    }
    let passed = list("passed");
    assert!(
        passed.contains("which login?") && !passed.contains("land the fleet tab"),
        "{passed}"
    );
    assert!(list("wrong").contains("land the fleet tab"));
    assert!(list("answered").contains("No verdicts here."));
}

/// dream's page: two runs (one failed), a status with a retry in its detail, an activity
/// line, calls in both windows, and fleet-dispatch's verdicts as its extras block.
pub fn runner_fixture() -> Runner {
    use hub_core::fleet::runner::{ConfLine, Day, PageCalls};
    use hub_core::jobs::{Job, Source, State};
    let f = fixture();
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
        registry: f.workers[0].registry.clone(),
        conf: vec![
            ConfLine {
                key: "MODEL".into(),
                setting: "claude-opus-5-5".into(),
            },
            ConfLine {
                key: "DETAIL".into(),
                setting: "dispatch-verdicts".into(),
            },
        ],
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
        runs_older: 0,
        failed_total: 1,
        days: vec![Day {
            day: "11-06".into(),
            runs: 2,
            failed: 1,
        }],
        calls: PageCalls {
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
            recent: vec![],
        },
        extras: Extras::DispatchVerdicts {
            dispatch: Box::new(f.dispatch.clone()),
        },
        ..Default::default()
    }
}

fn page_text(r: Option<&Result<Runner, String>>, w: usize) -> Vec<String> {
    runner_page("dream", r, Palette { no_color: true }, NOW, w)
        .iter()
        .map(plain)
        .collect()
}

#[test]
fn a_lanes_instructions_come_last_wrapped_to_the_pane_and_another_runner_has_none() {
    let s = page_text(Some(&Ok(runner_fixture())), 60).join("\n");
    assert!(!s.contains("INSTRUCTIONS"), "{s}");
    let long = "word ".repeat(30);
    let r = Runner {
        prompt_md: format!("=== dream ===\nmodel: sonnet\n\n{long}\n"),
        ..runner_fixture()
    };
    let lines = page_text(Some(&Ok(r)), 60);
    let at = lines
        .iter()
        .position(|l| l.starts_with("INSTRUCTIONS  judge-eval prompts dream"))
        .unwrap_or_else(|| panic!("{}", lines.join("\n")));
    assert!(at > lines.iter().position(|l| l.starts_with("CONF")).unwrap());
    let body = &lines[at + 1..];
    assert_eq!(body[..3], ["  === dream ===", "  model: sonnet", "  "]);
    assert!(body.iter().all(|l| l.chars().count() <= 60), "{body:?}");
    let words: usize = body[3..].iter().map(|l| l.matches("word").count()).sum();
    assert_eq!(words, 30, "a long line wraps, never clips: {body:?}");
}

#[test]
fn a_runner_page_puts_its_summary_first_then_runs_status_calls_registry_extras_and_conf() {
    let lines = page_text(Some(&Ok(runner_fixture())), 160);
    let s = lines.join("\n");
    assert!(lines[0].starts_with("DREAM  memory  [ ] runner"), "{s}");
    assert!(
        lines[2].contains("idle | next ") && lines[2].contains("14d: 2 runs, 1 failed"),
        "{s}"
    );
    assert!(lines[2].contains("24h: 14 calls, 1 errors, $0.12"), "{s}");
    let at = |want: &str| {
        lines
            .iter()
            .position(|l| l.contains(want))
            .unwrap_or_else(|| panic!("{want:?} missing from\n{s}"))
    };
    let order = [
        "status: retry 17:30",
        "RUNS  14 days of runs.jsonl",
        "runs/failed by day: 11-06 2/1",
        "STATUS",
        "WORKED promoted 3 lessons",
        "CALLS",
        "REGISTRY",
        "trigger *-*-* 03:00:00",
        "DISPATCH JUDGE",
        "fix the flaky bats test",
        "CONF",
        "DETAIL=dispatch-verdicts",
    ];
    let seen: Vec<usize> = order.iter().map(|w| at(w)).collect();
    assert!(
        seen.windows(2).all(|x| x[0] < x[1]),
        "out of order {seen:?}\n{s}"
    );
    assert!(s.contains("FAILED"), "{s}");
    let calls = &lines[at("CALLS") + 1..at("CALLS") + 4].join("\n");
    assert!(
        calls.contains("865k") && calls.contains("90+"),
        "the 7d row is a floor\n{calls}"
    );
    assert!(!s.contains("no run in 14 days"), "{s}");
}

#[test]
fn a_runner_with_no_runs_says_no_run_in_14_days_not_an_error() {
    let r = Runner {
        runner: "dream".into(),
        enabled: true,
        state: "idle".into(),
        ..Default::default()
    };
    let lines = page_text(Some(&Ok(r)), 100);
    let s = lines.join("\n");
    assert!(s.contains("  no run in 14 days"), "{s}");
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
    let s = page_text(Some(&Ok(call)), 100).join("\n");
    assert!(
        s.contains("no run in 14 days (called by fleet-dispatch; its calls are below)"),
        "{s}"
    );
}

#[test]
fn a_running_row_is_not_counted_as_an_older_run() {
    use hub_core::jobs::{Job, Source, State};
    let mut r = runner_fixture();
    let running = Job {
        started: Some(NOW - 60),
        ..Job::new(Source::Agentctl, "dream", State::Running)
    };
    r.runs.insert(0, running);
    let s = page_text(Some(&Ok(r.clone())), 160).join("\n");
    assert!(s.contains("running") && !s.contains("older"), "{s}");
    r.runs_older = 3;
    let s = page_text(Some(&Ok(r)), 160).join("\n");
    assert!(s.contains("+3 older"), "{s}");
}

#[test]
fn a_page_still_reading_or_unreadable_says_so() {
    assert_eq!(page_text(None, 80), ["Reading dream..."]);
    let lines = page_text(Some(&Err("no runner named dream".into())), 80);
    assert_eq!(lines[0], "no runner named dream");
    assert!(lines[1].contains("Esc all runners"));
}

#[test]
fn sentinels_page_counts_its_watches_and_sends_them_to_alerts() {
    let mut r = runner_fixture();
    let watch = |state: &str| hub_core::fleet::runner::Watch {
        watch: "dream".into(),
        state: state.into(),
        ..Default::default()
    };
    r.extras = Extras::sentinel(vec![watch("TRIP"), watch("OK")]);
    let lines = page_text(Some(&Ok(r)), 120);
    assert!(
        lines.contains(&"WATCHES  2 watches, 1 tripped: Alerts, Watches".to_string()),
        "{lines:?}"
    );
    assert!(!lines.iter().any(|l| l.contains("LAST RUN")), "{lines:?}");
}

#[test]
fn the_answer_judges_page_tables_each_type_at_each_level_as_judge_eval_scores_it() {
    let mut r = runner_fixture();
    r.extras = Extras::AskJudge {
        judge: Box::new(fixture().judge),
    };
    let lines = page_text(Some(&Ok(r.clone())), 160);
    let s = lines.join("\n");
    let head = lines
        .iter()
        .position(|l| l.contains("TYPE") && l.contains("AUDITED"));
    let head = head.unwrap_or_else(|| panic!("{s}"));
    assert!(lines[head].contains("PREC [95%]"), "{s}");
    let row = &lines[head + 1];
    for want in ["ship_deploy", "repo", "66.7% [20.8-93.9]", "yes", "25%"] {
        assert!(row.contains(want), "{want}: {row}");
    }
    // A verdict with no type or level is its own cell, never folded into another.
    assert!(lines[head + 2].contains("(no type)"), "{s}");
    // It sits between the judge's counts and its verdict list.
    let judge = lines
        .iter()
        .position(|l| l.starts_with("ANSWER JUDGE"))
        .unwrap();
    let list = lines.iter().position(|l| l.contains("7d:")).unwrap();
    assert!(judge < head && head < list, "{s}");

    if let Extras::AskJudge { judge } = &mut r.extras {
        judge.cells.clear();
    }
    let lines = page_text(Some(&Ok(r.clone())), 160);
    assert!(
        lines
            .iter()
            .any(|l| l.contains("no verdicts under prompt 60c840b")),
        "{lines:?}"
    );
    // No prompt reads "none", as the counts line above it does.
    if let Extras::AskJudge { judge } = &mut r.extras {
        judge.prompt_sha.clear();
    }
    let lines = page_text(Some(&Ok(r.clone())), 160);
    assert!(
        lines
            .iter()
            .any(|l| l.trim_end().ends_with("no verdicts under prompt none")),
        "{lines:?}"
    );
    // The page lists the newest `PAGE_ROWS` of every verdict it is sent.
    if let Extras::AskJudge { judge } = &mut r.extras {
        let v = judge.verdicts[0].clone();
        judge.verdicts = vec![v; runner::PAGE_ROWS + 3];
    }
    let lines = page_text(Some(&Ok(r)), 160);
    let rows = lines
        .iter()
        .filter(|l| l.contains("land the fleet tab"))
        .count();
    assert_eq!(rows, runner::PAGE_ROWS, "{lines:?}");
    assert!(lines.iter().any(|l| l.trim() == "+3 older"), "{lines:?}");
}

#[test]
fn a_narrow_runner_page_fits() {
    let mut r = runner_fixture();
    for x in [
        Extras::None,
        r.extras.clone(),
        Extras::AskJudge {
            judge: Box::new(fixture().judge),
        },
        Extras::sentinel(vec![hub_core::fleet::runner::Watch {
            watch: "claude-spend-hourly".into(),
            state: "TRIP".into(),
            severity: "high".into(),
            since: Some(NOW - 600),
            ..Default::default()
        }]),
        Extras::Ingest {
            counts_7d: [("filed".to_string(), 3)].into(),
            steps: vec![hub_core::outbox::Step {
                ts: "2026-11-06T09:00:00Z".into(),
                verb: "filed".into(),
                from: "inbox".into(),
                to: "agent-runtime".into(),
                text: hub_core::display::Shown::note("a scheduled docker prune"),
                ..Default::default()
            }],
            partial: false,
        },
    ] {
        r.extras = x;
        for l in page_text(Some(&Ok(r.clone())), 40) {
            assert!(l.chars().count() <= 40, "{l:?}");
        }
    }
}

#[test]
fn the_dispatch_table_heads_its_judge_column_defined() {
    let p = Palette { no_color: true };
    for w in [60, 160] {
        let s = verdicts(&fixture(), "all", p, NOW, w)
            .iter()
            .map(plain)
            .collect::<Vec<_>>()
            .join("\n");
        let head = s.lines().find(|l| l.starts_with("WHEN")).unwrap();
        assert!(!head.contains("CLEAR"), "{s}");
        if w == 160 {
            assert!(head.contains("DEFINED"), "{s}");
            assert!(s.lines().any(|l| l.contains("yes")), "{s}");
        }
    }
}
