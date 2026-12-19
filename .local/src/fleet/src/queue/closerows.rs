//! The rows an item closed ok closes, as store ops that cmd_move, set's `link` and settle's reclose
//! call:
//!
//! `close-row --slug <s> --file <item> [--linked]`: an item closed ok with no PR closes its row, the
//! item as proof: its session's close is the claim, as the merge is for an item with a PR (agent-land,
//! or fleet-dispatch close_row when its session died first), and a row left started reads as an
//! orphan. A row already closed (a doc kind closes its own with doc: proof) is left as it is; a parent
//! with open children is un-started (rowparent); any other failed close warns unless the board shows
//! the row closed. A row another active item names closes with the last of them, as agent-land's
//! row_worker and fleet-dispatch's close_row leave it (ar-1793; ar-6417: two after-merge applies
//! shared hc-1258, the first closed it under the second). With `--linked` (set's link gave the done
//! item this row after it closed), an item with a PR closes it too: done ok with a PR means merged,
//! and its landing found no row to close.
//!
//! `close-plan-rows --slug <s> --file <item>`: an item closed ok on a plan with nothing left to run
//! closes the plan's `rows:` line (plans::rows_due), its PR or the item as proof. agent-land closes
//! them after it ticks the last phase, which is after its move, so this closes the rows of a last
//! phase it never landed: other work landed it, and its session or settle_landed closed the item
//! (ar-6517: db-613 stayed started over a finished plan). A row another active item works (its row or
//! takes) closes with that item, and a row reopened since the plan's last tick is new work.
//!
//! Each prints `<slug>: board row <id> closed` per row it closed, which settle's reclose reads, and
//! warns on stderr with the notes command that closes a row it left open. Exit: 0; 64 a bad call;
//! 75 the lock was busy.

use super::addcheck::reopened;
use super::items::header_last;
use super::owners::Item;
use super::rowparent;
use super::setrows::{items, takes_feed};
use super::story::{self, last_line, Notes};
use crate::call::{emit, Call};
use crate::json::{self, Value};
use crate::{clock, ere, plans};
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;

pub(crate) const OPS: [(&str, &[&str]); 2] = [
    ("close-row", &["--slug", "--file", "--linked", "--held"]),
    ("close-plan-rows", &["--slug", "--file", "--held"]),
];

pub(crate) fn run(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let (slug, file) = (c.need("--slug")?, c.need("--file")?);
    let head = header_last(file).unwrap_or_default();
    let active = items(c)?;
    let said = if c.op == "close-row" {
        close_row(
            n,
            slug,
            &head,
            c.flag("--linked").is_some(),
            active.as_deref(),
        )
    } else {
        let home = std::env::var("HOME").unwrap_or_default();
        close_plan_rows(n, slug, &head, &home, active.as_deref())
    };
    for line in said {
        match line {
            Ok(l) => emit(&l),
            Err(l) => eprintln!("{l}"),
        }
    }
    Ok(0)
}

/// One line a closer says: `Ok` for stdout, `Err` for a warning on stderr.
type Said = Vec<Result<String, String>>;

/// `key` of an item header, or "".
fn kv<'a>(head: &'a HashMap<String, String>, key: &str) -> &'a str {
    head.get(key).map_or("", String::as_str)
}

/// The item's `<board>:<key>`: its `row:`, else the board row it was promoted from (`from: board:`).
fn item_row(head: &HashMap<String, String>) -> String {
    match kv(head, "row") {
        "" => kv(head, "from")
            .strip_prefix("board:")
            .unwrap_or("")
            .to_string(),
        r => r.to_string(),
    }
}

/// `notes [--profile <p>] <rest>` as the hint a warning ends with.
fn hint(prof: &str, rest: &str) -> String {
    let p = if prof.is_empty() {
        String::new()
    } else {
        format!("--profile {prof} ")
    };
    format!("notes {p}{rest}")
}

/// The notes words before a `ptask` verb: `[--profile <p>] ptask <board> [--owner agent]`.
fn ptask<'a>(prof: &'a str, board: &'a str, agent: bool) -> Vec<&'a str> {
    let mut w = Vec::new();
    if !prof.is_empty() {
        w.extend(["--profile", prof]);
    }
    w.extend(["ptask", board]);
    if agent {
        w.extend(["--owner", "agent"]);
    }
    w
}

fn close_row(
    n: &dyn Notes,
    slug: &str,
    head: &HashMap<String, String>,
    linked: bool,
    active: Option<&[Item]>,
) -> Said {
    let row = item_row(head);
    let (prof, owner) = (kv(head, "profile"), kv(head, "owner"));
    let pr = if linked { "" } else { kv(head, "pr") };
    if row.is_empty() || !pr.is_empty() {
        return Vec::new();
    }
    let agent = matches!(owner, "" | "agent");
    let flag = if agent { "--owner agent" } else { "" };
    let (board, key) = row.split_once(':').unwrap_or((&row, &row));
    let done_hint = hint(
        prof,
        &format!("ptask {board} {flag} done {key} --proof item:{slug}"),
    );
    // The item is in done/ by now, so every active item naming the row is another one, a --repeat
    // rerun under the same slug included (fleet-dispatch close_row tells that by file).
    let Some(active) = active else {
        return vec![Err(format!("agent-queue: {slug} is done, but the queue could not be read, so its board row {key} on {board} is left open: {done_hint}"))];
    };
    let lower = row.to_lowercase();
    if let Some(other) = active.iter().find(|i| i.row.to_lowercase() == lower) {
        return vec![Ok(format!(
            "{slug}: board row {key} left open, {} still works it",
            other.slug
        ))];
    }
    // A row handed back to the human since the item started (ptask owner <id> human) is the
    // human's now: `done` by id finds it whoever owns it, so closing it would tick the human's row
    // on an agent item's say-so (ar-8755). A feed that does not read leaves the row open too.
    if agent {
        match live_owner(n, board, key, prof).as_deref() {
            Some("human") => {
                return vec![Ok(format!("{slug}: board row {key} left open, the human owns it now"))]
            }
            Some("unread") => {
                return vec![Err(format!("agent-queue: {slug} is done, but notes board --json did not read, so board row {key} on {board} is left open: {}", hint(prof, &format!("ptask {board} --owner agent done {key} --proof item:{slug}"))))]
            }
            _ => {}
        }
    }
    let words = ptask(prof, board, agent);
    let proof = format!("item:{slug}");
    let mut args = words.clone();
    args.extend(["done", key, "--proof", &proof]);
    let (rc, out) = story::merged(n, "", &args);
    if rc == 0 {
        return vec![Ok(format!("{slug}: board row {key} closed"))];
    }
    if let Some(line) = rowparent::unstart(n, slug, key, &out, &words) {
        return vec![Ok(line)];
    }
    if !still_open(n, &words, key) {
        return Vec::new();
    }
    vec![Err(format!("agent-queue: {slug} is done, but its board row {key} on {board} may still be open ({}): {done_hint}", last_line(&out)))]
}

/// The owner (`agent` or `human`) of the open or started row `key` on `board` in the board feed now;
/// none when the feed holds no such row, `unread` when notes failed.
fn live_owner(n: &dyn Notes, board: &str, key: &str, prof: &str) -> Option<String> {
    let (rc, out) = story::call(n, prof, &["board", "--json", "--id", key]);
    if rc != 0 {
        return Some("unread".into());
    }
    let feed = json::parse(&out).unwrap_or(Value::Null);
    takes_feed(&feed, board, key).map(|(_, owner)| owner)
}

/// Whether the board may still hold row `key` open after a close that failed: quiet only when the
/// board reads and its open rows no longer hold this one, by id (lv-9 is not lv-90). Every release:
/// a row aimed past the open one is still open, and promote queues one (ar-7282).
fn still_open(n: &dyn Notes, words: &[&str], key: &str) -> bool {
    let short = key.split_once('-').is_some_and(|(a, d)| {
        (2..=4).contains(&a.len()) && a.bytes().all(|b| b.is_ascii_lowercase()) && ere::digits(d)
    });
    let id = if short {
        format!("id:{key}")
    } else {
        key.to_string()
    };
    let mut args = words.to_vec();
    args.extend(["list", "--all"]);
    let (rc, out) = story::call(n, "", &args);
    rc != 0 || has_word(&out, &id)
}

/// `grep -wF <w>`: `w` in `text` with no word character on either side.
fn has_word(text: &str, w: &str) -> bool {
    !w.is_empty()
        && text.match_indices(w).any(|(i, _)| {
            let before = text[..i].chars().next_back();
            let after = text[i + w.len()..].chars().next();
            !before.is_some_and(ere::word_char) && !after.is_some_and(ere::word_char)
        })
}

fn close_plan_rows(
    n: &dyn Notes,
    slug: &str,
    head: &HashMap<String, String>,
    home: &str,
    active: Option<&[Item]>,
) -> Said {
    let plan = match kv(head, "plan") {
        "" => return Vec::new(),
        p => plans::canon(p, home),
    };
    let Some(ids) = plans::rows_due(&plan) else {
        return Vec::new();
    };
    let proof = match kv(head, "pr").split(' ').next().unwrap_or("") {
        "" => format!("item:{slug}"),
        pr => format!("pr:{pr}"),
    };
    let (rc, out) = story::call(n, "", &["board", "--json"]);
    let Some(active) = active.filter(|_| rc == 0) else {
        return vec![Err(format!("agent-queue: {slug} closed the last phase of {plan}, but the board or the queue could not be read, so its rows are left open: {}", ids.join(" ")))];
    };
    let feed = json::parse(&out).unwrap_or(Value::Null);
    // A row reopened since the plan's last tick (the plan file's mtime) is new work, not this plan's.
    let finished = std::fs::metadata(&plan).map_or(String::new(), |m| clock::local_is(m.mtime()));
    let mut said = Vec::new();
    for id in &ids {
        let rows = feed.at("rows").items();
        let mut hits = rows.iter().filter(|r| r.at("id").as_str() == Some(id));
        let (Some(hit), None) = (hits.next(), hits.next()) else {
            continue;
        };
        let text = |k: &str| hit.at(k).as_str().unwrap_or("").to_string();
        let (prof, proj, owner) = (text("profile"), text("project"), text("owner"));
        let row = format!("{proj}:{id}");
        let worked = active
            .iter()
            .any(|i| i.row.to_lowercase() == row || i.takes.split_whitespace().any(|t| t == id));
        if worked
            || reopened(&row, &finished, &prof, clock::now(), |a| {
                story::call(n, "", a)
            }) != 1
        {
            continue;
        }
        let agent = owner == "agent";
        let mut args = ptask(&prof, &proj, agent);
        args.extend(["done", id, "--proof", &proof]);
        if story::call(n, "", &args).0 == 0 {
            said.push(Ok(format!("{slug}: board row {id} closed")));
        } else {
            let flag = if agent { "--owner agent" } else { "" };
            let cmd = hint(
                &prof,
                &format!("ptask {proj} {flag} done {id} --proof {proof}"),
            );
            said.push(Err(format!("agent-queue: {slug} closed the last phase of {plan}, but its row {id} on {proj} did not close: {cmd}")));
        }
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::storytest::Fake;
    use crate::test_util::{write, Scratch};

    fn head(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn item(slug: &str, row: &str, takes: &str) -> Item {
        let text = format!("slug: {slug}\nrow: {row}\ntakes: {takes}\n---\nx\n");
        Item::parse("running", &text).unwrap()
    }

    #[test]
    fn close_row_closes_an_agent_row_with_the_item_as_proof() {
        let n = Fake::new(&[]);
        let h = head(&[("row", "ar:ar-7"), ("profile", "p")]);
        let said = close_row(&n, "s", &h, false, Some(&[]));
        assert_eq!(said, vec![Ok("s: board row ar-7 closed".to_string())]);
        assert!(n.saw("|--profile p ptask ar --owner agent done ar-7 --proof item:s"));
        assert!(n.saw("p|board --json --id ar-7"));
    }

    #[test]
    fn close_row_leaves_a_row_with_a_pr_another_item_or_the_human() {
        let n = Fake::new(&[]);
        let pr = head(&[("row", "ar:ar-7"), ("pr", "o/r#1")]);
        assert!(close_row(&n, "s", &pr, false, Some(&[])).is_empty());
        assert!(n.calls.borrow().is_empty());
        let other = [item("t", "AR:ar-7", "")];
        let said = close_row(
            &n,
            "s",
            &head(&[("from", "board:ar:ar-7")]),
            false,
            Some(&other),
        );
        assert_eq!(
            said,
            vec![Ok(
                "s: board row ar-7 left open, t still works it".to_string()
            )]
        );
        let feed = r#"{"rows":[{"project":"ar","id":"ar-7","state":"open","owner":"human"}]}"#;
        let n = Fake::new(&[("board --json", 0, feed)]);
        let said = close_row(&n, "s", &pr, true, Some(&[]));
        assert_eq!(
            said,
            vec![Ok(
                "s: board row ar-7 left open, the human owns it now".to_string()
            )]
        );
        assert!(!n.saw(" done "));
        let said = close_row(&Fake::new(&[]), "s", &pr, true, None);
        assert!(
            matches!(&said[..], [Err(e)] if e.ends_with("notes ptask ar --owner agent done ar-7 --proof item:s"))
        );
    }

    #[test]
    fn close_row_warns_only_while_the_board_still_lists_the_row() {
        let h = head(&[("row", "ar:ar-7"), ("owner", "human")]);
        let n = Fake::new(&[(" done ", 1, "no\nrefused"), ("list --all", 0, "ar-70 x")]);
        assert!(close_row(&n, "s", &h, false, Some(&[])).is_empty());
        assert!(!n.saw("board --json"));
        let n = Fake::new(&[
            (" done ", 1, "no\nrefused"),
            ("list --all", 0, "x id:ar-7 y"),
        ]);
        let said = close_row(&n, "s", &h, false, Some(&[]));
        assert_eq!(said, vec![Err("agent-queue: s is done, but its board row ar-7 on ar may still be open (refused): notes ptask ar  done ar-7 --proof item:s".to_string())]);
        let n = Fake::new(&[
            (" done ", 1, "1 open child row(s) (ar-8)"),
            (" unstart ", 0, ""),
        ]);
        let said = close_row(&n, "s", &h, false, Some(&[]));
        assert!(matches!(&said[..], [Ok(l)] if l.contains("un-started")));
    }

    #[test]
    fn has_word_reads_as_grep_w() {
        assert!(has_word("a lv-9 b", "lv-9"));
        assert!(!has_word("lv-90", "lv-9"));
        assert!(has_word("x lv-90 lv-9", "lv-9"));
        assert!(!has_word("", "lv-9"));
    }

    fn plan(s: &Scratch, ticked: &str) -> String {
        let p = s.0.join("plan.md");
        write(
            &p,
            &format!("# P\nrows: ar-7 ar-8\n## Phases\n- [{ticked}] one\n"),
        );
        p.display().to_string()
    }

    #[test]
    fn close_plan_rows_closes_a_finished_plan_s_free_rows() {
        let s = Scratch::new("closerows-plan");
        let p = plan(&s, "x");
        let feed = r#"{"rows":[{"project":"ar","id":"ar-7","owner":"agent","profile":""},{"project":"ar","id":"ar-8"}]}"#;
        let n = Fake::new(&[("board --json", 0, feed)]);
        let h = head(&[("plan", &p), ("pr", "o/r#5 o/r#6")]);
        let said = close_plan_rows(&n, "s", &h, "/nohome", Some(&[]));
        assert_eq!(
            said,
            vec![
                Ok("s: board row ar-7 closed".to_string()),
                Ok("s: board row ar-8 closed".to_string())
            ]
        );
        assert!(n.saw("|ptask ar --owner agent done ar-7 --proof pr:o/r#5"));
        assert!(n.saw("|ptask ar done ar-8 --proof pr:o/r#5"));
        let n = Fake::new(&[("board --json", 0, feed)]);
        let busy = [item("t", "ar:ar-7", ""), item("u", "", "ar-8")];
        assert!(close_plan_rows(&n, "s", &h, "/nohome", Some(&busy)).is_empty());
    }

    #[test]
    fn close_plan_rows_skips_an_open_plan_and_warns_when_unread() {
        let s = Scratch::new("closerows-open");
        let p = plan(&s, " ");
        let n = Fake::new(&[]);
        assert!(close_plan_rows(&n, "s", &head(&[("plan", &p)]), "/nohome", Some(&[])).is_empty());
        assert!(n.calls.borrow().is_empty());
        let p = plan(&s, "x");
        let said = close_plan_rows(&n, "s", &head(&[("plan", &p)]), "/nohome", None);
        assert!(matches!(&said[..], [Err(e)] if e.ends_with("left open: ar-7 ar-8")));
        let n = Fake::new(&[
            (
                "board --json",
                0,
                r#"{"rows":[{"project":"ar","id":"ar-7"}]}"#,
            ),
            (" done ", 1, ""),
        ]);
        let said = close_plan_rows(&n, "s", &head(&[("plan", &p)]), "/nohome", Some(&[]));
        assert!(
            matches!(&said[..], [Err(e)] if e.ends_with("did not close: notes ptask ar  done ar-7 --proof item:s"))
        );
    }
}
