//! Where fleet-bench reads its stdin and writes its stdout and stderr: the process's own, or, inside
//! [`run`], this thread's kept ones. So a store op a verb needs, and a verb hub-core answers
//! (hub.rs), runs here with its output in hand and no fleet-bench is started for it.
//!
//! The capture is this thread's alone. `crate::kept` points the whole process's descriptors at files, which
//! hub-core's threads and the gathering threads of one verb cannot share.

use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::{Arc, Mutex, PoisonError};

/// Where stderr goes inside a [`run`].
#[derive(Clone)]
pub enum Errs {
    /// Where the caller's goes.
    Shown,
    /// Nowhere: bash's `2>/dev/null`.
    Dropped,
    /// `Ran.err`.
    Kept,
}

/// What a run left. A panic is code 101, as a program's.
pub struct Ran {
    pub rc: i32,
    pub out: Vec<u8>,
    pub err: String,
}

/// A thread's stderr: hand it to a thread a verb starts ([`errs`], [`with_errs`]), or what that
/// thread says goes to the process's own.
#[derive(Clone, Default)]
pub enum Sink {
    #[default]
    Process,
    Nowhere,
    Text(Arc<Mutex<String>>),
}

#[derive(Default)]
struct Streams {
    /// A kept run's stdin, taken by its first read, and its stdout; None outside one.
    kept: Option<(Vec<u8>, Vec<u8>)>,
    errs: Sink,
}

thread_local! {
    static HERE: RefCell<Streams> = RefCell::default();
}

/// Puts a thread's streams back as they were, a panic included.
struct Restore(Option<Streams>);

impl Drop for Restore {
    fn drop(&mut self) {
        if let Some(was) = self.0.take() {
            HERE.with(|h| h.replace(was));
        }
    }
}

fn enter(s: Streams) -> Restore {
    Restore(Some(HERE.with(|h| h.replace(s))))
}

/// Runs `f` with `input` on its stdin and its stdout kept. Runs nest.
pub fn run(input: &[u8], to: Errs, f: impl FnOnce() -> i32) -> Ran {
    let text = Arc::new(Mutex::new(String::new()));
    let errs = match to {
        Errs::Shown => errs(),
        Errs::Dropped => Sink::Nowhere,
        Errs::Kept => Sink::Text(text.clone()),
    };
    let was = enter(Streams {
        kept: Some((input.to_vec(), Vec::new())),
        errs,
    });
    let rc = catch_unwind(AssertUnwindSafe(f)).unwrap_or(101); // mechanism: a panicked program's exit code
    let out = HERE.with(|h| h.borrow_mut().kept.take());
    drop(was);
    let err = std::mem::take(&mut *text.lock().unwrap_or_else(PoisonError::into_inner));
    Ran {
        rc,
        out: out.map(|(_, o)| o).unwrap_or_default(),
        err,
    }
}

/// This thread's stderr.
pub fn errs() -> Sink {
    HERE.with(|h| h.borrow().errs.clone())
}

/// Runs `f` on a started thread with its starter's stderr.
pub fn with_errs<T>(errs: Sink, f: impl FnOnce() -> T) -> T {
    let _was = enter(Streams { kept: None, errs });
    f()
}

/// Writes to stdout.
pub fn out(bytes: &[u8]) -> io::Result<()> {
    let kept = HERE.with(|h| match &mut h.borrow_mut().kept {
        Some((_, o)) => {
            o.extend_from_slice(bytes);
            true
        }
        None => false,
    });
    if kept {
        return Ok(());
    }
    let mut o = io::stdout().lock();
    o.write_all(bytes)?;
    o.flush()
}

/// Writes `text` to stdout; a closed pipe is no error.
pub fn out_text(text: &str) {
    let _ = out(text.as_bytes());
}

/// Writes `line` and a newline to stdout; a closed pipe is no error.
pub fn out_line(line: &str) {
    out_text(&format!("{line}\n"));
}

/// Writes `text` to stderr as it is.
pub fn err(text: &str) {
    match errs() {
        Sink::Process => eprint!("{text}"),
        Sink::Nowhere => {}
        Sink::Text(t) => t
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_str(text),
    }
}

/// Writes `line` and a newline to stderr.
pub fn err_line(line: &str) {
    err(&format!("{line}\n"));
}

/// fleet-bench's `say`: `fleet-bench: <msg>` on stderr, nothing under SAY_QUIET=1.
pub fn say(msg: &str) {
    if std::env::var("SAY_QUIET").as_deref() != Ok("1") {
        err_line(&format!("fleet-bench: {msg}"));
    }
}

/// The whole of stdin.
pub fn input() -> io::Result<Vec<u8>> {
    let kept = HERE.with(|h| h.borrow_mut().kept.as_mut().map(|(i, _)| std::mem::take(i)));
    if let Some(i) = kept {
        return Ok(i);
    }
    let mut b = Vec::new();
    io::stdin().read_to_end(&mut b)?;
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(b: &[u8]) -> &str {
        std::str::from_utf8(b).unwrap()
    }

    #[test]
    fn a_run_reads_its_input_and_keeps_both_streams() {
        let r = run(b"in", Errs::Kept, || {
            out(&input().unwrap()).unwrap();
            err_line("why");
            3
        });
        assert_eq!((r.rc, text(&r.out), r.err.as_str()), (3, "in", "why\n"));
    }

    #[test]
    fn a_nested_run_keeps_its_stdout_apart_and_its_stderr_goes_where_it_says() {
        let r = run(b"outer", Errs::Kept, || {
            out(b"a").unwrap();
            let shown = run(b"inner", Errs::Shown, || {
                out(&input().unwrap()).unwrap();
                err("shown ");
                0
            });
            assert_eq!(text(&shown.out), "inner");
            run(b"", Errs::Dropped, || {
                err("dropped ");
                0
            });
            err("own");
            out(&input().unwrap()).unwrap();
            0
        });
        assert_eq!((text(&r.out), r.err.as_str()), ("aouter", "shown own"));
    }

    #[test]
    fn a_panic_is_code_101_and_leaves_the_outer_run_whole() {
        let r = run(b"", Errs::Kept, || {
            let inner = run(b"", Errs::Shown, || panic!("the op broke"));
            out(b"still here").unwrap();
            inner.rc
        });
        assert_eq!((r.rc, text(&r.out)), (101, "still here"));
    }

    #[test]
    fn a_started_thread_says_into_its_starters_stderr() {
        let r = run(b"", Errs::Kept, || {
            let sink = errs();
            std::thread::scope(|s| {
                s.spawn(|| with_errs(sink, || err_line("from the thread")));
            });
            0
        });
        assert_eq!(r.err, "from the thread\n");
    }

    /// A raw print in bench escapes a kept run: hub-core would log it, and a verb would mix a store
    /// op's answer into its own.
    #[test]
    fn bench_prints_only_through_this_file() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/bench");
        let raw = [
            concat!("print", "ln!("),
            concat!("print", "!("),
            concat!("io::", "stdin()"),
            concat!("io::", "stdout()"),
        ];
        let mut dirs = vec![dir];
        let mut found = Vec::new();
        while let Some(d) = dirs.pop() {
            for p in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("stream.rs") {
                    let text = std::fs::read_to_string(&p).unwrap();
                    found.extend(
                        text.lines()
                            .filter(|l| raw.iter().any(|r| l.contains(r)))
                            .map(|l| format!("{}: {}", p.display(), l.trim())),
                    );
                }
            }
        }
        assert!(found.is_empty(), "{found:#?}");
    }
}
