//! A caught signal is only recorded, so a run stops at its next step and its drops still clean up.
//! A handler, not SIG_IGN, which a child would inherit: `timeout` signals the whole group, so a
//! running child dies and this process lives.

use std::sync::atomic::{AtomicI32, Ordering};

/// The same numbers on Linux and macOS.
pub const SIGHUP: i32 = 1; // mechanism: the signal number
pub const SIGINT: i32 = 2; // mechanism: the signal number
pub const SIGTERM: i32 = 15; // mechanism: the signal number

static CAUGHT: AtomicI32 = AtomicI32::new(0);

extern "C" fn record(n: i32) {
    CAUGHT.store(n, Ordering::SeqCst);
}

extern "C" {
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
}

pub fn catch(signals: &[i32]) {
    for s in signals {
        // SAFETY: the handler only stores to an atomic, which is async-signal-safe.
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
