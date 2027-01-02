//! The one way a test builds a throwaway git repo: identity, no signing, and no `GIT_DIR` leaked in
//! from a pre-commit hook (left set, those aim git at the real repo). A crate's tests reach it
//! through agent-core's `fixtures` feature (project-map, below agent-core, takes `git_fixture` alone as a dev-dependency); fleet's through fleet-base's `fixtures`, which takes `git_fixture` alone.

use std::path::Path;
use std::process::Command;

/// `git -C dir args` set up for a fixture repo, not yet run, so a caller may add env (a commit date).
pub fn command(dir: impl AsRef<Path>, args: &[&str]) -> Command {
    let mut c = Command::new("git");
    for k in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(k);
    }
    c.env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .arg("-C")
        .arg(dir.as_ref())
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(args);
    c
}

/// Run `command`, panic with git's output when it fails, and return stdout without its newline.
pub fn run(c: &mut Command) -> String {
    let out = c.output().expect("git runs");
    assert!(out.status.success(), "{c:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// One git call in `dir`: its stdout, or a panic naming the call.
pub fn git(dir: impl AsRef<Path>, args: &[&str]) -> String {
    run(&mut command(dir, args))
}
