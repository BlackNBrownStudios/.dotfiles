//! `paused <id> <resource>`: the proof `agent-hold set --by human --pause-ask` takes for the human's
//! pause. Ask jNNGA6 was answered `pause`, but the hold's name (ar-8003-rewrites) was the session's, so
//! no words of the human's named it, `set --by human --quote` never passed, and the pause stood only on
//! 24h holds sessions set again in their own names, which lapse (ar-12182). An ask the human answered
//! pause stands for their word instead, bound to the hold by who may use it and how often:
//!
//! - the human answered it (directly or relayed: `answered_by: human`) with a pause answer, in the last day;
//! - from a session, only the one that asked it (`claude_session`, which the answer reopens) or relayed its
//!   answer (`relayed_by`); outside a session, only the human's own shell (agent-hold's ar-11252 rule);
//! - once: the first use stamps `paused: <resource>` on the ask, so no stale run replays a pause the human
//!   has since lifted.

use super::{exit_of, EX_BAD_CALL, EX_MISSING};
use crate::store::caller::Caller;
use crate::store::set::{self, locked, pair};
use agent_core::asks::{find, Ask};
use std::path::Path;

/// The answers that pause work.
const PAUSE_ANSWERS: &[&str] = &["pause", "hold", "stop"];

const USAGE: &str = "usage: agent-ask paused <id> <resource>";

/// How long after its answer a pause ask may be used: the same day `agent-hold set --until` allows,
/// since a session acts on a pause when its answer comes back.
const PAUSE_ASK_SECS: i64 = 86_400; // mechanism: agent-hold's HOLD_UNTIL_MAX_SECS

/// Why ask `id` cannot stand for the human's pause on `res` asked by `caller` at `now`, or None.
fn refusal(ask: &Ask, id: &str, res: &str, caller: &Caller, now: i64) -> Option<String> {
    let (answer, by) = (ask.get("answer"), ask.get("answered_by"));
    let at = fleet_base::clock::iso_epoch(ask.get("answered_at")).unwrap_or(0);
    let s = caller.session.as_str();
    let theirs = !s.is_empty() && (s == ask.get("claude_session") || s == ask.get("relayed_by"));
    let (k, was) = (&caller.kind, ask.get("paused"));
    let ok = (caller.in_session() && theirs) || (!caller.in_session() && caller.human());
    let why = if by != "human" || !PAUSE_ANSWERS.contains(&answer) {
        format!("is not answered pause, hold or stop by the human ({answer}, by {by})")
    } else if at < now - PAUSE_ASK_SECS {
        "was answered over a day ago (or has no answered_at); ask the human again".into()
    } else if !ok {
        format!("is not for a {k} caller {s:?}: only its asker, relayer or the human's shell")
    } else if !was.is_empty() {
        format!("already paused {was}; a lifted pause is not set again, so ask the human")
    } else {
        return None;
    };
    Some(format!("agent-ask paused: ask {id} {why} (wanted {res})"))
}

/// `paused <id> <resource>`: check ask `id` (refusal) and stamp `paused: <resource>` on it in one
/// locked rewrite, so two callers never both use it.
pub fn paused(root: &Path, args: &[String]) -> Result<String, (i32, String)> {
    let [id, res] = args else {
        return Err((EX_BAD_CALL, USAGE.into()));
    };
    let file = find(root, id).ok_or((EX_MISSING, format!("agent-ask paused: no ask '{id}'")))?;
    let (caller, now) = (Caller::load(), fleet_base::clock::now());
    let why = locked(&file, false, || {
        let ask = Ask::read(&file).unwrap_or_else(|| Ask::parse(""));
        let why = refusal(&ask, id, res, &caller, now);
        if why.is_none() {
            set::write(&file, &[pair("paused", res)])?;
        }
        Ok(why)
    })
    .map_err(|e| (exit_of(&e), format!("agent-ask paused: {id}: {e}")))?;
    why.map(|w| (EX_MISSING, w))
        .map_or(Ok(format!("paused {res} on ask {id}")), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn ask(answer: &str, by: &str, ago: i64, paused: &str) -> Ask {
        Ask::parse(&format!(
            "answer: {answer}\nanswered_by: {by}\nanswered_at: {}\nclaude_session: sid-1\nrelayed_by: sid-r\npaused: {paused}\n",
            fleet_base::clock::local_iso(NOW - ago)
        ))
    }

    fn caller(kind: &str, session: &str, claude: bool) -> Caller {
        Caller::parse(&format!(
            r#"{{"kind":"{kind}","session":"{session}","claude":{claude}}}"#
        ))
    }

    #[test]
    fn the_human_s_pause_answer_passes_for_its_asker_its_relayer_and_the_human_s_shell() {
        let a = ask("pause", "human", 3600, "");
        for c in [
            caller("session", "sid-1", true),
            caller("session", "sid-r", true),
            caller("human", "", false),
        ] {
            assert_eq!(refusal(&a, "x", "r", &c, NOW), None);
        }
        assert_eq!(
            refusal(
                &ask("stop", "human", 0, ""),
                "x",
                "r",
                &caller("human", "", false),
                NOW
            ),
            None
        );
    }

    #[test]
    fn another_answer_an_agent_s_an_old_one_a_used_one_or_another_caller_is_refused() {
        let me = caller("session", "sid-1", true);
        let refused = |a: &Ask, c: &Caller, says: &str| {
            let why = refusal(a, "x", "r", c, NOW).unwrap_or_default();
            assert!(why.contains(says), "{why:?} lacks {says:?}");
        };
        refused(&ask("continue", "human", 60, ""), &me, "not answered");
        refused(&ask("pause", "agent", 60, ""), &me, "not answered");
        refused(
            &ask("pause", "human", PAUSE_ASK_SECS + 60, ""),
            &me,
            "over a day ago",
        );
        refused(
            &ask("pause", "human", 60, "rewrites"),
            &me,
            "already paused rewrites",
        );
        refused(
            &ask("pause", "human", 60, ""),
            &caller("session", "sid-other", true),
            "not for a session caller",
        );
        refused(
            &ask("pause", "human", 60, ""),
            &caller("session", "", true),
            "not for a session caller",
        );
        refused(
            &ask("pause", "human", 60, ""),
            &caller("machine", "", false),
            "not for a machine caller",
        );
    }

    #[test]
    fn a_pause_answer_counts_for_exactly_a_day() {
        let me = caller("session", "sid-1", true);
        let at = |ago: i64| refusal(&ask("pause", "human", ago, ""), "x", "r", &me, NOW);
        assert_eq!(at(PAUSE_ASK_SECS), None);
        assert!(at(PAUSE_ASK_SECS + 1).is_some());
    }
}
