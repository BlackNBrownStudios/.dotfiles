//! Reading a transcript: its whole text, its tail, and the entry helpers every rule shares.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

use serde_json::Value;

/// Truncate to `n` characters (char-safe, never splits a multibyte char).
pub(super) fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The last `n` lines of a transcript's text.
pub(super) fn tail_lines(text: &str, n: usize) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].to_vec()
}

/// How many of a transcript's last lines `turns` reads.
pub(super) const TURNS_TAIL: usize = 200; // mechanism: the summary rule, which the streamed row matches

/// Parse JSONL lines, keeping only assistant/user events in order.
pub(super) fn turns(text: &str) -> Vec<Value> {
    tail_lines(text, TURNS_TAIL)
        .into_iter()
        .filter_map(turn)
        .collect()
}

/// Line `l` as an assistant or user event, None for any other line.
pub(super) fn turn(l: &str) -> Option<Value> {
    serde_json::from_str::<Value>(l).ok().filter(|v| {
        matches!(
            v.get("type").and_then(Value::as_str),
            Some("assistant") | Some("user")
        )
    })
}

/// Whole transcript text. Empty on any read error. A byte that is not UTF-8 becomes U+FFFD, so it
/// changes its own line only: the line parses as no event, or keeps the replacement in its text.
pub(super) fn read(path: &Path) -> String {
    fs::read(path).map_or_else(|_| String::new(), |b| lossy(path, b))
}

/// Says on stderr that `path` holds a byte that is not UTF-8, the first time only.
fn warn_once(path: &Path) {
    static SEEN: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if !seen.iter().any(|p| p == path) {
        seen.push(path.to_path_buf());
        eprintln!(
            "transcript: {}: a byte is not UTF-8, replaced with U+FFFD",
            path.display()
        );
    }
}

/// `bytes` as text, a bad byte replaced and reported on stderr once per file for the process.
fn lossy(path: &Path, bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => {
            warn_once(path);
            String::from_utf8_lossy(e.as_bytes()).into_owned()
        }
    }
}

/// Each line of the transcript as `read(path).lines()` gives it, one at a time,
/// so no more than the longest line is held. False when the file cannot be read; a line that is
/// not UTF-8 is read with its bad byte replaced and reported, as `read` gives it.
pub(super) fn each_line(path: &Path, mut f: impl FnMut(&str)) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let mut r = BufReader::new(file);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match r.read_until(b'\n', &mut buf) {
            Ok(0) => return true,
            Ok(_) => {}
            Err(_) => return false,
        }
        let line = buf.strip_suffix(b"\n").unwrap_or(&buf);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        match std::str::from_utf8(line) {
            Ok(l) => f(l),
            Err(_) => {
                warn_once(path);
                f(&String::from_utf8_lossy(line));
            }
        }
    }
}

/// The transcript's last `bytes`, from the first whole line in them. Empty on any read error.
pub(super) fn read_tail(path: &Path, bytes: u64) -> String {
    let Ok(mut f) = File::open(path) else {
        return String::new();
    };
    let start = f.metadata().map_or(0, |m| m.len()).saturating_sub(bytes);
    let mut buf = Vec::new();
    if f.seek(SeekFrom::Start(start)).is_err() || f.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    if start > 0 {
        let cut = buf
            .iter()
            .position(|&b| b == b'\n')
            .map_or(buf.len(), |i| i + 1);
        buf.drain(..cut);
    }
    lossy(path, buf)
}

/// An entry the session wrote itself: a main-thread assistant turn, not a subagent's.
pub(super) fn own_turn(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("assistant")
        && v.get("isSidechain").and_then(Value::as_bool) != Some(true)
}

pub(super) fn content_blocks(v: &Value) -> &[Value] {
    v.pointer("/message/content")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The text of a tool result or a queued prompt: a string, or its parts' string `text` joined by newlines.
pub(super) fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The most of one message a card or a transcript page shows.
const MAX_TEXT: usize = 4000;

/// `s` cut to `MAX_TEXT` characters, marked `[...]` when cut.
pub fn clip(s: &str) -> String {
    if s.chars().count() <= MAX_TEXT {
        return s.to_string();
    }
    let mut out: String = s.chars().take(MAX_TEXT).collect();
    out.push_str("\n[...]");
    out
}

/// A JSON string's text, empty for anything else.
pub fn str_of(v: Option<&Value>) -> String {
    v.and_then(Value::as_str).unwrap_or("").to_string()
}

/// A tool call's input: the command or path when there is an obvious one, else the JSON.
pub fn tool_input(v: Option<&Value>) -> String {
    let Some(v) = v else { return String::new() };
    for key in [
        "command",
        "file_path",
        "pattern",
        "url",
        "prompt",
        "description",
    ] {
        if let Some(s) = v.get(key).and_then(Value::as_str) {
            return s.to_string();
        }
    }
    v.to_string()
}

/// `2026-10-27T22:31:45.360Z` (UTC, optional fraction) -> epoch seconds. Anything else is None.
pub fn iso_epoch(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || !s.ends_with('Z')
    {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hh, mm, ss) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let days = crate::days_from_civil(y, m, d);
    u64::try_from(days * 86_400 + hh * 3600 + mm * 60 + ss).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_byte_spoils_its_own_line_only() {
        let dir = std::env::temp_dir().join(format!("transcript-read-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.jsonl");
        let good = br#"{"type":"user","message":{"content":"hi"}}"#;
        let mut b = good.to_vec();
        b.extend_from_slice(b"\n{\"type\":\"assi\xffstant\"}\n");
        b.extend_from_slice(good);
        b.push(b'\n');
        fs::write(&p, &b).unwrap();
        assert_eq!(turns(&read(&p)).len(), 2);
        let mut seen = Vec::new();
        assert!(each_line(&p, |l| seen.push(l.to_string())));
        assert_eq!(seen.len(), 3);
        assert_eq!(seen.iter().filter_map(|l| turn(l)).count(), 2);
        assert_eq!(turns(&read_tail(&p, 1 << 20)).len(), 2);
        let _ = fs::remove_dir_all(dir);
    }
}
