//! The staging of a commit (`commit_paths` in `setup`): `git add -A` of its paths, with a nested checkout kept out.
//!
//! A git checkout under the store (a worktree, whose `.git` is a gitfile, or a clone) would be staged as a gitlink
//! (mode 160000) whose commit no peer holds, which failed every sync after it (ar-13009). Untracked, `ls-files -o`
//! names one as its directory with a trailing slash, and this add leaves that path out by pathspec; a gitlink that
//! is in the index all the same comes out of it after the add, its checkout left on disk. Nothing is kept
//! between runs (no info/exclude line), so a path whose checkout is gone syncs again on the next add.

use super::{setup::ADD_TRIES, Ctx};

/// What the WARN for a nested checkout says after its path.
const LEFT_OUT: &str = "is a nested git checkout, left out of the store";

/// Err, with git's own words, when a listing failed (a gitlink could then go in), the add failed ADD_TRIES times or a
/// gitlink would not come out.
pub(super) fn stage(ctx: &Ctx, paths: &[&str]) -> Result<(), String> {
    let mut all: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
    let untracked = ["ls-files", "-z", "-o", "--exclude-standard", "--"];
    for p in nested_checkouts(&git(ctx, &untracked, paths)?) {
        ctx.log(true, &format!("WARN: {p} {LEFT_OUT}"));
        all.push(format!(":(exclude,literal){p}"));
    }
    let add = || git(ctx, &["add", "-A", "--"], &all);
    (1..ADD_TRIES).fold(add(), |r, _| r.or_else(|_| add()))?;
    // A checkout made since the listing, or one a past sync committed, is a gitlink in the index by now.
    for p in gitlinks(&git(ctx, &["ls-files", "-z", "-s", "--"], paths)?) {
        ctx.log(true, &format!("WARN: {p} {LEFT_OUT}"));
        let link = [format!(":(literal){p}")];
        git(ctx, &["rm", "-qf", "--cached", "--"], &link)?;
    }
    Ok(())
}

/// A git's stdout, or why it failed: what it said on stderr, on one line.
fn git<P: AsRef<std::ffi::OsStr>>(ctx: &Ctx, verb: &[&str], ps: &[P]) -> Result<Vec<u8>, String> {
    let mut c = ctx.git();
    c.args(verb).args(ps).stderr(std::process::Stdio::piped());
    let o = fleet_base::output(&mut c).map_err(|e| format!("git did not run: {e}"))?;
    let said = String::from_utf8_lossy(&o.stderr).replace('\n', " ");
    o.status.success().then_some(o.stdout).ok_or(said)
}

/// The nested checkouts in `ls-files -z -o` output: without `--directory` git lists every untracked file on its own,
/// and an embedded repository only as its directory, with a trailing slash.
fn nested_checkouts(out: &[u8]) -> Vec<String> {
    let dir = |r: &[u8]| Some(std::str::from_utf8(r.strip_suffix(b"/")?).ok()?.to_string());
    out.split(|b| *b == 0).filter_map(dir).collect()
}

/// The gitlinks in `ls-files -z -s` output: `160000 <sha> <stage><tab><path>`.
fn gitlinks(out: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(out);
    let links = text.split('\0').filter(|r| r.starts_with("160000 "));
    links
        .filter_map(|r| Some(r.split_once('\t')?.1.to_string()))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn nested_checkouts_are_the_entries_with_a_trailing_slash() {
        let out = b"plans/wt/\0queue/item.md\0b/dead/f\0";
        assert_eq!(super::nested_checkouts(out), vec!["plans/wt"]);
    }

    #[test]
    fn gitlinks_are_the_entries_of_mode_160000() {
        let out = b"100644 aa 0\tqueue/160000 x.md\x00160000 bb 0\tplans/w t\0";
        assert_eq!(super::gitlinks(out), vec!["plans/w t"]);
    }
}
