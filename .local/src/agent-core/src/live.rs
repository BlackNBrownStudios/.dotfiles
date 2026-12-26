//! Which Claude sessions are running, from the registry file each claude keeps under every account
//! (`$HOME/.claude*/sessions/<pid>.json`): the one reader the fleet tools, the reapers and the
//! panels share (`agent-core live`, docs/fleet-states.md Owners). A file counts only while its pid
//! runs as the same process that wrote it: the pid is alive, not a zombie, and, when the file names
//! a `procStart`, `/proc/<pid>/stat` field 22 still equals it, so a pid the kernel reused for some
//! other process is not a live session.
//!
//! The file is read as text and its three keys found by pattern, not parsed as JSON: a file Claude
//! is half way through rewriting still names its pid and session, and a session that is running
//! must not drop out of the list for one read.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// One running claude: its registry file, its pid, and its session id (empty when the file names none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub file: PathBuf,
    pub pid: String,
    pub sid: String,
}

/// The /proc the liveness check reads: `$LIVE_SESSIONS_PROC` (a test's fake, or agent-usage's
/// `AU_PROC`), else `/proc`.
pub fn proc_root() -> PathBuf {
    crate::paths::env_path("LIVE_SESSIONS_PROC").unwrap_or_else(|| PathBuf::from("/proc"))
}

/// Whether `pid` runs under `proc` and is not a zombie; with `start`, also that its start time
/// (stat field 22, in clock ticks since boot) is `start`. The fields are read after the last `) `,
/// so a command name holding spaces or a `)` does not shift them.
pub fn pid_alive(proc: &Path, pid: &str, start: Option<&str>) -> bool {
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Ok(stat) = std::fs::read_to_string(proc.join(pid).join("stat")) else {
        return false;
    };
    let line = stat.lines().next().unwrap_or_default();
    let rest = line.rfind(") ").map_or(line, |i| &line[i + 2..]);
    let f: Vec<&str> = rest.split_whitespace().collect();
    match f.first() {
        Some(&state) if state != "Z" => {}
        _ => return false,
    }
    start.is_none_or(|s| f.get(19) == Some(&s))
}

/// The value after the first `"key":` (any spaces after the colon) that `take` accepts, or None.
fn field<'a>(
    body: &'a str,
    key: &str,
    take: impl Fn(&'a str) -> Option<&'a str>,
) -> Option<&'a str> {
    let pat = format!("\"{key}\":");
    let mut from = 0;
    while let Some(i) = body[from..].find(&pat) {
        let at = from + i + pat.len();
        if let Some(v) = take(body[at..].trim_start_matches(' ')) {
            return Some(v);
        }
        from = at;
    }
    None
}

fn digits(s: &str) -> Option<&str> {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    (n > 0).then(|| &s[..n])
}

fn quoted(s: &str) -> Option<&str> {
    let s = s.strip_prefix('"')?;
    s.find('"').map(|n| &s[..n])
}

/// The entries of `dir`, sorted; none when it does not exist (a folder that is not there holds no
/// registry file), Err for any other failure, which no caller may read as "no session".
fn entries(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd.map(|e| e.map(|e| e.path())).collect::<Result<_, _>>()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    out.sort();
    Ok(out)
}

/// The `sessions` folders of every account under `home`, each once (two `.claude*` links to one
/// folder are one account), in name order. A `.claude*` entry with no such folder is skipped: the
/// path does not exist (NotFound), or the entry is a plain file like `.claude.json` (NotADirectory).
/// Err, naming the path, for one that cannot be resolved for any other reason (no permission, a
/// symlink loop).
fn session_dirs(home: &Path) -> std::io::Result<Vec<PathBuf>> {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for entry in entries(home)? {
        if !entry
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(".claude"))
        {
            continue;
        }
        let path = entry.join("sessions");
        let dir = match path.canonicalize() {
            Ok(d) => d,
            Err(e) if matches!(e.kind(), NotFound | NotADirectory) => continue,
            Err(e) => {
                let why = format!("{}: {e}", path.display());
                return Err(std::io::Error::new(e.kind(), why));
            }
        };
        if dir.is_dir() && seen.insert(dir.clone()) {
            out.push(dir);
        }
    }
    Ok(out)
}

/// The running claudes of every account under `home`, checked against `proc`: one [`Row`] for each
/// numerically named registry file whose pid is alive (the file's `"pid"`, else its name). Err when
/// `home` or an account's `sessions` folder cannot be resolved or listed: the running sessions are
/// then unknown, never none. An account with no `sessions` folder has no rows, and one registry file
/// that cannot be read is skipped (it is being rewritten or removed).
pub fn rows_in(home: &Path, proc: &Path) -> std::io::Result<Vec<Row>> {
    let mut out = Vec::new();
    for dir in session_dirs(home)? {
        for file in entries(&dir)? {
            let Some(name) = file
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| crate::paths::strip_suffix(n, crate::paths::JSON))
            else {
                continue;
            };
            if name.is_empty() || !name.bytes().all(|b| b.is_ascii_digit()) || !file.is_file() {
                continue;
            }
            let Ok(body) = std::fs::read_to_string(&file) else {
                continue;
            };
            if body.is_empty() {
                continue;
            }
            let pid = field(&body, "pid", digits).unwrap_or(name).to_string();
            let start = field(&body, "procStart", |s| {
                digits(s.strip_prefix('"').unwrap_or(s))
            });
            let sid = field(&body, "sessionId", quoted)
                .unwrap_or_default()
                .to_string();
            if pid_alive(proc, &pid, start) {
                out.push(Row { file, pid, sid });
            }
        }
    }
    Ok(out)
}

/// [`rows_in`] for this `$HOME` and [`proc_root`].
pub fn rows() -> std::io::Result<Vec<Row>> {
    rows_in(&crate::session::home(), &proc_root())
}

/// The session ids of `rows`, sorted, each once, no empty one.
pub fn ids(rows: &[Row]) -> Vec<String> {
    let mut ids: Vec<String> = rows
        .iter()
        .filter(|r| !r.sid.is_empty())
        .map(|r| r.sid.clone())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

/// Whether any of `want` is a running session in `rows`; false for no ids.
pub fn alive(rows: &[Row], want: &[&str]) -> bool {
    rows.iter()
        .any(|r| !r.sid.is_empty() && want.contains(&r.sid.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct Sandbox {
        root: PathBuf,
    }

    impl Sandbox {
        fn new(tag: &str) -> Sandbox {
            let root =
                std::env::temp_dir().join(format!("agent-core-live-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("home")).unwrap();
            fs::create_dir_all(root.join("proc")).unwrap();
            Sandbox { root }
        }
        fn home(&self) -> PathBuf {
            self.root.join("home")
        }
        fn proc(&self) -> PathBuf {
            self.root.join("proc")
        }
        /// A process `pid` in state `state` started at tick `start`, its command name `comm`.
        fn process(&self, pid: &str, comm: &str, state: &str, start: &str) {
            let d = self.proc().join(pid);
            fs::create_dir_all(&d).unwrap();
            // Fields 3 to 21 are filler; field 22 (index 19 after the name) is the start time.
            let filler = (4..22).map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
            fs::write(
                d.join("stat"),
                format!("{pid} ({comm}) {state} {filler} {start} 0 0\n"),
            )
            .unwrap();
        }
        fn session(&self, account: &str, name: &str, body: &str) -> PathBuf {
            let d = self.home().join(account).join("sessions");
            fs::create_dir_all(&d).unwrap();
            let f = d.join(name);
            fs::write(&f, body).unwrap();
            f
        }
    }

    impl Drop for Sandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn a_pid_is_alive_only_while_it_runs_unzombied_as_the_process_that_started() {
        let s = Sandbox::new("pid");
        s.process("10", "claude", "S", "500");
        s.process("11", "claude", "Z", "500");
        s.process("12", "a) b) c", "R", "700");
        assert!(pid_alive(&s.proc(), "10", None));
        assert!(pid_alive(&s.proc(), "10", Some("500")));
        assert!(
            !pid_alive(&s.proc(), "10", Some("501")),
            "a reused pid is not the session"
        );
        assert!(!pid_alive(&s.proc(), "11", None), "a zombie is not running");
        assert!(
            pid_alive(&s.proc(), "12", Some("700")),
            "a name with ') ' in it does not shift the fields"
        );
        assert!(!pid_alive(&s.proc(), "13", None), "no such pid");
        assert!(!pid_alive(&s.proc(), "1x", None) && !pid_alive(&s.proc(), "", None));
    }

    #[test]
    fn rows_list_each_running_claude_of_every_account_once() {
        let s = Sandbox::new("rows");
        s.process("10", "claude", "S", "500");
        s.process("20", "claude", "S", "600");
        s.process("30", "claude", "S", "900");
        let a = s.session(
            ".claude",
            "10.json",
            r#"{"pid": 10, "sessionId": "aaa", "procStart": "500"}"#,
        );
        // pid from the name, start unquoted, the file cut off mid write after its session id
        let b = s.session(
            ".claude-bnb",
            "20.json",
            r#"{"sessionId":"bbb","procStart":600,"cwd":"/x"#,
        );
        s.session(
            ".claude-bnb",
            "30.json",
            r#"{"pid": 30, "sessionId": "old", "procStart": "899"}"#,
        );
        s.session(
            ".claude-bnb",
            "40.json",
            r#"{"pid": 40, "sessionId": "gone"}"#,
        );
        s.session(
            ".claude-bnb",
            "notes.json",
            r#"{"pid": 10, "sessionId": "named"}"#,
        );
        s.session(".claude-bnb", "50.json", "");
        std::os::unix::fs::symlink(s.home().join(".claude-bnb"), s.home().join(".claude-link"))
            .unwrap();
        let got = rows_in(&s.home(), &s.proc()).unwrap();
        let want = vec![
            Row {
                file: a.canonicalize().unwrap(),
                pid: "10".into(),
                sid: "aaa".into(),
            },
            Row {
                file: b.canonicalize().unwrap(),
                pid: "20".into(),
                sid: "bbb".into(),
            },
        ];
        assert_eq!(
            got, want,
            "a linked account is read once; stale, gone, odd and empty files are not rows"
        );
        assert_eq!(ids(&got), ["aaa", "bbb"]);
        assert!(alive(&got, &["zzz", "bbb"]));
        assert!(!alive(&got, &["old"]) && !alive(&got, &[]));
    }

    #[test]
    fn a_home_with_no_account_has_no_rows() {
        let s = Sandbox::new("empty");
        assert!(rows_in(&s.home(), &s.proc()).unwrap().is_empty());
        assert!(rows_in(&s.root.join("nonexistent"), &s.proc())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_sessions_folder_that_cannot_be_listed_is_an_error_never_no_rows() {
        use std::os::unix::fs::PermissionsExt;
        let s = Sandbox::new("unreadable");
        s.session(".claude", "10.json", r#"{"pid": 10, "sessionId": "aaa"}"#);
        let dir = s.home().join(".claude/sessions");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
        let listable = fs::read_dir(&dir).is_ok(); // root reads it anyway: nothing to prove there
        let got = rows_in(&s.home(), &s.proc());
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        if !listable {
            assert!(
                got.is_err(),
                "an unlistable registry is unknown, not empty: {got:?}"
            );
        }
    }

    #[test]
    fn a_sessions_path_that_cannot_be_resolved_is_an_error_never_no_rows() {
        let s = Sandbox::new("loop");
        s.process("10", "claude", "S", "500");
        s.session(".claude", "10.json", r#"{"pid": 10, "sessionId": "aaa"}"#);
        // A link to itself fails for root too, where a folder with no permissions would not.
        let link = s.home().join(".claude-x/sessions");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&link, &link).unwrap();
        let err = rows_in(&s.home(), &s.proc())
            .expect_err("an unresolvable registry is unknown, not empty");
        assert!(
            err.to_string().contains(".claude-x/sessions"),
            "the error names the path to fix: {err}"
        );
    }

    #[test]
    fn a_claude_entry_with_no_sessions_folder_is_skipped() {
        let s = Sandbox::new("skipped");
        s.process("10", "claude", "S", "500");
        let live = s.session(".claude", "10.json", r#"{"pid": 10, "sessionId": "aaa"}"#);
        fs::write(s.home().join(".claude.json"), "{}").unwrap();
        fs::create_dir_all(s.home().join(".claude-new")).unwrap();
        let got = rows_in(&s.home(), &s.proc()).unwrap();
        assert_eq!(
            got,
            [Row {
                file: live.canonicalize().unwrap(),
                pid: "10".into(),
                sid: "aaa".into(),
            }]
        );
    }
}
