//! HUP, INT and TERM noted instead of fatal: a run with something to end or restore calls `catch`,
//! reads `received` where it can stop, and cleans up on its own way out.

use std::sync::atomic::{AtomicI32, Ordering};

const SIGHUP: i32 = 1; // mechanism: the signal numbers, the same on Linux and macOS
const SIGINT: i32 = 2; // mechanism: the signal numbers, the same on Linux and macOS
const SIGTERM: i32 = 15; // mechanism: the signal numbers, the same on Linux and macOS

static RECEIVED: AtomicI32 = AtomicI32::new(0);
/// The process group to end when a signal arrives, or 0.
static GROUP: AtomicI32 = AtomicI32::new(0);

extern "C" {
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
    fn kill(pid: i32, sig: i32) -> i32;
}

/// End the group with TERM, not KILL, so a git in it removes its lock files.
fn end_group() {
    let group = GROUP.load(Ordering::SeqCst);
    if group > 0 {
        // SAFETY: kill(2) takes two integers and is async-signal-safe.
        unsafe { kill(-group, SIGTERM) };
    }
}

extern "C" fn on_signal(sig: i32) {
    RECEIVED.store(sig, Ordering::SeqCst);
    end_group();
}

pub fn catch() {
    for sig in [SIGHUP, SIGINT, SIGTERM] {
        // SAFETY: the handler only touches atomics and calls kill(2).
        unsafe { signal(sig, on_signal) };
    }
}

/// The last signal caught, None while none was.
pub fn received() -> Option<i32> {
    Some(RECEIVED.load(Ordering::SeqCst)).filter(|s| *s != 0)
}

/// End process group `group` on a signal, at once when one has already landed.
pub fn end_on_signal(group: i32) {
    GROUP.store(group, Ordering::SeqCst);
    if received().is_some() {
        end_group();
    }
}

/// The group is gone: a later signal ends nothing.
pub fn release_group() {
    GROUP.store(0, Ordering::SeqCst);
}
