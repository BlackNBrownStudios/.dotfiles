//! agent-ask, on agent-core's [`Ask`](agent_core::asks::Ask): the read verbs (`list`, `count`,
//! `show`, `decision`, `answer-names`, `resumable`) and every other verb, each a `store` op (the
//! judge, the due pass, park, the answer verbs `answer`, `said`, `return`, `cancel`, `released` and
//! `settle-session`, the delivery verbs `deliver`, `wait-delivered`, `target`, `reopen` and
//! `reopen-on-answer`, and `post`, `check`, `card` and `trace`); `cli` routes them. What stays
//! bash in a shared `.local` file is run as a program through `sys::shared`, so it keeps one home.

pub mod answer;
pub mod board;
pub mod check;
pub mod cli;
pub mod consent;
pub mod delay;
pub mod deliver;
pub mod due;
pub mod floor;
pub mod forqueue;
mod heldwait;
pub mod hub;
pub mod judge;
pub mod learn;
pub mod list;
pub mod named;
pub mod ops;
pub mod options;
pub mod pause;
pub mod post;
mod prs;
pub mod relay;
pub mod reopen;
pub mod reply;
pub mod resume;
pub mod route;
pub mod rowclose;
pub mod scope;
pub mod session;
pub mod settle;
pub mod settlehook;
pub mod sheetline;
pub mod state;
pub mod sweep;
pub mod sys;
pub mod trace;
pub mod unroute;
pub mod view;
pub mod yes;

use std::io;

/// agent-ask, for a tool of this crate to call in its own process.
pub const TOOL: crate::kept::Tool = crate::kept::Tool::new("agent-ask", cli::main);

/// Where a verb's stderr lines go: stderr for the command, dropped for a quiet pass, kept for
/// hub-core, which shows them on a board.
pub(crate) type Say<'a> = &'a mut dyn FnMut(String);

/// The command's sink: each line on stderr.
pub(crate) fn err(s: String) {
    eprintln!("{s}");
}

/// The exit a call with no id, or a field refused, gives (the bash verbs' before the port).
pub(crate) const EX_BAD_CALL: i32 = 2; // mechanism: the bash verbs' usage exit
/// The exit no such ask, or a write that failed, gives (the bash verbs' before the port).
pub(crate) const EX_MISSING: i32 = 1; // mechanism: the bash verbs' missing-ask exit
/// The exit `answer --by agent` gives an ask only the human may answer, apart from a floor it could not read.
pub(crate) const EX_REFUSED: i32 = 4; // mechanism: the exit contract usage.txt documents for answer

/// A store write's error as its exit: a refused field is a bad call, anything else a miss.
pub(crate) fn exit_of(e: &io::Error) -> i32 {
    if e.kind() == io::ErrorKind::InvalidInput {
        EX_BAD_CALL
    } else {
        EX_MISSING
    }
}
