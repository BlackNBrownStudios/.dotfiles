//! One y/N at the human's terminal.

use std::io::{BufRead, Write};
use std::os::fd::{AsFd, AsRawFd};

extern "C" {
    fn tcflush(fd: i32, action: i32) -> i32;
}

/// tcflush's "drop what was received but not read" (termios.h).
#[cfg(target_os = "linux")]
const TCIFLUSH: i32 = 0; // mechanism: Linux termios.h
#[cfg(not(target_os = "linux"))]
const TCIFLUSH: i32 = 1; // mechanism: macOS and BSD termios.h

/// One y/N on stdin and stdout; no answer is no. Keys typed before the prompt shows are dropped, so an Enter pressed while
/// the caller loaded does not answer it (ar-12945).
pub fn yes(question: &str) -> bool {
    let stdin = std::io::stdin();
    yes_at(question, &stdin, &mut stdin.lock(), &mut std::io::stdout())
}

/// `yes` on a given terminal: TTY is the fd whose unread input is dropped, INPUT reads it and OUT shows the prompt.
fn yes_at(
    question: &str,
    tty: impl AsFd,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> bool {
    // SAFETY: tcflush(3) takes an fd the borrow keeps open and a constant; on a pipe or file it fails with ENOTTY,
    // and there is no typed-ahead input to drop.
    unsafe { tcflush(tty.as_fd().as_raw_fd(), TCIFLUSH) };
    let _ = write!(out, "{question} [y/N] ");
    let _ = out.flush();
    let mut line = String::new();
    let _ = input.read_line(&mut line);
    matches!(line.trim(), "y" | "Y" | "yes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;
    use std::fs::File;
    use std::io::{BufReader, Read};
    use std::os::fd::FromRawFd;
    use std::os::raw::c_char;

    extern "C" {
        fn posix_openpt(flags: i32) -> i32;
        fn grantpt(fd: i32) -> i32;
        fn unlockpt(fd: i32) -> i32;
        fn ptsname(fd: i32) -> *const c_char;
    }

    const O_RDWR: i32 = 2; // mechanism: fcntl.h, the same on Linux and macOS

    /// A fresh pty: its master, and its slave as the terminal the prompt runs on (canonical mode, echo on).
    fn pty() -> (File, File) {
        // SAFETY: plain libc calls on the fd posix_openpt returned; ptsname's string is copied before any other pty call.
        unsafe {
            let m = posix_openpt(O_RDWR);
            assert!(m >= 0, "posix_openpt failed");
            assert_eq!(grantpt(m), 0);
            assert_eq!(unlockpt(m), 0);
            let name = CStr::from_ptr(ptsname(m)).to_str().unwrap().to_owned();
            let master = File::from_raw_fd(m);
            let slave = File::options().read(true).write(true).open(name).unwrap();
            (master, slave)
        }
    }

    /// Read the master until NEEDLE shows: the event that the terminal took the input or wrote the prompt.
    fn wait_for(master: &mut File, needle: &[u8]) {
        let mut seen = Vec::new();
        let mut buf = [0u8; 256];
        while !seen.windows(needle.len()).any(|w| w == needle) {
            let n = master.read(&mut buf).unwrap();
            assert!(n > 0, "pty closed before {needle:?}");
            seen.extend_from_slice(&buf[..n]);
        }
    }

    /// Type EARLY before the prompt shows and LATE after it; what the prompt answers.
    fn answer(early: &[u8], late: &[u8]) -> bool {
        let (mut master, slave) = pty();
        master.write_all(early).unwrap();
        // The echo is the line discipline saying the early keys sit in the slave's input queue.
        wait_for(&mut master, b"\n");
        let asked = std::thread::spawn(move || {
            let mut input = BufReader::new(&slave);
            yes_at("Merge #1 now?", &slave, &mut input, &mut &slave)
        });
        wait_for(&mut master, b"[y/N] ");
        master.write_all(late).unwrap();
        asked.join().unwrap()
    }

    #[test]
    fn keys_typed_before_the_prompt_shows_do_not_answer_it() {
        assert!(answer(b"\n", b"y\n"), "an early Enter answered no");
        assert!(!answer(b"y\n", b"\n"), "an early y answered yes");
    }
}
