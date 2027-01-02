//! The gate, run and record of an `--outage` land, and who may ask for one. `run/args.rs` holds that the refusal comes
//! before any of them.

use agent_core::git_fixture::git as sh;

use super::*;

/// Only a session the human opened may ask: an item dispatch, an ask or a resume started is refused even where the
/// caller reads human, and so is any other caller.
#[test]
fn only_a_session_the_human_opened_may_land_past_the_gate() {
    let refusal = |kind: &str, origin: &str| {
        let caller = crate::store::caller::Caller::parse(&format!(r#"{{"kind":"{kind}"}}"#));
        crate::land::run::not_human(true, "it", origin, &caller)
    };
    for origin in ["", "hand"] {
        assert_eq!(refusal("human", origin), None, "{origin}");
    }
    for (kind, origin) in [
        ("human", "dispatch"),
        ("human", "ask"),
        ("human", "resume"),
        ("agent", ""),
        ("agent", "hand"),
    ] {
        let why = refusal(kind, origin).unwrap_or_default();
        assert!(
            why.starts_with("--outage is the human's"),
            "{kind} {origin}: {why}"
        );
        assert!(why.contains("so nothing merged"), "{why}");
    }
}

#[test]
fn only_an_actions_or_webhooks_incident_is_an_outage() {
    let status = r#"[{"name":"GitHub","state":"incident","incidents":[
        {"name":"Actions delayed","impact":"major","components":["Actions","Webhooks"]},
        {"name":"Codespaces down","impact":"major","components":["Codespaces"]},
        {"name":"Hooks late","impact":"minor","components":["Webhooks"]}]}]"#;
    assert_eq!(
        incidents(status).as_deref(),
        Some("Actions delayed (major); Hooks late (minor)")
    );
    assert_eq!(
        incidents(r#"[{"state":"ok","incidents":[]}]"#).as_deref(),
        Some("")
    );
    for unread in ["not json", "[]", r#"[{"state":"unknown"}]"#, ""] {
        assert_eq!(incidents(unread), None, "{unread:?}");
    }
}

#[test]
fn a_head_reached_the_remote_at_its_oldest_entry_for_that_sha() {
    let log = "abc refs/remotes/origin/x@{300}\nfff refs/remotes/origin/x@{200}\nabc refs/remotes/origin/x@{100}";
    assert_eq!(reached(log, "abc"), Some(100));
    assert_eq!(reached(log, "eee"), None);
    assert_eq!(reached("", "abc"), None);
}

#[test]
fn a_pick_past_integ_a_whole_tier_or_a_failed_one_refuses() {
    assert_eq!(
        judge_pick("42", "unit", true, "unit/a.bats\nunit/b.bats\n", ""),
        Ok(strs(&["unit/a.bats", "unit/b.bats"]))
    );
    assert_eq!(judge_pick("42", "rust", true, "", ""), Ok(vec![]));
    let why = |t: &str, ok, out: &str, err: &str| judge_pick("42", t, ok, out, err).unwrap_err();
    assert!(why("ui", true, "web\n", "").starts_with("the change reaches the ui tier (web)"));
    assert!(why("unit", true, "", "unit: all (full: helpers)\n")
        .starts_with("the test pick takes a whole tier (unit: all (full: helpers))"));
    assert_eq!(
        why("integ", false, "", "a\nboom\n"),
        "the test pick, integ tier: boom"
    );
}

#[test]
fn the_workers_are_the_roster_peers_that_are_not_local() {
    let roster: Vec<Value> = [
        r#"{"name":"me","repos":["/me"],"local":false}"#,
        r#"{"name":"ws","repos":["/ws"],"local":true}"#,
        r#"{"name":"w1","repos":["/w1/a","/w1/b"],"local":false}"#,
    ]
    .iter()
    .filter_map(|l| json::parse(l))
    .collect();
    assert_eq!(
        workers(&roster, "", "me").unwrap(),
        [("w1".to_string(), strs(&["/w1/a", "/w1/b"]))]
    );
    assert_eq!(
        workers(&roster, " w1 ", "me").unwrap(),
        [("w1".to_string(), strs(&["/w1/a", "/w1/b"]))]
    );
    for refused in ["ws", "me", "gone", "w1 ws"] {
        let err = workers(&roster, refused, "me").unwrap_err();
        assert!(err.contains("not a roster peer"), "{refused:?}: {err}");
    }
}

#[test]
fn the_quiet_override_only_lengthens_the_wait() {
    assert_eq!(quiet_secs(""), QUIET_S);
    assert_eq!(quiet_secs("0"), QUIET_S);
    assert_eq!(quiet_secs("60"), QUIET_S);
    assert_eq!(quiet_secs("junk"), QUIET_S);
    assert_eq!(quiet_secs(" 7200 "), 7200);
}

#[test]
fn the_body_keeps_one_outage_land_line() {
    let body = "The change.\n\nOutage-land: GitHub: old, w9, 1 tests\nRemoved: none\n";
    assert_eq!(
        with_line(body, "Outage-land: new"),
        "The change.\n\nRemoved: none\n\nOutage-land: new\n"
    );
    assert_eq!(counted("noise\noutage-run: 3 tests\n"), Some("3"));
    assert_eq!(counted("outage-run: x tests\n"), None);
}

#[test]
fn the_record_is_a_held_check_of_tests_yml_on_the_base() {
    let pr = Pr {
        n: "42".into(),
        repo: String::new(),
        fj: String::new(),
        pr_ref: "o/r#42".into(),
    };
    let [slug, tags, label, title, detail] = record(&pr, "main", "fedcba9876543210", "L", 0);
    let at = fleet_base::clock::local_minute(RECHECK_S);
    assert_eq!(slug, "outage-ci-42-r");
    assert_eq!(Some(tags), crate::queue::tags::time_gate(&at));
    assert_eq!(
        label,
        format!("tests.yml on main once Actions is back (held to {at})")
    );
    assert_eq!(
        title,
        "check(ci): run tests.yml on main for o/r#42, merged past the gate in a GitHub outage"
    );
    assert!(detail.starts_with("o/r#42 merged at fedcba987654 by agent-land --outage (L). "));
    assert!(detail.contains("-R o/r --ref main"));
}

#[test]
fn a_repo_file_line_is_a_verb_its_env_and_words_and_anything_else_refuses() {
    assert_eq!(
        parse_steps("# c\n\ncheck KIND=a B=c=d tool x=y\n"),
        Ok(vec![Line {
            verb: "check".into(),
            env: vec![("KIND".into(), "a".into()), ("B".into(), "c=d".into())],
            words: strs(&["tool", "x=y"]),
        }])
    );
    for bad in [
        "run tool",
        "check",
        "check A=b",
        "pick A=b tool",
        "copy a b",
    ] {
        assert!(parse_steps(bad).is_err(), "{bad}");
    }
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// An origin with main and refs/pull/42/head, a checkout of it on the "worker" (w1), and a
/// tests/docker.sh that logs each call with the merge's two parents. The base and head commits.
fn worker_repos(root: &Path) -> (String, String) {
    let (src, origin) = (root.join("src"), root.join("o/r"));
    let (log, red) = (root.join("worker.log"), root.join("red"));
    for d in [&src, &origin] {
        std::fs::create_dir_all(d).unwrap();
    }
    sh(&origin, &["init", "-q", "--bare", "-b", "main"]);
    sh(&src, &["init", "-q", "-b", "main"]);
    agent_core::exec_stub::write_exec(&src.join("tests/bootstrap.sh"), "#!/bin/sh\nexit 0\n");
    agent_core::exec_stub::write_exec(
        &src.join("tests/docker.sh"),
        &format!(
            "#!/bin/sh\necho \"$TEST_IMAGE_KIND $* $(git rev-parse HEAD^1 HEAD^2 | paste -sd' ')\" >>'{}'\n[ ! -f '{}' ]\n",
            log.display(),
            red.display()
        ),
    );
    write(
        &src.join("tests/unit/a.bats"),
        "@test \"a\" { :; }\n@test \"b\" { :; }\n",
    );
    std::fs::create_dir_all(src.join(".agent-land")).unwrap();
    std::fs::write(
        src.join(REPO_FILE),
        "# the dotfiles steps\npick tests/pr-files.sh\ncopy tests/vendor\nsetup tests/bootstrap.sh\n\
         check TEST_IMAGE_KIND=lean tests/docker.sh lint\n\
         check TEST_IMAGE_KIND=lean tests/docker.sh --run tests/secret-scan.sh\n\
         files TEST_IMAGE_KIND=editors tests/docker.sh test-files\n",
    )
    .unwrap();
    let url = origin.to_string_lossy().into_owned();
    sh(&src, &["add", "-A"]);
    sh(&src, &["commit", "-qm", "base"]);
    sh(&src, &["push", "-q", &url, "main"]);
    let base = sh(&src, &["rev-parse", "HEAD"]);
    sh(&src, &["checkout", "-qb", "pr"]);
    write(&src.join("x"), "x\n");
    sh(&src, &["add", "x"]);
    sh(&src, &["commit", "-qm", "pr"]);
    let head = sh(&src, &["rev-parse", "HEAD"]);
    sh(&*src, &["push", "-q", &url, "HEAD:refs/pull/42/head"]);
    sh(root, &["clone", "-q", &url, "w1"]);
    (base, head)
}

#[test]
fn the_worker_tests_the_merge_of_the_head_into_the_base_in_a_worktree_it_removes() {
    let root = std::env::temp_dir().join(format!("outage-work-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (base, head) = worker_repos(&root);
    let (log, red) = (root.join("worker.log"), root.join("red"));
    let clone = root.join("w1").to_string_lossy().into_owned();
    let cache = root.join("cache");
    let job = |head| Job {
        pr: "42",
        head,
        base_sha: &base,
        files: "unit/a.bats",
    };
    let left = || {
        let c = Path::new(&clone);
        (
            sh(c, &["worktree", "list"]).lines().count(),
            sh(c, &["for-each-ref", "refs/agent-land"]),
        )
    };

    assert_eq!(
        work(&job(&head), &clone, &cache),
        Ok("outage-run: 2 tests".to_string())
    );
    let ran = std::fs::read_to_string(&log).unwrap();
    assert_eq!(
        ran.lines().collect::<Vec<_>>(),
        [
            format!("lean lint {base} {head}"),
            format!("lean --run tests/secret-scan.sh {base} {head}"),
            format!("editors test-files FILES=unit/a.bats {base} {head}"),
        ]
    );
    assert_eq!(left(), (1, String::new()));

    // A red exits 1 and cleans up the same; a head origin does not serve cannot start.
    std::fs::write(&red, "").unwrap();
    assert_eq!(
        work(&job(&head), &clone, &cache),
        Err((NO_ANSWER, String::new()))
    );
    assert_eq!(left(), (1, String::new()));
    assert_eq!(
        work(&job(&base), &clone, &cache),
        Err((NOT_STARTED, format!("#42's head on origin is not {base}")))
    );
    assert!(checkout("x/y", std::slice::from_ref(&clone))
        .unwrap_err()
        .starts_with("no checkout of x/y among: "));
    let _ = std::fs::remove_dir_all(&root);
}

// The gate's reads, the worker pick and the note over scripted calls (`test_util::calls`). These were
// agent_land_outage_land.bats cases.

use fleet_base::test_util::calls::Script;

/// PR 42 of o/r on GitHub.
fn pr42() -> Pr {
    Pr {
        n: "42".into(),
        repo: String::new(),
        fj: String::new(),
        pr_ref: "o/r#42".into(),
    }
}

const STATUS: &str = "provider-status --json GitHub";
const RULES: &str = "api repos/o/r/rules/branches/main";
const RULESET: &str = "api repos/o/r/rulesets/7 --jq .current_user_can_bypass";
const SHORT: &str = "git rev-parse --short HEAD";
const FULL: &str = "git rev-parse HEAD";
const ROLLUP: &str = "pr view 42 --json statusCheckRollup";
const REFLOG: &str = "git reflog --date=unix --format=%H %gd refs/remotes/origin/x";

#[test]
fn no_open_actions_or_webhooks_incident_or_no_status_read_keeps_the_gate_before_any_other_read() {
    let gate_of = |rc, status: &str| {
        let s = Script::new();
        s.on(STATUS, rc, status, "");
        let got = gate(&pr42(), "main", "", "", "").unwrap_err();
        assert_eq!(s.log(), [STATUS], "nothing past the status page is read");
        got
    };
    let none = "provider-status names no open GitHub incident on Actions or Webhooks, so the gate stands: agent-land 42 waits for the checks";
    assert_eq!(gate_of(0, r#"[{"state":"ok","incidents":[]}]"#), none);
    let other = r#"[{"state":"incident","incidents":[{"name":"Codespaces down","impact":"major","components":["Codespaces"]}]}]"#;
    assert_eq!(gate_of(0, other), none);
    assert_eq!(
        gate_of(1, ""),
        "provider-status could not read GitHub's status page, so no outage is on record and the gate stands: agent-land 42 waits for the checks"
    );
}

#[test]
fn a_ruleset_this_caller_cannot_bypass_refuses_naming_the_humans_github_lock_action() {
    let rules = r#"[{"type":"pull_request","ruleset_id":3},{"type":"required_status_checks","ruleset_id":7},{"type":"required_status_checks","ruleset_id":7}]"#;
    for (can, ok) in [
        ("always", true),
        ("pull_requests_only", true),
        ("never", false),
        ("", false),
    ] {
        let s = Script::new();
        s.ok(RULES, rules).ok(RULESET, can);
        let got = bypass(&pr42(), "main");
        assert_eq!(
            s.count("rulesets/"),
            1,
            "one read per ruleset that requires checks"
        );
        if ok {
            assert_eq!(got, Ok(()), "{can}");
            continue;
        }
        let shown = if can.is_empty() { "none" } else { can };
        assert_eq!(
            got.unwrap_err(),
            format!("ruleset 7 of o/r requires checks on main and reads current_user_can_bypass: {shown} for this caller, so gh pr merge --admin would be refused: adding the repository admin role as a pull-request bypass actor is the human's github-lock action (capabilities.md); until then agent-land 42 waits for the checks")
        );
    }
}

/// A head with no check listed, whose reflog on origin/x reads REFLOG.
fn quiet_of(rollup: &str, open_runs: &str, reflog: &str) -> Result<(), String> {
    let s = Script::new();
    s.ok(SHORT, "0123456").ok(FULL, "0123456789abcdef");
    s.ok(ROLLUP, rollup).ok(REFLOG, reflog);
    quiet(&pr42(), "origin", "x", open_runs)
}

#[test]
fn a_head_with_checks_an_open_run_a_recent_push_or_no_push_on_record_refuses() {
    let none = r#"{"statusCheckRollup":[]}"#;
    let at = |ago: u64| {
        format!(
            "0123456789abcdef refs/remotes/origin/x@{{{}}}",
            agent_core::now_secs() - ago
        )
    };
    assert_eq!(
        quiet_of(r#"{"statusCheckRollup":[{"name":"Checks"}]}"#, "0", &at(7200)),
        Err("the head 0123456 lists 1 checks, so the gate judges it: agent-land 42 without --outage".into())
    );
    assert_eq!(
        quiet_of(none, "2", &at(7200)),
        Err("2 runs are open on the head 0123456, so the gate judges it: agent-land 42 without --outage".into())
    );
    assert_eq!(
        quiet_of(none, "0", &at(600)),
        Err("0123456 reached origin/x 10m ago, and --outage needs 30m with no checks: agent-land 42 waits out the outage and lands on recovery, or try --outage again later".into())
    );
    let other = "fffffff refs/remotes/origin/x@{100}";
    assert_eq!(
        quiet_of(none, "0", other),
        Err("this checkout has no record of when 0123456 reached origin/x (git reflog), so its quiet time cannot be counted: git fetch origin, then agent-land 42 --outage again in 30m".into())
    );
    assert_eq!(quiet_of(none, "0", &at(7200)), Ok(()));
}

#[test]
fn the_pick_runs_each_tier_against_the_merge_base_and_a_reach_past_integ_refuses() {
    let s = Script::new();
    s.ok("pick unit mb", "tests/unit/a.bats\ntests/unit/b.bats");
    s.ok("pick integ mb", "tests/integ/c.bats");
    for tier in ["rust", "notes", "ui"] {
        s.ok(&format!("pick {tier} mb"), "");
    }
    assert_eq!(
        picked("42", "/r/pick", "mb").as_deref(),
        Ok("tests/unit/a.bats tests/unit/b.bats tests/integ/c.bats")
    );
    assert_eq!(s.count("pick "), 5);
    let s = Script::new();
    s.ok("pick unit mb", "").ok("pick integ mb", "");
    s.ok("pick rust mb", ".local/src/fleet/src/x.rs");
    let why = picked("42", "/r/pick", "mb").unwrap_err();
    assert!(
        why.starts_with("the change reaches the rust tier (.local/src/fleet/src/x.rs)"),
        "{why}"
    );
    assert_eq!(s.count("pick notes"), 0, "the first refusal ends the pick");
}

#[test]
fn the_run_takes_the_first_worker_whose_docker_answers_and_none_answering_merges_nothing() {
    let found = [
        ("w1".to_string(), strs(&["/w1/r"])),
        ("w2".to_string(), strs(&["/w2/a", "/w2/r"])),
        ("w3".to_string(), strs(&["/w3/r"])),
    ];
    let s = Script::new();
    s.on("ssh w1 agent-land store outage-probe", 1, "", "");
    s.ok(
        "ssh w2 agent-land store outage-probe --slug o/r -- /w2/a /w2/r",
        "",
    );
    assert_eq!(first_of(&found, "ssh", "o/r"), Ok(found[1].clone()));
    assert_eq!(s.count("ssh w3"), 0, "the probe stops at the first yes");
    let s = Script::new();
    s.on("outage-probe", 1, "", "");
    assert_eq!(
        first_of(&found, "ssh", "o/r"),
        Err("no fleet worker answered with docker and a checkout of o/r (w1 w2 w3), and the outage run never runs on this machine (a worker on an older agent-land build answers no too)".into())
    );
    assert!(first_of(&[], "ssh", "o/r")
        .unwrap_err()
        .contains("(the roster lists none)"));
}

#[test]
fn a_red_or_timed_out_run_names_its_worker_and_merges_nothing() {
    assert_eq!(
        failed_run("42", "w1", 1, 1800, "lint ok\nnot ok 1 a\n"),
        "the run on w1 exited 1, so nothing merged: fix the red, or agent-land 42 waits for Actions"
    );
    assert_eq!(
        failed_run("42", "w1", TIMED_OUT, 1800, ""),
        "the run on w1 exited 124, past 1800s, so nothing merged: fix the red, or agent-land 42 waits for Actions"
    );
}

#[test]
fn the_note_writes_the_outage_land_line_and_a_failed_edit_merges_nothing() {
    let note = |pr: &Pr| note(pr, "Actions delayed (major)", "w1", "");
    let s = Script::new();
    s.ok(
        "pr view 42 --json body",
        "The change.\n\nOutage-land: GitHub: old, w9, 1 tests",
    );
    s.ok("pr edit 42 --body-file -", "");
    assert_eq!(
        note(&pr42()).as_deref(),
        Ok("Outage-land: GitHub: Actions delayed (major), w1, ? tests")
    );
    assert_eq!(s.count("pr edit 42"), 1);
    let s = Script::new();
    s.ok("pr view 42 --json body", "The change.");
    s.on("pr edit 42", 1, "", "HTTP 422: locked");
    assert_eq!(
        note(&pr42()),
        Err("the Outage-land line goes in the body before the merge, and the edit failed: HTTP 422: locked".into())
    );
}

/// A re-run on the merged PR files tests.yml from the line the body kept (main.rs `run`: outage-recall).
#[test]
fn a_merged_pr_recalls_the_outage_land_line_its_body_kept() {
    let body = "The change.\n\nOutage-land: GitHub: Actions delayed (major), w1, 3 tests\n";
    assert_eq!(
        recalled(body),
        Some("Outage-land: GitHub: Actions delayed (major), w1, 3 tests")
    );
    assert_eq!(recalled("The change.\n"), None);
}

#[test]
fn the_dry_run_line_names_the_gate_and_the_worker_command_and_runs_neither() {
    let s = Script::new();
    let line = plan("42");
    assert!(s.log().is_empty(), "{:?}", s.log());
    for part in [
        "outage: instead of checks: provider-status --json GitHub (an open incident on Actions or Webhooks)",
        "--jq .current_user_can_bypass (always or pull_requests_only)",
        "fleet-host-run <worker> timeout 1800 agent-land store outage-worker --slug <owner>/<repo> --pr 42",
        "agent-queue add --slug outage-ci-42-<repo> --tags at/<+3600s>",
    ] {
        assert!(line.contains(part), "{part}\n{line}");
    }
}

#[test]
fn a_base_that_names_no_runnable_test_pick_has_no_outage_run() {
    let t = fleet_base::test_util::Scratch::new("outage-pick");
    let top = t.0.display().to_string();
    sh(&t.0, &["init", "-q", "-b", "main"]);
    let based = |steps: &str| {
        write(&t.0.join(REPO_FILE), steps);
        sh(&t.0, &["add", "-A"]);
        sh(&t.0, &["commit", "-qm", "base"]);
        sh(&t.0, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    };
    let asked = || {
        let s = Script::new();
        s.ok("git rev-parse --show-toplevel", &top)
            .ok("git merge-base HEAD origin/main", "mb")
            .ok("pick unit mb", "tests/unit/a.bats")
            .ok("pick ", "");
        pick(&pr42(), "origin", "main")
    };
    let none = Err(format!(
        "{top} has no test pick ({REPO_FILE} on origin/main), so no outage run can stand in for its CI"
    ));
    based("setup tests/bootstrap.sh\n");
    assert_eq!(asked(), none);
    write(&t.0.join("pick"), "#!/bin/sh\n");
    based("setup tests/bootstrap.sh\npick pick\n");
    assert_eq!(asked(), none, "a pick that is not executable");
    agent_core::exec_stub::write_exec(&t.0.join("pick"), "#!/bin/sh\n");
    assert_eq!(asked(), Ok("tests/unit/a.bats".into()));
}

#[test]
fn a_gate_that_stands_answers_no() {
    let s = Script::new();
    s.ok(STATUS, r#"[{"state":"ok","incidents":[]}]"#);
    assert_eq!(answer_gate(&pr42(), "main", "", "", ""), NO_ANSWER);
}
