//! Line facts the notes CLI and the hub share. The subject of an intake line: its words, folded.
//! The notes CLI's step replay (`notes log --steps`) and the hub's intake trace both follow one
//! line through the record by this key, so they cannot disagree on which events are one line.
//! Also the daily note's rollup sentinel and the one whitespace collapse both apply to a line.

/// The chain event log's intake steps, the actions an intake line takes after its capture: a
/// split, a move, a filing or the reason a line stayed, a repeat joined to its waiting twin, an ask
/// and its answer, and a sweep's summary. The hub's Log lists them and the daily page tells them
/// apart from sheet writes. An `added` is a capture only when put on the outbox, so each reader
/// checks its `from` itself. A `dropped` is left to each reader too: the daily page's sheet
/// actions count it as intake (an inbox line dropped is not a sheet action), while the hub's
/// intake trace leaves it out.
pub const INTAKE_STEPS: [&str; 12] = [
    "joined",
    "split",
    "moved",
    "filed",
    "dup",
    "planned",
    "left",
    "asked",
    "refused",
    "answered",
    "sweep",
    "sweep-stopped",
];

/// What `notes rollup` writes ahead of the mirrored block in a daily note: the authored part of a
/// section (its Focus) ends here, so no reader moves or counts another profile's mirrored rows.
pub const ROLLUP_START: &str = "<!-- rollup:start -->";

/// `text` on one line: every whitespace run, newlines included, collapsed to one space and the
/// ends trimmed, so a pasted newline cannot add a second line.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The mark a clipped text ends in, on every screen.
const CLIP_MARK: &str = "...";

/// `text` at most `max` characters, the last three `...` when it was longer: the one clip every
/// screen and log row uses, cut by characters, never in the middle of one. A `max` under the mark's
/// width cuts with no mark.
pub fn clip(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    if max < CLIP_MARK.len() {
        return text.chars().take(max).collect();
    }
    let head: String = text.chars().take(max - CLIP_MARK.len()).collect();
    format!("{head}{CLIP_MARK}")
}

/// An intake line's words without any `#tag`, case, spacing and punctuation folded, so the outbox
/// line, the inbox line it moved to and the line the sweep filed are one subject. Triage tags a
/// line as it moves it (`#of/<epic>`, a priority), so a key that kept the tags left every such
/// outbox line open for good: 482 of them on 2026-11-25, against about 8 waiting (ar-4388). A tag
/// is cut where it starts, mid-word too, and ends at the first character no tag holds, because
/// the record writes `tag#v0.5.6` where the sheet has `tag #v0.5.5/#v0.5.6`, and a tag put before
/// a `)` reads `both #c1123);` where the line said `both);`. Not `md::tag_span`: its tags stop at
/// the `:` of a `#p:<project>` tag, which this cut must take whole. A marker comment
/// (`<!-- cause:... -->`, closed by its `-->`) is cut whole the same way: intake stamps
/// a fleet-bench line's cause marker as it moves the line to the Inbox, so a key that kept its
/// words left each such outbox line open for good and churn counted it filed twice (ar-10349).
pub fn fold_line(text: &str) -> String {
    let mut words = String::new();
    let bare = without_comments(text);
    let mut chars = bare.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '#' {
            while chars
                .next_if(|c| c.is_alphanumeric() || matches!(c, '_' | '/' | ':' | '.' | '-'))
                .is_some()
            {}
        } else if c.is_alphanumeric() {
            words.extend(c.to_lowercase());
        } else if !words.is_empty() && !words.ends_with(' ') {
            words.push(' ');
        }
    }
    words.truncate(words.trim_end().len());
    if words.is_empty() {
        // A line of tags alone has no words, and one empty key would make every such line one.
        words = text.trim().to_string();
    }
    words
}

/// `text` with every closed `<!-- ... -->` comment taken out and the gap it leaves one space: a
/// row title as a writer gives it, whose marker only the filing writes. An unclosed `<!--` stays,
/// and a text with no comment comes back as it is.
pub fn without_comments(text: &str) -> String {
    let (mut out, mut rest, mut cut) = (String::new(), text, false);
    while let Some(i) = rest.find("<!--") {
        let Some(j) = rest[i..].find("-->") else {
            break;
        };
        out.push_str(&rest[..i]);
        out.push(' ');
        rest = &rest[i + j + 3..];
        cut = true;
    }
    if !cut {
        return text.to_string();
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::{clip, fold_line};

    #[test]
    fn a_clip_is_at_most_max_and_ends_in_one_mark() {
        assert_eq!(clip("short", 10), "short");
        assert_eq!(clip("exactly10!", 10), "exactly10!");
        assert_eq!(clip("abcdefghijkl", 10), "abcdefg...");
        assert_eq!(clip("h\u{e9}llo w\u{f6}rld", 8), "h\u{e9}llo...");
        assert_eq!(clip("abcdef", 2), "ab");
        assert_eq!(clip("", 0), "");
    }

    #[test]
    fn a_marker_comment_folds_out_like_a_tag() {
        let added = "#agent #p:ar check(watch): churn tripped since 2026-12-18 #size/s";
        let moved = "#agent check(watch): churn tripped since 2026-12-18 #size/s #normal \
                     <!-- cause:check.watch:churn+tripped+since origin:fleet-bench -->";
        assert_eq!(fold_line(added), fold_line(moved));
        assert_eq!(
            fold_line(added),
            "check watch churn tripped since 2026 12 18"
        );
        assert_eq!(fold_line("a <!-- id:x --> b"), "a b");
        assert_eq!(fold_line("the <!-- parser A"), "the parser a");
        assert_eq!(fold_line("ship it <!-- since --> #high"), "ship it");
    }
}
