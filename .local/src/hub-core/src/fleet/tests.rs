use super::dispatch::IMPORT_LATE;
use super::registry::{trigger, RECENT_CALLS};
use super::workers::usual;
use super::*;
use crate::jobs::Source;
use crate::table::View;

const T: i64 = 1_762_200_000; // 2025-11-03T12:00:00-08:00

fn conf(name: &str, enabled: bool) -> Conf {
    Conf {
        runner: name.into(),
        enabled,
        ..Default::default()
    }
}

#[test]
fn a_standing_hold_is_read_from_the_runner_dir_and_none_without_held_since() {
    let dir = std::env::temp_dir().join(format!("hub-fleet-held-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(read_held(&dir), None);
    std::fs::write(dir.join("held_since"), "1793992126\n").unwrap();
    std::fs::write(dir.join("held_why"), "at its budget cap").unwrap();
    assert_eq!(
        read_held(&dir),
        Some((1_793_992_126, "at its budget cap".to_string()))
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn timestamps_with_and_without_a_colon_in_the_offset() {
    assert_eq!(ts("2026-11-02T15:17:08-08:00"), Some(1_793_661_428));
    assert_eq!(ts("2026-11-02T15:17:08-0800"), Some(1_793_661_428));
    assert_eq!(ts("yesterday"), None);
}

#[test]
fn a_conf_names_the_extras_block_its_page_draws() {
    let c = parse_conf(
        "dj",
        "DETAIL=dispatch-verdicts\n",
        "/home/k",
        Path::new("/st"),
        true,
    );
    assert_eq!(c.extras_block, "dispatch-verdicts");
}

#[test]
fn a_conf_reads_its_keys_and_defaults_the_rest() {
    let c = parse_conf(
            "brief",
            "# a comment\nNAME=brief\nLANE=observe\nDESCRIPTION='Morning briefing'\nSCHEDULE='*-*-* 06:45:00'\nINBOX=\"$HOME/.local/state/agentctl/brief\"\n",
            "/home/k",
            Path::new("/st"),
        true,
        );
    assert_eq!(c.lane, "observe");
    assert_eq!(c.description, "Morning briefing");
    assert_eq!(c.schedule, "*-*-* 06:45:00");
    assert_eq!(
        c.inbox,
        PathBuf::from("/home/k/.local/state/agentctl/brief")
    );
    assert_eq!(c.extras_block, "", "no DETAIL= is no extras block");
    assert!(
        !c.instructed(),
        "no SCORE or PROMPT: judge-eval lists no such lane"
    );
    let lane = |text: &str| parse_conf("j", text, "/home/k", Path::new("/st"), true);
    assert!(lane("SCORE=ask-answers\n").instructed());
    let p = lane("PROMPT=\"$HOME/p.md\"\n");
    assert_eq!(p.prompt_path, "/home/k/p.md");
    let off = parse_conf("x", "ENABLED=yes\n", "/home/k", Path::new("/st"), false);
    assert!(
        !off.enabled,
        "the settings layer's answer, not the conf's line"
    );
    assert_eq!(
        off.inbox,
        PathBuf::from("/st/x"),
        "INBOX defaults to <state>/<name>"
    );
}

#[test]
fn an_activity_line_parses() {
    let o =
        parse_activity("[2026-11-03T19:48:08-08:00] outcome=NOOP interactive shepherd live (3m)")
            .unwrap();
    assert_eq!(o.verdict, "NOOP");
    assert_eq!(o.ok, Some(true));
    assert_eq!(o.text, "interactive shepherd live (3m)");
    assert_eq!(o.at, ts("2026-11-03T19:48:08-08:00"));
    assert_eq!(
        parse_activity("[2026-11-03T19:48:08-08:00] outcome=BLOCKED")
            .unwrap()
            .ok,
        None
    );
    assert!(parse_activity("free text").is_none());
}

#[test]
fn the_ledger_aggregates_per_runner() {
    let line = |name: &str, fin: i64, result: &str, outcome: &str| {
        format!(
            r#"{{"name":"{name}","invocation":"abc","started":{},"finished":{fin},"result":"{result}","exit":"1","outcome":"{outcome}","out":[0,1],"err":[0,1]}}"#,
            fin - 30
        )
    };
    let ledger = [
        line("dream", T - 3 * DAY, "success", "WORKED"),
        line("dream", T - 3600, "success", "NOOP"),
        line("dream", T - 600, "exit-code", ""),
        line("sentinel", T - 2 * DAY, "success", "WORKED"),
        line("sentinel", T - 120, "success", "STALLED"),
        line("retired", T - 60, "success", "WORKED"),
    ]
    .join("\n");
    let (mut runs, bad) = jobs::parse_agentctl_ledger(&ledger, T - WEEK);
    assert_eq!(bad, 0);
    let mut live = Job::new(jobs::Source::Agentctl, "sentinel", State::Running);
    live.started = Some(T - 5);
    runs.push(live);
    let activity = HashMap::from([(
        "idle".to_string(),
        parse_activity("[2026-11-03T10:00:00-08:00] outcome=NOOP nothing to do").unwrap(),
    )]);
    let timers = HashMap::from([("agentctl@dream.service".to_string(), T + 900)]);
    let w = workers(
        vec![
            conf("sentinel", true),
            conf("off", false),
            conf("dream", true),
            conf("idle", true),
        ],
        &runs,
        &activity,
        &timers,
        T,
    );
    let names: Vec<_> = w.iter().map(|w| w.runner.as_str()).collect();
    assert_eq!(
        names,
        ["dream", "sentinel", "idle", "off"],
        "no row for a retired runner; a failure in 24h comes first"
    );

    let dream = &w[0];
    assert_eq!(
        (dream.runs_24h, dream.failed_24h),
        (2, 1),
        "the 3-day-old run is out of the day"
    );
    let last = dream.last.as_ref().unwrap();
    assert_eq!(
        (last.verdict.as_str(), last.ok, last.at),
        ("exit-code exit=1", Some(false), Some(T - 600))
    );
    assert_eq!(dream.next, Some(T + 900));
    assert_eq!(dream.running_since, None);

    let s = &w[1];
    assert_eq!((s.runs_24h, s.failed_24h), (1, 1), "STALLED is a failure");
    assert_eq!(s.running_since, Some(T - 5));
    assert_eq!(s.last.as_ref().unwrap().verdict, "STALLED");

    let idle = &w[2];
    assert_eq!(idle.runs_24h, 0);
    assert_eq!(
        idle.last.as_ref().unwrap().verdict,
        "NOOP",
        "no run in the week: its activity line"
    );
    assert_eq!(idle.why.as_ref().unwrap().text, "nothing to do");
    assert!(w[3].last.is_none() && w[3].next.is_none());
}

#[test]
fn verdicts_count_by_window() {
    let v = |verdict: &str, at: &str| {
        format!(
            r#"{{"project":"p","key":"k {at}","tier":3,"clear":true,"verdict":"{verdict}","reason":"r","at":"{at}"}}"#
        )
    };
    let text = [
            v("skip", "2025-10-20T12:00:00-08:00"),
            v("dispatch", "2025-10-30T12:00:00-08:00"),
            v("skip", "2025-11-03T01:00:00-08:00"),
            v("failed", "2025-11-03T11:00:00-08:00"),
            "not json".to_string(),
            r#"{"project":"p","key":"k","verdict":"skip","tier":null,"clear":null,"at":"2025-11-03T11:30:00-08:00"}"#.to_string(),
        ]
        .join("\n");
    let d = verdicts(&[(text.clone(), false)], T);
    assert_eq!(
        d.counts_24h,
        BTreeMap::from([("failed".into(), 1), ("skip".into(), 2)])
    );
    assert_eq!(
        d.counts_7d,
        BTreeMap::from([
            ("dispatch".into(), 1),
            ("failed".into(), 1),
            ("skip".into(), 2)
        ])
    );
    assert!(!d.partial);
    assert_eq!(d.recent.len(), 5);
    assert_eq!(
        d.recent[0].tier, None,
        "newest first; a null tier stays null"
    );
    assert_eq!(d.recent[1].verdict, "failed");
    assert_eq!(
        d.recent[0].owner, "",
        "a record with no owner reads as empty, not a failed line"
    );
    let held = r#"{"project":"p","owner":"human","key":"k","verdict":"skip","rule":"hold","at":"2025-11-03T11:40:00-08:00","exit":"hold"}"#;
    let d2 = verdicts(&[(held.to_string(), false)], T);
    assert_eq!(
        d2.recent[0].owner, "human",
        "an old record's `exit` stamp is ignored"
    );
    assert!(
        !verdicts(&[(text.clone(), true)], T).partial,
        "the cut tail still reaches past the week"
    );
    assert!(
        verdicts(
            &[(text.lines().skip(2).collect::<Vec<_>>().join("\n"), true)],
            T
        )
        .partial
    );
}

#[test]
fn the_partial_flag_is_judged_per_machine() {
    let v = |at: &str| format!(r#"{{"project":"p","key":"k","verdict":"skip","at":"{at}"}}"#);
    // A cut busy host inside the week is partial though a quiet host or the adopted tail reaches past it;
    // only the old adopted tail being cut is not.
    let (old, recent) = (
        v("2025-10-20T12:00:00-08:00"),
        v("2025-11-03T01:00:00-08:00"),
    );
    assert!(verdicts(&[(recent.clone(), true), (old.clone(), false)], T).partial);
    assert!(!verdicts(&[(recent, false), (old, true)], T).partial);
}

#[test]
fn dispatch_events_count_by_verb_since_a_time() {
    let text = r#"{"ts":"2026-11-02T10:39:00-08:00","action":"started","from":"a","stage":"dispatch"}
{"ts":"2026-11-03T09:00:00-08:00","action":"started","from":"b","stage":"dispatch"}
{"ts":"2026-11-03T09:00:00-08:00","action":"reaped","from":"c","stage":"dispatch"}
{"ts":"2026-11-03T09:01:00-08:00","action":"skipped","from":"c","stage":"dispatch"}
{"ts":"2026-11-03T16:09:00-08:00","action":"promoted","from":"d","stage":"promote"}
{"ts":"2026-11-03T16:10:00-08:00","action":"settled","from":"d","stage":"land"}
{"ts":"2026-11-03T16:11:00-08:00","action":"item-moved","from":"d","stage":"queue"}
free text"#;
    assert_eq!(
        dispatch_counts(text, ts("2026-11-03T09:00:00-08:00").unwrap()),
        BTreeMap::from([
            ("filled".into(), 1),
            ("reaped".into(), 1),
            ("settled".into(), 1),
            ("started".into(), 1)
        ])
    );
}

#[test]
fn the_answer_judge_tiles_are_judge_evals_numbers() {
    let json = r#"{"at":1,"agents":[
          {"agent":"ask-judge","prompt_sha":"60c840b1234","total":{"verdicts":9,"tp":2,"fp":1,"fn":3,"tn":1,
            "deferred":4,"pending":1,"unscorable":2,"precision":66.7,"kappa":0.12},
           "week":{"live_pct":25.0,"coverage":40.0,"precision":90.0},
           "verdicts":[{"id":"Ab1","project":"p","question":"q?","judge":"yes","reason":"because",
             "you":"no","rule":"r","type":"ship_deploy","said":"would answer","score":"wrong","at":1700000000},
             {"id":"Ab2","said":"passed","score":"needless","at":null}],
           "cells":[{"type":"ship_deploy","level":"repo","verdicts":3,"errors":0,"tp":2,"fp":1,"scored":3,"pending":0,
             "precision":66.7,"precision_lo":20.8,"precision_hi":93.9,"live":true,"audited":3,"level_raised_pct":33.3},
             {"type":"","level":"","verdicts":1,"scored":0,"pending":1,"precision":null,"precision_lo":null,
              "precision_hi":null,"live":false,"audited":0,"level_raised_pct":0}]}]}"#;
    let (j, evals, _) = judges(json).unwrap();
    assert_eq!(evals["ask-judge"].prompt_sha, "60c840b");
    assert_eq!(
        (j.agree, j.disagree, j.deferred, j.pending, j.unscored),
        (2, 1, 4, 1, 2)
    );
    assert_eq!((j.precision, j.kappa), (Some(66.7), Some(0.12)));
    assert_eq!(j.prompt_sha, "60c840b");
    assert_eq!(j.week.live_pct, Some(25.0));
    let v = &j.verdicts[0];
    assert_eq!(
        (v.kind.as_str(), v.you.full(), v.at),
        ("ship_deploy", "no", Some(1_700_000_000))
    );
    // Each cell is judge-eval's, untouched: nothing here recounts it.
    let c = &j.cells[0];
    assert_eq!(
        (
            c.kind.as_str(),
            c.level.as_str(),
            c.verdicts,
            c.scored,
            c.audited,
            c.live
        ),
        ("ship_deploy", "repo", 3, 3, 3, true)
    );
    assert_eq!(
        (
            c.precision,
            c.precision_lo,
            c.precision_hi,
            c.level_raised_pct
        ),
        (Some(66.7), Some(20.8), Some(93.9), Some(33.3))
    );
    assert_eq!((j.cells[1].precision, j.cells[1].pending), (None, 1));
    for (filter, want) in [
        ("all", 2),
        ("would answer", 1),
        ("passed", 1),
        ("answered", 0),
        ("wrong", 1),
    ] {
        assert_eq!(
            j.verdicts.iter().filter(|v| v.shown(filter)).count(),
            want,
            "{filter}"
        );
    }
}

#[test]
fn the_verdict_tiles_count_every_verdict_past_the_page() {
    let v = |said: &str, score: &str, question: &str| AskVerdict {
        state: said.into(),
        score: score.into(),
        question: Shown::note(question),
        ..Default::default()
    };
    let mut j = Judge {
        verdicts: (0..55)
            .map(|_| v("would answer", "wrong", "ship it?"))
            .collect(),
        ..Default::default()
    };
    j.verdicts
        .extend((0..5).map(|_| v("passed", "-", "deploy now?")));
    let mut cut = j.clone();
    cut.view(&View::new::<AskVerdict>("", "wrong", "", ""), 6, 10);
    assert_eq!(cut.verdicts.len(), 5, "page 6 holds the last 5 of 55");
    let t = cut.table.as_ref().unwrap();
    assert_eq!((t.total, t.shown), (60, 55));
    assert_eq!(t.pager.map(|p| (p.page, p.pages)), Some((6, 6)));
    let n = |name: &str| t.states.iter().find(|c| c.state == name).unwrap();
    assert_eq!(
        [
            ASK_FILTERS[0],
            ASK_FILTERS[2],
            ASK_FILTERS[3],
            ASK_FILTERS[4]
        ]
        .map(|f| n(f).n),
        [60, 55, 5, 55]
    );
    assert_eq!(n("wrong").tone, Some(crate::vocab::Level::Bad));
    assert_eq!(n("answered").n, 0);
    // a word searches the question
    j.view(&View::new::<AskVerdict>("deploy", "", "", ""), 1, 10);
    assert_eq!(j.verdicts.len(), 5);
    assert!(j.table.unwrap().pager.is_none(), "one page is not paged");
}

#[test]
fn the_dispatch_verdicts_are_a_table_a_chip_a_facet_and_a_word_each_keep_their_rows() {
    let v = |project: &str, verdict: &str, key: &str, ts: i64| Verdict {
        project: project.into(),
        verdict: verdict.into(),
        key: key.into(),
        ts,
        ..Default::default()
    };
    let mut d = Dispatch {
        recent: vec![
            v("dotfiles", "dispatch", "fix the flaky test", 30),
            v("dotfiles", "skip", "write the docs", 20),
            v("game", "skip", "paint the sky", 10),
        ],
        ..Default::default()
    };
    let keys = |d: &Dispatch| d.recent.iter().map(|x| x.key.clone()).collect::<Vec<_>>();
    let mut chip = d.clone();
    chip.view(&View::new::<Verdict>("", "skip", "", ""), 1, 10);
    assert_eq!(keys(&chip), ["write the docs", "paint the sky"]);
    let mut facet = d.clone();
    facet.view(&View::new::<Verdict>("project:game", "", "", ""), 1, 10);
    assert_eq!(keys(&facet), ["paint the sky"]);
    let mut word = d.clone();
    word.view(&View::new::<Verdict>("flaky", "", "", ""), 1, 10);
    assert_eq!(keys(&word), ["fix the flaky test"]);
    let mut sorted = d.clone();
    sorted.view(&View::new::<Verdict>("", "", "when", "asc"), 1, 2);
    assert_eq!(keys(&sorted), ["paint the sky", "write the docs"]);
    let t = sorted.table.as_ref().unwrap();
    assert_eq!((t.total, t.shown), (3, 3));
    assert_eq!(t.pager.map(|p| (p.page, p.pages)), Some((1, 2)));
    d.view(&View::default(), 1, 10);
    assert_eq!(keys(&d).len(), 3, "the first chip keeps every verdict");
}

#[test]
fn each_lanes_score_cell_and_title_are_judge_evals_score_7d_as_written() {
    let json = r#"{"agents":[
          {"agent":"ask-judge","prompt_sha":"a","score":"ask-answers",
           "total":{"verdicts":1,"tp":0,"fp":0,"fn":0,"tn":0},
           "score_7d":{"window":"7d","right":7,"n":9,"pending":4,"value":null,"text":"n<30",
             "title":"7d, 7 of 9 right, 4 pending, ask-answers; a percent at 30 rows"}},
          {"agent":"inbox-triage","prompt_sha":"b","score":"triage-untouched",
           "total":{"verdicts":44,"tp":41,"fp":3},
           "score_7d":{"window":"7d","right":41,"n":44,"pending":3,"value":93.2,"text":"93% untouched",
             "title":"7d, 41 of 44 right, 3 pending, triage-untouched"}},
          {"agent":"ask-sweep","prompt_sha":"","score":"unrecorded","total":{},
           "score_7d":{"window":"7d","right":0,"n":0,"pending":0,"value":null,"text":"-",
             "title":"unrecorded: no counted outcome"}},
          {"agent":"old-lane","prompt_sha":"c","total":{}}]}"#;
    let (_, _, scores) = judges(json).unwrap();
    let cell = |a: &str| {
        let s = &scores[a];
        (s.text.full(), s.title.text())
    };
    assert_eq!(
        cell("inbox-triage"),
        (
            "93% untouched",
            "7d, 41 of 44 right, 3 pending, triage-untouched"
        )
    );
    assert_eq!(
        cell("ask-judge"),
        (
            "n<30",
            "7d, 7 of 9 right, 4 pending, ask-answers; a percent at 30 rows"
        )
    );
    assert_eq!(cell("ask-sweep"), ("-", "unrecorded: no counted outcome"));
    // A judge-eval with no score_7d for a lane gives it no score: the surfaces draw "-".
    assert!(!scores.contains_key("old-lane"));
}

#[test]
fn a_judge_eval_answer_with_no_ask_judge_block_is_an_error_not_zeros() {
    assert!(judges(r#"{"agents":[]}"#).is_err());
    assert!(judges("not json").is_err());
}

#[test]
fn each_judge_gets_its_per_rule_table_from_the_one_judge_eval_read() {
    let json = r#"{"agents":[
          {"agent":"ask-judge","prompt_sha":"aaaaaaaaa","total":{"verdicts":40,"tp":6,"fp":0,"fn":0,"tn":0},
           "live":["ship_deploy"],
           "rules":[{"rule":"ship_deploy","verdicts":9,"errors":0,"scored":6,"precision":100.0,
                     "false_defer_pct":null,"live":true},
                    {"rule":"taste","verdicts":31,"scored":28,"precision":null,"false_defer_pct":18.0,
                     "live":false}],
           "misses":[]},
          {"agent":"dispatch-judge","prompt_sha":"bbbbbbbbb","total":{"verdicts":16,"errors":2,"tp":0,"fp":0,"fn":0,"tn":0}}]}"#;
    let (_, evals, _) = judges(json).unwrap();
    let a = &evals["ask-judge"];
    assert_eq!(a.live_rules, vec!["ship_deploy".to_string()]);
    assert_eq!(a.total.verdicts, 40);
    assert_eq!(
        (
            a.rules[0].judge_rule.as_str(),
            a.rules[0].scored,
            a.rules[0].precision,
            a.rules[0].live
        ),
        ("ship_deploy", 6, Some(100.0), true)
    );
    assert_eq!(
        (a.rules[1].false_defer_pct, a.rules[1].live),
        (Some(18.0), false)
    );
    let d = &evals["dispatch-judge"];
    assert_eq!(
        (d.prompt_sha.as_str(), d.total.errors, d.rules.len()),
        ("bbbbbbb", 2, 0)
    );
}

#[test]
fn a_conf_names_its_registry_and_its_role_names_what_it_takes_away() {
    let c = parse_conf(
            "ask-judge",
            "KIND=call\nROLE=observe\nMODEL=sonnet-5-5\nPROMPT=\"$HOME/p/policy.md\"\nEFFECT='writes a verdict'\n",
            "/home/k",
            Path::new("/st"),
        true,
        );
    assert_eq!(
        (
            c.kind.as_str(),
            c.role.as_str(),
            c.model.as_str(),
            c.prompt_path.as_str(),
            c.effect_mode.as_str()
        ),
        (
            "call",
            "observe",
            "sonnet-5-5",
            "/home/k/p/policy.md",
            "writes a verdict"
        )
    );
    assert_eq!(trigger(&c), "called by its caller");
    let sched = Conf {
        schedule: "daily".into(),
        enabled: false,
        ..c.clone()
    };
    assert_eq!(
        trigger(&Conf {
            kind: "oneshot".into(),
            ..sched.clone()
        }),
        "daily (disabled)"
    );
    assert_eq!(
        trigger(&Conf {
            kind: "oneshot".into(),
            schedule: String::new(),
            enabled: true,
            ..c
        }),
        "started by another runner"
    );
    let (desc, caps) = parse_role(
        "ROLE_DESC=\"read only\"\nROLE_WRITE=no\nROLE_TASK=no\nROLE_BASH=yes\nROLE_MCP=none\n",
        "/home/k",
    );
    assert_eq!(desc, "read only");
    assert_eq!(caps, "write no, task no, bash yes, mcp none");
}

#[test]
fn calls_count_the_day_and_list_the_newest_with_a_langfuse_link() {
    let line = |at: &str, exit: u8, err: bool, ms: u64, sid: &str| {
        format!(
            r#"{{"id":"c{ms}","agent":"ask-judge","at":"{at}","duration_ms":{ms},"exit":{exit},"is_error":{err},"gen_ai.request.model":"sonnet","gen_ai.response.model":"claude-sonnet-5-5","prompt_sha":"3fa1c2deadbeef","session_id":"{sid}","gen_ai.usage.input_tokens":10,"gen_ai.usage.output_tokens":5,"cache_read_tokens":100,"cache_write_tokens":1,"cost_usd":0.01}}"#
        )
    };
    // T is 2025-11-03T20:00:00Z; the first call is two days old.
    let text = [
        line("2025-11-01T12:00:00Z", 0, false, 100, "s0"),
        line("2025-11-03T10:00:00Z", 0, false, 200, "s1"),
        line("2025-11-03T11:00:00Z", 1, false, 300, ""),
        line("2025-11-03T12:00:00Z", 0, true, 400, "s3"),
        "not json".into(),
        line("2025-11-03T13:00:00Z", 0, false, 500, "s4"),
    ]
    .join("\n");
    let c = &calls(&text, "https://lf/project/P/sessions/", T)["ask-judge"];
    assert_eq!((c.n_24h, c.errors_24h, c.tokens_24h), (4, 2, 4 * 116));
    assert!((c.cost_24h.unwrap() - 0.04).abs() < 1e-9);
    assert_eq!(c.p95_ms, Some(500));
    assert_eq!(c.prompt_sha, "3fa1c2d");
    assert_eq!(c.recent.len(), RECENT_CALLS);
    assert_eq!(c.recent[0].id, "c500", "newest first");
    assert_eq!(c.recent[0].link, "https://lf/project/P/sessions/s4");
    assert_eq!(c.recent[0].model, "claude-sonnet-5-5");
    assert_eq!(
        (c.recent[1].ok, c.recent[2].ok, c.recent[2].link.as_str()),
        (false, false, "")
    );
    assert!(calls(&text, "", T)["ask-judge"].recent[0].link.is_empty());
}

#[test]
fn a_tail_starts_at_a_whole_line() {
    let dir = std::env::temp_dir().join(format!("hub-fleet-tail-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("log");
    std::fs::write(&p, "first line\nsecond\nthird\n").unwrap();
    assert_eq!(tail(&p, 10).unwrap(), ("third\n".to_string(), true));
    assert!(!tail(&p, 1000).unwrap().1);
    assert_eq!(tail(&dir.join("none"), 10).unwrap(), (String::new(), false));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A chain record line as the notes CLI writes it, stamped `at` in a -08:00 zone.
fn record_line(at: i64, stage: &str, action: &str, from: &str) -> String {
    let ts = fleet_base::clock::utc_iso(at - 8 * 3600).replace("+00:00", "-08:00");
    format!(r#"{{"ts":"{ts}","action":"{action}","from":"{from}","stage":"{stage}"}}"#)
}

#[test]
fn a_record_day_is_its_windows_dispatch_lines_read_back_to_its_stop() {
    let dir = std::env::temp_dir().join(format!("hub-fleet-record-day-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(record_day(&dir, T - DAY).unwrap(), "");
    let since = T - DAY;
    let lines = [
        // Above the line older than an import can be late: the read stops there and never sees it.
        record_line(since + 600, "dispatch", "started", "above-the-stop"),
        record_line(since - IMPORT_LATE - 1, "dispatch", "started", "stop"),
        record_line(since - 60, "dispatch", "started", "before-the-window"),
        record_line(since, "dispatch", "started", "a"),
        record_line(since + 120, "queue", "item-moved", "not-dispatch"),
        // A worker's line an import appended late: outside the window, and the read goes on past it.
        record_line(since - IMPORT_LATE + 60, "land", "settled", "late"),
        record_line(since + 300, "promote", "promoted", "b"),
        "free text".to_string(),
        record_line(since + 400, "land", "settled", "c"),
    ];
    // The last line has no newline yet: it is still being appended, and it counts.
    let last = record_line(T, "dispatch", "reaped", "d");
    std::fs::write(
        dir.join("ingest.jsonl"),
        format!("{}\n{last}", lines.join("\n")),
    )
    .unwrap();
    assert_eq!(
        record_day(&dir, since).unwrap(),
        format!("{}\n{}\n{}\n{last}\n", lines[3], lines[6], lines[8])
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_record_day_past_the_old_16_mib_tail_is_read_whole() {
    let dir = std::env::temp_dir().join(format!("hub-fleet-record-big-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let since = T - DAY;
    let first = record_line(since + 10, "dispatch", "started", "first");
    let last = record_line(T - 10, "dispatch", "started", "last");
    let filler = format!(
        "{}\n",
        record_line(since + 100, "queue", "item-moved", "filler")
    );
    let mut text = format!(
        "{}\n{first}\n",
        record_line(since - DAY, "dispatch", "started", "old")
    );
    while text.len() < (17 << 20) {
        text.push_str(&filler);
    }
    text.push_str(&format!("{last}\n"));
    std::fs::write(dir.join("ingest.jsonl"), &text).unwrap();
    assert_eq!(
        record_day(&dir, since).unwrap(),
        format!("{first}\n{last}\n")
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

fn run(name: &str, start: i64, secs: i64, ok: bool) -> Job {
    let mut j = Job::new(Source::Agentctl, name, State::Done);
    j.ok = Some(ok);
    j.started = Some(start);
    j.finished = Some(start + secs);
    j.secs = Some(secs);
    j
}

fn running(name: &str, start: i64) -> Job {
    let mut j = Job::new(Source::Agentctl, name, State::Running);
    j.started = Some(start);
    j
}

fn read(confs: Vec<Conf>, runs: &[Job], at: i64) -> Vec<Worker> {
    workers(confs, runs, &HashMap::new(), &HashMap::new(), at)
}

#[test]
fn exceptions_come_first_failed_then_past_their_usual_length() {
    let at = 1_000_000;
    let usual = |n: &'static str| (1..=4).map(move |i| run(n, at - i * 1000, 100, true));
    let mut runs: Vec<Job> = usual("late").chain(usual("on-time")).collect();
    runs.push(running("late", at - 500));
    runs.push(running("on-time", at - 90));
    runs.push(run("bad", at - 2000, 100, false));
    let ws = read(
        ["a-quiet", "bad", "late", "on-time", "z-quiet"]
            .map(|n| conf(n, n != "a-quiet"))
            .to_vec(),
        &runs,
        at,
    );
    let order: Vec<&str> = ws.iter().map(|w| w.runner.as_str()).collect();
    assert_eq!(order, ["bad", "late", "on-time", "z-quiet", "a-quiet"]);
    assert!(ws[1].overdue, "500s against a usual 100s");
    assert!(!ws[2].overdue, "90s against a usual 100s is on time");
    assert_eq!(ws[1].usual_s, Some(100));
    assert_eq!(
        ws.iter().map(|w| w.state.as_str()).collect::<Vec<_>>(),
        ["idle", "running", "running", "idle", "off"]
    );
}

#[test]
fn a_usual_length_needs_three_runs_and_short_ones_are_never_overdue() {
    let at = 1_000_000;
    // Two runs say nothing, however long this one has gone on.
    let mut runs = vec![
        run("few", at - 9000, 10, true),
        run("few", at - 8000, 10, true),
    ];
    runs.push(running("few", at - 5000));
    // Twice its usual 5s, and still under the floor.
    runs.extend((1..=4).map(|i| run("quick", at - i * 1000, 5, true)));
    runs.push(running("quick", at - 10));
    let ws = read(vec![conf("few", true), conf("quick", true)], &runs, at);
    assert_eq!(ws[0].usual_s, None);
    assert!(!ws[0].overdue);
    assert_eq!(ws[1].usual_s, Some(5));
    assert!(!ws[1].overdue);
}

#[test]
fn the_usual_length_is_the_ninetieth_percentile() {
    assert_eq!(usual(vec![1, 2]), None);
    assert_eq!(usual(vec![3, 1, 2]), Some(3));
    assert_eq!(usual((1..=10).collect()), Some(9));
    assert_eq!(usual((1..=20).collect()), Some(18));
}

#[test]
fn a_conf_reads_its_tier_and_what_it_oversees() {
    let c = parse_conf(
        "shepherd",
        "TIER=1\nOVERSEES=sessions\n",
        "/h",
        Path::new("/st"),
        true,
    );
    assert_eq!((c.tier, c.oversees.as_str()), (1, "sessions"));
    let c = parse_conf("dream", "KIND=oneshot\n", "/h", Path::new("/st"), true);
    assert_eq!((c.tier, c.oversees.as_str()), (2, ""));
}

#[test]
fn an_override_turns_a_runner_off_over_its_conf() {
    let dir = std::env::temp_dir().join(format!("hub-core-switches-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let put = |n: &str, t: &str| std::fs::write(dir.join(n), t).unwrap();
    put("inbox-triage.conf", "KIND=oneshot\nENABLED=yes\n");
    put("inbox-size.conf", "KIND=oneshot\nENABLED=no\n");
    put("dream.conf", "KIND=oneshot\n");
    let mut paths = Paths::from_env();
    paths.agents = dir.clone();
    paths.settings = settings::Paths {
        registry: dir.join("none.json"),
        overrides: dir.join("overrides"),
        repo: dir.clone(),
        now: 10,
    };
    let read = || {
        let (confs, errors) = read_confs(&paths.agents, &paths.jobs.agentctl, &paths.settings);
        assert!(errors.is_empty(), "{errors:?}");
        let mut on: Vec<(String, bool)> =
            confs.into_iter().map(|c| (c.runner, c.enabled)).collect();
        on.sort();
        on
    };
    let want = |triage: bool| {
        [
            ("dream", true),
            ("inbox-size", false),
            ("inbox-triage", triage),
        ]
        .map(|(n, on)| (n.to_string(), on))
    };
    // NEGATIVE CONTROL: with no override the conf's own line decides.
    assert_eq!(read(), want(true));
    put("overrides", "runner.inbox-triage.ENABLED|no|1||me\n");
    assert_eq!(read(), want(false));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_conf_reads_its_caller() {
    let c = parse_conf(
        "ask-sweep",
        "KIND=call\nCALLER=dream\n",
        "/h",
        Path::new("/st"),
        true,
    );
    assert_eq!(c.caller, "dream");
    let w = workers(
        vec![c, conf("dream", true)],
        &[],
        &HashMap::new(),
        &HashMap::new(),
        T,
    );
    let by = |n: &str| w.iter().find(|w| w.runner == n).unwrap().called_by.clone();
    assert_eq!(by("ask-sweep").as_deref(), Some("dream"));
    assert_eq!(by("dream"), None, "a runner has no caller");
}

#[test]
fn word_ok_reads_agent_proofs_classes() {
    assert_eq!(word_ok("FAILED"), Some(false));
    assert_eq!(word_ok("STALLED"), Some(false));
    assert_eq!(word_ok("BLOCKED"), None);
    assert_eq!(word_ok("WORKED"), Some(true));
    assert_eq!(word_ok("NOOP"), Some(true));
}
