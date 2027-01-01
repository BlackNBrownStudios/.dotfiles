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
