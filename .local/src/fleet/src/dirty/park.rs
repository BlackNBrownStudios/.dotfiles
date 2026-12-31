//! dirty-park: set old state in a checkout aside under refs/parked/, where git keeps it but the stash
//! list and the work tree no longer show it. The clean-up step for what dirty-mains names: nothing is
//! deleted, and every parked entry comes back with one git command.
//!
//! Restore: a stash: git stash store -m "<subject>" <ref>; a path: git checkout <ref> -- <path>

use super::{branch, git_bytes, git_ok, git_text, nul_split};
use crate::wt::git_fed;
use std::path::PathBuf;

const TOOL: &str = "dirty-park";
const STASH_DAYS: i64 = 30; // mechanism: the default of --days, matching what dirty-mains trips on
/// Each argument is a literal path, never a glob or pathspec magic, so the restore matches exactly
/// what was parked.
const LITERAL: [(&str, &str); 1] = [("GIT_LITERAL_PATHSPECS", "1")];

const USAGE: &str =
    "dirty-park - set old state in a checkout aside under refs/parked/, where git keeps it but\n\
the stash list and the work tree no longer show it. The clean-up step for what dirty-mains\n\
names: nothing is deleted, and every parked entry comes back with one git command.\n\n\
Usage: dirty-park stashes <repo> [--days N]   each stash older than N days (default 30) to\n\
                                              refs/parked/stash/<date>-<sha7>, then dropped\n\
       dirty-park paths <repo> <path>...      the paths as they are now (tracked changes and\n\
                                              untracked files) committed to\n\
                                              refs/parked/tree/<today>-<sha7>, then reset to HEAD\n\
       dirty-park list <repo>                 each parked ref with its date and subject\n\
Restore: a stash: git stash store -m \"<subject>\" <ref>; a path: git checkout <ref> -- <path>\n\
Exit:  0 done, 1 nothing to park, 2 usage or git error";

/// How a verb ends: a code to exit with, after its own message.
type Outcome = Result<i32, String>;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let cmd = a.first().copied().unwrap_or("");
    match cmd {
        "-h" | "--help" => {
            println!("{USAGE}");
            return 0;
        }
        "stashes" | "paths" | "list" => {}
        _ => {
            eprintln!("{USAGE}");
            return 2;
        }
    }
    let repo = a.get(1).copied().unwrap_or("");
    if repo.is_empty() {
        return crate::die(TOOL, &format!("{cmd} needs a repo"));
    }
    if !git_ok(repo, &["rev-parse", "--is-inside-work-tree"], &[]) {
        return crate::die(TOOL, &format!("not a git checkout: {repo}"));
    }
    let rest = &a[2..];
    let out = match cmd {
        "stashes" => stashes(repo, rest),
        "paths" => paths(repo, rest),
        _ => list(repo),
    };
    out.unwrap_or_else(|e| crate::die(TOOL, &e))
}

fn list(repo: &str) -> Outcome {
    let fmt = "--format=%(refname)  %(creatordate:short)  %(subject)";
    let text = git_text(repo, &["for-each-ref", fmt, "refs/parked/"], &[]).unwrap_or_default();
    if !text.is_empty() {
        println!("{text}");
    }
    Ok(0)
}

/// Each stash older than `--days` (30) to refs/parked/stash/<date>-<sha7>, then dropped by its SHA:
/// other worktrees share this stash list, so an index read now can point at another entry by the time
/// it is dropped.
fn stashes(repo: &str, rest: &[&str]) -> Outcome {
    let days = match rest {
        [] => STASH_DAYS,
        ["--days", n, ..] if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
            n.parse().map_err(|_| "--days needs a number".to_string())?
        }
        ["--days", ..] => return Err("--days needs a number".into()),
        [other, ..] => return Err(format!("unknown argument: {other}")),
    };
    let cut = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
    .unwrap_or(0)
    .saturating_sub(days.saturating_mul(86_400));
    let listing =
        git_text(repo, &["stash", "list", "--format=%H %ct %gs"], &[]).unwrap_or_default();
    let mut parked = 0;
    for line in listing.lines() {
        let mut f = line.splitn(3, ' ');
        let (Some(sha), Some(ct)) = (f.next(), f.next().and_then(|c| c.parse::<i64>().ok())) else {
            continue;
        };
        if ct > cut {
            continue;
        }
        let subject = f.next().unwrap_or("");
        let r = format!(
            "refs/parked/stash/{}-{}",
            fleet_base::clock::local_day(ct),
            &sha[..7.min(sha.len())]
        );
        if !git_ok(repo, &["update-ref", &r, sha], &[]) {
            return Err(format!("cannot write {r}"));
        }
        let now = git_text(repo, &["stash", "list", "--format=%H"], &[]).unwrap_or_default();
        let Some(idx) = now.lines().position(|l| l == sha) else {
            continue;
        };
        if !git_ok(
            repo,
            &["stash", "drop", "-q", &format!("stash@{{{idx}}}")],
            &[],
        ) {
            return Err(format!(
                "parked {r} but could not drop it from the stash list"
            ));
        }
        println!("{r}  {subject}");
        parked += 1;
    }
    if parked == 0 {
        eprintln!("{TOOL}: no stash older than {days}d in {repo}");
        return Ok(1);
    }
    Ok(0)
}

/// A scratch index path, removed on drop, so the checkout's own index is never touched.
struct ScratchIndex(PathBuf);

impl ScratchIndex {
    fn new() -> Self {
        let n = fleet_base::clock::nanos();
        Self(std::env::temp_dir().join(format!("dirty-park-{}-{n}.index", std::process::id())))
    }
}

impl Drop for ScratchIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The tree of HEAD with `paths` as they are in the work tree now (tracked changes, deletions,
/// untracked files; ignored files left out), built in a scratch index.
fn snapshot(repo: &str, paths: &[&str]) -> Option<String> {
    let idx = ScratchIndex::new();
    let ix = idx.0.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", ix.as_str()), LITERAL[0]];
    let mut add = vec!["add", "-A", "--"];
    add.extend(paths);
    if !git_ok(repo, &["read-tree", "HEAD"], &env) || !git_ok(repo, &add, &env) {
        return None;
    }
    git_text(repo, &["write-tree"], &env).filter(|t| !t.is_empty())
}

fn paths(repo: &str, paths: &[&str]) -> Outcome {
    if paths.is_empty() {
        return Err("paths needs at least one path".into());
    }
    let joined = paths.join(" ");
    let mut status = vec!["status", "--porcelain", "--untracked-files=all", "--"];
    status.extend(paths);
    if git_text(repo, &status, &LITERAL)
        .unwrap_or_default()
        .is_empty()
    {
        eprintln!("{TOOL}: {repo} holds no change under {joined}");
        return Ok(1);
    }
    let tree = snapshot(repo, paths).ok_or_else(|| format!("cannot stage {joined} in {repo}"))?;
    // A nested clone is stored as a bare gitlink, which restores nothing.
    let added = git_text(
        repo,
        &["diff-tree", "-r", "--diff-filter=A", "HEAD", &tree],
        &LITERAL,
    );
    if added.is_some_and(|t| {
        t.lines()
            .any(|l| l.split_whitespace().nth(1) == Some("160000"))
    }) {
        return Err(format!(
            "{joined} holds a nested git checkout, which a parked commit cannot store; move it aside by hand"
        ));
    }
    let top = git_text(repo, &["rev-parse", "--show-toplevel"], &[]).unwrap_or_default();
    let msg = format!("dirty-park: {joined} on {}\n\n{top}\n", branch(repo));
    let commit = git_fed(repo, &["commit-tree", &tree, "-p", "HEAD"], &msg, &[])
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .ok_or("cannot write the commit")?;
    let r = format!(
        "refs/parked/tree/{}-{}",
        fleet_base::clock::today(),
        &commit[..7.min(commit.len())]
    );
    if !git_ok(repo, &["update-ref", &r, &commit], &[]) {
        return Err(format!("cannot write {r}"));
    }
    // Anything written under the paths since the snapshot would be lost by the restore: stop with
    // the parked ref kept and the tree untouched.
    if snapshot(repo, paths).as_deref() != Some(tree.as_str()) {
        return Err(format!(
            "{joined} changed while it was parked; {r} holds the earlier state and the tree was left as it is"
        ));
    }
    restore_head(repo, paths, &r, &joined)?;
    println!("{r}  {joined}");
    Ok(0)
}

/// Back to HEAD: unstage, restore what HEAD tracks, remove what it does not (untracked and newly
/// added files; ignored ones were not parked and stay).
fn restore_head(repo: &str, paths: &[&str], parked: &str, joined: &str) -> Result<(), String> {
    let mut reset = vec!["reset", "-q", "HEAD", "--"];
    reset.extend(paths);
    let _ = git_ok(repo, &reset, &LITERAL);
    let mut ls = vec!["ls-tree", "-r", "-z", "--name-only", "HEAD", "--"];
    ls.extend(paths);
    let tracked = nul_split(&git_bytes(repo, &ls, &LITERAL).unwrap_or_default());
    if !tracked.is_empty() {
        let mut co = vec!["checkout", "HEAD", "--"];
        co.extend(tracked.iter().map(String::as_str));
        if !git_ok(repo, &co, &LITERAL) {
            return Err(format!("parked {parked} but could not restore {joined}"));
        }
    }
    let mut clean = vec!["clean", "-fdq", "--"];
    clean.extend(paths);
    if !git_ok(repo, &clean, &LITERAL) {
        return Err(format!(
            "parked {parked} but could not remove the untracked files under {joined}"
        ));
    }
    Ok(())
}
