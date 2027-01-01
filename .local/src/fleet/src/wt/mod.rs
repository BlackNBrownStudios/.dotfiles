//! `wt`'s repo plumbing, ported from `.local/src/tmux/lib/worktree-repo.sh` (P7a, ar-12269): the
//! trunk and base refs, the branch a cut starts on, the dirty and husk checks, submodules, the editor
//! and pid checks ([`repo`]), and whether a tree's work has landed ([`merged`]); and from
//! `worktree-state.sh` (P7b, ar-12270) a tree's tmux state and why it holds work, is occupied or may be
//! reaped ([`state`]), with the queue's claim on it ([`claim`]); and from `worktree-rows.sh` (P7c, ar-12271) the picker's
//! rows ([`rows`]), slots and locks ([`slots`]), recycling a tree ([`recycle`]) and reaching a
//! session ([`pane`]); and from `worktree-new.sh` (P7d, ar-12272) `wt new` itself ([`new`]); and from
//! `worktree.sh` and its last parts (P8, ar-11692) reap and revive ([`reap`]), archive bundles
//! ([`archive`]), done and gc ([`done`]) and the `wt` binary's verbs and picker ([`cli`]); and from
//! `worktree-create.sh` and `worktree-remove.sh` (ar-12995) Claude's worktree hooks ([`hook`]). The bats
//! reach the plumbing as `agent-core wt <verb>` ([`crate::core_cli`]'s `wt` group).

pub mod archive;
pub mod claim;
pub mod cli;
pub mod clone;
pub mod done;
pub mod hook;
pub mod merged;
pub mod new;
pub mod orphans;
pub mod pane;
pub mod reap;
pub mod recycle;
pub mod repo;
pub mod rows;
pub mod slots;
pub mod state;

use std::io::Write;
use std::process::{Command, Stdio};

/// One git call in `dir`: its stdout without the trailing newline, None when it fails.
pub(crate) fn git(dir: &str, args: &[&str]) -> Option<String> {
    agent_core::forge::remote::git(dir, args)
}

/// One git call in `dir` whose answer is its exit status alone.
pub(crate) fn git_ok(dir: &str, args: &[&str]) -> bool {
    crate::ancestry::git_ok_env(dir, args, &[])
}

/// One git call in `dir` with `input` on stdin and `env` set: its stdout (newlines kept), None
/// when it fails or does not start.
pub(crate) fn git_fed(
    dir: &str,
    args: &[&str],
    input: &str,
    env: &[(&str, &str)],
) -> Option<String> {
    let mut c = Command::new("git");
    c.arg("-C").arg(dir).args(args).envs(env.iter().copied());
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = fleet_base::spawn(&mut c).ok()?;
    let mut stdin = child.stdin.take()?;
    let text = input.to_string();
    // A writer thread, so a walk that prints more than the pipe holds never deadlocks on its input.
    let feed = std::thread::spawn(move || {
        let _ = stdin.write_all(text.as_bytes());
    });
    let out = child.wait_with_output().ok()?;
    let _ = feed.join();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
pub(crate) mod fixture {
    //! Throwaway repos for the unit tests: a bare origin and a clone that pushed one commit.
    use std::path::{Path, PathBuf};
    use std::process::Command;

    pub use fleet_base::test_util::Scratch;

    pub fn run(dir: &Path, args: &[&str]) -> String {
        let mut c = Command::new("git");
        c.arg("-C").arg(dir).args(args);
        for k in ["GIT_AUTHOR", "GIT_COMMITTER"] {
            c.env(format!("{k}_NAME"), "t")
                .env(format!("{k}_EMAIL"), "t@example.com");
        }
        let out = fleet_base::output(&mut c).unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim_end().to_string()
    }

    /// `<tmp>/origin.git` and `<tmp>/main`, a clone with one commit pushed to origin/main.
    pub fn repo(tmp: &Path) -> PathBuf {
        let origin = tmp.join("origin.git");
        let main = tmp.join("main");
        run(
            tmp,
            &[
                "init",
                "--quiet",
                "--bare",
                "-b",
                "main",
                origin.to_str().unwrap(),
            ],
        );
        run(
            tmp,
            &["init", "--quiet", "-b", "main", main.to_str().unwrap()],
        );
        run(
            &main,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        run(&main, &["commit", "--quiet", "--allow-empty", "-m", "seed"]);
        run(&main, &["push", "--quiet", "-u", "origin", "main"]);
        main
    }
}
