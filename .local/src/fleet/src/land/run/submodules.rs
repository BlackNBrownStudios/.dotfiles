//! After a merge moves submodule pins, the checkouts still on the old ones. A merge updates the gitlinks and not the
//! submodule checkouts, so a local build after it reads the old code: a catch-up of 42 commits in ucp-671 PR #2506
//! failed its next compile check with CS0117 against a stale External/unity-core.

use crate::land::gate::ctx::{cut, git, git_ok};

const GITLINK: &str = "160000"; // mechanism: git's mode of a submodule entry

/// Move each initialized submodule whose pin HEAD changed since OLD: a clean, detached checkout on the old pin goes to
/// the new one, its nested submodules with it. One that is dirty, on a branch or on any other commit is somebody's work
/// and stays. One line for each one moved or left; never a failure.
pub(super) fn follow(old: &str) -> Vec<String> {
    let Ok(top) = git(&["rev-parse", "--show-toplevel"]) else {
        return vec![];
    };
    if !git_ok(&[
        "-C",
        &top,
        "rev-parse",
        "-q",
        "--verify",
        &format!("{old}^{{commit}}"),
    ]) {
        return vec![format!("submodule: no pins compared, {old} is not a commit: check the submodules by hand (git submodule status)")];
    }
    // The diff's paths are relative to the toplevel, so every read and update runs from there.
    let args = [
        "-C",
        &top,
        "diff",
        "--raw",
        "-z",
        "--no-abbrev",
        "--no-renames",
        "--diff-filter=M",
        old,
        "HEAD",
    ];
    let raw = git(&args).unwrap_or_default();
    let mut fields = raw.split('\0');
    let mut said = vec![];
    while let (Some(meta), Some(path)) = (fields.next(), fields.next()) {
        let m: Vec<&str> = meta.trim_start_matches(':').split(' ').collect();
        if let [GITLINK, GITLINK, was, now, ..] = m[..] {
            said.extend(moved(&top, path, was, now));
        }
    }
    said
}

/// One submodule whose pin went from WAS to NOW, None when there is nothing to move.
fn moved(top: &str, path: &str, was: &str, now: &str) -> Option<String> {
    let sub = format!("{top}/{path}");
    if !std::path::Path::new(&sub).join(".git").exists() {
        return None;
    }
    let at = git(&["-C", &sub, "rev-parse", "-q", "--verify", "HEAD"])
        .unwrap_or_else(|_| "unknown".into());
    if at == now {
        return None;
    }
    let (old, new) = (cut(was), cut(now));
    if at != was {
        return Some(format!("submodule: left {path} on {}, neither the old pin {old} nor the new {new}: move it by hand (git -C {path} checkout {now})", cut(&at)));
    }
    if let Ok(branch) = git(&["-C", &sub, "symbolic-ref", "-q", "--short", "HEAD"]) {
        return Some(format!("submodule: left {path} on branch {branch} at the old pin {old}: move it by hand to the new pin {new}"));
    }
    if git(&["-C", &sub, "status", "--porcelain", "--untracked-files=no"])
        .is_ok_and(|s| !s.is_empty())
    {
        return Some(format!("submodule: left {path} on the old pin {old}: it has uncommitted changes (git -C {path} status); the new pin is {new}"));
    }
    Some(
        match git(&[
            "-C",
            top,
            "submodule",
            "update",
            "--quiet",
            "--checkout",
            "--recursive",
            "--",
            path,
        ]) {
            Ok(_) => format!("submodule: moved {path} from {old} to the new pin {new}"),
            Err(e) => format!(
                "submodule: left {path} on the old pin {old}: git submodule update failed: {e}"
            ),
        },
    )
}
