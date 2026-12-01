//! The notes capture rows (P8 of the agent-web epic). Daily's capture bar files a line into
//! today's captures, the backlog, a new zettel or a new meeting log; each open Focus row starts,
//! moves or goes to the outbox. Each row runs the `notes` verb the hand path runs. A Focus row is
//! named by its whole line as the page read it (`--exact`), so a row changed since is no match
//! and nothing is written. Free text always sits after `--`, so it is never read as an option.

use super::{Args, Build, Confirm, Ctx, Def, Kind, Param, Record};
use crate::session_actions::{self as sa, Step};

/// The captured text, a new note's title, or the Focus row's whole line.
const NOTE_LINE: Param = Param {
    name: "target",
    kind: Kind::Line,
    required: true,
};
const TO: Param = Param {
    name: "to",
    kind: Kind::Word,
    required: false,
};
const TAG: Param = Param {
    name: "tag",
    kind: Kind::Word,
    required: false,
};
const UNTAG: Param = Param {
    name: "untag",
    kind: Kind::Flag,
    required: false,
};
const ON_LINE: &[Param] = &[NOTE_LINE];
const MOVE: &[Param] = &[NOTE_LINE, TO, TAG, UNTAG];

fn notes(args: &[&str], tail: &str) -> Vec<Step> {
    let mut argv = sa::argv(&["notes"]);
    argv.extend(sa::argv(args));
    argv.extend(sa::argv(&["--", tail]));
    vec![Step {
        argv,
        check: true,
        ok: &[],
    }]
}

fn capture(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    Ok(notes(&["inbox", "add"], &a["target"]))
}

/// `--task` carries the text as one value (`--task=<text>`), so a leading `-` is the task's.
fn backlog(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let task = format!("--task={}", a["target"]);
    Ok(vec![Step {
        argv: sa::argv(&["notes", "backlog", "--add", &task]),
        check: true,
        ok: &[],
    }])
}

fn zettel(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    Ok(notes(&["zettel", "new"], &a["target"]))
}

fn meeting(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    Ok(notes(&["meeting", "new"], &a["target"]))
}

fn start(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    Ok(notes(&["focus", "start", "--exact"], &a["target"]))
}

fn ingest(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    Ok(notes(&["focus", "ingest", "--exact"], &a["target"]))
}

/// A move names where the row goes (`to`), its new tag, or `untag`; with none it would only
/// re-stamp the row in place, and a tag and an untag together are refused as the CLI would.
fn mv(_: &Def, a: &Args, _: &Ctx) -> Result<Vec<Step>, String> {
    let untag = a.contains_key("untag");
    if untag && a.contains_key("tag") {
        return Err("focus-move takes a tag or untag, not both".into());
    }
    if !(untag || a.contains_key("to") || a.contains_key("tag")) {
        return Err("focus-move needs a profile to move to, a tag, or untag".into());
    }
    let mut flags = vec!["focus", "mv", "--exact"];
    if let Some(to) = a.get("to") {
        flags.extend(["--to", to.as_str()]);
    }
    if let Some(tag) = a.get("tag") {
        flags.extend(["--tag", tag.as_str()]);
    }
    if untag {
        flags.push("--untag");
    }
    Ok(notes(&flags, &a["target"]))
}

type Do = fn(&Def, &Args, &Ctx) -> Result<Vec<Step>, String>;

/// A capture bar row: the line is all it takes, and it only adds, so it asks nothing first.
fn daily(
    name: &'static str,
    label: &'static str,
    describe: &'static str,
    cli: &'static [&'static str],
    build: Do,
) -> Def {
    Def {
        on: Record::Daily,
        ..focus(name, label, describe, Confirm::No, ON_LINE, cli, build)
    }
}

/// A Focus row's action, named by its whole line.
fn focus(
    name: &'static str,
    label: &'static str,
    describe: &'static str,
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
        on: Record::Focus,
        noun: "note",
        verb: name,
        params,
        cli,
        build: Build::Do(build),
    }
}

/// The capture bar's rows, then a Focus row's, in the order the page draws them.
pub(super) fn rows() -> Vec<Def> {
    vec![
        daily(
            "inbox-capture",
            "Inbox",
            "append the line to today's captures inbox",
            &["notes inbox add"],
            capture,
        ),
        daily(
            "backlog-file",
            "Backlog",
            "file the line as a task in the backlog",
            &["notes backlog --add"],
            backlog,
        ),
        daily(
            "zettel-create",
            "Zettel",
            "create a zettel titled with the line",
            &["notes zettel new"],
            zettel,
        ),
        daily(
            "meeting-create",
            "Meeting",
            "create a meeting log titled with the line",
            &["notes meeting new"],
            meeting,
        ),
        focus(
            "focus-start",
            "Start / back to todo",
            "toggle the row between todo and doing",
            Confirm::No,
            ON_LINE,
            &["notes focus start"],
            start,
        ),
        focus(
            "focus-move",
            "Move",
            "move the row to another profile's Focus, or retag its project",
            Confirm::Once,
            MOVE,
            &["notes focus mv"],
            mv,
        ),
        focus(
            "focus-ingest",
            "To outbox",
            "take the row out of Focus and hand it to the outbox for the inbox sweep to file",
            Confirm::Once,
            ON_LINE,
            &["notes focus ingest"],
            ingest,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::super::{find, run, Ctx};
    use super::*;
    use crate::session_actions::{Runner, Snapshot};
    use std::cell::RefCell;

    struct Fake(RefCell<Vec<Vec<String>>>);

    impl Runner for Fake {
        fn run(&self, argv: &[String]) -> Result<String, String> {
            self.0.borrow_mut().push(argv.to_vec());
            Ok(String::new())
        }
    }

    fn gather(_: &dyn Runner) -> Snapshot {
        Snapshot {
            agents: vec![],
            accounts: vec![],
        }
    }

    /// The argv `name` runs with `kv`, or its refusal.
    fn ran(name: &str, kv: &[(&str, &str)]) -> Result<Vec<String>, String> {
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            runner: &fake,
            gather,
            kind: |_| None,
            state: Vec::new,
            cwd_of: |_| None,
        };
        let a: Args = kv
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        run(&find(name).unwrap(), &a, true, &ctx)?;
        let mut runs = fake.0.into_inner();
        assert_eq!(runs.len(), 1, "{name} runs one command");
        Ok(runs.remove(0))
    }

    #[test]
    fn each_capture_puts_the_text_after_the_end_of_options() {
        let t = [("target", "-rf the --force idea")];
        assert_eq!(
            ran("inbox-capture", &t).unwrap(),
            ["notes", "inbox", "add", "--", "-rf the --force idea"]
        );
        assert_eq!(
            ran("zettel-create", &t).unwrap()[..4],
            ["notes", "zettel", "new", "--"]
        );
        assert_eq!(
            ran("meeting-create", &t).unwrap()[..4],
            ["notes", "meeting", "new", "--"]
        );
        assert_eq!(
            ran("backlog-file", &t).unwrap(),
            ["notes", "backlog", "--add", "--task=-rf the --force idea"]
        );
    }

    #[test]
    fn a_focus_row_is_named_by_its_whole_line() {
        let line = [("target", "  - [ ] fix bar #high")];
        assert_eq!(
            ran("focus-start", &line).unwrap(),
            [
                "notes",
                "focus",
                "start",
                "--exact",
                "--",
                "  - [ ] fix bar #high"
            ]
        );
        assert_eq!(
            ran("focus-ingest", &line).unwrap()[..4],
            ["notes", "focus", "ingest", "--exact"]
        );
        assert_eq!(
            ran(
                "focus-move",
                &[("target", "- [ ] a"), ("to", "work"), ("untag", "1")]
            )
            .unwrap(),
            ["notes", "focus", "mv", "--exact", "--to", "work", "--untag", "--", "- [ ] a"]
        );
    }

    #[test]
    fn a_move_that_says_nowhere_or_both_tag_and_untag_runs_nothing() {
        assert!(ran("focus-move", &[("target", "- [ ] a")])
            .unwrap_err()
            .contains("needs a profile"));
        assert!(ran(
            "focus-move",
            &[("target", "- [ ] a"), ("tag", "pmp"), ("untag", "1")]
        )
        .unwrap_err()
        .contains("not both"));
        // A profile or tag is a word, never an option.
        assert!(ran("focus-move", &[("target", "- [ ] a"), ("to", "--all")]).is_err());
        assert!(ran("focus-move", &[("target", "- [ ] a"), ("untag", "yes")]).is_err());
    }

    #[test]
    fn a_line_with_a_newline_or_a_move_without_a_confirm_is_refused() {
        assert!(ran("inbox-capture", &[("target", "a\nb")])
            .unwrap_err()
            .contains("not valid"));
        assert!(ran("inbox-capture", &[("target", "a\tb")]).is_ok());
        let fake = Fake(RefCell::new(vec![]));
        let ctx = Ctx {
            runner: &fake,
            gather,
            kind: |_| None,
            state: Vec::new,
            cwd_of: |_| None,
        };
        let a: Args = [("target".to_string(), "- [ ] a".to_string())].into();
        assert_eq!(
            run(&find("focus-ingest").unwrap(), &a, false, &ctx).unwrap_err(),
            "focus-ingest needs a confirm"
        );
        assert!(fake.0.borrow().is_empty());
    }
}
