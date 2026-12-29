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

#[cfg(test)]
mod tests {
    use super::follow;
    use crate::land::gate::ctx::cut;
    use fleet_base::test_util::sub::Sub;

    /// FOLLOW run in the superproject's AT once it has merged main, as a landing's catch-up leaves it; its lines.
    fn merged(x: &Sub, at: &str) -> Vec<String> {
        x.at("", &["merge", "-q", "--no-edit", "main"]);
        let _c = x.script(at);
        follow(&x.pre)
    }

    #[test]
    fn a_clean_detached_checkout_on_the_old_pin_moves_to_the_merged_one_ucp_671() {
        // Each fixture's own pins: two built in different seconds have different hashes.
        let moved = |x: &Sub| {
            format!(
                "submodule: moved sub from {} to the new pin {}",
                cut(&x.c1),
                cut(&x.c2)
            )
        };
        let x = Sub::new("sub-moves");
        assert_eq!(merged(&x, ""), [moved(&x)]);
        assert_eq!(x.sub_head(), x.c2);
        assert_eq!(x.at("", &["status", "--porcelain"]), "");
        // Run from a subdirectory, the paths are read from the toplevel and the checkout still moves.
        let x = Sub::new("sub-deep");
        std::fs::create_dir(x.top.join("deep")).unwrap();
        assert_eq!(merged(&x, "deep"), [moved(&x)]);
        assert_eq!(x.sub_head(), x.c2);
    }

    #[test]
    fn a_checkout_that_is_somebodys_work_stays_and_says_so() {
        // uncommitted changes
        let x = Sub::new("sub-dirty");
        std::fs::write(x.top.join("sub/a.txt"), "two\n").unwrap();
        let said = merged(&x, "").join("\n");
        assert!(
            said.contains(&format!(
                "submodule: left sub on the old pin {}: it has uncommitted changes",
                cut(&x.c1)
            )),
            "{said}"
        );
        assert_eq!(x.sub_head(), x.c1);
        assert_eq!(
            std::fs::read_to_string(x.top.join("sub/a.txt")).unwrap(),
            "two\n"
        );
        // a commit of its own
        let x = Sub::new("sub-own");
        x.at(
            "sub",
            &["commit", "-q", "--allow-empty", "-m", "local-only"],
        );
        let mine = x.sub_head();
        let said = merged(&x, "").join("\n");
        assert!(
            said.contains(&format!(
                "submodule: left sub on {}, neither the old pin {} nor the new {}",
                cut(&mine),
                cut(&x.c1),
                cut(&x.c2)
            )),
            "{said}"
        );
        assert_eq!(x.sub_head(), mine);
        // a branch at the old pin
        let x = Sub::new("sub-branch");
        x.at("sub", &["checkout", "-q", "-b", "wip"]);
        assert_eq!(merged(&x, ""), [format!("submodule: left sub on branch wip at the old pin {}: move it by hand to the new pin {}", cut(&x.c1), cut(&x.c2))]);
        assert_eq!(x.at("sub", &["symbolic-ref", "--short", "HEAD"]), "wip");
    }

    #[test]
    fn nothing_to_move_prints_nothing_and_an_old_rev_that_is_no_commit_says_so() {
        // an uninitialized submodule
        let x = Sub::new("sub-deinit");
        x.at("", &["submodule", "deinit", "-q", "-f", "sub"]);
        assert!(merged(&x, "").is_empty());
        assert!(!x.top.join("sub/.git").exists());
        // a checkout already on the new pin
        let x = Sub::new("sub-there");
        x.at("sub", &["fetch", "-q", "origin"]);
        x.at("sub", &["checkout", "-q", &x.c2]);
        assert!(merged(&x, "").is_empty());
        // an unchanged pin: NEGATIVE CONTROL for the move above, the same checkout with no merge
        let x = Sub::new("sub-same");
        let _c = x.script("");
        assert!(follow(&x.pre).is_empty());
        assert_eq!(x.sub_head(), x.c1);
        // an old rev that is not a commit
        let said = follow("deadbeef").join("\n");
        assert!(
            said.contains("submodule: no pins compared, deadbeef is not a commit"),
            "{said}"
        );
    }
}
