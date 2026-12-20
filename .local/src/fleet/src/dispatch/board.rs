//! Reads of a board row and a queue item the pass makes once each: which rows a draft project's
//! board dispatches, and the cause an ask about an item is keyed by.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! draft-scope                            a board's `<id>\t<row text>` lines -> the ids a draft dispatches (fill.sh, row-facts.sh)
//! item-cause --fallback KEY              an item's JSON -> the cause an ask about it is keyed by (adopt.sh, settle.sh)

use super::op::Ops;
use crate::call::{emit, need};
use crate::json::{self, Value};

/// `draft-scope`: the ids a draft project's board (`<id>\t<row text>` lines) dispatches, in board
/// order: its stage rollup rows and every row under one by `#of/`, however deep. A rollup is an
/// open `chore(<area>): meet the <target> stage standard` row; a closed one scopes nothing. A row
/// filed under two parents keeps its last.
pub fn draft_scope(board: &str) -> Vec<String> {
    let mut ids: Vec<&str> = Vec::new();
    let mut scope: Vec<&str> = Vec::new();
    let mut up: Vec<(&str, String)> = Vec::new();
    for line in board.split('\n') {
        let mut f = line.split('\t');
        let (id, row) = (f.next().unwrap_or(""), f.next().unwrap_or(""));
        if !ids.contains(&id) {
            ids.push(id);
        }
        let t = strip_box(row);
        if !closed(row) && rollup(t) && !scope.contains(&id) {
            scope.push(id);
        }
        if let Some(p) = parent(t) {
            match up.iter_mut().find(|u| u.0 == id) {
                Some(u) => u.1 = p,
                None => up.push((id, p)),
            }
        }
    }
    loop {
        let more: Vec<&str> = up
            .iter()
            .filter(|(k, p)| !scope.contains(k) && scope.contains(&p.as_str()))
            .map(|u| u.0)
            .collect();
        if more.is_empty() {
            break;
        }
        scope.extend(more);
    }
    ids.into_iter()
        .filter(|i| scope.contains(i))
        .map(String::from)
        .collect()
}

/// The row text past its `- [?] ` box, any one character in it.
fn strip_box(row: &str) -> &str {
    let mut c = row.chars();
    let boxed = c.next() == Some('-')
        && c.next() == Some(' ')
        && c.next() == Some('[')
        && c.next().is_some()
        && c.next() == Some(']')
        && c.next() == Some(' ');
    if boxed {
        c.as_str()
    } else {
        row
    }
}

fn closed(row: &str) -> bool {
    row.starts_with("- [x]") || row.starts_with("- [X]")
}

/// `chore(<anything but ")">): meet the <a-z word> stage standard` at the head of `t`.
fn rollup(t: &str) -> bool {
    let Some(rest) = t.strip_prefix("chore(") else {
        return false;
    };
    let Some(close) = rest.find(')') else {
        return false;
    };
    let Some(rest) = rest[close + 1..].strip_prefix(": meet the ") else {
        return false;
    };
    let word = rest.bytes().take_while(u8::is_ascii_lowercase).count();
    word > 0 && rest[word..].starts_with(" stage standard")
}

/// The id of the first `#of/<letters>-<digits>` in `t`, lowercased.
fn parent(t: &str) -> Option<String> {
    let low = t.to_ascii_lowercase();
    let b = low.as_bytes();
    (0..b.len()).find_map(|i| {
        let rest = low.get(i..)?.strip_prefix("#of/")?;
        let letters = rest.bytes().take_while(u8::is_ascii_lowercase).count();
        let tail = rest[letters..].strip_prefix('-')?;
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        (letters > 0 && digits > 0).then(|| rest[..letters + 1 + digits].to_string())
    })
}

/// `item-cause`: the cause an ask about the item is keyed by: `cause-<c>` for its first `cause:<c>`
/// tag (the red items one fault raised share it), else `fallback`. Tags that are not a string, or
/// an item that does not read, have none.
pub fn item_cause(item: Option<&Value>, fallback: &str) -> String {
    let tags = item.and_then(|i| match i.get("tags") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Some(""),
        Some(t) => t.as_str(),
    });
    let Some(tags) = tags else {
        return fallback.into();
    };
    let b = tags.as_bytes();
    (0..b.len())
        .filter(|&i| i == 0 || b[i - 1] == b' ')
        .find_map(|i| {
            let c = tags.get(i..)?.strip_prefix("cause:")?;
            let end = c.find(' ').unwrap_or(c.len());
            (end > 0).then(|| format!("cause-{}", &c[..end]))
        })
        .unwrap_or_else(|| fallback.into())
}

pub(crate) const OPS: &Ops = &[
    ("draft-scope", &[], 0, |c| {
        draft_scope(&c.stdin_text()?).iter().for_each(emit);
        Ok(0)
    }),
    ("item-cause", &["--fallback"], 0, |c| {
        let fallback = need(c, "--fallback")?;
        let item = json::parse(c.stdin_text()?.trim());
        emit(item_cause(item.as_ref(), fallback));
        Ok(0)
    }),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json;

    #[test]
    fn a_draft_board_dispatches_its_open_rollups_and_every_row_under_one() {
        let board = [
            "gs-4\t- [ ] chore(stage): meet the dev stage standard",
            "gs-18\t- [ ] fix: the menu #of/GS-4 #size/s",
            "gs-19\t- [ ] feat: a grandchild #of/gs-18",
            "gs-20\t- [ ] feat: no parent",
            "gs-21\t- [x] chore(ui): meet the beta stage standard",
            "gs-22\t- [ ] feat: under a closed rollup #of/gs-21",
            "gs-23\t- [ ] chore(stage): meet the Dev stage standard",
            "gs-24\tchore(a): meet the dev stage standards, no box",
        ]
        .join("\n");
        assert_eq!(draft_scope(&board), ["gs-4", "gs-18", "gs-19", "gs-24"]);
        // NEGATIVE CONTROL: a row's last parent wins, so one moved off the rollup leaves the scope,
        // and a board with no rollup scopes nothing.
        let moved = format!("{board}\ngs-18\t- [ ] fix: the menu #of/gs-20");
        assert_eq!(draft_scope(&moved), ["gs-4", "gs-24"]);
        assert!(draft_scope("gs-1\t- [ ] feat: x #of/gs-2\n").is_empty());
        assert!(draft_scope("").is_empty());
    }

    #[test]
    fn an_item_s_cause_is_its_first_cause_tag_else_the_fallback() {
        let cause = |j: &str| item_cause(json::parse(j).as_ref(), "pr-x-1");
        assert_eq!(
            cause(r#"{"tags":"red cause:disk-full cause:b"}"#),
            "cause-disk-full"
        );
        assert_eq!(cause(r#"{"tags":"cause:oom"}"#), "cause-oom");
        assert_eq!(cause(r#"{"tags":"cause: because:x cause:y"}"#), "cause-y");
        // NEGATIVE CONTROL: a cause glued to another word, no tags, tags not a string or an item
        // that does not read all key by the fallback.
        assert_eq!(cause(r#"{"tags":"because:x"}"#), "pr-x-1");
        assert_eq!(cause(r#"{"slug":"a"}"#), "pr-x-1");
        assert_eq!(cause(r#"{"tags":["cause:x"]}"#), "pr-x-1");
        assert_eq!(cause("not json"), "pr-x-1");
    }
}
