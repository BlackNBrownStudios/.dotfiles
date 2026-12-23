//! What a session's first request loaded, in chars per part (system prompt, tool schemas, CLAUDE.md
//! files, listings, prompt): `agent-usage session`'s `first_request`, so a launch's loaded text is
//! read back from what the session sent. A transcript records a request as an `api-request` line
//! naming a shape (`api-request-shape`: the system prompt and tools) and the messages it adds to its
//! base (`api-request-blob`), each by content hash and in any order.
//!
//! `burn` sums the same parts over a window in `.local/lib/agent_usage_requests.py`; both are
//! checked against `tests/fixtures/burn`.

use std::collections::HashMap;

use fleet_base::json::{self, Value};

/// Where each part of a system-role message starts, and whether only at a line's start. Text
/// before the first marker is `system_other`.
const SYS_PARTS: [(&str, bool, &str); 6] = [
    ("preflight", false, "SessionStart hook additional context"),
    ("environment", true, "# Environment\n"),
    (
        "deferred_list",
        true,
        "The following deferred tools are now available",
    ),
    (
        "agent_listing",
        true,
        "Available agent types for the Agent tool",
    ),
    ("mcp_instructions", true, "# MCP Server Instructions"),
    (
        "skill_listing",
        true,
        "The following skills are available for use with the Skill tool",
    ),
];

/// Chars per part, in the order each part was first met.
#[derive(Debug, Default, Clone, PartialEq)]
struct Counts(Vec<(&'static str, usize)>);

impl Counts {
    fn add(&mut self, part: &'static str, n: usize) {
        match self.0.iter_mut().find(|(p, _)| *p == part) {
            Some(slot) => slot.1 += n,
            None => self.0.push((part, n)),
        }
    }

    fn merge(&mut self, other: &Counts) {
        for (p, n) in &other.0 {
            self.add(p, *n);
        }
    }
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

/// The length of a string as Python's `json.dumps` writes it (non-ASCII escaped), quotes included.
fn dumped_str(s: &str) -> usize {
    2 + s
        .chars()
        .map(|c| match c {
            '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
            ' '..='~' => 1,
            c => 6 * c.len_utf16(),
        })
        .sum::<usize>()
}

/// The length of a value as Python's `json.dumps` writes it (`, ` and `: ` between), so the parts
/// here and `burn`'s are one measure.
fn dumped(v: &Value) -> usize {
    let list = |n: usize, items: usize| 2 + items + 2 * n.saturating_sub(1);
    match v {
        Value::Str(s) => dumped_str(s),
        Value::Arr(a) => list(a.len(), a.iter().map(dumped).sum()),
        Value::Obj(kv) => list(
            kv.len(),
            kv.iter().map(|(k, v)| dumped_str(k) + 2 + dumped(v)).sum(),
        ),
        v => v.to_json().len(),
    }
}

/// The parts and the number of distinct tools of a request shape.
fn shape_parts(shape: &Value) -> (Counts, usize) {
    let mut parts = Counts::default();
    let system = shape.at("system").items();
    parts.add(
        "system_prompt",
        system
            .iter()
            .map(|b| chars(b.at("text").as_str().unwrap_or("")))
            .sum(),
    );
    let mut names = Vec::new();
    for t in shape.at("tools").items() {
        let name = t.at("name").as_str().unwrap_or("?");
        let part = match name.starts_with("mcp__") {
            true => "tools_mcp",
            false => "tools_builtin",
        };
        parts.add(part, dumped(t));
        if !names.contains(&name) {
            names.push(name);
        }
    }
    (parts, names.len())
}

/// The first place `mark` starts in `text`, only at a line's start when `at_line`.
fn find_mark(text: &str, mark: &str, at_line: bool) -> Option<usize> {
    text.match_indices(mark)
        .map(|(i, _)| i)
        .find(|&i| !at_line || i == 0 || text.as_bytes()[i - 1] == b'\n')
}

/// A system-role message's listings.
fn system_parts(text: &str, parts: &mut Counts) {
    let mut marks: Vec<(usize, &'static str)> = SYS_PARTS
        .iter()
        .filter_map(|(part, at_line, mark)| Some((find_mark(text, mark, *at_line)?, *part)))
        .collect();
    marks.sort_unstable();
    let ends = marks.iter().skip(1).map(|m| m.0).chain([text.len()]);
    parts.add(
        "system_other",
        chars(&text[..marks.first().map_or(text.len(), |m| m.0)]),
    );
    for (&(at, part), end) in marks.iter().zip(ends) {
        parts.add(part, chars(&text[at..end]));
    }
}

const FILE_MARK: &str = "Contents of /";

/// The instruction files a first block lists, one `Contents of <path>` section each.
fn file_parts(text: &str, parts: &mut Counts) {
    let starts: Vec<usize> = text.match_indices(FILE_MARK).map(|(i, _)| i).collect();
    parts.add("instructions_other", chars(&text[..starts[0]]));
    let ends = starts.iter().skip(1).copied().chain([text.len()]);
    for (&at, end) in starts.iter().zip(ends) {
        let section = &text[at..end];
        let path = &section[FILE_MARK.len() - 1..];
        let path = path.split(char::is_whitespace).next().unwrap_or("");
        let dir = path.trim_end_matches(|c| c != '/').trim_end_matches('/');
        let part = if path.ends_with("MEMORY.md") {
            "memory_md"
        } else if dir.rsplit('/').next().unwrap_or("").starts_with(".claude") {
            "global_claude_md"
        } else {
            "repo_claude_md"
        };
        parts.add(part, chars(section));
    }
}

/// The parts of one recorded message.
fn blob_parts(m: &Value) -> Counts {
    let mut parts = Counts::default();
    let text_block = |s: &str| {
        Value::obj(vec![
            ("type", Value::Str("text".into())),
            ("text", Value::Str(s.into())),
        ])
    };
    let content = match m.at("content") {
        Value::Str(s) if !s.is_empty() => vec![text_block(s)],
        c => c
            .items()
            .iter()
            .map(|b| match b {
                Value::Str(s) => text_block(s),
                Value::Obj(_) => b.clone(),
                _ => Value::Obj(Vec::new()),
            })
            .collect(),
    };
    let role = m.at("role").as_str().unwrap_or("");
    for (i, b) in content.iter().enumerate() {
        let text = b.at("text").as_str().unwrap_or("");
        if role == "system" {
            system_parts(text, &mut parts);
        } else if i == 0 && text.contains(FILE_MARK) {
            file_parts(text, &mut parts);
        } else if role == "user" && b.at("type").as_str() == Some("text") {
            parts.add("prompt", chars(text));
        } else {
            parts.add("conversation", dumped(b));
        }
    }
    parts
}

/// The first request a transcript records, worked out line by line.
#[derive(Debug, Default)]
pub struct First {
    shapes: HashMap<String, (Counts, usize)>,
    blobs: HashMap<String, Counts>,
    /// The request: its shape's hash and the hashes of its messages.
    request: Option<(String, Vec<String>)>,
}

impl First {
    /// Whether the request and all it names have been read, so no later line can change it.
    pub fn known(&self) -> bool {
        self.request.as_ref().is_some_and(|(shape, tail)| {
            self.shapes.contains_key(shape) && tail.iter().all(|h| self.blobs.contains_key(h))
        })
    }

    /// One transcript record; any other than a request's is nothing.
    pub fn read(&mut self, d: &Value) {
        let hash = |k: &str| d.at(k).as_str().filter(|h| !h.is_empty()).map(String::from);
        match d.at("type").as_str() {
            Some("api-request-shape") => {
                if let Some(h) = hash("shapeHash") {
                    self.shapes
                        .entry(h)
                        .or_insert_with(|| shape_parts(d.at("shape")));
                }
            }
            Some("api-request-blob") => {
                if let Some(h) = hash("hash") {
                    self.blobs
                        .entry(h)
                        .or_insert_with(|| blob_parts(d.at("message")));
                }
            }
            // One built on a base is not the first: a resume's base is in the file before, so its
            // parts are unknown.
            Some("api-request")
                if self.request.is_none() && hash("id").is_some() && hash("base").is_none() =>
            {
                let tail = d.at("tail").items();
                self.request = Some((
                    hash("shapeHash").unwrap_or_default(),
                    tail.iter().map(Value::text).collect(),
                ));
            }
            _ => {}
        }
    }

    /// The chars of each part, the largest first, and the number of tools; `None` when the
    /// transcript recorded no request or not its shape.
    pub fn parts(&self) -> Option<(Vec<(&'static str, usize)>, usize)> {
        let (shape, tail) = self.request.as_ref()?;
        let (shape, tools) = self.shapes.get(shape)?;
        let mut parts = shape.clone();
        for blob in tail.iter().filter_map(|h| self.blobs.get(h)) {
            parts.merge(blob);
        }
        parts.0.retain(|(_, n)| *n > 0);
        parts.0.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        Some((parts.0, *tools))
    }

    /// [`First::parts`] as `{"parts": {part: chars}, "tools": n}`, null for none.
    pub fn json(&self) -> Value {
        let Some((parts, tools)) = self.parts() else {
            return Value::Null;
        };
        let parts = parts.into_iter().map(|(p, n)| (p, json::count(n)));
        Value::obj(vec![
            ("parts", Value::obj(parts.collect())),
            ("tools", json::count(tools)),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(lines: &[&str]) -> First {
        let mut f = First::default();
        for l in lines {
            f.read(&json::parse(l).unwrap());
        }
        f
    }

    const SHAPE: &str = r#"{"type":"api-request-shape","shapeHash":"s","shape":{"system":[{"text":"abc"},{"text":"de"}],"tools":[{"name":"Bash"},{"name":"mcp__x"},{"name":"mcp__x"}]}}"#;

    #[test]
    fn dumped_is_the_length_python_writes() {
        // len(json.dumps(...)) of each, from Python 3.
        for (text, want) in [
            (r#"{"a":[1,2,{"b":null}],"c":"d"}"#, 36),
            (r#""a\"\\\n\u0001\u007f""#, 21),
            (r#""\u00e9\ud83d\ude00""#, 20),
            ("[]", 2),
            ("{}", 2),
            ("[true,-1.5]", 12),
        ] {
            assert_eq!(dumped(&json::parse(text).unwrap()), want, "{text}");
        }
    }

    #[test]
    fn the_first_request_is_its_shape_and_its_messages_in_any_line_order() {
        let f = read(&[
            r#"{"type":"api-request","id":"r1","tail":["b1","b2"],"shapeHash":"s"}"#,
            r#"{"type":"api-request","id":"r2","tail":["b3"],"shapeHash":"s"}"#,
            r#"{"type":"api-request-blob","hash":"b1","message":{"role":"system","content":"xx\n# Environment\nabc"}}"#,
            SHAPE,
            r#"{"type":"api-request-blob","hash":"b2","message":{"role":"user","content":[{"type":"text","text":"hey"}]}}"#,
        ]);
        assert!(f.known());
        assert_eq!(
            f.json().to_json(),
            r#"{"parts":{"tools_mcp":36,"environment":17,"tools_builtin":16,"system_prompt":5,"system_other":3,"prompt":3},"tools":2}"#
        );
    }

    #[test]
    fn a_request_on_a_base_is_not_the_first_and_no_shape_is_null() {
        let on_base = r#"{"type":"api-request","id":"r2","base":"r1","tail":[],"shapeHash":"s"}"#;
        assert_eq!(read(&[SHAPE, on_base]).json(), Value::Null);
        let alone = r#"{"type":"api-request","id":"r3","tail":[],"shapeHash":"s"}"#;
        assert_eq!(read(&[alone]).json(), Value::Null);
        assert_ne!(read(&[SHAPE, on_base, alone]).json(), Value::Null);
    }

    #[test]
    fn a_first_block_splits_into_its_instruction_files() {
        let text = "intro Contents of /h/.claude/CLAUDE.md: aContents of /r/CLAUDE.md bContents of /h/.claude/m/MEMORY.md c";
        let m = Value::obj(vec![
            ("role", Value::Str("user".into())),
            ("content", Value::Str(text.into())),
        ]);
        assert_eq!(
            blob_parts(&m).0,
            [
                ("instructions_other", 6),
                ("global_claude_md", 35),
                ("repo_claude_md", 26),
                ("memory_md", 36),
            ]
        );
    }

    #[test]
    fn a_line_marker_counts_only_at_a_line_start() {
        let mut parts = Counts::default();
        system_parts("say # Environment\nx", &mut parts);
        assert_eq!(parts.0, [("system_other", 19)]);
    }
}
