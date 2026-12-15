//! A shell conf (`KEY=value` lines agentctl sources) read without a shell, and the one link built
//! from one: the Langfuse sessions page. hub-core's fleet tab and `agent-ask trace` read them here.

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

/// A conf's (or a role's) `KEY=value` lines as agentctl sources them, in file order. Quotes are
/// stripped and `$HOME` expanded; nothing fancier is. A comment or a line whose left side is not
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
            unquote(v).replace("${HOME}", home).replace("$HOME", home),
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
}
