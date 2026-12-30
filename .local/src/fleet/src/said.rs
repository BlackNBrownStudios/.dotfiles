//! A tool's word to whoever runs it: `<tool>: <msg>` on stderr from the command line, or, inside
//! `kept`, that line in a list handed back to an in-process caller (hub-core), whose stderr may be
//! a terminal UI's screen. Library code that runs in process says through here, never `eprintln!`.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};

type Sink = Arc<Mutex<Vec<String>>>;

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

/// `<tool>: <msg>` on stderr ([`fleet_base::call::say`]), or kept when this thread runs inside `kept`.
pub fn say(tool: &str, msg: &str) {
    match SINK.with(|s| s.borrow().clone()) {
        Some(k) => k
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("{tool}: {msg}")),
        None => fleet_base::call::say(tool, msg),
    }
}

/// Puts the thread's sink back when `kept` ends, a panic included.
struct Restore(Option<Sink>);

impl Drop for Restore {
    fn drop(&mut self) {
        let prev = self.0.take();
        SINK.with(|s| *s.borrow_mut() = prev);
    }
}

/// `f`'s value and everything it said, on this thread and on each thread it starts by `carried`.
pub fn kept<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    let sink = Sink::default();
    let _restore = Restore(SINK.with(|s| s.replace(Some(sink.clone()))));
    let out = f();
    let said = std::mem::take(&mut *sink.lock().unwrap_or_else(PoisonError::into_inner));
    (out, said)
}

/// `f`, to run on another thread with this thread's sink.
pub fn carried<R>(f: impl FnOnce() -> R + Send) -> impl FnOnce() -> R + Send {
    let sink = SINK.with(|s| s.borrow().clone());
    move || {
        let _restore = Restore(SINK.with(|s| s.replace(sink)));
        f()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_kept_call_says_on_its_threads_comes_back_and_nothing_after_it_is_kept() {
        let ((), said) = kept(|| {
            say("t", "one");
            std::thread::scope(|s| {
                s.spawn(carried(|| say("u", "two")));
            });
        });
        assert_eq!(said, ["t: one", "u: two"]);
        assert!(SINK.with(|s| s.borrow().is_none()));
    }
}
