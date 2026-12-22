//! `agent-core pick <verb>`: the test picker's reads of shell text ([`agent_core::pick`]) for
//! `.local/lib/uncomment.sh`'s `pick_core`, which test-pick.sh, tests/pick.sh, pick-trace.sh and
//! release-state reach through it. Status 1 is each verb's "no" or "the whole file"; any other
//! failure is 2, which every caller reads as an over-read.
//!
//! - `uncomment`: stdin without its shell comments on stdout; exit 1 when stdin does not read.
//! - `touched <repo> <base> <file>`: the functions the change from `<base>` to HEAD touches in
//!   `<file>`, one a line ([`agent_core::pick::reads::touched`]); exit 1, the whole file, on no base,
//!   an empty or unreadable side or diff, a top-level change, or a file the spans cannot read.
//! - `trace-sums <repo> <dir>`: the function trace's sums of the files on stdin (one a line) at
//!   HEAD on stdout, each text summed written to `<dir>/<id>` ([`agent_core::pick::trace::sums`]);
//!   exit 1 when a file does not read at HEAD or `<dir>` takes no write.
//! - `trace-read <map> <dir>`: the map read against `<dir>/sums`, `<dir>/tests` and the changed
//!   functions in `PICK_S0` ([`agent_core::pick::trace_read::read`]); exit 2 when one does not read.
//! - `word-re [.]`: the names on stdin (one a line) as one bounded ERE ([`state::word_re`]).
//! - `helpers <repo> <harness-ere> <changed>`: what a change to a test helper reaches
//!   ([`state::helpers`]) as shell assignments tests/pick.sh evals through test-pick.sh.
//! - `bash-entry <repo> <file>`: exit 0 when `<file>` is a bash script by its shebang.
//! - `files <repo> <base> <hot> <hop-max> <harness-ere> <entry-ere> <changed> [<test>]`: the test
//!   files on stdin (repo paths, one a line) the change picks, one a line ([`crate::test_pick::Judge`]),
//!   the state built once for them all; a file that does not read is not picked. With `<test>`,
//!   stdin is that test's text, and exit 0 is picked, 1 not.
use super::usage;
use crate::test_pick::{Config, Judge};
use agent_core::pick::graph::Repo;
use agent_core::pick::state;
use agent_core::pick::{trace, trace_read};
use fleet_base::ere::Ere;
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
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
    let o = fleet_base::output(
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
pub(crate) fn with_repo<T>(repo: &str, f: impl FnOnce(&Repo) -> T) -> T {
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

/// An ERE the shell keeps, as a predicate over a path.
fn ere(pat: &str) -> impl Fn(&[u8]) -> bool {
    let re = Ere::new(pat);
    move |p: &[u8]| re.is_match(&String::from_utf8_lossy(p))
}

fn state_verb(args: &[String]) -> Option<i32> {
    let b = |s: &String| s.as_bytes().to_vec();
    let out = match args {
        [v, d @ ..] if v == "word-re" && matches!(d, [] | [_]) && d.iter().all(|d| d == ".") => {
            let Some(text) = stdin("word-re") else {
                return Some(2);
            };
            state::word_re(text.split(|c| *c == b'\n'), !d.is_empty())
        }
        [v, repo, harness, changed] if v == "helpers" => {
            let h = ere(harness);
            with_repo(repo, |r| state::shell(&state::helpers(r, &b(changed), &h)))
        }
        [v, repo, file] if v == "bash-entry" => {
            return Some(i32::from(!with_repo(repo, |r| {
                state::bash_entry(r, file.as_bytes())
            })));
        }
        _ => return None,
    };
    emit(&out);
    Some(0)
}

/// `files`: the judge built once, then each test read against it.
fn files(args: &[String]) -> i32 {
    let [repo, base, hot, hop_max, harness, entry, changed, test @ ..] = args else {
        return usage(USAGE);
    };
    if test.len() > 1 {
        return usage(USAGE);
    }
    let Ok(hop_max) = hop_max.trim().parse() else {
        eprintln!("agent-core: pick files: hop-max {hop_max:?} is no byte count");
        return 2;
    };
    let cfg = Config {
        base: base.as_bytes(),
        hot: hot.trim().parse().ok(),
        hop_max,
        harness: harness.as_bytes(),
        entry: entry.as_bytes(),
    };
    let Some(input) = stdin("files") else {
        return 2;
    };
    // No test and no list judges nothing: tests/pick.sh's probe that this build has the verb.
    if test.is_empty() && input.iter().all(u8::is_ascii_whitespace) {
        return 0;
    }
    let root = Path::new(repo);
    let judge = with_repo(repo, |r| Judge::new(r, root, &cfg, changed.as_bytes()));
    match test {
        [t] => i32::from(!judge.picked(t.as_bytes(), &input)),
        _ => {
            let mut out = vec![];
            for t in input.split(|c| *c == b'\n').filter(|t| !t.is_empty()) {
                let Ok(text) = std::fs::read(root.join(OsStr::from_bytes(t))) else {
                    continue;
                };
                if judge.picked(t, &text) {
                    out.extend_from_slice(t);
                    out.push(b'\n');
                }
            }
            emit(&out);
            0
        }
    }
}

fn touched(repo: &str, base: &str, file: &str) -> i32 {
    match with_repo(repo, |r| {
        state::touched_in(r, base.as_bytes(), file.as_bytes())
    }) {
        Some(names) => {
            emit(&lines(&names));
            0
        }
        None => 1,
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
    let (texts, out) = trace::sums(&files, fleet_base::sha1::hex);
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

const USAGE: &str = "pick: uncomment | touched <repo> <base> <file> | trace-sums <repo> <dir> | trace-read <map> <dir> | word-re [.] | helpers <repo> <harness-ere> <changed> | bash-entry <repo> <file> | files <repo> <base> <hot> <hop-max> <harness-ere> <entry-ere> <changed> [<test>]";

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
        [v, repo, dir] if v == "trace-sums" => trace_sums(repo, dir),
        [v, map, dir] if v == "trace-read" => trace_read(map, dir),
        [v, rest @ ..] if v == "files" => files(rest),
        [] => usage("pick: no verb"),
        _ => state_verb(args).unwrap_or_else(|| usage(USAGE)),
    }
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        assert_eq!(code(&[]), fleet_base::EX_USAGE);
        assert_eq!(code(&["bogus"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["uncomment", "x"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["touched", "r", "b"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["trace-sums", "r"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["word-re", "x"]), fleet_base::EX_USAGE);
        assert_eq!(code(&["bash-entry", "r"]), fleet_base::EX_USAGE);
        assert_eq!(
            code(&["files", "r", "b", "40", "1", "h", "e"]),
            fleet_base::EX_USAGE
        );
        assert_eq!(
            code(&["files", "r", "b", "40", "1", "h", "e", "c", "t", "x"]),
            fleet_base::EX_USAGE
        );
    }

    #[test]
    fn no_base_or_no_file_is_the_whole_file() {
        assert_eq!(code(&["touched", ".", "", "x.sh"]), 1);
        assert_eq!(code(&["trace-read", "/nonexistent/map", "/nonexistent"]), 2);
        assert_eq!(code(&["bash-entry", "/nonexistent", "x"]), 1);
    }
}
