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

/// The `sessions` folders of every account under `home`, each once (two `.claude*` links to one
/// folder are one account), in name order.
fn session_dirs(home: &Path) -> Vec<PathBuf> {
    let mut names: Vec<_> = std::fs::read_dir(home)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_name().to_string_lossy().starts_with(".claude"))
                .map(|e| e.path().join("sessions"))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut seen = HashSet::new();
    names
        .into_iter()
        .filter_map(|d| d.canonicalize().ok())
        .filter(|d| d.is_dir() && seen.insert(d.clone()))
        .collect()
}

/// The running claudes of every account under `home`, checked against `proc`: one [`Row`] for each
/// numerically named registry file whose pid is alive (the file's `"pid"`, else its name).
pub fn rows_in(home: &Path, proc: &Path) -> Vec<Row> {
    let mut out = Vec::new();
    for dir in session_dirs(home) {
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .map(|rd| rd.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        files.sort();
        for file in files {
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
    out
}

/// [`rows_in`] for this `$HOME` and [`proc_root`].
pub fn rows() -> Vec<Row> {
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
        let got = rows_in(&s.home(), &s.proc());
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
        assert!(rows_in(&s.home(), &s.proc()).is_empty());
        assert!(rows_in(&s.root.join("nonexistent"), &s.proc()).is_empty());
    }
}
