//! Board writes retain their exact row selectors and the notes writer's refusals.
use super::hold_rows::ran;
use super::*;
use crate::tasks::{self, Verb};

fn body(json: &str) -> Args {
    serde_json::from_str(json).unwrap()
}

#[test]
fn an_add_defaults_to_normal_and_blank_fields_are_absent() {
    let w = board_write(&body(
        r#"{"verb":"add","profile":"bnb","project":"demo","owner":"human","text":"x","to":" "}"#,
    ))
    .unwrap();
    assert_eq!(
        w.verb,
        Verb::Add {
            text: "x".into(),
            priority: "normal".into(),
            to: None,
        }
    );
}

#[test]
fn a_done_carries_its_raw_line_and_an_unknown_verb_is_refused() {
    let w = board_write(&body(
        r#"{"verb":"done","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","proof":"pr:3"}"#,
    ))
    .unwrap();
    assert_eq!(
        tasks::argv(&w).unwrap()[5..],
        [
            "--owner",
            "agent",
            "--exact",
            "done",
            "--proof=pr:3",
            "--",
            "- [ ] a"
        ]
    );
    assert!(board_write(&body(
        r#"{"verb":"sweep","profile":"bnb","project":"demo","owner":"human"}"#
    ))
    .is_err());
    assert!(
        board_write(&body(
            r#"{"verb":"rm","profile":"bnb","project":"demo","owner":"human","raw":"- [ ] a"}"#
        ))
        .is_err(),
        "rm is gone: a row is dropped with a reason"
    );
}

#[test]
fn a_drop_carries_its_reason() {
    let w = board_write(&body(
        r#"{"verb":"drop","profile":"bnb","project":"demo","owner":"human","raw":"- [ ] a","why":"stale","dup":" "}"#,
    ))
    .unwrap();
    assert_eq!(
        tasks::argv(&w).unwrap()[5..],
        ["--exact", "drop", "--why=stale", "--", "- [ ] a"]
    );
}

#[test]
fn a_move_names_its_dest_apart_from_the_rows_own_project() {
    let w = board_write(&body(
        r#"{"verb":"move","profile":"bnb","project":"demo","owner":"human","raw":"- [ ] a","dest":"other","to":""}"#,
    ))
    .unwrap();
    assert_eq!(
        tasks::argv(&w).unwrap()[2..],
        [
            "demo",
            "--profile",
            "bnb",
            "--exact",
            "move",
            "--project",
            "other",
            "--",
            "- [ ] a"
        ]
    );
    let w = board_write(&body(
        r#"{"verb":"edit","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","text":"b"}"#,
    ))
    .unwrap();
    assert_eq!(
        tasks::argv(&w).unwrap()[5..],
        ["--owner", "agent", "--exact", "edit", "--text=b", "--", "- [ ] a"]
    );
}

#[test]
fn children_append_detail_and_a_reopen_by_id_reach_the_notes_flags() {
    let argv = |json: &str| tasks::argv(&board_write(&body(json)).unwrap());
    assert_eq!(
        argv(r#"{"verb":"move","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","dest":"other","children":"drop"}"#).unwrap()[5..],
        ["--owner", "agent", "--exact", "move", "--project", "other", "--children", "drop", "--", "- [ ] a"]
    );
    assert_eq!(
        argv(r#"{"verb":"edit","profile":"bnb","project":"demo","owner":"human","raw":"- [ ] a","append":"more","detail":"why: x\n\nsee pr:2"}"#).unwrap()[5..],
        ["--exact", "edit", "--append=more", "--detail=why: x", "--detail=see pr:2", "--", "- [ ] a"]
    );
    assert_eq!(
        argv(r#"{"verb":"reopen","profile":"bnb","project":"demo","owner":"agent","id":"ar-9","why":"reverted"}"#).unwrap()[5..],
        ["--owner", "agent", "reopen", "--why=reverted", "--", "ar-9"]
    );
    assert!(
        argv(r#"{"verb":"reopen","profile":"bnb","project":"demo","owner":"agent","raw":"- [x] a","why":"reverted"}"#).is_err(),
        "a reopen names the id, not the line"
    );
    assert_eq!(
        argv(r#"{"verb":"lane","profile":"bnb","project":"demo","owner":"human","raw":"- [ ] a","id":"dm-4"}"#).unwrap()[5..],
        ["owner", "--", "dm-4", "agent"]
    );
    assert!(
        argv(r#"{"verb":"lane","profile":"bnb","project":"demo","owner":"agent","id":"dm-4"}"#)
            .is_err(),
        "a row on the agent board is on the AI lane already"
    );
}

#[test]
fn a_priority_is_one_level_and_runs_as_a_tag_add() {
    let w = board_write(&body(
        r#"{"verb":"priority","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","priority":"high"}"#,
    ))
    .unwrap();
    assert_eq!(
        tasks::argv(&w).unwrap()[5..],
        [
            "--owner",
            "agent",
            "--exact",
            "tag",
            "--add=high",
            "--",
            "- [ ] a"
        ]
    );
    let refused = board_write(&body(
        r#"{"verb":"priority","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","priority":"medium"}"#,
    ));
    assert!(refused.is_err(), "a retired word is refused");
}

#[test]
fn a_tag_splits_its_words_and_one_that_is_not_a_tag_is_refused() {
    let w = board_write(&body(
        r##"{"verb":"tag","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","add":"#size/s  requested","remove":"ai"}"##,
    ))
    .unwrap();
    assert_eq!(
        tasks::argv(&w).unwrap()[5..],
        [
            "--owner",
            "agent",
            "--exact",
            "tag",
            "--add=size/s",
            "--add=requested",
            "--remove=ai",
            "--",
            "- [ ] a"
        ]
    );
    let w = board_write(&body(
        r#"{"verb":"tag","profile":"bnb","project":"demo","owner":"agent","raw":"- [ ] a","add":"v0.2.0"}"#,
    ))
    .unwrap();
    assert!(tasks::argv(&w).is_err(), "a release is move's");
}

#[test]
fn board_actions_round_trip_each_verb_and_run_the_writer_once() {
    let cases = [
        r#"{"verb":"add","text":"hello"}"#,
        r#"{"verb":"done","proof":"pr:3"}"#,
        r#"{"verb":"start"}"#,
        r#"{"verb":"drop","why":"stale"}"#,
        r#"{"verb":"move","dest":"other","children":"drop"}"#,
        r#"{"verb":"promote"}"#,
        r#"{"verb":"demote"}"#,
        r#"{"verb":"edit","append":"more","detail":"a\nb"}"#,
        r#"{"verb":"reopen","id":"dm-4","why":"reverted"}"#,
        r#"{"verb":"lane","id":"dm-4"}"#,
        r#"{"verb":"priority","priority":"high"}"#,
        r#"{"verb":"tag","add":"size/s requested","remove":"ai"}"#,
    ];
    for json in cases {
        let mut a = args(&[
            ("profile", "home"),
            ("project", "demo"),
            ("owner", "human"),
            ("raw", "- [ ] work <!-- id:dm-4 -->"),
        ]);
        a.extend(body(json));
        let write = board_write(&a).unwrap();
        let round = write.action_args();
        assert_eq!(board_write(&round).unwrap(), write, "{json}");
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx::new(&fake);
        run_named("board-write", &round, false, &ctx).unwrap();
        assert_eq!(
            *fake.0.borrow(),
            [tasks::argv(&write).unwrap().join(" ")],
            "{json}"
        );
    }
}

#[test]
fn board_action_refusals_run_nothing_and_long_existing_rows_remain_writable() {
    let base = args(&[
        ("verb", "done"),
        ("profile", "home"),
        ("project", "demo"),
        ("owner", "human"),
        ("raw", "- [ ] work"),
        ("proof", "pr:3"),
    ]);
    for (key, value) in [
        ("proof", ""),
        ("project", "--all"),
        ("owner", "focus"),
        ("verb", "rm"),
    ] {
        let mut a = base.clone();
        a.insert(key.into(), value.into());
        let fake = Fake(RefCell::new(vec![]));
        assert!(run_named("board-write", &a, false, &Ctx::new(&fake)).is_err());
        assert!(fake.0.borrow().is_empty());
    }
    let mut a = base;
    a.insert("raw".into(), format!("- [ ] {}", "x".repeat(TEXT_MAX + 1)));
    let fake = Fake(RefCell::new(vec![]));
    run_named("board-write", &a, false, &Ctx::new(&fake)).unwrap();
    assert_eq!(fake.0.borrow().len(), 1);
}

#[test]
fn project_focus_accepts_its_two_states_and_rejects_other_ladder_words() {
    for (prio, hours, tail) in [
        ("focus", "", "focus"),
        ("focus", "2", "focus --hours 2"),
        ("normal", "", "normal"),
    ] {
        let (r, said) = ran(
            "project-focus",
            &[
                ("profile", "home"),
                ("target", "demo"),
                ("prio", prio),
                ("hours", hours),
            ],
            false,
        );
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(
            said,
            [format!(
                "notes projects --prio demo --profile home --set {tail}"
            )]
        );
    }
    for (name, prio, hours) in [
        ("--all", "focus", ""),
        ("demo", "high", ""),
        ("demo", "low", ""),
        ("demo", "normal", "2"),
        ("demo", "focus", "1.5"),
    ] {
        let (r, said) = ran(
            "project-focus",
            &[
                ("profile", "home"),
                ("target", name),
                ("prio", prio),
                ("hours", hours),
            ],
            false,
        );
        assert!(r.is_err() && said.is_empty(), "{name} {prio} {hours}");
    }
}

#[test]
fn project_switch_rows_accept_only_each_switches_own_words() {
    for (field, value, valid) in [
        ("intake", "paused", true),
        ("inbox", "off", true),
        ("dispatch", "off", true),
        ("dispatch", "backfill", false),
        ("dispatch", "core", false),
        ("inbox", "paused", false),
        ("dispatch", "maybe", false),
        ("share", "30", false),
        ("prio", "focus", false),
    ] {
        let (r, said) = ran(
            "project-switch",
            &[
                ("profile", "home"),
                ("target", "demo"),
                ("field", field),
                ("value", value),
            ],
            true,
        );
        assert_eq!(r.is_ok(), valid, "{field} {value}");
        assert_eq!(said.len(), usize::from(valid));
    }
}
