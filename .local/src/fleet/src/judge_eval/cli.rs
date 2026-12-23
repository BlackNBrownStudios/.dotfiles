//! judge-eval's native verbs and its `store` ops, what the bash entry calls (its `je_store`) until
//! the scoring verbs move. Not a user verb. Each op takes its lanes as words, the bash's `$want` or
//! `$AGENTS` split:
//! - `calls LANE...`: this machine's calls of the lanes as one JSON array (none -> `[]`).
//! - `calls-where LANE...`: `<holder>\t<lease>\t<lane> <lane>...` for each lease of the lanes another
//!   machine holds; a lease no machine is known to hold is said on stderr and reads here.
//! - `every-node LANE...`: those of the lanes no lease holds, space-separated.
//! - `shas LANE...`: `{lane: [the sha of each file its PROMPT names now]}`.
//!
//! What an op cannot answer whole fails it, by name: a conf only a shell can evaluate, a call log
//! that does not read, an answer that could not be written.
//!
//! The verbs: `prompts [lane|--all]` (prompts.rs) and `calls <lane>...`, what a run off a lease
//! holder or a peer reads of this machine's calls over ssh.

use super::{calls_json, calls_where_here, every_node, lane_shas, Confs, TOOL};
use fleet_base::call::{answer, front, Call};

/// `judge-eval store <op> ...`.
pub fn run(args: &[String]) -> i32 {
    front(TOOL, args, &[], dispatch)
}

fn dispatch(c: &Call) -> Result<i32, String> {
    c.refuse_unless(|_| false)?;
    let lanes = &c.words;
    match c.op.as_str() {
        "calls" => answer(calls_json(lanes)?)?,
        "calls-where" => {
            for (h, l, ls) in calls_where_here(&Confs::from_env(), lanes)? {
                answer(format!("{h}\t{l}\t{}", ls.join(" ")))?;
            }
        }
        "every-node" => answer(every_node(&Confs::from_env(), lanes)?.join(" "))?,
        "shas" => answer(lane_shas(&Confs::from_env(), lanes)?.to_json())?,
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

/// The `prompts` verb.
pub fn prompts(args: &[String]) -> i32 {
    super::prompts::run(args)
}

/// The `calls` verb: at least one lane.
pub fn calls(args: &[String]) -> i32 {
    if args.is_empty() {
        eprintln!("{TOOL}: usage: judge-eval calls <lane>...");
        return 2; // the bash verb's usage exit, which peers' callers already read
    }
    match calls_json(args).and_then(answer) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            1
        }
    }
}
