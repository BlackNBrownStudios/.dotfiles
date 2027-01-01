//! The third drawer: a page as markdown, for a reader with no hub (the briefing's
//! `hub scorecard --md`). It draws what reads in a file, the words whole: a head is a `##`
//! heading with its count and says line, a table a markdown table, a fold a `###` heading. Keys,
//! switches, controls and charts are the hubs' to drive or draw, so a file leaves them out.

use super::{Cell, Part, Run, Section, Table};

/// Every section of a page, in its order, a blank line between two.
pub fn markdown(page: &[Section]) -> String {
    let mut out = Vec::new();
    for s in page {
        let mut lines = Vec::new();
        if let Some(h) = &s.head {
            match &h.count {
                Some(c) => lines.push(format!("## {} ({c})", h.name.full())),
                None => lines.push(format!("## {}", h.name.full())),
            }
            if let Some(says) = &h.says {
                lines.push(String::new());
                lines.push(says.full().to_string());
            }
        }
        parts(&s.parts, &mut lines);
        let text = lines.join("\n").trim().to_string();
        if !text.is_empty() {
            out.push(text);
        }
    }
    let mut md = out.join("\n\n");
    md.push('\n');
    md
}

fn parts(list: &[Part], out: &mut Vec<String>) {
    for p in list {
        match p {
            Part::Line { runs: r } => block(out, vec![runs(r)]),
            Part::Field { label, runs: r } => block(out, vec![format!("{label}: {}", runs(r))]),
            Part::Tiles { tiles } => block(
                out,
                tiles
                    .iter()
                    .map(|t| {
                        let sub = runs(&t.sub);
                        let lead = format!("- {}: {}", t.label.full(), t.value.full());
                        if sub.is_empty() {
                            lead
                        } else {
                            format!("{lead}, {sub}")
                        }
                    })
                    .collect(),
            ),
            Part::Table(t) => block(out, table(t)),
            Part::Pre { text } => block(out, vec![format!("```\n{text}\n```")]),
            Part::Fold { name, parts: p, .. } => {
                block(out, vec![format!("### {}", name.full())]);
                parts(p, out);
            }
            Part::Switch(_)
            | Part::Chart(_)
            | Part::Keys { .. }
            | Part::Ctl(_)
            | Part::Legend { .. }
            | Part::Lanes(_)
            | Part::Form(_) => {}
        }
    }
}

/// Lines that read as one paragraph or list: a blank line before them unless they continue one
/// (a line under a line is a new paragraph too, since markdown would join the two).
fn block(out: &mut Vec<String>, lines: Vec<String>) {
    if lines.iter().all(String::is_empty) {
        return;
    }
    if !out.is_empty() {
        out.push(String::new());
    }
    out.extend(lines);
}

/// Runs a space apart; one linking off the hub is a markdown link, one inside it is its words.
fn runs(runs: &[Run]) -> String {
    runs.iter()
        .map(|r| link(r.text.full(), r.href.as_deref()))
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn link(text: &str, href: Option<&str>) -> String {
    match href.filter(|h| h.starts_with("http://") || h.starts_with("https://")) {
        // Brackets in the text and parentheses in the URL would end the link early.
        Some(h) => format!(
            "[{}]({})",
            text.replace('[', "\\[").replace(']', "\\]"),
            h.replace('(', "%28").replace(')', "%29")
        ),
        None => text.to_string(),
    }
}

/// A markdown table under the table's own head, then its `empty` line with no row or its `more`
/// line under the rows.
fn table(t: &Table) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(h) = &t.head {
        out.push(format!("**{}**", h.name.full()));
    }
    if t.rows.is_empty() {
        if let Some(e) = &t.empty {
            out.push(e.full().to_string());
        }
        return out;
    }
    let row = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    out.push(row(t.cols.iter().map(|c| cell_text(c.name)).collect()));
    out.push(row(t
        .cols
        .iter()
        .map(|c| if c.num { "---:" } else { "---" }.to_string())
        .collect()));
    for r in &t.rows {
        out.push(row(r.cells.iter().map(cell).collect()));
    }
    if let Some(m) = &t.more {
        out.push(String::new());
        out.push(m.full().to_string());
    }
    out
}

fn cell(c: &Cell) -> String {
    let mut t = link(&c.value, c.href.as_deref());
    let more = runs(&c.more);
    if !more.is_empty() {
        t = format!("{t} {more}");
    }
    cell_text(&t)
}

/// A cell's words on one line with its pipes escaped, so they never split the row.
fn cell_text(t: &str) -> String {
    t.replace('\n', " ").replace('|', "\\|")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::Shown;
    use crate::view::{Col, Fold, Head, Row, Tile, Tone};

    fn head(name: &str, count: Option<&str>, says: Option<&str>) -> Option<Head> {
        Some(Head {
            name: Shown::name(name),
            count: count.map(str::to_string),
            tone: Tone::Plain,
            says: says.map(Shown::note_kept),
            fold: None,
        })
    }

    #[test]
    fn a_page_reads_as_headings_paragraphs_lists_and_tables() {
        let page = vec![
            Section {
                id: "front",
                head: head("Front", None, Some("3 of 4 off target")),
                parts: vec![
                    Part::Tiles {
                        tiles: vec![Tile::figure("You", "35.9 decisions a day", Tone::Warn)],
                    },
                    Part::Tiles {
                        tiles: vec![Tile {
                            label: Shown::name("Queued"),
                            value: Shown::name("4"),
                            hue: "c1",
                            ..Tile::default()
                        }],
                    },
                    Part::Keys { keys: "r refresh" },
                ],
            },
            Section {
                id: "bottlenecks",
                head: head("Bottlenecks", Some("1"), None),
                parts: vec![Part::table(Table {
                    cols: vec![
                        Col::new("what", "What", false, 0),
                        Col::new("h", "Hours", true, 0),
                    ],
                    rows: vec![Row::plain(["CI | merge", "12"])],
                    more: Some(Shown::note("1 more")),
                    ..Table::default()
                })],
            },
            Section {
                id: "empty",
                head: None,
                parts: vec![Part::Fold {
                    fold: Fold::web("f"),
                    name: Shown::name("Detail"),
                    parts: vec![Part::Line {
                        runs: vec![
                            Run::link("the run", "https://example.com/r/1".into()),
                            Run::link("inside", "#sessions".into()),
                        ],
                    }],
                }],
            },
        ];
        assert_eq!(
            markdown(&page),
            "## Front\n\n3 of 4 off target\n\n- You: 35.9 decisions a day\n\n- Queued: 4\n\n\
             ## Bottlenecks (1)\n\n| What | Hours |\n| --- | ---: |\n| CI \\| merge | 12 |\n\n1 more\n\n\
             ### Detail\n\n[the run](https://example.com/r/1) inside\n"
        );
    }

    #[test]
    fn an_empty_table_says_its_empty_line_and_draws_no_header() {
        let page = vec![Section {
            id: "q",
            head: head("Queue", None, None),
            parts: vec![Part::table(Table {
                cols: vec![Col::new("a", "A", false, 0)],
                empty: Some(Shown::note("nothing queued")),
                ..Table::default()
            })],
        }];
        assert_eq!(markdown(&page), "## Queue\n\nnothing queued\n");
    }
}
