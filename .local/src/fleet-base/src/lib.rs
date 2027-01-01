//! What the fleet's Rust tools share that holds no fleet fact: the jq value model, bash's EREs, the
//! `date` strings, sha1 and sha256, the `store` call parser, signals, Prometheus text, what `systemctl` prints, the terminal's y/N, the shell
//! idioms (`text`), a tool's word to its caller (`said`), a verb run in process (`kept`), and the one way to run a program.
//! A module that names a queue, an ask, an account or a lane belongs above this
//! crate; it depends on agent-core alone.
#![warn(unused_crate_dependencies)]

pub mod call;
pub mod checkout;
pub mod clock;
pub mod ere;
pub mod exported;
pub mod failed_units;
pub mod hash;
pub mod json;
pub mod jsonl;
pub mod kept;
pub mod promtext;
pub mod said;
pub mod sha1;
pub mod sha256;
pub mod signals;
pub mod systemd;
pub mod text;
pub mod tty;

/// The usage error (sysexits EX_USAGE), every front's.
pub const EX_USAGE: i32 = 64; // mechanism: the sysexits code, an exit contract
pub const EX_TEMPFAIL: i32 = 75; // mechanism: sysexits, a lock or a turn that stayed busy

/// How long a spawn keeps retrying an exec that fails with ETXTBSY, and its first and longest
/// pause: the busy window is one fork-to-exec of another thread, short unless that thread is
/// descheduled on a loaded box, so the pauses double up to the longest until the budget is spent.
const BUSY_BUDGET: std::time::Duration = std::time::Duration::from_secs(5); // mechanism: outlasts a descheduled fork on a loaded CI box
const BUSY_PAUSE: std::time::Duration = std::time::Duration::from_micros(100); // mechanism: one fork-to-exec is microseconds
const BUSY_PAUSE_MAX: std::time::Duration = std::time::Duration::from_millis(50); // mechanism: caps the doubling below a scheduler tick or two

/// `spawn()` again while it fails with ETXTBSY, until `budget` is spent: a thread that forked while
/// the program was open for writing holds it busy until its child execs, an event no API reports
/// (notes-cli's tests retry the same race). Every spawn of a program goes through it on purpose, the
/// shipped binaries' too: a tool being reinstalled is the same race as a test's fresh stub. Past the
/// budget the last error is returned, so the caller reports the program as it would any failed exec.
pub fn busy_retry<T>(
    budget: std::time::Duration,
    mut spawn: impl FnMut() -> std::io::Result<T>,
) -> std::io::Result<T> {
    let start = std::time::Instant::now();
    let mut pause = BUSY_PAUSE;
    loop {
        match spawn() {
            Err(e)
                if e.kind() == std::io::ErrorKind::ExecutableFileBusy
                    && start.elapsed() < budget =>
            {
                std::thread::sleep(pause);
                pause = (pause * 2).min(BUSY_PAUSE_MAX);
            }
            r => return r,
        }
    }
}

/// `[ a -ef b ]`: the same file, by device and inode; false when either cannot be read.
pub fn same_file(a: impl AsRef<std::path::Path>, b: impl AsRef<std::path::Path>) -> bool {
    use std::os::unix::fs::MetadataExt;
    match (std::fs::metadata(a), std::fs::metadata(b)) {
        (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
        _ => false,
    }
}

/// `cmd.output()` through `busy_retry`: the one raw call clippy.toml allows.
#[allow(clippy::disallowed_methods)]
pub fn output(cmd: &mut std::process::Command) -> std::io::Result<std::process::Output> {
    #[cfg(any(test, feature = "fixtures"))]
    if let Some(o) = test_util::calls::ran(cmd) {
        return Ok(o);
    }
    exported::apply(cmd);
    busy_retry(BUSY_BUDGET, || cmd.output())
}

/// A command's stdout as `$(cmd 2>/dev/null)` reads it: stdin and stderr shut, trailing newlines dropped, and None when it
/// exits non-zero or cannot start. The one such read of the fleet crates; a caller that needs another rule (stderr passing,
/// stdout untrimmed or strict UTF-8) names it in its own function.
pub fn stdout_of(cmd: &mut std::process::Command) -> Option<String> {
    cmd.stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let (rc, out) = code_and_out(cmd);
    (rc == 0).then(|| out.trim_end_matches('\n').to_string())
}

/// A command's exit code and stdout: 1 for one a signal ended, 127 and no output for one that
/// could not start.
pub fn code_and_out(cmd: &mut std::process::Command) -> (i32, String) {
    match output(cmd) {
        Ok(o) => (
            o.status.code().unwrap_or(1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
        ),
        Err(_) => (127, String::new()),
    }
}

/// `cmd.spawn()` through `busy_retry`: the one raw call clippy.toml allows.
#[allow(clippy::disallowed_methods)]
pub fn spawn(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    exported::apply(cmd);
    busy_retry(BUSY_BUDGET, || cmd.spawn())
}

/// `cmd.status()` through `busy_retry`: the one raw call clippy.toml allows.
#[allow(clippy::disallowed_methods)]
pub fn status(cmd: &mut std::process::Command) -> std::io::Result<std::process::ExitStatus> {
    exported::apply(cmd);
    busy_retry(BUSY_BUDGET, || cmd.status())
}

/// True when `cmd` runs and exits 0, its output shown: bash's `if cmd; then`.
pub fn succeeds(cmd: &mut std::process::Command) -> bool {
    status(cmd).is_ok_and(|s| s.success())
}

/// `$k`, empty when unset or not unicode. A test's held script may set it for its own thread (`test_util::calls`).
pub fn var(k: &str) -> String {
    #[cfg(any(test, feature = "fixtures"))]
    if let Some(v) = test_util::calls::var(k) {
        return v;
    }
    exported::var_os(k)
        .and_then(|v| v.into_string().ok())
        .unwrap_or_default()
}

/// Field `i` of a tab-separated row, as awk -F'\t' reads it (empty past the last).
pub fn field(row: &str, i: usize) -> &str {
    row.split('\t').nth(i).unwrap_or("")
}

/// The bash `die` of a front: TOOL's message on stderr, exit 2 (a usage or config error).
pub fn die(tool: &str, msg: &str) -> i32 {
    eprintln!("{tool}: {msg}");
    2
}

/// When `p` last changed, None when it cannot be read.
pub fn mtime(p: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// All of stdin as text for a verb that takes no [`call::Call`]: an unreadable stdin reads as empty, as `$(cat)`
/// over a closed one did, and a byte that is not UTF-8 reads as a replacement character, which no word
/// match takes for a letter.
pub fn stdin() -> String {
    let mut b = Vec::new();
    let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut b);
    String::from_utf8_lossy(&b).into_owned()
}

/// An exit status as bash reads it: the code, or 128 + the signal that killed it.
pub fn rc_of(s: std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0))
}

/// The exit a command that could not start takes, as bash's: 127 not found, else 126.
pub fn exec_rc(e: &std::io::Error) -> i32 {
    if e.kind() == std::io::ErrorKind::NotFound {
        127
    } else {
        126
    }
}

/// `${K:-default}`.
pub fn var_or(k: &str, default: &str) -> String {
    env_set(k).unwrap_or_else(|| default.into())
}

/// The default a `(NAME, default)` settings table gives `name`, None for a name it does not list.
pub fn table_default(table: &[(&str, &'static str)], name: &str) -> Option<&'static str> {
    table.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
}

/// A variable as bash's `${NAME:-}` reads it: empty is unset.
pub fn env_set(name: &str) -> Option<String> {
    Some(crate::var(name)).filter(|v| !v.is_empty())
}

/// The first executable `name` on PATH, as `command -v` finds it.
pub fn which(name: &str) -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| agent_core::paths::executable(p))
}

/// A shell word in single quotes, one word to bash and zsh.
pub fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// One word of [A-Za-z0-9._-], safe to use as a file name or an unquoted shell word.
pub fn word(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

/// The user's runtime dir, as the bash libs name it: `$XDG_RUNTIME_DIR`, else `/run/user/<uid>` (cron and
/// ssh set none), so a writer and its reader always meet, never in a shared /tmp.
pub fn runtime_dir() -> std::path::PathBuf {
    env_set("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(format!("/run/user/{}", agent_core::procmap::euid()))
        })
}

thread_local! {
    /// The stdin and stdout of the op [`captured`] runs on this thread; None for a process run.
    static SCOPE: std::cell::RefCell<Option<(Vec<u8>, Vec<u8>)>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` with `input` as the stdin [`held_input`] gives and what [`out`] writes held: the result
/// and the held bytes. Held per thread, so calls on different threads do not mix:
/// fleet-bench's kpi reads run side by side, where `kept`, which swaps the whole process's descriptors, cannot be used.
pub fn captured<R>(input: &[u8], f: impl FnOnce() -> R) -> (R, Vec<u8>) {
    let before = SCOPE.with(|s| s.replace(Some((input.to_vec(), Vec::new()))));
    let r = f();
    let (_, held) = SCOPE.with(|s| s.replace(before)).unwrap_or_default();
    (r, held)
}

/// The input of the enclosing [`captured`] call on this thread, None outside one.
pub fn held_input() -> Option<Vec<u8>> {
    SCOPE.with(|s| s.borrow().as_ref().map(|(i, _)| i.clone()))
}

/// The stdout a verb prints, written whole: a closed pipe is no error. Inside [`captured`] it is
/// held instead.
pub fn out(text: &str) {
    use std::io::Write;
    if put(text.as_bytes()) {
        return;
    }
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(text.as_bytes());
    let _ = o.flush();
}

/// Holds `bytes` when a [`captured`] call is running on this thread; false when none is.
pub fn put(bytes: &[u8]) -> bool {
    SCOPE.with(|s| {
        s.borrow_mut()
            .as_mut()
            .map(|(_, out)| out.extend_from_slice(bytes))
            .is_some()
    })
}

/// A native verb: its arguments after the verb's name, and its exit code.
pub type Verb = fn(&[String]) -> i32;

/// `WT_SETTLE_SECS`, else 30. mechanism: a guard on an exit wait; the caller looks at what is still
/// there afterwards.
fn settle_secs() -> String {
    env_set("WT_SETTLE_SECS")
        .filter(|s| s.parse::<u32>().is_ok())
        .unwrap_or_else(|| "30".into())
}

/// Wait for `pids` to exit (util-linux waitpid, which waits on the kernel's exit event, never a
/// poll), at most [`settle_secs`].
pub fn await_exit(pids: &[String]) {
    if pids.is_empty() {
        return;
    }
    let mut c = std::process::Command::new("waitpid");
    c.args(["--exited", "--timeout", &settle_secs()])
        .args(pids)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _ = status(&mut c);
}

/// What the tests of this crate and of its dependents share.
#[cfg(any(test, feature = "fixtures"))]
pub mod test_util {
    pub mod calls;
    pub mod sub;

    use std::fs;
    use std::path::{Path, PathBuf};

    /// The one test temp dir, defined in agent-core so its own tests reach it too.
    pub use agent_core::scratch::Scratch;

    /// The shipped time-use.conf, as the panel and fleet-sessions read it.
    pub const TIME_USE_CONF: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../.config/agent-panel/time-use.conf"
    );

    pub fn write(p: &Path, body: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    /// A command at `<dir>/stub` that appends its words to `<dir>/stub.log`, prints `out` and exits
    /// `rc`; its path, for a setting that names a command (`AGENT_ASK_QUEUE_CMD`).
    pub fn logging_stub(dir: &Path, rc: i32, out: &str) -> String {
        let (cmd, log, body) = (dir.join("stub"), dir.join("stub.log"), dir.join("stub.out"));
        write(&body, out);
        let script = format!(
            "#!/usr/bin/env bash\nprintf '%s\\n' \"$*\" >>'{}'\ncat '{}'\nexit {rc}\n",
            log.display(),
            body.display()
        );
        agent_core::exec_stub::write_exec(&cmd, &script);
        cmd.to_string_lossy().into_owned()
    }

    /// The words of the last call to [`logging_stub`] in `dir`.
    pub fn stub_last_call(dir: &Path) -> String {
        let log = fs::read_to_string(dir.join("stub.log")).unwrap_or_default();
        log.lines().last().unwrap_or_default().to_string()
    }

    /// `<root>/.local/src/fleet-bench/{fleet-bench,lib/a.sh,lib/b.sh}`, and the path the binary
    /// would have in the same checkout.
    pub fn tool_checkout(root: &Path) -> (PathBuf, PathBuf) {
        let dir = root.join(".local/src/fleet-bench");
        write(&dir.join("fleet-bench"), "#!/usr/bin/env bash\n");
        write(&dir.join("lib/b.sh"), "b\n");
        write(&dir.join("lib/a.sh"), "a\n");
        write(&dir.join("lib/notes.md"), "not a source\n");
        let exe = root.join(".local/src/target/release/fleet-bench");
        write(&exe, "");
        (dir, exe)
    }
}

#[cfg(test)]
mod tests {
    use super::busy_retry;
    use std::io::{Error, ErrorKind};
    use std::time::Duration;

    #[test]
    fn a_busy_exec_is_retried_until_it_starts_and_other_errors_are_not() {
        let mut n = 0;
        let r = busy_retry(Duration::from_secs(5), || {
            n += 1;
            if n < 3 {
                Err(Error::from(ErrorKind::ExecutableFileBusy))
            } else {
                Ok(n)
            }
        });
        assert_eq!(r.unwrap(), 3);
        // NEGATIVE CONTROL: a missing program fails at once, with no retry.
        let mut n = 0;
        let r: std::io::Result<()> = busy_retry(Duration::from_secs(5), || {
            n += 1;
            Err(Error::from(ErrorKind::NotFound))
        });
        assert_eq!((r.unwrap_err().kind(), n), (ErrorKind::NotFound, 1));
    }

    #[test]
    fn a_program_busy_past_the_budget_returns_its_error() {
        let mut n = 0;
        let r: std::io::Result<()> = busy_retry(Duration::ZERO, || {
            n += 1;
            Err(Error::from(ErrorKind::ExecutableFileBusy))
        });
        assert_eq!(
            (r.unwrap_err().kind(), n),
            (ErrorKind::ExecutableFileBusy, 1)
        );
    }
}
