//! The typed board write as the action row's parameters; surfaces share this conversion.

use super::{Verb, Write};
use crate::action_table::Args;

impl Write {
    /// Parameters for `board-write`. Execution and audit belong to `action_table::run`.
    pub fn action_args(&self) -> Args {
        let mut args = Args::from([
            ("profile".into(), self.profile.clone()),
            ("project".into(), self.project.clone()),
            ("owner".into(), self.owner.clone()),
        ]);
        let (verb, fields) = fields(&self.verb);
        args.insert("verb".into(), verb.into());
        args.extend(
            fields
                .into_iter()
                .filter_map(|(key, value)| value.map(|v| (key.into(), v))),
        );
        args
    }
}

type Fields = Vec<(&'static str, Option<String>)>;

fn fields(verb: &Verb) -> (&'static str, Fields) {
    match verb {
        Verb::Add { text, priority, to } => (
            "add",
            vec![
                ("text", Some(text.clone())),
                ("priority", Some(priority.clone())),
                ("to", to.clone()),
            ],
        ),
        Verb::Done {
            raw,
            proof,
            unverified,
        } => (
            "done",
            vec![
                ("raw", Some(raw.clone())),
                ("proof", proof.clone()),
                ("unverified", unverified.clone()),
            ],
        ),
        Verb::Start { raw } => ("start", vec![("raw", Some(raw.clone()))]),
        Verb::Drop { raw, why, dup } => (
            "drop",
            vec![
                ("raw", Some(raw.clone())),
                ("why", why.clone()),
                ("dup", dup.clone()),
            ],
        ),
        other => change_fields(other),
    }
}

fn change_fields(verb: &Verb) -> (&'static str, Fields) {
    match verb {
        Verb::Move {
            raw,
            project,
            to,
            children,
        } => (
            "move",
            vec![
                ("raw", Some(raw.clone())),
                ("dest", project.clone()),
                ("to", to.clone()),
                ("children", children.clone()),
            ],
        ),
        Verb::Promote { raw } => ("promote", vec![("raw", Some(raw.clone()))]),
        Verb::Demote { raw } => ("demote", vec![("raw", Some(raw.clone()))]),
        Verb::Edit {
            raw,
            text,
            append,
            detail,
        } => (
            "edit",
            vec![
                ("raw", Some(raw.clone())),
                ("text", text.clone()),
                ("append", append.clone()),
                ("detail", Some(detail.join("\n"))),
            ],
        ),
        Verb::Reopen { id, why } => (
            "reopen",
            vec![("id", Some(id.clone())), ("why", Some(why.clone()))],
        ),
        Verb::Lane { id } => ("lane", vec![("id", Some(id.clone()))]),
        Verb::Tag { raw, add, remove } => (
            "tag",
            vec![
                ("raw", Some(raw.clone())),
                ("add", Some(add.join(" "))),
                ("remove", Some(remove.join(" "))),
            ],
        ),
        Verb::Add { .. } | Verb::Done { .. } | Verb::Start { .. } | Verb::Drop { .. } => {
            unreachable!("handled by fields")
        }
    }
}
