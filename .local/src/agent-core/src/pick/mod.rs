//! The test picker's reads of shell text (plan plesa-wlak-me-through-expressive-hamster P199,
//! P211, P212, P213): the judge (fleet::test_pick, P214) reads them in process, and `tests/pick.sh`,
//! `.local/lib/test-pick.sh` and `tests/pick-trace.sh` call them as `agent-core pick <verb>`. [`uncomment`] is the comment strip test-pick.sh reads
//! every script through, and fleet's release_state every workflow; [`span`] reads a file's function spans, [`code`] a line as code, [`reads`]
//! answers which functions a diff touches or names a word and whether a text calls one, [`graph`]
//! reads which files source which, [`close`] closes touched names over the calls of a set of files,
//! [`trace`] sums the function trace's scope and [`trace_read`] reads a change against its map, and
//! [`state`] builds what the judge matches a test against for one change list (P213).

pub mod close;
pub mod code;
pub mod graph;
pub mod reads;
pub mod span;
pub mod state;
pub mod trace;
pub mod trace_read;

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

/// POSIX `[[:space:]]` in the C locale: space, tab, newline, vertical tab, form feed, carriage return.
pub(crate) fn blank(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// `s[p]` starts a word: the line start, or a blank or a byte of `set` before it.
pub(crate) fn sep_before(s: &[u8], p: usize, set: &[u8]) -> bool {
    p == 0 || blank(s[p - 1]) || set.contains(&s[p - 1])
}

/// The records awk reads from `text`: its lines split at `\n`, a final newline ending the last one.
pub fn records(text: &[u8]) -> Vec<&[u8]> {
    let mut v: Vec<&[u8]> = text.split(|b| *b == b'\n').collect();
    if text.is_empty() || text.ends_with(b"\n") {
        v.pop();
    }
    v
}

#[cfg(test)]
mod tests {
    use super::{records, uncomment};

    #[test]
    fn records_split_as_awk_reads_them() {
        assert!(records(b"").is_empty());
        assert_eq!(records(b"\n"), vec![&b""[..]]);
        assert_eq!(records(b"a\n\nb"), vec![&b"a"[..], b"", b"b"]);
        assert_eq!(records(b"a\n"), vec![&b"a"[..]]);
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
