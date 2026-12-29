//! What the Costs tab's tokens fold shows (`u` folds it, `U` its window, `i` the next row with
//! parts); `hub_core::costs::page` draws it from these keys, as agent-web's `tw` and `tok`.

use hub_core::costs::part_key;
use hub_core::tokens::{Share, Split, Tokens};

/// The tokens fold: `u` folds or opens it, `U` switches its window, `i` opens the next row that
/// has parts, at any depth, and past the last closes it. None is the default, open (dashboards
/// rule 4).
#[derive(Clone, Debug, Default)]
pub struct TokensView {
    pub open: Option<bool>,
    pub day: bool,
    /// The open row as the keys of it and its parents (`part_key`), empty when none is open: a
    /// name, not an index, so a new snapshot that reorders the tools keeps the same row open.
    pub part: Vec<String>,
}

/// Every row with parts as its path, a parent before its own parts: the order `i` steps in.
fn openable(rows: &[Share], pre: &[String], out: &mut Vec<Vec<String>>) {
    for r in rows.iter().filter(|r| !r.parts.is_empty()) {
        let path = [pre, &[part_key(r).to_string()]].concat();
        out.push(path.clone());
        openable(&r.parts, &path, out);
    }
}

impl TokensView {
    pub fn is_open(&self, t: Option<&Tokens>) -> bool {
        t.is_some() && self.open.unwrap_or(true)
    }

    /// The window the fold shows.
    pub fn split<'a>(&self, t: &'a Tokens) -> &'a Split {
        if self.day {
            &t.day
        } else {
            &t.week
        }
    }

    /// The row `i` opens next: the one after the open one, the first when none is open or the
    /// open one is gone from this snapshot, and none past the last.
    pub fn next_part(&self, s: &Split) -> Vec<String> {
        let mut all = vec![];
        openable(&s.tools, &[], &mut all);
        let at = all
            .iter()
            .position(|p| *p == self.part)
            .map_or(0, |i| i + 1);
        all.into_iter().nth(at).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split() -> Split {
        let row = |name: &str, parts: Vec<Share>| Share {
            tool: name.into(),
            other: name.starts_with("Other"),
            parts,
            ..Share::default()
        };
        Split {
            tools: vec![
                row("Bash", vec![row("sed -n", vec![]), row("Other", vec![])]),
                row("WebSearch", vec![]),
                row(
                    "Other (22)",
                    vec![
                        row("Edit", vec![row("code .rs", vec![])]),
                        row("Write", vec![]),
                    ],
                ),
            ],
            ..Split::default()
        }
    }

    #[test]
    fn i_opens_each_tool_with_parts_in_turn_and_past_the_last_closes() {
        let s = split();
        let mut v = TokensView::default();
        let mut step = || {
            v.part = v.next_part(&s);
            v.part.clone()
        };
        assert_eq!(step(), ["Bash"], "Bash first");
        // WebSearch has no parts, so it is skipped; Other is keyed "Other", not its count.
        assert_eq!(step(), ["Other"]);
        assert_eq!(step(), ["Other", "Edit"], "a tool inside Other opens too");
        assert!(step().is_empty(), "past the last, it closes");
    }

    #[test]
    fn the_open_row_is_a_name_so_a_reordered_snapshot_keeps_it_open() {
        let mut s = split();
        let v = TokensView {
            part: vec!["Other".into(), "Edit".into()],
            ..Default::default()
        };
        s.tools.swap(0, 1);
        assert!(
            v.next_part(&s).is_empty(),
            "Other/Edit is still the last openable row"
        );
        s.tools.retain(|r| !r.other);
        assert_eq!(
            v.next_part(&s),
            ["Bash"],
            "a row gone from the snapshot starts over"
        );
    }
}
