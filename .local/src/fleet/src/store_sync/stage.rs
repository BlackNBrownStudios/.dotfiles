//! `stage PATH...`: the engine's `commit_paths` staging, `git add -A` of those paths, with a nested checkout kept out.
//!
//! A git checkout under the store (a worktree, whose `.git` is a gitfile, or a clone) would be staged as a gitlink
//! (mode 160000) whose commit no peer holds, which failed every sync after it (ar-13009). Untracked, `ls-files -o`
//! names one as its directory with a trailing slash, and that path goes in the clone's `info/exclude` so the add walks
//! past it; one a past sync committed leaves the index (`rm --cached`), its files on disk untouched.

use super::Ctx;

/// Queue items and spin-down markers move while the add walks the tree, and git add aborts on one that vanished
/// between its readdir and its stat ("unable to stat ...: No such file"): the next walk no longer sees it. A
/// failure that repeats is real (a lock, a full disk).
const ADD_TRIES: usize = 3; // mechanism: a bound on retries of a race that clears on the next walk

pub fn run(ctx: &Ctx, verb: &str, args: &[&str]) -> Option<i32> {
    (verb == "stage").then(|| stage(ctx, args))
}

/// 0 when the paths are staged (none left is staged), 1 when the add failed ADD_TRIES times.
fn stage(ctx: &Ctx, paths: &[&str]) -> i32 {
    let nested = keep_out_nested(ctx, paths);
    // A path that is itself a nested checkout is ignored now, and git add refuses an ignored path it is given.
    let keep = |p: &&str| !nested.iter().any(|n| n == p.trim_end_matches('/'));
    let left: Vec<&str> = paths.iter().copied().filter(keep).collect();
    let args = [&["add", "-A", "--"][..], &left[..]].concat();
    let staged = left.is_empty() || (0..ADD_TRIES).any(|_| ctx.run(&args, None).is_some());
    i32::from(!staged)
}

/// Each nested checkout under `paths`, untracked or committed as a gitlink, now in info/exclude and out of the index.
fn keep_out_nested(ctx: &Ctx, paths: &[&str]) -> Vec<String> {
    let ls = |head: &[&str]| {
        ctx.run(&[head, &["--"][..], paths].concat(), None)
            .unwrap_or_default()
    };
    let mut nested = untracked_checkouts(&ls(&["ls-files", "-z", "-o", "--exclude-standard"]));
    let rm = |p: &String| {
        ctx.run(&["rm", "-q", "--cached", "--", p.as_str()], None)
            .is_some()
    };
    nested.extend(
        gitlinks(&ls(&["ls-files", "-z", "-s"]))
            .into_iter()
            .filter(rm),
    );
    let git_path = [
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "info/exclude",
    ];
    let Some(ex) = ctx.text(&git_path, None).filter(|_| !nested.is_empty()) else {
        return nested;
    };
    let mut text = std::fs::read_to_string(&ex).unwrap_or_default();
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    for p in &nested {
        ctx.log(
            true,
            &format!(
                "WARN: {p} is a nested git checkout; it stays out of the store (info/exclude)"
            ),
        );
        let line = format!("/{p}/");
        if !text.lines().any(|l| l == line) {
            text.push_str(&line);
            text.push('\n');
        }
    }
    let dir = std::path::Path::new(&ex)
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all);
    if let Err(e) = dir.and_then(|()| std::fs::write(&ex, text)) {
        ctx.log(true, &format!("WARN: could not write {ex}: {e}"));
    }
    nested
}

/// The untracked nested checkouts in `ls-files -z -o` output: without `--directory` git lists every untracked file
/// on its own, and an embedded repository only as its directory, with a trailing slash.
fn untracked_checkouts(out: &[u8]) -> Vec<String> {
    records(out)
        .filter_map(|r| r.strip_suffix('/').map(str::to_string))
        .collect()
}

/// The gitlink paths in `ls-files -z -s` output (`<mode> <object> <stage>\t<path>`).
fn gitlinks(out: &[u8]) -> Vec<String> {
    let path = |r: &str| Some(r.strip_prefix("160000 ")?.split_once('\t')?.1.to_string());
    records(out).filter_map(path).collect()
}

fn records(out: &[u8]) -> impl Iterator<Item = &str> {
    out.split(|b| *b == 0)
        .filter_map(|r| std::str::from_utf8(r).ok().filter(|r| !r.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untracked_checkouts_are_the_entries_with_a_trailing_slash() {
        assert_eq!(
            untracked_checkouts(b"plans/wt/\0queue/item.md\0b/dead/f\0"),
            vec!["plans/wt"]
        );
    }

    #[test]
    fn gitlinks_are_the_mode_160000_entries() {
        let out = b"160000 92716f53589cacd8bb76f572b03be532b346143a 0\told/wt\0100644 45b983be36b73c0788dc9cbcb76cbb80fc7bb057 0\ttop\0";
        assert_eq!(gitlinks(out), vec!["old/wt"]);
    }
}
