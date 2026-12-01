//! The intake rows: P10's status view, then P9's review (of the agent-web epic): the review itself (`crate::intake_review`), a
//! triage dry run that keeps an answer for each waiting line, the human's own answer for one, the
//! apply of the answers approved, and an outbox line moved to a project or dropped. Every write is
//! the triager's (`agentctl-inbox-triage --dry-run`, `--change`, `apply --only`, so filing runs its
//! own path, `link_item` included) or the outbox's (`notes outbox move|drop`), never one of this
//! table's. A line is named by its kept answer's hash or its raw words, so a line changed since the
//! page read it is no match and nothing is written.

use super::{Args, Build, Confirm, Ctx, Def, Kind, Param, Record};
use crate::intake_review::{self, TRIAGE};
use crate::session_actions::{self as sa, Step};

/// The actions `--change` takes (lib/intake.sh `intake_change`).
pub const ANSWERS: [&str; 4] = ["file", "dup", "skip", "improvement"];
/// Why a line moved, kept on its `moved` event.
const MOVED_WHY: &str = "picked on the intake review";

const fn opt(name: &'static str, kind: Kind) -> Param {
    Param {
        name,
        kind,
        required: false,
    }
}
const fn req(name: &'static str, kind: Kind) -> Param {
    Param {
        name,
        kind,
        required: true,
    }
}

const PROPOSE: &[Param] = &[opt("project", Kind::Word)];
const CHANGE: &[Param] = &[
    req("target", Kind::Hash),
    req("action", Kind::Word),
    opt("project", Kind::Word),
    opt("rows", Kind::Line),
    opt("id", Kind::Word),
    opt("why", Kind::Line),
];
const APPLY: &[Param] = &[req("only", Kind::Hashes)];
/// An outbox line by its raw words, as `notes outbox list` printed them.
const MOVE: &[Param] = &[req("target", Kind::Line), req("project", Kind::Word)];
const DROP: &[Param] = &[req("target", Kind::Line), opt("why", Kind::Line)];

fn one(argv: Vec<String>) -> Vec<Step> {
    vec![Step {
        argv,
        check: true,
        ok: &[],
    }]
}

fn propose(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let mut argv = sa::argv(&[TRIAGE, "--dry-run"]);
    if let Some(p) = a.get("project") {
        argv.extend(sa::argv(&["--project", p]));
    }
    Ok(one(argv))
}

/// The answer as `--change` reads it: the action and only the fields given. A dup names its row
/// and a skip says why, as the review asks; `rows` is one row's words.
fn answer(a: &Args) -> Result<serde_json::Value, String> {
    let action = a["action"].as_str();
    if !ANSWERS.contains(&action) {
        return Err(format!(
            "action is one of {}, not '{action}'",
            ANSWERS.join(", ")
        ));
    }
    if action == "dup" && !a.contains_key("id") {
        return Err("a dup names the row it repeats (id)".into());
    }
    if action == "skip" && !a.contains_key("why") {
        return Err("a skip says why".into());
    }
    let mut m = serde_json::Map::new();
    m.insert("action".into(), action.into());
    for k in ["project", "id", "why"] {
        if let Some(v) = a.get(k) {
            m.insert(k.into(), v.as_str().into());
        }
    }
    if let Some(r) = a.get("rows") {
        m.insert("rows".into(), serde_json::json!([r]));
    }
    Ok(m.into())
}

fn change(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let json = answer(a)?.to_string();
    Ok(one(sa::argv(&[TRIAGE, "--change", &a["target"], &json])))
}

fn apply(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let mut argv = sa::argv(&[TRIAGE, "apply"]);
    for h in a["only"].split(',') {
        argv.extend(sa::argv(&["--only", h]));
    }
    Ok(one(argv))
}

/// The raw words sit after `--`, so a line that starts with `-` is never read as an option.
fn move_line(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    Ok(one(sa::argv(&[
        "notes",
        "outbox",
        "move",
        "--project",
        &a["project"],
        "--why",
        MOVED_WHY,
        "--",
        &a["target"],
    ])))
}

fn drop_line(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let mut argv = sa::argv(&["notes", "outbox", "drop"]);
    if let Some(w) = a.get("why") {
        argv.push(format!("--why={w}"));
    }
    argv.extend(sa::argv(&["--", &a["target"]]));
    Ok(one(argv))
}

type Do = fn(&Def, &Args, &Ctx) -> Result<Vec<Step>, String>;

fn row(
    (name, label, describe): (&'static str, &'static str, &'static str),
    confirm: Confirm,
    params: &'static [Param],
    cli: &'static [&'static str],
    build: Do,
) -> Def {
    Def {
        name,
        label,
        describe,
        danger: false,
        confirm,
        on: Record::Intake,
        noun: "intake",
        params,
        cli,
        build: Build::Do(build),
    }
}

/// The intake views (P10's status, this phase's review), then the review's buttons in the order
/// the panel draws them.
pub(super) fn rows() -> Vec<Def> {
    vec![
        Def {
            name: "intake",
            label: "Intake",
            describe: "The outbox, the lines waiting in each project's inbox, today's intake cap, the held adds and the inbox-* runners",
            danger: false,
            confirm: Confirm::No,
            on: Record::Intake,
            noun: "intake",
            params: &[],
            cli: &[],
            build: Build::View(|_, ctx| Ok(crate::intake::render(&crate::intake::read(ctx.runner)))),
        },
        Def {
            name: "intake-review",
            label: "Intake review",
            describe: "Every line waiting in the outbox and the project inboxes, with the answer a triage dry run kept for it",
            danger: false,
            confirm: Confirm::No,
            on: Record::Intake,
            noun: "intake",
            params: &[],
            cli: &[],
            build: Build::View(|_, ctx| Ok(intake_review::render(&intake_review::read(ctx.runner)))),
        },
        row(
            ("intake-propose", "Propose", "A triage dry run: one model call answers each waiting line with no kept answer, and files nothing"),
            Confirm::Once, PROPOSE, &["agentctl-inbox-triage --dry-run"], propose,
        ),
        row(
            ("intake-change", "Change answer", "Set your own answer for one line: file it as other words or on another project, a dup of a row, or a skip and why"),
            Confirm::No, CHANGE, &["agentctl-inbox-triage --change"], change,
        ),
        row(
            ("intake-apply", "Apply", "File the approved lines by their kept answers, as a sweep files them; a line changed since is left"),
            Confirm::Once, APPLY, &["agentctl-inbox-triage apply"], apply,
        ),
        row(
            ("outbox-move", "Move", "Move the outbox line to a project's inbox, where it waits for that inbox's sweep"),
            Confirm::Once, MOVE, &["notes outbox move"], move_line,
        ),
        row(
            ("outbox-drop", "Drop", "Take the outbox line out, filing nothing"),
            Confirm::Once, DROP, &["notes outbox drop"], drop_line,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::super::{find, run, Args, Ctx};
    use crate::session_actions::{Runner, Snapshot};
    use std::cell::RefCell;

    struct Fake(RefCell<Vec<Vec<String>>>);

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.borrow_mut().push(argv.to_vec());
            Ok(String::new())
        }
    }

    fn ran(name: &str, kv: &[(&str, &str)]) -> Result<Vec<Vec<String>>, String> {
        let f = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            runner: &f,
            gather: |_| Snapshot {
                agents: vec![],
                accounts: vec![],
            },
        };
        let args: Args = kv
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        run(&find(name).unwrap(), &args, true, &ctx)?;
        Ok(f.0.into_inner())
    }

    fn words(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn propose_and_apply_run_the_triager() {
        assert_eq!(
            ran("intake-propose", &[]).unwrap(),
            [words(&["agentctl-inbox-triage", "--dry-run"])]
        );
        assert_eq!(
            ran("intake-propose", &[("project", "game")]).unwrap(),
            [words(&[
                "agentctl-inbox-triage",
                "--dry-run",
                "--project",
                "game"
            ])]
        );
        assert_eq!(
            ran("intake-apply", &[("only", "0123456789,abcdefabcd")]).unwrap(),
            [words(&[
                "agentctl-inbox-triage",
                "apply",
                "--only",
                "0123456789",
                "--only",
                "abcdefabcd"
            ])]
        );
    }

    #[test]
    fn apply_names_its_lines_and_refuses_what_is_not_a_hash() {
        assert!(
            ran("intake-apply", &[]).is_err(),
            "apply files only the lines named"
        );
        for bad in [
            "012345678",
            "0123456789,",
            "0123456789 abc",
            "--all",
            "ABCDEF0123",
        ] {
            assert!(ran("intake-apply", &[("only", bad)]).is_err(), "{bad}");
        }
    }

    #[test]
    fn change_hands_the_triager_only_the_fields_given() {
        let got = ran(
            "intake-change",
            &[
                ("target", "0123456789"),
                ("action", "file"),
                ("rows", "fix(waybar): -stale chip #low"),
            ],
        )
        .unwrap();
        assert_eq!(
            &got[0][..3],
            words(&["agentctl-inbox-triage", "--change", "0123456789"])
        );
        let json: serde_json::Value = serde_json::from_str(&got[0][3]).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"action": "file", "rows": ["fix(waybar): -stale chip #low"]})
        );
        let dup = ran(
            "intake-change",
            &[
                ("target", "0123456789"),
                ("action", "dup"),
                ("id", "ar-7012"),
            ],
        )
        .unwrap();
        assert_eq!(dup[0][3], r#"{"action":"dup","id":"ar-7012"}"#);
    }

    #[test]
    fn change_refuses_an_answer_the_triager_would() {
        let t = ("target", "0123456789");
        assert!(ran("intake-change", &[t, ("action", "explode")]).is_err());
        assert!(
            ran("intake-change", &[t, ("action", "dup")]).is_err(),
            "a dup names its row"
        );
        assert!(
            ran("intake-change", &[t, ("action", "skip")]).is_err(),
            "a skip says why"
        );
        assert!(ran(
            "intake-change",
            &[("target", "nothash"), ("action", "skip"), ("why", "x")]
        )
        .is_err());
        assert!(ran(
            "intake-change",
            &[t, ("action", "skip"), ("why", "a test line")]
        )
        .is_ok());
    }

    #[test]
    fn move_and_drop_name_the_raw_line_after_the_options() {
        assert_eq!(
            ran(
                "outbox-move",
                &[("target", "- --fix the chip"), ("project", "dotfiles")]
            )
            .unwrap(),
            [words(&[
                "notes",
                "outbox",
                "move",
                "--project",
                "dotfiles",
                "--why",
                "picked on the intake review",
                "--",
                "- --fix the chip"
            ])]
        );
        assert_eq!(
            ran(
                "outbox-drop",
                &[("target", "- a line"), ("why", "-done already")]
            )
            .unwrap(),
            [words(&[
                "notes",
                "outbox",
                "drop",
                "--why=-done already",
                "--",
                "- a line"
            ])]
        );
        assert!(ran("outbox-move", &[("target", "- x"), ("project", "--all")]).is_err());
        assert!(ran("outbox-move", &[("target", "- x\n- y"), ("project", "p")]).is_err());
    }

    #[test]
    fn the_writes_ask_first_and_the_answer_change_does_not() {
        use super::super::Confirm;
        for (n, c) in [
            ("intake-review", Confirm::No),
            ("intake-propose", Confirm::Once),
            ("intake-change", Confirm::No),
            ("intake-apply", Confirm::Once),
            ("outbox-move", Confirm::Once),
            ("outbox-drop", Confirm::Once),
        ] {
            assert_eq!(find(n).unwrap().confirm, c, "{n}");
        }
        assert!(find("intake-review").unwrap().is_view());
    }
}
