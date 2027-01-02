//! Run reservations and the one extra attempt the human may authorize after a stage's limit.

use super::{key_text, stage, stage_route, stuck};
use crate::queue::asktool::Post;
use agent_core::factory::Factory;
use fleet_base::json::Value;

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
    let decision = crate::ask::cli::human_decision(&agent_core::asks::root(), &id);
    if authorized(&id, &key_text(root, &used_key), &decision) {
        let n = count.checked_add(1).ok_or_else(|| why.clone())?;
        stage::record(slug, &[&format!("{used_key}={id}")])?;
        return Ok(n);
    }
    let id = post(slug, root, target, count, &why)?;
    stage::record(slug, &[&format!("ask={id}"), &format!("{ask_key}={id}")])?;
    if stuck::park_on_ask(slug, &why, &["running", "review", "queued", "waiting"]).is_none() {
        return Err(format!("{why}; ask {id} filed but could not park {slug}"));
    }
    Err(format!("{why}; waits on ask {id}"))
}

fn authorized(id: &str, used: &str, decision: &str) -> bool {
    !id.is_empty() && id != used && decision.split_whitespace().next() == Some("continue")
}

fn post(slug: &str, root: &Value, target: &str, count: u32, why: &str) -> Result<String, String> {
    stuck::ask_post(&Post {
        kind: "approval",
        project: &stuck::board_of(&key_text(root, "project")),
        profile: &key_text(root, "profile"),
        task: slug,
        blocker: &format!("factory/{slug}:{target}:{count}"),
        options: "inspect=inspect the attempts before continuing|continue=allow exactly one further run of this stage",
        recommend: "inspect",
        human_yes: true, // authorized() reads no one else's; a judge's inspect would post again each pass
        why: "the configured attempts have been spent; inspect the recorded results before authorizing more work",
        context: &format!("Queue item {slug}, factory stage {target}: {why}"),
        question: "A factory stage reached its run limit. Inspect the attempts or authorize one more?",
        ..stuck::posting("dispatch-stage-limit")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_an_unused_human_continue_answer_permits_one_extra_run() {
        assert!(authorized("ask-1", "", "continue"));
        assert!(!authorized("ask-1", "ask-1", "continue"));
        assert!(!authorized("", "", "continue"));
        assert!(!authorized("ask-1", "", "inspect"));
    }
}
