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

/// `v` less the comment a shell drops from it: from a `#` that follows a blank, outside quotes. A
/// character after a backslash is plain text, except in single quotes, where the backslash is.
fn uncomment(v: &str) -> &str {
    let (mut quote, mut prev) = (None, 'x');
    let mut chars = v.char_indices();
    while let Some((i, c)) = chars.next() {
        match quote {
            q if c == '\\' && q != Some('\'') => {
                chars.next();
            }
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '\'' => quote = Some(c),
            None if c == '#' && prev.is_whitespace() => return &v[..i],
            None => {}
        }
        prev = c;
    }
    v
}

/// A conf's (or a role's) `KEY=value` lines as agentctl sources them, in file order. Quotes and a
/// trailing comment are stripped and `$HOME` expanded; nothing fancier is. A comment or a line whose left side is not
/// a shell name is skipped.
pub fn assignments(text: &str, home: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    for l in text.lines() {
        let l = l.trim();
        let l = l.strip_prefix("export ").unwrap_or(l);
        let Some((k, v)) = l.split_once('=') else {
            continue;
        };
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        out.push((
            k.to_string(),
            unquote(uncomment(v))
                .replace("${HOME}", home)
                .replace("$HOME", home),
        ));
    }
    out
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
    fn a_trailing_comment_is_no_part_of_the_value() {
        let t = "A=24  # one day\nB=\"x=1 # y\" # note\nC=o/r#1\nD= # none\nE='it # s'\nF=\"5\\\" disk #2\" # c\nG='a\\' # c\n";
        let got: Vec<String> = assignments(t, "/h").into_iter().map(|(_, v)| v).collect();
        assert_eq!(
            got,
            [
                "24",
                "x=1 # y",
                "o/r#1",
                "",
                "it # s",
                "5\\\" disk #2",
                "a\\"
            ]
        );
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
