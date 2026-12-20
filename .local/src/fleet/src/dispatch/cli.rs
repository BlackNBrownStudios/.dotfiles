//! `fleet-dispatch store <op> ...`: the door the bash entry and its libs call for a function that
//! moved to Rust. Not a user verb. Exit 64 (EX_USAGE) is a call the op table does not know, which
//! is also what a build older than the bash that calls an op answers, so the caller stops loud.
//! Each port from P124 on adds one arm, with its doc line here. Every op reads its rows on stdin.
//!
//! - `pass-held --file <PASS_HELD>`: the runnable items' JSON lines -> `[{kind, cause, n}]` (held).
//! - `could-start --slots N --runnable N`: pass-held's answer -> the count pick_item would start.
//! - `hosts-text`: host_rows' JSON lines -> one line a worker (hosts).
//! - `host-fails --days N [--me <holder> --ten <tenure epoch>]`: `agent-queue list --json --state
//!   done` -> each worker's failure rate; `{}` for a list that does not read.
//! - `draft-scope`: a board's `<id>\t<row text>` lines -> the ids a draft dispatches (board).
//! - `item-cause --fallback <key>`: an item's JSON -> the cause an ask about it is keyed by.

use super::{board, held, hosts};
use crate::call::{emit, front, Call};
use crate::clock;
use crate::json::{self, Value};

/// Every flag is checked before stdin is read, so a refused call never waits on its rows.
fn dispatch(c: &Call) -> Result<i32, String> {
    match c.op.as_str() {
        "pass-held" => {
            only(c, &["--file"])?;
            let rec = std::fs::read(need(c, "--file")?).unwrap_or_default();
            let items = json::values(&c.stdin_text()?);
            emit(held::pass_held(&String::from_utf8_lossy(&rec), &items).to_json());
        }
        "could-start" => {
            only(c, &["--slots", "--runnable"])?;
            let (slots, runnable) = (int(c, "--slots")?, int(c, "--runnable")?);
            let held = json::parse(c.stdin_text()?.trim());
            emit(held::could_start(slots, runnable, held.as_ref()).to_string());
        }
        "hosts-text" => {
            only(c, &[])?;
            print!("{}", hosts::hosts_text(&json::values(&c.stdin_text()?)));
        }
        "host-fails" => {
            only(c, &["--days", "--me", "--ten"])?;
            let since = clock::utc_z(clock::now_f64() as i64 - int(c, "--days")? * 86_400);
            let ten = c.flag("--ten").and_then(json::tonumber);
            let items: Result<Vec<Value>, usize> = json::stream(&c.stdin_text()?)
                .map(|v| v.map(|v| v.0))
                .collect();
            let out = match items {
                Ok(items) => {
                    hosts::host_fails(&items, &since, c.flag("--me").unwrap_or(""), ten.as_ref())
                }
                Err(_) => Value::Obj(Vec::new()),
            };
            emit(out.to_json());
        }
        "draft-scope" => {
            only(c, &[])?;
            board::draft_scope(&c.stdin_text()?).iter().for_each(emit);
        }
        "item-cause" => {
            only(c, &["--fallback"])?;
            let fallback = need(c, "--fallback")?;
            let item = json::parse(c.stdin_text()?.trim());
            emit(board::item_cause(item.as_ref(), fallback));
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(0)
}

fn only(c: &Call, flags: &[&str]) -> Result<(), String> {
    c.refuse_unless(|k| flags.contains(&k))
}

fn need<'a>(c: &'a Call, flag: &str) -> Result<&'a str, String> {
    c.flag(flag).ok_or(format!("{} needs {flag}", c.op))
}

fn int(c: &Call, flag: &str) -> Result<i64, String> {
    let v = need(c, flag)?;
    v.parse()
        .map_err(|_| format!("{}: {flag} {v} is not a whole number", c.op))
}

pub fn run(args: &[String]) -> i32 {
    front("fleet-dispatch", args, &[], dispatch)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_op_the_table_lacks_is_refused_with_usage_not_answered_as_no() {
        assert_eq!(run(&args(&["bogus"])), 64);
        assert_eq!(run(&args(&["bogus", "--flag", "v", "--", "w"])), 64);
        // NEGATIVE CONTROL: a call with no op at all is refused the same way, never run as one
        assert_eq!(run(&args(&[])), 64);
        assert_eq!(
            dispatch(&Call::parse(&args(&["pick"]), &[]).unwrap()),
            Err("no op pick".to_string())
        );
    }

    #[test]
    fn an_op_refuses_a_flag_it_does_not_take_or_a_value_it_needs() {
        let call = |a: &[&str]| dispatch(&Call::parse(&args(a), &[]).unwrap());
        assert_eq!(
            call(&["hosts-text", "--json", "1"]),
            Err("hosts-text: no flag --json".into())
        );
        assert_eq!(
            call(&["item-cause"]),
            Err("item-cause needs --fallback".into())
        );
        assert_eq!(
            call(&["could-start", "--slots", "two", "--runnable", "3"]),
            Err("could-start: --slots two is not a whole number".into())
        );
        assert_eq!(
            call(&["host-fails", "--days", "7d"]),
            Err("host-fails: --days 7d is not a whole number".into())
        );
    }
}
