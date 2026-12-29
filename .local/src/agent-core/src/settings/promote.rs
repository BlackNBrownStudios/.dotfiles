//! The file edits `settings promote` makes: a standing override written in as its default, one line
//! of the file its readers read changed and every other byte left as it was. A layout with no one
//! line to change is refused, never rewritten whole (a JSON writer would reformat every line of
//! classes.json and the registry). Each edit is `op|arg|file` as the CLI plans it:
//!
//! - `line`, `line+`: the conf's `ARG=` line, in the quotes it had (`line+` appends one when none)
//! - `json`: the value at dot path ARG of a json conf (an array's element named by its `name`)
//! - `default`: the registry row's own `default`
//! - `conf`: the registry row's `default` swapped for `"conf": "ARG"`
//!
//! An error is the words after "cannot promote KEY in FILE: ".

use super::ops::set_path;
use super::{get_path, path_of};
use serde_json::Value;
use std::path::Path;

/// Make one promote edit of FILE (`ty` the key's registry `type`). FILE is left as it was on Err.
pub fn edit(
    file: &Path,
    op: &str,
    arg: &str,
    key: &str,
    val: &str,
    ty: &str,
) -> Result<(), String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("cannot read it: {e}"))?;
    let out = match op {
        "line" | "line+" => conf_line_edit(&text, arg, val, op == "line+")?,
        "json" | "default" | "conf" => {
            let doc: Value =
                serde_json::from_str(&text).map_err(|_| "it is not JSON".to_string())?;
            json_edit(&text, &doc, op, arg, key, val, ty)?
        }
        _ => return Err(format!("no promote edit '{op}'")),
    };
    let new = crate::files::with_suffix(file, ".new");
    std::fs::write(&new, out)
        .and_then(|()| std::fs::rename(&new, file))
        .map_err(|e| {
            let _ = std::fs::remove_file(&new);
            format!("cannot write it: {e}")
        })
}

/// The `json`, `default` and `conf` edits of a JSON file's TEXT (DOC its value).
fn json_edit(
    text: &str,
    doc: &Value,
    op: &str,
    arg: &str,
    key: &str,
    val: &str,
    ty: &str,
) -> Result<String, String> {
    let row = Anchor::Literal(format!("\"key\": \"{key}\""));
    match op {
        "json" => {
            let q = path_of(doc, arg).ok_or_else(|| format!("it has no value at .{arg}"))?;
            let old = get_path(doc, &q).filter(|v| !v.is_null());
            let old = old.ok_or_else(|| format!("it has no value at .{arg}"))?;
            let jv = json_value(val, ty, old)?;
            let last = arg.rsplit('.').next().unwrap_or(arg);
            // the line is the first to hold the field at or after the step before it: its element's
            // "name", its object's key
            let anchor = match arg.rsplit('.').nth(1) {
                None => Anchor::Literal(format!("\"{last}\":")),
                Some(prev) if q.len() >= 2 && q[q.len() - 2].is_number() => {
                    Anchor::NameIs(prev.to_string())
                }
                Some(prev) => Anchor::Literal(format!("\"{prev}\":")),
            };
            let mut want = doc.clone();
            set_path(&mut want, &q, jv.clone());
            line_edit(text, &anchor, last, &format!("\"{last}\": {jv}"), &want)
        }
        "default" => {
            let rows = doc.get("settings").and_then(Value::as_array);
            let at = rows.and_then(|r| r.iter().position(|s| s["key"] == key));
            let old = at
                .and_then(|i| rows?[i].get("default"))
                .unwrap_or(&Value::Null);
            let jv = json_value(val, ty, old)?;
            let mut want = doc.clone();
            if let Some(s) = at.and_then(|i| want["settings"].get_mut(i)) {
                s["default"] = jv.clone();
            }
            line_edit(text, &row, "default", &format!("\"default\": {jv}"), &want)
        }
        _ => {
            let mut want = doc.clone();
            if let Some(i) = want["settings"]
                .as_array()
                .and_then(|r| r.iter().position(|s| s["key"] == key))
            {
                if let Some(o) = want["settings"][i].as_object_mut() {
                    o.remove("default");
                    o.insert("conf".into(), Value::from(arg));
                }
            }
            let to = format!("\"conf\": {}", Value::from(arg));
            line_edit(text, &row, "default", &to, &want)
        }
    }
}

/// VALUE as JSON of the key's TYPE: a number or flag parsed, a list as an array when OLD (the JSON it
/// replaces) is one, else a string.
fn json_value(val: &str, ty: &str, old: &Value) -> Result<Value, String> {
    if matches!(ty, "int" | "float" | "bool") {
        serde_json::from_str(val).map_err(|_| format!("the value '{val}' is not a {ty}"))
    } else if old.is_array() {
        Ok(val.split(',').map(Value::from).collect())
    } else {
        Ok(Value::from(val))
    }
}

/// Where a JSON edit's line search starts: the first line holding the text, or holding
/// `"name": *"X"`.
enum Anchor {
    Literal(String),
    NameIs(String),
}

impl Anchor {
    fn on(&self, line: &str) -> bool {
        match self {
            Anchor::Literal(s) => line.contains(s.as_str()),
            Anchor::NameIs(n) => line.match_indices("\"name\":").any(|(i, m)| {
                line[i + m.len()..]
                    .trim_start_matches(' ')
                    .starts_with(&format!("\"{n}\""))
            }),
        }
    }

    fn words(&self) -> String {
        match self {
            Anchor::Literal(s) => s.clone(),
            Anchor::NameIs(n) => format!("\"name\": *\"{n}\""),
        }
    }
}

/// TEXT with the one `"FIELD": <value>` on the first line at or after ANCHOR's that holds the field
/// replaced by TO; the result must parse to WANT.
fn line_edit(
    text: &str,
    anchor: &Anchor,
    field: &str,
    to: &str,
    want: &Value,
) -> Result<String, String> {
    let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
    let i = lines.iter().position(|l| anchor.on(l));
    let i = i.ok_or_else(|| format!("no line of it matches {}", anchor.words()))?;
    let head = format!("\"{field}\":");
    let j = (i..lines.len()).find(|&j| lines[j].contains(&head));
    let j = j.ok_or_else(|| format!("no line from {} on holds \"{field}\"", i + 1))?;
    let m = values(&lines[j], &head);
    let [(a, b)] = m[..] else {
        return Err(format!(
            "its line {} has {} \"{field}\" values, not one",
            j + 1,
            m.len()
        ));
    };
    lines[j].replace_range(a..b, to);
    let out = lines.join("\n");
    match serde_json::from_str::<Value>(&out) {
        Ok(v) if v == *want => Ok(out),
        _ => Err("the one-line change does not make the JSON it should (its layout is not one entry a line)".into()),
    }
}

/// The spans of `HEAD *<value>` in LINE, left to right and not overlapping, where a value is a
/// string, true, false, null, a number or a flat array.
fn values(line: &str, head: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(k) = line[from..].find(head).map(|k| k + from) {
        let rest = &line[k + head.len()..];
        let v = rest.trim_start_matches(' ');
        match value_len(v) {
            Some(n) => {
                let end = k + head.len() + (rest.len() - v.len()) + n;
                out.push((k, end));
                from = end;
            }
            None => from = k + 1,
        }
    }
    out
}

/// The length of the JSON value V starts with, as the edit reads one.
fn value_len(v: &str) -> Option<usize> {
    let b = v.as_bytes();
    match *b.first()? {
        b'"' => {
            let mut i = 1;
            while i < b.len() {
                match b[i] {
                    b'\\' if i + 1 < b.len() => i += 2,
                    b'\\' => return None,
                    b'"' => return Some(i + 1),
                    _ => i += 1,
                }
            }
            None
        }
        b'[' => v.find(']').map(|n| n + 1),
        b'-' | b'0'..=b'9' => {
            let d = usize::from(b[0] == b'-');
            if !b.get(d)?.is_ascii_digit() {
                return None;
            }
            let n = b[d..]
                .iter()
                .take_while(|c| c.is_ascii_digit() || b"-+.eE".contains(c))
                .count();
            Some(d + n)
        }
        _ => ["true", "false", "null"]
            .iter()
            .find(|w| v.starts_with(*w))
            .map(|w| w.len()),
    }
}

/// TEXT with its first `NAME=` line set to VALUE in the quotes the line had (double quotes when it had
/// none and VALUE needs them), what follows the value (a comment) kept; with ADD, a `NAME=` line is
/// appended when there is none.
pub fn conf_line_edit(text: &str, name: &str, val: &str, add: bool) -> Result<String, String> {
    if val.chars().any(|c| "\"'$`\\".contains(c)) {
        return Err(format!(
            "the value '{val}' has a quote, $, ` or \\, which a sourced conf would read differently"
        ));
    }
    let bare = val
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "_.,:/+@%-".contains(c));
    let quote = |c: Option<char>| match c {
        Some(q @ ('"' | '\'')) => q.to_string(),
        _ if bare => String::new(),
        _ => "\"".into(),
    };
    let head = format!("{name}=");
    let mut done = false;
    let mut out = String::new();
    for line in text.lines() {
        match line.strip_prefix(&head) {
            Some(r) if !done => {
                let c = r.chars().next();
                let tail = match c {
                    Some(q @ ('"' | '\'')) => r[1..].find(q).map_or("", |e| &r[e + 2..]),
                    _ => r.find([' ', '\t']).map_or("", |e| &r[e..]),
                };
                let q = quote(c);
                out.push_str(&format!("{name}={q}{val}{q}{tail}\n"));
                done = true;
            }
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    if !done {
        if !add {
            return Err(format!("it has no {name}= line"));
        }
        let q = quote(None);
        out.push_str(&format!("{name}={q}{val}{q}\n"));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_conf_line_keeps_its_quotes_and_comment() {
        let t = "A=1\nPACE=\"3\" # why\nB='x y'\nC=old tail\n";
        assert_eq!(
            conf_line_edit(t, "PACE", "5", false).unwrap(),
            "A=1\nPACE=\"5\" # why\nB='x y'\nC=old tail\n"
        );
        assert_eq!(
            conf_line_edit(t, "B", "z", false).unwrap(),
            "A=1\nPACE=\"3\" # why\nB='z'\nC=old tail\n"
        );
        assert_eq!(
            conf_line_edit(t, "C", "a b", false).unwrap(),
            "A=1\nPACE=\"3\" # why\nB='x y'\nC=\"a b\" tail\n"
        );
        assert_eq!(
            conf_line_edit(t, "D", "on", true).unwrap(),
            format!("{t}D=on\n")
        );
        assert_eq!(
            conf_line_edit(t, "D", "on", false).unwrap_err(),
            "it has no D= line"
        );
        assert!(conf_line_edit(t, "A", "$x", false)
            .unwrap_err()
            .contains("a quote, $"));
    }

    #[test]
    fn a_json_value_changes_on_its_own_line() {
        let t = "{\n  \"classes\": [\n    {\"name\": \"a\", \"max\": 2},\n    {\"name\": \"b\",\n     \"max\": 3}\n  ],\n  \"top\": \"x\"\n}";
        let doc: Value = serde_json::from_str(t).unwrap();
        let out = json_edit(t, &doc, "json", "classes.b.max", "k", "4", "int").unwrap();
        assert_eq!(out, t.replace("\"max\": 3", "\"max\": 4"));
        let out = json_edit(t, &doc, "json", "top", "k", "y", "string").unwrap();
        assert_eq!(out, t.replace("\"top\": \"x\"", "\"top\": \"y\""));
        let e = json_edit(t, &doc, "json", "classes.c.max", "k", "4", "int").unwrap_err();
        assert_eq!(e, "it has no value at .classes.c.max");
    }

    #[test]
    fn a_registry_default_changes_or_becomes_its_conf() {
        let t = "{\"settings\": [\n  {\"key\": \"q.a\", \"default\": [\"x\"]},\n  {\"key\": \"q.b\", \"default\": 1}\n]}";
        let doc: Value = serde_json::from_str(t).unwrap();
        let out = json_edit(t, &doc, "default", "", "q.a", "x,y", "list").unwrap();
        assert!(
            out.contains("{\"key\": \"q.a\", \"default\": [\"x\",\"y\"]}"),
            "{out}"
        );
        let out = json_edit(t, &doc, "conf", "runner", "q.b", "2", "int").unwrap();
        assert!(
            out.contains("{\"key\": \"q.b\", \"conf\": \"runner\"}"),
            "{out}"
        );
    }

    #[test]
    fn two_values_on_a_line_are_refused() {
        let t = "{\"a\": {\"max\": 1, \"b\": {\"max\": 2}}}";
        let doc: Value = serde_json::from_str(t).unwrap();
        let e = json_edit(t, &doc, "json", "a.max", "k", "3", "int").unwrap_err();
        assert_eq!(e, "its line 1 has 2 \"max\" values, not one");
    }
}
