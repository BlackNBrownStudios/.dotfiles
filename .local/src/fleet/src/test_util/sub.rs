//! A superproject with one submodule, once the bats `sub_fixture`: `sub` pinned at C1 on branch `pr` (checked out, detached
//! at C1), and `main` one commit past `pre` that pins it at C2, the submodule's remote already holding C2. A gate under
//! test reads it through a [`Script`] whose dir is the superproject and whose git variables keep the user's config out.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::calls::Script;
use super::Scratch;

/// The variables every git here runs with: no user or system config, local file:// submodules allowed (refused by
/// default since git 2.38.1), a fixed author.
const ENV: &[(&str, &str)] = &[
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_CONFIG_COUNT", "1"),
    ("GIT_CONFIG_KEY_0", "protocol.file.allow"),
    ("GIT_CONFIG_VALUE_0", "always"),
    ("GIT_AUTHOR_NAME", "t"),
    ("GIT_AUTHOR_EMAIL", "t@example.com"),
    ("GIT_COMMITTER_NAME", "t"),
    ("GIT_COMMITTER_EMAIL", "t@example.com"),
];

pub(crate) struct Sub {
    pub s: Scratch,
    /// The superproject.
    pub top: PathBuf,
    /// A clone of the submodule's remote, to commit past C2 in.
    pub work: PathBuf,
    pub c1: String,
    pub c2: String,
    /// `pr`'s commit before it pins C2: the old rev a merge of main follows from.
    pub pre: String,
}

/// `git -C DIR ARGS`, which must exit 0; its stdout, trimmed.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(dir).args(args).envs(ENV.iter().copied());
    let o = crate::output(&mut cmd).unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

impl Sub {
    pub(crate) fn new(name: &str) -> Sub {
        let s = Scratch::new(name);
        let (bare, work, top) = (s.0.join("sub.git"), s.0.join("subwork"), s.0.join("super"));
        let d = |p: &Path| p.display().to_string();
        git(&s.0, &["init", "-q", "--bare", "-b", "main", &d(&bare)]);
        git(&s.0, &["clone", "-q", &d(&bare), &d(&work)]);
        std::fs::write(work.join("a.txt"), "one\n").unwrap();
        git(&work, &["add", "a.txt"]);
        let commit = |m: &str| {
            git(&work, &["commit", "-q", "--allow-empty", "-m", m]);
            git(&work, &["push", "-q", "origin", "main"]);
            git(&work, &["rev-parse", "HEAD"])
        };
        let c1 = commit("c1");
        git(&s.0, &["init", "-q", "-b", "main", &d(&top)]);
        git(&top, &["submodule", "add", "-q", &d(&bare), "sub"]);
        // Detached, as `git submodule update --init` (wt new) leaves every agent worktree's checkout.
        git(&top.join("sub"), &["checkout", "-q", "--detach"]);
        git(&top, &["commit", "-q", "-m", "sub at c1"]);
        let c2 = commit("c2");
        git(&top, &["checkout", "-q", "-b", "pr"]);
        git(&top, &["commit", "-q", "--allow-empty", "-m", "pr work"]);
        let pre = git(&top, &["rev-parse", "HEAD"]);
        git(
            &top,
            &["update-index", "--cacheinfo", &format!("160000,{c2},sub")],
        );
        git(&top, &["commit", "-q", "-m", "sub at c2"]);
        git(&top, &["branch", "-q", "-f", "main", "HEAD"]);
        git(&top, &["reset", "-q", "--hard", &pre]);
        assert_eq!(git(&top.join("sub"), &["rev-parse", "HEAD"]), c1);
        Sub {
            s,
            top,
            work,
            c1,
            c2,
            pre,
        }
    }

    /// `git -C <the superproject>/AT ARGS`.
    pub(crate) fn at(&self, at: &str, args: &[&str]) -> String {
        git(&self.top.join(at), args)
    }

    /// The submodule checkout's HEAD.
    pub(crate) fn sub_head(&self) -> String {
        self.at("sub", &["rev-parse", "HEAD"])
    }

    /// A script whose git and agent-core forge calls (in process) run for real in the superproject's AT with these git variables.
    pub(crate) fn script(&self, at: &str) -> Script {
        let c = Script::new();
        ENV.iter().for_each(|(k, v)| {
            c.env(k, v);
        });
        c.dir(&self.top.join(at))
            .real("git ")
            .real("agent-core forge ");
        c
    }
}
