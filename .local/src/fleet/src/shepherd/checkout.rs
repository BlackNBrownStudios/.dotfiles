//! `fleet-shepherd post-checkout <old> <new> <flag>`: git's post-checkout hook, which records who
//! moved a deployed checkout off its default branch. `.githooks/post-checkout` is a link to this
//! binary, which reads the hook name from argv[0] (bin/fleet-shepherd.rs); a host with no binary
//! (the work Mac) has a dangling link, which git and the global dispatcher skip as not executable.
//!
//! Stow links $HOME at this tree, so a checkout here changes what every session runs. The reflog
//! says when and to what, never who: on 2026-11-06 finding the actor took a search through subagent
//! transcripts. checkout-guard.py stops a Claude session's Bash call; this names everything else,
//! for the CHECKOUT row in fleet-sessions (sessions/rows.rs reads [`MOVES`]). ~/.dotfiles-private
//! has its own hooks path, so a move there gets the same row with no actor.
//!
//! Worktrees share the hooks path; they leave at the toplevel test, the only cost they pay. Git runs
//! a hook at the toplevel, so the working directory is it.

use agent_core::forge::remote::git;
use agent_core::merge_proof::{env_branch, env_remote, merge_proof_branch};
use agent_core::{caller, files, paths, store};

/// The moves record in the shepherd ledger dir: `at \t checkout \t head \t actor`, one line a move.
pub const MOVES: &str = "checkout-moves.tsv";

/// How many processes up from git the actor's chain names.
const CHAIN_HOPS: usize = 5; // mechanism: the record's shape, git and the few shells above it, as the bash hook read

/// The hook: git's args are the old HEAD, the new HEAD and 1 for a branch checkout (0 for a file
/// checkout, which moves nothing). Always exit 0: a record that cannot be written never fails the
/// checkout.
pub fn post_checkout(args: &[String]) -> i32 {
    if args.get(2).map(String::as_str) != Some("1") {
        return 0;
    }
    let Ok(top) = std::env::current_dir() else {
        return 0;
    };
    let deployed = paths::env_path("DOTFILES")
        .unwrap_or_else(|| agent_core::session::home().join(".dotfiles"));
    if !fleet_base::same_file(&top, &deployed) {
        return 0;
    }
    let dir = top.to_string_lossy();
    let default =
        merge_proof_branch(&dir, &env_remote(), &env_branch()).unwrap_or_else(|| "main".into());
    if git(&dir, &["symbolic-ref", "-q", "--short", "HEAD"]).as_deref() == Some(default.as_str()) {
        return 0;
    }
    let head = git(&dir, &["rev-parse", "HEAD"]).unwrap_or_default();
    let chain = caller::comm_chain(std::os::unix::process::parent_id(), CHAIN_HOPS);
    let line = format!(
        "{}\t{dir}\t{head}\t{}\n",
        super::sys::now(),
        actor(&|k| std::env::var(k).ok(), &chain)
    );
    let ledger = store::env_dir("FLEET_SHEPHERD_DIR", "shepherd");
    let wrote =
        std::fs::create_dir_all(&ledger).and_then(|()| files::append(&ledger.join(MOVES), line));
    if let Err(e) = wrote {
        eprintln!(
            "post-checkout: cannot record the move in {}: {e}",
            ledger.display()
        );
    }
    eprintln!(
        "post-checkout: {dir} is off {default}: every stowed script now runs this commit. Go back with: git -C {dir} switch {default}"
    );
    0
}

/// Who moved it: the session (its id's first 8), queue item and tmux pane that are set, then the
/// process chain from git up, `<-`-joined.
fn actor(env: &dyn Fn(&str) -> Option<String>, chain: &[String]) -> String {
    let set = |k: &str| env(k).filter(|v| !v.is_empty());
    let mut out = String::new();
    if let Some(sid) = set("CLAUDE_CODE_SESSION_ID") {
        out += &format!("session {} ", sid.chars().take(8).collect::<String>());
    }
    if let Some(item) = set("AGENT_QUEUE_ITEM") {
        out += &format!("item {item} ");
    }
    if let Some(pane) = set("TMUX_PANE") {
        out += &format!("pane {pane} ");
    }
    out + &chain.join("<-")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(c: &[&str]) -> Vec<String> {
        c.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn actor_names_what_is_set_then_the_chain() {
        let env = |k: &str| match k {
            "CLAUDE_CODE_SESSION_ID" => Some("abcdef0123".to_string()),
            "AGENT_QUEUE_ITEM" => Some("some-item".to_string()),
            "TMUX_PANE" => Some(String::new()),
            _ => None,
        };
        assert_eq!(
            actor(&env, &chain(&["git", "zsh"])),
            "session abcdef01 item some-item git<-zsh"
        );
        assert_eq!(actor(&|_| None, &chain(&["git"])), "git");
        assert_eq!(actor(&|_| None, &[]), "");
    }

    #[test]
    fn a_file_checkout_records_nothing() {
        assert_eq!(post_checkout(&chain(&["a", "b", "0"])), 0);
        assert_eq!(post_checkout(&[]), 0);
    }
}
