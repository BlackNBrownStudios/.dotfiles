//! A caught signal is only recorded, so a run stops at its next step and its drops still clean up.
//! A handler, not SIG_IGN, which a child would inherit: `timeout` signals the whole group, so a
//! running child dies and this process lives. A child in its own group is not signalled with it:
//! `end_on_signal` names that group, and it gets TERM.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

/// The same numbers on Linux and macOS.
pub const SIGHUP: i32 = 1; // mechanism: the signal number
pub const SIGINT: i32 = 2; // mechanism: the signal number
pub const SIGTERM: i32 = 15; // mechanism: the signal number

static CAUGHT: AtomicI32 = AtomicI32::new(0);
/// The run is cleaning up: a further signal does not cut that short.
static ENDING: AtomicBool = AtomicBool::new(false);
/// The process group to end when a signal arrives, or 0.
static GROUP: AtomicI32 = AtomicI32::new(0);

/// One descriptor poll(2) waits on.
#[repr(C)]
pub(crate) struct PollFd {
    pub(crate) fd: i32,
    pub(crate) events: i16,
    pub(crate) revents: i16,
}

extern "C" {
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
    fn kill(pid: i32, sig: i32) -> i32;
    pub(crate) fn poll(fds: *mut PollFd, count: u64, timeout: i32) -> i32;
}

/// End the group with TERM, not KILL, so a git in it removes its lock files.
fn end_group() {
    let group = GROUP.load(Ordering::SeqCst);
    if group > 0 {
        // SAFETY: kill(2) takes two integers and is async-signal-safe.
        unsafe { kill(-group, SIGTERM) };
    }
}

extern "C" fn record(n: i32) {
    if !ENDING.load(Ordering::SeqCst) {
        CAUGHT.store(n, Ordering::SeqCst);
    }
    end_group();
}

pub fn catch(signals: &[i32]) {
    for s in signals {
        // SAFETY: the handler only touches atomics and calls kill(2).
        unsafe { signal(*s, record) };
    }
}

/// The last signal caught, None while none was.
pub fn caught() -> Option<i32> {
    match CAUGHT.load(Ordering::SeqCst) {
        0 => None,
        n => Some(n),
    }
}

/// The run ends here, and what follows is its cleanup: no signal stops a step of it, one already caught included.
pub fn ending() {
    ENDING.store(true, Ordering::SeqCst);
    CAUGHT.store(0, Ordering::SeqCst);
}

/// Whether a process PID runs, whoever owns it.
pub fn running(pid: i32) -> bool {
    // SAFETY: signal 0 sends nothing; kill(2) only answers.
    pid > 0
        && (unsafe { kill(pid, 0) } == 0
            || std::io::Error::last_os_error().kind() == std::io::ErrorKind::PermissionDenied)
}

/// Wait `d`, less when a signal is caught. `std::thread::sleep` goes on after one; poll(2) returns.
pub fn sleep(d: std::time::Duration) {
    let end = std::time::Instant::now() + d;
    while caught().is_none() {
        let left = end.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() {
            return;
        }
        let ms = left.as_micros().div_ceil(1000).min(i32::MAX as u128) as i32;
        // SAFETY: no descriptors are passed, so poll(2) only waits.
        unsafe { poll(std::ptr::null_mut(), 0, ms) };
    }
}

/// Unwind to the caller's `catch_unwind` once a signal was caught, so the frames between drop and nothing after this
/// step runs. No message: a stop asked for is no panic.
pub fn stop_if_caught() {
    stop_on(caught());
}

/// [`stop_if_caught`] on a signal read elsewhere (a test's scripted one): unwind with N, nothing on None.
pub fn stop_on(caught: Option<i32>) {
    if let Some(n) = caught {
        std::panic::resume_unwind(Box::new(n));
    }
}

/// End process group `group` on a signal, at once when one has already landed.
pub fn end_on_signal(group: i32) {
    GROUP.store(group, Ordering::SeqCst);
    if caught().is_some() {
        end_group();
    }
}

/// The group is gone: a later signal ends nothing.
pub fn release_group() {
    GROUP.store(0, Ordering::SeqCst);
}
