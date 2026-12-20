//! `agent-core pick <verb>`: the test picker's reads of shell text ([`agent_core::pick`]) for
//! `.local/lib/uncomment.sh`'s `pick_core`, which test-pick.sh, tests/pick.sh, pick-trace.sh and
//! release-state reach through it. Status 1 is each verb's "no" or "the whole file"; any other
//! failure is 2, which every caller reads as an over-read.
//!
//! - `uncomment`: stdin without its shell comments on stdout; exit 1 when stdin does not read.
//! - `touched <repo> <base> <file>`: the functions the change from `<base>` to HEAD touches in
//!   `<file>`, one a line ([`agent_core::pick::reads::touched`]); exit 1, the whole file, on no base,
//!   an empty or unreadable side or diff, a top-level change, or a file the spans cannot read.
//! - `calls <names>`: exit 0 when stdin calls one of `<names>` (one a line), 1 when it does not
//!   ([`agent_core::pick::reads::calls`]).
//! - `trace-sums <repo> <dir>`: the function trace's sums of the files on stdin (one a line) at
//!   HEAD on stdout, each text summed written to `<dir>/<id>` ([`agent_core::pick::trace::sums`]);
//!   exit 1 when a file does not read at HEAD or `<dir>` takes no write.
//! - `trace-read <map> <dir>`: the map read against `<dir>/sums`, `<dir>/tests` and the changed
//!   functions in `PICK_S0` ([`agent_core::pick::trace_read::read`]); exit 2 when one does not read.
//! - `joined <repo>`: the source lines a grep of a basename cannot find ([`graph::Repo::joined`]),
//!   which `expand` reads on stdin, as it is too long for an argument.
//! - `word-re [.]`: the names on stdin (one a line) as one bounded ERE ([`state::word_re`]).
//! - `names <repo> <changed> <libs>`, `helpers <repo> <harness-ere> <changed>`, `aliases <repo>`,
//!   `expand <repo> <base> <hot> <entry-ere> <changed> <stubs> <stub-callers>`: the per-change state
//!   ([`state`]) as shell assignments test-pick.sh evals.
//! - `bash-entry <repo> <file>`: exit 0 when `<file>` is a bash script by its shebang.
use super::usage;
use crate::ere::Ere;
use agent_core::pick::graph::Repo;
use agent_core::pick::state::{self, Change};
use agent_core::pick::{reads, trace, trace_read};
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

/// Each `.local/bin/<name>` symlink of `repo` and the repo path it resolves to, as `realpath -m
/// --relative-to=<repo>` reads it: a dangling link resolves by its text.
fn bin_links(repo: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let Ok(root) = std::fs::canonicalize(repo) else {
        return vec![];
    };
    let Ok(dir) = std::fs::read_dir(root.join(".local/bin")) else {
        return vec![];
    };
    let mut out = vec![];
    for e in dir.flatten() {
        let (p, name) = (e.path(), e.file_name());
        if name.as_bytes().starts_with(b".") || !e.file_type().is_ok_and(|t| t.is_symlink()) {
            continue;
        }
        let target = std::fs::canonicalize(&p).or_else(|_| {
            let t = std::fs::read_link(&p)?;
            let mut r = std::path::PathBuf::new();
            for c in root.join(".local/bin").join(t).components() {
                match c {
                    std::path::Component::ParentDir => drop(r.pop()),
                    std::path::Component::CurDir => {}
                    c => r.push(c),
                }
            }
            Ok::<_, std::io::Error>(r)
        });
        if let Some(rel) = target
            .ok()
            .and_then(|t| t.strip_prefix(&root).ok().map(|r| r.to_path_buf()))
        {
            let link = [b".local/bin/", name.as_bytes()].concat();
            out.push((link, rel.as_os_str().as_bytes().to_vec()));
        }
    }
    out.sort();
    out
}

/// The texts of `<repo>/tests/helpers/*.bash`, in name order.
fn helper_texts(repo: &str) -> Vec<Vec<u8>> {
    let Ok(dir) = std::fs::read_dir(std::path::Path::new(repo).join("tests/helpers")) else {
        return vec![];
    };
    let mut files: Vec<_> = dir
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.as_os_str().as_bytes().ends_with(b".bash") && p.is_file())
        .collect();
    files.sort();
    files.iter().filter_map(|p| std::fs::read(p).ok()).collect()
}

/// An ERE the shell keeps, as a predicate over a path.
fn ere(pat: &str) -> impl Fn(&[u8]) -> bool {
    let re = Ere::new(pat);
    move |p: &[u8]| re.is_match(&String::from_utf8_lossy(p))
}

fn state_verb(args: &[String]) -> Option<i32> {
    let b = |s: &String| s.as_bytes().to_vec();
    let out = match args {
        [v, repo] if v == "joined" => with_repo(repo, |r| r.joined()),
        [v, rest @ ..] if v == "word-re" && rest.len() <= 1 => {
            let dot = match rest {
                [] => false,
                [d] if d == "." => true,
                _ => return None,
            };
            let Some(text) = stdin("word-re") else {
                return Some(2);
            };
            state::word_re(text.split(|c| *c == b'\n'), dot)
        }
        [v, repo, changed, libs] if v == "names" => with_repo(repo, |r| {
            state::shell(&state::names(r, &b(changed), &b(libs)))
        }),
        [v, repo, harness, changed] if v == "helpers" => {
            let h = ere(harness);
            with_repo(repo, |r| state::shell(&state::helpers(r, &b(changed), &h)))
        }
        [v, repo] if v == "aliases" => state::shell(&state::aliases(&helper_texts(repo))),
        [v, repo, base, hot, entry, changed, stubs, callers] if v == "expand" => {
            let Some(joined) = stdin("expand") else {
                return Some(2);
            };
            let entry = ere(entry);
            let links = || bin_links(repo);
            let c = Change {
                base: base.as_bytes(),
                hot: hot.trim().parse().ok(),
                entry: &entry,
                stubs: stubs.as_bytes(),
                stub_callers: callers.as_bytes(),
                joined: &joined,
                links: &links,
            };
            with_repo(repo, |r| state::shell(&state::expand(r, &c, &b(changed))))
        }
        [v, repo, file] if v == "bash-entry" => {
            return Some(i32::from(!with_repo(repo, |r| {
                state::bash_entry(r, file.as_bytes())
            })));
        }
        [v, map, dir] if v == "trace-read" => return Some(trace_read(map, dir)),
        _ => return None,
    };
    emit(&out);
    Some(0)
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

const USAGE: &str = "pick: uncomment | touched <repo> <base> <file> | calls <names> | trace-sums <repo> <dir> | trace-read <map> <dir> | joined <repo> | word-re [.] | names <repo> <changed> <libs> | helpers <repo> <harness-ere> <changed> | aliases <repo> | expand <repo> <base> <hot> <entry-ere> <changed> <stubs> <stub-callers> | bash-entry <repo> <file>";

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
        [v, names] if v == "calls" => calls(names),
        [v, repo, dir] if v == "trace-sums" => trace_sums(repo, dir),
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
        assert_eq!(code(&[]), crate::EX_USAGE);
        assert_eq!(code(&["bogus"]), crate::EX_USAGE);
        assert_eq!(code(&["uncomment", "x"]), crate::EX_USAGE);
        assert_eq!(code(&["touched", "r", "b"]), crate::EX_USAGE);
        assert_eq!(code(&["calls"]), crate::EX_USAGE);
        assert_eq!(code(&["trace-sums", "r"]), crate::EX_USAGE);
        assert_eq!(code(&["joined"]), crate::EX_USAGE);
        assert_eq!(code(&["word-re", "x"]), crate::EX_USAGE);
        assert_eq!(code(&["names", "r", "c"]), crate::EX_USAGE);
        assert_eq!(
            code(&["expand", "r", "b", "40", "e", "c", "s"]),
            crate::EX_USAGE
        );
        assert_eq!(code(&["bash-entry", "r"]), crate::EX_USAGE);
    }

    #[test]
    fn no_base_or_no_file_is_the_whole_file() {
        assert_eq!(code(&["touched", ".", "", "x.sh"]), 1);
        assert_eq!(code(&["trace-read", "/nonexistent/map", "/nonexistent"]), 2);
        assert_eq!(code(&["bash-entry", "/nonexistent", "x"]), 1);
    }

    /// A link resolves through the file system, a dangling one by its text; a file is no link.
    #[test]
    fn bin_links_resolve_each_link_to_its_repo_path() {
        let d = std::env::temp_dir().join(format!("pick-bin-links-{}", std::process::id()));
        let bin = d.join(".local/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(d.join(".local/src/x")).unwrap();
        std::fs::write(d.join(".local/src/x/x"), "").unwrap();
        std::os::unix::fs::symlink("../src/x/x", bin.join("x")).unwrap();
        std::os::unix::fs::symlink("../src/gone/gone", bin.join("gone")).unwrap();
        std::fs::write(bin.join("plain"), "").unwrap();
        let got = super::bin_links(d.to_str().unwrap());
        std::fs::remove_dir_all(&d).unwrap();
        let want: Vec<(Vec<u8>, Vec<u8>)> = vec![
            (
                b".local/bin/gone".to_vec(),
                b".local/src/gone/gone".to_vec(),
            ),
            (b".local/bin/x".to_vec(), b".local/src/x/x".to_vec()),
        ];
        assert_eq!(got, want);
    }
}
