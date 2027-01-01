//! The key of a deploy build. `tests/deploy-key-paths.txt` at the rev lists every tracked path the build reads, one
//! `<class> <path>` a row; the key hashes the machine kind and the git ids of those paths, so two commits with the same
//! Rust share one build. main-bins.yml names CI's artifact `deploy-bin-<key>` with the same three lines of shell.

use super::{print_lines, usage};
use crate::deploy::git;

/// The one list, in the repo.
const PATHS_FILE: &str = "tests/deploy-key-paths.txt";

/// The paths of the `rows` (`<class> <path>`) whose class is in `classes`, in order; comments and blank lines skipped.
fn paths_of(rows: &str, classes: &[&str]) -> Vec<String> {
    rows.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let class = f.next()?;
            classes
                .contains(&class)
                .then(|| f.next().map(str::to_string))?
        })
        .collect()
}

/// The paths of `rev` in `classes`, None when it has no such list.
fn paths_at(checkout: &str, rev: &str, classes: &[&str]) -> Option<Vec<String>> {
    let rows = git(checkout, &["show", &format!("{rev}:{PATHS_FILE}")])?;
    Some(paths_of(&String::from_utf8_lossy(&rows), classes))
}

/// What names the machine kind in a key.
fn kind(deploy: bool) -> Vec<u8> {
    if deploy {
        // `uname -sm`, which the workflow's key step prints too (Linux x86_64 is the one kind CI builds for)
        let os = match std::env::consts::OS {
            "linux" => "Linux",
            "macos" => "Darwin",
            o => o,
        };
        let arch = match (os, std::env::consts::ARCH) {
            ("Darwin", "aarch64") => "arm64",
            (_, a) => a,
        };
        return format!("{os} {arch}\n").into_bytes();
    }
    let mut cmd = std::process::Command::new("rustc");
    cmd.arg("-vV")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    fleet_base::output(&mut cmd)
        .map(|o| o.stdout)
        .unwrap_or_default()
}

fn key_of(checkout: &str, rev: &str, paths: &[String], deploy: bool) -> String {
    let mut data = kind(deploy);
    let mut args: Vec<&str> = vec!["ls-tree", "-r", rev, "--"];
    args.extend(paths.iter().map(String::as_str));
    data.extend(git(checkout, &args).unwrap_or_default());
    crate::prompt::blob_sha(&data)
}

/// The name of the deploy build of `rev` for this kind of machine (the CI artifact is deploy-bin-<key>); None
/// when `rev` has no list of paths.
pub(super) fn deploy_key(checkout: &str, rev: &str) -> Option<String> {
    let paths = paths_at(checkout, rev, &["crate", "input", "build"])?;
    Some(key_of(checkout, rev, &paths, true))
}

/// What decides whether a crate has anything to compile at `rev`: the toolchain and every file the build reads (the
/// crate and input rows, not the build rows, which say how CI makes its artifact and change nothing cargo compiles). A
/// `rev` without the list is its own key.
pub(super) fn build_key(checkout: &str, rev: &str) -> String {
    match paths_at(checkout, rev, &["crate", "input"]) {
        Some(paths) => key_of(checkout, rev, &paths, false),
        None => rev.to_string(),
    }
}

pub(super) fn deploy_key_verb(a: &[&str]) -> i32 {
    let [checkout, rev] = a else {
        return usage("bins deploy-key <checkout> <rev>");
    };
    match deploy_key(checkout, rev) {
        Some(k) => print_lines([k]),
        None => 1,
    }
}

pub(super) fn build_key_verb(a: &[&str]) -> i32 {
    let [checkout, rev] = a else {
        return usage("bins build-key <checkout> <rev>");
    };
    print_lines([build_key(checkout, rev)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_give_their_paths_in_order_and_skip_comments() {
        let rows = "# why\n\ncrate .local/src/a\ninput  x/y.conf\n  # more\nbuild .github/workflows/main-bins.yml\n";
        assert_eq!(
            paths_of(rows, &["crate", "input", "build"]),
            [
                ".local/src/a",
                "x/y.conf",
                ".github/workflows/main-bins.yml"
            ]
        );
    }

    #[test]
    fn the_build_key_reads_no_build_rows() {
        let rows = "crate .local/src/a\ninput x/y.conf\nbuild .github/workflows/main-bins.yml\nbuild tests/Dockerfile\n";
        assert_eq!(
            paths_of(rows, &["crate", "input"]),
            [".local/src/a", "x/y.conf"]
        );
    }

    #[test]
    fn a_blob_id_is_gits() {
        // `printf '' | git hash-object --stdin` and `printf 'hello\n' | git hash-object --stdin`
        assert_eq!(
            crate::prompt::blob_sha(b""),
            "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
        );
        assert_eq!(
            crate::prompt::blob_sha(b"hello\n"),
            "ce013625030ba8dba906f756967f9e9ca394464a"
        );
    }
}
