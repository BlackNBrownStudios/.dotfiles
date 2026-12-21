//! One pass over a transcript for what `session` and `backfill` read from it: tokens, models, the
//! wall time, the title and the first request.
//!
//! Tokens are deduped by requestId, or message.id when a record has none (a gateway session). A
//! streamed response writes one record per chunk and each repeats the same cumulative usage (542
//! assistant records, 272 requests in one measured file), so summing records doubles the total. A
//! record with neither id, or a `<synthetic>` stub (an interrupt or API error), is no response.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use super::registry;
use super::requests::First;
use crate::json::{self, Value};

/// Token counts by kind, in the order a session's JSON lists them.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Tokens {
    pub input: f64,
    pub output: f64,
    pub cache_creation: f64,
    pub cache_read: f64,
}

impl Tokens {
    pub fn total(&self) -> f64 {
        self.input + self.output + self.cache_creation + self.cache_read
    }

    fn zip(self, o: Tokens, f: fn(f64, f64) -> f64) -> Tokens {
        Tokens {
            input: f(self.input, o.input),
            output: f(self.output, o.output),
            cache_creation: f(self.cache_creation, o.cache_creation),
            cache_read: f(self.cache_read, o.cache_read),
        }
    }
}

/// What a transcript says of its session. The tokens are the main thread's only.
#[derive(Debug, Default)]
pub struct Transcript {
    pub tokens: Tokens,
    pub requests: usize,
    pub models: BTreeSet<String>,
    pub duration_s: i64,
    pub title: String,
    pub first: First,
}

/// The transcript of session `id`: the one its registry row names, else the one found under
/// `~/.claude/projects`.
pub fn path_of(root: &Path, id: &str) -> Option<PathBuf> {
    let needle = format!("\"session_id\":\"{id}\"");
    let named = registry::files(root, "").into_iter().find_map(|f| {
        let text = std::fs::read(f).ok()?;
        String::from_utf8_lossy(&text)
            .lines()
            .filter(|l| l.contains(&needle))
            .filter_map(json::parse)
            .filter_map(|r| Some(PathBuf::from(r.at("transcript").as_str()?)))
            .find(|t| t.is_file())
    });
    named.or_else(|| {
        let name = format!("{id}.jsonl");
        if name.contains('/') {
            return None;
        }
        std::fs::read_dir(Path::new(&crate::var("HOME")).join(".claude/projects"))
            .ok()?
            .flatten()
            .map(|d| d.path().join(&name))
            .find(|t| t.is_file())
    })
}

/// The first `"timestamp":"..."` of a line.
fn stamp(line: &str) -> Option<&str> {
    line.split("\"timestamp\":\"").skip(1).find_map(|r| {
        let end = r.find('"')?;
        Some(&r[..end])
    })
}

/// Seconds from the first stamp to the last, 0 when either is missing, unread or they run back.
fn span(first: &str, last: &str) -> i64 {
    let at = crate::clock::stamp_epoch;
    match (at(first), at(last)) {
        (Some(a), Some(b)) => (b - a).max(0),
        _ => 0,
    }
}

/// An `ai-title` line's title: one line, 100 characters at most.
fn title(line: &str) -> String {
    let d = json::parse(line).unwrap_or(Value::Null);
    let text = d.at("aiTitle").as_str().unwrap_or("").replace('\n', " ");
    json::head(&text, 100).trim_end().to_string()
}

/// The transcript at `path`, read a line at a time (these files reach hundreds of MB) and parsed
/// only where a line can matter.
pub fn read(path: &Path) -> std::io::Result<Transcript> {
    let mut r = BufReader::new(std::fs::File::open(path)?);
    let mut out = Transcript::default();
    let mut by_request: HashMap<String, Tokens> = HashMap::new();
    let (mut first, mut last, mut ai_title) = (String::new(), String::new(), String::new());
    let mut buf = Vec::new();
    while r.read_until(b'\n', &mut buf)? > 0 {
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim_end();
        if let Some(t) = stamp(line) {
            if first.is_empty() {
                first = t.into();
            }
            last.clear();
            last.push_str(t);
        }
        if line.contains("\"type\":\"ai-title\"") {
            ai_title = line.into();
        }
        let request = line.contains("\"api-request") && !out.first.known();
        if request || line.contains("\"type\":\"assistant\"") {
            let d = json::parse(line).unwrap_or(Value::Null);
            out.first.read(&d);
            response(&d, &mut by_request, &mut out.models);
        }
        buf.clear();
    }
    out.requests = by_request.len();
    out.tokens = by_request
        .into_values()
        .fold(Tokens::default(), |a, b| a.zip(b, |x, y| x + y));
    out.duration_s = span(&first, &last);
    out.title = title(&ai_title);
    Ok(out)
}

/// One record folded in, when it is a response's: its usage is cumulative, so the largest of each
/// count is the response's.
fn response(d: &Value, by_request: &mut HashMap<String, Tokens>, models: &mut BTreeSet<String>) {
    let m = d.at("message");
    let model = m.at("model").as_str();
    if d.at("type").as_str() != Some("assistant") || model == Some("<synthetic>") {
        return;
    }
    let id = |v: &Value| v.as_str().filter(|k| !k.is_empty()).map(String::from);
    let Some(key) = id(d.at("requestId")).or_else(|| id(m.at("id"))) else {
        return;
    };
    models.extend(model.map(String::from));
    let u = m.at("usage");
    let seen = Tokens {
        input: u.at("input_tokens").f(),
        output: u.at("output_tokens").f(),
        cache_creation: u.at("cache_creation_input_tokens").f(),
        cache_read: u.at("cache_read_input_tokens").f(),
    };
    let slot = by_request.entry(key).or_default();
    *slot = slot.zip(seen, f64::max);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn of(lines: &[&str]) -> Transcript {
        let dir = Scratch::new("usage-transcript");
        let f = dir.0.join("t.jsonl");
        write(&f, &lines.join("\n"));
        read(&f).unwrap()
    }

    #[test]
    fn a_response_counts_once_at_its_largest_and_a_stub_never() {
        let t = of(&[
            r#"{"type":"assistant","timestamp":"2026-01-01T00:00:00.000Z","requestId":"a","message":{"model":"m2","usage":{"input_tokens":5,"output_tokens":0}}}"#,
            r#"{"type":"assistant","requestId":"a","message":{"model":"m2","usage":{"input_tokens":5,"output_tokens":7,"cache_read_input_tokens":1}}}"#,
            r#"{"type":"assistant","requestId":"","message":{"id":"b","model":"m1","usage":{"input_tokens":1}}}"#,
            r#"{"type":"assistant","message":{"model":"m9","usage":{"input_tokens":999}}}"#,
            r#"{"type":"assistant","message":{"id":"c","model":"<synthetic>","usage":{"input_tokens":999}}}"#,
            r#"{"type":"user","timestamp":"2026-01-01T01:00:00.000Z","message":{"content":"q"}}"#,
            r#"{"type":"assistant","requestId":"cut"#,
        ]);
        assert_eq!(
            (t.tokens.input, t.tokens.output, t.tokens.total()),
            (6.0, 7.0, 14.0)
        );
        assert_eq!(t.requests, 2);
        assert_eq!(t.models.into_iter().collect::<Vec<_>>(), ["m1", "m2"]);
        assert_eq!(t.duration_s, 3600);
    }

    #[test]
    fn the_last_title_wins_on_one_line() {
        let long = format!(
            r#"{{"type":"ai-title","aiTitle":"two\nlines {}"}}"#,
            "x".repeat(200)
        );
        let t = of(&[r#"{"type":"ai-title","aiTitle":"first"}"#, &long]);
        assert!(t.title.starts_with("two lines xxx"));
        assert_eq!(t.title.len(), 100);
        assert_eq!(of(&["{}"]).title, "");
    }

    #[test]
    fn a_clock_that_runs_back_is_no_time() {
        assert_eq!(span("2026-01-01T01:00:00Z", "2026-01-01T00:00:00Z"), 0);
        assert_eq!(span("", "2026-01-01T00:00:00Z"), 0);
    }
}
