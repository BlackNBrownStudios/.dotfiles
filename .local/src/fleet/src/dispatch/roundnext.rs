//! What a kick waits for beside its round's launches (queue.sh round_next): the first of them to end,
//! or a move of the wake file. Why not bash's `wait -n`: it scans for a child already ended and then
//! blocks, so one that ends in between is reaped unseen, and beside a watch that never ends without a
//! wake it waited for good (bash 5.2 and 5.3, ar-11333). A pidfd stays readable once its process has
//! ended, so none is missed.
//!
//! Its `fleet-dispatch store` op (cli.rs routes each call to this table):
//! round-next --of SHELL --wake FILE --served MTIME PID...   block until a child of the shell SHELL has ended or FILE's mtime is not MTIME (as `stat -c %y` prints it, empty for no file), and print `wake` and each ended PID, one a line; nothing when SHELL itself ended (queue.sh round_next)

use super::op::{text_out, Ops};
#[cfg(target_os = "linux")]
use crate::procs::ppid_of;
use fleet_base::call::{need, say, Call};
#[cfg(target_os = "linux")]
use fleet_base::clock::local_iso;
#[cfg(target_os = "linux")]
use fleet_base::signals::{poll, PollFd};
#[cfg(target_os = "linux")]
use std::ffi::{c_char, CString, OsStr};
#[cfg(target_os = "linux")]
use std::fs::File;
use std::io;
#[cfg(target_os = "linux")]
use std::io::Read;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, FromRawFd};
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStrExt;
#[cfg(target_os = "linux")]
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[cfg(target_os = "linux")]
extern "C" {
    fn syscall(number: i64, ...) -> i64;
    fn inotify_init1(flags: i32) -> i32;
    fn inotify_add_watch(fd: i32, path: *const c_char, mask: u32) -> i32;
}

#[cfg(target_os = "linux")]
const SYS_PIDFD_OPEN: i64 = 434; // mechanism: the kernel's number for it, the same on every architecture
#[cfg(target_os = "linux")]
const POLLIN: i16 = 1; // mechanism: the kernel's flag bit, asm-generic/poll.h
#[cfg(target_os = "linux")]
const ESRCH: i32 = 3; // mechanism: the kernel's errno for no such process
#[cfg(target_os = "linux")]
const IN_FLAGS: i32 = 0o2_004_000; // mechanism: IN_CLOEXEC | IN_NONBLOCK, linux/inotify.h
                                   // No create event: a new wake file's write is a close_write, and the create before it would serve an empty file.
#[cfg(target_os = "linux")]
const IN_WRITTEN: u32 = 0x8 | 0x80; // mechanism: IN_CLOSE_WRITE | IN_MOVED_TO, linux/inotify.h
#[cfg(target_os = "linux")]
const EVENT_HEAD: usize = 16; // mechanism: struct inotify_event before its name, linux/inotify.h
#[cfg(target_os = "linux")]
const EVENTS: usize = 4096; // mechanism: a read's buffer, room for more than one longest event

const FLAGS: &[&str] = &["--of", "--wake", "--served"];
pub(crate) const OPS: &Ops = &[("round-next", FLAGS, usize::MAX, op)];

fn op(c: &Call) -> Result<i32, String> {
    let shell = pid(need(c, "--of")?)?;
    let wake = Path::new(need(c, "--wake")?);
    let served = need(c, "--served")?;
    let pids = c
        .words
        .iter()
        .map(|w| pid(w))
        .collect::<Result<Vec<_>, _>>()?;
    if pids.is_empty() {
        return Err("round-next: no pid to wait on".into());
    }
    match next(shell, &pids, wake, served) {
        Ok(next) => Ok(text_out(&next.join("\n"))),
        Err(e) => {
            say("fleet-dispatch", &format!("round-next: cannot watch: {e}"));
            Ok(2)
        }
    }
}

/// Only Linux has pidfd_open and inotify, which this waits on, so macOS reports it cannot watch (op says so, exit 2)
/// rather than poll: the dispatcher kicks run on Linux hosts, and the mac-mini builds this crate and runs none.
#[cfg(not(target_os = "linux"))]
fn next(_: i32, _: &[i32], _: &Path, _: &str) -> io::Result<Vec<String>> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "pidfd and inotify exist only on Linux",
    ))
}

fn pid(word: &str) -> Result<i32, String> {
    word.parse()
        .ok()
        .filter(|p| *p > 0)
        .ok_or_else(|| format!("round-next: no pid {word}"))
}

#[cfg(target_os = "linux")]
fn next(shell: i32, pids: &[i32], wake: &Path, served: &str) -> io::Result<Vec<String>> {
    let Some(parent) = open(shell)? else {
        return Ok(Vec::new());
    };
    let mut watch = watch(wake)?;
    let mut running = Vec::new();
    let mut gone = Vec::new();
    for &p in pids {
        // The parent is read once the pidfd holds the process: a pid the shell has reaped may be another's by now.
        match open(p)?.filter(|_| child_of(shell, p)) {
            Some(fd) => running.push((p, fd)),
            None => gone.push(p),
        }
    }
    let mut fds: Vec<PollFd> = [&parent, &watch]
        .into_iter()
        .chain(running.iter().map(|(_, fd)| fd))
        .map(|fd| PollFd {
            fd: fd.as_raw_fd(),
            events: POLLIN,
            revents: 0,
        })
        .collect();
    // The first look never blocks, and reads the wake file with the watch armed: a wake before it is not lost.
    let mut look = true;
    loop {
        wait(&mut fds, if look { 0 } else { -1 })?;
        let written = written(&mut watch, wake)?;
        let mut next = Vec::new();
        if (look || written) && mtime(wake) != served {
            next.push("wake".to_string());
        }
        next.extend(gone.iter().map(i32::to_string));
        let ended = running
            .iter()
            .zip(&fds[2..])
            .filter(|(_, f)| f.revents != 0);
        next.extend(ended.map(|((p, _), _)| p.to_string()));
        if !next.is_empty() || fds[0].revents != 0 {
            return Ok(next);
        }
        look = false;
    }
}

#[cfg(target_os = "linux")]
fn wait(fds: &mut [PollFd], timeout: i32) -> io::Result<()> {
    // SAFETY: fds is a live array of that many pollfd, and each fd in it stays open past the call.
    while unsafe { poll(fds.as_mut_ptr(), fds.len() as u64, timeout) } == -1 {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
/// A handle on the process, None when there is none of that pid (it ended and was reaped).
fn open(pid: i32) -> io::Result<Option<File>> {
    // SAFETY: the call takes a pid and flags by value, and the kernel opens the fd for this call alone.
    match unsafe { syscall(SYS_PIDFD_OPEN, i64::from(pid), 0_i64) } {
        -1 => match io::Error::last_os_error() {
            e if e.raw_os_error() == Some(ESRCH) => Ok(None),
            e => Err(e),
        },
        // SAFETY: as above, nothing else owns it.
        fd => Ok(Some(unsafe { File::from_raw_fd(fd as i32) })),
    }
}

#[cfg(target_os = "linux")]
fn child_of(shell: i32, pid: i32) -> bool {
    ppid_of(Path::new("/proc"), &pid.to_string()).is_some_and(|p| p == shell.to_string())
}

#[cfg(target_os = "linux")]
/// An inotify watch on the wake file's directory: the file may not be there yet, or be moved into place.
fn watch(wake: &Path) -> io::Result<File> {
    let dir = CString::new(wake.parent().unwrap_or(wake).as_os_str().as_bytes())?;
    // SAFETY: the kernel opens the fd for this call alone, and dir is a C string that outlives the second call.
    unsafe {
        let fd = inotify_init1(IN_FLAGS);
        if fd == -1 {
            return Err(io::Error::last_os_error());
        }
        let watch = File::from_raw_fd(fd);
        match inotify_add_watch(fd, dir.as_ptr(), IN_WRITTEN) {
            -1 => Err(io::Error::last_os_error()),
            _ => Ok(watch),
        }
    }
}

#[cfg(target_os = "linux")]
/// Read every event waiting; true when one was the wake file's, or events were dropped (no watch's, -1).
fn written(watch: &mut File, wake: &Path) -> io::Result<bool> {
    let mut buf = [0; EVENTS];
    let mut found = false;
    loop {
        let mut left = match watch.read(&mut buf) {
            Ok(n) => &buf[..n],
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(found),
            Err(e) => return Err(e),
        };
        while let Some((head, rest)) = left.split_at_checked(EVENT_HEAD) {
            let word = |at: usize| {
                i32::from_ne_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]])
            };
            let (name, rest) = rest.split_at((word(12) as usize).min(rest.len()));
            let name = name.split(|b| *b == 0).next().unwrap_or_default();
            found |= word(0) == -1 || Some(OsStr::from_bytes(name)) == wake.file_name();
            left = rest;
        }
    }
}

#[cfg(target_os = "linux")]
/// The file's mtime as `stat -c %y` prints it (dispatch-wake.sh dispatch_wake_mtime), empty for none.
fn mtime(file: &Path) -> String {
    let Ok(m) = file.metadata() else {
        return String::new();
    };
    let at = local_iso(m.mtime());
    let (day, clock, zone) = (&at[..10], &at[11..19], &at[19..]);
    format!("{day} {clock}.{:09} {zone}", m.mtime_nsec())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, UNIX_EPOCH};

    /// A child of this process that ends when its stdin closes.
    fn child() -> Child {
        fleet_base::spawn(Command::new("cat").stdin(Stdio::piped())).unwrap()
    }
    fn id(c: &Child) -> i32 {
        c.id() as i32
    }
    fn me() -> i32 {
        std::process::id() as i32
    }

    /// A wake file of the test's own in a fresh directory, not yet written.
    fn wake(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("round-next-{tag}-{}", me()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(".wake")
    }
    /// Write the file with an mtime of its own: two writes in one clock tick may get the same one.
    fn write(file: &Path, at: u64) {
        let mut f = File::create(file).unwrap();
        f.write_all(b"x").unwrap();
        f.set_modified(UNIX_EPOCH + Duration::from_secs(at))
            .unwrap();
    }
    /// Wait for the write's event: a child another test forks holds the file open until its exec, and the
    /// kernel says a file was closed only once the last holder has closed it.
    fn until_written(watching: &mut File, wake: &Path) {
        while !written(watching, wake).unwrap() {
            let fd = watching.as_raw_fd();
            wait(
                &mut [PollFd {
                    fd,
                    events: POLLIN,
                    revents: 0,
                }],
                -1,
            )
            .unwrap();
        }
    }
    fn done(wake: &Path) {
        std::fs::remove_dir_all(wake.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_child_that_ended_before_the_call_is_named_reaped_or_not() {
        let w = wake("ended");
        let mut live = child();
        let mut reaped = child();
        reaped.wait().unwrap();
        let pids = [id(&live), id(&reaped)];
        assert_eq!(
            next(me(), &pids, &w, "").unwrap(),
            [id(&reaped).to_string()]
        );
        let mut zombie = child();
        drop(zombie.stdin.take());
        // Blocks until it has ended; the second call finds it ended and not yet reaped.
        let pids = [id(&live), id(&zombie)];
        for _ in 0..2 {
            assert_eq!(
                next(me(), &pids, &w, "").unwrap(),
                [id(&zombie).to_string()]
            );
        }
        zombie.wait().unwrap();
        live.wait().unwrap();
        done(&w);
    }

    #[test]
    #[allow(
        clippy::disallowed_methods,
        reason = "the test renames a file over the watched one"
    )]
    fn a_wake_is_named_moved_before_the_call_or_during_it_and_another_files_write_is_not() {
        let w = wake("moved");
        let mut live = child();
        let pids = [id(&live)];
        let mut watching = watch(&w).unwrap();
        write(&w.with_file_name("other"), 1);
        assert!(!written(&mut watching, &w).unwrap());
        write(&w, 2);
        until_written(&mut watching, &w);
        assert_eq!(next(me(), &pids, &w, "").unwrap(), ["wake"]);
        let served = mtime(&w);
        std::fs::rename(w.with_file_name("other"), &w).unwrap();
        until_written(&mut watching, &w);
        assert_eq!(next(me(), &pids, &w, &served).unwrap(), ["wake"]);
        let served_now = mtime(&w);
        std::thread::scope(|s| {
            let call = s.spawn(|| next(me(), &pids, &w, &served_now).unwrap());
            // Before the call's watch or after it, the write is seen: the mtime is read with the watch armed.
            write(&w, 3);
            assert_eq!(call.join().unwrap(), ["wake"]);
        });
        live.wait().unwrap();
        done(&w);
    }

    #[test]
    fn a_pid_that_is_no_child_reads_as_ended_and_a_shell_that_is_gone_ends_the_wait() {
        let w = wake("gone");
        assert_eq!(next(me(), &[1], &w, "").unwrap(), ["1"]);
        let mut shell = child();
        shell.wait().unwrap();
        assert!(next(id(&shell), &[me()], &w, "").unwrap().is_empty());
        done(&w);
    }

    #[test]
    fn the_mtime_reads_as_stat_prints_it() {
        let w = wake("stat");
        assert_eq!(mtime(&w), "");
        std::fs::write(&w, "x").unwrap();
        let stat = fleet_base::output(Command::new("stat").args(["-c", "%y"]).arg(&w)).unwrap();
        assert_eq!(
            mtime(&w),
            String::from_utf8(stat.stdout).unwrap().trim_end()
        );
        done(&w);
    }
}
