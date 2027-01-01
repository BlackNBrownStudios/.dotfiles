//! The priority of a row and the rows a task names: what an add reads off the board.

use super::board::{self, Board};
use super::story::{board_all, board_feed, call, feed_row, Notes};
use super::{hold, store};
use agent_core::priority;
use fleet_base::json;
use std::collections::BTreeSet;
use std::path::Path;

// ---------------------------------------------------------------------------------------------
// Priority

/// board_row_priority: the open row's priority as the feed reads it, or `default` when notes cannot say.
pub fn board_row_priority(n: &dyn Notes, project: &str, id: &str, default: &str) -> String {
    board_feed(n, id)
        .and_then(|f| feed_row(&f, project, id))
        .and_then(|r| r.at("priority").as_str().map(String::from))
        .filter(|p| priority::is_word(p))
        .unwrap_or_else(|| default.to_string())
}

/// row_prio_write: put the item's new priority on its board row through notes, so the row the queue order
/// reads says it too. An item with no row has only its own line; a failed write names the command to run.
pub fn row_prio_write(n: &dyn Notes, file: &str, prio: &str) -> Option<String> {
    let row = hold::item_row(file);
    if row.is_empty() {
        return None;
    }
    let (hint, ok) = n.gate(
        &row,
        &hold::head(file, "profile"),
        &hold::head(file, "owner"),
        &[prio.to_string()],
    );
    (!ok).then(|| {
        format!(
            "agent-queue: board row {} still has its old priority, which the queue order reads: {hint}",
            row.split_once(':').map_or(row.as_str(), |(_, k)| k)
        )
    })
}

/// One `notes board --json --id` read of the rows a listing needs: those its active items work, whose
/// priority the order takes, and those its queued items take, whose gates hold them (gate::Taken). Only
/// those rows are asked for: the whole board was past the kernel's argument limit.
pub struct RowsRead {
    /// The `<board>:<id>` of each row an item in the listed states works.
    worked: Vec<String>,
    /// The feed parsed, and as notes printed it; none when no row was asked for or notes cannot answer.
    feed: Option<(json::Value, String)>,
}

impl RowsRead {
    /// The rows the items in `states` (done aside) work and the row ids `taken`, in one call.
    pub fn read(n: &dyn Notes, dir: &Path, states: &[&str], taken: &[String]) -> Self {
        let worked = worked_rows(dir, states);
        let ids: BTreeSet<&str> = worked
            .iter()
            .filter_map(|k| k.rsplit(':').next())
            .chain(taken.iter().map(String::as_str))
            .filter(|id| !id.is_empty())
            .collect();
        let mut args = vec!["board", "--json"];
        for id in &ids {
            args.extend(["--id", id]);
        }
        let out = (!ids.is_empty()).then(|| call(n, "", &args));
        let feed = out
            .filter(|(rc, _)| *rc == 0)
            .and_then(|(_, out)| Some((json::parse(&out)?, out)));
        RowsRead { worked, feed }
    }

    /// `{"<board>:<id>": priority}` of each open row worked. An untagged row reads as the feed gives it.
    pub fn prios(&self) -> Option<String> {
        let (feed, _) = self.feed.as_ref()?;
        Some(prio_object(feed, &self.worked))
    }

    /// The rows read, as the gates read them.
    pub fn board(&self) -> Option<Board> {
        self.feed.as_ref().map(|(v, _)| board::of_value(v))
    }

    /// What notes printed, which item-list --order writes to its --feed for a listing's sizes
    /// (sizing_join) to reuse.
    pub fn text(&self) -> Option<&str> {
        self.feed.as_ref().map(|(_, t)| t.as_str())
    }
}

/// The `<board>:<id>` of each row an item in `states` (done aside) names as its `row:` or `from:`, sorted,
/// each once.
fn worked_rows(dir: &Path, states: &[&str]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for st in states
        .iter()
        .filter(|s| matches!(**s, "queued" | "running" | "review"))
    {
        for f in store::items_in(&dir.join(st)) {
            let Ok(text) = std::fs::read(&f) else {
                continue;
            };
            let text = String::from_utf8_lossy(&text);
            for line in text.split('\n').take_while(|l| *l != "---") {
                let Some(v) = line
                    .strip_prefix("row:")
                    .or_else(|| line.strip_prefix("from:"))
                else {
                    continue;
                };
                let v = v.trim_start_matches(' ');
                let v = v.strip_prefix("board:").unwrap_or(v);
                let v = v.trim_end_matches([' ', '\t', '\r']);
                if v.contains(':') {
                    keys.push(v.to_string());
                }
            }
        }
    }
    keys.sort();
    keys.dedup();
    keys
}

/// `{"<board>:<id>": priority}` of the open or started rows of `keys` the feed gives a priority word; a
/// row the feed repeats takes its last. A row more urgent work waits on orders at that work's priority,
/// the feed's `lifted.prio`, never its own tag's (ar-10390).
fn prio_object(feed: &json::Value, keys: &[String]) -> String {
    let mut found: Vec<(String, String)> = Vec::new();
    for r in feed.at("rows").items() {
        let (Some(project), Some(id)) = (r.at("project").as_str(), r.at("id").as_str()) else {
            continue;
        };
        let key = format!("{project}:{id}");
        let open = matches!(r.at("state").as_str(), Some("open" | "doing"));
        let lift = r.at("lifted").at("prio").as_str();
        let Some(p) = lift
            .or(r.at("priority").as_str())
            .filter(|p| priority::is_word(p))
        else {
            continue;
        };
        if !open || !keys.contains(&key) {
            continue;
        }
        match found.iter_mut().find(|(k, _)| *k == key) {
            Some(e) => e.1 = p.to_string(),
            None => found.push((key, p.to_string())),
        }
    }
    format!(
        "{{{}}}",
        found
            .iter()
            .map(|(k, v)| format!("{}:{}", json::quote(k), json::quote(v)))
            .collect::<Vec<_>>()
            .join(",")
    )
}

// ---------------------------------------------------------------------------------------------
// Rows a task names

/// The row ids a text names: `<2-4 letters>-<digits>` not glued to a longer word, lower case, each once,
/// the first eight.
fn named_ids(text: &str) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for line in text.split('\n') {
        let cs: Vec<char> = line.chars().collect();
        // `pos` is where the last match ended: a boundary character is consumed with its id, so the
        // next id starts after `pos` unless it opens the line.
        let (mut pos, mut s) = (0, 0);
        while s <= cs.len() {
            let valid =
                s == 0 || (s > pos && !cs[s - 1].is_ascii_alphanumeric() && cs[s - 1] != '-');
            let mut j = s;
            while valid && j < cs.len() && cs[j].is_ascii_alphabetic() {
                j += 1;
            }
            let mut k = j + 1;
            if valid
                && (2..=4).contains(&(j - s))
                && cs.get(j) == Some(&'-')
                && cs.get(k).is_some_and(char::is_ascii_digit)
            {
                while k < cs.len() && cs[k].is_ascii_digit() {
                    k += 1;
                }
                let id: String = cs[s..k].iter().collect::<String>().to_ascii_lowercase();
                if !ids.contains(&id) {
                    ids.push(id);
                }
                (pos, s) = (k, k);
                continue;
            }
            s += 1;
        }
    }
    ids.truncate(8);
    ids
}

/// What takes_warn is told: the add's own values.
#[derive(Default)]
pub struct Names<'a> {
    pub plan: &'a str,
    pub from: &'a str,
    pub title: &'a str,
    pub text: &'a str,
    pub story_row: &'a str,
    pub row: &'a str,
    pub epic: &'a str,
    pub takes: &'a str,
}

/// takes_warn: an add that names an open board row (never an epic: its landing must not close one, ar-10697) in its title or task, and links it neither as its row nor in
/// `takes:`, says so: its landing would not close that row (ar-6921). Only an add by a human or a session.
pub fn takes_warn(n: &dyn Notes, a: &Names) -> Vec<String> {
    if !a.plan.is_empty() || !n.present() {
        return Vec::new();
    }
    let by_hand = a.from == "human"
        || a.from == "session"
        || a.from.starts_with("item:")
        || a.from.starts_with("ask:");
    if !by_hand {
        return Vec::new();
    }
    let ids = named_ids(&format!("{}\n{}\n", a.title, a.text));
    if ids.is_empty() {
        return Vec::new();
    }
    let Some(feed) = board_all(n) else {
        return Vec::new();
    };
    let taken: Vec<&str> = a
        .takes
        .split_whitespace()
        .map(|w| w.rsplit(':').next().unwrap_or(w))
        .collect();
    ids.iter()
        .filter(|id| {
            ![a.story_row, a.row, a.epic].contains(&id.as_str()) && !taken.contains(&id.as_str())
        })
        .filter(|id| {
            feed.at("rows").items().iter().any(|r| {
                r.at("id").as_str() == Some(id)
                    && r.at("state").as_str() == Some("open")
                    && !agent_core::rows::is_epic(r.at("type").as_str())
            })
        })
        .map(|id| {
            format!(
                "agent-queue: task names open row {id}; pass --takes {id} if this work closes it"
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::storytest::Fake;
    use crate::queue::writers::fixture::{done, item, world};
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_rows_priority_is_the_feeds_when_it_is_a_word() {
        let feed = |p: &str| {
            format!(
                r#"{{"rows":[{{"id":"ar-7","project":"ar","state":"doing","priority":"{p}"}}]}}"#
            )
        };
        let n = Fake::new(&[("--id ar-7", 0, &feed("urgent"))]);
        assert_eq!(board_row_priority(&n, "ar", "ar-7", "high"), "urgent");
        let n = Fake::new(&[("--id ar-7", 0, &feed("loud"))]);
        assert_eq!(board_row_priority(&n, "ar", "ar-7", "high"), "high");
        let n = Fake::new(&[("--id ar-7", 1, "")]);
        assert_eq!(board_row_priority(&n, "ar", "ar-7", "high"), "high");
        assert_eq!(board_row_priority(&n, "ar", "ar-8", "low"), "low");
    }

    #[test]
    fn an_items_new_priority_goes_on_its_row_and_a_failure_names_the_command() {
        let s = Scratch::new("prio-write");
        let w = world(&s);
        let with = item(
            &w,
            "queued",
            "a",
            "row: ar:ar-7\nprofile: home\nowner: agent\n",
        );
        let none = item(&w, "queued", "b", "");
        let n = Fake::new(&[]);
        assert_eq!(row_prio_write(&n, &with, "low"), None);
        assert_eq!(n.gated.borrow().as_slice(), ["ar:ar-7 home agent low"]);
        assert_eq!(row_prio_write(&n, &none, "low"), None);
        assert_eq!(n.gated.borrow().len(), 1, "no row, no write");
        let mut n = Fake::new(&[]);
        n.gate_ok = false;
        assert_eq!(
            row_prio_write(&n, &with, "low").unwrap(),
            "agent-queue: board row ar-7 still has its old priority, which the queue order reads: notes ptask tag ar:ar-7"
        );
    }

    #[test]
    fn the_row_priorities_are_one_read_of_the_rows_the_live_items_work() {
        let s = Scratch::new("row-prios");
        let w = world(&s);
        item(&w, "queued", "a", "row: ar:ar-7\n");
        item(&w, "running", "b", "from: board:ar:ar-8\n");
        item(&w, "queued", "c", "row: ar:ar-7\n");
        item(&w, "queued", "d", "row: none\n");
        done(&w, "e", "ok", "row: ar:ar-1\n");
        let feed = r#"{"rows":[
            {"id":"ar-8","project":"ar","state":"open","priority":"low","lifted":{"prio":"high","by":"ar-9"}},
            {"id":"ar-7","project":"ar","state":"doing","priority":"urgent"},
            {"id":"ar-9","project":"ar","state":"open","priority":"high"},
            {"id":"ar-7","project":"other","state":"open","priority":"high"},
            {"id":"ar-6","project":"ar","state":"done","priority":"high"}]}"#;
        let n = Fake::new(&[("board --json", 0, feed)]);
        let taken = ["ar-9".to_string(), "ar-7".to_string()];
        let read = RowsRead::read(&n, &w.dir, &["queued", "running", "done"], &taken);
        assert_eq!(
            read.prios().unwrap(),
            r#"{"ar:ar-8":"high","ar:ar-7":"urgent"}"#,
            "a lifted row at its lift"
        );
        assert_eq!(read.text(), Some(feed), "the feed it read, whole");
        assert_eq!(read.board().unwrap().rows.len(), 5, "the gates' rows");
        assert_eq!(
            n.count("|board --json --id ar-7 --id ar-8 --id ar-9"),
            1,
            "both sets in one read, each id once: {:?}",
            n.calls
        );
        assert_eq!(
            RowsRead::read(&n, &w.dir, &["done"], &[]).prios(),
            None,
            "done items work no row"
        );
        let down = Fake::new(&[("board", 1, "")]);
        let read = |n: &Fake| RowsRead::read(n, &w.dir, &["queued"], &[]);
        assert_eq!(read(&down).prios(), None);
        assert!(
            read(&down).board().is_none(),
            "an unread board, never an empty one"
        );
        let empty = Fake::new(&[("board", 0, r#"{"rows":[]}"#)]);
        assert_eq!(read(&empty).prios().unwrap(), "{}");
        // ar-4885: a #normal row is normal, the queue's own word, never mapped to high.
        let normal =
            r#"{"rows":[{"id":"ar-7","project":"ar","state":"open","priority":"normal"}]}"#;
        let n = Fake::new(&[("board", 0, normal)]);
        assert_eq!(read(&n).prios().unwrap(), r#"{"ar:ar-7":"normal"}"#);
    }

    #[test]
    fn the_rows_a_task_names_are_ids_not_glued_to_a_word() {
        assert_eq!(
            named_ids("see ar-12, UCP-3 and x-9, abcde-4 (ar-12) fooxar-1 -ar-7 ar-5\nhc-77:"),
            ["ar-12", "ucp-3", "ar-5", "hc-77"]
        );
        assert_eq!(named_ids("ar-1 ar-2"), ["ar-1", "ar-2"]);
        assert_eq!(named_ids("(ar-1)"), ["ar-1"]);
        let many: String = (10..30).map(|i| format!("ar-{i} ")).collect();
        assert_eq!(named_ids(&many).len(), 8);
    }

    #[test]
    fn a_task_that_names_an_open_row_it_does_not_take_is_told_so() {
        let feed = r#"{"rows":[{"id":"ar-1","state":"open"},{"id":"ar-2","state":"open"},
            {"id":"ar-3","state":"open"},{"id":"ar-4","state":"open"},{"id":"ar-5","state":"doing"},{"id":"ar-6","state":"done"}]}"#;
        let n = Fake::new(&[("board --json", 0, feed)]);
        let names = Names {
            from: "human",
            title: "ar-1 ar-2 ar-3 ar-4 ar-5 ar-6 ar-7",
            story_row: "ar-1",
            row: "ar-2",
            epic: "ar-3",
            ..Names::default()
        };
        assert_eq!(
            takes_warn(&n, &names),
            ["agent-queue: task names open row ar-4; pass --takes ar-4 if this work closes it"]
        );
        let taken = Names {
            takes: "ar:ar-4",
            ..names
        };
        assert!(takes_warn(&n, &taken).is_empty(), "a taken row is linked");
        let n = Fake::new(&[("board --json", 0, feed)]);
        let by = |from: &'static str, plan: &'static str| {
            takes_warn(
                &n,
                &Names {
                    from,
                    plan,
                    title: "ar-4",
                    ..Names::default()
                },
            )
            .len()
        };
        assert_eq!(
            (by("session", ""), by("item:x", ""), by("ask:x", "")),
            (1, 1, 1)
        );
        assert_eq!(
            (by("auto:x", ""), by("human", "p.md"), by("", "")),
            (0, 0, 0)
        );
        let down = Fake::new(&[("board", 1, "")]);
        assert!(takes_warn(
            &down,
            &Names {
                from: "human",
                title: "ar-4",
                ..Names::default()
            }
        )
        .is_empty());
    }
}
