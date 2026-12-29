//! Board writes and project focus share the action runner with the other surface controls.

use super::*;
use crate::tasks::{self, Verb, Write};

const BOARD: &[Param] = &[
    req("verb", Kind::Word),
    req("profile", Kind::Word),
    req("project", Kind::Word),
    req("owner", Kind::Word),
    opt("raw", Kind::BoardText),
    opt("text", Kind::BoardText),
    opt("priority", Kind::Word),
    opt("to", Kind::Word),
    opt("proof", Kind::BoardText),
    opt("unverified", Kind::BoardText),
    opt("why", Kind::BoardText),
    opt("dup", Kind::Word),
    opt("dest", Kind::Word),
    opt("add", Kind::BoardText),
    opt("remove", Kind::BoardText),
    opt("children", Kind::Word),
    opt("append", Kind::BoardText),
    opt("detail", Kind::BoardText),
    opt("id", Kind::Word),
];
const FOCUS: &[Param] = &[
    NAME,
    req("profile", Kind::Word),
    req("prio", Kind::Word),
    opt("hours", Kind::Word),
];

pub(super) fn rows() -> [Def; 2] {
    [
        Def {
            name: "board-write",
            label: "Write board row",
            describe: "add or change one board row, with the verb's proof or reason",
            danger: false,
            confirm: Confirm::No,
            on: Record::Board,
            noun: "board",
            verb: "write",
            params: BOARD,
            cli: &["notes ptask"],
            build: Build::Do(|_, a, _| Ok(one(tasks::argv(&board_write(a)?)?))),
        },
        Def {
            name: "project-focus",
            label: "Project focus",
            describe: "set a project's focus for a number of hours, or clear it",
            danger: false,
            confirm: Confirm::No,
            on: Record::Project,
            noun: "project",
            verb: "focus",
            params: FOCUS,
            cli: &["notes projects --prio"],
            build: Build::Do(|_, a, _| {
                let hours = a
                    .get("hours")
                    .map(|h| {
                        h.parse::<u32>()
                            .map_err(|_| "hours must be a whole number".to_string())
                    })
                    .transpose()?;
                Ok(one(crate::projects::prio_argv(
                    &a["profile"],
                    &a["target"],
                    &a["prio"],
                    hours,
                )?))
            }),
        },
    ]
}

fn some(a: &Args, key: &str) -> Option<String> {
    a.get(key).filter(|s| !s.trim().is_empty()).cloned()
}

/// The board request shared by the TUI and web, checked by `tasks::argv` before it runs.
/// It also identifies the row in the action answer and the action runner's audit entry.
pub fn board_write(a: &Args) -> Result<Write, String> {
    let raw = arg(a, "raw");
    let verb = match arg(a, "verb").as_str() {
        "add" => Verb::Add {
            text: arg(a, "text"),
            priority: some(a, "priority").unwrap_or_else(|| agent_core::priority::row_default().into()),
            to: some(a, "to"),
        },
        "done" => Verb::Done { raw, proof: some(a, "proof"), unverified: some(a, "unverified") },
        "start" => Verb::Start { raw },
        "drop" => Verb::Drop { raw, why: some(a, "why"), dup: some(a, "dup") },
        "move" => Verb::Move { raw, project: some(a, "dest"), to: some(a, "to"), children: some(a, "children") },
        "promote" => Verb::Promote { raw },
        "demote" => Verb::Demote { raw },
        "edit" => Verb::Edit { raw, text: some(a, "text"), append: some(a, "append"), detail: arg(a, "detail").lines().map(str::to_string).collect() },
        "reopen" => Verb::Reopen { id: arg(a, "id"), why: arg(a, "why") },
        "lane" => Verb::Lane { id: arg(a, "id") },
        "priority" => tasks::set_priority(&raw, &arg(a, "priority")).ok_or(tasks::NOT_A_PRIORITY)?,
        "tag" => Verb::Tag { raw, add: words(a, "add"), remove: words(a, "remove") },
        _ => return Err("the verb is add, done, start, drop, move, promote, demote, edit, priority, tag, reopen or lane".into()),
    };
    Ok(Write {
        profile: arg(a, "profile"),
        project: arg(a, "project"),
        owner: arg(a, "owner"),
        verb,
    })
}

fn words(a: &Args, key: &str) -> Vec<String> {
    arg(a, key).split_whitespace().map(str::to_string).collect()
}
