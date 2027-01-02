//! The model-call step the two passes share: render a template, run `INBOX_TRIAGE_CMD` over it
//! from an empty directory (so no repo's Stop hook answers in place of the model), and read the
//! answer block back.

use super::{Pass, NAME};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

const START: &str = "INBOX-TRIAGE-START";
const END: &str = "INBOX-TRIAGE-END";

/// Model text as one printable ASCII line of at most `width` characters, punctuation folded
/// rather than dropped (then every other byte outside space..~ removed), cut at a
/// word's end, never inside one: a row cut mid-tag kept the stub (`#o` of `#of/<id>`) beside the
/// whole tag the filer carries back. One word wider than `width` is cut at it.
pub(super) fn clean(s: &str, width: usize) -> String {
    let s = s.replace('\u{2014}', " - ").replace('\u{2026}', "...");
    let s = s.replace('\u{2192}', "->").replace('\u{2190}', "<-");
    let fold = |c: char| match c {
        '\u{2013}' | '\u{2022}' | '\u{b7}' => Some('-'),
        '\u{2018}' | '\u{2019}' => Some('\''),
        '\u{201c}' | '\u{201d}' => Some('"'),
        '\u{a0}' => Some(' '),
        ' '..='~' => Some(c),
        _ => None,
    };
    let v: Vec<char> = s.chars().filter_map(fold).collect();
    if v.len() <= width {
        return v.into_iter().collect();
    }
    let mut s: String = v[..width].iter().collect();
    if v[width] != ' ' {
        if let Some(i) = s.rfind(' ') {
            s.truncate(i);
        }
    }
    s.truncate(s.trim_end_matches(' ').len());
    s
}

/// The lines between each `INBOX-TRIAGE-START` and the `INBOX-TRIAGE-END` after it (or the end
/// of the output); None when there is no start line.
pub(super) fn answer_lines(out: &str) -> Option<Vec<&str>> {
    let mut inside = false;
    let keep = |l: &&str| match *l {
        START | END => {
            inside = *l == START;
            false
        }
        _ => inside,
    };
    let lines = out.lines().filter(keep).collect();
    out.lines().any(|l| l == START).then_some(lines)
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

/// The first valid answer to each of `rows` rows as (row index, object); a row with none is left.
pub(super) fn answered(lines: &[String], rows: usize) -> Vec<(usize, Value)> {
    let mut seen = vec![false; rows];
    let mut keep = |(n, v): (i64, Value)| {
        let i = usize::try_from(n - 1).ok().filter(|i| *i < rows)?;
        (!std::mem::replace(&mut seen[i], true)).then_some((i, v))
    };
    lines
        .iter()
        .filter_map(|l| answer_object(l))
        .filter_map(&mut keep)
        .collect()
}

/// The numbered rows a model reads: `n. [id] text`, each cut to 300 characters.
pub(super) fn numbered(i: usize, id: &str, note: &str, text: &str) -> String {
    format!("{}. [{id}] {note}{text}", i + 1)
        .chars()
        .take(300)
        .collect()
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
        let out = self.call_model(template, vars, items, label, None)?;
        match answer_lines(&out) {
            Some(l) => Ok(l.into_iter().map(String::from).collect()),
            None => Err(self.fail_why(
                &format!("{label}: model returned no answer block"),
                &format!("{label}: the model returned no answer block"),
            )),
        }
    }

    /// The model call of [`Pass::ask`], its whole stdout back. With its own `cmd` (an `#ask`
    /// answer) the call leaves the batch size alone.
    pub(super) fn call_model(
        &mut self,
        template: &str,
        vars: &[(&str, &str)],
        items: usize,
        label: &str,
        cmd: Option<&[String]>,
    ) -> Result<String, i32> {
        let file = self.prompts.join(template);
        let val = |n: &str| {
            vars.iter()
                .find(|(k, _)| *k == n)
                .map(|(_, v)| v.as_bytes())
        };
        let prompt = fleet::prompt::render(&file, val).map_err(|e| {
            self.fail(&format!(
                "{label}: its prompt {} did not render: {e}",
                file.display()
            ))
        })?;
        let sized = cmd.is_none();
        let mut cmd = cmd.map_or_else(|| self.cmd.clone(), <[String]>::to_vec);
        cmd[0] = self.bin.join(&cmd[0]).display().to_string();
        let (rc, out, err) = call(&cmd, &file, &prompt);
        err.lines().take(20).for_each(|l| eprintln!("{l}"));
        let n = items as i64;
        match rc {
            0 if sized => fleet::budget::batch_note(&self.env, NAME, false, n),
            0 => {}
            _ if rc == fleet_base::EX_CAPPED && sized => {
                fleet::budget::batch_note(&self.env, NAME, true, n);
                let next = fleet::budget::batch(&self.env, NAME, self.max);
                return Err(self.cap(rc, &format!("{label}: the call stopped at its per-call cap with {items} items; the next carries {next}")));
            }
            _ if rc == fleet_base::EX_CAPPED => {
                return Err(self.cap(
                    rc,
                    &format!("{label}: the call stopped at its per-call cap"),
                ))
            }
            fleet_base::EX_TEMPFAIL => {
                self.budget_stop = true;
                self.fail_why(
                    &format!("{label}: stopped at its budget"),
                    "stopped at its budget",
                );
                return Err(rc);
            }
            _ => return Err(self.call_failed(label, &out, &err)),
        }
        Ok(out)
    }

    /// A call that failed: its first output line said and recorded; the sweep's exit back.
    fn call_failed(&mut self, label: &str, out: &str, err: &str) -> i32 {
        let first = out
            .lines()
            .chain(err.lines())
            .find(|l| !l.trim().is_empty());
        let first = clean(first.unwrap_or("no output"), 120);
        self.fail_why(
            &format!("{label}: model call failed: {first}"),
            &format!("model call failed: {first}"),
        )
    }

    /// A call stopped at its cap: said and recorded; its exit back.
    fn cap(&mut self, rc: i32, msg: &str) -> i32 {
        self.fail(msg);
        rc
    }
}

/// Run `cmd` over `prompt` (a file on its stdin) from a scratch directory: (exit, stdout, stderr).
pub(super) fn call(cmd: &[String], template: &Path, prompt: &[u8]) -> (i32, String, String) {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let base = std::env::var_os("SCRATCH").map_or_else(std::env::temp_dir, PathBuf::from);
    let wd = base.join(format!("{NAME}-call-{}-{n}", std::process::id()));
    let stdin = std::fs::create_dir_all(&wd)
        .and_then(|()| std::fs::write(wd.join("prompt"), [prompt, b"\n"].concat()))
        .and_then(|()| std::fs::File::open(wd.join("prompt")));
    let out = stdin.and_then(|f| {
        fleet_base::output(
            Command::new(&cmd[0])
                .args(&cmd[1..])
                .args([
                    "--rendered-prompt".as_ref(),
                    template.as_os_str(),
                    "-p".as_ref(),
                ])
                .current_dir(&wd)
                .stdin(f),
        )
    });
    let _ = std::fs::remove_dir_all(&wd);
    match out {
        Ok(o) => (
            o.status.code().unwrap_or(1),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
        ),
        Err(e) => (127, String::new(), format!("{}: {e}", cmd[0])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_folds_punctuation_and_cuts_to_the_width() {
        assert_eq!(clean("a \u{2014} b\u{2026} \u{e9}x", 100), "a  -  b... x");
        assert_eq!(clean("abcdef", 3), "abc");
        assert_eq!(clean("two\nlines\ttab", 100), "twolinestab");
        let arrow = clean("left\u{2014}right and a \u{2192} arrow", 100);
        assert_eq!(arrow, "left - right and a -> arrow");
        let s = "curly \u{2018}quotes\u{2019} an ellipsis\u{2026} a bullet \u{2022} a middot \u{b7} a \u{e9}";
        let want = "curly 'quotes' an ellipsis... a bullet - a middot - a ";
        assert_eq!(clean(s, 100), want);
    }

    #[test]
    fn clean_cuts_at_the_last_whole_word() {
        let row = "#agent #from/verify-gm-3-1 fix(ui): the menu flickers when a scene loads over the last one and the pause screen opens at the same time, too #size/s #of/gm-3 #owner/agent";
        let want = "#agent #from/verify-gm-3-1 fix(ui): the menu flickers when a scene loads over the last one and the pause screen opens at the same time, too #size/s";
        assert_eq!(clean(row, 150), want);
        assert_eq!(row[..150], format!("{want} #o")); // control: a character cut left the stub
        assert_eq!(clean("ab cd ef", 5), "ab cd");
        assert_eq!(clean("ab cd  ef", 7), "ab cd");
        assert_eq!(
            clean("fix(ui): a row #size/s", 40),
            "fix(ui): a row #size/s"
        );
        assert_eq!(clean("abcdefgh", 5), "abcde");
        let quoted = "\u{2018}a\u{2019}\u{a0}\u{201c}b\u{201d} \u{2022} c\u{2013}d";
        assert_eq!(clean(quoted, 40), "'a' \"b\" - c-d");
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

    #[test]
    fn each_row_takes_its_first_valid_answer() {
        let lines = [
            r#"{"n": 2, "a": "first"}"#,
            "chatter",
            r#"{"n": 2, "a": "second"}"#,
            r#"{"n": 0}"#,
            r#"{"n": 3}"#,
            r#"{"n": 1}"#,
        ]
        .map(String::from);
        let got = answered(&lines, 2);
        let rows: Vec<usize> = got.iter().map(|(i, _)| *i).collect();
        assert_eq!((rows, &got[0].1["a"]), (vec![1, 0], &"first".into()));
    }

    #[test]
    fn a_numbered_row_counts_from_one_and_is_cut() {
        assert_eq!(numbered(0, "s-1", "(x) ", "words"), "1. [s-1] (x) words");
        assert_eq!(numbered(0, "s-1", "", &"x".repeat(400)).len(), 300);
    }

    #[test]
    fn a_failed_call_is_reported_by_its_first_written_line() {
        for (out, err, want) in [
            ("\n  \nno login\nmore", "stderr", "no login"),
            ("", "\nboom\n", "boom"),
            ("", "", "no output"),
        ] {
            let mut p = Pass::default();
            assert_eq!(p.call_failed("route", out, err), 1);
            assert_eq!(p.whys, [format!("model call failed: {want}")]);
        }
    }

    /// A pass whose model is `body`, a shell script, over a one-line prompt at eight rows a call;
    /// `batch` is the size it learned before.
    fn modelled(name: &str, body: &str, batch: Option<i64>) -> (Pass, PathBuf) {
        let dir = std::env::temp_dir().join(format!("triage-model-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let model = dir.join("model");
        let body = format!("#!/bin/sh\n{body}\n");
        agent_core::exec_stub::write_exec(&model, &body);
        std::fs::write(dir.join("t.md"), "rows: {{rows}}\n").unwrap();
        let mut p = Pass {
            max: 8,
            prompts: dir.clone(),
            cmd: vec![model.display().to_string()],
            ..Default::default()
        };
        p.env.state_dir = dir.join("state");
        if let Some(n) = batch {
            // what a capped call of twice as many rows leaves
            fleet::budget::batch_note(&p.env, NAME, true, 2 * n);
        }
        (p, dir)
    }

    fn next_batch(p: &Pass) -> i64 {
        fleet::budget::batch(&p.env, NAME, p.max)
    }

    #[test]
    fn a_call_gives_back_its_answer_block_and_a_full_one_grows_the_batch() {
        let echo = "echo INBOX-TRIAGE-START; cat; echo INBOX-TRIAGE-END";
        let (mut p, dir) = modelled("ok", echo, Some(4));
        let got = p.ask("t.md", &[("other", "x"), ("rows", "one")], 4, "route");
        assert_eq!(got.unwrap()[0], "rows: one");
        assert_eq!((next_batch(&p), p.whys.len()), (5, 0));
        // an #ask answer's own command leaves the size alone
        let own = p.cmd.clone();
        assert!(p
            .call_model("t.md", &[("rows", "one")], 5, "ask", Some(&own))
            .is_ok());
        assert_eq!(next_batch(&p), 5);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn output_with_no_answer_block_or_a_missing_prompt_fails_the_call() {
        let (mut p, dir) = modelled("bare", "cat", None);
        assert_eq!(p.ask("t.md", &[("rows", "one")], 1, "route"), Err(1));
        assert_eq!(p.whys, ["route: the model returned no answer block"]);
        assert_eq!(p.ask("gone.md", &[], 1, "route"), Err(1));
        assert!(p.whys[1].contains("gone.md did not render"), "{:?}", p.whys);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_capped_call_halves_the_next_batch_but_not_for_an_ask() {
        let (mut p, dir) = modelled("cap", &format!("exit {}", fleet_base::EX_CAPPED), None);
        let own = p.cmd.clone();
        let asked = p.call_model("t.md", &[("rows", "one")], 8, "ask", Some(&own));
        assert_eq!((asked, next_batch(&p)), (Err(fleet_base::EX_CAPPED), 8));
        let routed = p.ask("t.md", &[("rows", "one")], 8, "route");
        assert_eq!((routed, next_batch(&p)), (Err(fleet_base::EX_CAPPED), 4));
        assert!(
            p.whys[1].ends_with("with 8 items; the next carries 4"),
            "{:?}",
            p.whys
        );
        assert!(!p.budget_stop);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_budget_stop_is_told_from_a_failed_call() {
        let (mut p, dir) = modelled("stop", "exit 75", None);
        let stop = Err(fleet_base::EX_TEMPFAIL);
        assert_eq!(p.ask("t.md", &[("rows", "one")], 1, "route"), stop);
        assert!(p.budget_stop);
        assert_eq!(p.whys, ["stopped at its budget"]);
        std::fs::remove_dir_all(dir).unwrap();
        let (mut p, dir) = modelled("fail", "echo no login; exit 2", None);
        assert_eq!(p.ask("t.md", &[("rows", "one")], 1, "route"), Err(1));
        assert!(!p.budget_stop);
        assert_eq!(p.whys, ["model call failed: no login"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
