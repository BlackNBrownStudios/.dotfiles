//! Run reservations and the one extra attempt the human may authorize after a stage's limit.

use super::{stage, stage_route};
use crate::ask::forqueue::{ask_post, board_of, posting};
use crate::child::{run, Opt};
use crate::dispatch_constants::TOOL;
use crate::queue::asktool::Post;
use agent_core::factory::Factory;
use fleet_base::json::{key_text, Value};
use std::path::Path;

pub fn next(slug: &str, root: &Value, def: &Factory, target: &str) -> Result<u32, String> {
    let why = match stage_route::next_run(def, target, root) {
        Ok(n) => return Ok(n),
        Err(why) => why,
    };
    let count = key_text(root, &stage_route::runs_key(target))
        .parse::<u32>()
        .map_err(|_| why.clone())?;
    let limit = def
        .stages
        .get(target)
        .and_then(|s| s.max_runs)
        .ok_or_else(|| why.clone())?;
    if count < limit.get() {
        return Err(why);
    }
    let ask_key = format!("stage_limit_{target}_ask");
    let used_key = format!("stage_limit_{target}_used");
    let id = key_text(root, &ask_key);
    if authorized(&agent_core::asks::root(), &id, &key_text(root, &used_key)) {
        let n = count.checked_add(1).ok_or_else(|| why.clone())?;
        stage::record(slug, &[&format!("{used_key}={id}")])?;
        return Ok(n);
    }
    let id = post(slug, root, target, count, &why)?;
    stage::record(slug, &[&format!("ask={id}"), &format!("{ask_key}={id}")])?;
    if !park(slug, &why) {
        return Err(format!("{why}; ask {id} filed but could not park {slug}"));
    }
    Err(format!("{why}; waits on ask {id}"))
}

/// Hold `slug` on the ask it records, by dispatch's own op (dispatch/stuck.rs park_on_ask): dispatch imports
/// land, so land starts it as a program. Whether the item is held.
fn park(slug: &str, why: &str) -> bool {
    let states = "running review queued waiting";
    let words = [
        TOOL,
        "store",
        "park-on-ask",
        "--why",
        why,
        "--states",
        states,
        slug,
    ];
    let o = Opt {
        mute: true,
        ..Opt::default()
    };
    run(&words, &o).ok()
}

/// Whether the human's answer on ask `id` picks `continue` and no run has used it.
fn authorized(asks: &Path, id: &str, used: &str) -> bool {
    !id.is_empty()
        && id != used
        && crate::ask::cli::human_pick(asks, id).as_deref() == Some("continue")
}

fn post(slug: &str, root: &Value, target: &str, count: u32, why: &str) -> Result<String, String> {
    ask_post(&Post {
        kind: "approval",
        project: &board_of(&key_text(root, "project")),
        profile: &key_text(root, "profile"),
        task: slug,
        blocker: &format!("factory/{slug}:{target}:{count}"),
        options: "inspect=inspect the attempts before continuing|continue=allow exactly one further run of this stage",
        recommend: "inspect",
        human_yes: true, // authorized() reads no one else's; a judge's inspect would post again each pass
        why: "the configured attempts have been spent; inspect the recorded results before authorizing more work",
        context: &format!("Queue item {slug}, factory stage {target}: {why}"),
        question: "A factory stage reached its run limit. Inspect the attempts or authorize one more?",
        ..posting("dispatch-stage-limit")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    /// The ask as the store holds it, so the answer is read through the same call `next` makes.
    #[test]
    fn only_an_unused_human_continue_answer_permits_one_extra_run() {
        let s = Scratch::new("stage-limit");
        for (id, rest) in [
            (
                "yes",
                "status: answered\nanswered_by: human\nanswer: continue\n",
            ),
            (
                "look",
                "status: answered\nanswered_by: human\nanswer: inspect\n",
            ),
            (
                "judge",
                "status: answered\nanswered_by: judge\nanswer: continue\n",
            ),
            (
                "typed",
                "status: answered\nanswered_by: human\nanswer: Continue.\n",
            ),
            (
                "over",
                "status: answered\nanswered_by: judge\nanswer: inspect\nhuman_answer: continue\n",
            ),
            (
                "stopped",
                "status: answered\nanswered_by: judge\nanswer: continue\nhuman_answer: inspect\n",
            ),
            (
                "asks",
                "status: answered\nanswered_by: human\nanswer: continue with what?\n",
            ),
            ("open", "status: pending\nanswer: \n"),
        ] {
            write(
                &s.0.join(format!("demo/{id}.md")),
                &format!("id: {id}\nproject: demo\nkind: approval\nquestion: One more?\noptions: inspect|continue\noption_notes: look|one run\n{rest}"),
            );
        }
        for id in ["yes", "typed", "over"] {
            assert!(authorized(&s.0, id, ""), "{id}");
        }
        assert!(authorized(&s.0, "yes", "an-earlier-ask"));
        for (id, used) in [
            ("yes", "yes"),
            ("", ""),
            ("look", ""),
            ("judge", ""),
            ("stopped", ""),
            ("asks", ""),
            ("open", ""),
            ("gone", ""),
        ] {
            assert!(!authorized(&s.0, id, used), "{id} used by {used}");
        }
    }
}
