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

    /// The audit line for the action runner, from the same fields as the request.
    pub fn audit_entry(&self, actor: &str, via: &str) -> crate::audit::Entry {
        let args = self.action_args();
        let verb = &args["verb"];
        let row = args
            .get("raw")
            .or_else(|| args.get("id"))
            .map(String::as_str)
            .unwrap_or("");
        let target = format!("{} {row}", self.project);
        crate::audit::Entry::new(
            actor,
            &format!("board.{}", crate::audit::past(verb)),
            target.trim(),
            via,
        )
        .to(audit_fields(&args))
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

fn audit_fields(args: &Args) -> serde_json::Value {
    use serde_json::{json, Value};
    let value = |key: &str| args.get(key).map(|v| json!(v)).unwrap_or(Value::Null);
    match args["verb"].as_str() {
        "add" => json!({"text": value("text"), "priority": value("priority"), "to": value("to")}),
        "done" => json!({"proof": value("proof"), "unverified": value("unverified")}),
        "drop" => json!({"why": value("why"), "dup": value("dup")}),
        "move" => {
            json!({"project": value("dest"), "to": value("to"), "children": value("children")})
        }
        "edit" => {
            json!({"text": trimmed(args, "text"), "append": trimmed(args, "append"), "detail": lines(args, "detail")})
        }
        "reopen" => json!({"why": value("why")}),
        "lane" => json!({"to": "agent"}),
        "tag" => json!({"add": words(args, "add"), "remove": words(args, "remove")}),
        _ => Value::Null,
    }
}

fn trimmed<'a>(args: &'a Args, key: &str) -> Option<&'a str> {
    args.get(key).map(|s| s.trim()).filter(|s| !s.is_empty())
}

fn lines<'a>(args: &'a Args, key: &str) -> Vec<&'a str> {
    args.get(key)
        .map(|s| s.lines().map(str::trim).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

fn words<'a>(args: &'a Args, key: &str) -> Vec<&'a str> {
    args.get(key)
        .map(|s| s.split_whitespace().collect())
        .unwrap_or_default()
}
