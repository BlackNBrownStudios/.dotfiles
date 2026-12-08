//! `claude-acct store <op> ...`: the core the bash libs call (the entry's `acct_store`) until the
//! verbs that call it are ported. Not a user verb. Every op prints and exits 0, as the bash
//! function it replaced did when it found nothing; the one nonzero exit is EX_USAGE, a call the op
//! does not know.
//!
//! The entry's `acct_store` passes `--proc` (the proc dir), `--main` (the main account's dir) and
//! `--home` to every op, whichever it reads of them:
//! - `live`: a `pid TAB config-dir` line per claude that spends an account.
//! - `config-dir PID`, `gateway PID`: one process's value, empty for none.
//! - `norm-dir DIR`: DIR as `accounts` spells it.
//! - `email [DIR]`: the address DIR (else home) is logged in as.

use super::core;
use std::io::Write;
use std::path::Path;

pub const EX_USAGE: i32 = 64; // mechanism: sysexits

/// The flags every call carries, whatever the op reads of them.
const COMMON: [&str; 3] = ["--proc", "--main", "--home"];

struct Call {
    op: String,
    words: Vec<String>,
    flags: Vec<(String, String)>,
}

impl Call {
    fn parse(args: &[String]) -> Result<Call, String> {
        let op = args.first().ok_or("store: no op")?.clone();
        let (mut words, mut flags) = (Vec::new(), Vec::new());
        let mut it = args[1..].iter();
        while let Some(a) = it.next() {
            if a.starts_with("--") {
                let v = it.next().ok_or(format!("{a} needs a value"))?;
                flags.push((a.clone(), v.clone()));
            } else {
                words.push(a.clone());
            }
        }
        Ok(Call { op, words, flags })
    }

    /// The value of a flag this op reads; a flag outside `COMMON` is a refused call.
    fn take(&self, name: &str) -> Result<&str, String> {
        if let Some((k, _)) = self
            .flags
            .iter()
            .find(|(k, _)| !COMMON.contains(&k.as_str()))
        {
            return Err(format!("{}: no flag {k}", self.op));
        }
        self.flags
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
            .ok_or(format!("{} needs {name}", self.op))
    }

    fn word(&self, i: usize, what: &str) -> Result<&str, String> {
        self.words
            .get(i)
            .map(String::as_str)
            .ok_or(format!("{} needs {what}", self.op))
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

fn emit(bytes: &[u8]) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(bytes);
    let _ = out.write_all(b"\n");
}

fn dispatch(c: &Call) -> Result<(), String> {
    match c.op.as_str() {
        "live" => {
            c.words_at_most(0)?;
            let (proc, main) = (c.take("--proc")?, c.take("--main")?);
            let mut out = std::io::stdout().lock();
            for (pid, dir) in core::live(Path::new(proc), main) {
                let _ = write!(out, "{pid}\t");
                let _ = out.write_all(&dir);
                let _ = out.write_all(b"\n");
            }
        }
        "config-dir" => {
            let (proc, main) = (c.take("--proc")?, c.take("--main")?);
            emit(&core::config_dir_of(Path::new(proc), main, pid_word(c)?));
        }
        "gateway" => {
            let proc = c.take("--proc")?;
            emit(&core::gateway_of(Path::new(proc), pid_word(c)?));
        }
        "norm-dir" => {
            let main = c.take("--main")?;
            c.words_at_most(1)?;
            emit(&core::norm_dir(
                main,
                c.words.first().map_or("", |d| d.as_str()).as_bytes(),
            ));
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
        op => return Err(format!("no op {op}")),
    }
    Ok(())
}

pub fn run(args: &[String]) -> i32 {
    match Call::parse(args).and_then(|c| dispatch(&c)) {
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
            run_args(&["live", "1", "--proc", "/p", "--main", "/m"]),
            EX_USAGE
        );
        assert_eq!(run_args(&["norm-dir", "a", "b", "--main", "/m"]), EX_USAGE);
    }

    #[test]
    fn a_known_call_exits_zero_even_when_it_finds_nothing() {
        assert_eq!(run_args(&["gateway", "12", "--proc", "/no/such/proc"]), 0);
        assert_eq!(
            run_args(&["config-dir", "12", "--proc", "/no/such", "--main", "/m"]),
            0
        );
        assert_eq!(run_args(&["live", "--proc", "/no/such", "--main", "/m"]), 0);
        assert_eq!(run_args(&["norm-dir", "/m/", "--main", "/m"]), 0);
        assert_eq!(run_args(&["norm-dir", "", "--main", "/m"]), 0);
        assert_eq!(run_args(&["email", "--home", "/no/such"]), 0);
        assert_eq!(
            run_args(&["email", "/no/such/dir", "--home", "/no/such"]),
            0
        );
    }
}
