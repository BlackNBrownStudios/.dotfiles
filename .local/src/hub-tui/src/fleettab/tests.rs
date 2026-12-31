use super::*;
use crate::fit::plain;
use hub_core::display::Shown;
use hub_core::fleet::runner::{Extras, Totals};
use hub_core::fleet::{
    AskVerdict, Call, Calls, Dispatch, Eval, Judge, JudgeWeek, Outcome, Registry, RunnerScore,
    Score, Verdict, Worker,
};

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

fn plain_lines(l: &[Line<'static>]) -> Vec<String> {
    l.iter().map(plain).collect()
}

fn list(f: &Fleet, t: &DataTable, w: usize) -> (Vec<String>, Vec<(&'static str, usize)>) {
    let (l, at) = runners(f, t, Palette { no_color: true }, NOW, w);
    (plain_lines(&l), at)
}

fn page_text(r: Result<&Runner, &String>, w: usize) -> Vec<String> {
    plain_lines(&runner(r, Palette { no_color: true }, NOW, w).0)
}

#[test]
fn the_list_is_hub_cores_runners_table() {
    let f = fixture();
    let s = list(&f, &DataTable::default(), 160).0.join("\n");
    for want in [
        "dispatch: unreadable",
        "RUNNERS (3)",
        "all 3  lead 1  deliver 0  observe 2  learn 0  maintain 0",
        "$4.50",
        "dream for",
        "lead runs the sessions",
        "inbox-triage",
    ] {
        assert!(s.contains(want), "{want:?} missing from\n{s}");
    }
    // The columns are hub-core's, in its order.
    let head = s
        .lines()
        .find(|l| l.to_lowercase().trim_start().starts_with("kind"))
        .expect("a column head")
        .to_lowercase();
    let at = |c: &str| {
        head.find(c)
            .unwrap_or_else(|| panic!("{c:?} not in {head}"))
    };
    assert!(
        at("who") < at("state") && at("state") < at("cost 24h"),
        "{head}"
    );
    // The accounts and the token folds are Costs' (coststab.rs, tokens.rs).
    for gone in ["CLAUDE ACCOUNTS", "WHERE THE TOKENS GO"] {
        assert!(!s.contains(gone), "{gone:?} is still on Runners\n{s}");
    }
}

#[test]
fn the_picked_row_is_the_line_the_page_names() {
    let f = fixture();
    let t = DataTable {
        sel: 1,
        ..Default::default()
    };
    let (l, at) = list(&f, &t, 160);
    let row = at
        .iter()
        .find(|(s, _)| *s == ROW)
        .expect("the row is named")
        .1;
    assert!(l[row].contains("idle-one"), "{:?}", l[row]);
}

#[test]
fn a_narrow_list_fits_and_names_its_row_under_the_wrapped_legend() {
    let mut f = fixture();
    f.legend = (0..6)
        .map(|i| Shown::note(&format!("kind{i} means a long thing")))
        .collect();
    let t = DataTable {
        sel: 2,
        ..Default::default()
    };
    let (l, at) = list(&f, &t, 40);
    for x in &l {
        assert!(x.chars().count() <= 40, "{x:?}");
    }
    let row = at.iter().find(|(s, _)| *s == ROW).unwrap().1;
    assert!(l[row].contains("inbox-triage"), "{:?}", l[row]);
}

#[test]
fn a_search_that_keeps_nothing_says_so() {
    let mut t = DataTable::default();
    t.view.q = "nothing-by-this-name".into();
    let s = list(&fixture(), &t, 120).0.join("\n");
    assert!(s.contains("no row matches"), "{s}");
}

#[test]
fn an_unreadable_runner_says_so_over_its_keys() {
    let e = "no runner named dream".to_string();
    let lines = page_text(Err(&e), 80);
    assert_eq!(lines[0], "no runner named dream");
    assert!(lines[1].contains("Esc all runners"));
}

#[test]
fn a_runner_page_is_hub_cores_sections_in_order() {
    let r = runner_fixture();
    let (_, at) = runner(Ok(&r), Palette { no_color: true }, NOW, 160);
    let ids: Vec<&str> = at.iter().map(|(s, _)| *s).collect();
    let want: Vec<&str> = hub_core::fleet::page::runner_page(&r, &Default::default(), NOW)
        .iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(ids, want);
    assert_eq!(ids.first(), Some(&"runner"));
    assert_eq!(ids.last(), Some(&"conf"));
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
                text: Shown::note("a scheduled docker prune"),
                ..Default::default()
            }],
            partial: false,
        },
    ] {
        r.extras = x;
        for l in page_text(Ok(&r), 40) {
            assert!(l.chars().count() <= 40, "{l:?}");
        }
    }
}
