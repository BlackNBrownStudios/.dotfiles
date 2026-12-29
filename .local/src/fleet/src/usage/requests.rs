//! What a session's first request loaded, in chars per part (system prompt, tool schemas, CLAUDE.md
//! files, listings, prompt): `agent-usage session`'s `first_request`, so a launch's loaded text is
//! read back from what the session sent. A transcript records a request as an `api-request` line
//! naming a shape (`api-request-shape`: the system prompt and tools) and the messages it adds to its
//! base (`api-request-blob`), each by content hash and in any order.
//!
//! `burn` sums these same parts over every recorded request in its window.

use std::collections::{HashMap, HashSet};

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
pub struct Counts(Vec<(String, usize)>);

impl Counts {
    fn add(&mut self, part: &str, n: usize) {
        match self.0.iter_mut().find(|(p, _)| *p == part) {
            Some(slot) => slot.1 += n,
            None => self.0.push((part.to_string(), n)),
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
fn shape_parts(shape: &Value) -> (Counts, Counts) {
    let mut parts = Counts::default();
    let system = shape.at("system").items();
    parts.add(
        "system_prompt",
        system
            .iter()
            .map(|b| chars(b.at("text").as_str().unwrap_or("")))
            .sum(),
    );
    let mut tools = Counts::default();
    for t in shape.at("tools").items() {
        let name = t.at("name").as_str().unwrap_or("?");
        let part = match name.starts_with("mcp__") {
            true => "tools_mcp",
            false => "tools_builtin",
        };
        parts.add(part, dumped(t));
        match tools.0.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = dumped(t),
            None => tools.0.push((name.to_string(), dumped(t))),
        }
    }
    (parts, tools)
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
    shapes: HashMap<String, (Counts, Counts)>,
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
    pub fn parts(&self) -> Option<(Vec<(String, usize)>, usize)> {
        let (shape, tail) = self.request.as_ref()?;
        let (shape, tools) = self.shapes.get(shape)?;
        let mut parts = shape.clone();
        for blob in tail.iter().filter_map(|h| self.blobs.get(h)) {
            parts.merge(blob);
        }
        parts.0.retain(|(_, n)| *n > 0);
        parts.0.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        Some((parts.0, tools.0.len()))
    }

    /// [`First::parts`] as `{"parts": {part: chars}, "tools": n}`, null for none.
    pub fn json(&self) -> Value {
        let Some((parts, tools)) = self.parts() else {
            return Value::Null;
        };
        let parts = parts.iter().map(|(p, n)| (p.as_str(), json::count(*n)));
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
                ("instructions_other".into(), 6),
                ("global_claude_md".into(), 35),
                ("repo_claude_md".into(), 26),
                ("memory_md".into(), 36),
            ]
        );
    }

    #[test]
    fn a_line_marker_counts_only_at_a_line_start() {
        let mut parts = Counts::default();
        system_parts("say # Environment\nx", &mut parts);
        assert_eq!(parts.0, [("system_other".into(), 19)]);
    }
}

/// Counts across requests. Part samples omit zeroes; their median restores the missing requests.
#[derive(Debug, Default, Clone)]
pub struct Parts {
    n: usize,
    ctx: u64,
    parts: Vec<(String, Vec<usize>)>,
    tool_chars: Counts,
    tool_n: Counts,
}

impl Parts {
    pub fn add(&mut self, ctx: u64, parts: &Counts, tools: &Counts) {
        self.n += 1;
        self.ctx += ctx;
        for (key, n) in parts.0.iter().filter(|(_, n)| *n > 0) {
            match self.parts.iter_mut().find(|(k, _)| k == key) {
                Some((_, values)) => values.push(*n),
                None => self.parts.push((key.clone(), vec![*n])),
            }
        }
        self.tool_chars.merge(tools);
        for (key, _) in &tools.0 {
            self.tool_n.add(key, 1);
        }
    }

    fn chars(&self) -> usize {
        self.parts.iter().flat_map(|(_, values)| values).sum()
    }

    pub fn cpt(&self) -> Option<f64> {
        (self.ctx != 0).then(|| self.chars() as f64 / self.ctx as f64)
    }

    pub fn json(&self) -> Value {
        let counts = |c: &Counts| {
            Value::Obj(
                c.0.iter()
                    .map(|(k, n)| (k.clone(), json::count(*n)))
                    .collect(),
            )
        };
        Value::obj(vec![
            ("n", json::count(self.n)),
            ("ctx", Value::Num(self.ctx as f64)),
            (
                "parts",
                Value::Obj(
                    self.parts
                        .iter()
                        .map(|(k, values)| {
                            (
                                k.clone(),
                                Value::Arr(values.iter().map(|n| json::count(*n)).collect()),
                            )
                        })
                        .collect(),
                ),
            ),
            ("tool_chars", counts(&self.tool_chars)),
            ("tool_n", counts(&self.tool_n)),
        ])
    }

    pub fn from_json(value: &Value) -> Self {
        let counts = |v: &Value| match v {
            Value::Obj(rows) => Counts(
                rows.iter()
                    .map(|(k, n)| (k.clone(), n.f() as usize))
                    .collect(),
            ),
            _ => Counts::default(),
        };
        let parts = match value.at("parts") {
            Value::Obj(rows) => rows
                .iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.items().iter().map(|n| n.f() as usize).collect(),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        Self {
            n: value.at("n").f() as usize,
            ctx: value.at("ctx").f() as u64,
            parts,
            tool_chars: counts(value.at("tool_chars")),
            tool_n: counts(value.at("tool_n")),
        }
    }

    pub fn summary(&self, cpt: Option<f64>) -> Value {
        let cpt = cpt.filter(|v| *v != 0.0);
        let mut rows: Vec<_> = self.parts.iter().collect();
        rows.sort_by_key(|(k, v)| (std::cmp::Reverse(v.iter().sum::<usize>()), k.as_str()));
        let parts = rows
            .into_iter()
            .map(|(k, values)| (k.clone(), self.part_summary(values, cpt)))
            .collect();
        let mut out = Value::obj(vec![
            ("requests", json::count(self.n)),
            ("parts", Value::Obj(parts)),
        ]);
        if cpt.is_none() {
            out.put(
                "chars_per_token",
                self.cpt().map_or(Value::Null, |n| rounded(n, 2)),
            );
        }
        let mut tools = self.tool_chars.0.clone();
        tools.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        tools.truncate(12);
        let tool_n = |key: &str| {
            self.tool_n
                .0
                .iter()
                .find(|(k, _)| k == key)
                .map_or(0, |(_, n)| *n)
        };
        out.put(
            "tools_mean_chars",
            Value::Obj(
                tools
                    .iter()
                    .map(|(k, n)| {
                        (
                            k.clone(),
                            json::count(n.checked_div(tool_n(k)).unwrap_or(0)),
                        )
                    })
                    .collect(),
            ),
        );
        out.put(
            "tool_requests",
            Value::Obj(
                tools
                    .iter()
                    .map(|(k, _)| (k.clone(), json::count(tool_n(k))))
                    .collect(),
            ),
        );
        out
    }

    fn part_summary(&self, values: &[usize], cpt: Option<f64>) -> Value {
        let mut samples = values.to_vec();
        samples.resize(self.n.max(samples.len()), 0);
        samples.sort_unstable();
        let n = samples.len();
        let median = if n == 0 {
            0
        } else {
            (samples[(n - 1) / 2] + samples[n / 2]) / 2
        };
        let total: usize = values.iter().sum();
        let mut out = Value::obj(vec![
            ("median_chars", json::count(median)),
            (
                "mean_chars",
                json::count(total.checked_div(self.n).unwrap_or(0)),
            ),
            ("share", rounded(total as f64 / self.chars() as f64, 3)),
        ]);
        if let Some(cpt) = cpt {
            out.put(
                "context_share",
                if self.ctx == 0 {
                    Value::Null
                } else {
                    rounded(total as f64 / cpt / self.ctx as f64, 4)
                },
            );
        }
        out
    }
}

// Decimal formatting preserves Python's rounding of the binary float (2.675 -> 2.67),
// unlike multiplying first and rounding the now-exact 267.5.
pub(super) fn rounded(n: f64, digits: usize) -> Value {
    let n: f64 = format!("{n:.digits$}").parse().unwrap_or(n);
    if n.fract() == 0.0 {
        Value::Lit(n, format!("{n:.1}").into_boxed_str())
    } else {
        Value::Num(n)
    }
}

#[derive(Debug)]
struct Request {
    base: String,
    keep: usize,
    tail: Vec<String>,
    n: usize,
    parts: Counts,
    shape: String,
}

/// A transcript's requests; extending a base adds only its tail, truncation walks the chain.
#[derive(Debug, Default)]
pub struct Requests {
    shapes: HashMap<String, (Counts, Counts)>,
    blobs: HashMap<String, Counts>,
    requests: HashMap<String, Request>,
}

impl Requests {
    /// Start another transcript while retaining content-addressed shapes and blobs.
    pub fn reset(&mut self) {
        self.requests.clear();
    }

    pub fn read(&mut self, d: &Value) {
        let hash = |k: &str| d.at(k).as_str().filter(|h| !h.is_empty());
        match d.at("type").as_str() {
            Some("api-request-shape") => {
                if let Some(h) = hash("shapeHash") {
                    self.shapes
                        .entry(h.to_string())
                        .or_insert_with(|| shape_parts(d.at("shape")));
                }
            }
            Some("api-request-blob") => {
                if let Some(h) = hash("hash") {
                    self.blobs
                        .entry(h.to_string())
                        .or_insert_with(|| blob_parts(d.at("message")));
                }
            }
            Some("api-request") if hash("id").is_some() => self.request(d),
            _ => {}
        }
    }

    fn hashes<'a>(&'a self, mut reference: &'a str) -> Vec<String> {
        let mut chain = Vec::new();
        let mut visited = HashSet::new();
        while let Some(request) = self.requests.get(reference) {
            if !visited.insert(reference) {
                return Vec::new();
            }
            chain.push(request);
            reference = &request.base;
        }
        let mut hashes = Vec::new();
        for request in chain.into_iter().rev() {
            hashes.truncate(request.keep);
            hashes.extend(request.tail.iter().cloned());
        }
        hashes
    }

    fn request(&mut self, d: &Value) {
        let base = d.at("base").as_str().unwrap_or("");
        let parent = self.requests.get(base);
        if !base.is_empty() && parent.is_none() {
            return;
        }
        let keep = d.at("keep").f() as usize;
        let tail: Vec<_> = d.at("tail").items().iter().map(Value::text).collect();
        let n = parent.map_or(0, |p| p.n);
        let mut parts = if keep < n {
            let mut parts = Counts::default();
            for hash in self.hashes(base).iter().take(keep) {
                if let Some(blob) = self.blobs.get(hash) {
                    parts.merge(blob);
                }
            }
            parts
        } else {
            parent.map_or_else(Counts::default, |p| p.parts.clone())
        };
        for hash in &tail {
            if let Some(blob) = self.blobs.get(hash) {
                parts.merge(blob);
            }
        }
        let request = Request {
            base: base.to_string(),
            keep,
            n: keep.min(n) + tail.len(),
            tail,
            parts,
            shape: d.at("shapeHash").as_str().unwrap_or("").to_string(),
        };
        self.requests.insert(d.at("id").text(), request);
    }

    pub fn parts(&self, reference: &str) -> Option<(Counts, Counts)> {
        let request = self.requests.get(reference)?;
        let (shape, tools) = self.shapes.get(&request.shape)?;
        let mut parts = shape.clone();
        parts.merge(&request.parts);
        parts.0.retain(|(_, n)| *n > 0);
        Some((parts, tools.clone()))
    }
}

#[cfg(test)]
mod burn_tests {
    use super::*;

    #[test]
    fn a_request_chain_can_keep_extend_and_truncate() {
        let mut reqs = Requests::default();
        for line in [
            r#"{"type":"api-request-shape","shapeHash":"s","shape":{"system":[{"text":"system"}],"tools":[{"name":"Bash"}]}}"#,
            r#"{"type":"api-request-blob","hash":"a","message":{"role":"user","content":"aaa"}}"#,
            r#"{"type":"api-request-blob","hash":"b","message":{"role":"user","content":"bbbb"}}"#,
            r#"{"type":"api-request","id":"one","shapeHash":"s","tail":["a"]}"#,
            r#"{"type":"api-request","id":"two","shapeHash":"s","base":"one","keep":1,"tail":["b"]}"#,
            r#"{"type":"api-request","id":"three","shapeHash":"s","base":"two","keep":1,"tail":[]}"#,
            r#"{"type":"api-request","id":"resume","shapeHash":"s","base":"missing","tail":[]}"#,
        ] {
            reqs.read(&json::parse(line).unwrap());
        }
        let prompt = |id| {
            reqs.parts(id)
                .unwrap()
                .0
                 .0
                .iter()
                .find(|(k, _)| k == "prompt")
                .unwrap()
                .1
        };
        assert_eq!((prompt("one"), prompt("two"), prompt("three")), (3, 7, 3));
        assert!(reqs.parts("resume").is_none());
    }

    #[test]
    fn decimal_rounding_matches_python_at_binary_float_boundaries() {
        assert_eq!(rounded(2.675, 2).f(), 2.67);
        assert_eq!(rounded(2.685, 2).f(), 2.69);
        assert_eq!(rounded(0.125, 2).f(), 0.12);
        assert_eq!(rounded(1.0, 2).text(), "1.0");
    }

    #[test]
    fn a_repeated_request_id_cannot_cycle_the_truncation_walk() {
        let mut reqs = Requests::default();
        for line in [
            r#"{"type":"api-request","id":"one","tail":["a"]}"#,
            r#"{"type":"api-request","id":"one","base":"one","keep":1,"tail":["b"]}"#,
        ] {
            reqs.read(&json::parse(line).unwrap());
        }
        assert!(reqs.hashes("one").is_empty());
    }

    #[test]
    fn sparse_parts_median_and_tools_mean_use_their_own_denominators() {
        let mut parts = Parts::default();
        parts.add(
            100,
            &Counts(vec![("prompt".into(), 30)]),
            &Counts(vec![("Bash".into(), 60)]),
        );
        parts.add(100, &Counts::default(), &Counts::default());
        parts.add(100, &Counts::default(), &Counts::default());
        let out = parts.summary(None);
        assert_eq!(out.at("parts").at("prompt").at("median_chars").f(), 0.0);
        assert_eq!(out.at("parts").at("prompt").at("mean_chars").f(), 10.0);
        assert_eq!(out.at("tools_mean_chars").at("Bash").f(), 60.0);
        assert_eq!(Parts::from_json(&parts.json()).summary(None), out);
        assert_eq!(
            parts
                .summary(Some(0.1))
                .at("parts")
                .at("prompt")
                .at("context_share")
                .f(),
            1.0
        );
    }
}
