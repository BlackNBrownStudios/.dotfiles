//! The crate's one child-process runner: run a program with its stdin, stderr and stdout handled as
//! `Opt` says, and read back how it ended as a `Ran`. Every front runs its children through here, so
//! it imports nothing of the crate.

use agent_core::forge::remote::git_cmd;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

/// The exit a child that could not start gives, as a shell does.
pub const EX_NO_RUN: i32 = 127; // mechanism: sh's command-not-found exit
/// The lowest exit that says the program did not run, not that it answered no.
const EX_UNRUN: i32 = 126; // mechanism: sh's found-but-not-executable exit

/// The systemd-run options that run a command as given in a transient user scope, collected when it ends.
pub(crate) const USER_SCOPE: [&str; 5] = [
    "--user",
    "--scope",
    "--expand-environment=no",
    "--quiet",
    "--collect",
];

/// What a child printed on stdout, and how it ended.
pub struct Ran {
    pub code: i32,
    pub out: String,
    /// The child's stderr, kept only when `Opt::capture_err` asked for it.
    pub err: String,
}

impl Ran {
    pub fn ok(&self) -> bool {
        self.code == 0
    }

    /// The program did not run, so it answered nothing: no shell or no such file (127), a lib it
    /// sources would not load (127), not runnable (126), or a signal ended it (128 and up). One that
    /// ran answers below that.
    pub fn failed(&self) -> bool {
        self.code >= EX_UNRUN
    }

    /// The stdout as lines, none empty.
    pub fn lines(&self) -> Vec<&str> {
        self.out.lines().filter(|l| !l.is_empty()).collect()
    }
}

/// How a child runs: its stdin (none: /dev/null), whether its stderr is dropped or kept, the
/// directory it runs in and the variables it gets beside this process's.
#[derive(Default)]
pub struct Opt<'a> {
    pub stdin: Option<&'a str>,
    pub quiet: bool,
    /// Stdout dropped: a child that detaches work keeps a pipe open, and a read would wait on it.
    pub mute: bool,
    /// Stdout sent to this process's stderr (`cmd >&2`): what the child says is shown, never read.
    pub err_out: bool,
    pub capture_err: bool,
    pub cwd: Option<&'a Path>,
    pub env: &'a [(&'a str, &'a str)],
}

impl<'a> Opt<'a> {
    pub fn quiet() -> Opt<'a> {
        Opt {
            quiet: true,
            ..Opt::default()
        }
    }

    /// Stderr and stdout both dropped: a child read only by its exit.
    pub fn silent() -> Opt<'a> {
        Opt {
            quiet: true,
            mute: true,
            ..Opt::default()
        }
    }
}

impl Ran {
    pub fn none(code: i32) -> Ran {
        Ran {
            code,
            out: String::new(),
            err: String::new(),
        }
    }
}

/// Run `words` (a program and its arguments); stdout captured, stderr passed through unless quiet. A test's held
/// script answers it as it answers `fleet_base::output` (test_util::calls).
pub fn run(words: &[&str], o: &Opt) -> Ran {
    let Some((prog, args)) = words.split_first() else {
        return Ran::none(EX_NO_RUN);
    };
    let mut cmd = Command::new(prog);
    if let Some(d) = o.cwd {
        cmd.current_dir(d);
    }
    cmd.args(args)
        .envs(o.env.iter().copied())
        .stdin(if o.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(if o.mute {
            Stdio::null()
        } else if o.err_out {
            err_pipe()
        } else {
            Stdio::piped()
        })
        .stderr(if o.capture_err {
            Stdio::piped()
        } else if o.quiet {
            Stdio::null()
        } else {
            Stdio::inherit()
        });
    #[cfg(test)]
    if let Some(o) = fleet_base::test_util::calls::ran(&mut cmd) {
        return ran_of(o);
    }
    let Ok(mut child) = fleet_base::spawn(&mut cmd) else {
        return Ran::none(EX_NO_RUN);
    };
    // A thread feeds stdin, so a child that answers before it has read all of it cannot stall.
    let feeder = o.stdin.and_then(|s| {
        let (mut w, s) = (child.stdin.take()?, s.to_string());
        Some(std::thread::spawn(move || {
            let _ = w.write_all(s.as_bytes());
        }))
    });
    let done = child.wait_with_output();
    if let Some(t) = feeder {
        let _ = t.join();
    }
    done.map_or(Ran::none(EX_NO_RUN), ran_of)
}

/// A finished child's exit (128 plus the signal that killed it), stdout and stderr.
pub(crate) fn ran_of(o: std::process::Output) -> Ran {
    use std::os::unix::process::ExitStatusExt;
    Ran {
        code: o
            .status
            .code()
            .or_else(|| o.status.signal().map(|s| 128 + s))
            .unwrap_or(1),
        out: String::from_utf8_lossy(&o.stdout).into_owned(),
        err: String::from_utf8_lossy(&o.stderr).into_owned(),
    }
}

/// This process's stderr as a child's stdout; dropped when it cannot be shared.
fn err_pipe() -> Stdio {
    use std::os::fd::AsFd;
    std::io::stderr()
        .as_fd()
        .try_clone_to_owned()
        .map_or_else(|_| Stdio::null(), Stdio::from)
}

/// git `args` in `dir` with `input` on stdin and no lazy fetch: its stdout, None when it would
/// not start or exited non-zero.
pub fn git_stdin(dir: &str, args: &[&str], input: String) -> Option<String> {
    let mut child = fleet_base::spawn(
        git_cmd(dir, args)
            .env("GIT_NO_LAZY_FETCH", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .ok()?;
    // Written on its own thread: git answers a line as it reads one, so a long list would fill
    // the pipe both ways.
    let feeder = child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        })
    });
    let mut text = String::new();
    if let Some(mut out) = child.stdout.take() {
        let mut bytes = Vec::new();
        let _ = out.read_to_end(&mut bytes);
        text = String::from_utf8_lossy(&bytes).into_owned();
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    if let Some(f) = feeder {
        let _ = f.join();
    }
    ok.then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_finished_child_reads_its_exit_or_128_plus_its_signal() {
        use std::os::unix::process::ExitStatusExt;
        let out = |raw| std::process::Output {
            status: std::process::ExitStatus::from_raw(raw),
            stdout: b"o".to_vec(),
            stderr: b"e".to_vec(),
        };
        let r = ran_of(out(3 << 8));
        assert_eq!((r.code, r.out.as_str(), r.err.as_str()), (3, "o", "e"));
        assert_eq!(ran_of(out(9)).code, 137, "killed by signal 9");
    }

    #[test]
    fn a_program_that_could_not_run_is_not_a_no() {
        assert!(Ran::none(EX_NO_RUN).failed());
        assert!(Ran::none(128 + 9).failed());
        assert!(!Ran::none(1).failed());
        assert!(!Ran::none(0).failed());
    }

    #[test]
    fn a_child_answers_on_stdout_and_reports_its_exit() {
        let r = run(
            &["sh", "-c", "cat; exit 3"],
            &Opt {
                stdin: Some("hello\n"),
                ..Opt::default()
            },
        );
        assert_eq!((r.code, r.out.as_str()), (3, "hello\n"));
        assert_eq!(
            run(&["no-such-program-here"], &Opt::default()).code,
            EX_NO_RUN
        );
    }

    #[test]
    fn a_big_stdin_does_not_stall_a_child_that_answers_at_once() {
        let big = "x\n".repeat(400_000);
        let r = run(
            &["sh", "-c", "echo done"],
            &Opt {
                stdin: Some(&big),
                ..Opt::default()
            },
        );
        assert_eq!(r.out, "done\n");
    }
}
