//! The call a `store` front parses: an op, its words and its `--flag value` pairs. Each tool's
//! `cli` adds what its ops read (the flags it refuses, the values it needs) as methods of its own.

pub const EX_USAGE: i32 = 64; // mechanism: sysexits
pub const EX_TEMPFAIL: i32 = 75; // mechanism: sysexits, a lock or a turn that stayed busy

/// A call's flags and words. Every flag but the switches takes one value; a repeated flag keeps
/// its last.
pub struct Call {
    pub op: String,
    pub words: Vec<String>,
    pub(crate) flags: Vec<(String, String)>,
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
