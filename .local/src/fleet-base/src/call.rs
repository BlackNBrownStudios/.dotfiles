//! The call a `store` front parses: an op, its words and its `--flag value` pairs. Each tool's
//! `cli` adds what its ops read (the flags it refuses, the values it needs) as methods of its own.

pub use crate::{EX_TEMPFAIL, EX_USAGE};
pub use agent_core::cmd::argv as strs;
use std::io::Write;

/// A call's flags and words. Every flag but the switches takes one value; a repeated flag keeps
/// its last.
pub struct Call {
    pub op: String,
    pub words: Vec<String>,
    pub flags: Vec<(String, String)>,
}

/// [`Call::need`] as a function.
pub fn need<'a>(c: &'a Call, flag: &str) -> Result<&'a str, String> {
    c.need(flag)
}

impl Call {
    /// `switches` are the flags that take no value. A bare `--` ends the flags: every argument after
    /// it is a word, so a text that opens with `--` is not read as one.
    pub fn parse(args: &[String], switches: &[&str]) -> Result<Call, String> {
        let op = args.first().ok_or("store: no op")?.clone();
        let (mut words, mut flags) = (Vec::new(), Vec::new());
        let mut it = args[1..].iter();
        while let Some(a) = it.next() {
            if a == "--" {
                words.extend(it.by_ref().cloned());
            } else if switches.contains(&a.as_str()) {
                flags.push((a.clone(), String::new()));
            } else if a.starts_with("--") {
                let v = it.next().ok_or(format!("{a} needs a value"))?;
                flags.push((a.clone(), v.clone()));
            } else {
                words.push(a.clone());
            }
        }
        Ok(Call { op, words, flags })
    }

    pub fn flag(&self, name: &str) -> Option<&str> {
        self.flags
            .iter()
            .rev()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The value of `flag`, or the refusal that names the op and the flag.
    pub fn need(&self, flag: &str) -> Result<&str, String> {
        self.flag(flag)
            .ok_or_else(|| format!("{} needs {flag}", self.op))
    }

    /// Refuse the first flag `allowed` does not take.
    pub fn refuse_unless(&self, allowed: impl Fn(&str) -> bool) -> Result<(), String> {
        match self.flags.iter().find(|(k, _)| !allowed(k)) {
            Some((k, _)) => Err(format!("{}: no flag {k}", self.op)),
            None => Ok(()),
        }
    }

    pub fn word(&self, i: usize, what: &str) -> Result<&str, String> {
        self.words
            .get(i)
            .map(String::as_str)
            .ok_or(format!("{} needs {what}", self.op))
    }

    /// All of stdin as bytes; a read error names the op.
    pub fn stdin_bytes(&self) -> Result<Vec<u8>, String> {
        let mut b = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut b)
            .map_err(|e| format!("{}: stdin: {e}", self.op))?;
        Ok(b)
    }

    /// All of stdin as text, lossy on bad UTF-8; a read error names the op.
    pub fn stdin_text(&self) -> Result<String, String> {
        Ok(String::from_utf8_lossy(&self.stdin_bytes()?).into_owned())
    }

    /// A file's text, lossy UTF-8, its error naming the op and `label`.
    pub fn read_file(&self, label: &str, path: &str) -> Result<String, String> {
        std::fs::read(path)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .map_err(|e| format!("{}: {label}: {e}", self.op))
    }
}

/// Refuses any number of words but `n`.
pub fn takes_words(c: &Call, n: usize) -> Result<(), String> {
    if c.words.len() == n {
        Ok(())
    } else {
        Err(format!("{} takes {n} word(s), got {}", c.op, c.words.len()))
    }
}

/// A store front's run: parse `args` with its `switches`, hand the call to `dispatch`, and turn a
/// refusal into `<tool>: store: <e>` on stderr and EX_USAGE.
pub fn front(
    tool: &str,
    args: &[String],
    switches: &[&str],
    dispatch: impl FnOnce(&Call) -> Result<i32, String>,
) -> i32 {
    match Call::parse(args, switches).and_then(|c| dispatch(&c)) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{tool}: store: {e}");
            EX_USAGE
        }
    }
}

/// An op's stdin, read only by an op that takes one: a store front hands `Call::stdin_text`, an
/// in-process caller the text it already holds.
pub type Input<'a> = &'a dyn Fn() -> Result<String, String>;

/// Prints TEXT as it is; a reader that closed the pipe is no failure.
pub fn put(text: &str) {
    let _ = std::io::stdout().lock().write_all(text.as_bytes());
}

/// A flag's value parsed as a number, or a refusal naming the op and the flag.
pub fn whole<T: std::str::FromStr>(c: &Call, flag: &str) -> Result<T, String> {
    need(c, flag)?
        .parse()
        .map_err(|_| format!("{}: {flag} is a whole number", c.op))
}

/// One answer line on stdout: the bytes, then a newline. A write that fails is not said: an op whose
/// reader takes a short answer for a whole one uses `answer`.
pub fn emit(out: impl AsRef<[u8]>) {
    let _ = answer(out);
}

/// `emit`, failing when the line was not written whole (a full disk under a redirect). A closed pipe
/// is no error: its reader has what it wanted.
pub fn answer(out: impl AsRef<[u8]>) -> Result<(), String> {
    let mut o = std::io::stdout().lock();
    let wrote = o
        .write_all(out.as_ref())
        .and_then(|()| o.write_all(b"\n"))
        .and_then(|()| o.flush());
    match wrote {
        Err(e) if e.kind() != std::io::ErrorKind::BrokenPipe => {
            Err(format!("the answer was not written: {e}"))
        }
        _ => Ok(()),
    }
}

/// A bash tool's `say`: `<tool>: <msg>` on stderr; SAY_QUIET=1 drops it, as it does there.
pub fn say(tool: &str, msg: &str) {
    if std::env::var("SAY_QUIET").as_deref() != Ok("1") {
        eprintln!("{tool}: {msg}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(a: &[&str]) -> Call {
        Call::parse(
            &a.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &["--all"],
        )
        .unwrap()
    }

    #[test]
    fn a_bare_double_dash_ends_the_flags() {
        let c = parse(&["op", "--root", "/r", "--", "--text", "--all", "x"]);
        assert_eq!(c.flag("--root"), Some("/r"));
        assert_eq!(c.flag("--all"), None);
        assert_eq!(c.words, ["--text", "--all", "x"]);
        let c = parse(&["op", "--all", "w"]);
        assert_eq!(
            (c.flag("--all"), c.words.as_slice()),
            (Some(""), ["w".to_string()].as_slice())
        );
    }
}
