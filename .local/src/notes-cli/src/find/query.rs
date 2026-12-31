//! A query as `notes find` reads it: words, `#tag` filters, phrases and exclusions, and the
//! tokens and stems both the query and the notes are cut into.

use std::collections::HashSet;

/// Words too common to carry meaning in a question ("how did I set up sso").
const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "did", "do", "does", "for", "from",
    "has", "have", "how", "i", "in", "is", "it", "its", "me", "my", "of", "on", "or", "our", "set",
    "so", "that", "the", "this", "to", "up", "use", "was", "we", "what", "when", "where", "which",
    "who", "why", "with", "you",
];

/// A parsed query.
#[derive(Debug, Default, PartialEq)]
pub struct Query {
    pub words: Vec<String>,
    pub tags: Vec<String>,
    pub phrases: Vec<String>,
    pub exclude: Vec<String>,
    /// (word, the word joined to its neighbour): `back up` also asks for `backup`, `log in`
    /// for `login`. Taken before stopwords go, since the second half is often one.
    pub joins: Vec<(String, String)>,
}

pub fn parse_query(q: &str) -> Query {
    let mut out = Query::default();
    let mut rest = String::new();
    // Pull out "quoted phrases" first; their words also count as query words.
    let mut in_quote = false;
    let mut cur = String::new();
    for c in q.chars() {
        if c == '"' {
            if in_quote && !cur.trim().is_empty() {
                out.phrases.push(cur.trim().to_lowercase());
                rest.push(' ');
                rest.push_str(&cur);
                rest.push(' ');
            }
            cur.clear();
            in_quote = !in_quote;
        } else if in_quote {
            cur.push(c);
        } else {
            rest.push(c);
        }
    }
    if in_quote {
        rest.push_str(&cur); // an unclosed quote is just words
    }
    for tok in rest.split_whitespace() {
        if let Some(t) = tok.strip_prefix('#') {
            let t =
                t.trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '/' && c != '_');
            if !t.is_empty() {
                out.tags.push(t.to_lowercase());
            }
        } else if let Some(w) = tok.strip_prefix('-').filter(|w| !w.is_empty()) {
            out.exclude.extend(tokenize(w));
        } else {
            out.words.extend(tokenize(tok));
        }
    }
    for pair in out.words.windows(2) {
        let joined = stem(&format!("{}{}", pair[0], pair[1]));
        out.joins.push((pair[0].clone(), joined.clone()));
        out.joins.push((pair[1].clone(), joined));
    }
    out.words = content_words(out.words);
    let mut seen = HashSet::new();
    out.words.retain(|w| seen.insert(w.clone()));
    out
}

/// `words` without the stopwords, or as they are when nothing else is left.
pub(crate) fn content_words(words: Vec<String>) -> Vec<String> {
    let content: Vec<String> = words
        .iter()
        .filter(|w| !STOPWORDS.contains(&w.as_str()))
        .cloned()
        .collect();
    if content.is_empty() {
        words
    } else {
        content
    }
}

/// Call `f` with each token of `text`: a lowercase alphanumeric run of length 2+ (or any
/// digit run), stemmed. One reused buffer, no allocation per token: this loop is the scan.
pub(super) fn for_each_token(text: &str, mut f: impl FnMut(&str)) {
    let mut buf = String::with_capacity(32);
    let mut flush = |buf: &mut String| {
        if !buf.is_empty() {
            if buf.len() >= 2 || buf.bytes().all(|c| c.is_ascii_digit()) {
                stem_in_place(buf);
                f(buf);
            }
            buf.clear();
        }
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            buf.push(c.to_ascii_lowercase());
        } else if c.is_alphanumeric() {
            buf.extend(c.to_lowercase());
        } else {
            flush(&mut buf);
        }
    }
    flush(&mut buf);
}

/// Tokens of `text` as owned strings (queries, aliases).
pub fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for_each_token(text, |t| out.push(t.to_string()));
    out
}

/// A light suffix stemmer: enough that "tests", "testing" and "tested" meet "test", applied
/// the same way to notes and queries, so its odd outputs ("bas" for "based") still match.
pub fn stem(w: &str) -> String {
    let mut s = w.to_string();
    stem_in_place(&mut s);
    s
}

fn stem_in_place(w: &mut String) {
    let n = w.len();
    if !w.is_ascii() {
        return;
    }
    if n > 4 && w.ends_with("ies") {
        w.truncate(n - 3);
        w.push('y');
    } else if n > 5 && w.ends_with("ing") {
        w.truncate(n - 3);
    } else if n > 4
        && ((w.ends_with("ed") && !w.ends_with("eed"))
            || w.ends_with("sses")
            || w.ends_with("xes")
            || w.ends_with("ches")
            || w.ends_with("shes"))
    {
        w.truncate(n - 2);
    } else if n > 3
        && w.ends_with('s')
        && !w.ends_with("ss")
        && !w.ends_with("us")
        && !w.ends_with("is")
    {
        w.truncate(n - 1);
    }
}
