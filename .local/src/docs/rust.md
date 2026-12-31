# Rust standard

The rules for the Rust we write, one per line with its why and what enforces it: a lint fails CI, "review" means a reader checks it. The base is the current edition of [The Rust Programming Language](https://doc.rust-lang.org/book/) and the [API guidelines](https://rust-lang.github.io/api-guidelines/checklist.html); this page holds only what we decide on top of them. The compiler version is `tests/rust-toolchain`, the lint levels run in `tests/rust.sh`, and the banned calls are in `.local/src/clippy.toml` and `.local/src/agent-core/clippy.toml`.

- Clippy passes with every warning denied, and an `#[allow]` carries `reason = "..."`. Why: an allow with no reason outlives the code it was for. Enforced: `-D warnings` in `tests/rust.sh`; the reason by review.
- A value for our own code is a function argument, never an environment variable set in this process. Why: the environment is shared by every thread, so a write beside a running thread is undefined behaviour, and the reader is invisible at the call. Enforced: review, until the clippy ban of ar-13093.
- A value for a child program is set on its `Command` with `env`, never on this process. Why: the same, and it also leaks into every later child. Enforced: as above.
- A function whose caller acts on the error returns an enum with a `Display`; one whose error is only printed may return a `String`. Why: a caller that searches the message breaks when the message is reworded. Enforced: review.
- No `.unwrap()` outside tests: use `?`, or `.expect("...")` saying why it cannot fail. Why: a bare panic gives a line number and leaves out which assumption broke. Enforced: review, until the lint of ar-13095.
- Every `unsafe` block has a `// SAFETY:` comment naming what makes it sound. Why: the compiler no longer checks it, so the next editor has to. Enforced: review, until the lint of ar-13095.
- A failed read or write is returned, reported, or dropped with a comment saying why losing it is fine; a file that could not be read is never written back. Why: a default written over an unread file destroys it. Enforced: review.
- A fixed set of values is an enum matched without a `_` arm, parsed once where it enters. Why: a new state then fails to compile where it is not handled, and a typed-out string does not. Enforced: review.
- Programs run through `fleet_base::{output, status, spawn}` and files are written whole through `agent_core::files::replace`. Why: a raw call skips the retry on a busy executable, and hand-made temp files collided. Enforced: `disallowed-methods` in the two `clippy.toml` files.
- Blocking work in an async handler goes through `spawn_blocking`. Why: a blocked worker thread stalls every other request on it. Enforced: review.
- Take `&str`, `&[T]` or `&Path` in a signature unless the function keeps the value. Why: the caller decides whether to copy. Enforced: clippy's `ptr_arg` for `&String` and `&Vec`; the rest by review.
- Speed work starts from a profile of a release build, and its PR carries the numbers before and after. Why: a `.clone()` count does not say where the time goes. Enforced: review.
