//! `agent-core proof <verb>`: how a bash runner proves and reports what its run did, over
//! [`fleet_store::proof`]. The runner keeps its watch text and its reasons in its own shell and hands them
//! in as arguments, so each verb is one stateless call.
//!
//! - `watch FILE...`: print the watch text (T0, a newline, one `FILE=mtime:size` line each)
//! - `changed WATCH`: exit 0 when a watched file changed since that watch text, 1 when not
//! - `verdict LOG RC WATCH`: print the verdict word; exit 1 on FAILED and STALLED
//!   (both also take the watch as two arguments, T0 and the rest, for agent-proof.sh)
//! - `report NAME VERDICT DETAIL [WHY...]`, `outcome NAME VERDICT WORDS [WHY...]`
//! - `runner-outcome VERDICT WORDS [WHY...]`: `outcome` for the runner this pass runs as
//!   (`$AGENTCTL_NAME`); nothing outside agentctl. For a tool also run by hand: under agentctl a pass
//!   that declares no outcome becomes STALLED
//! - `start-args NAME`
//! - `run CMD [ARG...]`: run CMD with stdin closed and its output held, then record the outcome of the runner
//!   AGENTCTL_NAME names from its exit (WORKED on 0, else FAILED with the output), and exit as CMD did. A
//!   deterministic runner whose program cannot declare an outcome itself puts it first in its COMMAND
//!   (recall-warm). Run by hand, with no AGENTCTL_NAME, it records nothing.

use super::usage;
use fleet_store::proof::{self, Env, Watch};
use std::io::Write;
use std::path::Path;

fn watch(t0: &str, pre: &str) -> Watch {
    Watch {
        t0: t0.to_string(),
        pre: pre.to_string(),
    }
}

/// A watch from the whole text `watch` printed, or from no watch at all ("").
fn watch_text(text: &str) -> Watch {
    let (t0, pre) = text.split_once('\n').unwrap_or((text, ""));
    watch(t0, pre)
}

fn verdict(log: &str, rc: &str, watch: Watch) -> i32 {
    let log = (!log.is_empty()).then(|| Path::new(log));
    let rc = if rc.is_empty() { "0" } else { rc };
    let (word, good) = watch.verdict(log, rc, proof::STALL_RE, &Env::from_env());
    println!("{word}");
    exit(good)
}

fn exit(ok: bool) -> i32 {
    if ok {
        0
    } else {
        1
    }
}

/// `proof run`: the command's exit, its outcome recorded under AGENTCTL_NAME when that is set.
fn run_cmd(env: &Env, cmd: &[String]) -> i32 {
    let line = cmd.join(" ");
    let (rc, out) = crate::joined(std::process::Command::new(&cmd[0]).args(&cmd[1..]));
    let name = fleet_base::env_set("AGENTCTL_NAME");
    if rc == 0 {
        if let Some(n) = &name {
            proof::outcome(env, n, "WORKED", &format!("{line} exited 0"), &[]);
        }
        return 0;
    }
    let out = if out.is_empty() {
        "no output".into()
    } else {
        out
    };
    eprintln!("proof run: {line} exit {rc}: {out}");
    if let Some(n) = &name {
        proof::outcome(env, n, "FAILED", &format!("{line} exit {rc}: {out}"), &[]);
    }
    rc
}

pub fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("proof: no verb");
    };
    let a: Vec<&str> = rest.iter().map(String::as_str).collect();
    let whys = |from: usize| rest.get(from..).unwrap_or_default().to_vec();
    let env = Env::from_env;
    match (verb.as_str(), a.as_slice()) {
        ("watch", files) => {
            print!("{}", Watch::new(files).text());
            0
        }
        ("changed", [t0, pre]) => exit(watch(t0, pre).changed()),
        ("changed", [text]) => exit(watch_text(text).changed()),
        ("verdict", [log, rc, t0, pre]) => verdict(log, rc, watch(t0, pre)),
        ("verdict", [log, rc, text]) => verdict(log, rc, watch_text(text)),
        ("report", [name, verdict, detail, ..]) => {
            proof::report(&env(), name, verdict, detail, &whys(3));
            0
        }
        ("outcome", [name, verdict, words, ..]) => {
            proof::outcome(&env(), name, verdict, words, &whys(3));
            0
        }
        ("runner-outcome", [verdict, words, ..]) => {
            if let Some(name) = fleet_base::env_set("AGENTCTL_NAME") {
                proof::outcome(&env(), &name, verdict, words, &whys(2));
            }
            0
        }
        ("start-args", [name]) => {
            let _ = std::io::stdout().write_all(&proof::start_args(&env(), name));
            0
        }
        ("run", [_, ..]) => run_cmd(&env(), rest),
        (v, _) => usage(&format!("proof: bad verb or arguments: {v}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(args: &[&str]) -> i32 {
        run(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error() {
        assert_eq!(code(&[]), fleet_base::EX_USAGE);
        assert_eq!(code(&["bogus"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["changed"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["report", "n", "WORKED"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["run"]), fleet_base::EX_USAGE);
    }

    #[test]
    fn verdict_exit_is_its_class() {
        assert_eq!(code(&["verdict", "", "2", "0", ""]), 1);
        assert_eq!(code(&["changed", "0", ""]), 1);
        assert_eq!(code(&["verdict", "", "2", ""]), 1);
        assert_eq!(code(&["changed", "0"]), 1);
    }
}
