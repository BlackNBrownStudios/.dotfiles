//! claude-acct's park verbs: park a session's claude with /exit and file its ledger, unpark one in
//! its pane, move one to another account (a park and an unpark back to back), cancel a stopped
//! session's unstarted CI runs, and answer a fresh folder's trust prompt. The ledger is
//! `agent_core::parked`'s type. The audit line is `agent_core::audit`'s; each shared bash lib (tmux,
//! wake pace) is called through `sys`, so it stays the one home of its logic.

pub mod ci;
pub mod flow;
pub mod sys;
pub mod text;
pub mod unpark;

use crate::acct::accounts::Ctx;

/// `claude-acct: <verb> <what>: <msg>` on stderr, and the exit code 1 of a refusal.
pub(crate) fn refuse(verb: &str, what: &str, msg: &str) -> i32 {
    eprintln!("claude-acct: {verb} {what}: {msg}");
    1
}

/// Run one park verb; its exit code.
pub fn main(c: &Ctx, verb: &str, args: &[String]) -> i32 {
    match verb {
        "park" | "move" => flow::park_flow(c, verb, args),
        "unpark" => unpark::cmd_unpark(c, args),
        "trust" => unpark::cmd_trust(c, args),
        _ => {
            let env = sys::Env::new(c);
            let root = env.wt_root.to_string_lossy().into_owned();
            ci::cmd_cancel_ci(&ci::Real(&env), &root, &env.parked, args)
        }
    }
}
