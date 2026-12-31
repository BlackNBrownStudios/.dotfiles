//! The draft's text: its note lines, what `list` and the JSON show of them, and the brief an agent
//! reads. Pure, so the file formats `agent-request` writes and nvim and hunk read are pinned here.

use fleet_base::json::{self, Value};

/// The most source lines quoted under one note; a long selection is cut, not pasted whole.
const QUOTE_MAX: u64 = 8; // limit(size): bounds the quote under a note; no work waits on it
const ID_OPEN: &str = " <!-- id:";

/// One `- <file>:<line>[-<end>]: <text>[ <!-- id:<id> -->]` line. A path holds no colon.
pub struct Note<'a> {
    pub file: &'a str,
    pub line: &'a str,
    pub end: Option<&'a str>,
    pub text: &'a str,
    pub id: Option<&'a str>,
}

fn digits(s: &str) -> (&str, &str) {
    s.split_at(s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len()))
}

/// `text` without its trailing ` <!-- id:X -->` (X has no space), and X.
fn split_id(text: &str) -> (&str, Option<&str>) {
    let tail = text
        .strip_suffix(" -->")
        .and_then(|t| t.rfind(ID_OPEN).map(|i| (&t[..i], &t[i + ID_OPEN.len()..])));
    match tail {
        Some((head, id)) if !id.is_empty() && !id.contains(' ') => (head, Some(id)),
        _ => (text, None),
    }
}

pub fn parse(l: &str) -> Option<Note<'_>> {
    let (file, rest) = l.strip_prefix("- ")?.split_once(':')?;
    let (line, rest) = digits(rest);
    let (end, rest) = match rest.strip_prefix('-').map(digits) {
        Some((e, r)) if !e.is_empty() => (Some(e), r),
        _ => (None, rest),
    };
    let text = rest.strip_prefix(": ")?;
    let (text, id) = split_id(text);
    (!file.is_empty() && !line.is_empty()).then_some(Note {
        file,
        line,
        end,
        text,
        id,
    })
}

pub fn count(draft: &str) -> usize {
    draft.lines().filter(|l| parse(l).is_some()).count()
}

/// The note line, then up to QUOTE_MAX of the source lines it points at, each as `    > <line>`.
pub fn entry(
    rel: &str,
    line: &str,
    end: Option<&str>,
    text: &str,
    id: Option<&str>,
    src: Option<&str>,
) -> String {
    let mut s = format!(
        "- {rel}:{line}{}: {text}{}\n",
        end.map_or(String::new(), |e| format!("-{e}")),
        id.map_or(String::new(), |i| format!("{ID_OPEN}{i} -->"))
    );
    let (from, to) = (
        line.parse::<u64>().unwrap_or(0),
        end.unwrap_or(line).parse::<u64>().unwrap_or(0),
    );
    let last = if to.saturating_sub(from) < QUOTE_MAX {
        to
    } else {
        from + QUOTE_MAX - 1
    };
    let body = src
        .unwrap_or("")
        .strip_suffix('\n')
        .unwrap_or(src.unwrap_or(""));
    if from > 0 && !body.is_empty() {
        for l in body
            .split('\n')
            .skip(from as usize - 1)
            .take((last - from + 1) as usize)
        {
            s += &format!("    > {l}\n");
        }
    }
    s
}

/// `<root>/<file>:<line>: <text>` per note.
pub fn list_text(root: &str, draft: &str) -> String {
    draft
        .lines()
        .filter_map(parse)
        .map(|n| format!("{root}/{}:{}: {}\n", n.file, n.line, n.text))
        .collect()
}

pub fn list_json(root: &str, draft: &str) -> String {
    let num = |s: &str| Value::Num(s.parse().unwrap_or(0.0));
    let rows = draft.lines().filter_map(parse).map(|n| {
        Value::obj(vec![
            ("file", Value::Str(format!("{root}/{}", n.file))),
            ("rel", Value::Str(n.file.into())),
            ("line", num(n.line)),
            ("end", n.end.map_or(Value::Null, num)),
            ("text", Value::Str(n.text.into())),
            ("id", n.id.map_or(Value::Null, json::text)),
        ])
    });
    Value::Arr(rows.collect()).to_json()
}

/// The request as the agent reads it: a header, then the draft without its title or ids.
pub fn brief(root: &str, branch: &str, sha: &str, draft: &str) -> String {
    let mut s = format!("Notes from a pass over {root} (branch {branch} at {sha}). Each is file:line (relative to that root), then the lines it points at. Make the change each note asks for.\n\n");
    let body = draft
        .lines()
        .filter(|l| !l.starts_with("# Request: "))
        .skip_while(|l| l.is_empty());
    for l in body {
        s += split_id(l).0;
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAFT: &str = "# Request: /r\n\n- a/b.rs:2-3: raise spawn: to 5\n    > x\n- c.md:7: max <!-- id:hunk:n1 -->\n    > y\n";

    #[test]
    fn a_note_line_parses_with_range_and_id() {
        let n = parse("- a/b.rs:2-3: raise spawn: to 5").unwrap();
        assert_eq!(
            (n.file, n.line, n.end, n.text, n.id),
            ("a/b.rs", "2", Some("3"), "raise spawn: to 5", None)
        );
        let n = parse("- c.md:7: max <!-- id:hunk:n1 -->").unwrap();
        assert_eq!((n.end, n.text, n.id), (None, "max", Some("hunk:n1")));
        assert!(parse("    > - a:1: quoted").is_none());
        assert!(parse("- a:x: no number").is_none());
        assert_eq!(count(DRAFT), 2);
    }

    #[test]
    fn list_is_quickfix_text_and_jq_shaped_json() {
        assert_eq!(
            list_text("/r", DRAFT),
            "/r/a/b.rs:2: raise spawn: to 5\n/r/c.md:7: max\n"
        );
        assert_eq!(list_json("/r", ""), "[]");
        assert_eq!(
            list_json("/r", DRAFT),
            r#"[{"file":"/r/a/b.rs","rel":"a/b.rs","line":2,"end":3,"text":"raise spawn: to 5","id":null},{"file":"/r/c.md","rel":"c.md","line":7,"end":null,"text":"max","id":"hunk:n1"}]"#
        );
    }

    #[test]
    fn an_entry_quotes_its_lines_and_cuts_a_long_selection() {
        let src: String = (1..=20).map(|i| format!("l{i}\n")).collect();
        assert_eq!(
            entry("f", "2", Some("3"), "t", Some("i:1"), Some(&src)),
            "- f:2-3: t <!-- id:i:1 -->\n    > l2\n    > l3\n"
        );
        let long = entry("f", "1", Some("20"), "t", None, Some(&src));
        assert_eq!(long.lines().count(), 1 + QUOTE_MAX as usize);
        assert!(long.ends_with("    > l8\n"));
        assert_eq!(entry("f", "30", None, "t", None, Some(&src)), "- f:30: t\n");
        assert_eq!(entry("f", "1", None, "t", None, None), "- f:1: t\n");
    }

    #[test]
    fn the_brief_drops_the_title_and_ids() {
        let b = brief("/r", "main", "abc", DRAFT);
        assert!(b.starts_with("Notes from a pass over /r (branch main at abc)."));
        assert!(
            b.ends_with("\n\n- a/b.rs:2-3: raise spawn: to 5\n    > x\n- c.md:7: max\n    > y\n")
        );
    }
}
