use super::*;

struct Commands(RefCell<Vec<Vec<String>>>);

impl Runner for Commands {
    fn run(&self, argv: &[String]) -> Result<String, String> {
        self.0.borrow_mut().push(argv.to_vec());
        Ok(String::new())
    }
}

#[test]
fn an_answer_is_one_argument_with_trimmed_and_normalized_lines() {
    let fake = Commands(RefCell::new(vec![]));
    let args = args(&[("target", "a-1_2"), ("answer", "  --yes\r\nnext\tline  ")]);
    run_named("ask-answer", &args, false, &Ctx::new(&fake)).unwrap();
    assert_eq!(
        fake.0.borrow()[0],
        ["agent-ask", "answer", "a-1_2", "--yes\nnext\tline"]
    );
}

#[test]
fn an_invalid_answer_or_id_runs_nothing() {
    let fake = Commands(RefCell::new(vec![]));
    for answer in [
        " \n ".to_string(),
        "yes\u{7}".into(),
        "one\rtwo".into(),
        "x".repeat(8193),
        "\u{e9}".repeat(4097),
    ] {
        let args = args(&[("target", "a1"), ("answer", &answer)]);
        assert_eq!(
            run_named("ask-answer", &args, false, &Ctx::new(&fake))
                .unwrap_err()
                .kind,
            Fail::Refused
        );
    }
    for (row, id) in [
        ("ask-answer", "../a1"),
        ("ask-answer", "--by"),
        ("ask-park", "-a1"),
        ("ask-park", "a.b"),
        ("ask-unpark", "a/b"),
        ("proposal-accept", "A1"),
        ("proposal-reject", "a-1"),
    ] {
        let mut args = args(&[("target", id)]);
        if row == "ask-answer" {
            args.insert("answer".into(), "yes".into());
        }
        assert!(run_named(row, &args, false, &Ctx::new(&fake)).is_err());
    }
    for sent in [
        args(&[("target", "a1")]),
        args(&[("target", "a1"), ("answer", "")]),
    ] {
        assert!(run_named("ask-answer", &sent, false, &Ctx::new(&fake)).is_err());
    }
    let args = args(&[("target", "a1"), ("answer", "yes"), ("actor", "human")]);
    assert!(run_named("ask-answer", &args, false, &Ctx::new(&fake)).is_err());
    assert!(fake.0.borrow().is_empty());
    run_named(
        "ask-answer",
        &super::args(&[("target", "a1"), ("answer", &"\u{e9}".repeat(4096))]),
        false,
        &Ctx::new(&fake),
    )
    .unwrap();
    assert_eq!(fake.0.borrow().len(), 1);
}

#[test]
fn park_unpark_and_proposal_decisions_use_the_owning_commands_without_confirm() {
    for (row, command, verb, id) in [
        ("ask-park", "agent-ask", "park", "a1"),
        ("ask-unpark", "agent-ask", "unpark", "a1"),
        ("proposal-accept", "agent-propose", "accept", "a0f1"),
        ("proposal-reject", "agent-propose", "reject", "a0f1"),
    ] {
        let fake = Commands(RefCell::new(vec![]));
        run_named(row, &args(&[("target", id)]), false, &Ctx::new(&fake)).unwrap();
        assert_eq!(fake.0.borrow()[0], [command, verb, id]);
    }
}

#[test]
fn cli_proof_options_reach_the_guarded_cli_and_web_cannot_override_its_identity() {
    for (row, sent, want) in [
        (
            "ask-answer",
            args(&[
                ("target", "a1"),
                ("answer", "approve"),
                ("by", "human"),
                ("quote", "ship it"),
            ]),
            vec![
                "agent-ask",
                "answer",
                "--by",
                "human",
                "--quote",
                "ship it",
                "a1",
                "approve",
            ],
        ),
        (
            "proposal-accept",
            args(&[("target", "a1"), ("by", "human-plan")]),
            vec!["agent-propose", "accept", "--by", "human-plan", "a1"],
        ),
        (
            "proposal-reject",
            args(&[("target", "a1"), ("by", "human-plan")]),
            vec!["agent-propose", "reject", "--by", "human-plan", "a1"],
        ),
    ] {
        let fake = Commands(RefCell::new(vec![]));
        let mut ctx = Ctx::new(&fake);
        run_named(row, &sent, false, &ctx).unwrap();
        assert_eq!(fake.0.borrow()[0], want);
        ctx.audit = Some(Audit {
            actor: "ken",
            via: "web",
            sink: |_| {},
        });
        assert_eq!(
            run_named(row, &sent, false, &ctx).unwrap_err().kind,
            Fail::Refused
        );
        assert_eq!(fake.0.borrow().len(), 1, "web override ran nothing");
    }
}

#[test]
fn web_cannot_supply_quote_without_an_identity_override() {
    let fake = Commands(RefCell::new(vec![]));
    let sent = args(&[("target", "a1"), ("answer", "yes"), ("quote", "yes")]);
    let mut ctx = Ctx::new(&fake);
    ctx.audit = Some(Audit {
        actor: "ken",
        via: "web",
        sink: |_| {},
    });
    assert!(run_named("ask-answer", &sent, false, &ctx).is_err());
    assert!(fake.0.borrow().is_empty());
}
