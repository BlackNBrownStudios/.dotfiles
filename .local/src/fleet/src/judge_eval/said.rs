//! judge-eval's word to whoever runs it: stderr from the command line, or, inside `kept`, a list
//! handed back to an in-process caller (hub-core), whose stderr may be a terminal UI's screen.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};

type Sink = Arc<Mutex<Vec<String>>>;

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

/// `judge-eval: <msg>` on stderr, or kept when this thread runs inside `kept`.
pub(crate) fn say(msg: &str) {
    match SINK.with(|s| s.borrow().clone()) {
        Some(k) => k
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(msg.to_string()),
        None => crate::call::say(super::TOOL, msg),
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
pub(crate) fn kept<T>(f: impl FnOnce() -> T) -> (T, Vec<String>) {
    let sink = Sink::default();
    let _restore = Restore(SINK.with(|s| s.replace(Some(sink.clone()))));
    let out = f();
    let said = std::mem::take(&mut *sink.lock().unwrap_or_else(PoisonError::into_inner));
    (out, said)
}

/// `f`, to run on another thread with this thread's sink.
pub(crate) fn carried<R>(f: impl FnOnce() -> R + Send) -> impl FnOnce() -> R + Send {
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
            say("one");
            std::thread::scope(|s| {
                s.spawn(carried(|| say("two")));
            });
        });
        assert_eq!(said, ["one", "two"]);
        assert!(SINK.with(|s| s.borrow().is_none()));
    }
}
