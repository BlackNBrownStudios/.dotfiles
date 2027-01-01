//! `stage PATH...`: the engine's `commit_paths` staging, `git add -A` of those paths, with a nested checkout kept out.
//!
//! A git checkout under the store (a worktree, whose `.git` is a gitfile, or a clone) would be staged as a gitlink
//! (mode 160000) whose commit no peer holds, which failed every sync after it (ar-13009). Untracked, `ls-files -o`
//! names one as its directory with a trailing slash, and this add leaves that path out by pathspec. Nothing is kept
//! between runs (no info/exclude line), so a path whose checkout is gone syncs again on the next add.

use super::Ctx;

/// Queue items and spin-down markers move while the add walks the tree, and git add aborts on one that vanished
/// between its readdir and its stat ("unable to stat ...: No such file"): the next walk no longer sees it. A
/// failure that repeats is real (a lock, a full disk).
const ADD_TRIES: usize = 3; // mechanism: a bound on retries of a race that clears on the next walk

pub fn run(ctx: &Ctx, verb: &str, args: &[&str]) -> Option<i32> {
    (verb == "stage").then(|| stage(ctx, args))
}

/// The untracked files and nested checkouts under a pathspec that follows.
const LS_UNTRACKED: [&str; 5] = ["ls-files", "-z", "-o", "--exclude-standard", "--"];

/// 0 when the paths are staged; 1 when the listing failed (an add could then stage a gitlink) or the add failed
/// ADD_TRIES times, with git's own words in sync.log.
fn stage(ctx: &Ctx, paths: &[&str]) -> i32 {
    match try_stage(ctx, paths) {
        Ok(_) => 0,
        Err(e) => {
            ctx.log(true, &format!("ERROR: nothing staged: {e}"));
            1
        }
    }
}

fn try_stage(ctx: &Ctx, paths: &[&str]) -> Result<Vec<u8>, String> {
    let mut add = vec!["add".to_string(), "-A".into(), "--".into()];
    add.extend(paths.iter().map(|p| p.to_string()));
    for p in nested_checkouts(&git(ctx, &[&LS_UNTRACKED[..], paths].concat())?) {
        ctx.log(true, &format!("WARN: {p} {LEFT_OUT}"));
        add.push(format!(":(exclude,literal){p}"));
    }
    (1..ADD_TRIES).fold(git(ctx, &add), |r, _| r.or_else(|_| git(ctx, &add)))
}

/// What the WARN for a nested checkout says after its path.
const LEFT_OUT: &str = "is a nested git checkout, left out of the store";

/// A git's stdout, or why it failed: what it said on stderr, on one line.
fn git<S: AsRef<std::ffi::OsStr>>(ctx: &Ctx, args: &[S]) -> Result<Vec<u8>, String> {
    let mut c = ctx.git();
    c.args(args).stderr(std::process::Stdio::piped());
    let o = fleet_base::output(&mut c).map_err(|e| format!("git did not run: {e}"))?;
    if o.status.success() {
        return Ok(o.stdout);
    }
    let said = String::from_utf8_lossy(&o.stderr);
    Err(said.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The nested checkouts in `ls-files -z -o` output: without `--directory` git lists every untracked file on its own,
/// and an embedded repository only as its directory, with a trailing slash.
fn nested_checkouts(out: &[u8]) -> Vec<String> {
    let dir = |r: &[u8]| Some(std::str::from_utf8(r.strip_suffix(b"/")?).ok()?.to_string());
    out.split(|b| *b == 0).filter_map(dir).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn nested_checkouts_are_the_entries_with_a_trailing_slash() {
        let out = b"plans/wt/\0queue/item.md\0b/dead/f\0";
        assert_eq!(super::nested_checkouts(out), vec!["plans/wt"]);
    }
}
