//! Reads of a board row and a queue item: which rows a draft project's board dispatches, the cause
//! an ask about an item is keyed by, the pending ask an item waits on, and whether its board row can
//! carry that wait.
//!
//! Its `fleet-dispatch store` ops (cli.rs routes each call to this table):
//! item-cause --fallback KEY              an item's JSON -> the cause an ask about it is keyed by (adopt.sh, settle.sh)
//! item-ask SLUG --item JSON             `agent-ask list --all --open` rows -> the tag of the ask it waits on (settle.sh item_ask)
//! row-carries --item JSON               the queued items, JSON lines -> exit 0 when the item's row can carry its wait (settle.sh row_carries)

use super::key_text;
use super::op::{text_out, verdict, Ops};
use crate::call::{emit, need};
use crate::json::{self, Value};

/// The ids a draft project's board (`<id>\t<row text>` lines) dispatches, in board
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
pub(super) fn strip_box(row: &str) -> &str {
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

/// `item-ask`: the tag (`<id>[=<option>[+<option>]]`) of the pending ask the item `slug` waits on,
/// from `agent-ask list --all --open` rows: the newest one filed for it (the task cell), else the one
/// its `ask:` names, else the newest one with no task that one of its `sessions:` asked (an ask's
/// first `claude_session:`). Empty when none. An untagged ask counts because a run that posts without
/// `--task` is still blocked on it: ar-4229's green PR was given a lander while ask yaEAMh, which an
/// earlier run of it posted, still held the merge (2026-11-23, ar-4892). The ask's project is not
/// compared: a run files under its cwd's project (yaEAMh is home-config) while a dotfiles item is
/// agent-runtime. The tag holds the first word of every option the ask offers, since any answer the
/// human gives is the decision the run stopped for, so an item held on it wakes on any of them (hold
/// included, to hear it). The row it goes back to is gated on the releasing options only:
/// agent-queue board_tag drops a wait option like hold, so a row never restarts on hold (ar-9073).
pub fn item_ask(slug: &str, item: &Value, asks: &str) -> String {
    let own = key_text(item, "ask");
    let sessions = key_text(item, "sessions");
    let (mut filed, mut at) = (String::new(), "");
    let (mut run, mut run_at) = (String::new(), "");
    let mut named = String::new();
    for row in asks.lines() {
        let cells: Vec<&str> = row.split('\t').collect();
        let cell = |n: usize| cells.get(n).copied().unwrap_or("");
        let (id, task, created, asker) = (cell(0), cell(7), cell(11), cell(15));
        if id.is_empty() {
            continue;
        }
        let options: Vec<&str> = cell(6)
            .split('|')
            .filter_map(|o| o.split(' ').next())
            .filter(|w| !w.is_empty())
            .collect();
        let tag = match options.is_empty() {
            true => id.to_string(),
            false => format!("{id}={}", options.join("+")),
        };
        if task == slug && created >= at {
            (filed, at) = (tag.clone(), created);
        }
        let ran = !asker.is_empty() && sessions.split(' ').any(|s| s == asker);
        if task.is_empty() && ran && created >= run_at {
            (run, run_at) = (tag.clone(), created);
        }
        if id == own {
            named = tag;
        }
    }
    [filed, named, run]
        .into_iter()
        .find(|t| !t.is_empty())
        .unwrap_or_default()
}

/// `row-carries`: whether the item's board row can carry its wait on the human: it has a row (`row:`
/// or a `from: board:`), no work a new item would lose (a PR, a pushed `branch:`, a `salvage:`), and
/// no queued item (`queued`, one JSON a line) is `after:` it. An item with no slug, or a line that does
/// not read, carries none. Followers count because agent-queue return takes every queued follower back
/// to its own row with the root (chain_of), and a returned root closes cancelled, which reads as a dead
/// `after:` hold for any follower left behind; so an item with followers waits queued on the ask, where
/// it stays open and touches no other item (ar-8774: P83 ended on its own ask and returned P7r, P8r and
/// P42r, whose rows only follow it).
pub fn row_carries(item: &Value, queued: &str) -> bool {
    let slug = key_text(item, "slug");
    let lost = ["pr", "branch", "salvage"]
        .iter()
        .any(|k| !key_text(item, k).is_empty());
    let rowed = !key_text(item, "row").is_empty() || key_text(item, "from").starts_with("board:");
    let free = queued.lines().filter(|l| !l.trim().is_empty()).all(|l| {
        json::parse(l).is_some_and(|q| !key_text(&q, "after").split([' ', ',']).any(|a| a == slug))
    });
    !slug.is_empty() && !lost && rowed && free
}

pub(crate) const OPS: &Ops = &[
    ("item-cause", &["--fallback"], 0, |c| {
        let fallback = need(c, "--fallback")?;
        let item = json::parse(c.stdin_text()?.trim());
        emit(item_cause(item.as_ref(), fallback));
        Ok(0)
    }),
    ("item-ask", &["--item"], 1, |c| {
        let slug = c.words.first().ok_or("item-ask: no slug")?;
        let item = json::parse(need(c, "--item")?).unwrap_or(Value::Null);
        Ok(text_out(&item_ask(slug, &item, &c.stdin_text()?)))
    }),
    ("row-carries", &["--item"], 0, |c| {
        let item = json::parse(need(c, "--item")?).unwrap_or(Value::Null);
        Ok(verdict(row_carries(&item, &c.stdin_text()?)))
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
    fn an_item_waits_on_the_newest_ask_filed_for_it_else_its_own_else_its_run_s() {
        // id, options, task, created, claude session: the cells the op reads.
        let row = |id: &str, options: &str, task: &str, at: &str, sid: &str| {
            format!("{id}\tgate\tp\t\t\t\t{options}\t{task}\t\t\t\t{at}\t\t\t\t{sid}\n")
        };
        let item = json::parse(r#"{"ask":"mine","sessions":"s1 s2"}"#).unwrap_or(Value::Null);
        let run = row("run", "go", "", "2026-01-04", "s2");
        let mine = row("mine", "", "", "2026-01-03", "");
        let filed = row("old", "a b|c", "fix", "2026-01-01", "")
            + &row("new", "retry again|close it", "fix", "2026-01-02", "");
        let all = format!("{filed}{mine}{run}");
        assert_eq!(item_ask("fix", &item, &all), "new=retry+close");
        assert_eq!(item_ask("fix", &item, &format!("{mine}{run}")), "mine");
        assert_eq!(item_ask("fix", &item, &run), "run=go");
        // NEGATIVE CONTROL: another item's ask, another run's, no rows and no item match nothing.
        let other =
            row("x", "go", "else", "2026-01-05", "s2") + &row("y", "go", "", "2026-01-06", "s9");
        assert_eq!(item_ask("fix", &item, &other), "");
        assert_eq!(item_ask("fix", &item, "\n"), "");
        assert_eq!(item_ask("fix", &Value::Null, &run), "");
    }

    #[test]
    fn a_row_carries_the_wait_of_an_item_that_would_lose_nothing_and_has_no_follower() {
        let carries = |item: &str, queued: &str| {
            row_carries(&json::parse(item).unwrap_or(Value::Null), queued)
        };
        let queued = "{\"slug\":\"b\",\"after\":\"x, ab\"}\n{\"slug\":\"c\"}\n";
        assert!(carries(r#"{"slug":"a","row":"r1"}"#, queued));
        assert!(carries(r#"{"slug":"a","from":"board:p:r1","pr":""}"#, ""));
        // NEGATIVE CONTROL: no row, work a new item would lose, a follower, no slug or a queue
        // line that does not read.
        assert!(!carries(r#"{"slug":"a","from":"item:z"}"#, queued));
        for lost in ["pr", "branch", "salvage"] {
            assert!(!carries(
                &format!(r#"{{"slug":"a","row":"r1","{lost}":"v"}}"#),
                ""
            ));
        }
        assert!(!carries(r#"{"slug":"x","row":"r1"}"#, queued));
        assert!(!carries(r#"{"row":"r1"}"#, ""));
        assert!(!carries(r#"{"slug":"a","row":"r1"}"#, "not json\n"));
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
