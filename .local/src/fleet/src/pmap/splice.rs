//! The registry write `add` makes. jq would pretty-print the whole file and reflow every
//! hand-compacted row, so only the new members are spliced into the original text, each after its
//! object's last member in the indent or one-line style that member uses; nothing is written
//! unless the result parses equal to the edit made on the parsed registry.

use fleet_base::json::{self, Value};

/// A member's value that should hold an object does not.
const NOT_OBJECT: &str = "the registry holds a non-object where an object was expected";

/// `text` with `trackers.<name>` (and first `paths.<dir>`, when `dir` is set) taken from `want`
/// spliced in; Err says why it cannot be.
pub(super) fn splice(
    text: &str,
    want: &Value,
    name: &str,
    dir: Option<&str>,
) -> Result<String, String> {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut text = text.to_string();
    for (outer, inner) in dir
        .map(|d| ("paths", d))
        .into_iter()
        .chain([("trackers", name)])
    {
        let top = text
            .find(|c: char| !c.is_whitespace())
            .ok_or_else(|| unreadable("no object"))?;
        let (mems, _) = json::members(&text, top).ok_or(NOT_OBJECT)?;
        let value = want.at(outer).at(inner).clone();
        text = match mems.iter().find(|m| m.key == outer) {
            None => insert(&text, top, outer, &Value::obj(vec![(inner, value)]), nl)?,
            Some(m) => insert(&text, m.value.start, inner, &value, nl)?,
        };
    }
    if json::parse(&text).as_ref() != Some(want) {
        return Err("the spliced registry does not match the jq result".into());
    }
    Ok(text)
}

fn unreadable(why: &str) -> String {
    format!("cannot read the registry layout ({why})")
}

/// `text` with member `key: value` added to the object whose `{` is at `open`.
fn insert(text: &str, open: usize, key: &str, value: &Value, nl: &str) -> Result<String, String> {
    if text.as_bytes().get(open) != Some(&b'{') {
        return Err(NOT_OBJECT.into());
    }
    let (mems, close) =
        json::members(text, open).ok_or_else(|| unreadable("an object does not parse"))?;
    if mems.iter().any(|m| m.key == key) {
        return Err(format!(
            "{key} is already a member; refusing a duplicate key"
        ));
    }
    let k = json::quote(key);
    let at = |pos: usize, s: &str| format!("{}{s}{}", &text[..pos], &text[pos..]);
    if let Some(last) = mems.last().filter(|_| !text[open..=close].contains('\n')) {
        let mut body = flat(value);
        if matches!(value, Value::Obj(kv) if !kv.is_empty())
            && text[last.value.start..].starts_with("{ ")
        {
            body = format!("{{ {} }}", &body[1..body.len() - 1]);
        }
        return Ok(at(last.value.end, &format!(", {k}: {body}")));
    }
    let outer = lead(text, open);
    let ind = match mems.last() {
        Some(m) => lead(text, m.at).to_string(),
        None if outer.starts_with('\t') => format!("{outer}\t"),
        None => format!("{outer}  "),
    };
    let step = if ind.starts_with('\t') { "\t" } else { "  " };
    let body = indented(value, step, 0).replace('\n', &format!("{nl}{ind}"));
    Ok(match mems.last() {
        Some(m) => at(m.value.end, &format!(",{nl}{ind}{k}: {body}")),
        None => format!(
            "{}{nl}{ind}{k}: {body}{nl}{outer}{}",
            &text[..=open],
            &text[close..]
        ),
    })
}

/// The spaces and tabs that start the line holding byte `pos`.
fn lead(text: &str, pos: usize) -> &str {
    let line = &text[text[..pos].rfind('\n').map_or(0, |i| i + 1)..pos];
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// `value` on one line, `", "` and `": "` between its parts.
fn flat(value: &Value) -> String {
    match value {
        Value::Obj(kv) => format!(
            "{{{}}}",
            kv.iter()
                .map(|(k, v)| format!("{}: {}", json::quote(k), flat(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Arr(a) => format!("[{}]", a.iter().map(flat).collect::<Vec<_>>().join(", ")),
        v => v.to_json(),
    }
}

/// `value` one member a line, each level indented by `step`; an empty object or array on one line.
fn indented(value: &Value, step: &str, depth: usize) -> String {
    let pad = |d: usize| step.repeat(d);
    let block = |open: &str, parts: Vec<String>, close: &str| {
        let sep = format!(",\n{}", pad(depth + 1));
        format!(
            "{open}\n{}{}\n{}{close}",
            pad(depth + 1),
            parts.join(&sep),
            pad(depth)
        )
    };
    match value {
        Value::Obj(kv) if !kv.is_empty() => block(
            "{",
            kv.iter()
                .map(|(k, v)| format!("{}: {}", json::quote(k), indented(v, step, depth + 1)))
                .collect(),
            "}",
        ),
        Value::Arr(a) if !a.is_empty() => block(
            "[",
            a.iter().map(|v| indented(v, step, depth + 1)).collect(),
            "]",
        ),
        v => flat(v),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want_of(text: &str, name: &str, entry: &str, dir: Option<&str>) -> Value {
        let mut want = json::parse(text).unwrap();
        let mut set = |outer: &str, inner: &str, v: Value| {
            let mut o = match want.at(outer) {
                Value::Null => Value::Obj(vec![]),
                o => o.clone(),
            };
            o.put(inner, v);
            want.put(outer, o);
        };
        if let Some(d) = dir {
            set("paths", d, Value::Str(name.into()));
        }
        set("trackers", name, json::parse(entry).unwrap());
        want
    }

    fn spliced(text: &str, name: &str, entry: &str, dir: Option<&str>) -> Result<String, String> {
        splice(text, &want_of(text, name, entry, dir), name, dir)
    }

    #[test]
    fn one_line_rows_stay_one_line_and_multi_line_objects_take_the_last_members_indent() {
        let text = "{\n  \"paths\": { \"/r\": \"mono\" },\n  \"trackers\": {\n    \"taken\": { \"type\": \"app\" }\n  }\n}\n";
        let out = spliced(text, "solo", r#"{"type":"infra"}"#, Some("/s")).unwrap();
        assert_eq!(
            out,
            "{\n  \"paths\": { \"/r\": \"mono\", \"/s\": \"solo\" },\n  \"trackers\": {\n    \"taken\": { \"type\": \"app\" },\n    \"solo\": {\n      \"type\": \"infra\"\n    }\n  }\n}\n"
        );
    }

    #[test]
    fn a_one_line_object_after_a_spaced_row_is_spaced_too() {
        let text = r#"{"trackers": { "a": { "type": "app" } }}"#;
        let out = spliced(text, "b", r#"{"type":"game","lab":"x"}"#, None).unwrap();
        assert_eq!(
            out,
            r#"{"trackers": { "a": { "type": "app" }, "b": { "type": "game", "lab": "x" } }}"#
        );
    }

    #[test]
    fn a_missing_object_and_empty_ones_open_up_in_the_files_indent() {
        let out = spliced("{\n  \"paths\": {}\n}\n", "e", r#"{"type":"app"}"#, None).unwrap();
        assert_eq!(
            out,
            "{\n  \"paths\": {},\n  \"trackers\": {\n    \"e\": {\n      \"type\": \"app\"\n    }\n  }\n}\n"
        );
        let text = "{\n  \"paths\": {},\n  \"trackers\": {   }\n}\n";
        let out = spliced(text, "s", r#"{"type":"app"}"#, Some("/s")).unwrap();
        assert_eq!(
            out,
            "{\n  \"paths\": {\n    \"/s\": \"s\"\n  },\n  \"trackers\": {\n    \"s\": {\n      \"type\": \"app\"\n    }\n  }\n}\n"
        );
    }

    #[test]
    fn tabs_and_crlf_are_kept() {
        let text = "{\r\n\t\"trackers\": {\r\n\t\t\"m\": { \"x\": 1 }\r\n\t}\r\n}\r\n";
        let out = spliced(text, "e", r#"{"type":"app"}"#, None).unwrap();
        assert_eq!(
            out,
            "{\r\n\t\"trackers\": {\r\n\t\t\"m\": { \"x\": 1 },\r\n\t\t\"e\": {\r\n\t\t\t\"type\": \"app\"\r\n\t\t}\r\n\t}\r\n}\r\n"
        );
    }

    #[test]
    fn a_non_object_or_a_duplicate_is_refused() {
        let text = r#"{"paths": null, "trackers": {}}"#;
        assert_eq!(
            spliced(text, "s", r#"{"type":"app"}"#, Some("/s")).unwrap_err(),
            NOT_OBJECT
        );
        let text = r#"{"trackers": {"s": "a string"}}"#;
        let want = json::parse(r#"{"trackers": {"s": {"type":"app"}}}"#).unwrap();
        assert!(splice(text, &want, "s", None)
            .unwrap_err()
            .contains("refusing a duplicate key"));
    }
}
