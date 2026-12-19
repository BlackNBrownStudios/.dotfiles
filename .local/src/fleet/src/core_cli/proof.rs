//! `agent-core proof <verb>`: the verbs agent-proof.sh's functions wrap, over [`crate::proof`]. A
//! wrapper keeps its watch (T0 and the fingerprint) and its reasons in the runner's shell and hands
//! them in as arguments, so each verb is one stateless call.
//!
//! - `watch FILE...`: print the watch text (T0, a newline, one `FILE=mtime:size` line each)
//! - `changed T0 PRE`: exit 0 when a watched file changed, 1 when not
//! - `verdict LOG RC T0 PRE`: print the verdict word; exit 1 on FAILED and STALLED
//! - `reasons [WHY...]`: the reasons as one line, no newline
//! - `report NAME VERDICT DETAIL [WHY...]`, `outcome NAME VERDICT WORDS [WHY...]`
//! - `streak-carry NAME`, `hold-end NAME`, `unhold NAME WHY`, `start-args NAME`

use super::usage;
use crate::proof::{self, Env, Watch};
use std::io::Write;
use std::path::Path;

fn watch(t0: &str, pre: &str) -> Watch {
    Watch {
        t0: t0.to_string(),
        pre: pre.to_string(),
    }
}

fn exit(ok: bool) -> i32 {
    if ok {
        0
    } else {
        1
    }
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
        ("verdict", [log, rc, t0, pre]) => {
            let log = (!log.is_empty()).then(|| Path::new(log));
            let rc = if rc.is_empty() { "0" } else { rc };
            let (word, good) = watch(t0, pre).verdict(log, rc, proof::STALL_RE, &env());
            println!("{word}");
            exit(good)
        }
        ("reasons", _) => {
            print!("{}", proof::reasons(rest));
            0
        }
        ("report", [name, verdict, detail, ..]) => {
            proof::report(&env(), name, verdict, detail, &whys(3));
            0
        }
        ("outcome", [name, verdict, words, ..]) => {
            proof::outcome(&env(), name, verdict, words, &whys(3));
            0
        }
        ("streak-carry", [name]) => {
            proof::streak_carry(&env(), name);
            0
        }
        ("hold-end", [name]) => {
            proof::hold_end(&env(), name);
            0
        }
        ("unhold", [name, why]) => {
            proof::unhold(&env(), name, why);
            0
        }
        ("start-args", [name]) => {
            let _ = std::io::stdout().write_all(&proof::start_args(&env(), name));
            0
        }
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
        assert_eq!(code(&[]), super::super::EX_USAGE);
        assert_eq!(code(&["bogus"]), super::super::EX_USAGE);
        assert_eq!(code(&["changed", "0"]), super::super::EX_USAGE);
        assert_eq!(code(&["report", "n", "WORKED"]), super::super::EX_USAGE);
    }

    #[test]
    fn verdict_exit_is_its_class() {
        assert_eq!(code(&["verdict", "", "2", "0", ""]), 1);
        assert_eq!(code(&["changed", "0", ""]), 1);
    }
}
