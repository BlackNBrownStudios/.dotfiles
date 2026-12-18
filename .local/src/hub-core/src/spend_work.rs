//! What kind of work each spent dollar bought: the Costs tab's `work` cut. A session's class comes
//! from its origin and its queue item (board, tags, row tags, plan), by the first line of
//! `.config/spend-work/classes` it meets; the file's header is the format. Content is data: the
//! class names and the map live in that file, and the copy built in here is only its default.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::queue::{self, Item};

/// The class of a session no line takes.
pub const UNCLASSED: &str = "(no class)";

/// The map the repo ships, the default when `$HOME/.config/spend-work/classes` is missing.
const SHIPPED: &str = include_str!("../../../../.config/spend-work/classes");

/// What the classes read of a session's queue item, kept per slug on the read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Facts {
    /// The board the item works: its row's project, else the item's project.
    #[serde(default)]
    pub board: String,
    /// Its `agent-queue add --tags`.
    #[serde(default)]
    pub tags: Vec<String>,
    /// The `#ns/value` row tags in its words, without the `#`.
    #[serde(default)]
    pub row_tags: Vec<String>,
    /// Queued from a plan (`agent-queue add --plan`).
    #[serde(default)]
    pub plan: bool,
    /// Done, and done landed: the cut's landed rate is one over the other.
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub landed: bool,
    /// The local day (`YYYY-MM-DD`) a landed item finished, the day table's landed count; None
    /// for an item that did not land or has no finish stamp.
    #[serde(default)]
    pub landed_on: Option<String>,
}

impl Facts {
    pub fn of(item: &Item) -> Facts {
        Facts {
            board: item
                .board_row()
                .map(|(p, _)| p)
                .unwrap_or(&item.project)
                .to_string(),
            tags: item.tag_list().map(String::from).collect(),
            row_tags: row_tags(&item.item_text),
            plan: item.plan().is_some(),
            done: item.state == queue::State::Done,
            landed: item.landed(),
            landed_on: item.finished_at().filter(|_| item.landed()).map(|t| {
                t.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d")
                    .to_string()
            }),
        }
    }
}

/// Whether a class is the fleet's own upkeep, which the day table's fleet share sums: the
/// classes file names each one `fleet ...` (its header says so).
pub fn is_fleet(class: &str) -> bool {
    class.starts_with("fleet ")
}

/// The `#ns/value` tags of a row's words before any `<!--`, as `.local/lib/row-tags.sh` reads
/// them: a `#` word with a `/`, trailing punctuation dropped.
pub fn row_tags(text: &str) -> Vec<String> {
    let text = text.split("<!--").next().unwrap_or("");
    text.split_whitespace()
        .filter_map(|w| w.strip_prefix('#'))
        .map(|w| w.trim_end_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')))
        .filter(|w| {
            w.split_once('/').is_some_and(|(ns, v)| {
                !ns.is_empty()
                    && !v.is_empty()
                    && w.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "_.-/".contains(c))
            })
        })
        .map(String::from)
        .collect()
}

/// One condition of a match.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Cond {
    Origin(String),
    Tag(String),
    Row(String),
    Board(String),
    Plan,
    Item,
}

impl Cond {
    fn parse(s: &str) -> Option<Cond> {
        match s.split_once(':') {
            Some(("origin", v)) if !v.is_empty() => Some(Cond::Origin(v.into())),
            Some(("tag", v)) if !v.is_empty() => Some(Cond::Tag(v.into())),
            Some(("row", v)) if !v.is_empty() => Some(Cond::Row(v.into())),
            Some(("board", v)) if !v.is_empty() => Some(Cond::Board(v.into())),
            None if s == "plan" => Some(Cond::Plan),
            None if s == "item" => Some(Cond::Item),
            _ => None,
        }
    }

    fn meets(&self, origin: &str, f: Option<&Facts>) -> bool {
        match self {
            Cond::Origin(o) => o == origin,
            Cond::Tag(t) => f.is_some_and(|f| f.tags.contains(t)),
            Cond::Row(r) => f.is_some_and(|f| f.row_tags.contains(r)),
            Cond::Board(b) => f.is_some_and(|f| &f.board == b),
            Cond::Plan => f.is_some_and(|f| f.plan),
            Cond::Item => f.is_some(),
        }
    }
}

/// A line: any of its matches (OR), each all of its conditions (AND), takes the class.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Rule {
    any: Vec<Vec<Cond>>,
    class: String,
}

/// The map, its lines in the file's order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Classes {
    rules: Vec<Rule>,
}

impl Default for Classes {
    fn default() -> Classes {
        Classes::parse(SHIPPED).unwrap_or(Classes { rules: vec![] })
    }
}

impl Classes {
    /// The map in `text`; an error names the first line it cannot read.
    pub fn parse(text: &str) -> Result<Classes, String> {
        let mut rules = vec![];
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let bad = || format!("line {}: {line}", n + 1);
            let (key, class) = line.split_once(char::is_whitespace).ok_or_else(bad)?;
            let class = class.trim();
            if class.is_empty() {
                return Err(bad());
            }
            let any = key
                .split(',')
                .map(|m| m.split('+').map(Cond::parse).collect::<Option<Vec<_>>>())
                .collect::<Option<Vec<_>>>()
                .filter(|a| a.iter().all(|m| !m.is_empty()))
                .ok_or_else(bad)?;
            rules.push(Rule {
                any,
                class: class.to_string(),
            });
        }
        Ok(Classes { rules })
    }

    /// `$HOME/.config/spend-work/classes`, else the shipped map. A file that cannot be read or
    /// parsed is the shipped map with the reason, so the tab names it instead of hiding it.
    pub fn load() -> (Classes, Option<String>) {
        let path = PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
            .join(".config/spend-work/classes");
        match std::fs::read_to_string(&path) {
            Ok(t) => match Classes::parse(&t) {
                Ok(c) => (c, None),
                Err(e) => (Classes::default(), Some(format!("{}: {e}", path.display()))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Classes::default(), None),
            Err(e) => (Classes::default(), Some(format!("{}: {e}", path.display()))),
        }
    }

    /// The class of a session with `origin` whose item read `facts` (None: no item, or one the
    /// read did not find).
    pub fn class(&self, origin: &str, facts: Option<&Facts>) -> &str {
        self.rules
            .iter()
            .find(|r| {
                r.any
                    .iter()
                    .any(|m| m.iter().all(|c| c.meets(origin, facts)))
            })
            .map_or(UNCLASSED, |r| r.class.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(board: &str, tags: &[&str], rows: &[&str], plan: bool) -> Facts {
        Facts {
            board: board.into(),
            tags: tags.iter().map(|s| s.to_string()).collect(),
            row_tags: rows.iter().map(|s| s.to_string()).collect(),
            plan,
            ..Facts::default()
        }
    }

    /// The shipped file parses, and each class the plan names is some session's.
    #[test]
    fn the_shipped_map_gives_every_class() {
        let c = Classes::parse(SHIPPED).expect("shipped classes parse");
        assert_eq!(c, Classes::default());
        let ar = |rows: &[&str], plan| facts("agent-runtime", &[], rows, plan);
        for (origin, f, class) in [
            ("runner", None, "runner"),
            ("interactive", None, "you"),
            ("shepherd", None, "resume or nudge"),
            ("resume", Some(ar(&[], false)), "resume or nudge"),
            (
                "run",
                Some(ar(&["why/firing-alert"], false)),
                "fleet alarm check",
            ),
            (
                "run",
                Some(facts("p", &["watch"], &[], false)),
                "fleet alarm check",
            ),
            ("run", Some(ar(&["why/runtime-fault"], false)), "fleet fix"),
            ("run", Some(facts("home-config", &[], &[], true)), "infra"),
            ("plan", Some(ar(&[], true)), "fleet plan phase"),
            (
                "run",
                Some(ar(&["why/epic-turn"], false)),
                "fleet plan phase",
            ),
            ("queue", Some(ar(&[], false)), "fleet fix"),
            ("run", Some(facts("unity-core", &[], &[], true)), "product"),
            ("run", None, UNCLASSED),
            ("", None, UNCLASSED),
        ] {
            assert_eq!(c.class(origin, f.as_ref()), class, "{origin} {f:?}");
        }
    }

    #[test]
    fn the_first_line_wins_a_comma_is_or_and_a_plus_is_and() {
        let c = Classes::parse("# c\n\ntag:a+board:x,origin:o  one\ntag:a  two\n").unwrap();
        let f = facts("x", &["a"], &[], false);
        assert_eq!(c.class("", Some(&f)), "one");
        assert_eq!(c.class("o", None), "one");
        let f = facts("y", &["a"], &[], false);
        assert_eq!(c.class("", Some(&f)), "two", "a plus needs both");
    }

    #[test]
    fn a_line_it_cannot_read_is_an_error_naming_it() {
        for bad in ["tag:a", "nope:x  c", "tag:  c", "a,,b  c", "plan+  c"] {
            let e = Classes::parse(&format!("# ok\n{bad}\n")).unwrap_err();
            assert!(e.starts_with("line 2: "), "{bad}: {e}");
        }
    }

    #[test]
    fn row_tags_are_the_slashed_hash_words_before_the_comment() {
        assert_eq!(
            row_tags("fix: x #why/runtime-fault, #size/m #plain (#from/ar-12) <!-- #why/fault -->"),
            ["why/runtime-fault", "size/m"]
        );
        assert_eq!(row_tags("#from/fleet-bench."), ["from/fleet-bench"]);
    }

    #[test]
    fn an_items_facts_read_its_row_board_tags_and_outcome() {
        let item = Item {
            project: "dotfiles".into(),
            row_id: Some("agent-runtime:ar-1".into()),
            tags: "tier3 red".into(),
            item_text: "fix: x #why/fault".into(),
            state: queue::State::Done,
            result: Some("landed".into()),
            // midday UTC is the same local day on any offset under 12h
            finished: Some("2026-11-03T12:00:00Z".into()),
            ..Item::default()
        };
        let f = Facts::of(&item);
        assert_eq!(
            f,
            Facts {
                board: "agent-runtime".into(),
                tags: vec!["tier3".into(), "red".into()],
                row_tags: vec!["why/fault".into()],
                plan: false,
                done: true,
                landed: true,
                landed_on: Some("2026-11-03".into()),
            }
        );
        let bare = Item {
            project: "dotfiles".into(),
            ..Item::default()
        };
        assert_eq!(Facts::of(&bare).board, "dotfiles");
        let failed = Item {
            result: Some("failed".into()),
            ..item
        };
        assert_eq!(
            Facts::of(&failed).landed_on,
            None,
            "only a landed item has a day"
        );
    }
}
