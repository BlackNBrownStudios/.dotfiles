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

/// An intake line's words without any `#tag`, case, spacing and punctuation folded, so the outbox
/// line, the inbox line it moved to and the line the sweep filed are one subject. Triage tags a
/// line as it moves it (`#of/<epic>`, a priority), so a key that kept the tags left every such
/// outbox line open for good: 482 of them on 2026-11-25, against about 8 waiting (ar-4388). A tag
/// is cut where it starts, mid-word too, and ends at the first character no tag holds, because
/// the record writes `tag#v0.5.6` where the sheet has `tag #v0.5.5/#v0.5.6`, and a tag put before
/// a `)` reads `both #c1123);` where the line said `both);`. Not `md::tag_span`: its tags stop at
/// the `:` of a `#p:<project>` tag, which this cut must take whole.
pub fn fold_line(text: &str) -> String {
    let mut words = String::new();
    let mut chars = text.chars().peekable();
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
