//! `agent-core live <verb>` and `agent-core transcript SID`: the session reads live-sessions.sh and
//! claude-transcript.sh were (agent_core::live, agent_core::session).
//!
//! - `live rows`: `file TAB pid TAB session id` for each running Claude, in every account.
//!   `live files`: the files alone. `live ids`: the ids, sorted, once each. `live alive ID...`:
//!   exit 0 when one of them runs, 1 otherwise (and with no id).
//! - `transcript SID`: the session's transcript path in any account, or nothing.

use agent_core::{live, session};

use super::{print_lines, usage};

pub(super) fn live(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("live: no verb");
    };
    match (verb.as_str(), rest.is_empty()) {
        ("rows", true) => print_lines(
            live::rows()
                .iter()
                .map(|r| format!("{}\t{}\t{}", r.file.display(), r.pid, r.sid)),
        ),
        ("files", true) => print_lines(live::rows().iter().map(|r| r.file.display().to_string())),
        ("ids", true) => print_lines(live::ids(&live::rows())),
        ("alive", _) => {
            let want: Vec<&str> = rest.iter().map(String::as_str).collect();
            i32::from(!live::alive(&live::rows(), &want))
        }
        _ => usage(&format!("live {verb}: unknown verb or extra arguments")),
    }
}

/// `transcript SID`: its path, or nothing.
pub(super) fn transcript(args: &[String]) -> i32 {
    match args {
        [sid] => print_lines(session::transcript(sid).map(|t| t.display().to_string())),
        _ => usage("transcript SID: one session id"),
    }
}
