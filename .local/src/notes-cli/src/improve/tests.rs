use super::*;

fn project(tag: &str) -> (std::path::PathBuf, Profile, Logger) {
    let root = std::env::temp_dir().join(format!("improve-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let mut p = crate::config::test_profile(&root.to_string_lossy());
    let projects = root.join("lab/projects/current");
    let dir = projects.join("demo");
    fs::create_dir_all(&dir).unwrap();
    let index = root.join("lab/projects/index.md");
    fs::write(
        &index,
        "## Current\n- [[lab/projects/current/demo/summary|demo]]\n",
    )
    .unwrap();
    fs::write(dir.join("summary.md"), "# demo\n").unwrap();
    fs::write(dir.join("README.md"), "# demo\n\n## Tasks\n- [ ] row\n").unwrap();
    fs::write(dir.join("ideas.md"), "# demo - ideas\n\nmine, by hand\n").unwrap();
    p.projects = Some(projects);
    p.project_index = Some(index);
    let log = Logger::new(root.join(".state/log"), false);
    (root, p, log)
}

#[test]
fn a_line_naming_a_plan_file_is_refused_and_writes_nothing() {
    let (root, p, log) = project("plan");
    let dir = root.join("lab/projects/current/demo");
    let line = "feat(demo): move it to rust, plan ~/.claude-bnb/plans/x.md";
    assert_eq!(
        save(&p, &log, "demo", None, line, None).unwrap(),
        HEALTH_EXIT
    );
    assert!(!dir.join(IMPROVEMENTS).exists());
    assert!(names_plan(
        "see ~/.claude/plans/x.md and ~/.claude-max4/plans/p/y.md"
    ));
    // NEGATIVE CONTROL: the same words without the plan path are kept.
    assert!(!names_plan("a .claude-notes file, and plans/ elsewhere"));
    assert!(!names_plan("docs/plans/x.md and ./plans/y.md"));
    let ok = "feat(demo): move it to rust";
    assert_eq!(save(&p, &log, "demo", None, ok, None).unwrap(), 0);
    assert!(dir.join(IMPROVEMENTS).exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_first_write_makes_the_file_from_the_template_and_ideas_md_is_untouched() {
    let (root, p, log) = project("first");
    let dir = root.join("lab/projects/current/demo");
    let before = fs::read(dir.join("ideas.md")).unwrap();
    assert_eq!(
        save(
            &p,
            &log,
            "demo",
            Some("polish"),
            "a nicer empty state #agent #from/sess1 #low #normal",
            None,
        )
        .unwrap(),
        0
    );
    let got = fs::read_to_string(dir.join(IMPROVEMENTS)).unwrap();
    assert!(
        got.starts_with("# demo - improvements\n\nNice-to-haves agents found"),
        "{got}"
    );
    assert!(got.contains("\n- a nicer empty state ("), "{got}");
    assert!(
        !got.contains("#from/") && !got.contains("#low") && !got.contains("#normal"),
        "{got}"
    );
    assert_eq!(
        fs::read(dir.join("ideas.md")).unwrap(),
        before,
        "ideas.md is the person's"
    );
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    assert!(
        rec.contains("\"action\":\"improvement\"")
            && rec.contains("\"to\":\"demo\"")
            && rec.contains("a nicer empty state"),
        "{rec}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn health_work_is_refused_for_each_kind_and_a_nicety_is_kept() {
    let (root, p, log) = project("health");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    for (text, kind) in [
        ("meet the prod stage standard", "stage"),
        ("alerting fires 3x a day on a clean run", "alert"),
        ("sweep is slow, 40s a pass", "perf"),
        ("build performance dropped 30% on the nightly", "stem"),
        ("3 timeouts a day in the sweep", "stem"),
    ] {
        assert_eq!(
            save(&p, &log, "demo", None, text, None).unwrap(),
            HEALTH_EXIT,
            "{kind}: {text}"
        );
    }
    assert!(!f.exists(), "a refusal writes nothing");
    let rec = fs::read_to_string(ingest::path(&p)).unwrap_or_default();
    assert!(
        !rec.contains("improvement"),
        "a refusal records nothing: {rec}"
    );
    // NEGATIVE CONTROLS: polish, and a fault word with no measured number (an id is no number).
    for text in [
        "a nicer empty state",
        "the CI badge colour, row ar-5401",
        "slow fade on the menu",
        "add testimonial carousel, up to standardize labels",
        "memory icon for the 3 settings tabs",
        "alert dialog redesign (2026-11-24)",
    ] {
        assert_eq!(
            save(&p, &log, "demo", None, text, None).unwrap(),
            0,
            "{text}"
        );
    }
    // Test and CI work is health work, yet an agent's is refused at the board whatever it
    // names (gate::kind_refusal, the human 2026-12-31), so this list keeps it.
    for text in [
        "add a bats case for the parser",
        "coverage for the sweep",
        "CI takes 14 min on the nightly #c1124",
        "add tests for the parser",
    ] {
        assert!(health_of(text).is_some(), "{text}");
        assert_eq!(
            save(&p, &log, "demo", None, text, None).unwrap(),
            0,
            "{text}"
        );
    }
    assert_eq!(fs::read_to_string(&f).unwrap().matches("\n- ").count(), 10);
    let _ = fs::remove_dir_all(&root);
}

/// ar-7912: a security fault or broken behaviour is board work with no number (pmp-345 sat in
/// improvements.md on no board), and a nicety that names a secret or a fault word is kept.
#[test]
fn a_security_fault_or_broken_behaviour_is_refused_with_no_number() {
    let (root, p, log) = project("fault-now");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    for (text, kind) in [
        (
            "Square bearer token logged to pmp-api.log on the prod path",
            "security",
        ),
        ("the api key is printed in the deploy output", "security"),
        ("an auth bypass on the admin route", "security"),
        (
            "fix(hub): the session cookie is hardcoded in the page",
            "security",
        ),
        ("the export crashes on an empty board", "broken"),
        ("saving a note fails and loses data", "broken"),
        ("the hub is down after a reload", "broken"),
        ("login failure on mobile Safari", "broken"),
    ] {
        assert_eq!(
            save(&p, &log, "demo", None, text, None).unwrap(),
            HEALTH_EXIT,
            "{kind}: {text}"
        );
    }
    assert!(!f.exists(), "a refusal writes nothing");
    // NEGATIVE CONTROLS: polish, a secret named with no way out, a fault word in no fault (the
    // intake gate's own negatives among them), whole words only, and a row typed as a feature.
    let kept = [
        "tidy the help text wording",
        "a token count chip on the usage tab",
        "a show password toggle on the login form",
        "the menu logs twice",
        "a reaped item restarts",
        "add a message broker adapter",
        "a token printer preview",
        "error message wording",
        "feat(sessions): a watch for stuck panes",
    ];
    for text in kept {
        assert_eq!(
            save(&p, &log, "demo", None, text, None).unwrap(),
            0,
            "{text}"
        );
    }
    let n = fs::read_to_string(&f).unwrap().matches("\n- ").count();
    assert_eq!(n, kept.len());
    let _ = fs::remove_dir_all(&root);
}

/// ar-10733: a slug tag's words are bookkeeping, not the row's own, so a plan slug with `stuck` in
/// it names no broken behaviour; the same words in the prose still do.
#[test]
fn a_fault_word_in_a_tag_slug_is_kept_and_in_the_prose_is_refused() {
    let (root, p, log) = project("tag-slug");
    let tagged = "tidy the panel wording #plan/agent-stuck-fix #size/s";
    assert_eq!(health_of(tagged), None, "{tagged}");
    assert_eq!(save(&p, &log, "demo", None, tagged, None).unwrap(), 0);
    let prose = "tidy the panel wording, the agent is stuck";
    assert_eq!(health_of(prose), Some("fixes broken behaviour"), "{prose}");
    assert_eq!(
        save(&p, &log, "demo", None, prose, None).unwrap(),
        HEALTH_EXIT
    );
    // A bare topic tag is the row's own word: `#ci` with a measured number is still health work.
    let topic = "the nightly build takes 14 min #ci";
    assert!(health_of(topic).is_some(), "{topic}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_verify_gap_under_its_epic_is_board_work_on_its_text_or_its_session_line() {
    let (root, p, log) = project("verify");
    let mut ev = Event::new(
        "item-added",
        "",
        "agent-runtime",
        "check(epics): verify ar-4819 the views epic",
    );
    ev.item = Some("verify-ar-4819-2".into());
    ingest::record(&p, &ev);
    let mut other = Event::new("item-added", "", "agent-runtime", "fix(views): a row");
    other.item = Some("ar-6520".into());
    ingest::record(&p, &other);
    let gap = "fix(views): the tab drops its filter #of/ar-4819 #agent #from/verify-ar-4819-2";
    assert!(
        board_work(&p, gap, None).unwrap().is_some(),
        "the gap's own #from/"
    );
    assert!(
        board_work(
            &p,
            "fix(views): the tab drops its filter #of/ar-4819",
            Some(gap)
        )
        .unwrap()
        .is_some(),
        "a board row's words, its #from/ on the was: line"
    );
    assert_eq!(
        save(&p, &log, "demo", None, gap, None).unwrap(),
        HEALTH_EXIT
    );
    // A gap that is test work too: the gate admits it as a verify gap, so it is board work.
    let tested =
        "test(views): no test covers the tab filter #of/ar-4819 #agent #from/verify-ar-4819-2";
    assert!(board_work(&p, tested, None).unwrap().is_some(), "{tested}");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    assert!(!f.exists(), "a refusal writes nothing");
    // NEGATIVE CONTROLS: a verify pass's follow-up under no epic it verifies (the gate refuses
    // it too, so it is kept here, never stranded), an item that is no verify, one in no record.
    for (text, line) in [
        ("a nicer tab #agent #from/verify-ar-4819-2", None),
        ("a nicer tab #of/ar-1 #agent #from/verify-ar-4819-2", None),
        ("a nicer tab #agent #from/ar-6520", None),
        ("a nicer tab #agent #from/verify-ar-9-9", None),
        ("a nicer tab", Some("a nicer tab #agent #from/ar-6520")),
        ("a nicer tab", None),
    ] {
        assert_eq!(board_work(&p, text, line).unwrap(), None, "{text} {line:?}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn check_asks_without_writing() {
    assert!(health_of("meet the prod stage standard #low #agent").is_some());
    assert_eq!(health_of("a nicer empty state"), None);
}

/// ar-10988: a watch named for the fault it looks for is no evidence of one.
#[test]
fn an_alarm_rows_own_words_are_no_health_work() {
    for text in [
        "check(watch): intake-stuck tripped since 2026-12-20 #normal #why/fault",
        "- [ ] #agent #from/fleet-bench check(watch): x tripped, expected: no failed run",
        "#red check(alert): JobFailed gc firing, 3 timeouts a day #low #why/minor-fault",
    ] {
        assert_eq!(health_of(text), None, "{text}");
    }
    // NEGATIVE CONTROL: another row that names an alarm is judged by its words.
    let fix = "fix(triage): check(watch): intake-stuck is broken";
    assert_eq!(health_of(fix), Some("fixes broken behaviour"));
}

#[test]
fn a_line_carrying_the_persons_want_is_refused_and_a_machine_want_is_kept() {
    let (root, p, log) = project("want");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    // The gate never refuses the person's ask (admission row notes-gate-want), so a shelved one
    // is their words lost (ar-12979): on the text, or on the session line it came from.
    let text = "fix(notes): rename the sync flag #normal #why/fault";
    for (t, line) in [
        (format!("#want/human {text}"), None),
        (format!("{text} #want/voice"), None),
        (
            text.to_string(),
            Some(format!("#from/abc12345 #want/human {text}")),
        ),
    ] {
        assert!(
            board_work(&p, &t, line.as_deref()).unwrap().is_some(),
            "{t}"
        );
    }
    let want = format!("#from/abc12345 #want/human {text}");
    assert_eq!(
        save(&p, &log, "demo", None, &want, None).unwrap(),
        HEALTH_EXIT
    );
    assert!(!f.exists(), "a refused want writes nothing");
    // NEGATIVE CONTROLS: a machine channel (`outbox`, `ask`) is no ask, and no want is no ask.
    for t in [
        format!("#want/outbox {text}"),
        format!("#want/ask {text}"),
        text.to_string(),
    ] {
        assert_eq!(board_work(&p, &t, None).unwrap(), None, "{t}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_critical_reason_is_refused_and_a_plain_fault_is_kept() {
    let (root, p, _) = project("reason");
    // The gate admits each of these (gate::refusal_in), so a shelved one is lost work (ar-9020).
    for text in [
        "check(alert): NodeLoadHigh raspberrypi firing #high #why/firing-alert",
        "check(watch): disk-free tripped since 12-08 #high #why/runtime-fault",
        "fix(notes): rename the sync flag #high #why/runtime-fault",
        "fix(hub): the board is down #urgent #why/outage",
    ] {
        assert!(board_work(&p, text, None).unwrap().is_some(), "{text}");
    }
    // CI work is no board work whatever its reason (gate::kind_refusal refuses it there).
    let red = "fix(ci): main is red on the bats job #why/red-main";
    assert_eq!(board_work(&p, red, None).unwrap(), None, "{red}");
    let plain = "fix(notes): rename the sync flag";
    let was = "fix(notes): rename the sync flag #high #why/runtime-fault #agent";
    assert!(
        board_work(&p, plain, Some(was)).unwrap().is_some(),
        "the reason on its was: line"
    );
    // NEGATIVE CONTROLS: a reason below high, or one the gate never admits on its own, stays an
    // improvement, as does no reason at all. A firing alert or tripped watch is no exception:
    // its row's level says whether it is a live red (ar-10988).
    for text in [
        plain,
        "check(alert): NodeLoadHigh raspberrypi firing #normal #why/fault",
        "check(watch): disk-free tripped since 12-08 #low #why/minor-fault",
        "check(probe): ssh-razer firing since 12-10",
        "fix(ui): a nicer toast when an alert fires",
        "fix(dispatch): a log line says start twice #normal #why/fault",
        "fix(ui): a typo in the footer #why/quick-fault",
        "chore(ui): a nicer empty state #why/requested",
        "chore(notes): tidy the help text #low #why/upkeep",
        "an alert dialog redesign",
        "feat(game): weapon firing feedback",
        "feat(alerts): a probe that fires on stuck panes",
    ] {
        assert_eq!(board_work(&p, text, None).unwrap(), None, "{text}");
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_merged_prs_after_deploy_check_is_board_work_and_other_deploy_lines_are_kept() {
    for text in [
        // as triage hands over a held step, then as a queue add with an origin, then the row filed
        "#agent #from/ar-10700 check(deploy): read rust jobs created_at to started_at over the \
         #high #at/2026-12-21/2200 #needs/cluster #owner/agent",
        "#agent #from/ar-9669 #origin/agent-queue check(deploy): recheck the hub page #high",
        "- [ ] check(deploy): read the menu page (left by o/r#42) #low #why/upkeep",
    ] {
        assert_eq!(
            health_of(text),
            Some("checks a merged change once it is live"),
            "{text}"
        );
    }
    // NEGATIVE CONTROLS: deploy work that is no merged PR's step.
    for text in [
        "chore(deploy): tidy the help text",
        "feat(deploy): a nicer progress line",
        "check(docs): read the deploy page",
        "a nicer check(deploy): title",
    ] {
        assert_eq!(health_of(text), None, "{text}");
    }
}

#[test]
fn a_line_that_lands_a_named_pr_is_board_work_and_other_land_lines_are_kept() {
    for text in [
        // land-7829 as its session wrote it (ar-12799), then the plain forms
        "#agent #from/ar-12550 fix(agent-runtime): land BlackNBrownStudios/.dotfiles#7829 \
         (ar-12678's fix: overlay gate refuses a #high #owner/agent",
        "land PR #7829",
        "chore(dotfiles): land pr 7829, it is green",
        "- [ ] land #42: merge main first #normal #why/upkeep",
        "land dotfiles#42",
        "land https://github.com/o/r/pull/42",
        "land PRs #41 and #42",
        "fix: land #42",
        "chore: land PR #42",
        "land the PR #42",
        "land the open PR #42",
        "land (#42)",
        "land https://github.com/o/r/pull/42#issuecomment-1",
    ] {
        assert_eq!(
            health_of(text),
            Some("lands an open pull request"),
            "{text}"
        );
    }
    // NEGATIVE CONTROLS: landing that names no PR, or a PR named past the first word.
    for text in [
        "land the committed branch forgejo-ops-worker-logs",
        "chore(deploy): land the PRs the human approved: platform 1833",
        "feat(ui): a landing page for #42",
        "fix(land): the gate reads #42 wrong when main moves",
        "land the page",
        "land pr later",
        "land the open branch 42",
    ] {
        assert_eq!(land_pr(&one_line(text)), None, "{text}");
    }
    // What inbox-triage's `notes improve` call does with the session's line: the land line is
    // refused (exit 3, so triage files it as a row) and writes nothing; the branch is kept.
    let (root, p, log) = project("land-pr");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    let land = "#agent #from/ar-12550 fix(demo): land o/.dotfiles#7829, the gate fix #owner/agent";
    assert_eq!(
        save(&p, &log, "demo", None, land, None).unwrap(),
        HEALTH_EXIT
    );
    assert!(!f.exists(), "a refused land line was written: {land}");
    let branch = "#agent #from/ar-12552 chore(deploy): land the committed branch lobby-x";
    assert_eq!(save(&p, &log, "demo", None, branch, None).unwrap(), 0);
    let kept = fs::read_to_string(&f).unwrap();
    assert!(
        kept.contains("lobby-x") && !kept.contains("#7829"),
        "{kept}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_second_line_appends_and_a_repeat_adds_nothing() {
    let (root, p, log) = project("repeat");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    save(&p, &log, "demo", None, "first nicety", None).unwrap();
    save(&p, &log, "demo", None, "second nicety", None).unwrap();
    save(&p, &log, "demo", None, "first   nicety", None).unwrap();
    let got = fs::read_to_string(&f).unwrap();
    assert_eq!(got.matches("first nicety").count(), 1, "{got}");
    assert_eq!(got.matches("# demo - improvements").count(), 1, "{got}");
    assert!(got.contains("second nicety"), "{got}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_repeat_records_one_event_and_routing_tags_are_stripped() {
    let (root, p, log) = project("event");
    save(
        &p,
        &log,
        "demo",
        None,
        "nicety #size/s #pts/1 #p:demo #plan #go #of/x",
        None,
    )
    .unwrap();
    save(&p, &log, "demo", None, "nicety", None).unwrap();
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    assert_eq!(
        rec.matches("\"action\":\"improvement\"").count(),
        1,
        "{rec}"
    );
    let got =
        fs::read_to_string(root.join("lab/projects/current/demo").join(IMPROVEMENTS)).unwrap();
    assert!(got.contains("\n- nicety ("), "{got}");
    assert!(
        !got.contains("#size") && !got.contains("#plan") && !got.contains("#go"),
        "{got}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_unreadable_file_is_an_error_not_an_empty_one() {
    let dir = std::env::temp_dir().join(format!("improve-unread-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    // A directory where the file should be: reading it fails with something but NotFound.
    fs::create_dir_all(dir.join(IMPROVEMENTS)).unwrap();
    assert!(append(&dir, "demo", IMPROVEMENTS, "x", "2026-11-19").is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn any_file_but_improvements_md_is_refused() {
    let dir = std::env::temp_dir().join(format!("improve-guard-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("ideas.md"), "mine\n").unwrap();
    for f in ["ideas.md", "../ideas.md", "summary.md"] {
        assert!(append(&dir, "demo", f, "x", "2026-11-19").is_err(), "{f}");
    }
    assert_eq!(fs::read_to_string(dir.join("ideas.md")).unwrap(), "mine\n");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn an_empty_text_and_an_unknown_project_write_nothing() {
    let (root, p, log) = project("bad");
    assert_eq!(
        save(&p, &log, "demo", None, "  #agent  #low ", None).unwrap(),
        1
    );
    assert!(save(&p, &log, "nosuch", None, "x", None).is_err());
    assert!(!root
        .join("lab/projects/current/demo")
        .join(IMPROVEMENTS)
        .exists());
    assert!(!ingest::path(&p).exists());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn close_removes_the_one_line_and_logs_the_proof() {
    let (root, p, log) = project("close");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    for t in [
        "a nicer empty state",
        "a nicer empty state for the inbox",
        "dark mode",
    ] {
        assert_eq!(save(&p, &log, "demo", None, t, None).unwrap(), 0);
    }
    // Whole-text match wins over a longer line that contains it.
    assert_eq!(
        close(&p, &log, "demo", "a nicer empty state", "row:ar-1234").unwrap(),
        0
    );
    let got = fs::read_to_string(&f).unwrap();
    assert!(
        !got.contains("\n- a nicer empty state (")
            && got.contains("- a nicer empty state for the inbox (")
            && got.contains("- dark mode ("),
        "{got}"
    );
    assert!(got.starts_with("# demo - improvements\n"), "{got}");
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    let ev = rec
        .lines()
        .find(|l| l.contains("\"action\":\"improvement-closed\""))
        .unwrap();
    assert!(
        ev.contains("\"why\":\"row:ar-1234\"") && ev.contains("\"text\":\"a nicer empty state\""),
        "{ev}"
    );
    // A pr proof lands on the event's pr field.
    assert_eq!(
        close(&p, &log, "demo", "dark mode", "pr:owner/repo#12").unwrap(),
        0
    );
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    assert!(rec.contains("\"pr\":\"owner/repo#12\""), "{rec}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn an_ambiguous_missing_or_unproved_close_writes_nothing_and_exits_1() {
    let (root, p, log) = project("close-bad");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    for t in ["polish the inbox page", "polish the board page"] {
        assert_eq!(save(&p, &log, "demo", None, t, None).unwrap(), 0);
    }
    let before = fs::read_to_string(&f).unwrap();
    let events = fs::read_to_string(ingest::path(&p)).unwrap();
    for (text, proof) in [
        ("polish", "row:ar-1"),
        ("nothing like it", "row:ar-1"),
        ("polish the inbox page", "pr:12"),
        ("polish the inbox page", "whatever"),
        ("polish the inbox page", "commit:xyz"),
        ("polish the inbox page", "note:"),
        ("polish the inbox page", "pr: owner/repo"),
    ] {
        assert_eq!(
            close(&p, &log, "demo", text, proof).unwrap(),
            1,
            "{text} {proof}"
        );
    }
    assert_eq!(fs::read_to_string(&f).unwrap(), before);
    assert_eq!(fs::read_to_string(ingest::path(&p)).unwrap(), events);
    assert_eq!(
        check_proof("commit:0123abc").as_deref(),
        Ok("commit:0123abc")
    );
    assert_eq!(
        check_proof(" note:stale, shipped ").as_deref(),
        Ok("note:stale, shipped")
    );
    assert_eq!(
        check_proof("pr: owner/repo#12").as_deref(),
        Ok("pr:owner/repo#12")
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_101st_line_closes_the_oldest_line_but_a_human_want() {
    let (root, p, log) = project("cap");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    // `notes improve` refuses a want (board_work), so the kept line is one written before it did.
    let want = "keep this one #want/human";
    assert_eq!(save(&p, &log, "demo", None, "seed", None).unwrap(), 0);
    let seeded = fs::read_to_string(&f)
        .unwrap()
        .replace("- seed (", &format!("- {want} ("));
    fs::write(&f, seeded).unwrap();
    for n in 1..=CAP {
        assert_eq!(
            save(&p, &log, "demo", None, &format!("nicety {n}"), None).unwrap(),
            0
        );
    }
    let got = fs::read_to_string(&f).unwrap();
    assert_eq!(got.lines().filter(|l| l.starts_with("- ")).count(), CAP);
    assert!(got.contains(&format!("- {want} (")), "{got}");
    assert!(
        !got.contains("- nicety 1 (") && got.contains("- nicety 2 ("),
        "{got}"
    );
    assert!(got.contains(&format!("- nicety {CAP} (")), "{got}");
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    let closed: Vec<&str> = rec
        .lines()
        .filter(|l| l.contains("\"action\":\"improvement-closed\""))
        .collect();
    assert_eq!(closed.len(), 1, "{rec}");
    assert!(
        closed[0].contains("\"why\":\"note:evicted at cap\"")
            && closed[0].contains("\"text\":\"nicety 1\""),
        "{}",
        closed[0]
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_cap_never_closes_a_line_the_gate_calls_board_work() {
    let (root, p, log) = project("cap-board");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    assert_eq!(save(&p, &log, "demo", None, "a nicety", None).unwrap(), 0);
    // Written before the gate refused its kind: `save` would refuse it now.
    let board = "sweep is slow, 40s a pass";
    let have = fs::read_to_string(&f).unwrap();
    fs::write(
        &f,
        have.replace(
            "- a nicety (",
            &format!("- {board} (2026-11-25)\n- a nicety ("),
        ),
    )
    .unwrap();
    for n in 1..=CAP {
        assert_eq!(
            save(&p, &log, "demo", None, &format!("nicety {n}"), None).unwrap(),
            0
        );
    }
    let got = fs::read_to_string(&f).unwrap();
    assert!(got.contains(&format!("- {board} (")), "{got}");
    assert_eq!(got.lines().filter(|l| l.starts_with("- ")).count(), CAP);
    // NEGATIVE CONTROL: the niceties around it are the ones the cap closed.
    assert!(
        !got.contains("- a nicety (")
            && !got.contains("- nicety 1 (")
            && got.contains("- nicety 2 ("),
        "{got}"
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_new_line_past_a_full_file_of_human_wants_is_kept() {
    let (root, p, log) = project("cap-wants");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    for n in 1..=CAP {
        assert_eq!(
            save(&p, &log, "demo", None, &format!("want {n}"), None).unwrap(),
            0
        );
    }
    // Lines kept before `notes improve` refused a want (board_work): it writes none today.
    let mut have = fs::read_to_string(&f).unwrap();
    for n in 1..=CAP {
        have = have.replace(
            &format!("- want {n} ("),
            &format!("- want {n} #want/human ("),
        );
    }
    fs::write(&f, have).unwrap();
    assert_eq!(save(&p, &log, "demo", None, "a nicety", None).unwrap(), 0);
    let got = fs::read_to_string(&f).unwrap();
    assert_eq!(got.lines().filter(|l| l.starts_with("- ")).count(), CAP + 1);
    assert!(got.contains("- a nicety ("), "{got}");
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    assert!(!rec.contains("improvement-closed"), "{rec}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_line_copied_with_its_stamp_closes_and_a_note_proof_fills_no_pr_or_sha() {
    let (root, p, log) = project("close-copy");
    let f = root.join("lab/projects/current/demo").join(IMPROVEMENTS);
    assert_eq!(save(&p, &log, "demo", None, "dark mode", None).unwrap(), 0);
    let stamped = fs::read_to_string(&f)
        .unwrap()
        .lines()
        .find(|l| l.starts_with("- dark mode"))
        .unwrap()
        .to_string();
    let proof = "note:stale, fixed in commit:abc1234 earlier";
    assert_eq!(close(&p, &log, "demo", &stamped, proof).unwrap(), 0);
    assert!(!fs::read_to_string(&f).unwrap().contains("dark mode"));
    let rec = fs::read_to_string(ingest::path(&p)).unwrap();
    let ev = rec
        .lines()
        .find(|l| l.contains("improvement-closed"))
        .unwrap();
    assert!(!ev.contains("\"sha\"") && !ev.contains("\"pr\""), "{ev}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_close_flags_parse_together_and_alone_they_do_not() {
    use clap::Parser;
    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        a: Args,
    }
    let ok = Cli::try_parse_from(["x", "demo", "--close", "dark mode", "--proof", "row:ar-1"]);
    assert!(ok.is_ok());
    for bad in [
        vec!["x", "demo", "--close", "dark mode"],
        vec!["x", "demo", "--proof", "row:ar-1", "polish"],
        vec!["x", "demo", "--close", "a", "--proof", "row:1", "extra"],
        vec!["x", "demo", "--close", "a", "--proof", "row:1", "--check"],
    ] {
        assert!(Cli::try_parse_from(bad.clone()).is_err(), "{bad:?}");
    }
    assert!(Cli::try_parse_from(["x", "demo", "--", "a nicety"]).is_ok());
}
