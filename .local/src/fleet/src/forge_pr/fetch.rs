//! `fetch` and `creds`: git over the network.

use super::{said, Sys};
use crate::ask::sys::Ran;
use agent_core::forge::remote::Hosts;
use agent_core::merge_proof::{fetch_lock, fetch_lock_wait, lost_ref_race};

/// repo_fetch: one `git fetch ARGS` in DIR, killed after SECS (0: no bound), in its turn on the
/// repo's fetch lock (agent-core merge_proof::fetch_lock, named from the git dir all its worktrees
/// share, so a fetch in one worktree waits on any other). A fetch that lost a ref-lock race ("cannot
/// lock ref ... but expected") runs once more, which reads the new value and fetches the rest: a
/// dispatch round runs several fetches at once and four lost the race twice (ar-4935). On a failure
/// it prints git's cause on stdout, its first `fatal:` or `error:` line (else its last line: a
/// refused key, a 401, a timeout), and exits 1. A fetch that works prints nothing and passes git's
/// warnings on as stderr. A turn not had in time is skipped with a note, and the fetch runs anyway:
/// a stalled fetch elsewhere never stalls a landing. It runs over the caller's credentials and asks
/// nobody for one: a Forgejo landing exports no GIT_TERMINAL_PROMPT, and git would ask on the
/// terminal for as long as nobody answers.
pub(super) fn fetch(sys: &Sys, dir: &str, secs: u64, args: &[&str]) -> Ran {
    let common = sys
        .git_out(
            dir,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
        )
        .unwrap_or_else(|| dir.to_string());
    let turn = fetch_lock(&common);
    let mut note = String::new();
    if turn.is_none() {
        let wait = fetch_lock_wait();
        note = format!("repo_fetch: no turn on the fetch lock of {common} in {wait}s, so {dir} fetches without one\n");
    }
    let secs_s = secs.to_string();
    let mut words: Vec<&str> = Vec::new();
    if secs > 0 {
        words.extend(["timeout", &secs_s]);
    }
    words.extend(["git", "-C", dir, "fetch", "-q"]);
    words.extend_from_slice(args);
    let no_prompt = [("GIT_TERMINAL_PROMPT".to_string(), "0".to_string())];
    let run = || sys.run_in(None, &words, None, &no_prompt);
    let mut r = run();
    if !r.ok() && lost_ref_race(&r.err) {
        r = run();
    }
    drop(turn);
    if r.ok() {
        return Ran {
            code: 0,
            out: String::new(),
            err: note + &r.err,
        };
    }
    let cause = if r.code == 124 {
        format!("timed out after {secs}s")
    } else {
        cause(&r.err)
    };
    Ran {
        err: note,
        ..said(1, format!("{cause}\n"))
    }
}

/// git's cause in ERR: its first `fatal:` or `error:` line, else its last line that is not empty.
fn cause(err: &str) -> String {
    let first = err
        .lines()
        .find(|l| l.starts_with("fatal:") || l.starts_with("error:"));
    let last = || err.lines().rev().find(|l| !l.trim().is_empty());
    first.or_else(last).unwrap_or("").to_string()
}

/// The variables a git child needs to reach this host's forges (crate::git_creds::host_env): GitHub
/// over https with gh's token when gh holds one here (hp-victus has none, and its ssh stays as it
/// was), each listed Forgejo host over the bot token. A headless caller has no ssh-agent key
/// loaded, and a fetch over git@github.com failed "Permission denied (publickey)" (ar-3218).
pub fn creds_env(sys: &Sys) -> Vec<(String, String)> {
    let gh = sys.run(&["gh", "auth", "token"]).ok();
    let hosts = Hosts::from_env();
    let listed: Vec<&str> = hosts.0.split_whitespace().collect();
    crate::git_creds::host_env(gh, &listed)
}

/// host_creds: WORDS run with [`creds_env`]; their output and exit.
pub(super) fn creds(sys: &Sys, words: &[&str]) -> Ran {
    let env = creds_env(sys);
    sys.run_in(None, words, None, &env)
}
