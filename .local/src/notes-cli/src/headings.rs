//! The headings of a markdown page, outside its code fences: what `find` splits a page by and
//! `knowledge show` lists.

/// One markdown heading: its level, text, 0-based line and byte offset.
pub(crate) struct Heading {
    pub level: usize,
    pub text: String,
    pub line: usize,
    pub at: usize,
}

/// The code fence a line opens: its marker and run length. A backtick line with more backticks
/// after the run is inline code, not a fence.
fn fence_open(line: &str) -> Option<(char, usize)> {
    let c = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run = line.chars().take_while(|x| *x == c).count();
    (run >= 3 && !(c == '`' && line[run..].contains('`'))).then_some((c, run))
}

/// Whether `line` closes the fence `(c, run)` opened: the same marker, as long or longer, alone.
fn fence_closes(line: &str, (c, run): (char, usize)) -> bool {
    let rest = line.trim_end().trim_start_matches(c);
    rest.is_empty() && line.trim_end().len() >= run
}

/// The headings of a page at or after byte `body_at`, outside code fences.
pub(crate) fn headings(content: &str, body_at: usize) -> Vec<Heading> {
    let mut out = Vec::new();
    let (mut at, mut fence) = (0usize, None);
    for (i, line) in content.split_inclusive('\n').enumerate() {
        let t = line.trim_start();
        if let Some(open) = fence {
            fence = Some(open).filter(|o| !fence_closes(t, *o));
        } else if let Some(open) = fence_open(t) {
            fence = Some(open);
        } else if at >= body_at {
            let level = line.bytes().take_while(|b| *b == b'#').count();
            if (1..=6).contains(&level) && line[level..].starts_with(' ') {
                out.push(Heading {
                    level,
                    text: line[level..].trim().to_string(),
                    line: i,
                    at,
                });
            }
        }
        at += line.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fence_ends_at_its_own_marker_and_inline_code_opens_none() {
        let names = |s: &str| {
            headings(s, 0)
                .into_iter()
                .map(|h| h.text)
                .collect::<Vec<_>>()
        };
        assert_eq!(names("```cmd``` runs it\n## A\n"), ["A"]);
        assert_eq!(names("````md\n```\n## in\n```\n````\n## A\n"), ["A"]);
        assert_eq!(names("~~~\n```\n## in\n~~~\n## A\n"), ["A"]);
        assert_eq!(names("```sh\n# in\n```\n## A\n"), ["A"]);
    }
}
