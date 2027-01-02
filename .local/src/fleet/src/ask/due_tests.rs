use super::*;
use fleet_base::test_util::{calls::Script, write, Scratch};

fn codes() -> Vec<String> {
    vec!["ar".into(), "hc".into()]
}

#[test]
fn a_question_names_one_row_as_a_whole_word() {
    let named = |t: &str| row_named(&codes(), t);
    assert_eq!(named("is ar-8089 done?"), Some("ar-8089".into()));
    assert_eq!(named("(hc-820)"), Some("hc-820".into()));
    assert_eq!(named("ar-5 and ar-5 again"), Some("ar-5".into()));
    assert_eq!(named("ar-5 and ar-6"), None);
    assert_eq!(named("nothing here"), None);
    assert_eq!(named("bar-5"), None);
    assert_eq!(named("ar-5x"), None);
    assert_eq!(named("ar-5-b"), None);
    assert_eq!(named("ar-5x ar-6"), Some("ar-6".into()));
}

#[test]
fn a_batch_line_with_no_tab_prints_whole_as_cut_does() {
    let text = "2026-12-09\tab1\tp\trec\tq\ntabless\n2026-12-09\t\tp\n";
    assert_eq!(ids_of(text), vec!["ab1", "tabless"]);
    assert_eq!(rows_of(text), "ab1\tp\trec\tq\ntabless\n\tp\n");
}

#[test]
fn a_dated_question_names_its_word() {
    assert_eq!(dated_word("Keys for today?"), Some("today".into()));
    assert_eq!(dated_word("today's keys"), Some("today".into()));
    assert_eq!(dated_word("Ship todays build"), Some("today".into()));
    assert_eq!(dated_word("this evening, ok?"), Some("this evening".into()));
    assert_eq!(dated_word("a holiday"), None);
    assert_eq!(dated_word("todayish"), None);
}

#[test]
fn a_live_wait_0_verdict_left_pending_is_picked_and_nothing_else() {
    let cell = |level: &str, wait| delay::Cell {
        rule: "t".into(),
        level: level.into(),
        wait,
    };
    let cells = delay::Live {
        delay: vec![cell("repo", 0), cell("fleet", 30)],
        ..delay::Live::default()
    };
    let ask = |extra: &str| {
        Ask::parse(&format!(
            "status: pending\njudge: take-recommend\njudge_rule: t\njudge_level: repo\nrecommend: a\n{extra}"
        ))
    };
    assert!(left_live(&cells, &ask("")));
    assert!(live_untried(&cells, &ask("")));
    // One try an ask: once stamped, the pass leaves it with the human.
    assert!(!live_untried(
        &cells,
        &ask("judge_live_retried: 2026-12-10T10:00:00-0800\n")
    ));
    assert!(!left_live(&cells, &Ask::parse("status: pending\njudge: take-recommend\njudge_rule: t\njudge_level: fleet\nrecommend: a\n")));
    assert!(!left_live(
        &cells,
        &ask("assume_at: 2026-12-09T10:00:00-0800\n")
    ));
    assert!(!left_live(&cells, &ask("judge_human_only: true\n")));
    assert!(!left_live(&cells, &Ask::parse("status: answered\njudge: take-recommend\njudge_rule: t\njudge_level: repo\nrecommend: a\n")));
    assert!(!left_live(
        &cells,
        &Ask::parse(
            "status: pending\njudge: human\njudge_rule: t\njudge_level: repo\nrecommend: a\n"
        )
    ));
}

#[test]
fn park_days_falls_back_to_normal_then_seven() {
    assert_eq!(park_days("high=2 normal=5", "high"), "2");
    assert_eq!(park_days("high=2 normal=5", "low"), "5");
    assert_eq!(park_days("high=2", "low"), "7");
    assert_eq!(park_days("", ""), "7");
}

/// An env over a scratch store holding pending ask `id` in `demo`, PARK_DAYS from `conf`.
fn park_env(s: &Scratch, conf: &str) -> Env {
    use fleet_base::test_util::logging_stub;
    write(
        &s.0.join("asks/demo/A1.md"),
        "id: A1\nproject: demo\nstatus: pending\nquestion: go?\n",
    );
    write(
        &s.0.join("asks/demo/D1.md"),
        "id: D1\nproject: demo\nstatus: answered\nquestion: done?\n",
    );
    write(&s.0.join("park.conf"), conf);
    let (conf, queue) = (s.0.join("park.conf"), logging_stub(&s.0, 0, ""));
    Env::for_test(
        s.0.join("asks"),
        &[
            ("AGENT_ASK_PARK_CONF", conf.to_str().unwrap()),
            ("AGENT_ASK_QUEUE_CMD", &queue),
        ],
    )
}

#[test]
fn park_conf_reads_the_file_then_the_environment_then_the_default() {
    let s = Scratch::new("park-conf");
    let env = park_env(&s, "PARK_DAYS=\"high=3 low=9\" # days\nIDLE_DAYS=\n");
    let got = park_conf(
        &env,
        &[("PARK_DAYS", ""), ("IDLE_DAYS", "3"), ("P9_NONE", "x")],
    );
    assert_eq!(got, ["high=3 low=9", "3", "x"]);
    std::fs::remove_file(s.0.join("park.conf")).unwrap();
    assert_eq!(park_conf(&env, &[("IDLE_DAYS", "3")]), ["3"]);
}

#[test]
fn park_with_parks_a_pending_ask_for_its_park_days_and_refuses_the_rest() {
    let s = Scratch::new("park");
    let env = park_env(&s, "PARK_DAYS=\"normal=3\"\n");
    let said = |id: &str, env: &Env| {
        let mut lines = Vec::new();
        let rc = park_with(env, id, &mut |l| lines.push(l));
        (rc, lines.join("\n"))
    };
    // A park drops a judge arm: an arm would answer the ask while the human is away.
    fm_set(
        &s.0.join("asks/demo/A1.md"),
        &[
            ("assume_answer", "fix"),
            ("assume_at", "2099-01-01T00:00:00-0800"),
        ],
    );
    let (rc, _) = said("A1", &env);
    assert_eq!(rc, 0);
    let parked = Ask::parse(&std::fs::read_to_string(s.0.join("asks/demo/A1.md")).unwrap());
    assert!(parked.parked(env.now() as u64));
    assert_eq!(parked.get("status"), "pending");
    assert!(parked.get("assume_answer").is_empty() && parked.get("assume_at").is_empty());
    let days = (clock::epoch_of(parked.get("parked_until")).unwrap() - env.now() + DAY / 2) / DAY;
    assert_eq!(days, 3);
    let (rc, said_out) = said("D1", &env);
    assert_eq!(rc, 1);
    assert!(said_out.contains("only a pending ask parks"), "{said_out}");
    assert_eq!(said("NOPE", &env).0, 1);
    let s2 = Scratch::new("park-bad");
    let bad = park_env(&s2, "PARK_DAYS=\"normal=abc\"\n");
    let (rc, said_out) = said("A1", &bad);
    assert_eq!(rc, 2);
    assert!(
        said_out.contains("not a whole number of days"),
        "{said_out}"
    );
}

/// The store's rows for o/r: 1 merged, 2 closed, 3 open.
const PR_ROWS: &str = r#"[
    {"number":1,"state":"MERGED","merged_at":"2026-12-31T01:00:00Z","closed_at":"2026-12-31T01:00:00Z"},
    {"number":2,"state":"CLOSED","merged_at":null,"closed_at":"2026-12-31T02:00:00Z"},
    {"number":3,"state":"OPEN","merged_at":null,"closed_at":null}]"#;

/// An expire pass over `s`'s asks, its queue read by `aq`.
fn prs_env(s: &Scratch) -> Env {
    let conf = s.0.join("park.conf");
    Env::for_test(
        s.0.join("asks"),
        &[
            ("AGENT_ASK_PARK_CONF", conf.to_str().unwrap()),
            ("AGENT_ASK_QUEUE_CMD", "aq"),
        ],
    )
}

/// Asks that name PRs: `A*` are settled by PRs 1 (merged) and 2 (closed), `B*` stay.
fn pr_asks(s: &Scratch) {
    let ask = |id: &str, created: &str, more: &str| {
        write(
            &s.0.join(format!("asks/demo/{id}.md")),
            &format!("id: {id}\nproject: demo\nstatus: pending\ncreated: {created}\n{more}\n"),
        )
    };
    let (before, after) = ("2026-12-30T10:00:00-0800", "2026-12-31T10:00:00-0800");
    ask("A1merged", before, "question: PR o/r#1 is green; retry it?");
    ask("A2closed", before, "question: Land r#2 past its gate?");
    ask("A3both", before, "question: #1 or #2 first?\nrepo: o/r");
    // NEGATIVE CONTROLS: an open PR, one of two open, a bare number with no repo, a question
    // asked once its PR was in, one a queue item waits on, one the human parked,
    // one whose answer starts a command of its own
    ask("B1open", before, "question: Merge o/r#3?");
    ask("B2half", before, "question: Fold o/r#3 into o/r#1?");
    ask("B3bare", before, "question: Merge #1?");
    ask("B4later", after, "question: o/r#1 is in; restart the hub?");
    ask("B5held", before, "question: Merge o/r#1 now?");
    ask(
        "B6parked",
        before,
        "question: Merge o/r#1 later?\nparked_until: 2999-01-01T00:00:00Z",
    );
    ask(
        "B7resume",
        before,
        "question: Merge o/r#1 now?\nresume: run: rework o/r",
    );
    write(&s.0.join("park.conf"), "IDLE_DAYS=99999\n");
}

#[test]
fn expire_withdraws_an_ask_once_every_pr_it_names_merged_or_closed_and_keeps_an_open_ones() {
    let s = Scratch::new("expire-prs");
    pr_asks(&s);
    let env = || prs_env(&s);
    let held = "item\tB5held\tapprove\n";
    // A store that is behind answers with its rows and exit 1: nothing is withdrawn on it.
    {
        let sh = Script::new();
        sh.ok("aq ask-holds", held)
            .ok("schedules-sync repos", r#"[{"repo":"o/r"}]"#)
            .on("schedules-sync prs o/r --state all", 1, PR_ROWS, "");
        assert_eq!(expire(&env(), false), (String::new(), 0));
    }
    let sh = Script::new();
    sh.ok("aq ask-holds", held)
        .ok("schedules-sync repos", r#"[{"repo":"o/r"}]"#)
        .ok("schedules-sync prs o/r --state all", PR_ROWS);
    let (out, rc) = expire(&env(), false);
    assert_eq!(rc, 0);
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "demo\tA1merged\tcancel\tmoot: o/r#1 merged after this was asked",
            "demo\tA2closed\tcancel\tmoot: o/r#2 closed after this was asked",
            "demo\tA3both\tcancel\tmoot: o/r#1 merged, o/r#2 closed after this was asked",
        ]
    );
    assert_eq!(sh.count("schedules-sync prs"), 1, "one read a repo a pass");
    let status = |id: &str| {
        Ask::read(&s.0.join(format!("asks/demo/{id}.md")))
            .unwrap()
            .get("status")
            .to_string()
    };
    for id in ["A1merged", "A2closed", "A3both"] {
        assert_eq!(status(id), "cancelled", "{id}");
    }
    for id in [
        "B1open", "B2half", "B3bare", "B4later", "B5held", "B6parked", "B7resume",
    ] {
        assert_eq!(status(id), "pending", "{id}");
    }
}

#[test]
fn a_live_session_is_told_its_ask_is_withdrawn_and_keeps_it_while_it_cannot_be() {
    let s = Scratch::new("expire-prs-live");
    let file = s.0.join("asks/demo/L1.md");
    write(
        &file,
        "id: L1\nproject: demo\nstatus: pending\ncreated: 2026-12-30T10:00:00-0800\nclaude_session: sid-1\nquestion: Merge o/r#1?\n",
    );
    write(&s.0.join("park.conf"), "IDLE_DAYS=99999\n");
    // what the session is doing, whether it is sent the notice, and the ask's status after the pass
    for (doing, sent, status) in [("waiting", 0, "pending"), ("idle", 1, "cancelled")] {
        let panel = format!(r#"{{"session_id":"sid-1","pane":"%7","status":"{doing}"}}"#);
        let sh = Script::new();
        sh.ok("aq ask-holds", "")
            .ok("schedules-sync repos", r#"[{"repo":"o/r"}]"#)
            .ok("schedules-sync prs o/r --state all", PR_ROWS)
            .ok("agent-panel list --json", &panel)
            .ok("agent-panel send --pane %7", "");
        expire(&prs_env(&s), false);
        let told =
            "agent-panel send --pane %7 Ask L1 was withdrawn with no answer (moot: o/r#1 merged";
        assert_eq!(sh.count(told), sent, "{doing}");
        assert_eq!(Ask::read(&file).unwrap().get("status"), status, "{doing}");
    }
}

#[test]
fn a_live_session_keeps_a_moot_ask_open_unless_its_prs_are_done() {
    let dated = Moot {
        dated: Some("today".into()),
        ..Moot::default()
    };
    let prs = Moot {
        prs: Some("o/r#1 merged".into()),
        ..Moot::default()
    };
    assert!(dated.session_keeps());
    assert!(!prs.session_keeps());
    assert!(!Moot::default().session_keeps());
}

/// Ask `id` in `s`'s demo project: pending, with the lines of `more`.
fn pend(s: &Scratch, id: &str, more: &str) -> PathBuf {
    let f = s.0.join(format!("asks/demo/{id}.md"));
    write(
        &f,
        &format!("id: {id}\nproject: demo\nstatus: pending\n{more}"),
    );
    f
}

fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|s| s.to_string()).collect()
}

#[test]
fn unpark_brings_the_ask_back_and_says_so_and_refuses_what_it_cannot_find() {
    let s = Scratch::new("unpark");
    let env = park_env(&s, "");
    let f = pend(
        &s,
        "A1",
        "parked_until: 2999-01-01T00:00:00Z\nparked_at: 2026-12-30T00:00:00Z\nparked_by: idle\n",
    );
    let mut said = Vec::new();
    let mut go = |w: &[&str]| unpark_to(&env, &words(w), &mut |l| said.push(l));
    assert_eq!(go(&["A1"]), 0);
    assert_eq!(go(&["gone"]), 1);
    assert_eq!(go(&[]), 2);
    assert_eq!(said[0], "unparked A1");
    assert!(said[1].contains("no ask 'gone'"), "{said:?}");
    let ask = Ask::read(&f).unwrap();
    for key in ["parked_until", "parked_at", "parked_by"] {
        assert_eq!(ask.get(key), "", "{key}");
    }
    assert_eq!(ask.get("status"), "pending");
}

#[test]
fn a_line_joins_a_pending_asks_context_and_never_an_answered_ones() {
    let s = Scratch::new("line");
    let env = park_env(&s, "");
    pend(&s, "A1", "context: first\n");
    let context = |id: &str| {
        Ask::read(&s.0.join(format!("asks/demo/{id}.md")))
            .unwrap()
            .get("context")
            .to_string()
    };
    assert_eq!(line(&env, &words(&["A1", "also", "this"])).1, 0);
    assert_eq!(context("A1"), "first - also this");
    assert_eq!(line(&env, &words(&["D1", "late"])).1, 1);
    assert_eq!(context("D1"), "");
    assert_eq!(line(&env, &words(&["nope99", "late"])).1, 1);
    // No text is a usage error, and so is a flag: a line adds no option to a sheet (ar-12140).
    assert_eq!(line(&env, &words(&["A1"])).1, 2);
    let option = ["--options", "gm start=start it", "A1", "more"];
    assert_eq!(line(&env, &words(&option)).1, 2);
    assert_eq!(context("A1"), "first - also this");
}

#[test]
fn a_rows_answer_is_the_newest_the_human_gave() {
    let s = Scratch::new("row-answers");
    let env = park_env(&s, "");
    let ask = |id: &str, by: &str, at: &str, said: &str| {
        write(
            &s.0.join(format!("asks/demo/{id}.md")),
            &format!("id: {id}\nproject: demo\nstatus: answered\nquestion: is ar-5 done?\nanswered_by: {by}\nanswered_at: {at}\nanswer: {said}\n"),
        );
    };
    ask("H1", "human", "2026-12-30T10:00:00-0800", "no");
    ask("H2", "human", "2026-12-31T10:00:00-0800", "yes");
    ask("J1", "judge", "2027-01-01T10:00:00-0800", "never");
    ask("N1", "human", "", "undated");
    let got = row_answers(&env, &codes());
    assert_eq!(got.len(), 1);
    let at = clock::epoch_of("2026-12-31T10:00:00-0800").unwrap();
    assert_eq!(got["ar-5"], (at, "H2".into(), "yes".into()));
}

#[test]
fn a_row_landed_only_when_its_queue_item_says_so() {
    let s = Scratch::new("landing");
    let env = prs_env(&s);
    let sh = Script::new();
    sh.ok(
        "aq show ar-9 --json",
        r#"{"outcome":"landed","finished":"2026-12-31T01:00:00Z","pr":"o/r#4"}"#,
    )
    .ok(
        "aq show ar-8 --json",
        r#"{"outcome":"cancelled","finished":"2026-12-31T01:00:00Z","pr":"o/r#4"}"#,
    )
    .on("aq show ar-7 --json", 1, "", "no item");
    let at = clock::stamp_epoch("2026-12-31T01:00:00Z").unwrap();
    assert_eq!(landing(&env, "ar-9"), Some((at, "o/r#4".into())));
    assert_eq!(landing(&env, "ar-8"), None);
    assert_eq!(landing(&env, "ar-7"), None);
}

/// The rules of a pass with the codes of `codes` and no row read yet.
fn rules(answers: &[(&str, (i64, &str, &str))]) -> Expiry {
    Expiry {
        audit_h: 24,
        idle_d: 3,
        dated_h: 12,
        codes: codes(),
        answers: answers
            .iter()
            .map(|(r, (at, id, said))| (r.to_string(), (*at, id.to_string(), said.to_string())))
            .collect(),
        prs: prs::Store::default(),
        landed_rows: HashMap::new(),
        dropped_rows: HashMap::new(),
        reopen: "run: agent-ask reopen".into(),
    }
}

#[test]
fn an_ask_is_moot_once_its_row_is_answered_or_its_audited_row_lands_after_it() {
    let s = Scratch::new("moot");
    let env = prs_env(&s);
    let sh = Script::new();
    sh.ok(
        "aq show ar-9 --json",
        r#"{"outcome":"landed","finished":"2026-12-31T01:00:00Z","pr":"o/r#4"}"#,
    );
    let landed = clock::stamp_epoch("2026-12-31T01:00:00Z").unwrap();
    let born = landed - 100;
    let mut r = rules(&[
        ("ar-5", (born + 1, "Z1", "yes")),
        ("ar-6", (born, "Z2", "no")),
    ]);
    let ask = |more: &str| Ask::parse(&format!("id: Q1\nstatus: pending\n{more}"));

    let m = r.moot(&env, &ask("question: is ar-5 done?\n"), born);
    assert_eq!(m.row, Some(("ar-5".into(), "Z1".into(), "yes".into())));
    // An answer no newer than the ask is not one to it.
    assert!(!r.moot(&env, &ask("question: is ar-6 done?\n"), born).any());

    let audit = ask("question: was ar-9 right?\naudit_of: J1\n");
    assert_eq!(
        r.moot(&env, &audit, born).landed,
        Some(("ar-9".into(), "o/r#4".into()))
    );
    // Only an audit ends with its row: a question about it may still stand.
    assert!(!r
        .moot(&env, &ask("question: was ar-9 right?\n"), born)
        .any());
    assert!(!r.moot(&env, &audit, landed).any());
}

/// An env whose board read answers that no open row is gated on any ask, or that one is on G1.
fn board_env(s: &Scratch) -> Env {
    let conf = s.0.join("park.conf");
    Env::for_test(
        s.0.join("asks"),
        &[
            ("AGENT_ASK_PARK_CONF", conf.to_str().unwrap()),
            ("AGENT_ASK_QUEUE_CMD", "aq"),
            ("AGENT_ASK_NOTES_CMD", "nts"),
            ("REOPEN_RESUME", "run: agent-ask reopen"),
        ],
    )
}

const GATED: &str = r#"{"rows":[{"id":"ar-1","state":"open","tags":["ask/g1"]}]}"#;

#[test]
fn an_idle_ask_is_parked_once_then_cancelled_and_one_something_waits_on_is_left() {
    let s = Scratch::new("expiry-action");
    let env = board_env(&s);
    let sh = Script::new();
    sh.ok("nts board --json --later", GATED);
    let mut r = rules(&[]);
    let mut act = |more: &str, age: i64, free: bool| {
        let ask = Ask::parse(&format!("status: pending\n{more}"));
        r.action(&env, &ask, Moot::default(), (0, age), free)
    };
    assert_eq!(act("id: I1\n", 3 * DAY - 1, true), None);
    assert_eq!(
        act("id: I1\n", 4 * DAY, true),
        Some(("park", "idle 4d with no session waiting".into()))
    );
    let back = act("id: I1\nparked_by: idle\n", 9 * DAY, true).unwrap();
    assert_eq!(back.0, "cancel");
    assert!(back.1.contains("unanswered 9d"), "{}", back.1);
    // The reopen resume is the ask's own plumbing, not work the answer starts.
    assert!(act("id: I1\nresume: run: agent-ask reopen\n", 4 * DAY, true).is_some());
    assert_eq!(act("id: I1\nresume: run: rework\n", 4 * DAY, true), None);
    assert_eq!(act("id: I1\n", 4 * DAY, false), None);
    assert_eq!(act("id: G1\n", 4 * DAY, true), None);
}

#[test]
fn an_audit_no_one_reviewed_ends_at_its_hours() {
    let s = Scratch::new("expiry-audit");
    let env = board_env(&s);
    let ask = Ask::parse("id: U1\nstatus: pending\naudit_of: J1\n");
    let mut r = rules(&[]);
    let mut at = |age| r.action(&env, &ask, Moot::default(), (0, age), true);
    assert_eq!(at(24 * 3600 - 1), None);
    let (act, why) = at(24 * 3600).unwrap();
    assert_eq!(act, "cancel");
    assert!(why.contains("unreviewed after 24h"), "{why}");
}

#[test]
fn an_idle_ask_with_a_check_or_an_item_held_on_it_is_not_parked() {
    let s = Scratch::new("expire-idle");
    write(&s.0.join("park.conf"), "IDLE_DAYS=3\n");
    let env = board_env(&s);
    let old = "created: 2020-01-02T10:00:00Z\nquestion: go on?\n";
    pend(&s, "I1", old);
    pend(&s, "I2check", &format!("{old}check: true\nhost: here\n"));
    pend(&s, "I3held", old);
    let sh = Script::new();
    sh.ok("aq ask-holds", "item\tI3held\tgo\n")
        .ok("nts board --json --later", r#"{"rows":[]}"#);
    let (out, rc) = expire(&env, true);
    assert_eq!(rc, 0);
    let ids: Vec<&str> = out.lines().filter_map(|l| l.split('\t').nth(1)).collect();
    assert_eq!(ids, ["I1"], "{out}");
    assert!(out.starts_with("demo\tI1\tpark\tidle "), "{out}");
}

#[test]
fn only_a_parked_ask_an_open_row_is_gated_on_is_unparked() {
    let s = Scratch::new("expire-gated");
    write(&s.0.join("park.conf"), "IDLE_DAYS=3\n");
    let env = board_env(&s);
    let idle = "created: 2020-01-02T10:00:00Z\nquestion: go on?\nparked_by: idle\n";
    let parked =
        format!("{idle}parked_at: 2026-12-30T00:00:00Z\nparked_until: 2999-01-01T00:00:00Z\n");
    pend(&s, "G1", idle);
    pend(&s, "G2", &parked);
    pend(&s, "P3", &parked);
    let sh = Script::new();
    sh.ok("aq ask-holds", "").ok(
        "nts board --json --later",
        r#"{"rows":[{"id":"ar-1","state":"open","tags":["ask/g1","ask/g2"]}]}"#,
    );
    let (out, rc) = expire(&env, true);
    assert_eq!(rc, 0);
    let unparked: Vec<&str> = out
        .lines()
        .filter(|l| l.split('\t').nth(2) == Some("unpark"))
        .filter_map(|l| l.split('\t').nth(1))
        .collect();
    assert_eq!(unparked, ["G2"], "{out}");
}

/// An env in which the judge answers `t@repo` asks with no wait, and 3 reviews can demote a cell.
fn live_env(s: &Scratch, never: &str) -> Env {
    let demoted = s.0.join("state/demoted");
    Env::for_test(
        s.0.join("asks"),
        &[
            ("conf:DELAY_RULES", "t@repo=0"),
            ("JUDGE_LEVELS", "repo fleet"),
            ("AGENT_ASK_DEMOTED", demoted.to_str().unwrap()),
            ("AGENT_ASK_DEMOTE_MIN", "3"),
            ("AGENT_ASK_DEMOTE_PRECISION", "85"),
            ("AGENT_ASK_LIVE_BAR", "30"),
            ("AGENT_ASK_JUDGE_BOARD", "agent-runtime"),
            ("AGENT_ASK_NEVER_DEMOTE", never),
        ],
    )
}

/// Three reviewed answers of `t@<level>`, `over` of them overridden; the last one's file.
fn reviewed_asks(s: &Scratch, level: &str, over: usize) -> PathBuf {
    for n in 0..3 {
        let ov = if n < over { "hold" } else { "kept" };
        write(
            &s.0.join(format!("asks/demo/{level}{n}.md")),
            &format!("id: {level}{n}\nproject: demo\nstatus: answered\njudge: answer:go\njudge_rule: t\njudge_level: {level}\nanswer: go\nanswered_by: judge\nanswered_at: 2026-12-1{n}T10:00:00-0800\njudge_override: {ov}\n"),
        );
    }
    s.0.join(format!("asks/demo/{level}2.md"))
}

#[test]
fn a_live_cell_the_human_keeps_overriding_is_demoted_with_one_page_and_one_row() {
    let s = Scratch::new("demote");
    let f = reviewed_asks(&s, "repo", 1);
    let sh = Script::new();
    sh.ok("agent-notify", "")
        .ok("notes ptask agent-runtime", "");
    demote_check(&live_env(&s, ""), &f);
    let text = std::fs::read_to_string(s.0.join("state/demoted")).unwrap();
    assert!(text.starts_with("t@repo\t"), "{text}");
    assert!(text.contains("1 of its last 3 live answers overridden"));
    assert_eq!(sh.count("agent-notify"), 1);
    assert_eq!(sh.count("notes ptask"), 1);
}

#[test]
fn a_kept_cell_a_cell_not_live_and_a_type_never_demoted_stay() {
    let s = Scratch::new("demote-not");
    let sh = Script::new();
    let kept = reviewed_asks(&s, "repo", 0);
    demote_check(&live_env(&s, ""), &kept);
    let shadow = reviewed_asks(&s, "fleet", 3);
    demote_check(&live_env(&s, ""), &shadow);
    let over = reviewed_asks(&s, "repo", 3);
    demote_check(&live_env(&s, "t"), &over);
    assert!(!s.0.join("state/demoted").exists());
    assert_eq!(sh.log(), Vec::<String>::new());
}
