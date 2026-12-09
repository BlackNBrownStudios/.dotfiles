//! The JSON the queue's logs hold, read and written without a dependency (CI builds offline).
//! `parse` takes one value, as jq's `fromjson` does; `stream` reads every value in a text, as
//! jq's `inputs` does; `quote` writes a string as `jq -c` would.

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Value>),
    Obj(Vec<(String, Value)>),
}

impl Value {
    /// The value of `key` in an object; `None` for a missing key or a non-object.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Obj(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// The items of an array, none for any other value (jq's `.[]?`).
    pub fn items(&self) -> &[Value] {
        match self {
            Value::Arr(a) => a,
            _ => &[],
        }
    }

    /// How jq's string interpolation shows it: a string raw, anything else as compact JSON.
    pub fn text(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            other => other.to_json(),
        }
    }

    pub fn to_json(&self) -> String {
        match self {
            Value::Null => "null".into(),
            Value::Bool(b) => b.to_string(),
            Value::Num(n) => num(*n),
            Value::Str(s) => quote(s),
            Value::Arr(a) => format!(
                "[{}]",
                a.iter().map(Value::to_json).collect::<Vec<_>>().join(",")
            ),
            Value::Obj(kv) => format!(
                "{{{}}}",
                kv.iter()
                    .map(|(k, v)| format!("{}:{}", quote(k), v.to_json()))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        }
    }
}

/// A number as jq prints it: whole numbers without a fraction.
pub fn num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e17 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// `s` as a JSON string literal.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// One JSON value filling all of `s` (whitespace around it aside); `None` when it is not one.
pub fn parse(s: &str) -> Option<Value> {
    let mut p = Parser {
        b: s.as_bytes(),
        i: 0,
        depth: 0,
    };
    let v = p.value()?;
    p.ws();
    (p.i == p.b.len()).then_some(v)
}

/// `text` (one JSON object) with its top-level `key` set to the JSON value `raw`, every other byte
/// kept, so a number jq would round or a layout a human chose survives. Each copy of a repeated key
/// is set; a missing key goes after the last member. `None` when `text` is not one object.
pub fn set_top_key(text: &str, key: &str, raw: &str) -> Option<String> {
    if !matches!(parse(text)?, Value::Obj(_)) {
        return None;
    }
    let mut p = Parser {
        b: text.as_bytes(),
        i: 0,
        depth: 0,
    };
    p.ws();
    p.eat("{");
    let (mut spans, mut last_end) = (Vec::new(), None);
    let close = loop {
        p.ws();
        if p.eat("}") {
            break p.i - 1;
        }
        let k = p.string()?;
        p.ws();
        p.eat(":");
        p.ws();
        let start = p.i;
        p.value()?;
        if k == key {
            spans.push((start, p.i));
        }
        last_end = Some(p.i);
        p.ws();
        p.eat(",");
    };
    let mut out = text.to_string();
    if spans.is_empty() {
        let member = format!("{}: {raw}", quote(key));
        match last_end {
            Some(end) => out.insert_str(end, &format!(", {member}")),
            None => out.insert_str(close, &member),
        }
    } else {
        for (start, end) in spans.into_iter().rev() {
            out.replace_range(start..end, raw);
        }
    }
    Some(out)
}

/// Every JSON value in `s`, one after another as jq's `inputs` reads them (any whitespace or none
/// between), each with the byte range of its text. The first text that is not a value yields
/// `Err(offset)` and ends the stream.
pub fn stream(s: &str) -> Stream<'_> {
    Stream {
        p: Parser {
            b: s.as_bytes(),
            i: 0,
            depth: 0,
        },
        done: false,
    }
}

pub struct Stream<'a> {
    p: Parser<'a>,
    done: bool,
}

impl Iterator for Stream<'_> {
    type Item = Result<(Value, std::ops::Range<usize>), usize>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        self.p.ws();
        if self.p.i == self.p.b.len() {
            self.done = true;
            return None;
        }
        let start = self.p.i;
        Some(match self.p.value() {
            Some(v) => Ok((v, start..self.p.i)),
            None => {
                self.done = true;
                Err(start)
            }
        })
    }
}

/// Arrays and objects nested deeper than this are no value: a corrupt line cannot recurse the stack away.
const MAX_DEPTH: usize = 512; // mechanism: a stack guard; the lines read here nest 3 deep

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
    depth: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.b.get(self.i).is_some_and(|c| c.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, lit: &str) -> bool {
        let ok = self.b[self.i..].starts_with(lit.as_bytes());
        if ok {
            self.i += lit.len();
        }
        ok
    }

    fn value(&mut self) -> Option<Value> {
        self.ws();
        match *self.b.get(self.i)? {
            b'{' | b'[' if self.depth == MAX_DEPTH => None,
            b'{' => self.nested(Self::object),
            b'[' => self.nested(Self::array),
            b'"' => self.string().map(Value::Str),
            b't' => self.eat("true").then_some(Value::Bool(true)),
            b'f' => self.eat("false").then_some(Value::Bool(false)),
            b'n' => self.eat("null").then_some(Value::Null),
            _ => self.number(),
        }
    }

    fn nested(&mut self, f: fn(&mut Self) -> Option<Value>) -> Option<Value> {
        self.depth += 1;
        let v = f(self);
        self.depth -= 1;
        v
    }

    fn object(&mut self) -> Option<Value> {
        self.i += 1;
        let mut kv = Vec::new();
        self.ws();
        if self.eat("}") {
            return Some(Value::Obj(kv));
        }
        loop {
            self.ws();
            let k = self.string()?;
            self.ws();
            if !self.eat(":") {
                return None;
            }
            kv.push((k, self.value()?));
            self.ws();
            if self.eat("}") {
                return Some(Value::Obj(kv));
            }
            if !self.eat(",") {
                return None;
            }
        }
    }

    fn array(&mut self) -> Option<Value> {
        self.i += 1;
        let mut a = Vec::new();
        self.ws();
        if self.eat("]") {
            return Some(Value::Arr(a));
        }
        loop {
            a.push(self.value()?);
            self.ws();
            if self.eat("]") {
                return Some(Value::Arr(a));
            }
            if !self.eat(",") {
                return None;
            }
        }
    }

    fn number(&mut self) -> Option<Value> {
        let start = self.i;
        while self
            .b
            .get(self.i)
            .is_some_and(|c| c.is_ascii_digit() || b"+-.eE".contains(c))
        {
            self.i += 1;
        }
        let text = std::str::from_utf8(&self.b[start..self.i]).ok()?;
        text.parse::<f64>().ok().map(Value::Num)
    }

    fn string(&mut self) -> Option<String> {
        if !self.eat("\"") {
            return None;
        }
        let mut out = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => self.escape(&mut out)?,
                c => out.push(c),
            }
        }
    }

    fn escape(&mut self, out: &mut Vec<u8>) -> Option<()> {
        let c = *self.b.get(self.i)?;
        self.i += 1;
        let ch = match c {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => self.unicode()?,
            _ => return None,
        };
        let mut buf = [0; 4];
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        Some(())
    }

    fn hex4(&mut self) -> Option<u32> {
        let h = std::str::from_utf8(self.b.get(self.i..self.i + 4)?).ok()?;
        self.i += 4;
        u32::from_str_radix(h, 16).ok()
    }

    /// `\uXXXX`, a surrogate pair joined; a lone surrogate reads as U+FFFD, as jq reads it.
    fn unicode(&mut self) -> Option<char> {
        let hi = self.hex4()?;
        if (0xD800..0xDC00).contains(&hi) && self.b[self.i..].starts_with(b"\\u") {
            let save = self.i;
            self.i += 2;
            let lo = self.hex4()?;
            if (0xDC00..0xE000).contains(&lo) {
                return char::from_u32(0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00));
            }
            self.i = save;
        }
        Some(char::from_u32(hi).unwrap_or('\u{fffd}'))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_what_jq_c_writes_and_writes_it_back() {
        for line in [
            r#"{"ts":"2026-12-07T21:00:05+00:00","wait":10,"locks":[".lock holds WRITE 4242"],"procs":[{"file":".lock","pid":4242,"cmd":"a \"b\"\tc"}]}"#,
            "[1,2.5,-3,true,false,null,\"\u{e9}\"]",
            "{}",
        ] {
            let v = parse(line).unwrap_or_else(|| panic!("{line}"));
            assert_eq!(parse(&v.to_json()), Some(v), "{line}");
        }
    }

    #[test]
    fn refuses_what_is_not_one_value() {
        for bad in ["", "{", "[1,]", r#"{"a" 1}"#, "1 2", r#""\q""#, "nul"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
        let deep = |n: usize| format!("{}{}", "[".repeat(n), "]".repeat(n));
        assert!(parse(&deep(MAX_DEPTH)).is_some());
        assert_eq!(parse(&deep(MAX_DEPTH + 1)), None);
        assert_eq!(parse(&"[".repeat(1_000_000)), None);
    }

    #[test]
    fn reads_escapes_and_surrogate_pairs() {
        assert_eq!(
            parse("\"\u{1f600} \\n\""),
            Some(Value::Str("\u{1f600} \n".into()))
        );
        assert_eq!(parse(r#""\ud83d""#), Some(Value::Str("\u{fffd}".into())));
        assert_eq!(quote("a\"\\\n\u{1}"), r#""a\"\\\n\u0001""#);
        assert_eq!(num(4242.0), "4242");
        assert_eq!(num(2.5), "2.5");
    }

    #[test]
    fn set_top_key_keeps_every_other_byte() {
        assert_eq!(
            set_top_key("{\"n\": 1.50, \"k\": false}\n", "k", "true").unwrap(),
            "{\"n\": 1.50, \"k\": true}\n"
        );
        assert_eq!(
            set_top_key(r#"{"n":1}"#, "k", "true").unwrap(),
            r#"{"n":1, "k": true}"#
        );
        assert_eq!(set_top_key("{ }", "k", "true").unwrap(), r#"{ "k": true}"#);
        assert_eq!(
            set_top_key(r#"{"k":1,"o":{"k":2},"k":3}"#, "k", "true").unwrap(),
            r#"{"k":true,"o":{"k":2},"k":true}"#,
            "every top-level copy, never a nested one"
        );
        for bad in ["[1]", "not json", "", "{\"a\":}"] {
            assert_eq!(set_top_key(bad, "k", "true"), None, "{bad:?}");
        }
    }

    #[test]
    fn stream_reads_values_as_jq_inputs_does_with_their_text() {
        let s = "{\"a\":1}\n\n [2, 3]{}\"x\" 4\n";
        let got: Vec<_> = stream(s).map(|r| r.map(|(_, r)| &s[r])).collect();
        assert_eq!(
            got,
            [
                Ok("{\"a\":1}"),
                Ok("[2, 3]"),
                Ok("{}"),
                Ok("\"x\""),
                Ok("4")
            ]
        );
        assert_eq!(stream(" \n").count(), 0);
        let bad: Vec<_> = stream("1\n{\"a\"\n2").collect();
        assert_eq!(
            bad.len(),
            2,
            "the stream ends at the first text that is no value"
        );
        assert_eq!(bad[1], Err(2));
    }

    #[test]
    fn text_is_jq_interpolation() {
        let v = parse(r#"{"s":"x","n":3,"a":[1]}"#).unwrap();
        let got: Vec<_> = ["s", "n", "a"]
            .iter()
            .map(|k| v.get(k).unwrap().text())
            .collect();
        assert_eq!(got, ["x", "3", "[1]"]);
        assert_eq!(v.get("missing"), None);
    }
}
