use super::*;
use serde_json::json;
use std::path::Path;

/// A plan whose notes is a stub: it logs each call, then answers by `cases`, shell `case` arms on
/// the whole argument line; a call no arm takes exits 0.
pub(super) fn scripted(cases: &str) -> (Plan, PathBuf) {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("inbox-plan-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (stub, log) = (dir.join("notes"), dir.join("calls"));
    std::fs::write(&log, "").unwrap();
    let body = format!(
        "#!/bin/sh\necho \"$*\" >>'{}'\ncase \"$*\" in\n{cases}\nesac\nexit 0\n",
        log.display()
    );
    agent_core::exec_stub::write_exec(&stub, &body);
    let p = Plan {
        notes: stub.display().to_string(),
        board: json!({"rows": []}),
        ..Plan::default()
    };
    (p, dir)
}

/// The calls the stub notes took, one a line.
pub(super) fn calls(dir: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join("calls")).unwrap();
    text.lines().map(String::from).collect()
}

/// A session's Inbox line of `text`, as waiting_of gives it.
pub(super) fn row(text: &str) -> Value {
    json!({"from": "scratch", "project": "scratch", "owner": "agent", "text": text, "raw": "- [ ] red", "details": [], "hold": false, "requested": false})
}

/// `p` given a model that runs `body` and the prompt `{{text}}`.
fn with_model(p: &mut Plan, dir: &Path, body: &str) {
    p.prompt = dir.join("prompt.md");
    std::fs::write(&p.prompt, "plan {{text}}\n").unwrap();
    let model = dir.join("model");
    agent_core::exec_stub::write_exec(&model, &format!("#!/bin/sh\ncat >/dev/null\n{body}\n"));
    p.cmd = vec![model.display().to_string()];
}

/// A model that answers `plan`.
fn says(plan: &Value) -> String {
    format!("cat <<'EOF'\nINBOX-PLAN-START\n{plan}\nINBOX-PLAN-END\nEOF")
}

fn args(words: &str) -> Args {
    #[derive(clap::Parser)]
    struct Cli {
        #[command(flatten)]
        args: Args,
    }
    use clap::Parser;
    Cli::parse_from(std::iter::once("t").chain(words.split_whitespace())).args
}

#[test]
fn a_backfill_is_bounded_and_never_kicked() {
    for ok in ["", "--kick", "--backfill", "--backfill --max 3"] {
        assert_eq!(misuse(&args(ok)), None, "{ok}");
    }
    assert!(misuse(&args("--max 3")).is_some());
    assert!(misuse(&args("--kick --backfill")).is_some());
    assert_eq!(run(&args("--max 3")), 2);
}

#[test]
fn a_declined_line_blocks_a_pass_and_a_failure_outranks_it() {
    let got = |n: Counts, rc: i32| {
        let p = Plan {
            n,
            ..Plan::default()
        };
        let (verdict, s) = p.outcome(rc, "s".into());
        (verdict, s.starts_with("budget: "))
    };
    let none = Counts::default;
    let declined = || Counts {
        declined: 1,
        planned: 1,
        ..none()
    };
    assert_eq!(got(none(), 0), ("NOOP", false));
    assert_eq!(got(declined(), 0), ("BLOCKED", false));
    assert_eq!(got(declined(), 1), ("FAILED", false));
    assert_eq!(got(none(), fleet_base::EX_TEMPFAIL), ("BLOCKED", true));
    let did = [
        Counts {
            planned: 1,
            ..none()
        },
        Counts { held: 1, ..none() },
        Counts {
            improved: 1,
            ..none()
        },
    ];
    for n in did {
        assert_eq!(got(n, 0), ("WORKED", false));
    }
}

#[test]
fn the_summary_names_only_what_happened() {
    let mut p = Plan::default();
    (p.n.planned, p.n.split, p.n.failed) = (2, 3, 1);
    assert_eq!(p.summary(), "planned 2, split into 3 rows, refused 1");
    (p.n.held, p.n.kept, p.n.gated) = (4, 5, 6);
    let rest = "held 4 for review, 5 waiting in the Inbox, 6 gated";
    assert!(p.summary().ends_with(&format!("refused 1, {rest}")));
    p.n = Counts {
        planned: 2,
        ..Counts::default()
    };
    p.backfill = true;
    assert_eq!(p.summary(), "briefed 2, refused 0");
    p.dry = true;
    assert_eq!(p.summary(), "would brief 2, refused 0");
}

#[test]
fn a_failure_is_counted_each_time_and_named_once() {
    let mut p = Plan::default();
    assert_eq!((p.failed("a"), p.failed("a"), p.failed("")), (1, 1, 1));
    assert_eq!((p.n.failed, p.whys), (3, vec!["a".to_string()]));
}

#[test]
fn the_board_is_read_only_from_json_of_a_clean_exit() {
    let (mut p, dir) = scripted(r#"*--later) echo '{"later": 1}';; *) echo '{"rows": 1}';;"#);
    assert_eq!(p.read_board(), Some(json!({"rows": 1})));
    p.backfill = true;
    assert_eq!(p.read_board(), Some(json!({"later": 1})));
    assert!(p.whys.is_empty());
    std::fs::remove_dir_all(dir).unwrap();
    for (says, why) in [
        (
            "*) echo '{}'; echo ' ' >&2; echo boom >&2; exit 2;;",
            "notes board --json failed (exit 2): boom",
        ),
        (
            "*) echo chatter;;",
            "notes board --json failed (its output is not JSON)",
        ),
    ] {
        let (mut p, dir) = scripted(says);
        assert_eq!(p.read_board(), None);
        assert_eq!(p.whys, [why]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_model_that_asks_for_info_declines_the_line_and_a_plan_with_no_goal_fails_it() {
    let asks = json!({"refuse": "which kit?"});
    let empty = json!({"goal": "", "checks": ["c"]});
    // (answer, a backfill, the exit, declined)
    for (answer, backfill, rc, declined) in [
        (&asks, false, 3, 1),
        (&empty, false, 1, 1),
        (&asks, true, 3, 0),
        (&empty, true, 3, 0),
    ] {
        let (mut p, dir) = scripted("");
        p.backfill = backfill;
        with_model(&mut p, &dir, &says(answer));
        assert_eq!(p.plan_row(&row("a kit")), rc, "{answer} {backfill}");
        assert_eq!((p.n.declined, p.n.failed), (declined, 1));
        let sig = calls(&dir).iter().any(|c| c.contains("(details 0/0)"));
        assert_eq!(
            sig, backfill,
            "a backfill's refusal carries the row's details"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}

/// A model that gives `first` on its first call and `then` on each later one.
fn says_then(dir: &Path, first: &Value, then: &Value) -> String {
    let asked = dir.join("asked");
    format!(
        "echo x >>'{0}'\nif [ \"$(wc -l <'{0}')\" -eq 1 ]; then\n{1}\nelse\n{2}\nfi",
        asked.display(),
        says(first),
        says(then)
    )
}

#[test]
fn a_malformed_plan_is_asked_for_once_more_and_never_strands_a_sessions_line() {
    let good = json!({"row": "fix(queue): a red", "goal": "g", "checks": ["c"], "size": "s"});
    let no_goal = json!({"goal": ""});
    let no_row = json!({"row": "#plan", "goal": "g", "checks": ["c"]});
    let no_twin = json!({"twin": "sc-404"});
    let text = "#agent #from/pr-7933-keep fix(queue): PR 7933 does not compile #owner/agent";
    let asked = |dir: &Path| {
        let t = std::fs::read_to_string(dir.join("asked")).unwrap();
        t.lines().count()
    };
    for bad in [&no_goal, &no_row, &no_twin] {
        // The second answer is a plan: filed, nothing refused.
        let (mut p, dir) = scripted("");
        let body = says_then(&dir, bad, &good);
        with_model(&mut p, &dir, &body);
        assert_eq!((p.plan_row(&row(text)), p.n.failed), (0, 0), "{bad}");
        let c = calls(&dir);
        assert!(c[0].contains(" file --as "), "{c:?}");
        assert!(!c.iter().any(|c| c.contains("refused")), "{c:?}");
        assert_eq!(asked(&dir), 2);
        std::fs::remove_dir_all(dir).unwrap();
        // Two malformed answers: a session's line is dropped with the why, a person's stays.
        for requested in [false, true] {
            let (mut p, dir) = scripted("");
            let body = says_then(&dir, bad, bad);
            with_model(&mut p, &dir, &body);
            let mut r = row(text);
            r["requested"] = requested.into();
            assert_eq!((p.plan_row(&r), p.n.failed), (1, 1), "{bad}");
            let c = calls(&dir);
            let drop = c.iter().any(|c| c.contains("inbox drop --why refused: "));
            assert_eq!(drop, !requested, "{c:?}");
            assert!(c.iter().any(|c| c.contains("--action refused")), "{c:?}");
            assert_eq!(asked(&dir), 2, "never a third call");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
    // A budget stop on the second call refuses nothing: the next pass has the line.
    let (mut p, dir) = scripted("");
    let body = format!(
        "[ -e '{0}' ] && exit 75\n: >'{0}'\n{1}",
        dir.join("asked").display(),
        says(&no_goal)
    );
    with_model(&mut p, &dir, &body);
    assert_eq!((p.plan_row(&row(text)), p.n.failed), (75, 0));
    assert!(calls(&dir).is_empty(), "nothing is recorded");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_plan_is_filed_from_the_inbox_and_briefs_a_backfilled_row() {
    let plan = json!({"row": "feat(brand): a kit", "goal": "g", "checks": ["c"], "size": "m", "twin": "sc-9"});
    for (backfill, verb) in [(false, " file --as "), (true, " edit --detail ")] {
        let (mut p, dir) = scripted("");
        p.backfill = backfill;
        with_model(&mut p, &dir, &says(&plan));
        assert_eq!(p.plan_row(&row("a kit")), 0);
        assert!(calls(&dir)[0].contains(verb), "{:?}", calls(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_backfilled_row_never_joins_a_twin() {
    let mut p = Plan {
        backfill: true,
        board: json!({"rows": [{"id": "sc-9", "project": "scratch", "owner": "agent", "text": "x"}]}),
        ..Plan::default()
    };
    assert_eq!(p.twin_answer(&row("x"), &json!({"twin": "sc-9"})), None);
    p.backfill = false;
    assert_eq!(p.twin_answer(&row("x"), &json!({"twin": ""})), None);
}

#[test]
fn a_model_call_that_did_not_answer_is_a_failure_unless_the_budget_stopped_it() {
    for (model, rc, failed, why) in [
        ("exit 75", 75, 0, "stopped at its budget"),
        (
            "echo no login; exit 2",
            1,
            1,
            "scratch (a kit): model call failed: no login",
        ),
        (
            "exit 2",
            1,
            1,
            "scratch (a kit): model call failed: no output",
        ),
    ] {
        let (mut p, dir) = scripted("");
        with_model(&mut p, &dir, model);
        assert_eq!(p.plan_row(&row("a kit")), rc);
        assert_eq!((p.n.failed, p.whys), (failed, vec![why.to_string()]));
        assert!(calls(&dir).is_empty(), "nothing is recorded");
        std::fs::remove_dir_all(dir).unwrap();
    }
    let mut p = Plan::default();
    assert_eq!((p.plan_row(&row("a kit")), p.n.failed), (1, 1), "no prompt");
}

/// A dry backfill over two open rows with no brief, the model running `body`: its exit, the rows
/// it briefed and the number of model calls.
fn backfilled(body: &str, types: &str, flags: &str) -> (i32, u32, usize) {
    let r = |id: &str| json!({"id": id, "project": "scratch", "owner": "agent", "state": "open", "unbriefed": true, "text": format!("fix {id}"), "since": id, "details": []});
    let board = json!({"rows": [r("sc-1"), r("sc-2")]});
    let (mut p, dir) = scripted(&format!("board*) echo '{board}';; 'row types') {types};;"));
    let asked = dir.join("asked");
    with_model(
        &mut p,
        &dir,
        &format!("echo >>'{}'\n{body}", asked.display()),
    );
    (p.dry, p.backfill) = (true, true);
    let rc = p.main(&args(&format!("--backfill --dry-run {flags}")));
    let asked = std::fs::read_to_string(asked).unwrap_or_default();
    std::fs::remove_dir_all(dir).unwrap();
    (rc, p.n.planned, asked.lines().count())
}

#[test]
fn a_backfill_briefs_each_row_up_to_its_bound_and_stops_at_the_budget() {
    let plan = says(&json!({"goal": "g", "checks": ["c"]}));
    assert_eq!(backfilled(&plan, "echo feat", ""), (0, 2, 2));
    assert_eq!(backfilled(&plan, "echo feat", "--max 1"), (0, 1, 1));
    assert_eq!(backfilled("exit 75", "echo feat", ""), (75, 0, 1));
    assert_eq!(backfilled("exit 2", "echo feat", ""), (1, 0, 2));
    // a line that failed keeps the pass failed when the budget then stops it
    let then_stops = "n=$(wc -l <\"$(dirname \"$0\")/asked\"); [ \"$n\" -lt 2 ] && exit 2; exit 75";
    assert_eq!(backfilled(then_stops, "echo feat", ""), (1, 0, 2));
}

#[test]
fn with_no_row_types_no_row_is_planned() {
    let plan = says(&json!({"goal": "g", "checks": ["c"]}));
    assert_eq!(backfilled(&plan, "exit 0", ""), (1, 0, 0));
    assert_eq!(backfilled(&plan, "echo feat; exit 1", ""), (1, 0, 0));
}

#[test]
fn a_board_that_does_not_read_fails_the_pass() {
    let (mut p, dir) = scripted("*) exit 1;;");
    p.dry = true;
    assert_eq!(p.main(&args("--dry-run")), 1);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_prompt_lists_the_rows_epics_and_code_of_the_lines_own_project() {
    let (mut p, dir) = scripted("");
    let repo = dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let map = json!({"trackers": {"scratch": {"repo": "scratch", "path": "app"}}, "paths": {(repo.display().to_string()): "scratch"}});
    std::fs::write(dir.join("map.json"), map.to_string()).unwrap();
    p.reg = project_map::Registry::from_path(&dir.join("map.json"));
    let r = |id: &str, project: &str, text: &str| json!({"id": id, "project": project, "owner": "agent", "state": "open", "text": text});
    p.board = json!({"rows": [r("sc-1", "scratch", &"w".repeat(200)), r("ot-1", "other", "x")]});
    let epic = |project: &str, line: &str| Epic {
        project: project.into(),
        id: String::new(),
        line: line.into(),
    };
    p.epics = vec![epic("scratch", "sc-5 menus"), epic("other", "ot-5 x")];
    p.types = "feat".into();
    p.prompt = dir.join("prompt.md");
    std::fs::write(
        &p.prompt,
        "[{{backfill}}|{{p}}|{{lane}}|{{text}}|{{types}}|{{details}}|{{project_epics}}]\n{{code}}\n{{open}}\n",
    )
    .unwrap();
    let mut line = row("a kit");
    line["details"] = json!(["goal: g", "check: c"]);
    let got = String::from_utf8(p.prompt_of(&line).unwrap()).unwrap();
    let code = repo.join("app").display().to_string();
    let open = format!("sc-1\t{}", "w".repeat(155));
    let want = format!("[|scratch|agent|a kit|feat|goal: g\ncheck: c|sc-5 menus]\n{code}\n{open}");
    assert_eq!(got.trim_end(), want);
    assert_eq!(p.code_of("scratch").0, repo.display().to_string());
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(p.code_of("scratch").0, "", "no checkout here");
}
