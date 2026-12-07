//! A line ledger read as it streams: one line at a time, so a ledger of tens of MB is never held
//! whole, and a line that is not UTF-8 is one bad line for the reader to count, never a failed
//! read that drops every line after it (agent-web-bug-bash-1207).

use std::io::{self, BufRead};

/// Each line of `r` without its `\n` or `\r\n`, as `str::lines` splits a text. A line that is
/// not UTF-8 comes as None; a read error comes as itself.
pub fn lines(r: impl BufRead) -> impl Iterator<Item = io::Result<Option<String>>> {
    r.split(b'\n').map(|l| {
        l.map(|mut b| {
            if b.last() == Some(&b'\r') {
                b.pop();
            }
            String::from_utf8(b).ok()
        })
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_line_that_is_not_utf8_is_one_none_and_the_rest_still_read() {
        let got: Vec<_> = super::lines(&b"a\r\n\xff\nb"[..])
            .map(Result::unwrap)
            .collect();
        assert_eq!(got, [Some("a".into()), None, Some("b".into())]);
    }
}
