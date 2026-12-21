//! The ask card's answer and park controls and a proposal's accept and reject controls.

use super::*;

const ANSWER: &[Param] = &[
    req("target", Kind::Word),
    req("answer", Kind::Body),
    opt("by", Kind::Word),
    opt("quote", Kind::Body),
];
const DECISION: &[Param] = &[req("target", Kind::Word), opt("by", Kind::Word)];
const ID: &[Param] = &[req("target", Kind::Word)];
// mechanism: preserves the web answer request-size bound; this is no operator setting.
const MAX_ANSWER: usize = 8 * 1024;

pub(super) fn rows() -> [Def; 5] {
    [
        decision_row(
            "ask-answer",
            "Answer",
            "answer",
            "answer the pending ask",
            ANSWER,
            &["agent-ask answer"],
            Record::Ask,
        ),
        decision_row(
            "ask-park",
            "Park",
            "park",
            "park the ask until its revisit date",
            ID,
            &["agent-ask park"],
            Record::Ask,
        ),
        decision_row(
            "ask-unpark",
            "Unpark",
            "release",
            "put the parked ask back now",
            ID,
            &["agent-ask unpark"],
            Record::Ask,
        ),
        decision_row(
            "proposal-accept",
            "Accept",
            "accept",
            "run the proposal and record its acceptance",
            DECISION,
            &["agent-propose accept"],
            Record::Proposal,
        ),
        decision_row(
            "proposal-reject",
            "Reject",
            "reject",
            "reject the proposal without running it",
            DECISION,
            &["agent-propose reject"],
            Record::Proposal,
        ),
    ]
}

fn decision_row(
    name: &'static str,
    label: &'static str,
    verb: &'static str,
    describe: &'static str,
    params: &'static [Param],
    cli: &'static [&'static str],
    on: Record,
) -> Def {
    Def {
        name,
        label,
        describe,
        params,
        cli,
        verb,
        on,
        danger: false,
        confirm: Confirm::No,
        noun: "ask",
        build: Build::Do(|d, a, ctx| {
            let argv = if d.on == Record::Proposal {
                crate::proposals::decision_argv(d.verb, &a["target"])?
            } else {
                ask_argv(d.verb, a)?
            };
            Ok(one(with_options(argv, a, ctx, &["by", "quote"])?))
        }),
    }
}

fn ask_argv(verb: &str, args: &Args) -> Result<Vec<String>, String> {
    let id = &args["target"];
    if !crate::boards::ask_id_ok(id) {
        return Err("bad ask id".into());
    }
    let verb = if verb == "release" { "unpark" } else { verb };
    let mut argv = sa::argv(&["agent-ask", verb, id]);
    if verb == "answer" {
        argv.push(answer_text(&args["answer"])?);
    }
    Ok(argv)
}

fn answer_text(text: &str) -> Result<String, String> {
    let text = text.trim().replace("\r\n", "\n");
    if text.len() > MAX_ANSWER
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err("an answer is plain text, under 8 KB".into());
    }
    if text.is_empty() {
        return Err("empty answer".into());
    }
    Ok(text)
}

/// Web identity comes from the signed-in actor. Other callers keep the CLI's proof checks.
fn with_options(
    mut argv: Vec<String>,
    args: &Args,
    ctx: &Ctx,
    keys: &[&str],
) -> Result<Vec<String>, String> {
    let options: Vec<_> = keys
        .iter()
        .filter_map(|key| args.get(*key).map(|value| (*key, value)))
        .collect();
    if !options.is_empty() && ctx.audit.is_some_and(|audit| audit.via == "web") {
        return Err("web decisions use the signed-in actor; by and quote are CLI params".into());
    }
    argv.splice(
        2..2,
        options
            .into_iter()
            .flat_map(|(key, value)| [format!("--{key}"), value.clone()]),
    );
    Ok(argv)
}
