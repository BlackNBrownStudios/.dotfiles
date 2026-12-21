//! A shell conf (`KEY=value` lines agentctl sources) read without a shell, a value quoted for one
//! (`shell_quote`), and the one link built from one: the Langfuse sessions page. hub-core's fleet tab
//! and `agent-ask trace` read them here.

use std::collections::HashMap;
use std::path::Path;

/// `s` trimmed, with one level of matching `"` or `'` quotes removed.
pub fn unquote(s: &str) -> &str {
    let s = s.trim();
    s.strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .or_else(|| s.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
        .unwrap_or(s)
}

/// `s` as one shell word for a line a shell reads, `printf %q` style: bare when every byte is safe,
/// else backslashed, or `$'...'` when it holds a control character.
pub fn shell_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    // `#` and `~` are special only as a word's first byte, as bash's %q has them.
    let safe = |i: usize, c: char| {
        c.is_ascii_alphanumeric()
            || "_./-,:=+@%".contains(c)
            || !c.is_ascii()
            || (i > 0 && (c == '#' || c == '~'))
    };
    if s.chars().any(|c| c.is_control()) {
        let mut out = String::from("$'");
        for c in s.chars() {
            match c {
                '\'' | '\\' => {
                    out.push('\\');
                    out.push(c);
                }
                c if c.is_control() => out.push_str(&format!("\\{:03o}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('\'');
        return out;
    }
    let mut out = String::with_capacity(s.len());
    for (i, c) in s.chars().enumerate() {
        if !safe(i, c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// One `KEY=value` a conf sets, as the shell that sources it reads it.
#[derive(Debug, PartialEq)]
pub struct Assigned {
    pub key: String,
    /// The value; where `unread` is set, the text the shell would have evaluated is left in it.
    pub value: String,
    /// Why the value is not what the shell would set (`$(...)`, a variable nothing sets). A reader
    /// that acts on the value refuses it; one that shows it shows the text.
    pub unread: Option<String>,
}

/// A conf's (or a role's) assignments as the shell sources them, in file order, with no shell: quotes
/// and backslashes undone, a trailing comment dropped, a quoted value read on to the line that
/// closes it, `~`, `$NAME` and `${NAME}` filled from the lines above, else from `var`. What only a
/// shell can evaluate is marked `unread`, never guessed. A quote no later line closes costs only its
/// own line. A comment or any other line that is not an assignment is skipped.
pub fn read(text: &str, var: &dyn Fn(&str) -> Option<String>) -> Vec<Assigned> {
    let mut out: Vec<Assigned> = vec![];
    let mut rest = text;
    // the first assignment of the simple command being read: a command word after it unsets them all
    let mut cmd = 0;
    while !rest.is_empty() {
        let l = rest.trim_start();
        let l = l.strip_prefix("export ").map_or(l, str::trim_start);
        let Some((key, append, at)) = assigned_name(l) else {
            rest = l.split_once('\n').map_or("", |(_, r)| r);
            cmd = out.len();
            continue;
        };
        let known = |n: &str| {
            let above = out.iter().rev().find(|a| a.key == n);
            above.map(|a| a.value.clone()).or_else(|| var(n))
        };
        let mut w = word(at, &known);
        if append {
            w.value = known(key).unwrap_or_default() + &w.value;
        }
        out.push(Assigned {
            key: key.to_string(),
            value: w.value,
            unread: w.unread,
        });
        let after = w.rest.trim_start_matches([' ', '\t', '\r']);
        rest = after;
        if after.is_empty() || after.starts_with(['\n', '#']) {
            cmd = out.len();
        } else if let Some(next) = after.strip_prefix(';') {
            rest = next;
            cmd = out.len();
        } else if assigned_name(after).is_none() {
            // `A=x word`: the shell runs `word` with A set for it alone, so A keeps its whole line
            let (line, next) = at.split_once('\n').unwrap_or((at, ""));
            if let Some(last) = out.last_mut() {
                last.value = line.trim().to_string();
            }
            for a in &mut out[cmd..] {
                a.unread
                    .get_or_insert("the shell reads more than an assignment on its line".into());
            }
            rest = next;
            cmd = out.len();
        }
    }
    out
}

/// `NAME=` or `NAME+=` at the start of `l`: the name, whether it appends, and the text after the `=`.
fn assigned_name(l: &str) -> Option<(&str, bool, &str)> {
    let (k, v) = l.split_once('=')?;
    let name = k.strip_suffix('+').unwrap_or(k);
    let is_name = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    is_name.then_some((name, name.len() < k.len(), v))
}

/// A value's one shell word, why it is not evaluated whole, and the text after it.
struct Word<'a> {
    value: String,
    unread: Option<String>,
    rest: &'a str,
}

/// The shell word `s` starts with, its variables filled from `var`.
fn word<'a>(s: &'a str, var: &dyn Fn(&str) -> Option<String>) -> Word<'a> {
    let mut value = String::new();
    let mut unread: Option<String> = None;
    let mut quote: Option<char> = None;
    let mut tilde = true; // an unquoted `~` here names a home: the value's start, or after a `:`
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let at = rest;
        rest = &rest[c.len_utf8()..];
        let next = rest.chars().next();
        let home = std::mem::replace(&mut tilde, quote.is_none() && c == ':');
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some('\''), _) => value.push(c),
            (None, '"' | '\'') => quote = Some(c),
            (_, '\\') => {
                let Some(n) = next else {
                    value.push(c);
                    continue;
                };
                rest = &rest[n.len_utf8()..];
                if quote.is_some() && !"$`\"\\\n".contains(n) {
                    value.push(c);
                }
                if n != '\n' {
                    value.push(n);
                }
            }
            (_, '$') => {
                let (name, after) = var_name(rest);
                match name.map(|n| (n, var(n))) {
                    Some((_, Some(v))) => {
                        value.push_str(&v);
                        rest = after;
                    }
                    Some((n, None)) => {
                        unread.get_or_insert(format!("${n} is not set"));
                        value.push_str(&at[..at.len() - after.len()]);
                        rest = after;
                    }
                    None => {
                        value.push(c);
                        let special = |n: char| "({@*#?$!-0123456789".contains(n);
                        let ansi = |n: char| quote.is_none() && (n == '"' || n == '\'');
                        if next.is_some_and(|n| special(n) || ansi(n)) {
                            unread.get_or_insert("only a shell can evaluate its `$`".into());
                        }
                    }
                }
            }
            (_, '`') => {
                value.push(c);
                unread.get_or_insert("only a shell can run its backticks".into());
            }
            (None, '~') if home => {
                let whole = next.is_none_or(|n| n == '/' || n == ':' || ends_word(n));
                match var("HOME").filter(|_| whole) {
                    Some(h) => value.push_str(&h),
                    None => {
                        value.push(c);
                        unread.get_or_insert("its `~` names no home known here".into());
                    }
                }
            }
            (None, _) if ends_word(c) => {
                rest = at;
                break;
            }
            _ => value.push(c),
        }
    }
    if quote.is_some() {
        let (line, next) = s.split_once('\n').unwrap_or((s, ""));
        return Word {
            value: line.trim().to_string(),
            unread: Some("it opens a quote no line closes".into()),
            rest: next,
        };
    }
    Word {
        value,
        unread,
        rest,
    }
}

/// Whether an unquoted `c` ends a shell word.
fn ends_word(c: char) -> bool {
    c.is_ascii_whitespace() || ";&|<>()".contains(c)
}

/// The variable a `$` names, `NAME` or `{NAME}`, and the text after it; None for any other `$`.
fn var_name(s: &str) -> (Option<&str>, &str) {
    let braced = s.strip_prefix('{');
    let t = braced.unwrap_or(s);
    let end = t
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(t.len());
    let (name, after) = t.split_at(end);
    let after = match braced {
        Some(_) => after.strip_prefix('}'),
        None => Some(after),
    };
    match after {
        Some(a) if !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) => {
            (Some(name), a)
        }
        _ => (None, s),
    }
}

/// `read` for a reader that shows the values or takes them as text: each key and value in file order,
/// `$HOME` the one variable known from outside the file.
pub fn assignments(text: &str, home: &str) -> Vec<(String, String)> {
    read(text, &|n| (n == "HOME").then(|| home.to_string()))
        .into_iter()
        .map(|a| (a.key, a.value))
        .collect()
}

/// The `assignments` for the keys asked for; a later line wins, as in the shell.
pub fn kv(text: &str, keys: &[&str], home: &str) -> HashMap<String, String> {
    assignments(text, home)
        .into_iter()
        .filter(|(k, _)| keys.contains(&k.as_str()))
        .collect()
}

/// `<SO_LF_URL>/project/<SO_LF_PROJECT>/sessions/` from nightly-measure.conf; empty when either
/// is unset. A session's page is this plus its id.
pub fn langfuse_sessions(conf: &Path) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let text = std::fs::read_to_string(conf).unwrap_or_default();
    let kv = kv(&text, &["SO_LF_URL", "SO_LF_PROJECT"], &home);
    match (kv.get("SO_LF_URL"), kv.get("SO_LF_PROJECT")) {
        (Some(u), Some(p)) if !u.is_empty() && !p.is_empty() => {
            format!("{}/project/{p}/sessions/", u.trim_end_matches('/'))
        }
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_line_wins_and_quotes_and_home_are_read() {
        let t = "# c\nexport A=\"$HOME/x\"\nB='y'\nA=${HOME}/z\nnot a name=1\n";
        let kv = kv(t, &["A", "B"], "/h");
        assert_eq!(kv["A"], "/h/z");
        assert_eq!(kv["B"], "y");
        assert_eq!(assignments(t, "/h").len(), 3);
    }

    #[test]
    fn a_quoted_value_wrapped_over_lines_reads_whole() {
        let t = "A=\"a@repo=0\n  b@repo=0\"\nB=1\nC='x\ny'\nD=\"one\"\n";
        let kv = kv(t, &["A", "B", "C", "D"], "/h");
        assert_eq!(kv["A"], "a@repo=0\n  b@repo=0");
        assert_eq!(kv["B"], "1");
        assert_eq!(kv["C"], "x\ny");
        assert_eq!(kv["D"], "one");
        // negative control: a value the line closes takes no next line
        assert_eq!(assignments("A=\"x\"\nB=\"y\"\n", "/h").len(), 2);
    }

    #[test]
    fn a_quote_no_line_closes_costs_only_its_own_key() {
        let t = "D=\"oops\nBUDGET_DAY_USD=5\nMAX_CALLS_HOUR=10\n";
        let kv = kv(t, &["D", "BUDGET_DAY_USD", "MAX_CALLS_HOUR"], "/h");
        assert_eq!(kv["BUDGET_DAY_USD"], "5");
        assert_eq!(kv["MAX_CALLS_HOUR"], "10");
        // an escaped quote does not close a double-quoted value; the next plain one does
        let kv = kv_of("A=\"a \\\" b\nc\"\nB=1\n");
        assert_eq!(kv["A"], "a \" b\nc");
        assert_eq!(kv["B"], "1");
    }

    fn kv_of(t: &str) -> HashMap<String, String> {
        kv(t, &["A", "B"], "/h")
    }

    /// Each value as `read` has it, HOME=/h and E=env known outside the text; Err is why it is unread.
    fn vals(t: &str) -> Vec<(String, Result<String, String>)> {
        let var = |n: &str| match n {
            "HOME" => Some("/h".to_string()),
            "E" => Some("env".to_string()),
            _ => None,
        };
        let one = |a: Assigned| (a.key, a.unread.map_or(Ok(a.value), Err));
        read(t, &var).into_iter().map(one).collect()
    }

    #[test]
    fn a_value_reads_as_the_shell_that_sources_it_has_it() {
        // each want is what `bash -c '. <file>; printf %s "$A"'` prints for the text
        for (t, want) in [
            ("A=singleton # one", "singleton"),
            ("A=\"tools\" # t", "tools"),
            ("A='p.md'\t# note", "p.md"),
            ("A=a#b", "a#b"),
            ("A=", ""),
            ("A= # none", ""),
            ("A=\"a # b\"", "a # b"),
            ("A=\"a\"'b'c", "abc"),
            ("A=a\\ b", "a b"),
            ("A=\"x\\y \\$E\"", "x\\y $E"),
            ("A=a\\\nb", "ab"),
            ("B=/x\nA=\"$B/y:${B}z\"", "/x/y:/xz"),
            ("A=$E", "env"),
            ("A='$E'", "$E"),
            ("A=~/p:~/q", "/h/p:/h/q"),
            ("A=\"~/p\"", "~/p"),
            ("A=\"5$\"", "5$"),
            ("A=x; B=y", "x"),
            ("B=y A=x", "x"),
            ("export  A=x", "x"),
            ("A=x\nA+=\" y\"", "x y"),
            ("A=it\\'s", "it's"),
        ] {
            let got = vals(t).into_iter().rev().find(|(k, _)| k == "A");
            assert_eq!(got.unwrap().1.as_deref(), Ok(want), "{t}");
        }
    }

    #[test]
    fn a_value_only_a_shell_can_evaluate_is_marked_and_its_text_kept() {
        for (t, why, text) in [
            ("A=$(date +%s)", "its `$`", "$(date +%s)"),
            ("A=\"$(date)\"", "its `$`", "$(date)"),
            ("A=\"${E:-x}\"", "its `$`", "${E:-x}"),
            ("A=`date`", "backticks", "`date`"),
            ("A=\"$NOPE/x\"", "$NOPE is not set", "$NOPE/x"),
            ("A=$'a'", "its `$`", "$a"),
            ("A=~bob/x", "names no home", "~bob/x"),
            ("A=some words", "more than an assignment", "some words"),
            ("A=(x y)", "more than an assignment", "(x y)"),
            ("A=\"open", "no line closes", "\"open"),
        ] {
            let got = &vals(&format!("{t}\nB=1\n"));
            assert!(got[0].1.as_ref().is_err_and(|e| e.contains(why)), "{got:?}");
            assert_eq!(assignments(t, "/h")[0].1, text, "{t}");
            // negative control: the line after it still reads
            assert_eq!(got[1], ("B".into(), Ok("1".into())), "{t}");
        }
    }

    #[test]
    fn shell_quote_is_one_word() {
        assert_eq!(shell_quote("/h/.claude-b"), "/h/.claude-b");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("a b'c"), "a\\ b\\'c");
        assert_eq!(shell_quote("~x"), "\\~x");
        assert_eq!(shell_quote("o/r#1"), "o/r#1");
        assert_eq!(shell_quote("#x"), "\\#x");
        assert_eq!(shell_quote("a~b"), "a~b");
        assert_eq!(shell_quote("a\nb"), "$'a\\012b'");
    }
}
