use std::process::Command;

use super::*;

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
        workers(&roster, "", "me"),
        [("w1".to_string(), strs(&["/w1/a", "/w1/b"]))]
    );
    assert_eq!(
        workers(&roster, " ws gone ", "me"),
        [
            ("ws".to_string(), strs(&["/ws"])),
            ("gone".to_string(), vec![])
        ]
    );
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
    assert_eq!(tags, format!("at:{at}"));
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

/// git in `dir`, which must succeed: its stdout, trimmed.
fn sh(dir: &Path, args: &[&str]) -> String {
    let o = fleet_base::output(
        Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args),
    )
    .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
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
    write(&src.join("tests/bootstrap.sh"), "#!/bin/sh\nexit 0\n");
    write(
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
        "# the dotfiles steps\npick tests/pick.sh\ncopy tests/vendor\nsetup tests/bootstrap.sh\n\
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
    sh(&src, &["push", "-q", &url, "HEAD:refs/pull/42/head"]);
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
