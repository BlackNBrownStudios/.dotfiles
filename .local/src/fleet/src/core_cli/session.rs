//! `agent-core live <verb>` and `agent-core transcript ...`: the session reads live-sessions.sh and
//! claude-transcript.sh were (agent_core::live, agent_core::session), and a transcript's PR claims.
//!
//! - `live rows`: `file TAB pid TAB session id` for each running Claude, in every account.
//!   `live files`: the files alone. `live ids`: the ids, sorted, once each. `live alive ID...`:
//!   exit 0 when one of them runs, 1 otherwise (and with no id). Every verb exits 2, saying why on
//!   stderr, when the registry cannot be listed: the running sessions are then unknown, never none.
//! - `transcript SID`: the session's transcript path in any account, or nothing.
//! - `transcript prs FILE`: `{"prs":[{repo, number}...]}`, the PRs the Claude session FILE and its subagents
//!   opened or merged (agent_core::transcript::prs); exit 1, saying which file on stderr, when one cannot
//!   be read.
use agent_core::transcript::prs;
use agent_core::{live, session};

use super::{print_lines, usage};

pub(super) fn live(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("live: no verb");
    };
    let read = || {
        live::rows().map_err(|e| {
            eprintln!("agent-core: live {verb}: the session registry cannot be listed: {e}");
            UNREADABLE
        })
    };
    let run = || -> Result<i32, i32> {
        Ok(match (verb.as_str(), rest.is_empty()) {
            ("rows", true) => print_lines(
                read()?
                    .iter()
                    .map(|r| format!("{}\t{}\t{}", r.file.display(), r.pid, r.sid)),
            ),
            ("files", true) => print_lines(read()?.iter().map(|r| r.file.display().to_string())),
            ("ids", true) => print_lines(live::ids(&read()?)),
            ("alive", _) => {
                let want: Vec<&str> = rest.iter().map(String::as_str).collect();
                i32::from(!live::alive(&read()?, &want))
            }
            _ => usage(&format!("live {verb}: unknown verb or extra arguments")),
        })
    };
    run().unwrap_or_else(|code| code)
}

/// The exit of a `live` verb whose registry read failed: 1 is taken by `alive`'s "none runs".
const UNREADABLE: i32 = 2; // mechanism: an exit code the shell callers match

/// `transcript SID`: its path, or nothing.
pub(super) fn transcript(args: &[String]) -> i32 {
    match args {
        [verb, file] if verb == "prs" => match prs::session_prs(std::path::Path::new(file)) {
            Ok(claims) => print_lines([prs::prs_json(&claims)]),
            Err(e) => {
                eprintln!("agent-core transcript prs: {e}");
                1
            }
        },
        [sid] => print_lines(session::transcript(sid).map(|t| t.display().to_string())),
        _ => usage("transcript SID: one session id, or transcript prs FILE"),
    }
}
