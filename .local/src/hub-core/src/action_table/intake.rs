//! The intake rows: the status view, then the review: the review itself (`crate::intake_review`), a
//! triage dry run that keeps an answer for each waiting line, the human's own answer for one, the
//! apply of the answers approved, an outbox line moved to a project or dropped, and a project inbox
//! line dropped, and a dropped line of either, or of the captures, restored. Every write is the triager's (`notes inbox-triage --dry-run`, `--change`,
//! `apply --only`, so filing runs its own path, `link_item` included), the outbox's
//! (`notes outbox move|drop`) or the sheet's own drop (`notes ptask <p> --exact inbox drop`),
//! never one of this table's. A line is named by its kept answer's hash or its raw words, so a line changed since the
//! page read it is no match and nothing is written.

use super::{one, opt, req, Args, Build, Confirm, Ctx, Def, Kind, Param, Record};
use crate::intake_review::{self, TRIAGE};
use crate::session_actions::{self as sa, Step};
// The owners a filed line goes to: the human's sheet (the pipeline's `to-sheet` exit) or the agent
// board (`--owner agent`, only for `agent`). The triager's answer still names it
// `lane`; the inbox line's sheet is its `owner`.
use crate::tasks::OWNERS;

/// The actions `--change` takes.
const ANSWERS: [&str; 4] = ["file", "dup", "skip", "improvement"];
/// Why a line moved, kept on its `moved` event.
const MOVED_WHY: &str = "picked on the intake review";

const PROPOSE: &[Param] = &[opt("project", Kind::Word)];
const CHANGE: &[Param] = &[
    req("target", Kind::Hash),
    req("action", Kind::Word),
    opt("project", Kind::Word),
    opt("lane", Kind::Word),
    opt("rows", Kind::Line),
    opt("id", Kind::Word),
    opt("why", Kind::Line),
];
const APPLY: &[Param] = &[req("only", Kind::Hashes)];
/// An outbox line by its raw words, as `notes outbox list` printed them.
const MOVE: &[Param] = &[req("target", Kind::Line), req("project", Kind::Word)];
const DROP: &[Param] = &[req("target", Kind::Line), opt("why", Kind::Line)];
const EDIT: &[Param] = &[req("target", Kind::Line), req("to", Kind::Line)];
const RESTORE: &[Param] = &[req("target", Kind::Line)];
/// A project's `## Inbox` line by its raw words, its project and the sheet's owner (`human`, the
/// default, or `agent`), as the review names them.
const INBOX_DROP: &[Param] = &[
    req("target", Kind::Line),
    req("project", Kind::Word),
    opt("owner", Kind::Word),
    opt("profile", Kind::Word),
    opt("why", Kind::Line),
];
const INBOX_EDIT: &[Param] = &[
    req("target", Kind::Line),
    req("project", Kind::Word),
    opt("owner", Kind::Word),
    opt("profile", Kind::Word),
    req("to", Kind::Line),
];
const INBOX_RESTORE: &[Param] = &[
    req("target", Kind::Line),
    req("project", Kind::Word),
    opt("owner", Kind::Word),
    opt("profile", Kind::Word),
];

fn propose(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let mut argv = sa::argv(&[TRIAGE, &["--dry-run"]].concat());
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
    if let Some(l) = a.get("lane").filter(|l| !OWNERS.contains(&l.as_str())) {
        return Err(format!("lane is one of {}, not '{l}'", OWNERS.join(", ")));
    }
    let mut m = serde_json::Map::new();
    m.insert("action".into(), action.into());
    for k in ["project", "lane", "id", "why"] {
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
    Ok(one(sa::argv(
        &[TRIAGE, &["--change", &a["target"], &json]].concat(),
    )))
}

fn apply(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let mut argv = sa::argv(&[TRIAGE, &["apply"]].concat());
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

/// The reason a drop the human gave none for is stamped with: `outbox drop` and `inbox drop` take
/// no drop without one.
const NO_WHY: &str = "none given";

/// Exact line writes share the CLI's text selector, never a saved line number.
fn line_args(mut argv: Vec<String>, verb: &str, a: &Args) -> Vec<String> {
    match verb {
        "drop" => {
            let why = a.get("why").map(|w| w.trim()).filter(|w| !w.is_empty());
            argv.push(format!("--why={}", why.unwrap_or(NO_WHY)));
        }
        "edit" => argv.push(format!("--to={}", a["to"])),
        _ => {}
    }
    argv.extend(sa::argv(&["--", &a["target"]]));
    argv
}

/// A line of a store with no project: the outbox, or the captures, whose noun is `notes inbox`.
fn own_line(d: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let (store, verb) = d
        .name
        .split_once('-')
        .expect("every own_line action is <store>-<verb>");
    let noun = if store == "captures" { "inbox" } else { store };
    let argv = sa::argv(&["notes", noun, verb, "--exact"]);
    Ok(one(line_args(argv, verb, a)))
}

fn inbox_line(d: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let verb = d
        .name
        .strip_prefix("inbox-")
        .expect("every inbox_line action is inbox-<verb>");
    let mut argv = sa::argv(&["notes"]);
    if let Some(profile) = a.get("profile") {
        argv.extend(sa::argv(&["--profile", profile]));
    }
    argv.extend(sa::argv(&["ptask", &a["project"]]));
    match a.get("owner").map(String::as_str) {
        None | Some("human") => {}
        Some("agent") => argv.extend(sa::argv(&["--owner", "agent"])),
        Some(o) => return Err(format!("owner is one of {}, not '{o}'", OWNERS.join(", "))),
    }
    argv.extend(sa::argv(&["--exact", "inbox", verb]));
    Ok(one(line_args(argv, verb, a)))
}

fn own_rows() -> Vec<Def> {
    let on = Record::Intake;
    vec![
        super::row(
            (
                "outbox-edit",
                "Edit",
                "Change the outbox line's words, keeping its details",
            ),
            on,
            EDIT,
            &["notes outbox edit"],
            own_line,
        ),
        super::row(
            (
                "outbox-drop",
                "Drop",
                "Take the outbox line out, filing nothing",
            ),
            on,
            DROP,
            &["notes outbox drop"],
            own_line,
        ),
        super::row(
            (
                "outbox-restore",
                "Restore",
                "Return the dropped line to the outbox",
            ),
            on,
            RESTORE,
            &["notes outbox restore"],
            own_line,
        ),
        super::row(
            (
                "captures-restore",
                "Restore",
                "Return the dropped line to its capture file",
            ),
            on,
            RESTORE,
            &["notes inbox restore"],
            own_line,
        ),
    ]
}

fn inbox_rows() -> Vec<Def> {
    let on = Record::Intake;
    vec![
        super::row(
            (
                "inbox-edit",
                "Edit",
                "Change the project inbox line's words, keeping its details",
            ),
            on,
            INBOX_EDIT,
            &["notes ptask inbox edit"],
            inbox_line,
        ),
        super::row(
            (
                "inbox-drop",
                "Drop",
                "Take the line out of its project's inbox, filing nothing",
            ),
            on,
            INBOX_DROP,
            &["notes ptask inbox drop"],
            inbox_line,
        ),
        super::row(
            (
                "inbox-restore",
                "Restore",
                "Return the dropped line to its project's inbox",
            ),
            on,
            INBOX_RESTORE,
            &["notes ptask inbox restore"],
            inbox_line,
        ),
    ]
}

/// A view row on the intake: no params, no write, asked nothing.
fn view(
    (name, label, describe): (&'static str, &'static str, &'static str),
    build: fn(&Args, &Ctx) -> Result<String, String>,
) -> Def {
    Def {
        name,
        label,
        describe,
        danger: false,
        confirm: Confirm::No,
        on: Record::Intake,
        noun: "intake",
        verb: "view",
        params: &[],
        cli: &[],
        build: Build::View(build),
    }
}

/// The intake views (the status, then the review), then the review's buttons in the order
/// the panel draws them. Each button asks once but the answer change, which writes only the kept
/// answer and files nothing.
pub(super) fn rows() -> Vec<Def> {
    let on = Record::Intake;
    let mut rows = vec![
        view(
            ("intake", "Intake", "The outbox, the lines waiting in each project's inbox, today's intake cap, the held adds and the inbox-* runners"),
            |_, ctx| Ok(crate::intake::render(&crate::intake::read(ctx.runner, crate::intake::switches()))),
        ),
        view(
            ("intake-review", "Intake review", "Every line waiting in the outbox and the project inboxes, with the answer a triage dry run kept for it"),
            |_, ctx| Ok(intake_review::render(&intake_review::read(ctx.runner))),
        ),
        super::row(
            ("intake-propose", "Propose", "A triage dry run: one model call answers each waiting line with no kept answer, and files nothing"),
            on, PROPOSE, &["notes inbox-triage --dry-run"], propose,
        ),
        Def {
            confirm: Confirm::No,
            ..super::row(
                ("intake-change", "Change answer", "Set your own answer for one line: file it as other words, on another project or on the human's sheet, a dup of a row, or a skip and why"),
                on, CHANGE, &["notes inbox-triage --change"], change,
            )
        },
        super::row(
            ("intake-apply", "Apply", "File the approved lines by their kept answers, as a sweep files them; a line changed since is left"),
            on, APPLY, &["notes inbox-triage apply"], apply,
        ),
        super::row(
            ("outbox-move", "Move", "Move the outbox line to a project's inbox, where it waits for that inbox's sweep"),
            on, MOVE, &["notes outbox move"], move_line,
        ),
    ];
    rows.extend(own_rows());
    rows.extend(inbox_rows());
    rows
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
            gather: |_| Snapshot {
                agents: vec![],
                accounts: vec![],
            },
            kind: |_| None,
            ..Ctx::new(&f)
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
            [words(&["notes", "inbox-triage", "--dry-run"])]
        );
        assert_eq!(
            ran("intake-propose", &[("project", "game")]).unwrap(),
            [words(&[
                "notes",
                "inbox-triage",
                "--dry-run",
                "--project",
                "game"
            ])]
        );
        assert_eq!(
            ran("intake-apply", &[("only", "0123456789,abcdefabcd")]).unwrap(),
            [words(&[
                "notes",
                "inbox-triage",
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
            &got[0][..4],
            words(&["notes", "inbox-triage", "--change", "0123456789"])
        );
        let json: serde_json::Value = serde_json::from_str(&got[0][4]).unwrap();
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
        assert_eq!(dup[0][4], r#"{"action":"dup","id":"ar-7012"}"#);
        // To sheet: the line filed on the human's sheet as it reads.
        let sheet = ran(
            "intake-change",
            &[
                ("target", "0123456789"),
                ("action", "file"),
                ("lane", "human"),
            ],
        )
        .unwrap();
        assert_eq!(sheet[0][4], r#"{"action":"file","lane":"human"}"#);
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
        assert!(
            ran(
                "intake-change",
                &[t, ("action", "file"), ("lane", "sideways")]
            )
            .is_err(),
            "a lane is the human's sheet or the agent board"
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
                "--exact",
                "--why=-done already",
                "--",
                "- a line"
            ])]
        );
        assert!(ran("outbox-move", &[("target", "- x"), ("project", "--all")]).is_err());
        assert!(ran("outbox-move", &[("target", "- x\n- y"), ("project", "p")]).is_err());
    }

    #[test]
    fn inbox_drop_drops_the_project_line_from_its_owners_sheet() {
        assert_eq!(
            ran(
                "inbox-drop",
                &[
                    ("target", "- jump"),
                    ("project", "game"),
                    ("why", "-done: #12")
                ]
            )
            .unwrap(),
            [words(&[
                "notes",
                "ptask",
                "game",
                "--exact",
                "inbox",
                "drop",
                "--why=-done: #12",
                "--",
                "- jump"
            ])]
        );
        assert_eq!(
            ran(
                "inbox-drop",
                &[
                    ("target", "- a note"),
                    ("project", "game"),
                    ("owner", "agent")
                ]
            )
            .unwrap(),
            [words(&[
                "notes",
                "ptask",
                "game",
                "--owner",
                "agent",
                "--exact",
                "inbox",
                "drop",
                "--why=none given",
                "--",
                "- a note"
            ])]
        );
        assert!(
            ran("inbox-drop", &[("target", "- x")]).is_err(),
            "a project line names its project"
        );
        assert!(ran("inbox-drop", &[("target", "- x"), ("project", "--all")]).is_err());
        assert!(ran(
            "inbox-drop",
            &[("target", "- x"), ("project", "p"), ("owner", "sideways")]
        )
        .is_err());
    }

    #[test]
    fn line_edits_and_restores_keep_options_out_of_the_text() {
        let target = "- --a line $(echo nope)";
        let to = "--replacement words";
        assert_eq!(
            ran("outbox-edit", &[("target", target), ("to", to)]).unwrap(),
            [words(&[
                "notes",
                "outbox",
                "edit",
                "--exact",
                "--to=--replacement words",
                "--",
                target
            ])]
        );
        assert_eq!(
            ran("outbox-restore", &[("target", target)]).unwrap(),
            [words(&[
                "notes", "outbox", "restore", "--exact", "--", target
            ])]
        );
        assert_eq!(
            ran("captures-restore", &[("target", target)]).unwrap(),
            [words(&[
                "notes", "inbox", "restore", "--exact", "--", target
            ])]
        );
        for verb in ["edit", "restore"] {
            let mut args = vec![
                ("target", target),
                ("project", "game"),
                ("owner", "agent"),
                ("profile", "work"),
            ];
            let mut expected = words(&[
                "notes",
                "--profile",
                "work",
                "ptask",
                "game",
                "--owner",
                "agent",
                "--exact",
                "inbox",
                verb,
            ]);
            if verb == "edit" {
                args.push(("to", to));
                expected.push(format!("--to={to}"));
            }
            expected.extend(words(&["--", target]));
            assert_eq!(ran(&format!("inbox-{verb}"), &args).unwrap(), [expected]);
        }
    }

    #[test]
    fn line_writes_refuse_missing_or_multiline_values_and_unknown_owners() {
        for name in ["outbox-edit", "inbox-edit"] {
            let project = ("project", "game");
            let args = if name == "inbox-edit" {
                vec![project]
            } else {
                vec![]
            };
            for (target, to) in [
                ("- line", ""),
                ("- line", "two\nlines"),
                ("- a\n- b", "words"),
            ] {
                let mut invalid = args.clone();
                invalid.extend([("target", target), ("to", to)]);
                assert!(ran(name, &invalid).is_err(), "{name}");
            }
        }
        for verb in ["edit", "restore"] {
            let name = format!("inbox-{verb}");
            let mut args = vec![
                ("target", "- line"),
                ("project", "game"),
                ("owner", "sideways"),
            ];
            if verb == "edit" {
                args.push(("to", "words"));
            }
            assert!(ran(&name, &args).is_err());
            args.retain(|(k, _)| *k != "owner" && *k != "project");
            assert!(ran(&name, &args).is_err());
        }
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
            ("inbox-drop", Confirm::Once),
            ("outbox-edit", Confirm::Once),
            ("inbox-edit", Confirm::Once),
            ("outbox-restore", Confirm::Once),
            ("inbox-restore", Confirm::Once),
            ("captures-restore", Confirm::Once),
        ] {
            assert_eq!(find(n).unwrap().confirm, c, "{n}");
        }
        assert!(find("intake-review").unwrap().is_view());
    }
}
