//! The rules and ledger store ops (`fleet-bench store rules-*`, `ledger-*`): ledger.sh's register
//! math over what it gathered, its flags read into rules.rs and its lines printed.
//!
//! - `rules-anchored --register FILE`: whether each row's anchor is still in its source, a line a row
//!   (rules_source.rs).
//! - `rules-states --register FILE --globals LIST`: the register's rows with their facts and
//!   derived fields, as a pretty array, from the facts on stdin (a line a row: anchored, value,
//!   limited, enforcer and why, joined by U+001F).
//! - `rules-problems --today DATE`, `rules-summary`, `rules-scenarios` (exit 1 when a scenario is
//!   stale) and `rules-prose-problems --baseline FILE`: that array, read on stdin, as the lines
//!   `rules --check` and `rules` print.
//! - `ledger-json`: the counts on stdin as `ledger --json`'s object.
//! - `ledger-check --baseline FILE --keys LIST`: the counts on stdin over the baseline, a line a
//!   count that grew or has no number, tagged `o ` (stdout) or `s ` (said).

use super::cli::{flags_only, print, stdin_value, text_of, values_of, Fail};
use super::{rules, rules_source};
use crate::call::{need, Call};
use crate::json;

/// Runs a rules-* or ledger-* op; false when c names none of them.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "ledger-json" => {
            flags_only(c, &[])?;
            let v = rules::ledger_json(&text_of(None)?).map_err(Fail::Read)?;
            print(&(v.to_pretty() + "\n"))?;
        }
        "ledger-check" => {
            flags_only(c, &["--baseline", "--keys"])?;
            let (f, keys) = (need(c, "--baseline")?, need(c, "--keys")?);
            let base = text_of(Some(f))?;
            let out = rules::ledger_check(&text_of(None)?, &base, keys).map_err(Fail::Read)?;
            print(&lines(&out))?;
        }
        "rules-anchored" => {
            flags_only(c, &["--register"])?;
            let register = values_of(c, "--register")?;
            let home = std::env::var("HOME").unwrap_or_default();
            let rows = rules_source::anchored(&register, &home).map_err(Fail::Read)?;
            print(&rows.iter().map(|a| format!("{a}\n")).collect::<String>())?;
        }
        "rules-states" => {
            flags_only(c, &["--register", "--globals"])?;
            let globals = need(c, "--globals")?;
            let register = values_of(c, "--register")?;
            let home = std::env::var("HOME").unwrap_or_default();
            let rows = rules::states(&register, &text_of(None)?, globals, &home);
            print(&(json::Value::Arr(rows.map_err(Fail::Read)?).to_pretty() + "\n"))?;
        }
        "rules-problems" => {
            flags_only(c, &["--today"])?;
            let today = need(c, "--today")?;
            let (out, err) = rules::problems(&stdin_states()?, today);
            print(&lines(&out))?;
            if let Some(e) = err {
                return Err(Fail::Read(e));
            }
        }
        "rules-summary" => {
            flags_only(c, &[])?;
            print(&lines(&rules::summary(&stdin_states()?)))?;
        }
        "rules-scenarios" => {
            flags_only(c, &[])?;
            let (out, ok) = rules::scenarios(&stdin_states()?);
            print(&lines(&out))?;
            // exit 1 with nothing more to say: the op's answer, as a `grep -q` or a test gives it
            if !ok {
                return Err(Fail::No);
            }
        }
        "rules-prose-problems" => {
            flags_only(c, &["--baseline"])?;
            let path = need(c, "--baseline")?;
            // a missing baseline is no baseline, not a read error
            let text = std::fs::read(path)
                .ok()
                .map(|b| String::from_utf8_lossy(&b).into_owned());
            let line = rules::prose_problems(&stdin_states()?, text.as_deref(), path);
            print(&lines(
                &line.map_err(Fail::Read)?.into_iter().collect::<Vec<_>>(),
            ))?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// The rows rules-states printed, read from stdin.
fn stdin_states() -> Result<Vec<json::Value>, Fail> {
    match stdin_value()? {
        json::Value::Arr(a) => Ok(a),
        _ => Err(Fail::Read("stdin is not the rules' array".into())),
    }
}

fn lines(l: &[String]) -> String {
    l.iter().map(|l| l.clone() + "\n").collect()
}

#[cfg(test)]
mod tests {
    use super::super::cli::{run, EX_USAGE};

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_rules_or_ledger_op_without_its_flags_is_a_usage_error() {
        assert_eq!(run_args(&["rules-nope"]), EX_USAGE);
        assert_eq!(
            run_args(&["rules-states", "--register", "/r"]),
            EX_USAGE,
            "needs --globals"
        );
        assert_eq!(run_args(&["rules-problems"]), EX_USAGE, "needs --today");
        assert_eq!(run_args(&["rules-anchored"]), EX_USAGE, "needs --register");
        assert_eq!(run_args(&["rules-summary", "--x", "1"]), EX_USAGE);
        assert_eq!(
            run_args(&["rules-prose-problems"]),
            EX_USAGE,
            "needs --baseline"
        );
        assert_eq!(
            run_args(&["ledger-check", "--keys", "a"]),
            EX_USAGE,
            "needs --baseline"
        );
        assert_eq!(run_args(&["ledger-json", "x"]), EX_USAGE);
    }
}
