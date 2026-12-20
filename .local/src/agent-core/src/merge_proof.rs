//! A repo's default branch as the fleet reads it offline: `merge_proof_ref` and
//! `merge_proof_branch` of `.local/lib/agent-merge-proof.sh`, for the Rust tools (fleet, notes-cli).
//! The bash stays for hosts with no fleet binary; `tests/fixtures/merge-proof-refs.tsv` holds the
//! two to one answer (this module's test and `tests/unit/agent_merge_proof_parity.bats`).

use crate::forge::remote::git;

/// The conventional default branch names, in the order the HEAD-less fallback tries them.
pub const NAMES: [&str; 3] = ["develop", "main", "master"];

/// `<remote>/<branch>` of the default branch of the repo at `repo`: `<remote>/<branch>` itself when
/// `branch` (the MERGE_PROOF_BRANCH override) is set, even when that ref is missing; else the
/// remote's HEAD symref when the branch it names exists (it may name another remote); else the
/// first of [`NAMES`] the remote has. An empty `remote` is origin. None when nothing resolves.
pub fn merge_proof_ref(repo: &str, remote: &str, branch: &str) -> Option<String> {
    let remote = if remote.is_empty() { "origin" } else { remote };
    if !branch.is_empty() {
        return Some(format!("{remote}/{branch}"));
    }
    let exists = |r: &str| git(repo, &["rev-parse", "--verify", "--quiet", r]).is_some();
    let head = format!("refs/remotes/{remote}/HEAD");
    if let Some(h) = git(repo, &["symbolic-ref", "--quiet", "--short", &head]) {
        if !h.is_empty() && exists(&format!("refs/remotes/{h}")) {
            return Some(h);
        }
    }
    NAMES
        .iter()
        .find(|b| exists(&format!("refs/remotes/{remote}/{b}")))
        .map(|b| format!("{remote}/{b}"))
}

/// The branch part of [`merge_proof_ref`]: everything after its first `/`.
pub fn merge_proof_branch(repo: &str, remote: &str, branch: &str) -> Option<String> {
    let r = merge_proof_ref(repo, remote, branch)?;
    Some(r.split_once('/').map_or(r.as_str(), |(_, b)| b).to_string())
}

/// MERGE_PROOF_REMOTE, empty when unset (so origin).
pub fn env_remote() -> String {
    std::env::var("MERGE_PROOF_REMOTE").unwrap_or_default()
}

/// MERGE_PROOF_BRANCH, empty when unset (no override).
pub fn env_branch() -> String {
    std::env::var("MERGE_PROOF_BRANCH").unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::process::Command;

    fn run(dir: &Path, args: &[&str]) {
        let ok = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    /// A throwaway repo with one commit, each of `refs` (`remote/branch`, comma-separated) at it
    /// and each of `heads` (`remote=remote/branch`) as that remote's HEAD symref.
    fn repo(dir: &Path, refs: &str, heads: &str) {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        run(dir, &["init", "-q"]);
        let id = ["-c", "user.name=t", "-c", "user.email=t@t"];
        run(
            dir,
            &[&id[..], &["commit", "-q", "--allow-empty", "-m", "x"]].concat(),
        );
        for r in refs.split(',').filter(|r| !r.is_empty()) {
            run(dir, &["update-ref", &format!("refs/remotes/{r}"), "HEAD"]);
        }
        for h in heads.split(',').filter(|h| !h.is_empty()) {
            let (rem, to) = h.split_once('=').unwrap();
            let (sym, target) = (
                format!("refs/remotes/{rem}/HEAD"),
                format!("refs/remotes/{to}"),
            );
            run(dir, &["symbolic-ref", &sym, &target]);
        }
    }

    /// The shared fixture: tests/unit/agent_merge_proof_parity.bats reads the same rows through
    /// agent-merge-proof.sh (`-` is the empty argument or the no-answer).
    #[test]
    fn every_fixture_row_answers_as_the_shell_does() {
        let rows = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../tests/fixtures/merge-proof-refs.tsv"
        ))
        .unwrap();
        let blank = |s: &str| if s == "-" { "" } else { s }.to_string();
        let dir = std::env::temp_dir().join(format!("merge-proof-{}", std::process::id()));
        let (mut n, mut head_rule_rows) = (0, 0);
        for line in rows
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let f: Vec<&str> = line.split('\t').collect();
            let [refs, heads, remote, branch, want_ref, want_branch] = f[..] else {
                panic!("refs<TAB>heads<TAB>remote<TAB>override<TAB>ref<TAB>branch: {line}")
            };
            repo(&dir, &blank(refs), &blank(heads));
            let d = dir.to_str().unwrap();
            let (remote, branch) = (blank(remote), blank(branch));
            let got = merge_proof_ref(d, &remote, &branch).unwrap_or_default();
            assert_eq!(got, blank(want_ref), "ref: {line}");
            let got = merge_proof_branch(d, &remote, &branch).unwrap_or_default();
            assert_eq!(got, blank(want_branch), "branch: {line}");
            // NEGATIVE CONTROL: a reader of NAMES alone (no HEAD symref) answers some row otherwise.
            let rem = if remote.is_empty() { "origin" } else { &remote };
            let names_only = NAMES
                .iter()
                .find(|b| refs.split(',').any(|r| r == format!("{rem}/{b}")))
                .map(|b| format!("{rem}/{b}"))
                .unwrap_or_default();
            if branch.is_empty() && names_only != blank(want_ref) {
                head_rule_rows += 1;
            }
            n += 1;
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(n >= 15, "the fixture lost its rows: {n}");
        assert!(
            head_rule_rows >= 3,
            "the fixture no longer tells the HEAD rule apart: {head_rule_rows}"
        );
    }
}
