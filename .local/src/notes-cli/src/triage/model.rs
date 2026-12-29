//! The model-call step the two passes share: render a template, run `INBOX_TRIAGE_CMD` over it
//! from an empty directory (so no repo's Stop hook answers in place of the model), and read the
//! answer block back.

use super::{Pass, CALLS_RC_CAPPED, NAME};
use serde_json::Value;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

const START: &str = "INBOX-TRIAGE-START";
const END: &str = "INBOX-TRIAGE-END";

/// Model text as one printable ASCII line of at most `width` characters, punctuation folded
/// rather than dropped (`md_ascii`, then every other byte outside space..~ removed).
pub(super) fn clean(s: &str, width: usize) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\u{2014}' => out.push_str(" - "),
            '\u{2013}' | '\u{2022}' | '\u{b7}' => out.push('-'),
            '\u{2018}' | '\u{2019}' => out.push('\''),
            '\u{201c}' | '\u{201d}' => out.push('"'),
            '\u{2026}' => out.push_str("..."),
            '\u{2192}' => out.push_str("->"),
            '\u{2190}' => out.push_str("<-"),
            '\u{a0}' => out.push(' '),
            c if (' '..='~').contains(&c) => out.push(c),
            _ => {}
        }
    }
    out.chars().take(width).collect()
}

/// The lines between each `INBOX-TRIAGE-START` and the `INBOX-TRIAGE-END` after it (or the end
/// of the output); None when there is no start line.
pub(super) fn answer_lines(out: &str) -> Option<Vec<&str>> {
    let mut inside = false;
    let mut seen = false;
    let mut lines = Vec::new();
    for l in out.lines() {
        if l == START {
            inside = true;
            seen = true;
        } else if l == END {
            inside = false;
        } else if inside {
            lines.push(l);
        }
    }
    seen.then_some(lines)
}

/// A JSON field as text the way jq's `(. // "") | tostring` reads it: null and false are empty.
pub(super) fn jstr(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(o) => o.to_string(),
    }
}

/// The answer object of one line: `{"n": <number>, ...}`, else None. The row number is floored.
pub(super) fn answer_object(line: &str) -> Option<(i64, Value)> {
    let v: Value = serde_json::from_str(line).ok()?;
    let n = v.as_object()?.get("n")?.as_f64()?.floor() as i64;
    Some((n, v))
}

impl Pass {
    /// One model call over `items` rows: `template` (a file in the prompts directory) filled
    /// from `vars`, its answer lines back. Err is the call's exit code: the per-call cap, a
    /// budget stop, or 1 for any other failure (the reason said and recorded). A call stopped at
    /// the cap halves the next batch and a clean one lets it grow.
    pub(super) fn ask(
        &mut self,
        template: &str,
        vars: &[(&str, &str)],
        items: usize,
        label: &str,
    ) -> Result<Vec<String>, i32> {
        let file = self.prompts.join(template);
        let prompt = match render(&file, vars) {
            Ok(p) => p,
            Err(e) => {
                self.say(&format!(
                    "{label}: its prompt {} did not render",
                    file.display()
                ));
                eprintln!("{e}");
                self.why(&format!("{label}: its prompt did not render"));
                return Err(1);
            }
        };
        let (rc, out, err) = self.call(&file, &prompt);
        for l in err.lines().take(20) {
            eprintln!("{l}");
        }
        match rc {
            0 => fleet::budget::batch_note(&self.env, NAME, false, items as i64),
            CALLS_RC_CAPPED => {
                fleet::budget::batch_note(&self.env, NAME, true, items as i64);
                let next = fleet::budget::batch(&self.env, NAME, self.max);
                self.say(&format!("{label}: the call stopped at its per-call cap with {items} items; the next carries {next}"));
                self.why(&format!(
                    "{label}: a call of {items} stopped at the per-call cap"
                ));
                return Err(rc);
            }
            r if r == fleet::EX_TEMPFAIL => {
                self.budget_stop = true;
                self.say(&format!("{label}: stopped at its budget"));
                self.why("stopped at its budget");
                return Err(rc);
            }
            _ => {
                let first = out
                    .lines()
                    .chain(err.lines())
                    .find(|l| !l.trim().is_empty())
                    .map(|l| clean(l, 120))
                    .unwrap_or_default();
                let first = if first.is_empty() {
                    "no output".to_string()
                } else {
                    first
                };
                self.say(&format!("{label}: model call failed: {first}"));
                self.why(&format!("model call failed: {first}"));
                return Err(1);
            }
        }
        match answer_lines(&out) {
            Some(l) => Ok(l.into_iter().map(String::from).collect()),
            None => {
                self.say(&format!("{label}: model returned no answer block"));
                self.why(&format!("{label}: the model returned no answer block"));
                Err(1)
            }
        }
    }

    /// Run the command over `prompt` in a scratch directory: (exit, stdout, stderr).
    fn call(&self, template: &Path, prompt: &str) -> (i32, String, String) {
        let wd = scratch_dir();
        let Some(wd) = wd else {
            return (1, String::new(), "no scratch dir for the model call".into());
        };
        let mut c = Command::new(&self.cmd[0]);
        c.args(&self.cmd[1..])
            .arg("--rendered-prompt")
            .arg(template)
            .arg("-p")
            .current_dir(&wd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let res = c.spawn().map(|mut child| {
            let mut stdin = child.stdin.take();
            let text = format!("{prompt}\n");
            // A thread writes the prompt, so a model that answers before reading all of it cannot deadlock the pipes.
            let w = std::thread::spawn(move || {
                if let Some(s) = stdin.as_mut() {
                    let _ = s.write_all(text.as_bytes());
                }
            });
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let mut so = child.stdout.take();
            let mut se = child.stderr.take();
            let e = std::thread::spawn(move || {
                if let Some(s) = se.as_mut() {
                    let _ = s.read_to_end(&mut err);
                }
                err
            });
            if let Some(s) = so.as_mut() {
                let _ = s.read_to_end(&mut out);
            }
            let status = child.wait();
            let _ = w.join();
            let err = e.join().unwrap_or_default();
            (status.ok().and_then(|s| s.code()).unwrap_or(1), out, err)
        });
        let _ = std::fs::remove_dir_all(&wd);
        match res {
            Ok((rc, o, e)) => (
                rc,
                String::from_utf8_lossy(&o).into_owned(),
                String::from_utf8_lossy(&e).into_owned(),
            ),
            Err(e) => (127, String::new(), format!("{}: {e}", self.cmd[0])),
        }
    }
}

/// The template filled from `vars`; a name it uses that `vars` lacks is the renderer's to refuse.
fn render(file: &Path, vars: &[(&str, &str)]) -> Result<String, String> {
    let val = |n: &str| {
        vars.iter()
            .find(|(k, _)| *k == n)
            .map(|(_, v)| v.as_bytes())
    };
    let bytes = fleet::prompt::render(file, val)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// A new empty directory under the session's scratch (`$SCRATCH`), else the temp dir.
fn scratch_dir() -> Option<std::path::PathBuf> {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let base = std::env::var_os("SCRATCH")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let d = base.join(format!("{NAME}-call-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&d).ok().map(|()| d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_folds_punctuation_and_cuts_to_the_width() {
        assert_eq!(clean("a \u{2014} b\u{2026} \u{e9}x", 100), "a  -  b... x");
        assert_eq!(clean("abcdef", 3), "abc");
        assert_eq!(clean("two\nlines\ttab", 100), "twolinestab");
    }

    #[test]
    fn answer_lines_reads_each_block_and_none_without_a_start() {
        let out = "chatter\nINBOX-TRIAGE-START\n{\"n\":1}\nINBOX-TRIAGE-END\nmore\nINBOX-TRIAGE-START\n{\"n\":2}\n";
        assert_eq!(answer_lines(out).unwrap(), vec!["{\"n\":1}", "{\"n\":2}"]);
        assert!(answer_lines("INBOX-TRIAGE-END\nnothing").is_none());
    }

    #[test]
    fn answer_object_needs_a_numeric_n_and_floors_it() {
        assert_eq!(answer_object(r#"{"n": 2.9, "why": "x"}"#).unwrap().0, 2);
        assert!(answer_object(r#"{"n": "2"}"#).is_none());
        assert!(answer_object("not json").is_none());
        assert!(answer_object("[1]").is_none());
    }

    #[test]
    fn jstr_reads_null_and_false_as_empty() {
        let v: Value = serde_json::json!({"a": null, "b": false, "c": "x", "d": 3});
        assert_eq!(jstr(v.get("a")), "");
        assert_eq!(jstr(v.get("b")), "");
        assert_eq!(jstr(v.get("c")), "x");
        assert_eq!(jstr(v.get("d")), "3");
        assert_eq!(jstr(v.get("e")), "");
    }
}
