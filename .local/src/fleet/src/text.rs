//! Shell idioms the ported bash read by, one copy for every tool: `$(cat f)`, the `none` an empty
//! list prints, `grep -F` in bytes ([`find`]), a shell text read without its comments
//! ([`uncomment`]), `[[:space:]]` ([`blank`]), a name byte ([`ident`]), awk's records, a lab
//! page's stage tag ([`head_tag`]) and `echo` to a reader that may close early ([`say`]).

use std::io::Write;
use std::path::Path;

/// `$(cat <path>)`: the file's text less its trailing newlines; `None` when it cannot be read.
pub fn cat(path: impl AsRef<Path>) -> Option<String> {
    let b = std::fs::read(path).ok()?;
    Some(
        String::from_utf8_lossy(&b)
            .trim_end_matches('\n')
            .to_string(),
    )
}

/// A list's text, or `none` when it is empty.
pub fn or_none(s: &str) -> &str {
    if s.is_empty() {
        "none"
    } else {
        s
    }
}

/// The first hashtag of `vocab` in the page's head, all above its first `## ` heading: a tag below
/// it is a fact about one task. One outside the vocabulary is ignored (lab-feed.sh `lab_head_tag`).
pub fn head_tag<'a>(page: &str, vocab: &[&'a str]) -> Option<&'a str> {
    page.lines()
        .take_while(|l| !l.starts_with("## "))
        .flat_map(str::split_whitespace)
        .filter_map(|w| w.strip_prefix('#'))
        .find_map(|w| {
            let tag: String = w
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(*c))
                .collect();
            vocab.iter().find(|v| **v == tag).copied()
        })
}

/// Where the bytes `n` first start in `s`, as `grep -F` finds them; an empty `n` is at 0.
pub fn find(s: &[u8], n: &[u8]) -> Option<usize> {
    if n.is_empty() {
        return Some(0);
    }
    s.windows(n.len()).position(|w| w == n)
}

/// `text` without its shell comments, one output line per kept input line, each ending in `\n`:
/// a line whose first non-blank is `#` is dropped, and a `#` that follows a blank outside quotes
/// cuts the line there (the blank stays). A backslash outside single quotes hides the next byte,
/// so `\#` and `\"` neither cut nor quote; an unclosed quote keeps the rest of its line. Bytes,
/// not characters: every delimiter is ASCII, so UTF-8 text reads as it does in a C locale.
pub fn uncomment(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for line in text.split_inclusive(|b| *b == b'\n') {
        if let Some(code) = code_of(line.strip_suffix(b"\n").unwrap_or(line)) {
            out.extend_from_slice(code);
            out.push(b'\n');
        }
    }
    out
}

/// The code part of one line, or None for a whole comment line.
fn code_of(line: &[u8]) -> Option<&[u8]> {
    if line.iter().find(|b| !blank(**b)) == Some(&b'#') {
        return None;
    }
    let mut quote = 0u8;
    let mut i = 0;
    while i < line.len() {
        let c = line[i];
        if quote == b'\'' {
            if c == quote {
                quote = 0;
            }
        } else if c == b'\\' {
            i += 1;
        } else if quote == b'"' {
            if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'#' && i > 0 && blank(line[i - 1]) {
            return Some(&line[..i]);
        }
        i += 1;
    }
    Some(line)
}

/// The first N bytes of S (a sha's short form, bash's `${s:0:N}`), all of S when shorter.
pub fn prefix(s: &str, n: usize) -> &str {
    s.get(..n).unwrap_or(s)
}

/// S without one leading C, bash's `${s#C}`: a version without its `v`, a tag without its `#`.
pub fn unprefix(s: &str, c: char) -> &str {
    s.strip_prefix(c).unwrap_or(s)
}

/// `blank` on a char: awk's `[[:space:]]`, jq's `\s`.
pub fn is_space(c: char) -> bool {
    c.is_ascii() && blank(c as u8)
}

/// `text` on stdout as the verb goes, so a later exit keeps what was said; a reader that closed early
/// (`| head -1`) ends the write quietly, as SIGPIPE ended the bash.
pub fn say(text: impl AsRef<[u8]>) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_ref()).and_then(|()| out.flush());
}

/// POSIX `[[:space:]]` in the C locale: space, tab, newline, vertical tab, form feed, carriage return.
pub fn blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `[A-Za-z0-9_]`: a byte a shell or C name goes on with.
pub fn ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The string, or `-` for an empty one.
pub fn dash(s: &str) -> &str {
    if s.is_empty() {
        "-"
    } else {
        s
    }
}

/// What follows the first `/`: a branch without its remote, a tmux target without its server.
pub fn after_slash(s: &str) -> &str {
    s.split_once('/').map_or(s, |(_, rest)| rest)
}

/// ` (note)` after a line's main text, nothing for an empty note.
pub fn paren(note: &str) -> String {
    if note.is_empty() {
        String::new()
    } else {
        format!(" ({note})")
    }
}

/// The records of `text` as awk reads them: split on `\n` alone, so a `\r` stays and a blank one is
/// kept; none of an empty text.
pub fn records(text: &str) -> impl Iterator<Item = &str> {
    text.strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .filter(move |_| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_and_unprefix_cut_as_bash_did() {
        assert_eq!(prefix("1234567890abcdef", 10), "1234567890");
        assert_eq!(prefix("abc", 10), "abc");
        assert_eq!(unprefix("v1.2.0", 'v'), "1.2.0");
        assert_eq!(unprefix("1.2.0", 'v'), "1.2.0");
        assert_eq!(unprefix("#urgent", '#'), "urgent");
    }

    #[test]
    fn or_none_and_cat_read_as_the_shell_did() {
        assert_eq!(or_none(""), "none");
        assert_eq!(or_none("a, b"), "a, b");
        assert_eq!(cat("/nonexistent/fleet-text"), None);
    }

    #[test]
    fn find_is_grep_f_in_bytes() {
        assert_eq!(find(b"abc", b"bc"), Some(1));
        assert_eq!(find(b"abc", b""), Some(0));
        assert_eq!(find(b"ab", b"abc"), None);
    }

    fn un(s: &str) -> String {
        String::from_utf8(uncomment(s.as_bytes())).unwrap()
    }

    #[test]
    fn whole_comment_lines_go_and_a_trailing_comment_is_cut_at_its_blank() {
        assert_eq!(
            un("# whole line\nrun a \"b # c\" d\nrun e # tail\nplain\\ text\n  # indented\n"),
            "run a \"b # c\" d\nrun e \nplain\\ text\n"
        );
    }

    #[test]
    fn a_hash_with_no_blank_before_it_stays() {
        assert_eq!(un("echo ${#x} a#b\n"), "echo ${#x} a#b\n");
        assert_eq!(un("x=1\t# tab\n"), "x=1\t\n");
    }

    #[test]
    fn quotes_and_backslashes_hide_a_hash() {
        assert_eq!(un("echo 'a # b' # c\n"), "echo 'a # b' \n");
        assert_eq!(un("echo \\# c\n"), "echo \\# c\n");
        // The blank before a hash counts even when a backslash hid it, as the awk it replaced read it.
        assert_eq!(un("echo \\ # c\n"), "echo \\ \n");
        assert_eq!(un("echo \"a \\\" # b\" # c\n"), "echo \"a \\\" # b\" \n");
        // A backslash is literal inside single quotes, so the quote still closes.
        assert_eq!(un("echo 'a\\' # c\n"), "echo 'a\\' \n");
        // An unclosed quote keeps the rest of its line, and the next line starts unquoted.
        assert_eq!(
            un("echo \"open # x\nnext # y\n"),
            "echo \"open # x\nnext \n"
        );
    }

    #[test]
    fn line_ends_are_kept_one_a_line() {
        assert_eq!(un(""), "");
        assert_eq!(un("\n"), "\n");
        assert_eq!(un("a\n\nb"), "a\n\nb\n");
        assert_eq!(un("a\r # c\r\n"), "a\r \n");
        assert_eq!(un("  \n#\n"), "  \n");
    }
}
