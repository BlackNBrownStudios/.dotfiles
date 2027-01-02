//! A fleet tool's verb run in this process as the spawned program was: its arguments in, its exit
//! code and what it wrote out. `crate::queue::TOOL.call(&["list", "--json"]).run()` reads as
//! `agent-queue list --json` did, with no exec and no second copy of the verb. A function of the crate runs the
//! same way (`local`): agent-land's gate calls its forge writes so, with no command line built and parsed back.
//!
//! The capture is at the file descriptors, not the print calls: 0, 1 and 2 are pointed at files for
//! the call and put back after it, so a line reaches the caller whether the verb printed it or a
//! program it ran did. The environment and the exported settings (`fleet_base::exported`) are put back too, as a
//! verb takes variables out of them (queue/add.rs `take_by`) that the next call must still see.
//!
//! Both belong to the whole process, so a call is made while no other thread prints, reads the
//! environment or makes one: the command-line tools, never hub-core's threads, whose reads are kept
//! by queue/hub.rs. A thread that runs beside one says through `said::kept`, and its starter prints
//! the lines (dispatch/roundtail.rs `Tails`).

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::Command;

unsafe extern "C" {
    fn dup2(from: i32, to: i32) -> i32;
}

// memfd is Linux's: macOS has no such symbol, so an ungated declaration fails the crate's link there (hc-2515).
#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn memfd_create(name: *const std::ffi::c_char, flags: u32) -> i32;
}

/// A program the verb runs does not inherit the file.
#[cfg(target_os = "linux")]
const MFD_CLOEXEC: u32 = 1; // mechanism: the kernel's flag bit, linux/memfd.h

/// A tool of this crate: its program's name and the `main` its front runs.
#[derive(Clone, Copy)]
pub struct Tool {
    pub name: &'static str,
    main: fn(&[String]) -> i32,
}

impl Tool {
    pub const fn new(name: &'static str, main: fn(&[String]) -> i32) -> Tool {
        Tool { name, main }
    }

    /// `<name> <args>`, not yet run.
    pub fn call(self, args: &[&str]) -> Call {
        Call {
            tool: self,
            args: fleet_base::call::strs(args),
            env: Vec::new(),
            stdin: None,
        }
    }
}

/// One call of a tool: its arguments, the variables set for it alone, and its stdin (empty unless given).
pub struct Call {
    tool: Tool,
    args: Vec<String>,
    env: Vec<(&'static str, String)>,
    stdin: Option<String>,
}

/// Where a call's stderr goes.
#[derive(Clone, Copy, PartialEq)]
enum Stderr {
    /// `Ran.err`.
    Kept,
    /// `Ran.out`, among stdout's lines.
    Joined,
    /// This process's own stderr, as it is written.
    Shown,
}

/// What a call left: its exit code (127 when it could not start, 101 when it panicked, as a
/// program's) and its stdout and stderr, trailing newlines and all.
pub struct Ran {
    pub rc: i32,
    pub out: String,
    pub err: String,
}

impl Call {
    pub fn env(mut self, key: &'static str, value: &str) -> Call {
        self.env.push((key, value.into()));
        self
    }

    pub fn stdin(mut self, text: &str) -> Call {
        self.stdin = Some(text.into());
        self
    }

    /// Run it, its stdout and its stderr apart.
    pub fn run(self) -> Ran {
        self.ran(false, Stderr::Kept).unwrap_or_else(unstarted)
    }

    /// Run it, both streams in `out` in the order written: `$(cmd 2>&1)`.
    pub fn run_both(self) -> Ran {
        self.ran(false, Stderr::Joined).unwrap_or_else(unstarted)
    }

    /// Run it, its stdout kept and its stderr written to this process's as the verb goes, so a
    /// call cut short still leaves its lines in the journal: `$(cmd)`.
    pub fn run_shown(self) -> Ran {
        self.ran(false, Stderr::Shown)
            .unwrap_or_else(unstarted_shown)
    }

    /// LIVE: stdout is this process's own, and `Ran.out` is empty.
    fn ran(self, live: bool, to: Stderr) -> io::Result<Ran> {
        #[cfg(test)]
        if let Some(r) = fleet_base::test_util::calls::answer(self.tool.name, &self.args) {
            return Ok(scripted(r, live, to));
        }
        let Call {
            tool,
            args,
            env,
            stdin,
        } = self;
        capture(stdin.as_deref(), live, to, |files| match stub(tool.name) {
            Some(p) => {
                let [stdin, out, err] = files.map(File::try_clone);
                let mut c = Command::new(p);
                c.args(&args).envs(env);
                c.stdin(stdin?).stdout(out?).stderr(err?);
                let st = fleet_base::status(&mut c)?;
                Ok(st
                    .code()
                    .unwrap_or_else(|| 128 + st.signal().unwrap_or_default()))
            }
            None => in_world(&env, files, || (tool.main)(&args)),
        })
    }
}

/// Which stream of a [`Local`] goes to this process's own as it is written.
pub enum Seen {
    Err,
    Out,
}

/// A function of this crate run as a call is: its streams kept as a tool's verb's are, the variables set for it
/// alone, its stdin (empty unless given). Under a test it answers from the script as the call LINE of the program
/// NAME, and runs only when no rule matches, as a tool's verb does.
pub struct Local<'a> {
    #[cfg_attr(not(test), allow(dead_code))]
    name: &'static str,
    #[cfg_attr(not(test), allow(dead_code))]
    line: Vec<String>,
    body: Box<dyn FnOnce() -> i32 + 'a>,
    env: Vec<(&'static str, String)>,
    stdin: Option<String>,
}

/// BODY as a call of NAME with the words LINE, not yet run.
pub fn local<'a>(
    name: &'static str,
    line: Vec<String>,
    body: impl FnOnce() -> i32 + 'a,
) -> Local<'a> {
    Local {
        name,
        line,
        body: Box::new(body),
        env: Vec::new(),
        stdin: None,
    }
}

impl Local<'_> {
    pub fn env(mut self, key: &'static str, value: &str) -> Self {
        self.env.push((key, value.into()));
        self
    }

    pub fn stdin(mut self, text: &str) -> Self {
        self.stdin = Some(text.into());
        self
    }

    /// [`Call::run`].
    pub fn run(self) -> Ran {
        self.ran(false, Stderr::Kept).unwrap_or_else(unstarted)
    }

    /// Run it with the stream SEEN written to this process's as the body goes, the other kept: stderr as
    /// [`Call::run_shown`]; stdout for a wait that says where it is, whose last word is why it failed.
    pub fn run_seen(self, seen: Seen) -> Ran {
        match seen {
            Seen::Err => self.ran(false, Stderr::Shown).map_err(unstarted_shown),
            Seen::Out => self.ran(true, Stderr::Kept).map_err(unstarted),
        }
        .unwrap_or_else(|r| r)
    }

    fn ran(self, live: bool, to: Stderr) -> io::Result<Ran> {
        #[cfg(test)]
        if let Some(r) = fleet_base::test_util::calls::answer(self.name, &self.line) {
            return Ok(scripted(r, live, to));
        }
        let Local {
            body, env, stdin, ..
        } = self;
        capture(stdin.as_deref(), live, to, |files| {
            in_world(&env, files, body)
        })
    }
}

/// BODY run with 0, 1 and 2 on FILES and each of ENV set, all put back after; 101 when it panicked.
fn in_world(
    env: &[(&str, String)],
    files: [&File; 3],
    body: impl FnOnce() -> i32,
) -> io::Result<i32> {
    let _world = World::enter(env, files)?;
    Ok(std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).map_or(101, |rc| rc & 0xff))
}

/// What RUN left with STDIN on its 0 and its stdout and stderr where LIVE and TO send them.
fn capture(
    stdin: Option<&str>,
    live: bool,
    to: Stderr,
    run: impl FnOnce([&File; 3]) -> io::Result<i32>,
) -> io::Result<Ran> {
    let stdin = match stdin {
        None => File::open("/dev/null")?,
        Some(t) => {
            let mut f = scratch()?;
            f.write_all(t.as_bytes())?;
            f.rewind()?;
            f
        }
    };
    let out: File = if live {
        io::stdout().flush()?;
        io::stdout().as_fd().try_clone_to_owned()?.into()
    } else {
        scratch()?
    };
    // One open file for both keeps one offset, so the streams interleave as they were written.
    let err = match to {
        Stderr::Kept => scratch()?,
        Stderr::Joined => out.try_clone()?,
        Stderr::Shown => io::stderr().as_fd().try_clone_to_owned()?.into(),
    };
    let rc = run([&stdin, &out, &err])?;
    Ok(Ran {
        rc,
        out: if live { String::new() } else { text(out)? },
        err: match to {
            Stderr::Kept => text(err)?,
            Stderr::Joined | Stderr::Shown => String::new(),
        },
    })
}

/// A scripted answer (`test_util::calls`) as the call would have left it: a live call's stdout and a shown call's
/// stderr are written, a joined call's stderr follows its stdout.
#[cfg(test)]
fn scripted(r: fleet_base::test_util::calls::Reply, live: bool, to: Stderr) -> Ran {
    let mut out = r.out;
    if live {
        print!("{out}");
        out.clear();
    }
    let err = match to {
        Stderr::Kept => r.err,
        Stderr::Joined => {
            out.push_str(&r.err);
            String::new()
        }
        Stderr::Shown => {
            eprint!("{}", r.err);
            String::new()
        }
    };
    Ran { rc: r.rc, out, err }
}

fn unstarted(e: io::Error) -> Ran {
    Ran {
        rc: 127,
        out: String::new(),
        err: format!("the call could not start: {e}\n"),
    }
}

/// [`unstarted`], its line also on this process's stderr, as a shown call's would be.
fn unstarted_shown(e: io::Error) -> Ran {
    let r = unstarted(e);
    eprint!("{}", r.err);
    r
}

/// The program a test put in the tool's place: `$FLEET_TOOL_STUBS/<name>`, the seam bats stubs answer
/// a call through (tests/integ/fleet_shepherd/common.bash sets it). Unset outside the tests.
pub(crate) fn stub(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(std::env::var_os("FLEET_TOOL_STUBS")?).join(name);
    p.is_file().then_some(p)
}

/// An open file in memory, only this process's to read. No directory has to exist or have room for
/// it: a pass can outlive its TMPDIR, and a call that cannot start reads as a queue with no such item.
#[cfg(target_os = "linux")]
fn scratch() -> io::Result<File> {
    use std::ffi::CStr;
    use std::os::fd::FromRawFd;
    const NAME: &CStr = c"fleet-kept";
    // SAFETY: NAME is a C string for the whole program, and the call keeps no pointer to it.
    match unsafe { memfd_create(NAME.as_ptr(), MFD_CLOEXEC) } {
        -1 => Err(io::Error::last_os_error()),
        // SAFETY: the kernel just opened it for this call, so nothing else owns it.
        fd => Ok(unsafe { File::from_raw_fd(fd) }),
    }
}

/// Where there is no memfd (macOS): a file in the temp dir, unlinked as soon as it opens, so it is
/// still only this process's and leaves nothing behind; here the temp dir must exist and have room.
#[cfg(not(target_os = "linux"))]
fn scratch() -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("fleet-kept.{}.{n}", std::process::id()));
    // std opens it close-on-exec, as MFD_CLOEXEC does the memfd.
    let f = File::options()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600) // mechanism: owner-only, so no other user opens it before the unlink
        .open(&path)?;
    std::fs::remove_file(&path)?;
    Ok(f)
}

fn text(mut f: File) -> io::Result<String> {
    let mut b = Vec::new();
    f.rewind()?;
    f.read_to_end(&mut b)?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

/// The process's own stdin, stdout, stderr and environment, put back when dropped.
struct World {
    stdio: [OwnedFd; 3],
    env: Vec<(OsString, OsString)>,
    exported: fleet_base::exported::Snapshot,
}

impl World {
    #[allow(
        clippy::disallowed_methods,
        reason = "a verb run in this process gets its variables as a program would; no other thread runs (module doc)"
    )]
    fn enter(env: &[(&str, String)], files: [&File; 3]) -> io::Result<World> {
        io::stdout().flush()?;
        let own = World {
            stdio: [
                io::stdin().as_fd().try_clone_to_owned()?,
                io::stdout().as_fd().try_clone_to_owned()?,
                io::stderr().as_fd().try_clone_to_owned()?,
            ],
            env: std::env::vars_os().collect(),
            exported: fleet_base::exported::snapshot(),
        };
        for (to, f) in (0..).zip(files) {
            point(f, to)?;
        }
        for (k, v) in env {
            // SAFETY: no other thread runs during a kept call (module doc).
            unsafe { std::env::set_var(k, v) };
        }
        Ok(own)
    }
}

impl Drop for World {
    #[allow(
        clippy::disallowed_methods,
        reason = "puts back what the verb changed; no other thread runs (module doc)"
    )]
    fn drop(&mut self) {
        let _ = io::stdout().flush();
        fleet_base::exported::restore(self.exported.clone());
        for (to, f) in (0..).zip(&self.stdio) {
            let _ = point(f, to);
        }
        for (k, _) in std::env::vars_os() {
            if !self.env.iter().any(|(own, _)| *own == k) {
                // SAFETY: no other thread runs during a kept call (module doc).
                unsafe { std::env::remove_var(k) };
            }
        }
        for (k, v) in &self.env {
            if std::env::var_os(k).as_ref() != Some(v) {
                // SAFETY: no other thread runs during a kept call (module doc).
                unsafe { std::env::set_var(k, v) };
            }
        }
    }
}

/// Make descriptor `to` the file `from` has open.
fn point(from: &impl AsRawFd, to: i32) -> io::Result<()> {
    // SAFETY: both are open descriptors of this process: `from` is borrowed for the call, and `to`
    // is 0, 1 or 2, which Rust's runtime opens at start and nothing here closes.
    match unsafe { dup2(from.as_raw_fd(), to) } {
        -1 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tool that writes on both streams, itself and through a child, reads its stdin and its
    /// variable, changes the environment, and ends as its first argument says.
    #[allow(
        clippy::disallowed_methods,
        reason = "the verb changes the environment, which the call must put back"
    )]
    fn main(args: &[String]) -> i32 {
        println!("own {}", std::env::var("KEPT_ONE").unwrap_or_default());
        eprintln!("own err");
        let mut c = Command::new("sh");
        c.args(["-c", "echo child; echo child err >&2; cat"]);
        assert!(fleet_base::status(&mut c).unwrap().success());
        // SAFETY: the test runs alone in a process of its own.
        unsafe { std::env::remove_var("KEPT_OWN") };
        // SAFETY: the test runs alone in a process of its own.
        unsafe { std::env::set_var("KEPT_NEW", "1") };
        fleet_base::exported::unset("KEPT_EXPORTED");
        fleet_base::exported::set("KEPT_EXPORTED_NEW", "1");
        print!("no newline");
        match args[0].as_str() {
            "nest" => TOOL.call(&["3"]).run().rc,
            "panic" => panic!("the verb died"),
            n => n.parse().unwrap(),
        }
    }
    const TOOL: Tool = Tool::new("kept", main);

    /// The whole contract, in a process of its own: the harness's other tests print on the same
    /// descriptors. Run by the test below.
    #[test]
    #[ignore = "run alone by a_call_is_kept_and_the_process_is_as_it_was"]
    #[allow(
        clippy::disallowed_methods,
        reason = "the test runs alone in a process of its own"
    )]
    fn alone() {
        // SAFETY: the test runs alone in a process of its own.
        unsafe { std::env::set_var("KEPT_OWN", "own") };
        // SAFETY: the test runs alone in a process of its own.
        unsafe { std::env::set_var("TMPDIR", "/no/such/dir") };
        fleet_base::exported::set("KEPT_EXPORTED", "own");
        let r = TOOL.call(&["7"]).env("KEPT_ONE", "1").stdin("in\n").run();
        assert_eq!(r.rc, 7);
        assert_eq!(r.out, "own 1\nchild\nin\nno newline");
        assert_eq!(r.err, "own err\nchild err\n");
        assert_eq!(std::env::var("KEPT_OWN").as_deref(), Ok("own"));
        assert!(std::env::var_os("KEPT_ONE").is_none());
        assert!(std::env::var_os("KEPT_NEW").is_none());
        assert_eq!(
            fleet_base::exported::var_os("KEPT_EXPORTED").unwrap(),
            "own"
        );
        assert!(fleet_base::exported::var_os("KEPT_EXPORTED_NEW").is_none());

        let r = TOOL.call(&["0"]).run_both();
        assert_eq!(r.out, "own \nown err\nchild\nchild err\nno newline");

        // A function run as a call is kept the same, its borrows and all.
        let code = String::from("4");
        let r = local("kept", Vec::new(), || main(std::slice::from_ref(&code)))
            .env("KEPT_ONE", "2")
            .stdin("fn\n")
            .run();
        assert_eq!(r.rc, 4);
        assert_eq!(r.out, "own 2\nchild\nfn\nno newline");
        assert_eq!(r.err, "own err\nchild err\n");
        assert!(std::env::var_os("KEPT_ONE").is_none());

        let r = TOOL.call(&["nest"]).run();
        assert_eq!((r.rc, r.out.as_str()), (3, "own \nchild\nno newline"));

        let r = TOOL.call(&["panic"]).run();
        assert_eq!(r.rc, 101);
        assert!(r.err.contains("the verb died"), "{}", r.err);

        let r = TOOL.call(&["5"]).env("KEPT_ONE", "shown").run_shown();
        assert_eq!((r.rc, r.err.as_str()), (5, ""));
        assert_eq!(r.out, "own shown\nchild\nno newline");

        // stdout live, stderr kept: the path Local::run_seen(Seen::Out) takes
        let r = TOOL
            .call(&["6"])
            .env("KEPT_ONE", "live")
            .ran(true, Stderr::Kept)
            .unwrap_or_else(unstarted);
        assert_eq!((r.rc, r.out.as_str()), (6, ""));
        assert_eq!(r.err, "own err\nchild err\n");

        println!("the process's own stdout");
        eprintln!("the process's own stderr");
    }

    #[test]
    fn a_call_is_kept_and_the_process_is_as_it_was() {
        let mut c = Command::new(fleet_base::checkout::own_exe().unwrap());
        c.args(["--exact", "kept::tests::alone", "--ignored"])
            .args(["--nocapture", "--test-threads=1"])
            .env_remove("FLEET_TOOL_STUBS");
        let o = fleet_base::output(&mut c).unwrap();
        let (out, err) = (
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr),
        );
        assert!(o.status.success(), "{out}\n{err}");
        assert!(out.contains("1 passed"), "it ran: {out}");
        assert!(out.contains("the process's own stdout"), "{out}");
        assert!(err.contains("the process's own stderr"), "{err}");
        // the live call wrote its stdout here; the kept ones did not.
        assert_eq!(
            out.matches("own live\nchild\nno newline").count(),
            1,
            "{out}"
        );
        assert_eq!(out.matches("child").count(), 1, "{out}");
        // run_shown's one call wrote its stderr here; the kept ones did not.
        assert_eq!(err.matches("own err\nchild err\n").count(), 1, "{err}");
        assert_eq!(err.matches("child").count(), 1, "{err}");
    }
}
