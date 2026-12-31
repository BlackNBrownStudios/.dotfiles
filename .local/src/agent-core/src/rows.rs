//! A board row's text as every tool reads it: the tag walker, the row's owner and the epic test,
//! each defined once. notes-cli writes rows with them and reads its sheets through them; fleet
//! reads a row's owner here and an epic from the board feed's `type` here, so the writer and its
//! readers never disagree about who does a row or what is an epic (plan
//! we-have-seriuos-isesu-woolly-ripple P9, ar-12399).

/// The namespace of the row's owner tag, `#owner/human` or `#owner/agent`: who does the row
/// (plan ar-7683).
pub const OWNER: &str = "owner/";

/// The row type of an epic, as the board feed's `type` carries it and a row's text opens with
/// it: `epic(<area>): <outcome>`.
pub const EPIC: &str = "epic";

/// Whether a row of type `ty` (notes-cli's `row_type_area`, the board feed's `type`) is an epic.
/// The type is read from a well-formed `type(area): ` prefix only, so a bare `epic:` row has no
/// type and is no epic to any reader: a PR may close it like any other row.
pub fn is_epic(ty: Option<&str>) -> bool {
    ty == Some(EPIC)
}

/// The values of a row's `#owner/` tags, lower-cased, in order. Only the text before its first
/// `<!--` counts: a tag inside a proof stamp is record, not routing.
pub fn owner_words(line: &str) -> Vec<String> {
    let head = line.find("<!--").map_or(line, |i| &line[..i]);
    let mut out = Vec::new();
    for_each_tag(head, |_, tag_start, _, end| {
        let tag = head[tag_start..end].to_lowercase();
        if let Some(w) = tag.strip_prefix(OWNER) {
            out.push(w.to_string());
        }
    });
    out
}

/// The owner a row's first `#owner/` tag names, `human` or `agent` in any case; None when it has
/// none or its value is no lane (`notes doctor --projects` lists that one).
pub fn owner_of(line: &str) -> Option<&'static str> {
    match owner_words(line).first().map(String::as_str) {
        Some("human") => Some("human"),
        Some("agent") => Some("agent"),
        _ => None,
    }
}

/// Who does a row: its `#owner/` tag, else `sheet`, the owner of a row with none where it sits
/// (the human on a project's sheet, the lane of a board walk).
pub fn owner<'a>(line: &str, sheet: &'a str) -> &'a str {
    owner_of(line).unwrap_or(sheet)
}

/// Scan one tag body, starting at `tag_start`: the byte just past the `#`.
///
/// Returns `(scan_end, text_end)`. `scan_end` is where the caller's scanner resumes;
/// `text_end` is where the tag TEXT ends once trailing separators are dropped, so
/// `#wedding/` and `#wedding-` both name `wedding`.
///
/// THE one definition of the tag charset, called by both notes-cli's `find_hashtags` and
/// `split_priority`. Widening it in one and not the other would make `notes tags` and the
/// priority lanes disagree about where a tag ends, silently.
///
/// `.` is in the body set so a release tag can name a version verbatim (`#v0.12.1`): one
/// spelling of one id, the same string that runs from `Version:` to
/// `versions/v0.12.1.md` and the git tag. It is in the trailing-trim set too,
/// so a sentence-final `#urgent.` still names `urgent`.
fn tag_span(bytes: &[u8], tag_start: usize) -> (usize, usize) {
    let mut k = tag_start;
    while k < bytes.len()
        && (bytes[k].is_ascii_alphanumeric() || matches!(bytes[k], b'_' | b'-' | b'/' | b'.'))
    {
        k += 1;
    }
    let mut end = k;
    while end > tag_start && matches!(bytes[end - 1], b'/' | b'-' | b'.') {
        end -= 1;
    }
    (k, end)
}

/// Where tag scanning starts: past a leading `##`-style markdown heading marker, so the
/// heading's own `#`s are not read as a tag. `0` when the line has no heading marker.
pub fn scan_start(line: &str) -> usize {
    let bytes = line.as_bytes();
    let indent_end = line.len() - line.trim_start().len();
    let mut j = indent_end;
    while j < bytes.len() && bytes[j] == b'#' {
        j += 1;
    }
    if j > indent_end && bytes.get(j) == Some(&b' ') {
        j + 1
    } else {
        0
    }
}

/// Walk every inline hashtag on `line`, calling `f(hash_at, tag_start, scan_end, text_end)`.
///
/// THE one tag walker, so the glue rule and the code-span rule have a single definition. Notes-cli's
/// readers need it (`find_hashtags`, `split_priority`, `split_version`), and so does [`owner_words`], and a rule applied to two
/// of them would put the third quietly out of step.
///
/// A backtick opens a code span only when another one closes it later on the line; an unpaired
/// one is a literal character. Read as an open span, it hid every tag after it: ar-3263's title
/// had one, so its `#urgent` and `#low` went past the one-priority writer and the doctor.
/// Backticks pair left to right, as in CommonMark, so with an odd count the last one is the
/// literal.
pub fn for_each_tag(line: &str, mut f: impl FnMut(usize, usize, usize, usize)) {
    let bytes = line.as_bytes();
    let start = scan_start(line);
    let mut in_code = false;
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            if in_code || bytes[i + 1..].contains(&b'`') {
                in_code = !in_code;
            }
            i += 1;
            continue;
        }
        if bytes[i] == b'#' && !in_code {
            let prev = if i > 0 { Some(bytes[i - 1]) } else { None };
            let glued = matches!(prev, Some(p)
                if p.is_ascii_alphanumeric() || matches!(p, b'_' | b'/' | b'.' | b'[' | b'#'));
            let tag_start = i + 1;
            if !glued
                && bytes
                    .get(tag_start)
                    .is_some_and(|c| c.is_ascii_alphabetic())
            {
                let (k, end) = tag_span(bytes, tag_start);
                f(i, tag_start, k, end);
                i = k;
                continue;
            }
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_owner_tag_before_any_comment_names_the_owner_in_any_case() {
        assert_eq!(owner("- [ ] a #Owner/Human", "agent"), "human");
        assert_eq!(owner("- [ ] a #owner/agent #owner/human", "human"), "agent");
        assert_eq!(owner("- [ ] a #owner/bob", "agent"), "agent");
        assert_eq!(owner_of("- [ ] a #owner/bob #owner/agent"), None);
        assert_eq!(owner("- [ ] a <!-- #owner/human -->", "agent"), "agent");
        assert_eq!(owner("- [ ] a", "human"), "human");
    }

    #[test]
    fn an_owner_tag_in_a_code_span_or_glued_to_a_word_is_no_owner() {
        assert_eq!(owner_of("- [ ] fix: `#owner/agent` rows drop"), None);
        assert_eq!(owner_of("- [ ] fix#owner/agent glued"), None);
        assert_eq!(owner_of("- [ ] a lone ` then #owner/agent"), Some("agent"));
        assert_eq!(
            owner_words("- [ ] a #owner/Agent. #owner/x"),
            ["agent", "x"]
        );
    }

    #[test]
    fn only_a_typed_epic_is_an_epic() {
        assert!(is_epic(Some("epic")));
        assert!(!is_epic(Some("feat")));
        assert!(!is_epic(None));
    }
}
