//! A test's terminal for `agent-land unjam`, held by the thread: the lines the run says, the y/N answer, the caller and
//! a signal caught once a named PR's merge call returns, in place of stdout and stderr, stdin, `agent-panel caller`
//! and a real Ctrl-C. A thread that holds none runs on the real ones.

use std::cell::RefCell;

use crate::store::caller::Caller;

#[derive(Default)]
struct State {
    said: Vec<String>,
    answer: String,
    caller: String,
    signal_at: Option<(String, i32)>,
    signal: Option<i32>,
}

thread_local! {
    static HELD: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// The terminal this thread's run talks to, until it drops.
pub(crate) struct Term(());

impl Term {
    /// CALLER is `agent-panel caller --json`'s answer; ANSWER the line typed at the y/N, None for a closed stdin.
    pub(crate) fn new(caller: &str, answer: Option<&str>) -> Term {
        let st = State {
            caller: caller.into(),
            answer: answer.unwrap_or_default().into(),
            ..State::default()
        };
        HELD.with(|h| *h.borrow_mut() = Some(st));
        Term(())
    }

    /// SIGNAL is caught as the merge call of PR N returns.
    pub(crate) fn signal_at(self, n: &str, signal: i32) -> Term {
        HELD.with(|h| {
            if let Some(st) = h.borrow_mut().as_mut() {
                st.signal_at = Some((n.into(), signal));
            }
        });
        self
    }

    /// Every line said so far, stdout and stderr in order.
    pub(crate) fn said(&self) -> Vec<String> {
        HELD.with(|h| {
            h.borrow()
                .as_ref()
                .map(|s| s.said.clone())
                .unwrap_or_default()
        })
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        HELD.with(|h| *h.borrow_mut() = None);
    }
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    HELD.with(|h| h.borrow_mut().as_mut().map(f))
}

pub(super) fn held() -> bool {
    with(|_| ()).is_some()
}

/// Whether LINE was said to a held terminal.
pub(super) fn said(line: &str) -> bool {
    with(|st| st.said.push(line.into())).is_some()
}

pub(super) fn caller() -> Option<Caller> {
    with(|st| Caller::parse(&st.caller))
}

/// The line typed at the y/N; "" for a closed stdin.
pub(super) fn answer() -> Option<String> {
    with(|st| st.answer.clone())
}

pub(super) fn signal() -> Option<Option<i32>> {
    with(|st| st.signal)
}

/// PR N's merge call returned.
pub(super) fn merged(n: &str) {
    with(|st| {
        if let Some((at, sig)) = &st.signal_at {
            if at == n {
                st.signal = Some(*sig);
            }
        }
    });
}

/// The run cleans up: no signal stops a step of it.
pub(super) fn ending() {
    with(|st| st.signal = None);
}
