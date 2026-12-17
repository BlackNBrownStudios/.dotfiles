//! A page's save through the notes CLI's compare-and-swap writers (`notes outbox put --base`,
//! `notes put --base`): the page's text goes in on stdin (an argument is capped at 128 KB), and
//! the exit says what happened. 0 is written, with the new state on stdout; 3 is a stale base,
//! nothing written, with the current state on stdout; anything else is the CLI's error. It runs
//! through the one runner (`System::exec`: answered at `RUN_MAX`, what it said on a refusal kept).

use std::process::Output;

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use hub_core::session_actions::{said, Fail, Failure, System};
use serde::Serialize;

use crate::failed;

/// The CLI's exit when the file changed since the base the page read.
pub const STALE: i32 = 3;

/// What a finished put means for the page.
#[derive(Debug, PartialEq)]
pub enum Outcome<T> {
    Written(T),
    Stale(T),
    Failed(Failure),
}

/// Text a page may write: CRLF folded, at most `max` bytes, and no control character but
/// newline and tab, so the page cannot write anything a hand edit could not.
pub fn plain_text(t: &str, max: usize) -> Option<String> {
    let t = t.replace("\r\n", "\n");
    (t.len() <= max && !t.chars().any(|c| c.is_control() && c != '\n' && c != '\t')).then_some(t)
}

/// A base is the hex hash the page last read.
pub fn is_base(b: &str) -> bool {
    !b.is_empty() && b.len() <= 64 && b.chars().all(|c| c.is_ascii_hexdigit())
}

/// What a finished put means: its exit, its stdout parsed, or what it said when it failed
/// (`said`: stderr, else stdout). A state the page cannot read is the CLI's failure.
pub fn outcome<T>(
    cmd: &str,
    out: &Output,
    parse: impl Fn(&str) -> Result<T, String>,
) -> Outcome<T> {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let cli_failed = |e: String| Outcome::Failed(Failure::new(Fail::Failed, e));
    match out.status.code() {
        Some(0) => parse(stdout.trim()).map_or_else(cli_failed, Outcome::Written),
        Some(STALE) => parse(stdout.trim()).map_or_else(cli_failed, Outcome::Stale),
        _ => cli_failed(said(cmd, out)),
    }
}

/// Run `argv` with `input` on stdin.
pub fn put<T>(
    argv: &[String],
    input: &str,
    parse: impl Fn(&str) -> Result<T, String>,
) -> Outcome<T> {
    match System.exec(argv, Some(input)) {
        Ok(out) => outcome(&argv[0], &out, parse),
        Err(f) => Outcome::Failed(f),
    }
}

/// Written is 200 with the new state, Stale 409 with the current one, Failed by its kind
/// (`crate::failed`: 502 for the CLI's error, 504 still running at `RUN_MAX`).
pub fn respond<T: Serialize>(o: Outcome<T>) -> Response {
    match o {
        Outcome::Written(d) => Json(d).into_response(),
        Outcome::Stale(d) => (StatusCode::CONFLICT, Json(d)).into_response(),
        Outcome::Failed(f) => failed(f).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    fn num(s: &str) -> Result<u32, String> {
        s.parse().map_err(|_| format!("not a number: {s}"))
    }

    fn exit(code: Option<i32>, stdout: &str, stderr: &str) -> Output {
        Output {
            // A wait status: the exit code in the high byte, or a signal (9) for none.
            status: std::process::ExitStatus::from_raw(code.map_or(9, |c| c << 8)),
            stdout: stdout.into(),
            stderr: stderr.into(),
        }
    }

    fn cli(words: &str) -> Outcome<u32> {
        Outcome::Failed(Failure::new(Fail::Failed, words))
    }

    #[test]
    fn a_put_the_cli_refuses_before_reading_its_input_says_why() {
        let argv =
            hub_core::session_actions::argv(&["sh", "-c", "echo 'error: no profile' >&2; exit 2"]);
        assert_eq!(
            put(&argv, &"x".repeat(1 << 20), num),
            cli("error: no profile")
        );
    }

    #[test]
    fn the_text_is_plain_lines_under_the_cap() {
        assert_eq!(plain_text("a\r\nb\tc\n", 64).unwrap(), "a\nb\tc\n");
        assert!(
            plain_text("a\u{1b}[2J", 64).is_none(),
            "an escape is not a line"
        );
        assert!(plain_text(&"x".repeat(65), 64).is_none());
        assert!(is_base("00ff") && !is_base("") && !is_base("zz") && !is_base("a b"));
    }

    #[test]
    fn a_stale_base_is_the_current_state_and_a_failure_says_why() {
        assert_eq!(
            outcome("put", &exit(Some(0), "7\n", ""), num),
            Outcome::Written(7)
        );
        assert_eq!(
            outcome(
                "put",
                &exit(Some(STALE), "7", "changed since ab; nothing written"),
                num
            ),
            Outcome::Stale(7)
        );
        assert_eq!(
            outcome("put", &exit(Some(1), "", "error: no profile\n"), num),
            cli("error: no profile")
        );
        assert_eq!(
            outcome("put", &exit(Some(1), "busy: a write is running\n", ""), num),
            cli("busy: a write is running"),
            "a reason said on stdout is shown"
        );
        assert!(
            matches!(outcome("put", &exit(None, "", ""), num), Outcome::Failed(f) if f.words().starts_with("put: "))
        );
        assert!(matches!(
            outcome("put", &exit(Some(0), "nope", ""), num),
            Outcome::Failed(_)
        ));
    }

    #[test]
    fn a_stale_base_answers_409_and_a_failure_by_its_kind() {
        assert_eq!(
            respond(outcome("p", &exit(Some(0), "1", ""), num)).status(),
            StatusCode::OK
        );
        assert_eq!(
            respond(outcome("p", &exit(Some(STALE), "1", ""), num)).status(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            respond(outcome("p", &exit(Some(2), "", "boom"), num)).status(),
            StatusCode::BAD_GATEWAY
        );
        // Every kind is answered by `crate::failed`, the one mapping.
        for (kind, code) in [
            (Fail::Refused, StatusCode::BAD_REQUEST),
            (Fail::NotRun, StatusCode::BAD_GATEWAY),
            (Fail::TimedOut, StatusCode::GATEWAY_TIMEOUT),
        ] {
            let o = Outcome::<u32>::Failed(Failure::new(kind, "p"));
            assert_eq!(respond(o).status(), code, "{kind:?}");
        }
    }
}
