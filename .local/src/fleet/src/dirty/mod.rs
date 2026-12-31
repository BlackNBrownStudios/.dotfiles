//! The two tools around a project's main checkout holding changes nobody works on: [`mains`] names
//! them (`dirty-mains`, ported from the bash file of that name, P8a ar-12356) and [`park`] sets them
//! aside under `refs/parked/` (`dirty-park`).

pub mod mains;
pub mod park;

use std::process::{Command, Stdio};

/// One git call in `repo` with `env` set: stdout bytes when it exits 0, None when it fails or does not
/// start. Bytes, not text, because the `-z` listings carry paths git does not promise are UTF-8.
pub(crate) fn git_bytes(repo: &str, args: &[&str], env: &[(&str, &str)]) -> Option<Vec<u8>> {
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(repo)
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    let o = fleet_base::output(&mut c).ok()?;
    o.status.success().then_some(o.stdout)
}

/// [`git_bytes`] as text, trailing newline dropped.
pub(crate) fn git_text(repo: &str, args: &[&str], env: &[(&str, &str)]) -> Option<String> {
    let b = git_bytes(repo, args, env)?;
    let s = String::from_utf8_lossy(&b);
    Some(s.trim_end_matches('\n').to_string())
}

/// A git call whose answer is its exit status alone.
pub(crate) fn git_ok(repo: &str, args: &[&str], env: &[(&str, &str)]) -> bool {
    git_bytes(repo, args, env).is_some()
}

/// The checkout's branch, `detached` with none.
pub(crate) fn branch(repo: &str) -> String {
    git_text(repo, &["symbolic-ref", "-q", "--short", "HEAD"], &[])
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| "detached".into())
}

/// Each NUL-separated entry of `bytes`, as text.
pub(crate) fn nul_split(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect()
}
