//! `claude-acct store <op> ...`: the core the bash libs call (the entry's `acct_store`) until the
//! verbs that call it are ported. Not a user verb. Every op prints and exits 0, as the bash
//! function it replaced did when it found nothing; the one nonzero exit is EX_USAGE, a call the op
//! does not know.
//!
//! The entry's `acct_store` passes `--proc` (the proc dir) and `--home` to every op, whichever it
//! reads of them; the main account's dir is `--home`'s `.claude`:
//! - `live`: a `pid TAB config-dir` line per claude that spends an account.
//! - `config-dir PID`, `gateway PID`: one process's value, empty for none.
//! - `norm-dir DIR`: DIR as `accounts` spells it.
//! - `email [DIR]`: the address DIR (else home) is logged in as.
//! - `accounts`: `name US dir` a line per account in the accounts file (agent-core's account.rs, the
//!   one reader), dir empty for the main one and `~` made `--home`.
//! - `accounts-file`: that file's path.
//! - `usage-row`, `fold`, `fleet`: the usage row model (usage.rs). `usage-row` takes one reading on
//!   stdin and the strings and settings bash owns as flags, and prints the row; `fold` takes rows
//!   (a stream or an array) and prints them with the parent pool folded in; `fleet --now N` prints
//!   the Claude fleet sum of rows.

use super::core;
use super::usage::{self, Inputs};
use crate::call::Call;
use crate::json::{self, Value};
use std::io::{Read, Write};
use std::path::Path;

pub use crate::call::EX_USAGE;

/// The flags every call carries, whatever the op reads of them.
const COMMON: [&str; 2] = ["--proc", "--home"];

impl Call {
    /// The value of a flag this op reads; a flag outside `COMMON` is a refused call.
    fn take(&self, name: &str) -> Result<&str, String> {
        if let Some((k, _)) = self
            .flags
            .iter()
            .find(|(k, _)| !COMMON.contains(&k.as_str()))
        {
            return Err(format!("{}: no flag {k}", self.op));
        }
        self.flag(name).ok_or(format!("{} needs {name}", self.op))
    }

    fn words_at_most(&self, n: usize) -> Result<(), String> {
        if self.words.len() > n {
            return Err(format!("{}: too many words", self.op));
        }
        Ok(())
    }
}

/// A pid as `/proc` names one: digits alone, so no word walks out of the proc dir.
fn pid_word(c: &Call) -> Result<&str, String> {
    let p = c.word(0, "a pid")?;
    if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("{}: {p} is not a pid", c.op));
    }
    c.words_at_most(1)?;
    Ok(p)
}

/// The flags `usage-row` reads, each a string bash built (the sources-file fields, the lives awk's
/// counts, the settings it owns); absent reads empty.
const ROW_FLAGS: [&str; 22] = [
    "--name",
    "--kind",
    "--dir",
    "--email",
    "--state",
    "--parent",
    "--max-live",
    "--alert",
    "--basis",
    "--run-usd",
    "--rpd",
    "--read-at",
    "--live",
    "--working",
    "--cost",
    "--spend",
    "--now",
    "--reserve",
    "--rate",
    "--slack",
    "--room-reserve",
    "--week",
];

impl Call {
    /// Flags beyond `COMMON` this op reads; any other is a refused call.
    fn flags_in(&self, own: &[&str]) -> Result<(), String> {
        match self
            .flags
            .iter()
            .find(|(k, _)| !COMMON.contains(&k.as_str()) && !own.contains(&k.as_str()))
        {
            Some((k, _)) => Err(format!("{}: no flag {k}", self.op)),
            None => Ok(()),
        }
    }

    fn text(&self, name: &str) -> String {
        self.flag(name).unwrap_or("").to_string()
    }

    fn number(&self, name: &str) -> Result<f64, String> {
        let v = self.flag(name).ok_or(format!("{} needs {name}", self.op))?;
        v.trim()
            .parse()
            .map_err(|_| format!("{}: {name} is not a number: {v}", self.op))
    }
}

fn stdin_text() -> String {
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    s
}

/// The rows on stdin: a stream of objects, or arrays of them (`jq -s .` output) flattened.
fn stdin_rows() -> Result<Vec<Value>, String> {
    let text = stdin_text();
    let mut rows = Vec::new();
    for v in json::stream(&text) {
        match v.map_err(|at| format!("stdin is not JSON at byte {at}"))?.0 {
            Value::Arr(a) => rows.extend(a),
            other => rows.push(other),
        }
    }
    Ok(rows)
}

fn row_inputs(c: &Call) -> Result<Inputs, String> {
    c.flags_in(&ROW_FLAGS)?;
    let usage = json::parse(&stdin_text()).filter(|v| matches!(v, Value::Obj(_)));
    let spend = match c.flag("--spend") {
        None | Some("") => Value::Null,
        Some(s) => json::parse(s).ok_or("usage-row: --spend is not JSON")?,
    };
    Ok(Inputs {
        name: c.text("--name"),
        kind: c.text("--kind"),
        dir: c.text("--dir"),
        email: c.text("--email"),
        state: c.text("--state"),
        parent: c.text("--parent"),
        max_live: c.text("--max-live"),
        alert: c.text("--alert"),
        basis: c.text("--basis"),
        run_usd: c.text("--run-usd"),
        rpd: c.text("--rpd"),
        read_at: c.text("--read-at"),
        live: c.number("--live")?,
        working: c.number("--working")?,
        cost: c.number("--cost")?,
        spend,
        now: c.number("--now")? as i64,
        reserve: c.number("--reserve")?,
        rate: c.number("--rate")?,
        slack: c.number("--slack")?,
        room_reserve: c.number("--room-reserve")?,
        week: c.number("--week")? as i64,
        over: usage::over_factor(),
        usage: usage.unwrap_or(Value::Obj(Vec::new())),
    })
}

fn emit(bytes: &[u8]) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(bytes);
    let _ = out.write_all(b"\n");
}

fn dispatch(c: &Call) -> Result<(), String> {
    match c.op.as_str() {
        "live" => {
            c.words_at_most(0)?;
            let (proc, home) = (c.take("--proc")?, c.take("--home")?);
            let mut out = std::io::stdout().lock();
            for (pid, dir) in core::live(Path::new(proc), Path::new(home)) {
                let _ = writeln!(out, "{pid}\t{dir}");
            }
        }
        "config-dir" => {
            let (proc, home) = (c.take("--proc")?, c.take("--home")?);
            emit(core::config_dir_of(Path::new(proc), Path::new(home), pid_word(c)?).as_bytes());
        }
        "gateway" => {
            let proc = c.take("--proc")?;
            emit(core::gateway_of(Path::new(proc), pid_word(c)?).as_bytes());
        }
        "norm-dir" => {
            let home = c.take("--home")?;
            c.words_at_most(1)?;
            let dir = c.words.first().map_or("", |d| d.as_str());
            emit(agent_core::account::norm_dir(dir, Path::new(home)).as_bytes());
        }
        "email" => {
            let home = c.take("--home")?;
            c.words_at_most(1)?;
            let dir = c
                .words
                .first()
                .map(String::as_str)
                .filter(|d| !d.is_empty());
            let f = Path::new(dir.unwrap_or(home)).join(".claude.json");
            emit(core::email_of(&f).as_bytes());
        }
        "accounts" => {
            c.words_at_most(0)?;
            let home = Path::new(c.take("--home")?);
            let text = std::fs::read(agent_core::account::accounts_file()).unwrap_or_default();
            let list = agent_core::account::parse(&String::from_utf8_lossy(&text), home);
            print!("{}", super::accounts::accounts_lines(&list));
        }
        "accounts-file" => {
            c.words_at_most(0)?;
            emit(
                agent_core::account::accounts_file()
                    .as_os_str()
                    .as_encoded_bytes(),
            );
        }
        "usage-row" => {
            c.words_at_most(0)?;
            emit(usage::row(&row_inputs(c)?).to_json().as_bytes());
        }
        "fold" => {
            c.words_at_most(0)?;
            c.flags_in(&[])?;
            let mut out = std::io::stdout().lock();
            for r in usage::fold(stdin_rows()?) {
                let _ = writeln!(out, "{}", r.to_json());
            }
        }
        "fleet" => {
            c.words_at_most(0)?;
            c.flags_in(&["--now"])?;
            let now = c.number("--now")? as i64;
            emit(
                usage::fleet(&stdin_rows()?, now, usage::over_factor())
                    .to_json()
                    .as_bytes(),
            );
        }
        op => return Err(format!("no op {op}")),
    }
    Ok(())
}

pub fn run(args: &[String]) -> i32 {
    match Call::parse(args, &[]).and_then(|c| dispatch(&c)) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("claude-acct: store: {e}");
            EX_USAGE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_args(a: &[&str]) -> i32 {
        run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_call_the_op_does_not_know_is_a_usage_error() {
        assert_eq!(run_args(&[]), EX_USAGE);
        assert_eq!(run_args(&["nope"]), EX_USAGE);
        assert_eq!(
            run_args(&["gateway", "12", "--proc", "/p", "--tmp", "/m"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["gateway", "12"]), EX_USAGE, "needs --proc");
        assert_eq!(
            run_args(&["gateway", "../x", "--proc", "/p"]),
            EX_USAGE,
            "a pid is digits"
        );
        assert_eq!(
            run_args(&["gateway", "--proc"]),
            EX_USAGE,
            "a flag without its value"
        );
        assert_eq!(
            run_args(&["live", "1", "--proc", "/p", "--home", "/h"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["norm-dir", "a", "b", "--home", "/h"]), EX_USAGE);
        assert_eq!(run_args(&["accounts"]), EX_USAGE, "needs --home");
        assert_eq!(run_args(&["accounts", "x", "--home", "/h"]), EX_USAGE);
        assert_eq!(run_args(&["accounts-file", "x"]), EX_USAGE);
    }

    #[test]
    fn a_known_call_exits_zero_even_when_it_finds_nothing() {
        assert_eq!(run_args(&["gateway", "12", "--proc", "/no/such/proc"]), 0);
        assert_eq!(
            run_args(&["config-dir", "12", "--proc", "/no/such", "--home", "/h"]),
            0
        );
        assert_eq!(run_args(&["live", "--proc", "/no/such", "--home", "/h"]), 0);
        assert_eq!(run_args(&["norm-dir", "/h/.claude/", "--home", "/h"]), 0);
        assert_eq!(run_args(&["norm-dir", "", "--home", "/h"]), 0);
        assert_eq!(run_args(&["email", "--home", "/no/such"]), 0);
        assert_eq!(
            run_args(&["email", "/no/such/dir", "--home", "/no/such"]),
            0
        );
        assert_eq!(run_args(&["accounts", "--home", "/no/such"]), 0);
        assert_eq!(run_args(&["accounts-file", "--proc", "/p"]), 0);
    }
}
