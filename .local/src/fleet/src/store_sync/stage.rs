//! `stage PATH...`: the engine's `commit_paths` staging, `git add -A` of those paths, with a nested checkout kept out.
//!
//! A git checkout under the store (a worktree, whose `.git` is a gitfile, or a clone) would be staged as a gitlink
//! (mode 160000) whose commit no peer holds, which failed every sync after it (ar-13009). Untracked, `ls-files -o`
//! names one as its directory with a trailing slash, and that path goes in the clone's `info/exclude`, so the add
//! walks past it and the next listing no longer names it.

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

/// What the WARN for a nested checkout says after its path.
const KEPT_OUT: &str =
    "is a nested git checkout, kept out by info/exclude (drop its line once moved)";

/// 0 when the paths are staged; 1 when the add failed ADD_TRIES times, or a nested checkout could not be kept out
/// (staged, it would be the gitlink), with the cause in sync.log.
fn stage(ctx: &Ctx, paths: &[&str]) -> i32 {
    match keep_out(ctx, paths) {
        Ok(nested) => nested
            .iter()
            .for_each(|p| ctx.log(true, &format!("WARN: {p} {KEPT_OUT}"))),
        Err(e) => {
            ctx.log(true, &format!("ERROR: {e}, so nothing is staged"));
            return 1;
        }
    }
    let add = [&["add", "-A", "--"][..], paths].concat();
    i32::from(!(0..ADD_TRIES).any(|_| ctx.run(&add, None).is_some()))
}

/// The nested checkouts under `paths`, each now in the clone's info/exclude as `/<path>/`, its globs escaped.
fn keep_out(ctx: &Ctx, paths: &[&str]) -> Result<Vec<String>, String> {
    let listed = ctx.run(&[&LS_UNTRACKED[..], paths].concat(), None);
    let nested = nested_checkouts(&listed.ok_or("git ls-files failed")?);
    if nested.is_empty() {
        return Ok(nested);
    }
    let dir = ctx.text(&["rev-parse", "--absolute-git-dir"], None);
    let info = std::path::Path::new(&dir.ok_or("git found no git dir")?).join("info");
    let mut text = std::fs::read_to_string(info.join("exclude")).unwrap_or_default();
    for p in &nested {
        text = format!("{}\n/{}/\n", text.trim_end_matches('\n'), escape_glob(p));
    }
    let wrote =
        std::fs::create_dir_all(&info).and_then(|()| std::fs::write(info.join("exclude"), text));
    wrote.map_err(|e| format!("info/exclude not written: {e}"))?;
    Ok(nested)
}

/// `p` as a literal gitignore path: each `*`, `?`, `[` and backslash behind a backslash.
fn escape_glob(p: &str) -> String {
    let esc = |c: char| "*?[\\".contains(c).then_some('\\').into_iter().chain([c]);
    p.chars().flat_map(esc).collect()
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

    #[test]
    fn escape_glob_makes_a_pattern_character_literal() {
        assert_eq!(super::escape_glob("plans/a*b?[c]"), "plans/a\\*b\\?\\[c]");
        assert_eq!(super::escape_glob("plans/wt"), "plans/wt");
    }
}
