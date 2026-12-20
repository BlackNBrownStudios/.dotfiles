//! `agent-core pick <verb>`: the test picker's reads of shell text ([`agent_core::pick`]) for
//! `.local/lib/uncomment.sh`'s `pick_core`, which test-pick.sh, tests/pick.sh, pick-trace.sh and
//! release-state reach through it. Status 1 is each verb's "no" or "the whole file"; any other
//! failure is 2, which every caller reads as an over-read.
//!
//! - `uncomment`: stdin without its shell comments on stdout; exit 1 when stdin does not read.
//! - `touched <repo> <base> <file>`: the functions the change from `<base>` to HEAD touches in
//!   `<file>`, one a line ([`agent_core::pick::reads::touched`]); exit 1, the whole file, on no base,
//!   an empty or unreadable side or diff, a top-level change, or a file the spans cannot read.
//! - `naming <words> <path>`: the functions of `<path>` whose code names one of `<words>` (one a
//!   line), one a line ([`agent_core::pick::reads::naming`]); exit 1, the whole file, as `touched`.
//! - `calls <names>`: exit 0 when stdin calls one of `<names>` (one a line), 1 when it does not
//!   ([`agent_core::pick::reads::calls`]).
//! - `trace-sums <repo> <dir>`: the function trace's sums of the files on stdin (one a line) at
//!   HEAD on stdout, each text summed written to `<dir>/<id>` ([`agent_core::pick::trace::sums`]);
//!   exit 1 when a file does not read at HEAD or `<dir>` takes no write.

use super::usage;
use agent_core::pick::{reads, trace};
use std::io::{Read, Write};
use std::process::{Command, Stdio};

/// stdin, or None after saying why.
fn stdin(verb: &str) -> Option<Vec<u8>> {
    let mut text = Vec::new();
    match std::io::stdin().lock().read_to_end(&mut text) {
        Ok(_) => Some(text),
        Err(e) => {
            eprintln!("agent-core: pick {verb}: stdin: {e}");
            None
        }
    }
}

/// Writes `out`; a reader that has gone (head, grep -q) ends the write quietly, as print_lines does.
fn emit(out: &[u8]) {
    let _ = std::io::stdout().lock().write_all(out);
}

/// One line per name.
fn lines<'a>(names: impl IntoIterator<Item = &'a String>) -> Vec<u8> {
    let mut out = vec![];
    for n in names {
        out.extend_from_slice(n.as_bytes());
        out.push(b'\n');
    }
    out
}

/// `git -C <repo> <args>`'s stdout, None when it fails. The environment passes through, so a
/// caller's GIT_OBJECT_DIRECTORY reaches it.
fn git(repo: &str, args: &[&str]) -> Option<Vec<u8>> {
    let o = crate::output(
        Command::new("git")
            .arg("-C")
            .arg(repo)
            .args(args)
            .stderr(Stdio::null()),
    )
    .ok()?;
    o.status.success().then_some(o.stdout)
}

/// `$(git ...)` with `[ -n ]`: stdout less its trailing newlines, None when it fails or is empty.
fn git_text(repo: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut t = git(repo, args)?;
    while t.last() == Some(&b'\n') {
        t.pop();
    }
    (!t.is_empty()).then_some(t)
}

fn touched(repo: &str, base: &str, file: &str) -> i32 {
    if base.is_empty() {
        return 1;
    }
    let read = || {
        let old = git_text(repo, &["show", &format!("{base}:{file}")])?;
        let new = git_text(repo, &["show", &format!("HEAD:{file}")])?;
        let diff = git_text(
            repo,
            &[
                "diff",
                "-U0",
                "--no-color",
                "--no-ext-diff",
                base,
                "HEAD",
                "--",
                file,
            ],
        )?;
        reads::touched(&old, &new, &diff)
    };
    match read() {
        Some(names) => {
            emit(&lines(&names));
            0
        }
        None => 1,
    }
}

fn naming(words: &str, path: &str) -> i32 {
    let text = match std::fs::read(path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("agent-core: pick naming: {path}: {e}");
            return 2;
        }
    };
    let words: Vec<&[u8]> = words.split('\n').map(str::as_bytes).collect();
    match reads::naming(&text, &words) {
        Some(names) => {
            emit(&lines(&names));
            0
        }
        None => 1,
    }
}

fn calls(names: &str) -> i32 {
    let Some(text) = stdin("calls") else { return 2 };
    let names: Vec<&[u8]> = names.split('\n').map(str::as_bytes).collect();
    if reads::calls(&text, &names) {
        0
    } else {
        1
    }
}

fn trace_sums(repo: &str, dir: &str) -> i32 {
    let Some(list) = stdin("trace-sums") else {
        return 1;
    };
    let list = String::from_utf8_lossy(&list);
    let mut files = vec![];
    for f in list.lines().filter(|f| !f.is_empty()) {
        let Some(t) = git(repo, &["show", &format!("HEAD:{f}")]) else {
            return 1;
        };
        files.push((f.to_string(), t));
    }
    if files.is_empty() {
        return 0;
    }
    let (texts, out) = trace::sums(&files, crate::sha1::hex);
    for (id, t) in texts {
        let p = std::path::Path::new(dir).join(id);
        if let Err(e) = std::fs::write(&p, t) {
            eprintln!("agent-core: pick trace-sums: {}: {e}", p.display());
            return 1;
        }
    }
    emit(&out);
    0
}

pub fn run(args: &[String]) -> i32 {
    match args {
        [v] if v == "uncomment" => {
            let Some(text) = stdin("uncomment") else { return 1 };
            emit(&agent_core::pick::uncomment(&text));
            0
        }
        [v, repo, base, file] if v == "touched" => touched(repo, base, file),
        [v, words, path] if v == "naming" => naming(words, path),
        [v, names] if v == "calls" => calls(names),
        [v, repo, dir] if v == "trace-sums" => trace_sums(repo, dir),
        [] => usage("pick: no verb"),
        _ => usage("pick: uncomment | touched <repo> <base> <file> | naming <words> <path> | calls <names> | trace-sums <repo> <dir>"),
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        assert_eq!(code(&[]), crate::EX_USAGE);
        assert_eq!(code(&["bogus"]), crate::EX_USAGE);
        assert_eq!(code(&["uncomment", "x"]), crate::EX_USAGE);
        assert_eq!(code(&["touched", "r", "b"]), crate::EX_USAGE);
        assert_eq!(code(&["calls"]), crate::EX_USAGE);
        assert_eq!(code(&["trace-sums", "r"]), crate::EX_USAGE);
    }

    #[test]
    fn no_base_or_no_file_is_the_whole_file() {
        assert_eq!(code(&["touched", ".", "", "x.sh"]), 1);
        assert_eq!(code(&["naming", "w", "/nonexistent/pick-naming.sh"]), 2);
    }
}
