//! A chip's Pango tooltip as terminal text: <b> bold, <span color|foreground='#rrggbb'> truecolour,
//! <span alpha> dim, <tt> nothing (the terminal is monospace); a close restores the tags still
//! open. NO_COLOR strips every code.

pub fn ansi(s: &str) -> String {
    render(s, fleet_base::env_set("NO_COLOR").is_none())
}

pub(super) fn render(s: &str, colour: bool) -> String {
    let mut open: Vec<String> = Vec::new();
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some((close, tag, attr, len)) = tag_at(&rest[i..]) else {
            out.push('<');
            rest = &rest[i + 1..];
            continue;
        };
        rest = &rest[i + len..];
        if close {
            open.pop();
            if colour {
                out.push_str("\x1b[0m");
                out.extend(open.iter().map(String::as_str));
            }
            continue;
        }
        let e = match tag {
            "b" => "\x1b[1m".to_string(),
            "span" => span_code(attr),
            _ => String::new(),
        };
        if colour {
            out.push_str(&e);
        }
        open.push(e);
    }
    out.push_str(rest);
    [
        ("&lt;", "<"),
        ("&gt;", ">"),
        ("&quot;", "\""),
        ("&apos;", "'"),
        ("&#39;", "'"),
        ("&amp;", "&"),
    ]
    .iter()
    .fold(out, |acc, (from, to)| acc.replace(from, to))
}

/// `<(/?)(b|tt|span)\b([^>]*)>` at the start of `s`: (close, tag, attributes, length).
fn tag_at(s: &str) -> Option<(bool, &str, &str, usize)> {
    let body = &s[1..];
    let close = body.starts_with('/');
    let body = &body[usize::from(close)..];
    let tag = ["span", "tt", "b"].into_iter().find(|t| {
        body.starts_with(t)
            && !body[t.len()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })?;
    let end = body.find('>')?;
    let len = 1 + usize::from(close) + end + 1;
    Some((close, tag, &body[tag.len()..end], len))
}

/// A span's code: its colour (`color=` or `foreground=`, any quote, `#rrggbb`), else dim for alpha.
fn span_code(attr: &str) -> String {
    for i in 0..attr.len() {
        let Some(at) = attr.get(i..) else { continue };
        let Some(v) = ["color=", "foreground="]
            .iter()
            .find_map(|k| at.strip_prefix(k))
        else {
            continue;
        };
        let hex = v
            .get(1..)
            .and_then(|h| h.strip_prefix('#'))
            .and_then(|h| h.get(..6));
        if let Some(h) = hex.filter(|h| h.chars().all(|c| c.is_ascii_hexdigit())) {
            let n = |j: usize| u8::from_str_radix(&h[j..j + 2], 16).unwrap_or(0);
            return format!("\x1b[38;2;{};{};{}m", n(0), n(2), n(4));
        }
    }
    if attr.contains("alpha=") {
        "\x1b[2m".to_string()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_close_restores_the_tag_still_open_and_entities_decode() {
        assert_eq!(
            render("<b>a <span alpha='60%'>b</span> c</b> &lt;x&gt;", true),
            "\x1b[1ma \x1b[2mb\x1b[0m\x1b[1m c\x1b[0m <x>"
        );
        let plain = "<tt><b>a</b> <span color='#a6e34a'>b</span></tt>";
        assert_eq!(render(plain, false), "a b");
        assert_eq!(
            render("<b>Head</b> <span color='#ff0000'>red</span> &amp;", true),
            "\x1b[1mHead\x1b[0m \x1b[38;2;255;0;0mred\x1b[0m &"
        );
        // Negative control: a tag outside the three, and a word that only starts like one, stay.
        assert_eq!(render("<i>x</i> <bold>", true), "<i>x</i> <bold>");
    }
}
