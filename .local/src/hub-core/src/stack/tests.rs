use super::*;

#[test]
fn a_verdict_word_has_one_level_for_both_surfaces() {
    assert_eq!(Rule::level_of(OK), Level::Ok);
    assert_eq!(Rule::level_of("dead"), Level::Bad);
    for w in [
        "stale",
        "moved",
        "restates",
        "layer",
        "absent",
        "a word fleet-bench adds",
    ] {
        assert_eq!(Rule::level_of(w), Level::Warn, "{w}");
    }
    assert_eq!(Flow::level_of(OK), Level::Ok);
    assert_eq!(Flow::level_of("unchecked"), Level::Warn);
    assert_eq!(Flow::level_of("broken"), Level::Bad);
}

struct Fixed(Result<String, String>);
impl Runner for Fixed {
    fn run(&self, _argv: &[String]) -> Result<String, String> {
        self.0.clone()
    }
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("hub-stack-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn put(p: &Path, text: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn fixture(tag: &str) -> Paths {
    let d = tmp(tag);
    let p = Paths {
        skills: d.join("skills"),
        agents: d.join("agents"),
        private: d.join("private"),
        settings: d.join("settings.json"),
        codex_hooks: d.join("hooks.json"),
        hooks: d.join("hooks"),
        drift: d.join("drift"),
        tokens: d.join("tokens"),
        runners: d.join("runners"),
        rule_files: d.join("rules"),
        architecture: d.join("ARCHITECTURE.md"),
        home: d.clone(),
        repos: vec![d.join("pub"), d.join("priv")],
    };
    put(
            &p.skills.join("shepherd/SKILL.md"),
            "---\nname: shepherd\ndescription: >-\n  Move every session\n  through its plan.\nmetadata:\n  category: monitoring\n  tags: [a, b]\n---\n# shepherd\n",
        );
    put(
            &p.skills.join("hz-build/SKILL.md"),
            "---\nname: hz-build\ndescription: \"Build a Quest app\"\npaths:\n  - \"**/*.unity\"\n  - Packages/**\nmetadata:\n  category: ops\n---\n",
        );
    put(&p.skills.join("bare/SKILL.md"), "no frontmatter\n");
    put(
            &p.agents.join("root-cause-analyst.md"),
            "---\nname: root-cause-analyst\ndescription: >-\n  Read-only investigator.\ntools: Read, Grep, Bash\n---\n",
        );
    put(
        &p.settings,
        r#"{"hooks":{"PreToolUse":[{"matcher":"Bash|Read","hooks":[{"type":"command","command":"python3 /nope/block-poll.py"}]}],"Stop":[{"matcher":"","hooks":[{"type":"command","command":"echo hi"}]}]}}"#,
    );
    put(&p.codex_hooks, r#"{"hooks":{}}"#);
    put(&p.hooks.join("stop-post.d/88-ask-filed.sh"), "#!/bin/sh\n");
    put(
        &p.drift.join("20261117/skills.json"),
        r#"{"findings":[{"type":"UNUSED","skill":"hz-build","item":"30d","detail":"x"}]}"#,
    );
    put(
        &p.drift.join("20261118/skills.json"),
        r#"{"findings":[{"type":"DEADPATH","skill":"shepherd","item":"~/gone","detail":"path does not exist"},{"type":"DEADPATH","skill":"shepherd","item":"~/gone2","detail":"y"}]}"#,
    );
    put(
        &p.tokens.join("2026-11-17.json"),
        r#"{"by_skill":[{"skill":"shepherd","spans":3,"sessions":2}]}"#,
    );
    put(
        &p.tokens.join("2026-11-18.json"),
        r#"{"by_skill":[{"skill":"shepherd","spans":2,"sessions":2}]}"#,
    );
    put(
        &p.runners.join("fleet-shepherd.conf"),
        "NAME=x\nSKILL='shepherd'\n",
    );
    put(&p.runners.join("dream.conf"), "NAME=dream\n");
    put(
        &p.rule_files.join("agent-runtime.md"),
        "---\npaths:\n  - \".local/bin/agentctl*\"\n---\n# rules\n",
    );
    put(&p.architecture, ARCH);
    put(&d.join("docs/states.md"), STATES_MD);
    put(&d.join("docs/close.svg"), "<svg/>");
    put(&d.join("priv/tests/states.bats"), "");
    p
}

const ARCH: &str = "# map\n\n## Flows\n\n| Flow | Question | Defined in | Picture | Checked by |\n| --- | --- | --- | --- | --- |\n| Close verdict | may it close? | `~/docs/states.md#close-verdict` | `~/docs/close.svg` | `tests/states.bats` |\n| Chain | what runs after what? | `~/docs/states.md#the-chain-a---b` | - | None |\n| Gone | ? | `~/docs/states.md#nope` | `~/docs/gone.svg` | `tests/gone.bats` |\n| Short | ? |\n\n### Notes\n\n| Flow | Question | Defined in | Picture | Checked by |\n| --- | --- | --- | --- | --- |\n| Bogus | ? | - | - | - |\n\n## Instruments\n\n| a | b |\n";

const STATES_MD: &str = "# states\n\n## Close verdict\n\n![close](close.svg)\n\nOne chain.\n\n```sh\n# not a heading\n```\n\n### Changing it\n\nRun the diff.\n\n## The chain: `a` -> b\n\nA then B.\n";

const RULES: &str = r#"[{"rule":"cap at 50","kind":"provisional","number":"50","confidence":"high","state":"moved"},{"rule":"never force push","kind":"invariant","state":"ok","why":"restates `git push -f` (ar-4846) #high"},{"rule":"old","kind":"provisional","state":"stale"},{"rule":"cap read from config","kind":"provisional","number":"max_live in sources","confidence":"low","value":2,"state":"ok"},{"rule":"copied cap","kind":"provisional","number":"3","confidence":"low","value":3,"state":"restates"},{"rule":"elsewhere","kind":"invariant","state":"absent"},{"rule":"asks are filed","kind":"invariant","source":"~/hooks/stop-post.d/88-ask-filed.sh","form":"mechanism","state":"ok"},{"rule":"a namesake elsewhere","kind":"invariant","source":"/x/88-ask-filed.sh","form":"mechanism","state":"ok"},{"rule":"a broken enforcer","kind":"invariant","source":"~/hooks/stop-post.d/88-ask-filed.sh","form":"mechanism","state":"stale"}]"#;

#[test]
fn each_part_is_read_from_its_own_store() {
    let p = fixture("parts");
    let s = read(&p, &Fixed(Ok(RULES.into())), 100);
    assert!(s.errors.is_empty(), "{:?}", s.errors);
    let names: Vec<&str> = s.skills.iter().map(|k| k.skill.as_str()).collect();
    assert_eq!(
        names,
        ["bare", "hz-build", "shepherd"],
        "a dir with no frontmatter keeps its name"
    );
    let sh = s.skills.iter().find(|k| k.skill == "shepherd").unwrap();
    assert_eq!(sh.description, "Move every session through its plan.");
    assert_eq!(sh.category, "monitoring");
    assert_eq!(sh.calls, Some(5), "spans summed across the day snapshots");
    assert_eq!(sh.runners, ["fleet-shepherd"]);
    let push = s
        .rules
        .iter()
        .find(|r| r.rule == "never force push")
        .unwrap();
    assert_eq!(
        push.why.full(),
        "restates `git push -f` (ar-4846) #high",
        "kept as written"
    );
    assert_eq!(
        sh.drift_words(),
        ["deadpath"],
        "the newest snapshot only, each kind once"
    );
    assert_eq!(sh.drift.len(), 2);
    let hz = s.skills.iter().find(|k| k.skill == "hz-build").unwrap();
    assert_eq!(hz.paths, ["**/*.unity", "Packages/**"]);
    assert_eq!(hz.description, "Build a Quest app");
    assert!(
        hz.drift.is_empty(),
        "an older snapshot's findings are not today's"
    );
    assert_eq!(hz.calls, Some(0));
    assert_eq!(s.drift_day, "2026-11-18");
    assert_eq!(s.use_days, 2);
    assert_eq!(s.runners, 2);
    assert_eq!(s.agents[0].agent, "root-cause-analyst");
    assert_eq!(s.agents[0].tools, "Read, Grep, Bash");
    assert_eq!(s.rule_files[0].paths, [".local/bin/agentctl*"]);
}

#[test]
fn flows_are_the_architecture_table_each_checked_against_its_paths() {
    let p = fixture("flows");
    let s = read(&p, &Fixed(Ok(RULES.into())), 100);
    assert!(s.errors.is_empty(), "{:?}", s.errors);
    let states: Vec<(&str, &str)> = s
        .flows
        .iter()
        .map(|f| (f.flow_id.as_str(), f.state.as_str()))
        .collect();
    assert_eq!(
        states,
        [
            ("Close verdict", OK),
            ("Chain", UNCHECKED),
            ("Gone", BROKEN),
            ("Short", BROKEN)
        ],
        "only the first table counts, a short row is broken not dropped"
    );
    assert_eq!(s.flows[3].why[0], "the row has 2 cells, the header 5");
    assert_eq!(s.strip["flows"], 3, "unchecked and broken both count");
    assert_eq!(
        s.flows[2].why,
        [
            "~/docs/states.md: no heading #nope",
            "~/docs/gone.svg is gone",
            "tests/gone.bats is gone"
        ]
    );
    let close = &s.flows[0];
    assert_eq!(
        close.checked,
        ["tests/states.bats"],
        "found under the second repo"
    );
    assert_eq!(
        close.svg.as_deref(),
        Some(p.home.join("docs/close.svg").as_path())
    );
    assert_eq!(
            flow_section(close).unwrap(),
            "One chain.\n\n```sh\n# not a heading\n```\n\n### Changing it\n\nRun the diff.",
            "the section's own heading is dropped (the page head names the flow); a fenced # and a deeper heading stay in, the image line goes, the next ## ends it"
        );
    assert_eq!(
        flow_section(&s.flows[1]).unwrap(),
        "A then B.",
        "a doc heading with code in it is dropped too"
    );
    assert_eq!(
        close.val("source"),
        Val::Text("docs/states.md#close-verdict".into())
    );
    assert_eq!(close.val("picture"), Val::Text("close.svg".into()));
    assert_eq!(s.flows[1].val("picture"), Val::None);
}

#[test]
fn a_section_with_nothing_under_its_heading_is_gone_not_blank() {
    let p = fixture("stubflow");
    put(
        &p.home.join("docs/states.md"),
        "# states\n\n## Close verdict\n\n![close](close.svg)\n\n## The chain: `a` -> b\n\nA then B.\n",
    );
    let s = read(&p, &Fixed(Ok(RULES.into())), 100);
    assert_eq!(
        flow_section(&s.flows[0]),
        None,
        "only a heading and a picture"
    );
    assert_eq!(flow_section(&s.flows[1]).as_deref(), Some("A then B."));
}

#[test]
fn no_flows_table_is_an_error_not_an_empty_list_that_reads_as_fine() {
    let p = fixture("noflows");
    put(&p.architecture, "# map\n\n## Instruments\n");
    let s = read(&p, &Fixed(Ok(RULES.into())), 100);
    assert!(s.flows.is_empty());
    assert!(
        s.errors.iter().any(|e| e.full().contains("no ## Flows")),
        "{:?}",
        s.errors
    );
}

#[test]
fn slug_is_the_github_anchor() {
    assert_eq!(
        slug("The dispatcher: `fleet-dispatch`"),
        "the-dispatcher-fleet-dispatch"
    );
    assert_eq!(
        slug("The flow: inbox to ledger"),
        "the-flow-inbox-to-ledger"
    );
    assert_eq!(slug("The chain: `a` -> b"), "the-chain-a---b");
}

#[test]
fn a_hook_whose_script_is_gone_is_missing() {
    let p = fixture("hooks");
    let s = read(&p, &Fixed(Ok("[]".into())), 0);
    let poll = s
        .hooks
        .iter()
        .find(|h| h.script == "block-poll.py")
        .unwrap();
    assert!(!poll.found);
    assert!(poll.in_state(MISSING));
    let echo = s.hooks.iter().find(|h| h.command == "echo hi").unwrap();
    assert!(echo.found, "a command naming no script is not missing");
    let post = s.hooks.iter().find(|h| h.from == "stop-post.d").unwrap();
    assert_eq!(
        (post.event.as_str(), post.script.as_str()),
        ("Stop", "88-ask-filed.sh")
    );
    assert_eq!(s.strip["hooks"], 1);
    assert_eq!(
        poll.vals("matcher").len(),
        2,
        "each matcher alternative is a filter value"
    );
}

#[test]
fn a_rule_says_stale_moved_restates_or_ok() {
    let p = fixture("rules");
    let s = read(&p, &Fixed(Ok(RULES.into())), 0);
    let states: Vec<&str> = s.rules.iter().map(|r| r.state.as_str()).collect();
    assert_eq!(
        states,
        [MOVED, OK, STALE, OK, RESTATES, ABSENT, OK, OK, STALE]
    );
    assert_eq!(
        s.rules[3].number, "max_live in sources (now 2)",
        "a reading shows what it read"
    );
    assert_eq!(
        s.rules[0].number, "50",
        "an unmeasured rule shows its number as recorded"
    );
    assert_eq!(
        s.strip["rules"], 4,
        "every row not ok, past one whose source is elsewhere"
    );
}

#[test]
fn rules_open_on_rules_and_a_hook_counts_its_mechanisms() {
    let p = fixture("forms");
    let s = read(&p, &Fixed(Ok(RULES.into())), 0);
    let shown = |state: &str| {
        crate::table::View::new::<Rule>("", state, "", "")
            .apply(&s.rules)
            .len()
    };
    assert_eq!(
        shown(""),
        7,
        "the default view is the rules chip: the rules, and a mechanism only when it is not ok"
    );
    assert_eq!(shown(RULES_FORM), 7);
    assert_eq!(shown(MECHANISMS), 3);
    assert_eq!(shown(ALL), 9);
    let ask = s
        .hooks
        .iter()
        .find(|h| h.script == "88-ask-filed.sh")
        .unwrap();
    assert_eq!(
        (ask.rules, ask.source.as_str()),
        (2, "~/hooks/stop-post.d/88-ask-filed.sh"),
        "the rows whose source is this file, not a namesake elsewhere"
    );
    let poll = s
        .hooks
        .iter()
        .find(|h| h.script == "block-poll.py")
        .unwrap();
    assert_eq!(poll.rules, 0, "a script not on disk matches no row");
    let linked =
        crate::table::View::new::<Rule>(&format!("source:={}", ask.source), MECHANISMS, "", "")
            .apply(&s.rules)
            .len();
    assert_eq!(
        linked, ask.rules,
        "the hook's link shows the rows its count counts"
    );
}

/// Answers `ran` with outcome lines and everything else (rules) with the rules array.
struct ByArgv(Result<String, String>);
impl Runner for ByArgv {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        if argv.iter().any(|a| a == "ran") {
            self.0.clone()
        } else {
            Ok(RULES.into())
        }
    }
}

#[test]
fn a_skill_carries_the_sessions_that_ran_it_and_a_failed_read_says_so() {
    let p = fixture("ran");
    let ran = concat!(
        r#"{"skill":"shepherd","calls":3,"session_id":"6f296b73-b7a5-4f30-8046-5d583d1f7c61","project":"dotfiles","title":"fix the gate","updated":"2026-11-18"}"#,
        "\n",
        r#"{"skill":"hz-build","calls":1,"session_id":"aaaaaaaa-1","project":"q"}"#,
        "\n",
    );
    let s = read(&p, &ByArgv(Ok(ran.into())), 100);
    assert!(s.errors.is_empty(), "{:?}", s.errors);
    let sh = s.skills.iter().find(|k| k.skill == "shepherd").unwrap();
    assert_eq!(sh.ran.len(), 1);
    assert_eq!(sh.ran[0].calls, 3);
    assert_eq!(sh.ran[0].project, "dotfiles");
    assert_eq!(
        sh.ran[0].link,
        Link::to(Kind::Session, "6f296b73-b7a5-4f30-8046-5d583d1f7c61")
    );
    let bare = s.skills.iter().find(|k| k.skill == "bare").unwrap();
    assert!(bare.ran.is_empty(), "a skill nobody ran has no backlinks");

    let s = read(&p, &ByArgv(Err("boom".into())), 100);
    assert!(s
        .errors
        .iter()
        .any(|e| e.full().starts_with("skill sessions: not read")));
    assert!(s.skills.iter().all(|k| k.ran.is_empty()));
}

#[test]
fn the_skill_query_matches_one_skill_exactly() {
    let p = fixture("ranview");
    let s = read(&p, &Fixed(Ok(RULES.into())), 100);
    let rows = crate::table::View::new::<Skill>("skill:=shepherd", "", "", "").apply(&s.skills);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].skill, "shepherd");
}

#[test]
fn a_store_that_cannot_be_read_says_so() {
    let p = fixture("gone");
    std::fs::remove_dir_all(&p.drift).unwrap();
    std::fs::remove_dir_all(&p.tokens).unwrap();
    let s = read(&p, &Fixed(Err("not found".into())), 0);
    assert!(s
        .errors
        .iter()
        .any(|e| e.full().starts_with("skill drift: not read")));
    assert!(s
        .errors
        .iter()
        .any(|e| e.full().starts_with("rules: not read")));
    assert!(
        s.skills.iter().all(|k| k.calls.is_none()),
        "no snapshot is no data, not zero"
    );
    // Negative control: the same tree with the skill gone counts one fewer.
    std::fs::remove_dir_all(p.skills.join("shepherd")).unwrap();
    assert_eq!(read(&p, &Fixed(Ok("[]".into())), 0).skills.len(), 2);
}

#[test]
fn frontmatter_reads_blocks_lists_and_one_level_of_nesting() {
    let fm = frontmatter("---\na: 1\nb: |\n  x\n  y\nm:\n  k: v\n  t: [p, q]\nl:\n  - one\n  - 'two'\nz: \"q\"\n---\nbody: no\n");
    assert_eq!(fm["a"], "1");
    assert_eq!(fm["b"], "x\ny");
    assert_eq!(fm["m.k"], "v");
    assert_eq!(list(&fm["m.t"]), ["p", "q"]);
    assert_eq!(list(&fm["l"]), ["one", "two"]);
    assert_eq!(fm["z"], "q");
    assert!(!fm.contains_key("body"));
    assert!(frontmatter("no fm\n").is_empty());
    let flush = frontmatter("---\npaths:\n- \"Assets/**\"\n- b\nname: x\n---\n");
    assert_eq!(
        list(&flush["paths"]),
        ["Assets/**", "b"],
        "a list at its key's own indent"
    );
    assert_eq!(flush["name"], "x");
}

#[test]
fn a_hook_script_is_judged_only_where_its_path_names_its_place() {
    let home = tmp("script");
    std::fs::write(home.join("here.sh"), "").unwrap();
    assert_eq!(
        script_of("bash \"$HOME/here.sh\" x", &home),
        ("here.sh".into(), true, Some(home.join("here.sh")))
    );
    assert_eq!(
        script_of("${HOME}/gone.sh", &home),
        ("gone.sh".into(), false, Some(home.join("gone.sh")))
    );
    assert!(!script_of("'~/gone.py'", &home).1);
    assert!(
        script_of("$CLAUDE_PROJECT_DIR/x.sh", &home).1,
        "another variable is not judged"
    );
    assert!(
        script_of("hooks/x.sh", &home).1,
        "a relative path is not judged"
    );
}

#[test]
fn an_empty_matcher_filters_as_the_star_it_shows() {
    let h = Hook::default();
    assert_eq!(h.vals("matcher"), [h.val("matcher")]);
    assert_eq!(h.val("matcher"), Val::word("*"));
}

#[test]
fn an_unused_skill_is_shown_but_not_counted_as_drift() {
    let f = |kind: &str| Finding {
        kind: kind.into(),
        ..Default::default()
    };
    let mut s = Skill {
        drift: vec![f("unused")],
        ..Default::default()
    };
    assert!(!s.drifts());
    assert_eq!(s.drift_words(), ["unused"]);
    s.drift.push(f("deadpath"));
    assert!(s.drifts());
}

/// agent-web keeps the stack read across a restart, so a read written to JSON loads back whole:
/// every table, a skill's runs with their links, and the flow files the doc and picture routes open.
#[test]
fn a_read_writes_and_reads_back_whole() {
    let p = fixture("kept");
    let ran = r#"{"skill":"shepherd","calls":3,"session_id":"6f296b73-b7a5","project":"dotfiles","title":"fix(ci): the gate reads /book passes","updated":"2026-11-18"}"#;
    let s = read(&p, &ByArgv(Ok(ran.into())), 100);
    assert!(s.skills.iter().any(|k| !k.ran.is_empty()), "a skill ran");
    assert!(!s.hooks.is_empty() && !s.rules.is_empty() && !s.agents.is_empty());
    assert!(
        s.flows
            .iter()
            .any(|f| f.svg.is_some() && !f.anchor.is_empty()),
        "a flow with its files"
    );
    // A hook's path is matched inside `read` and is neither sent nor kept.
    let mut s = s;
    s.hooks.iter_mut().for_each(|h| h.path = None);
    crate::assert_reads_back(&s);
}
