//! A repo's default branch as the fleet reads it offline, and the proof that a commit is on it:
//! `merge_proof_ref`, `merge_proof_branch` and `merge_proof` with an evidence commit
//! ([`evidence_proof`]). The one reader: Rust tools call it in process, bash and Python through
//! `agent-core merge-proof ref|branch REPO` (fleet's core_cli/merge_proof.rs).
//! `tests/fixtures/merge-proof-refs.tsv` holds the two to one default branch (this module's test).

use crate::files::{flock_within, Mode};
use crate::forge::remote::git;
use std::fs::File;
use std::process::{Command, Stdio};

/// How long a fetch waits for its turn (origin-repo.sh repo_fetch, `REPO_FETCH_LOCK_WAIT`).
const FETCH_LOCK_WAIT_S: u64 = 120; // mechanism: past it the fetch runs anyway, so it rejects nothing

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

/// merge_proof with an evidence commit: the proof that `evidence` is on `<remote>/<branch>` of the
/// repo at `repo`, or why it is not. The remote ref is fetched first; a fetch that fails is
/// tolerated, since a stale ref has fewer commits and so refuses a true claim, never accepts a false one.
pub fn evidence_proof(
    repo: &str,
    remote: &str,
    branch: &str,
    evidence: &str,
) -> Result<String, String> {
    if git(repo, &["rev-parse", "--git-dir"]).is_none() {
        return Err(format!("merge_proof: '{repo}' is not a git repository"));
    }
    fetch_branch(repo, remote, branch);
    let tip = format!("refs/remotes/{remote}/{branch}");
    if git(repo, &["rev-parse", "--verify", "--quiet", &tip]).is_none() {
        return Err(format!(
            "merge_proof: no {remote}/{branch} in {repo}: cannot prove anything"
        ));
    }
    let commit = format!("{evidence}^{{commit}}");
    if git(repo, &["rev-parse", "--verify", "--quiet", &commit]).is_none() {
        return Err(format!(
            "merge_proof: REFUSING: evidence '{evidence}' is not a commit in {repo}"
        ));
    }
    if git(repo, &["merge-base", "--is-ancestor", evidence, &tip]).is_none() {
        return Err(format!(
            "merge_proof: REFUSING: evidence {evidence} is not an ancestor of {remote}/{branch}"
        ));
    }
    let short = git(repo, &["rev-parse", "--short", evidence]).unwrap_or_default();
    Ok(format!(
        "evidence commit {} is an ancestor of {remote}/{branch}",
        short.trim()
    ))
}

/// What [`merge_proof`] found. `Refused` is a hard error (exit 2): the question could not be asked or
/// the evidence is wrong, which is never "no evidence yet".
#[derive(Debug, PartialEq)]
pub enum Proof {
    /// The printable, recordable proof.
    Proved(String),
    /// Nothing on the branch names the ticket: retryable (exit 1).
    NoEvidence(String),
    Refused(String),
}

/// A ticket ref with its zero padding off the number: FAC-018 is FAC-18, FAC-00 is FAC-0, a bare
/// number is left alone.
pub fn normalize_ref(r: &str) -> String {
    let Some(dash) = r.find('-') else {
        return r.to_string();
    };
    let (head, rest) = r.split_at(dash + 1);
    if dash == 0 || !head[..dash].bytes().all(|b| b.is_ascii_alphabetic()) {
        return r.to_string();
    }
    let zeros = rest.bytes().take_while(|&b| b == b'0').count();
    let after_digit = rest.as_bytes().get(zeros).is_some_and(u8::is_ascii_digit);
    let strip = if zeros >= 1 && after_digit {
        zeros
    } else {
        zeros.saturating_sub(1)
    };
    format!("{head}{}", &rest[strip..])
}

/// merge_proof: is the work of ticket `ticket` on `<remote>/<branch>`? With `evidence`, a commit that
/// must be an ancestor of it ([`evidence_proof`]); without, a commit there naming the ref as a whole
/// word (FAC-18 is not FAC-180, 559 is not 1559). The ref must be plain: it goes into a regex.
pub fn merge_proof(repo: &str, remote: &str, ticket: &str, branch: &str, evidence: &str) -> Proof {
    let remote = if remote.is_empty() { "origin" } else { remote };
    let ticket = normalize_ref(ticket);
    let plain = !ticket.is_empty()
        && ticket
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !plain {
        return Proof::Refused(format!(
            "merge_proof: refusing ref '{ticket}' - not a plain ticket ref"
        ));
    }
    if !evidence.is_empty() {
        return match evidence_proof(repo, remote, branch, evidence) {
            Ok(p) => Proof::Proved(p),
            Err(why) => Proof::Refused(why),
        };
    }
    if git(repo, &["rev-parse", "--git-dir"]).is_none() {
        return Proof::Refused(format!("merge_proof: '{repo}' is not a git repository"));
    }
    fetch_branch(repo, remote, branch);
    let tip = format!("refs/remotes/{remote}/{branch}");
    if git(repo, &["rev-parse", "--verify", "--quiet", &tip]).is_none() {
        return Proof::Refused(format!(
            "merge_proof: no {remote}/{branch} in {repo}: cannot prove anything"
        ));
    }
    let pat = format!("(^|[^0-9A-Za-z_-]){ticket}([^0-9]|$)");
    let grep = format!("--grep={pat}");
    let on = format!("{remote}/{branch}");
    let args = ["log", "-E", &grep, "--format=%h %s", "-1", &on];
    match git(repo, &args).filter(|h| !h.is_empty()) {
        Some(hit) => Proof::Proved(format!(
            "{on} carries a commit naming {ticket}: {}",
            hit.trim_end()
        )),
        None => Proof::NoEvidence(format!("no evidence on {on} that {ticket} shipped")),
    }
}

/// The read-back of a tracker write: `rc` and `out` are what the caller's own read of the ticket
/// said. Only `done` (case and whitespace aside) from a command that succeeded confirms the write.
pub fn readback(label: &str, rc: i32, out: &str) -> Result<String, String> {
    let said: String = out
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase();
    if rc != 0 {
        return Err(format!(
            "merge_proof_readback: {label} - read-back command failed (rc={rc}); write NOT confirmed"
        ));
    }
    if said != "done" {
        let shown = if said.is_empty() { "<empty>" } else { &said };
        return Err(format!(
            "merge_proof_readback: {label} - tracker reports '{shown}', not done; write NOT confirmed"
        ));
    }
    Ok(format!("read-back confirms {label} is done"))
}

/// repo_fetch (origin-repo.sh) of one branch: on the repo's turn (`fetch-<name>.lock`, the lock file
/// the bash callers flock too), run once more when another fetch moved the ref under it.
fn fetch_branch(repo: &str, remote: &str, branch: &str) {
    let _turn = fetch_turn(repo);
    let spec = format!("+refs/heads/{branch}:refs/remotes/{remote}/{branch}");
    for _ in 0..2 {
        let out = Command::new("git")
            .args(["-C", repo, "fetch", "-q", remote, &spec])
            .stdin(Stdio::null())
            .output();
        let raced = out.is_ok_and(|o| {
            !o.status.success() && lost_ref_race(&String::from_utf8_lossy(&o.stderr))
        });
        if !raced {
            return;
        }
    }
}

/// Whether a failed fetch's stderr says it lost a ref update to a concurrent fetch ("cannot lock ref
/// ... but expected"), the one failure worth a second try.
pub fn lost_ref_race(err: &str) -> bool {
    err.split_once("cannot lock ref")
        .is_some_and(|(_, rest)| rest.contains("but expected"))
}

/// The repo's fetch lock, held until dropped; None when it cannot be had, and the fetch then runs
/// without one.
fn fetch_turn(repo: &str) -> Option<File> {
    let common = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let dir = git(repo, &common).unwrap_or_else(|| repo.to_string());
    fetch_lock(dir.trim())
}

/// How long a fetch waits for its turn: `REPO_FETCH_LOCK_WAIT`, else [`FETCH_LOCK_WAIT_S`].
pub fn fetch_lock_wait() -> u64 {
    std::env::var("REPO_FETCH_LOCK_WAIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(FETCH_LOCK_WAIT_S)
}

/// The fetch lock of the repo whose git common dir is `common_dir`, held until dropped; None when it
/// is not had within [`fetch_lock_wait`] seconds. fleet's forge fetch takes its turn here too.
pub fn fetch_lock(common_dir: &str) -> Option<File> {
    let locks = crate::paths::state_dir("WT_LOCK_DIR", "wt");
    let _ = std::fs::create_dir_all(&locks);
    let f = File::create(locks.join(format!("fetch-{}.lock", lock_name(common_dir)))).ok()?;
    flock_within(f, Mode::Exclusive, fetch_lock_wait())
        .ok()
        .flatten()
}

/// wt's repo name rule (panel_session_name): the repo directory's name, no leading dot, its other dots as `_`.
fn lock_name(common_dir: &str) -> String {
    let d = common_dir.strip_suffix('/').unwrap_or(common_dir);
    let d = d.strip_suffix("/.git").unwrap_or(d);
    let name = d.rsplit('/').next().unwrap_or(d);
    name.strip_prefix('.').unwrap_or(name).replace('.', "_")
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

    #[test]
    fn a_commit_is_proven_only_on_the_branch_it_is_an_ancestor_of() {
        let root = std::env::temp_dir().join(format!("evidence-proof-{}", std::process::id()));
        let (up, dir) = (root.join("up"), root.join("clone"));
        repo(&up, "", "");
        run(&up, &["branch", "-M", "main"]);
        repo(&dir, "", "");
        let (u, d) = (up.to_str().unwrap(), dir.to_str().unwrap());
        run(&dir, &["remote", "add", "origin", u]);
        let head = |r: &str| git(r, &["rev-parse", "HEAD"]).unwrap().trim().to_string();
        let id = ["-c", "user.name=t", "-c", "user.email=t@t"];
        // Two roots made in one second are one commit, so the clone's own work is a second commit.
        run(
            &dir,
            &[&id[..], &["commit", "-q", "--allow-empty", "-m", "local"]].concat(),
        );
        // The clone has no origin/main yet: the proof fetches it.
        let proof = evidence_proof(d, "origin", "main", &head(d));
        assert!(proof
            .unwrap_err()
            .ends_with("is not an ancestor of origin/main"));
        let short = git(u, &["rev-parse", "--short", "HEAD"]).unwrap();
        assert_eq!(
            evidence_proof(d, "origin", "main", &head(u)),
            Ok(format!(
                "evidence commit {} is an ancestor of origin/main",
                short.trim()
            ))
        );
        // NEGATIVE CONTROLS: no such branch, no such commit, no repo.
        let why = |repo: &str, branch: &str, sha: &str| {
            evidence_proof(repo, "origin", branch, sha).unwrap_err()
        };
        assert!(why(d, "gone", &head(u)).contains("no origin/gone in"));
        assert!(why(d, "main", &"0".repeat(40)).contains("is not a commit in"));
        assert!(why("/nonexistent", "main", &head(u)).contains("is not a git repository"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_ref_loses_its_zero_padding_and_a_bare_number_keeps_it() {
        assert_eq!(normalize_ref("FAC-018"), "FAC-18");
        assert_eq!(normalize_ref("FAC-18"), "FAC-18");
        assert_eq!(normalize_ref("FAC-0"), "FAC-0");
        assert_eq!(normalize_ref("FAC-00"), "FAC-0");
        assert_eq!(normalize_ref("559"), "559");
        assert_eq!(normalize_ref("0559"), "0559");
    }

    #[test]
    fn a_ticket_is_proved_by_a_whole_word_commit_and_never_by_a_longer_number() {
        let root = std::env::temp_dir().join(format!("ticket-proof-{}", std::process::id()));
        let (up, dir) = (root.join("up"), root.join("clone"));
        repo(&up, "", "");
        run(&up, &["branch", "-M", "main"]);
        let id = ["-c", "user.name=t", "-c", "user.email=t@t"];
        run(
            &up,
            &[
                &id[..],
                &[
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    "fix FAC-180 and 1559",
                ],
            ]
            .concat(),
        );
        repo(&dir, "", "");
        let (u, d) = (up.to_str().unwrap(), dir.to_str().unwrap());
        run(&dir, &["remote", "add", "origin", u]);
        let p = |t: &str| merge_proof(d, "origin", t, "main", "");
        assert!(matches!(p("FAC-18"), Proof::NoEvidence(_)));
        assert!(matches!(p("559"), Proof::NoEvidence(_)));
        assert!(
            matches!(p("FAC-180"), Proof::Proved(m) if m.starts_with("origin/main carries a commit naming FAC-180: "))
        );
        assert!(matches!(p("FAC-0180"), Proof::Proved(_)));
        // NEGATIVE CONTROLS: a regex in the ref, a missing branch, no repo.
        assert!(matches!(p("FAC-1.*"), Proof::Refused(_)));
        assert!(
            matches!(merge_proof(d, "origin", "FAC-180", "gone", ""), Proof::Refused(m) if m.contains("cannot prove anything"))
        );
        assert!(matches!(
            merge_proof("/nonexistent", "origin", "FAC-180", "main", ""),
            Proof::Refused(_)
        ));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_successful_read_of_done_confirms_a_write() {
        assert!(readback("T-1", 0, " Done\n").is_ok());
        assert!(readback("T-1", 0, "open")
            .unwrap_err()
            .contains("'open', not done"));
        assert!(readback("T-1", 0, "").unwrap_err().contains("<empty>"));
        assert!(readback("T-1", 1, "done").unwrap_err().contains("rc=1"));
    }

    #[test]
    fn the_fetch_lock_is_named_as_wt_names_the_repo() {
        assert_eq!(lock_name("/home/k/.dotfiles/.git"), "dotfiles");
        assert_eq!(lock_name("/srv/r/my.repo/.git/"), "my_repo");
        // NEGATIVE CONTROL: a bare repo's own directory name keeps its suffix
        assert_eq!(lock_name("/srv/r/x.git"), "x_git");
    }

    /// The fixture's rows (`-` is the empty argument or the no-answer).
    #[test]
    fn every_fixture_row_answers_as_listed() {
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
