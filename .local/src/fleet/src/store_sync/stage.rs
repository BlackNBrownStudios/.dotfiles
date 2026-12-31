//! `stage PATH...`: the engine's `commit_paths` staging, `git add -A` of those paths, with a nested checkout kept out.
//!
//! A git checkout under the store (a worktree, whose `.git` is a gitfile, or a clone) would be staged as a gitlink
//! (mode 160000) whose commit no peer holds, which failed every sync after it (ar-13009). Untracked, `ls-files -o`
//! names one as its directory with a trailing slash, and that path goes in the clone's `info/exclude` so the add walks
//! past it; one a past sync committed leaves the index (`rm --cached`), its files on disk untouched.

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::Ctx;

/// Queue items and spin-down markers move while the add walks the tree, and git add aborts on one that vanished
/// between its readdir and its stat ("unable to stat ...: No such file"): the next walk no longer sees it. A
/// failure that repeats is real (a lock, a full disk).
const ADD_TRIES: usize = 3; // mechanism: a bound on retries of a race that clears on the next walk

/// A gitlink's mode in `ls-files -s`.
const GITLINK: &str = "160000";

pub fn run(ctx: &Ctx, verb: &str, args: &[&str]) -> Option<i32> {
    (verb == "stage").then(|| stage(ctx, args))
}

/// 0 when the paths are staged, 1 when the add failed ADD_TRIES times.
fn stage(ctx: &Ctx, paths: &[&str]) -> i32 {
    let nested = keep_out_nested(ctx, paths);
    // A path that is itself a nested checkout is now ignored, and git add refuses an ignored path it is named.
    let paths: Vec<&str> = paths
        .iter()
        .copied()
        .filter(|p| !nested.contains(p.trim_end_matches('/')))
        .collect();
    if paths.is_empty() {
        return 0;
    }
    let mut args = vec!["add", "-A", "--"];
    args.extend(&paths);
    let staged = (0..ADD_TRIES).any(|_| ctx.run(&args, None).is_some());
    i32::from(!staged)
}

/// Each nested checkout under `paths`, untracked or committed as a gitlink, excluded and out of the index.
fn keep_out_nested(ctx: &Ctx, paths: &[&str]) -> BTreeSet<String> {
    let list = |head: &[&str]| {
        let mut a = head.to_vec();
        a.push("--");
        a.extend(paths);
        ctx.run(&a, None).unwrap_or_default()
    };
    let mut nested: BTreeSet<String> =
        untracked_checkouts(&list(&["ls-files", "-z", "-o", "--exclude-standard"]));
    for p in gitlinks(&list(&["ls-files", "-z", "-s"])) {
        if ctx.run(&["rm", "-q", "--cached", "--", p.as_str()], None).is_some() {
            nested.insert(p);
        }
    }
    if nested.is_empty() {
        return nested;
    }
    let Some(ex) = ctx.text(
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/exclude",
        ],
        None,
    ) else {
        return nested;
    };
    let ex = PathBuf::from(ex);
    let had = std::fs::read_to_string(&ex).unwrap_or_default();
    let mut add = String::new();
    for p in &nested {
        let line = format!("/{p}/");
        if !had.lines().any(|l| l == line) {
            add.push_str(&line);
            add.push('\n');
        }
        ctx.log(
            true,
            &format!(
                "WARN: {p} is a nested git checkout; it stays out of the store (info/exclude)"
            ),
        );
    }
    let lead = if had.is_empty() || had.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    if let Some(dir) = ex.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let wrote = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&ex)
        .and_then(|mut f| std::io::Write::write_all(&mut f, format!("{lead}{add}").as_bytes()));
    if let Err(e) = wrote {
        ctx.log(
            true,
            &format!("WARN: could not write {}: {e}", ex.display()),
        );
    }
    nested
}

/// The untracked nested checkouts in `ls-files -z -o` output: without `--directory` git lists every untracked file
/// on its own, and only an embedded repository as its directory, with a trailing slash.
fn untracked_checkouts(out: &[u8]) -> BTreeSet<String> {
    records(out)
        .filter_map(|r| r.strip_suffix('/').map(str::to_string))
        .collect()
}

/// The gitlink paths in `ls-files -z -s` output (`<mode> <object> <stage>\t<path>`).
fn gitlinks(out: &[u8]) -> Vec<String> {
    records(out)
        .filter_map(|r| {
            let (meta, path) = r.split_once('\t')?;
            (meta.split(' ').next() == Some(GITLINK)).then(|| path.to_string())
        })
        .collect()
}

fn records(out: &[u8]) -> impl Iterator<Item = &str> {
    out.split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .filter_map(|r| std::str::from_utf8(r).ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untracked_checkouts_are_the_entries_with_a_trailing_slash() {
        let out = b"plans/wt/\0queue/item.md\0b/dead/f\0";
        assert_eq!(
            untracked_checkouts(out).into_iter().collect::<Vec<_>>(),
            vec!["plans/wt".to_string()]
        );
    }

    #[test]
    fn gitlinks_are_the_mode_160000_entries() {
        let out = b"160000 92716f53589cacd8bb76f572b03be532b346143a 0\told/wt\0100644 45b983be36b73c0788dc9cbcb76cbb80fc7bb057 0\ttop\0";
        assert_eq!(gitlinks(out), vec!["old/wt".to_string()]);
    }
}
