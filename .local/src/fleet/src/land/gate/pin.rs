//! A PR whose submodule pin does not contain its base's pin stops before the checks, since merged it would take back the
//! submodule commits the base landed. Why: #4432, a stale branch, put .local/src/muxpoon back from b335dfa to 40c0d50
//! and undid #4381 unseen (ar-8166). gate-guard skips gitlinks and the submodule follow reads pins only after a merge, so
//! nothing else reads this. In agent-land's own clone the submodule a moved pin names is initialised first; a checkout
//! of someone's own is never changed. A pin the checkout cannot compare, or a diff it cannot read, stops too, so an
//! unread pin never passes. It runs before the checks and again on the head that merges, since a catch-up can move it. To
//! undo submodule work on purpose, revert it inside the submodule and pin that commit, a forward move.

use std::path::Path;
use std::process::Command;

use super::ctx::{cut, git, git_ok, run, word, Ctx};
use super::{fail, Gate};

/// The mode git gives a submodule's pin.
const GITLINK: &str = "160000"; // mechanism: git's gitlink mode

/// How long a clone may spend reading one submodule, in seconds.
const INIT_SECS: &str = "600"; // measured: 1.3 s, the slowest of 15 blobless clones of the three .dotfiles submodules (2026-12-21); a hang guard

/// How the head's pin stands to the base's, when it does not contain it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Pin {
    /// An ancestor of the base's pin.
    Back,
    /// Neither contains the other.
    Apart,
    /// No checkout of the submodule, or none that init could make, or a pin missing from it after a fetch.
    Unread,
}

struct Moved {
    how: Pin,
    head: String,
    base: String,
    path: String,
}

// gate: al-pin-gate
pub fn gate(c: &Ctx) -> Gate {
    let (onto, base) = (c.onto(), &c.base);
    let moved = back(c, &onto).or_else(|e| {
        fail(
            "pin",
            format!("{e}. Nothing merged: git fetch {}, then re-run", c.remote),
        )
    })?;
    if moved.is_empty() {
        return Ok(());
    }
    let why: String = moved.iter().map(|m| said(m, &onto)).collect();
    // gate: al-pin-gate
    fail("pin", format!("{why}merged, the PR would undo submodule work {base} landed. Nothing merged: pin each one at or past {base}'s commit (git -C <path> checkout <commit>; git add <path>), push and re-run; to undo submodule work on purpose, revert it inside the submodule and pin that commit"))
}

fn said(m: &Moved, onto: &str) -> String {
    let (path, h, b) = (&m.path, cut(&m.head), cut(&m.base));
    match m.how {
        Pin::Back => format!("{path} pins {h}, an ancestor of {onto}'s {b}; "),
        Pin::Apart => format!("{path} pins {h}, which does not contain {onto}'s {b}; "),
        Pin::Unread => format!("{path} pins {h} where {onto} pins {b}, and its checkout cannot compare them (git submodule update --init -- {path}); "),
    }
}

/// Each submodule pin HEAD changes in its own diff (from its merge base with ONTO, so a branch merely behind changes
/// none) whose commit does not contain ONTO's pin at that path. A pin equal to the base's, or descended from it, is no
/// row; nor is a path the base pins no submodule at. Err when HEAD's own diff cannot be read.
fn back(c: &Ctx, onto: &str) -> Result<Vec<Moved>, String> {
    if !git_ok(&["merge-base", onto, "HEAD"]) {
        return Err(format!(
            "no merge base of {onto} and HEAD, so the pins HEAD moves cannot be read"
        ));
    }
    let range = format!("{onto}...HEAD");
    let raw = git(&["diff", "--raw", "-z", "--no-abbrev", "--no-renames", &range])?;
    let (mut out, mut top) = (Vec::new(), String::new());
    // The diff and ls-tree --full-tree name paths from the toplevel wherever they run.
    for (head, path) in pins(&raw) {
        let tree = git(&["ls-tree", "--full-tree", onto, "--", &path]).unwrap_or_default();
        let f = |n| word(&tree, n);
        let base = if f(0) == GITLINK { f(2) } else { "" };
        if base.is_empty() || base == head {
            continue;
        }
        if top.is_empty() {
            top = git(&["rev-parse", "--show-toplevel"])
                .map_err(|_| format!("no toplevel to find {path} in"))?;
        }
        if let Some(how) = compare(c, &top, &path, &head, base) {
            let base = base.to_string();
            out.push(Moved {
                how,
                head,
                base,
                path,
            });
        }
    }
    Ok(out)
}

/// Each (pin, path) RAW, a `git diff --raw -z`, puts at its new side.
fn pins(raw: &str) -> Vec<(String, String)> {
    let mut parts = raw.split('\0');
    let mut out = Vec::new();
    while let (Some(meta), Some(path)) = (parts.next(), parts.next()) {
        // :<old mode> <new mode> <old sha> <new sha> <status>
        if word(meta, 1) == GITLINK {
            out.push((word(meta, 3).to_string(), path.to_string()));
        }
    }
    out
}

/// How HEAD's pin stands to BASE's in PATH's checkout, None when it contains it.
fn compare(c: &Ctx, top: &str, path: &str, head: &str, base: &str) -> Option<Pin> {
    let sub = format!("{top}/{path}");
    let populated = || Path::new(&sub).join(".git").exists();
    if c.clone && !populated() {
        // agent-land's own clone or cut worktree registers each submodule without populating it: init it, blobless, so the pins compare
        // (ar-8499). A failed or timed-out init, a head pin the submodule's remote lacks included, reads as Unread.
        let mut cmd = Command::new("timeout");
        cmd.args([INIT_SECS, "git", "-C", top, "submodule", "update", "--init"]);
        cmd.args(["--filter=blob:none", "-q", "--", path]);
        run(cmd.env("GIT_TERMINAL_PROMPT", "0"));
    }
    if !populated() {
        return Some(Pin::Unread);
    }
    let holds = || {
        [head, base]
            .iter()
            .all(|r| git_ok(&["-C", &sub, "cat-file", "-e", &format!("{r}^{{commit}}")]))
    };
    if !holds() {
        // Whether it brought them is the read below. No prompt: a Forgejo landing exports no GIT_TERMINAL_PROMPT, and
        // git would ask on the terminal for as long as nobody answers.
        run(c
            .forge_cmd(&["fetch", &sub, "0"])
            .env("GIT_TERMINAL_PROMPT", "0"));
    }
    let in_order = |a, b| git_ok(&["-C", &sub, "merge-base", "--is-ancestor", a, b]);
    if !holds() {
        Some(Pin::Unread)
    } else if in_order(base, head) {
        None
    } else if in_order(head, base) {
        Some(Pin::Back)
    } else {
        Some(Pin::Apart)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn only_a_gitlink_the_head_sets_is_a_pin() {
        let raw =
            ":100644 100644 a b M\0x\0:160000 160000 a c M\0sub dir\0:160000 000000 a 0 D\0gone\0";
        assert_eq!(pins(raw), [("c".to_string(), "sub dir".to_string())]);
        assert!(pins("").is_empty());
    }

    fn sh(dir: &str, args: &[&str]) -> String {
        let id = ["-c", "user.name=t", "-c", "user.email=t@t"];
        let mut all = vec!["-C", dir];
        all.extend(id);
        all.extend(args);
        git(&all).unwrap()
    }

    #[test]
    fn a_pin_is_back_apart_or_unread_against_the_bases() {
        let s = Scratch::new("gate-pin");
        let top = s.0.to_string_lossy().to_string();
        let sub = format!("{top}/sub");
        git(&["init", "-q", "-b", "main", &sub]).unwrap();
        let commit = |m: &str| {
            sh(&sub, &["commit", "-q", "--allow-empty", "-m", m]);
            sh(&sub, &["rev-parse", "HEAD"])
        };
        let (a, b) = (commit("a"), commit("b"));
        sh(&sub, &["checkout", "-q", "-b", "side", &a]);
        let side = commit("side");
        let c = Ctx::default();
        let how = |head: &str, base: &str| compare(&c, &top, "sub", head, base);
        assert_eq!(how(&b, &a), None);
        assert_eq!(how(&a, &b), Some(Pin::Back));
        assert_eq!(how(&side, &b), Some(Pin::Apart));
        assert_eq!(compare(&c, &top, "none", &a, &b), Some(Pin::Unread));
        // The fetch for a commit the checkout lacks asks nobody for a credential.
        let c = Ctx {
            land_bin: top.clone(),
            ..Ctx::default()
        };
        let (tool, said_env) = (format!("{top}/forge-pr"), format!("{top}/env"));
        let script = format!("#!/bin/sh\necho \"$1 $GIT_TERMINAL_PROMPT\" >'{said_env}'\n");
        std::fs::write(&tool, script).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        let lacks = "1".repeat(40);
        assert_eq!(compare(&c, &top, "sub", &lacks, &a), Some(Pin::Unread));
        assert_eq!(std::fs::read_to_string(&said_env).unwrap(), "fetch 0\n");
        let m = |how| {
            said(
                &Moved {
                    how,
                    head: a.clone(),
                    base: b.clone(),
                    path: "sub".into(),
                },
                "origin/main",
            )
        };
        assert!(m(Pin::Back).contains(", an ancestor of origin/main's "));
        assert!(m(Pin::Unread).contains("git submodule update --init -- sub"));
    }
}
