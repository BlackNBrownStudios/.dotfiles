//! What every tool needs of a process: its exit codes, a spawn that retries a busy program, an
//! environment variable and a field of a printed row. It names no other module, so using it pulls
//! none into a front's build closure (tests/pick.sh crate_bins).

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
fn busy_retry<T>(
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

/// `cmd.output()` through `busy_retry`: the one raw call clippy.toml allows.
#[allow(clippy::disallowed_methods)]
pub(crate) fn output(cmd: &mut std::process::Command) -> std::io::Result<std::process::Output> {
    busy_retry(BUSY_BUDGET, || cmd.output())
}

/// A command's exit code and stdout: 1 for one a signal ended, 127 and no output for one that
/// could not start.
pub(crate) fn code_and_out(cmd: &mut std::process::Command) -> (i32, String) {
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
pub(crate) fn spawn(cmd: &mut std::process::Command) -> std::io::Result<std::process::Child> {
    busy_retry(BUSY_BUDGET, || cmd.spawn())
}

/// `cmd.status()` through `busy_retry`: the one raw call clippy.toml allows.
#[allow(clippy::disallowed_methods)]
pub(crate) fn status(cmd: &mut std::process::Command) -> std::io::Result<std::process::ExitStatus> {
    busy_retry(BUSY_BUDGET, || cmd.status())
}

/// `$k`, empty when unset or not unicode.
pub(crate) fn var(k: &str) -> String {
    std::env::var(k).unwrap_or_default()
}

/// Field `i` of a tab-separated row, as awk -F'\t' reads it (empty past the last).
pub(crate) fn field(row: &str, i: usize) -> &str {
    row.split('\t').nth(i).unwrap_or("")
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
