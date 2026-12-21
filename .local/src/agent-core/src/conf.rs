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

/// A conf's (or a role's) `KEY=value` lines as agentctl sources them, in file order. Quotes are
/// stripped and `$HOME` expanded; nothing fancier is. A quoted value the line does not close runs
/// on to the line that does, joined by newlines, as the shell reads it (a long DELAY_RULES wrapped
/// over lines); one no later line closes stays the one line it is, so the keys after it still read.
/// A comment or a line whose left side is not a shell name is skipped.
pub fn assignments(text: &str, home: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let l = lines[i].trim();
        i += 1;
        let l = l.strip_prefix("export ").unwrap_or(l);
        let Some((k, v)) = l.split_once('=') else {
            continue;
        };
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        let mut v = v.to_string();
        if let Some(q) = open_quote(&v) {
            if let Some(n) = lines[i..].iter().position(|m| closes(m, q)) {
                for more in &lines[i..=i + n] {
                    v.push('\n');
                    v.push_str(more);
                }
                i += n + 1;
            }
        }
        out.push((
            k.to_string(),
            unquote(&v).replace("${HOME}", home).replace("$HOME", home),
        ));
    }
    out
}

/// The quote a value opens and does not close on its own line; None for any other value.
fn open_quote(v: &str) -> Option<char> {
    let v = v.trim_start();
    let q = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    (!closes(&v[1..], q)).then_some(q)
}

/// Whether `line` holds the quote `q` closing: inside double quotes a `\"` is no closer.
fn closes(line: &str, q: char) -> bool {
    let mut esc = false;
    for c in line.chars() {
        if c == q && !esc {
            return true;
        }
        esc = q == '"' && c == '\\' && !esc;
    }
    false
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
        assert_eq!(kv["A"], "a \\\" b\nc");
        assert_eq!(kv["B"], "1");
    }

    fn kv_of(t: &str) -> HashMap<String, String> {
        kv(t, &["A", "B"], "/h")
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
