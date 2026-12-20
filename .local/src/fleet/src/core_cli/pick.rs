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
//! - `trace-read <map> <dir>`: the map read against `<dir>/sums`, `<dir>/tests` and the changed
//!   functions in `PICK_S0` ([`agent_core::pick::trace_read::read`]); exit 2 when one does not read.
//! - `sourced <repo> <files>`: the files the source lines of `<files>` (one a line) name, to any
//!   depth ([`graph::Repo::sourced`]).
//! - `joined <repo>`: the source lines a grep of a basename cannot find ([`graph::Repo::joined`]),
//!   which `sourcers`, `fanout` and `depth` read on stdin, as it is too long for an argument.
//! - `sourcers <repo> <libs>`, `fanout <repo> <libs>`: the files that source one of `<libs>`, one
//!   level or to any depth; `depth <repo> <hot> <libs>`: 1 when each lib has more than `<hot>`.
//! - `close <repo> <touched> <files> <changed> <depth>`: the touched names closed over calls through
//!   `<files>` ([`agent_core::pick::close::close`]).

use super::usage;
use agent_core::pick::graph::{self, Repo};
use agent_core::pick::{close, reads, trace, trace_read};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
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
    git_os(repo, args.iter().map(OsStr::new))
}

fn git_os<'a>(repo: &str, args: impl IntoIterator<Item = &'a OsStr>) -> Option<Vec<u8>> {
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

/// Runs `f` on the graph of `repo`: git as `git -C <repo>`, a file read as `<"$repo/$f"` when
/// `[ -f "$repo/$f" ]`.
fn with_repo<T>(repo: &str, f: impl FnOnce(&Repo) -> T) -> T {
    let g = |args: &[&[u8]]| git_os(repo, args.iter().map(|a| OsStr::from_bytes(a)));
    let r = |p: &[u8]| {
        let path =
            std::path::PathBuf::from(OsStr::from_bytes(&[repo.as_bytes(), b"/", p].concat()));
        if path.is_file() {
            std::fs::read(path).ok()
        } else {
            None
        }
    };
    f(&Repo::new(&g, &r))
}

/// Runs a graph verb that reads stdin: its output on stdout, status 2 when stdin does not read.
fn graph_stdin(verb: &str, f: impl FnOnce(&[u8]) -> Vec<u8>) -> i32 {
    let Some(text) = stdin(verb) else { return 2 };
    emit(&f(&text));
    0
}

fn trace_read(map: &str, dir: &str) -> i32 {
    let read = |p: &std::path::Path| match std::fs::read(p) {
        Ok(t) => Some(t),
        Err(e) => {
            eprintln!("agent-core: pick trace-read: {}: {e}", p.display());
            None
        }
    };
    let dir = std::path::Path::new(dir);
    let (Some(m), Some(s), Some(t)) = (
        read(map.as_ref()),
        read(&dir.join("sums")),
        read(&dir.join("tests")),
    ) else {
        return 2;
    };
    let s0 = std::env::var_os("PICK_S0").unwrap_or_default();
    let text = |id: &[u8]| std::fs::read(dir.join(OsStr::from_bytes(id))).ok();
    emit(&trace_read::read(&m, &s, &t, s0.as_bytes(), text));
    0
}

fn graph_verb(args: &[String]) -> Option<i32> {
    let b = |s: &String| s.as_bytes().to_vec();
    Some(match args {
        [v, repo, files] if v == "sourced" => {
            emit(&with_repo(repo, |r| {
                graph::set_lines(&r.sourced(&b(files)))
            }));
            0
        }
        [v, repo] if v == "joined" => {
            emit(&with_repo(repo, |r| r.joined()));
            0
        }
        [v, repo, libs] if v == "sourcers" => graph_stdin("sourcers", |j| {
            with_repo(repo, |r| graph::set_lines(&r.sourcers(&b(libs), j)))
        }),
        [v, repo, libs] if v == "fanout" => graph_stdin("fanout", |j| {
            with_repo(repo, |r| graph::set_lines(&r.fanout(&b(libs), j)))
        }),
        [v, repo, hot, libs] if v == "depth" => graph_stdin("depth", |j| {
            let d = with_repo(repo, |r| r.depth(&b(libs), hot.trim().parse().ok(), j));
            format!("{d}\n").into_bytes()
        }),
        [v, repo, touched, files, changed, depth] if v == "close" => {
            let out = with_repo(repo, |r| {
                close::close(r, &b(touched), &b(files), &b(changed), &b(depth))
            });
            emit(&out);
            0
        }
        [v, map, dir] if v == "trace-read" => trace_read(map, dir),
        _ => return None,
    })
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

const USAGE: &str = "pick: uncomment | touched <repo> <base> <file> | naming <words> <path> | calls <names> | trace-sums <repo> <dir> | trace-read <map> <dir> | sourced <repo> <files> | joined <repo> | sourcers <repo> <libs> | fanout <repo> <libs> | depth <repo> <hot> <libs> | close <repo> <touched> <files> <changed> <depth>";

pub fn run(args: &[String]) -> i32 {
    match args {
        [v] if v == "uncomment" => {
            let Some(text) = stdin("uncomment") else {
                return 1;
            };
            emit(&agent_core::pick::uncomment(&text));
            0
        }
        [v, repo, base, file] if v == "touched" => touched(repo, base, file),
        [v, words, path] if v == "naming" => naming(words, path),
        [v, names] if v == "calls" => calls(names),
        [v, repo, dir] if v == "trace-sums" => trace_sums(repo, dir),
        [] => usage("pick: no verb"),
        _ => graph_verb(args).unwrap_or_else(|| usage(USAGE)),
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
        assert_eq!(code(&["sourced", "r"]), crate::EX_USAGE);
        assert_eq!(code(&["close", "r", "t", "f", "c"]), crate::EX_USAGE);
        assert_eq!(code(&["depth", "r", "40"]), crate::EX_USAGE);
    }

    #[test]
    fn no_base_or_no_file_is_the_whole_file() {
        assert_eq!(code(&["touched", ".", "", "x.sh"]), 1);
        assert_eq!(code(&["naming", "w", "/nonexistent/pick-naming.sh"]), 2);
        assert_eq!(code(&["trace-read", "/nonexistent/map", "/nonexistent"]), 2);
    }
}
