//! The asks verbs hub-core runs in agent-web's own process: the human's answer from a board, park,
//! unpark and the trace. Each returns the lines the verb would have said, Ok when it took, so a board
//! shows them; a write starts the store sync as the command does (`crate::store::sync_after`). The rows a
//! board reads are `list::rows`.

use super::sys::{Env, CONF};
use super::{answer, due, trace};

/// Run one verb with its lines kept: Ok(lines) on exit 0, Err(lines) else.
fn kept(
    env: &Env,
    verb: impl FnOnce(&Env, &mut dyn FnMut(String)) -> i32,
) -> Result<String, String> {
    let mut lines = Vec::new();
    let rc = verb(env, &mut |l| lines.push(l));
    let said = lines.join("\n");
    if rc == 0 {
        Ok(said)
    } else if said.is_empty() {
        Err(format!("agent-ask: exit {rc}"))
    } else {
        Err(said)
    }
}

fn env() -> Result<Env, String> {
    Env::load(CONF).map_err(|e| format!("agent-ask: {e}"))
}

/// A write, then the store sync it starts.
fn write(verb: impl FnOnce(&Env, &mut dyn FnMut(String)) -> i32) -> Result<String, String> {
    let r = kept(&env()?, verb);
    crate::store::sync_after(&agent_core::asks::root());
    r
}

/// The human's answer from a board: agent-web is one of the human's own units (agent-core
/// `caller::HUMAN_UNITS`), so it answers as the human, applying an option's setting first as
/// agent-web (`answer::setting`).
pub fn answer(id: &str, text: &str) -> Result<String, String> {
    let words = [text.to_string()];
    write(|env, say| match answer::setting(env, id, &words, true) {
        Ok(()) => answer::answer_to(env, "human", id, &words, say),
        Err(why) => {
            say(why);
            super::EX_MISSING
        }
    })
}

/// Park the pending ask `id` for its PARK_DAYS (`unpark`: bring it back now).
pub fn park(id: &str, unpark: bool) -> Result<String, String> {
    let words = [id.to_string()];
    write(|env, say| {
        if unpark {
            due::unpark_to(env, &words, say)
        } else {
            due::park_with(env, id, say)
        }
    })
}

/// The plans today's Decisions batch lists, a line each (`batch_plans::today`).
pub fn batch_plans() -> Result<Vec<String>, String> {
    Ok(super::batch_plans::today(&env()?))
}

/// The ask's trace as `agent-ask trace <id> --json` prints it.
pub fn trace_json(id: &str) -> Result<String, String> {
    let env = env()?;
    let mut lines = Vec::new();
    let (out, rc) = trace::trace_to(&env, &["--json".into(), id.into()], &mut |l| lines.push(l));
    if rc == 0 {
        Ok(out)
    } else {
        Err(lines.join("\n"))
    }
}
