//! `agent-core merge-proof <verb>`: a repo's default branch as the fleet reads it offline, and the
//! proof that a ticket shipped, over [`agent_core::merge_proof`] (the rules and their test table). It
//! replaced agent-merge-proof.sh.
//!
//! - `ref REPO`: `<remote>/<branch>`, e.g. `origin/main`; `branch REPO`: the branch part of it.
//!   Exit 1 and no output when nothing resolves.
//! - `check REPO REF BRANCH [EVIDENCE]`: is the ticket's work on the branch? The proof on stdout with
//!   exit 0; `no evidence` on stdout with exit 1 (retryable); a refusal on stderr with exit 2.
//! - `readback LABEL RC OUTPUT`: does the caller's own read of the ticket (its exit code and stdout)
//!   confirm the write? The confirmation on stdout with exit 0; why not on stderr with exit 2.
//!
//! `MERGE_PROOF_REMOTE` names the remote (origin when empty), `MERGE_PROOF_BRANCH` overrides the
//! branch of `ref` and `branch`. Answers print with no newline.

use super::usage;
use agent_core::merge_proof::{
    env_branch, env_remote, merge_proof, merge_proof_branch, merge_proof_ref, readback, Proof,
};

fn say(answer: Option<String>) -> i32 {
    match answer {
        Some(a) => {
            print!("{a}");
            0
        }
        None => 1,
    }
}

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let (remote, branch) = (env_remote(), env_branch());
    match a.as_slice() {
        ["ref", repo] => say(merge_proof_ref(repo, &remote, &branch)),
        ["branch", repo] => say(merge_proof_branch(repo, &remote, &branch)),
        ["check", repo, ticket, on] => check(repo, &remote, ticket, on, ""),
        ["check", repo, ticket, on, evidence] => check(repo, &remote, ticket, on, evidence),
        ["readback", label, rc, out] => match readback(label, rc.parse().unwrap_or(1), out) {
            Ok(said) => say(Some(said)),
            Err(why) => {
                eprintln!("{why}");
                2
            }
        },
        _ => usage("merge-proof: ref REPO, branch REPO, check REPO REF BRANCH [EVIDENCE] or readback LABEL RC OUTPUT"),
    }
}

fn check(repo: &str, remote: &str, ticket: &str, on: &str, evidence: &str) -> i32 {
    match merge_proof(repo, remote, ticket, on, evidence) {
        Proof::Proved(p) => say(Some(p)),
        Proof::NoEvidence(p) => {
            print!("{p}");
            1
        }
        Proof::Refused(why) => {
            eprintln!("{why}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::run;

    fn code(args: &[&str]) -> i32 {
        run(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_path_with_no_repo_has_no_answer_and_a_bad_call_is_usage() {
        assert_eq!(code(&["ref", "/nonexistent/repo"]), 1);
        assert_eq!(code(&["branch", "/nonexistent/repo"]), 1);
        assert_eq!(code(&["ref"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["tip", "."]), fleet_base::EX_USAGE);
        assert_eq!(code(&["check", "."]), fleet_base::EX_USAGE);
    }

    #[test]
    fn a_check_refuses_with_two_and_a_readback_confirms_only_done() {
        assert_eq!(code(&["check", "/nonexistent/repo", "T-1", "main"]), 2);
        assert_eq!(code(&["readback", "T-1", "0", "open"]), 2);
        assert_eq!(code(&["readback", "T-1", "1", "done"]), 2);
        assert_eq!(code(&["readback", "T-1", "0", "done"]), 0);
    }
}
