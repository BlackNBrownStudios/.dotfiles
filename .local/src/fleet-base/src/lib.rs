//! What the fleet's Rust tools share that holds no fleet fact: the jq value model, bash's EREs, the
//! `date` strings, sha1 and sha256, the `store` call parser, signals, Prometheus text, what `systemctl` prints, the terminal's y/N, and the one way
//! to run a program. A module that names a queue, an ask, an account or a lane belongs above this
//! crate; it depends on agent-core alone.
#![warn(unused_crate_dependencies)]

pub mod call;
pub mod checkout;
pub mod clock;
pub mod ere;
pub mod exported;
pub mod hash;
pub mod json;
pub mod jsonl;
pub mod promtext;
pub mod sha1;
pub mod sha256;
pub mod signals;
pub mod systemd;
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

/// CMD fed TEXT on stdin, its output as [`output`] takes it. A program that answers before it reads all of
/// TEXT closes the pipe, and its exit is the answer.
pub fn output_fed(
    cmd: &mut std::process::Command,
    text: &str,
) -> std::io::Result<std::process::Output> {
    use std::io::Write;
    use std::process::Stdio;
    #[cfg(any(test, feature = "fixtures"))]
    if let Some(o) = test_util::calls::ran(cmd) {
        return Ok(o);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = spawn(cmd)?;
    if let Some(mut w) = child.stdin.take() {
        let _ = w.write_all(text.as_bytes());
    }
    child.wait_with_output()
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
