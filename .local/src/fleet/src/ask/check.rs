//! `agent-ask check <id> '<command>'` and the settle the due pass runs on each ask with a check: an
//! ask whose check passes on its host is answered as the judge (rule `check`), so the proof a step
//! is done stands in for the human's word. Left to the human: an approval, an audit, an ask the
//! judge marked human-only, one whose answer could take the human's work off the queue
//! (`human_floor`), and one whose answer would not release every queue item held on it.

use super::answer;
use super::due::Out;
use super::floor;
use super::heldwait::Wait;
use super::judge;
use super::sys::{fm_drop, fm_set, Env};
use super::{EX_BAD_CALL, EX_MISSING};
use crate::child::{self, Opt};
use agent_core::asks::Ask;
use fleet_base::clock;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

const USAGE: &str = "usage: agent-ask check <id> '<command>' (one quoted line, run with bash -c)";

thread_local! {
    /// One run of each `(host, command)` per process: a due pass over many asks with one check
    /// runs it once.
    static RAN: RefCell<HashMap<(String, String), bool>> = RefCell::new(HashMap::new());
}

/// Whether `cmd` exits 0 on `host` (`fleet-host-run` runs it here when it names this machine),
/// cut at AGENT_ASK_CHECK_TIMEOUT seconds, its output dropped.
pub(super) fn passes(env: &Env, host: &str, cmd: &str) -> bool {
    let key = (host.to_string(), cmd.to_string());
    if let Some(ok) = RAN.with(|r| r.borrow().get(&key).copied()) {
        return ok;
    }
    let secs = env.ctx.n("AGENT_ASK_CHECK_TIMEOUT", 10).to_string();
    let bin = crate::hosts::host_run();
    let ok = child::run(
        &[&bin, host, "timeout", &secs, "bash", "-c", cmd],
        &Opt::silent(),
    )
    .ok();
    RAN.with(|r| r.borrow_mut().insert(key, ok));
    ok
}

/// What a passing check answers: the recommendation of an ask with options, else a line saying it
/// is done (the gh check has always answered so). None when the answer would not release every
/// queue item held on the ask (its `ask:<id>=<options>` tag names others).
fn answer_of(env: &Env, a: &Ask) -> Option<String> {
    let rec = a.get("recommend");
    let ans = if !a.get("options").is_empty() && !rec.is_empty() {
        rec.to_string()
    } else {
        format!(
            "done: its check passed on {} at {} ({}). Rerun the step that needed it.",
            a.get("host"),
            clock::local_clock(env.now()),
            a.get("check")
        )
    };
    let id = a.get("id");
    let lc = format!("+{}+", ans.to_lowercase());
    let releases = env
        .queue()
        .holds
        .iter()
        .filter(|(_, ask, want)| ask == id && !want.is_empty())
        .all(|(_, _, want)| format!("+{}+", want.to_lowercase()).contains(&lc));
    releases.then_some(ans)
}

/// The floor the ask's words name, and with an answer the floor that answer meets
/// (floor.rs `human_floor`).
fn floor(env: &Env, a: &Ask, file: &Path, ans: Option<&str>) -> Option<String> {
    let text = format!("{} {}", a.get("question"), a.get("options"));
    floor::human_floor(env, &text, ans.map(|_| file), ans)
}

/// Answer the pending ask in `file` as the judge when its check passes on its host, a parked one
/// too, since what it waits on is done; whether it did. The answer delivers to every waiting
/// session and releases the queue items held on the ask. The verdict replaces the judge's whole
/// cell, so an override of this answer counts against no type. `keep_err`: what the answer says
/// is shown.
pub fn settle(env: &Env, file: &Path, keep_err: bool) -> bool {
    let a = env.ask(file);
    let (cmd, host) = (a.get("check"), a.get("host"));
    if a.get("status") != "pending" || cmd.is_empty() || host.is_empty() {
        return false;
    }
    if a.get("kind") == "approval"
        || !a.get("audit_of").is_empty()
        || a.get("judge_human_only") == "true"
    {
        return false;
    }
    let Some(ans) = answer_of(env, &a) else {
        return false;
    };
    if !passes(env, host, cmd) || floor(env, &a, file, Some(&ans)).is_some() {
        return false;
    }
    let fields = env.ctx.s("VERDICT_FIELDS");
    fm_drop(file, &fields.split_whitespace().collect::<Vec<_>>());
    let reason = format!(
        "its check passed on {host} at {}: {cmd}",
        clock::local_clock(env.now())
    );
    judge::record(
        env,
        file,
        &format!("answer:{ans}"),
        "check",
        &reason,
        "",
        &[],
    );
    answer::answer(env, "judge", a.get("id"), &[ans], !keep_err) == 0
}

/// Why the pending ask in `file` may not take `cmd` as its check, or None. With options a command
/// that passes already is refused, as `post` refuses one: the pick is not the asker's.
fn refusal(env: &Env, a: &Ask, file: &Path, cmd: &str) -> Option<String> {
    let id = a.get("id");
    if a.get("kind") == "approval" || !a.get("audit_of").is_empty() {
        return Some(format!("agent-ask check: {id} is an approval or an audit, the human's own review; a check settles a question or gate"));
    }
    if let Some(floor) = floor(env, a, file, None) {
        return Some(format!(
            "agent-ask check: {id} {floor}, so only the human answers it"
        ));
    }
    let wait = Wait {
        kind: a.get("kind"),
        options: a.get("options"),
        question: a.get("question"),
        context: a.get("context"),
        blocker: a.get("blocker"),
        check: cmd,
    };
    if let Some(why) = wait.refusal("check") {
        return Some(why);
    }
    let host = env.ctx.s("FLEET_HOST");
    (!a.get("options").is_empty() && passes(env, host, cmd)).then(|| {
        format!("agent-ask check: {id} has options and its check passes on {host} already ({cmd}), so the pick stays the human's and the ask stays pending; agent-ask recommend {id} <option> '<the fact>' sets yours")
    })
}

/// `agent-ask check <id> '<command>'`: give a pending ask the command that proves what it asks for
/// is done, run on this machine, and settle it at once when it passes; assume-due runs it each pass
/// after. The asker that finds the act done gives the proof, not a claim (`recommend` records a
/// claim, which leaves an ask the judge sent to the human waiting on them). `refusal` says which checks
/// an ask may not take.
pub fn check(env: &Env, words: &[String]) -> Out {
    let bad = |m: &str, rc: i32| {
        eprintln!("{m}");
        (String::new(), rc)
    };
    let [id, cmd] = words else {
        return bad(USAGE, EX_BAD_CALL);
    };
    if id.is_empty() || cmd.is_empty() || cmd.contains('\n') {
        return bad(USAGE, EX_BAD_CALL);
    }
    let Some(f) = env.find(id) else {
        return bad(&format!("agent-ask: no ask '{id}'"), EX_MISSING);
    };
    let a = env.ask(&f);
    let status = a.get("status");
    if status != "pending" {
        return bad(
            &format!("agent-ask check: {id} is {status}; only a pending ask takes a check"),
            EX_MISSING,
        );
    }
    if let Some(why) = refusal(env, &a, &f, cmd) {
        return bad(&why, EX_BAD_CALL);
    }
    let host = env.ctx.s("FLEET_HOST");
    fm_set(&f, &[("check", cmd), ("host", host)]);
    env.changed();
    if settle(env, &f, true) {
        return (String::new(), 0);
    }
    if env.ask(&f).get("status") == "pending" {
        eprintln!("agent-ask check: {id} keeps its check ({cmd}); it does not settle it now, so assume-due runs it each pass and answers once it passes");
    }
    (String::new(), 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{calls::Script, write, Scratch};

    #[test]
    fn a_passing_check_answers_a_question_and_leaves_the_humans_own_asks_to_them() {
        let s = Scratch::new("check-settle");
        let env = Env::for_test(s.0.join("asks"), &[("AGENT_ASK_QUEUE_CMD", "aq")]);
        let sh = Script::new();
        sh.ok("aq ask-holds", "")
            .ok("aq human-work", "")
            .ok("bash -c proof-of-check-settle", "");
        let settled = |id: &str, more: &str| {
            let f = s.0.join(format!("asks/demo/{id}.md"));
            write(
                &f,
                &format!("id: {id}\nproject: demo\nstatus: pending\nquestion: is it done?\nhost: here\ncheck: proof-of-check-settle\n{more}"),
            );
            let took = settle(&env, &f, true);
            let a = env.ask(&f);
            (
                took,
                a.get("status").to_string(),
                a.get("answered_by").to_string(),
            )
        };
        let left = (false, "pending".to_string(), String::new());
        assert_eq!(settled("K1", "kind: approval\n"), left);
        assert_eq!(settled("K2", "audit_of: J1\n"), left);
        assert_eq!(settled("K3", "judge_human_only: true\n"), left);
        assert_eq!(
            settled("K4", "kind: question\n"),
            (true, "answered".into(), "judge".into())
        );
    }
}
