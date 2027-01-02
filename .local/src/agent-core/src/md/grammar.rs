//! The `type(area): title` grammar of a board row (notes-cli docs/board.md, "The task row"): which types there
//! are, what an area is, and a row's type, area and title. `notes row parse` prints it; fleet reads it
//! in process.

use super::task_text;

/// The work and human-only types a row title starts with (notes-cli docs/board.md, "The task row"), and
/// THE list of row kinds: `--stats --json` counts by it and `fleet-dispatch`'s kinds.json is
/// checked against it. A bug is a `fix` row; its severity is the row's priority tag.
pub const ROW_TYPES: &[&str] = &[
    "feat", "fix", "perf", "refactor", "docs", "test", "chore", "ci", "release", "research",
    "design", "legal", "run", "decide", "check", "epic",
];

/// The [`ROW_TYPES`] of new work, never a repair: a `feat`, `chore` or `docs` row that names a
/// crash or a token is a feature about it, so `notes improve`'s fault class skips it (ar-7912).
pub const NEW_WORK_TYPES: &[&str] = &["feat", "chore", "docs"];

/// The `by_kind` key of a row with no well-formed `type(area):` prefix.
pub const UNTYPED: &str = "untyped";

/// The `type(area): ` prefix of a row's text, when it has a well-formed one: a known type,
/// then one lowercase kebab word in parentheses, a colon and a space. Returns the title
/// behind it.
pub fn split_row_prefix(text: &str) -> Option<&str> {
    row_prefix(text).map(|(_, _, title)| title)
}

/// What the title of release-cut's release PR row starts with. release-cut writes it and the notes
/// intake gate knows the row by it, so both read this one.
pub const RELEASE_PREPARE: &str = "run(release): prepare ";

/// A row line's `(type, area)`, when its text (hashtags aside) opens with a well-formed
/// `type(area): `.
pub fn row_type_area(line: &str) -> Option<(String, String)> {
    row_prefix(&bare_text(line)).map(|(ty, area, _)| (ty.to_string(), area.to_string()))
}

/// A row line's text with its hashtags out: what [`row_type_area`] and [`row_title`] parse.
/// `task_text` is eight tag passes over a row up to 2 KB long, so a reader of more than one
/// of the parts takes them from one call ([`RowParts`]).
fn bare_text(line: &str) -> String {
    let text = task_text(line);
    let bare: Vec<&str> = text
        .split_whitespace()
        .filter(|w| !w.starts_with('#'))
        .collect();
    bare.join(" ")
}

/// A row's type, area and title from one parse of its text: notes-cli's roadmap `LeafRow` reads all
/// three for every row of every version, and three parses of each were a third of a roadmap read
/// (ar-10008).
pub struct RowParts {
    /// The row's type, or [`UNTYPED`]: `row_kind`.
    pub kind: String,
    /// The area of a typed row, empty for an untyped one.
    pub area: String,
    /// [`row_title`].
    pub title: String,
}

impl RowParts {
    pub fn of(line: &str) -> RowParts {
        let bare = bare_text(line);
        match row_prefix(&bare) {
            Some((ty, area, title)) => RowParts {
                kind: ty.to_string(),
                area: area.to_string(),
                title: title.to_string(),
            },
            None => RowParts {
                kind: UNTYPED.to_string(),
                area: String::new(),
                title: bare,
            },
        }
    }
}

/// `(type, area, title)` of a well-formed `type(area): title`.
pub fn row_prefix(text: &str) -> Option<(&str, &str, &str)> {
    let (ty, rest) = text.split_once('(')?;
    let (area, title) = rest.split_once("): ")?;
    (ROW_TYPES.contains(&ty) && is_area(area) && !title.trim().is_empty())
        .then_some((ty, area, title))
}

/// Whether `word` is the grammar's area: one lowercase kebab word.
pub fn is_area(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with('-')
        && word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A row's title as the grammar counts it: its text with the stamps, the hashtags and the
/// `type(area): ` prefix taken off.
pub fn row_title(line: &str) -> String {
    let bare = bare_text(line);
    split_row_prefix(&bare).unwrap_or(&bare).to_string()
}

/// [`row_title`] as `notes row parse` prints it: `-` for an empty one, which fleet's readers of that
/// field keep.
pub fn row_title_field(line: &str) -> String {
    let title = row_title(line);
    if title.is_empty() {
        "-".to_string()
    } else {
        title
    }
}

/// One `notes row parse` line for a row or its bare text: `type area title ok`, tab-separated,
/// `ok` 1 when the grammar parses it. An empty field prints as `-`, because a shell `read`
/// with a tab IFS merges empty columns.
pub fn row_parse_tsv(line: &str) -> String {
    let title = row_title_field(line);
    match row_type_area(line) {
        Some((ty, area)) => format!("{ty}\t{area}\t{title}\t1"),
        None => format!("-\t-\t{title}\t0"),
    }
}

/// The types a filer (a script, a prompt, `propose`) may give a row: every [`ROW_TYPES`]
/// entry but `epic`: an epic is filed only through its own path (the triager's `epic_new`, the
/// standing epic `notes ptask` files, or the human), never as a plain row. `notes row types` prints them.
pub fn filer_types() -> impl Iterator<Item = &'static str> {
    ROW_TYPES.iter().copied().filter(|t| *t != "epic")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_kinds_parse_as_row_types() {
        for ty in ["research", "design", "legal"] {
            let row = format!("- [ ] {ty}(store): a title");
            assert_eq!(
                row_type_area(&row).map(|(t, _)| t),
                Some(ty.to_string()),
                "{ty}"
            );
        }
        // a bug is a fix row, not a type of its own
        assert_eq!(row_type_area("- [ ] bug(store): a title"), None);
    }

    #[test]
    fn row_parse_prints_four_columns_for_every_line() {
        assert_eq!(
            row_parse_tsv("fix(audio): the gun sound plays late #high #size/s"),
            "fix\taudio\tthe gun sound plays late\t1"
        );
        assert_eq!(
            row_parse_tsv("- [/] feat(fleet-bench): a row line #c1107 <!-- id:ar-1 -->"),
            "feat\tfleet-bench\ta row line\t1"
        );
        // the grammar's own refusals: an unknown type, a breaking `!`, an area with a slash
        for text in [
            "feature(x): a",
            "fix(x)!: a",
            "fix(a/b): a",
            "no prefix at all",
        ] {
            let out = row_parse_tsv(text);
            assert!(
                out.starts_with("-\t-\t") && out.ends_with("\t0"),
                "{text}: {out}"
            );
        }
        assert_eq!(row_parse_tsv(""), "-\t-\t-\t0");
        // a tab or CR inside the text never makes a fifth column: the title is its words
        assert_eq!(row_parse_tsv("fix(x): a\tb\r"), "fix\tx\ta b\t1");
        assert_eq!(row_parse_tsv("fix(x): a").split('\t').count(), 4);
    }

    #[test]
    fn filer_types_are_the_row_types_but_epic() {
        let types: Vec<_> = filer_types().collect();
        assert!(!types.contains(&"epic"));
        assert_eq!(types.len(), ROW_TYPES.len() - 1);
        assert_eq!(types[..2], ["feat", "fix"]);
    }
}
