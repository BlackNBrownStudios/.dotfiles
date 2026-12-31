//! A JSONL file as its lines, and rows as JSON lines. What a line means is the reader's.

use crate::json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::ops::ControlFlow;
use std::path::Path;

/// Each line of `f` in turn, a bad byte as U+FFFD as jq reads it, until `each` breaks. One line is
/// held at a time, so a reader's memory follows what it keeps and not the file.
pub fn lines(f: &Path, mut each: impl FnMut(&str) -> ControlFlow<()>) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", f.display());
    let mut from = BufReader::new(File::open(f).map_err(failed)?);
    let mut buf = Vec::new();
    while from.read_until(b'\n', &mut buf).map_err(failed)? > 0 {
        let line = String::from_utf8_lossy(buf.strip_suffix(b"\n").unwrap_or(&buf));
        if each(&line).is_break() {
            break;
        }
        buf.clear();
    }
    Ok(())
}

/// The JSON values of FILE's lines, a line that does not parse skipped, none when unreadable.
pub fn values(file: &Path) -> Vec<Value> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(crate::json::parse)
        .collect()
}

/// The rows as JSON lines, with no newline after the last.
pub fn text(rows: &[Value]) -> String {
    let l: Vec<String> = rows.iter().map(Value::to_json).collect();
    l.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Scratch;

    #[test]
    fn lines_come_one_at_a_time_with_or_without_a_last_newline_until_a_break() {
        let s = Scratch::new("jsonl-lines");
        let f = s.0.join("f");
        std::fs::write(&f, b"a\n\nb\xff\nc").unwrap();
        let mut got = Vec::new();
        lines(&f, |l| {
            got.push(l.to_string());
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!(got, ["a", "", "b\u{fffd}", "c"]);
        let mut n = 0;
        lines(&f, |_| {
            n += 1;
            ControlFlow::Break(())
        })
        .unwrap();
        assert_eq!(n, 1);
        let e = lines(&s.0.join("none"), |_| ControlFlow::Continue(())).unwrap_err();
        assert!(e.contains("none: "), "{e}");
    }
}
