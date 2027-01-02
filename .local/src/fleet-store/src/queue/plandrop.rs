//! How the board closed the rows a plan's open phases stand on, for [`super::plantick`] to settle them by.
//! A phase stands on the row its line marks, the rows it takes and the plan's `epic:`; one that names
//! no row stands on a row filed by hand that names the plan and the phase's label. Why the last: the rows of
//! vectorized-pondering-turtle's P5 and P6 were filed by hand and dropped, no mark was on either line, and
//! auto:plans filed both phases again 25 days later (ar-13216).

use crate::planlinks::{by_id, in_word, names_word, CARRY_FLAGS};
use crate::plans::{self, slug};
use fleet_base::json::{self, Value};
use std::collections::HashMap;

/// `notes board --json` and the words it is given; None when the read failed.
pub(super) type Board<'a> = &'a dyn Fn(&[String]) -> Option<String>;

/// How the board closed a row.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Close {
    /// Closed done: its PRs, or `no PR: row <id>`; `word` when it closed on its item's word with no PR.
    Done { proof: String, word: bool },
    /// Dropped (`dropped:` in its marker).
    Dropped,
}

/// What the board says of the rows some plans' open phases stand on.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Closed {
    /// How each row a plan names by id closed; a row open, dup-closed or not found is not here.
    pub rows: HashMap<String, Close>,
    /// The dropped row that names a phase which names no row: by the plan's slug and the phase's label.
    named: HashMap<(String, String), String>,
}

impl Closed {
    /// The closes the open phases of `plans` (each its path and text) stand on; None when the
    /// read of the rows they name by id failed. A failed read of the dropped rows leaves only `named` empty: a
    /// worker's older `notes` has no `--dropped`, and the phases that name a row still settle.
    pub fn read<'p>(
        plans: impl Iterator<Item = (&'p str, &'p str)>,
        board: Board,
    ) -> Option<Closed> {
        let (mut ids, mut bare) = (Vec::new(), Vec::new());
        for (plan, text) in plans {
            let list = plans::phase_list_text(text);
            let mut open = list
                .iter()
                .filter(|p| p.str_at("state") == "open")
                .peekable();
            if open.peek().is_some() {
                ids.extend(plans::epic_id(text));
            }
            for p in open {
                let own = stands_on(p);
                if own.is_empty() {
                    let label = plans::phase_label(p.str_at("name"));
                    bare.extend(label.map(|l| (slug(plan).to_string(), l)));
                }
                ids.extend(own);
            }
        }
        ids.sort();
        ids.dedup();
        let rows = if ids.is_empty() {
            HashMap::new()
        } else {
            closes(&json::parse(&board(&by_id(&ids))?)?)
        };
        let named = named(bare, board).unwrap_or_else(|| {
            eprintln!("plan tick: could not read the dropped rows, so only phases that name a row by id are settled");
            HashMap::new()
        });
        Some(Closed { rows, named })
    }

    /// The dropped row that names phase `name` of `plan`.
    pub fn named(&self, plan: &str, name: &str) -> Option<&str> {
        let key = (slug(plan).to_string(), plans::phase_label(name)?);
        self.named.get(&key).map(String::as_str)
    }

    /// No row closed, so nothing settles.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.named.is_empty()
    }
}

/// The rows phase `p` names: those it takes, then the one its line marks.
pub(super) fn stands_on(p: &Value) -> Vec<String> {
    let mut ids = plans::phase_takes(p.str_at("name"));
    ids.extend(p.at("row").as_str().map(str::to_string));
    ids
}

/// The dropped row for each `(slug, label)` of `bare` that has one and no row open or done beside it: work
/// filed again, or landed, under another id is not dropped work. The whole board is read only when a dropped
/// row matched.
fn named(bare: Vec<(String, String)>, board: Board) -> Option<HashMap<(String, String), String>> {
    if bare.is_empty() {
        return Some(HashMap::new());
    }
    let gone = json::parse(&board(&["--dropped".to_string()])?)?;
    let gone: Vec<&Value> = gone
        .at("rows")
        .items()
        .iter()
        .filter(|r| dropped(r))
        .collect();
    let mut found: HashMap<(String, String), String> = bare
        .into_iter()
        .filter_map(|k| {
            let row = gone.iter().find(|r| names(r, &k.0, &k.1))?;
            let id = row.str_at("id").to_string();
            (!id.is_empty()).then_some((k, id))
        })
        .collect();
    if found.is_empty() {
        return Some(found);
    }
    let mut every = CARRY_FLAGS.map(String::from).to_vec();
    every.extend(["--done-days", super::story::ALL_DONE_DAYS].map(String::from));
    let feed = json::parse(&board(&every)?)?;
    let kept: Vec<&Value> = ["rows", "later", "waiting", "done"]
        .iter()
        .flat_map(|k| feed.at(k).items())
        .filter(|r| !dropped(r) && *r.at("dup") == Value::Null)
        .collect();
    found.retain(|(slug, label), _| !kept.iter().any(|r| names(r, slug, label)));
    Some(found)
}

/// `dropped:` in the row's marker: the feed gives a dropped row no state of its own.
fn dropped(r: &Value) -> bool {
    r.str_at("marker")
        .split(' ')
        .any(|w| w.starts_with("dropped:"))
}

/// Whether row `r` was filed by hand for phase `label` of plan `slug`. Its title, past `type(area): `, opens
/// with the phase: `P5: <words>` in a row that names the plan (`/<slug>.md` or `plan <slug>`), or
/// `[finish ][plan ]<slug>[:] P5`. A phase named further on (`after P4`, `found in P5 of ...`) is another
/// row's, and reading it as this one's would drop work nobody did.
fn names(r: &Value, slug: &str, label: &str) -> bool {
    let text = r.str_at("text");
    let title = match text.split_once(": ") {
        Some((kind, rest)) if is_kind(kind) => rest,
        _ => text,
    };
    if title
        .strip_prefix(label)
        .is_some_and(|rest| rest.starts_with(':'))
    {
        let details = r.at("details").items().iter().filter_map(Value::as_str);
        return std::iter::once(text)
            .chain(details)
            .any(|l| names_plan(l, slug));
    }
    let title = title.strip_prefix("finish ").unwrap_or(title);
    let title = title.strip_prefix("plan ").unwrap_or(title);
    title
        .strip_prefix(slug)
        .map(|rest| rest.strip_prefix(':').unwrap_or(rest))
        .and_then(|rest| rest.strip_prefix(' ')?.strip_prefix(label))
        .is_some_and(|rest| !rest.starts_with(in_word))
}

/// `feat` or `feat(area)`: what a board title leads with.
fn is_kind(s: &str) -> bool {
    let word = s.split('(').next().unwrap_or("");
    !word.is_empty()
        && word.bytes().all(|b| b.is_ascii_lowercase())
        && (word.len() == s.len() || s.ends_with(')'))
}

fn names_plan(line: &str, slug: &str) -> bool {
    names_word(line, &format!("/{slug}.md")) || names_word(line, &format!("plan {slug}"))
}

/// The rows of a `notes board --json --id` feed that closed, by id. A dropped row reads closed though the
/// feed gives it no `closed` date; a dup-closed row is not closed here. An id the feed also lists open (a
/// reopened row beside its old closed copy) is not closed: open beats done, as `queue::board::states` reads it.
fn closes(board: &Value) -> HashMap<String, Close> {
    let rows = board.at("rows").items();
    let reopened: Vec<&str> = rows
        .iter()
        .filter(|r| *r.at("closed") == Value::Null && !dropped(r))
        .map(|r| r.str_at("id"))
        .collect();
    rows.iter()
        .filter(|r| !reopened.contains(&r.str_at("id")) && *r.at("dup") == Value::Null)
        .map(|r| {
            let id = r.str_at("id").to_string();
            if dropped(r) {
                return (id, Close::Dropped);
            }
            let prs: Vec<&str> = r
                .at("prs")
                .items()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let (proof, word) = if prs.is_empty() {
                let word = r.str_at("marker").contains(" item:");
                (format!("no PR: row {id}"), word)
            } else {
                (prs.join(", "), false)
            };
            (id, Close::Done { proof, word })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: &str =
        "## Phases\n- [x] P1 a\n- [ ] P2 b\n- [ ] P3b c\n- [ ] P5 d\n- [ ] P6 e\n- [ ] f\n";

    fn row(id: &str, marker: &str, text: &str, detail: &str) -> String {
        format!(
            r#"{{"id":"{id}","dup":null,"closed":null,"marker":"id:{id}{marker}","prs":[],"text":"{text}","details":["{detail}"]}}"#
        )
    }

    /// The dropped row each label of [`PLAN`] is read to have, `gone` and `kept` the two feeds' rows.
    fn found(gone: &[String], kept: &[String]) -> Vec<(String, String)> {
        let board = |ask: &[String]| {
            let rows = if ask == ["--dropped"] { gone } else { kept };
            Some(format!(r#"{{"rows":[{}]}}"#, rows.join(",")))
        };
        let plans = std::iter::once(("/p/big-turtle.md", PLAN));
        let closed = Closed::read(plans, &board).unwrap();
        let pairs = closed.named.into_iter();
        let mut got: Vec<_> = pairs.map(|((_, label), id)| (label, id)).collect();
        got.sort();
        got
    }

    fn pair(label: &str, id: &str) -> (String, String) {
        (label.to_string(), id.to_string())
    }

    // ar-13216: the rows of vectorized-pondering-turtle, as they read on the board.
    #[test]
    fn a_hand_filed_dropped_row_is_found_by_the_plan_and_phase_it_names() {
        let gone = [
            row(
                "hc-1",
                " dropped: no",
                "chore(x): finish plan big-turtle: P2 hel1 bucket",
                "",
            ),
            row(
                "hc-2",
                " dropped: no",
                "feat(x): P5: move, after P4",
                "goal: (P5 of ~/p/big-turtle.md)",
            ),
            row(
                "hc-3",
                " dropped: no",
                "feat(x): P6: docs, after P5 (plan big-turtle) #size/m",
                "",
            ),
            row("hc-4", " dropped: no", "big-turtle P3b: standby", ""),
        ];
        let want = [
            pair("P2", "hc-1"),
            pair("P3b", "hc-4"),
            pair("P5", "hc-2"),
            pair("P6", "hc-3"),
        ];
        assert_eq!(found(&gone, &[]), want);
        // a row open or done for the phase beside the dropped one: the work went on under it
        let kept = [row(
            "hc-9",
            "",
            "feat(x): P5: move again (plan big-turtle)",
            "",
        )];
        assert_eq!(found(&gone, &kept), [&want[..2], &want[3..]].concat());
    }

    #[test]
    fn a_row_that_only_mentions_the_phase_or_another_plan_is_not_it() {
        let gone = [
            row(
                "hc-1",
                " dropped: no",
                "fix(x): a log line",
                "found in P5 of /p/big-turtle.md",
            ),
            row(
                "hc-2",
                " dropped: no",
                "feat(x): P5: move",
                "was: (plan big-turtle-two)",
            ),
            row(
                "hc-3",
                " dropped: no",
                "feat(x): P5: move",
                "was: after /p/other.md",
            ),
            row(
                "hc-4",
                " dropped: no",
                "fix(x): P5 left a stray file (plan big-turtle)",
                "",
            ),
            row("hc-5", " dropped: no", "big-turtle P22: x", ""),
            row("hc-6", "", "feat(x): P5: move (plan big-turtle)", ""),
        ];
        assert!(found(&gone, &[]).is_empty());
    }

    #[test]
    fn an_unread_dropped_list_still_settles_the_rows_named_by_id() {
        let text = "## Phases\n- [ ] P1 a <!-- row:hc-1 -->\n- [ ] P2 b\n";
        let plans = || std::iter::once(("/p/big-turtle.md", text));
        let feed = format!(r#"{{"rows":[{}]}}"#, row("hc-1", " dropped: no", "x", ""));
        let old_notes = |ask: &[String]| (ask != ["--dropped"]).then(|| feed.clone());
        let closed = Closed::read(plans(), &old_notes).unwrap();
        assert_eq!(closed.rows.get("hc-1"), Some(&Close::Dropped));
        assert!(closed.named.is_empty());
        // NEGATIVE CONTROL: with the rows named by id unread there is no answer
        assert_eq!(Closed::read(plans(), &|_| None), None);
    }
}
