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
//! `close-plan-rows --slug <s> --file <item>`: an item closed ok on a plan (its header's, or one it landed a phase of) with nothing left to run
//! closes the plan's `rows:` line (plans::rows_due), its PR or the item as proof. agent-land closes
//! them after it ticks the last phase, which is after its move, so this closes the rows of a last
//! phase it never landed: other work landed it, and its session or settle_landed closed the item
//! (ar-6517: db-613 stayed started over a finished plan). A row another active item works (its row or
//! takes) closes with that item, and a row reopened since the plan's last tick is new work.
//!
//! `close-done-rows --slug <s> --file <item>`: both, as cmd_move's done ok runs them.
//!
//! `close-merged [--slug <s>] [--self-file <path>] [--board <project>] --pr <ref> [--commit <sha>] <id>...` (the verb
//! `agent-queue close-merged`): each row `<id>` the board holds open (on `--board`, else on any board; in `## Waiting` too) closes on a merged PR, with
//! `pr_proof` as its proof. It is the one close on a merge: agent-land's taken and plan rows and
//! fleet-dispatch's close_row call it. A row another active item works (not the item `--self-file`
//! names, else not `--slug`: a --repeat rerun keeps its slug) stays open, a parent notes refuses for open children is un-started, and asked again once a row named beside it closed, and every row
//! says what came of it on stdout. Exit: the first row's that came to anything but a close: 0 closed,
//! 1 notes refused, 2 not one open row on any board, 3 another item works it, 4 un-started for open
//! children, 5 the board or the queue could not be read.
//!
//! Each prints `<slug>: board row <id> closed` per row it closed, which settle's reclose reads, and
//! warns on stderr with the notes command that closes a row it left open. Exit: 0; 64 a bad call;
//! 75 the lock was busy.

use super::addcheck::reopened;
use super::items::header_last;
use super::planscan;
use super::rowparent;
use super::setrows::{agent_lane, hint_head, items, ptask, split, takes_feed};
use super::story::{self, last_line, Notes};
use crate::plans;
use crate::queue_item::Item;
use fleet_base::call::{emit, Call};
use fleet_base::json::{self, Value};
use fleet_base::{clock, ere};
use std::cell::OnceCell;
use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;

pub(crate) const OPS: [(&str, &[&str]); 4] = [
    (
        "close-merged",
        &[
            "--slug",
            "--self-file",
            "--board",
            "--pr",
            "--commit",
            "--held",
        ],
    ),
    ("close-row", &["--slug", "--file", "--linked", "--held"]),
    ("close-plan-rows", &["--slug", "--file", "--held"]),
    ("close-done-rows", &["--slug", "--file", "--held"]),
];

pub(crate) fn run(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    if c.op == "close-merged" {
        return merged_rows(c, n);
    }
    for line in said(c, n)? {
        match line {
            Ok(l) => emit(&l),
            Err(l) => eprintln!("{l}"),
        }
    }
    Ok(0)
}

/// The proof a merge closes a row with, the one string every closer writes: `pr:<ref>`, and
/// ` commit:<12 of the merge commit>` once there is one. A bare `#N` or `N` is `N`, a ref that names
/// its repo (`o/r#N`) stays whole.
pub(super) fn pr_proof(pr: &str, commit: &str) -> String {
    let pr = if pr
        .split_once('#')
        .is_some_and(|(repo, _)| repo.contains('/'))
    {
        pr
    } else {
        pr.rsplit('#').next().unwrap_or(pr)
    };
    match commit.get(..12).unwrap_or(commit) {
        "" => format!("pr:{pr}"),
        c => format!("pr:{pr} commit:{c}"),
    }
}

const REFUSED: i32 = 1; // mechanism: exit code, notes refused the close
const NO_ROW: i32 = 2; // mechanism: exit code, no one open row
const WORKED: i32 = 3; // mechanism: exit code, another item works it
const UNSTARTED: i32 = 4; // mechanism: exit code, a parent un-started for open children
const UNREAD: i32 = 5; // mechanism: exit code, board or queue unread

/// What notes says of a row that is not open: a parent it closed with its last child.
const NO_OPEN: &str = "no open task matches "; // mechanism: notes-cli's line, agent-land reads it too

/// The `close-merged` op: its ids are `c.words`.
fn merged_rows(c: &Call, n: &dyn Notes) -> Result<i32, String> {
    let (pr, commit) = (c.need("--pr")?, c.flag("--commit").unwrap_or(""));
    c.need("--dir")?;
    let ids: Vec<&str> = c.words.iter().map(String::as_str).collect();
    let (slug, me_file) = (
        c.flag("--slug").unwrap_or(""),
        c.flag("--self-file").unwrap_or(""),
    );
    let read = OnceCell::new();
    let active = || read.get_or_init(|| items(c).ok().flatten()).as_deref();
    let board = c.flag("--board").unwrap_or("");
    let said = close_merged(
        n,
        slug,
        me_file,
        board,
        &pr_proof(pr, commit),
        &ids,
        &active,
    );
    said.iter().for_each(|(_, l)| emit(l));
    Ok(said
        .iter()
        .map(|(rc, _)| *rc)
        .find(|rc| *rc != 0)
        .unwrap_or(0))
}

/// The one open row with this `id` (on `board`, when given) in a board feed:
/// `(profile, project, owner)`. None when no row or two carry it.
fn one_row(feed: &Value, id: &str, board: &str) -> Option<(String, String, String)> {
    let rows = feed.at("rows").items();
    let mut hits = rows.iter().filter(|r| {
        r.at("id").as_str() == Some(id)
            && (board.is_empty() || r.at("project").as_str() == Some(board))
    });
    let (Some(hit), None) = (hits.next(), hits.next()) else {
        return None;
    };
    let text = |k: &str| hit.at(k).as_str().unwrap_or("").to_string();
    Some((text("profile"), text("project"), text("owner")))
}

/// One row of `close_merged`: `who` is `(slug, me_file, board)`.
fn close_one(
    n: &dyn Notes,
    (slug, me_file, board): (&str, &str, &str),
    proof: &str,
    id: &str,
    feed: &Value,
    active: &Active,
) -> (i32, String) {
    let Some((prof, proj, owner)) = one_row(feed, id, board) else {
        return (
            NO_ROW,
            format!("rows: {id} is not one open row on any board, left as is"),
        );
    };
    let words = ptask_words(&prof, &proj, agent_lane(&owner));
    let hint = format!("notes {} done {id} --proof {proof}", words.join(" "));
    let Some(items) = active() else {
        return (UNREAD, format!("rows: agent-queue owner-check failed, so {id} is not known free of another open item; close by hand: {hint}"));
    };
    let row = format!("{proj}:{id}");
    let other = items.iter().find(|i| {
        (if me_file.is_empty() {
            i.slug != slug
        } else {
            i.file != me_file
        }) && i.works_row(&row)
    });
    if let Some(other) = other {
        return (
            WORKED,
            format!(
                "rows: {id} left open, {} still works it (if it is dropped: {hint})",
                other.slug
            ),
        );
    }
    let mut args = words.clone();
    args.extend(["done", id, "--proof", proof]);
    let (rc, out) = story::merged(n, "", &args);
    let label = if slug.is_empty() { "rows" } else { slug };
    if rc == 0 {
        (0, format!("rows: closed {id} on {proj}"))
    } else if let Some(line) = rowparent::unstart(n, label, id, &out, &words) {
        (UNSTARTED, line)
    } else {
        (
            REFUSED,
            format!("rows: {id} not closed ({}): {hint}", last_line(&out)),
        )
    }
}

/// Close each row `ids` names on a merge with `proof`: `(exit, line)` for each, as the module says.
/// `slug` and `me_file` are the item landing, whose own claim on a row is no other worker's: by file when
/// there is one, since a --repeat rerun is another item under the same slug.
pub(super) fn close_merged(
    n: &dyn Notes,
    slug: &str,
    me_file: &str,
    board: &str,
    proof: &str,
    ids: &[&str],
    active: &Active,
) -> Vec<(i32, String)> {
    let by_hand = ids.join(" ");
    // With the rows in Waiting: a phase's other rows wait there on the row it runs on (ar-11160).
    let Some(feed) = story::board_waiting(n) else {
        return vec![(
            UNREAD,
            format!("rows: notes board --json failed; close by hand: {by_hand}"),
        )];
    };
    let close = |id: &str| close_one(n, (slug, me_file, board), proof, id, &feed, active);
    let mut said: Vec<(i32, String)> = ids.iter().map(|id| close(id)).collect();
    // A parent named before its child was refused for it. Notes closes no parent a live item holds, and the
    // item landing still is one, so each is asked again while a pass closes a row (ar-11160).
    let mut closed = said.iter().any(|(rc, _)| *rc == 0);
    while closed {
        closed = false;
        for (id, was) in ids.iter().zip(&mut said) {
            if was.0 != UNSTARTED {
                continue;
            }
            let now = close(id);
            if now.0 == 0 {
                *was = now;
            } else if now.1.contains(NO_OPEN) && closed_done(n, id, board) {
                *was = (0, format!("rows: {id} closed with its children"));
            } else {
                continue;
            }
            closed = true;
        }
    }
    said
}

/// Notes lists `id` closed done today, not dropped: a retried close that matched no open row met a parent its last
/// child closed, not one dropped or gone in the meantime, which keeps its un-started line and hint.
fn closed_done(n: &dyn Notes, id: &str, board: &str) -> bool {
    let (rc, out) = story::call(n, "", &["board", "--json", "--done-days", "1", "--id", id]);
    let feed = json::parse(&out).filter(|_| rc == 0).unwrap_or(Value::Null);
    let hit = |r: &Value| {
        let gone = (r.at("marker").as_str().unwrap_or("").split(' '))
            .any(|w| w.starts_with("dropped:") || w.starts_with("dup:"));
        r.at("id").as_str() == Some(id)
            && (board.is_empty() || r.at("project").as_str() == Some(board))
            && !gone
    };
    feed.at("done").items().iter().any(hit)
}

/// What the op `c` names says, a line each, once its rows are closed: reclose reads it.
pub(super) fn said(c: &Call, n: &dyn Notes) -> Result<Vec<Said>, String> {
    let (slug, file) = (c.need("--slug")?, c.need("--file")?);
    c.need("--dir")?;
    let head = header_last(file).unwrap_or_default();
    let linked = c.flag("--linked").is_some();
    let home = agent_core::paths::home_or_empty_string();
    // Read the queue (under its lock) only once a closer has a row to close, and once for both.
    let read = OnceCell::new();
    let active = || read.get_or_init(|| items(c).ok().flatten()).as_deref();
    let mut said = Vec::new();
    if c.op != "close-plan-rows" {
        said.extend(close_row(n, slug, &head, linked, &active));
    }
    if c.op != "close-row" {
        let text = plans::read(file).unwrap_or_default();
        for plan in landed_plans(&head, &text, &home) {
            let mut head = head.clone();
            head.insert("plan".into(), plan);
            said.extend(close_plan_rows(n, slug, &head, &home, &active));
        }
    }
    Ok(said)
}

/// The plans an item's close may have finished: its header `plan:`, and each it landed a phase of,
/// which its task brief alone can name (ar-10505).
fn landed_plans(head: &HashMap<String, String>, text: &str, home: &str) -> Vec<String> {
    let header = Some(kv(head, "plan").to_string()).filter(|p| !p.is_empty());
    let landed = planscan::landed_by(text).into_iter().map(|l| l.plan);
    let mut out = Vec::new();
    for plan in header.into_iter().chain(landed) {
        let plan = plans::canon(&plan, home);
        if !out.contains(&plan) {
            out.push(plan);
        }
    }
    out
}

/// One line a closer says: `Ok` for stdout, `Err` for a warning on stderr.
pub(super) type Said = Result<String, String>;

/// The active items, read on first call; none when the queue could not be read.
type Active<'a> = dyn Fn() -> Option<&'a [Item]> + 'a;

/// `key` of an item header, or "".
pub(crate) fn kv<'a>(head: &'a HashMap<String, String>, key: &str) -> &'a str {
    head.get(key).map_or("", String::as_str)
}

/// The item's `<board>:<key>`: its `row:`, else the board row it was promoted from (`from: board:`).
fn item_row(head: &HashMap<String, String>) -> String {
    row_of(kv(head, "row"), kv(head, "from")).to_string()
}

/// `item_row` over the two header values.
pub(super) fn row_of<'a>(row: &'a str, from: &'a str) -> &'a str {
    match row {
        "" => from.strip_prefix("board:").unwrap_or(""),
        r => r,
    }
}

/// The notes words before a `ptask` verb with the profile in them, as rowparent::unstart takes them:
/// `[--profile <p>] ptask <board> [--owner agent]`.
fn ptask_words<'a>(prof: &'a str, board: &'a str, agent: bool) -> Vec<&'a str> {
    let mut w = if prof.is_empty() {
        Vec::new()
    } else {
        vec!["--profile", prof]
    };
    w.extend(ptask(board, agent, &[]));
    w
}

fn close_row(
    n: &dyn Notes,
    slug: &str,
    head: &HashMap<String, String>,
    linked: bool,
    active: &Active,
) -> Option<Said> {
    let row = item_row(head);
    let (prof, owner) = (kv(head, "profile"), kv(head, "owner"));
    let pr = if linked { "" } else { kv(head, "pr") };
    if row.is_empty() || !pr.is_empty() {
        return None;
    }
    let agent = agent_lane(owner);
    let (board, key) = split(&row);
    let done_hint = format!(
        "{} done {key} --proof item:{slug}",
        hint_head(prof, board, agent)
    );
    // The item is in done/ by now, so every active item naming the row is another one, a --repeat
    // rerun under the same slug included (fleet-dispatch close_row tells that by file).
    let Some(active) = active() else {
        return Some(Err(format!("agent-queue: {slug} is done, but the queue could not be read, so its board row {key} on {board} is left open: {done_hint}")));
    };
    let lower = row.to_lowercase();
    if let Some(other) = active.iter().find(|i| i.row.to_lowercase() == lower) {
        return Some(Ok(format!(
            "{slug}: board row {key} left open, {} still works it",
            other.slug
        )));
    }
    if agent {
        if let Some(said) = owner_gate(n, slug, board, key, prof, &done_hint) {
            return Some(said);
        }
    }
    let words = ptask_words(prof, board, agent);
    let proof = format!("item:{slug}");
    let mut args = words.clone();
    args.extend(["done", key, "--proof", &proof]);
    let (rc, out) = story::merged(n, "", &args);
    if rc == 0 {
        return Some(Ok(format!("{slug}: board row {key} closed")));
    }
    if let Some(line) = rowparent::unstart(n, slug, key, &out, &words) {
        return Some(Ok(line));
    }
    still_open(n, &words, key).then(|| Err(format!("agent-queue: {slug} is done, but its board row {key} on {board} may still be open ({}): {done_hint}", last_line(&out))))
}

/// A row handed back to the human since the item started (ptask owner <id> human) is the human's now:
/// `done` by id finds it whoever owns it, so closing it would tick the human's row on an agent item's
/// say-so (ar-8755). A feed that does not read leaves the row open too. Either says why; none closes on.
fn owner_gate(
    n: &dyn Notes,
    slug: &str,
    board: &str,
    key: &str,
    prof: &str,
    done_hint: &str,
) -> Option<Said> {
    match live_owner(n, board, key, prof).as_deref() {
        Some("human") => Some(Ok(format!(
            "{slug}: board row {key} left open, the human owns it now"
        ))),
        Some("unread") => Some(Err(format!("agent-queue: {slug} is done, but notes board --json did not read, so board row {key} on {board} is left open: {done_hint}"))),
        _ => None,
    }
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
    rc != 0 || ere::has_word(&out, &id)
}

fn close_plan_rows(
    n: &dyn Notes,
    slug: &str,
    head: &HashMap<String, String>,
    home: &str,
    active: &Active,
) -> Vec<Said> {
    let plan = match kv(head, "plan") {
        "" => return Vec::new(),
        p => plans::canon(p, home),
    };
    let Ok(ids) = plans::rows_due(&plan) else {
        return Vec::new();
    };
    let merged = kv(head, "merged").split(' ').next().unwrap_or("");
    let proof = match kv(head, "pr").split(' ').next().unwrap_or("") {
        "" => format!("item:{slug}"),
        pr => pr_proof(pr, merged),
    };
    let (rc, out) = story::call(n, "", &["board", "--json"]);
    let Some(active) = active().filter(|_| rc == 0) else {
        return vec![Err(format!("agent-queue: {slug} closed the last phase of {plan}, but the board or the queue could not be read, so its rows are left open: {}", ids.join(" ")))];
    };
    let feed = json::parse(&out).unwrap_or(Value::Null);
    // A row reopened since the plan's last tick (the plan file's mtime) is new work, not this plan's.
    let finished = std::fs::metadata(&plan).map_or(String::new(), |m| clock::local_is(m.mtime()));
    let mut said = Vec::new();
    for id in &ids {
        let Some((prof, proj, owner)) = one_row(&feed, id, "") else {
            continue;
        };
        let row = format!("{proj}:{id}");
        let worked = active
            .iter()
            .any(|i| i.row.to_lowercase() == row || i.takes.split_whitespace().any(|t| t == id));
        if worked || reopened(Some(&feed), &row, &finished) != 1 {
            continue;
        }
        let agent = owner == "agent";
        let args = ptask(&proj, agent, &["done", id, "--proof", &proof]);
        said.push(if story::call(n, &prof, &args).0 == 0 {
            Ok(format!("{slug}: board row {id} closed"))
        } else {
            let cmd = format!("{} done {id} --proof {proof}", hint_head(&prof, &proj, agent));
            Err(format!("agent-queue: {slug} closed the last phase of {plan}, but its row {id} on {proj} did not close: {cmd}"))
        });
    }
    said
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::storytest::Fake;
    use fleet_base::test_util::{write, Scratch};

    fn head(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// An empty queue, as the active items.
    fn none() -> Option<&'static [Item]> {
        Some(&[])
    }

    fn item(slug: &str, row: &str, takes: &str) -> Item {
        crate::queue::fixture::parsed(
            "running",
            &format!("slug: {slug}\nrow: {row}\ntakes: {takes}\n"),
            "x\n",
        )
    }

    #[test]
    fn close_row_closes_an_agent_row_with_the_item_as_proof() {
        let n = Fake::new(&[]);
        let h = head(&[("row", "ar:ar-7"), ("profile", "p")]);
        let said = close_row(&n, "s", &h, false, &none);
        assert_eq!(said, Some(Ok("s: board row ar-7 closed".to_string())));
        assert!(n.saw("|--profile p ptask ar --owner agent done ar-7 --proof item:s"));
        assert!(n.saw("p|board --json --id ar-7"));
    }

    #[test]
    fn close_row_leaves_a_row_with_a_pr_another_item_or_the_human() {
        let n = Fake::new(&[]);
        let pr = head(&[("row", "ar:ar-7"), ("pr", "o/r#1")]);
        assert!(close_row(&n, "s", &pr, false, &none).is_none());
        assert!(n.calls.borrow().is_empty());
        let other = [item("t", "AR:ar-7", "")];
        let said = close_row(&n, "s", &head(&[("from", "board:ar:ar-7")]), false, &|| {
            Some(&other[..])
        });
        assert_eq!(
            said,
            Some(Ok(
                "s: board row ar-7 left open, t still works it".to_string()
            ))
        );
        let feed = r#"{"rows":[{"project":"ar","id":"ar-7","state":"open","owner":"human"}]}"#;
        let n = Fake::new(&[("board --json", 0, feed)]);
        let said = close_row(&n, "s", &pr, true, &none);
        assert_eq!(
            said,
            Some(Ok(
                "s: board row ar-7 left open, the human owns it now".to_string()
            ))
        );
        assert!(!n.saw(" done "));
        let said = close_row(&Fake::new(&[]), "s", &pr, true, &|| None);
        assert!(
            matches!(&said, Some(Err(e)) if e.ends_with("notes ptask ar --owner agent done ar-7 --proof item:s"))
        );
    }

    #[test]
    fn close_row_warns_only_while_the_board_still_lists_the_row() {
        let h = head(&[("row", "ar:ar-7"), ("owner", "human")]);
        let n = Fake::new(&[(" done ", 1, "no\nrefused"), ("list --all", 0, "ar-70 x")]);
        assert!(close_row(&n, "s", &h, false, &none).is_none());
        assert!(!n.saw("board --json"));
        let n = Fake::new(&[
            (" done ", 1, "no\nrefused"),
            ("list --all", 0, "x id:ar-7 y"),
        ]);
        let said = close_row(&n, "s", &h, false, &none);
        assert_eq!(said, Some(Err("agent-queue: s is done, but its board row ar-7 on ar may still be open (refused): notes ptask ar  done ar-7 --proof item:s".to_string())));
        let n = Fake::new(&[(" done ", 1, "no\nrefused"), ("list --all", 1, "")]);
        let said = close_row(&n, "s", &h, false, &none);
        assert!(
            matches!(&said, Some(Err(_))),
            "a board that cannot be read is warned about"
        );
        let n = Fake::new(&[
            (" done ", 1, "1 open child row(s) (ar-8)"),
            (" unstart ", 0, ""),
        ]);
        let said = close_row(&n, "s", &h, false, &none);
        assert!(matches!(&said, Some(Ok(l)) if l.contains("un-started")));
    }

    #[test]
    fn the_proof_is_one_string_whoever_closes() {
        assert_eq!(pr_proof("o/r#5", ""), "pr:o/r#5");
        assert_eq!(
            pr_proof("o/r#5", "0123456789abcdef"),
            "pr:o/r#5 commit:0123456789ab"
        );
        assert_eq!(pr_proof("#7", "abc"), "pr:7 commit:abc");
        assert_eq!(pr_proof("7", ""), "pr:7");
    }

    const FEED: &str = r#"{"rows":[{"project":"ar","id":"ar-7","owner":"agent","profile":"p"},{"project":"game","id":"g-1","owner":"human"}]}"#;

    #[test]
    fn close_merged_closes_each_row_on_its_board_and_lane_with_the_proof() {
        let n = Fake::new(&[("board --json", 0, FEED)]);
        let said = close_merged(&n, "s", "", "", "pr:o/r#5", &["ar-7", "g-1", "zz-9"], &none);
        assert_eq!(
            said,
            vec![
                (0, "rows: closed ar-7 on ar".to_string()),
                (0, "rows: closed g-1 on game".to_string()),
                (
                    2,
                    "rows: zz-9 is not one open row on any board, left as is".to_string()
                ),
            ]
        );
        assert!(n.saw("|--profile p ptask ar --owner agent done ar-7 --proof pr:o/r#5"));
        assert!(n.saw("|ptask game done g-1 --proof pr:o/r#5"));
    }

    #[test]
    fn close_merged_closes_a_row_held_in_waiting() {
        let held = r#"{"rows":[],"waiting":[{"project":"ar","id":"ar-8","owner":"agent","section":"waiting","tags":["after/ar-7"]}]}"#;
        let n = Fake::new(&[
            ("board --json --waiting", 0, held),
            ("board --json", 0, FEED),
        ]);
        let said = close_merged(&n, "s", "", "", "pr:5", &["ar-8"], &none);
        assert_eq!(said, vec![(0, "rows: closed ar-8 on ar".to_string())]);
        assert!(n.saw("|ptask ar --owner agent done ar-8 --proof pr:5"));
    }

    #[test]
    fn close_merged_leaves_a_row_another_item_works_or_takes_but_not_its_own() {
        let n = Fake::new(&[("board --json", 0, FEED)]);
        let busy = [item("t", "", "ar:ar-7"), item("s", "ar:ar-7", "")];
        let said = close_merged(&n, "s", "", "", "pr:5", &["ar-7"], &|| Some(&busy[..]));
        assert_eq!(said, vec![(3, "rows: ar-7 left open, t still works it (if it is dropped: notes --profile p ptask ar --owner agent done ar-7 --proof pr:5)".to_string())]);
        assert!(!n.saw(" done "));
        // a row held only through takes: is matched in any case (ar-10893)
        let upper = [item("t", "", "AR:AR-7")];
        let said = close_merged(&n, "s", "", "", "pr:5", &["ar-7"], &|| Some(&upper[..]));
        assert_eq!(said[0].0, 3);
        assert!(!n.saw(" done "));
        let only_me = [item("s", "ar:ar-7", "")];
        let said = close_merged(&n, "s", "", "", "pr:5", &["ar-7"], &|| Some(&only_me[..]));
        assert_eq!(said[0].0, 0);
        let said = close_merged(&n, "s", "", "", "pr:5", &["ar-7"], &|| None);
        let said_other = close_merged(&n, "s", "", "game", "pr:5", &["ar-7"], &|| None);
        assert_eq!(
            said_other[0].0, 2,
            "a row of another board is not the one asked for"
        );
        assert!(
            said[0].0 == 5
                && said[0]
                    .1
                    .contains("close by hand: notes --profile p ptask ar --owner agent done ar-7")
        );
    }

    #[test]
    fn close_merged_unstarts_a_parent_and_says_a_refusal_with_the_command() {
        let n = Fake::new(&[
            ("board --json", 0, FEED),
            (" done ", 1, "1 open child row(s) (ar-8)"),
            (" unstart ", 0, ""),
        ]);
        let said = close_merged(&n, "", "", "", "pr:5", &["ar-7"], &none);
        assert_eq!(said[0].0, 4);
        assert!(said[0].1.starts_with("rows: board row ar-7 un-started"));
        let n = Fake::new(&[("board --json", 0, FEED), (" done ", 1, "no\nrefused")]);
        let said = close_merged(&n, "s", "", "", "pr:5", &["g-1"], &none);
        assert_eq!(
            said,
            vec![(
                1,
                "rows: g-1 not closed (refused): notes ptask game done g-1 --proof pr:5"
                    .to_string()
            )]
        );
        let n = Fake::new(&[("board --json", 1, "")]);
        let said = close_merged(&n, "s", "", "", "pr:5", &["ar-7", "g-1"], &none);
        assert_eq!(
            said,
            vec![(
                5,
                "rows: notes board --json failed; close by hand: ar-7 g-1".to_string()
            )]
        );
    }

    /// A notes whose parent `ar-1` closes only after its child `ar-2`: by its own `done`, or, with
    /// `spent`, with the child, as notes does when no live item holds the parent; `marker` is the
    /// closed parent's in the done feed (a `dropped:` one was dropped, not closed).
    struct Kin {
        done: std::cell::RefCell<Vec<String>>,
        spent: bool,
        marker: &'static str,
    }

    impl Notes for Kin {
        fn present(&self) -> bool {
            true
        }
        fn call(&self, _: &str, args: &[&str], _: &story::Extra) -> (i32, String) {
            let mut done = self.done.borrow_mut();
            let child = done.iter().any(|d| d == "ar-2");
            match args {
                ["board", "--json", "--done-days", ..] if self.spent && child => (
                    0,
                    format!(r#"{{"done":[{{"project":"ar","id":"ar-1","marker":"{}"}}]}}"#, self.marker),
                ),
                ["board", "--json", "--done-days", ..] => (0, r#"{"done":[]}"#.into()),
                ["board", ..] => (0, r#"{"rows":[{"project":"ar","id":"ar-1","owner":"agent"},{"project":"ar","id":"ar-2","owner":"agent"},{"project":"ar","id":"ar-3","owner":"agent"}]}"#.into()),
                [.., "done", "ar-1", "--proof", _] if !child => (1, "x: 1 open child row(s) (ar-2)".into()),
                [.., "done", "ar-1", "--proof", _] if self.spent => (1, "no open task matches 'ar-1' in ar".into()),
                [.., "done", id, "--proof", _] => {
                    done.push(id.to_string());
                    (0, String::new())
                }
                _ => (0, String::new()),
            }
        }
        fn gate(&self, _: &str, _: &str, _: &str, _: &[String]) -> (String, bool) {
            (String::new(), true)
        }
    }

    #[test]
    fn close_merged_closes_a_parent_named_before_its_child() {
        let kin = |spent, marker| Kin {
            done: std::cell::RefCell::new(Vec::new()),
            spent,
            marker,
        };
        let n = kin(false, "");
        let said = close_merged(&n, "s", "", "", "pr:5", &["ar-1", "ar-2"], &none);
        assert_eq!(said[0], (0, "rows: closed ar-1 on ar".to_string()));
        assert_eq!(*n.done.borrow(), ["ar-2", "ar-1"]);
        let said = close_merged(
            &kin(true, ""),
            "s",
            "",
            "",
            "pr:5",
            &["ar-1", "ar-2"],
            &none,
        );
        assert_eq!(
            said[0],
            (0, "rows: ar-1 closed with its children".to_string())
        );
        // NEGATIVE CONTROL: a parent the done feed shows dropped, not closed, keeps its un-started line.
        let said = close_merged(
            &kin(true, "dropped:2026-12-23"),
            "s",
            "",
            "",
            "pr:5",
            &["ar-1", "ar-2"],
            &none,
        );
        assert_eq!((said[0].0, said[1].0), (UNSTARTED, 0));
        // NEGATIVE CONTROL: the child is not named, so the parent stays un-started.
        let said = close_merged(
            &kin(false, ""),
            "s",
            "",
            "",
            "pr:5",
            &["ar-1", "ar-3"],
            &none,
        );
        assert_eq!((said[0].0, said[1].0), (UNSTARTED, 0));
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
    fn landed_plans_reads_the_header_and_the_brief() {
        let done = "status: ok\npr: o/r#1\n";
        let text = crate::queue::fixture::text(
            &format!("slug: s\n{done}"),
            "Phase 2 of the plan /p/b.md: do it\n",
        );
        let both = landed_plans(&head(&[("plan", "/p/a.md")]), &text, "/nohome");
        assert_eq!(both, ["/p/a.md", "/p/b.md"]);
        assert_eq!(landed_plans(&head(&[]), &text, "/nohome"), ["/p/b.md"]);
        let same = crate::queue::fixture::text(
            &format!("slug: s\nplan: /p/a.md\nphases: 1\n{done}"),
            "t\n",
        );
        let one = landed_plans(&head(&[("plan", "/p/a.md")]), &same, "/nohome");
        assert_eq!(one, ["/p/a.md"]);
    }

    #[test]
    fn close_plan_rows_closes_a_finished_plan_s_free_rows() {
        let s = Scratch::new("closerows-plan");
        let p = plan(&s, "x");
        let feed = r#"{"rows":[{"project":"ar","id":"ar-7","owner":"agent","profile":""},{"project":"ar","id":"ar-8"}]}"#;
        let n = Fake::new(&[("board --json", 0, feed)]);
        let h = head(&[("plan", &p), ("pr", "o/r#5 o/r#6")]);
        let said = close_plan_rows(&n, "s", &h, "/nohome", &none);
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
        assert!(close_plan_rows(&n, "s", &h, "/nohome", &|| Some(&busy[..])).is_empty());
        let reopened = r#"{"rows":[{"project":"ar","id":"ar-7","owner":"agent","marker":"id:ar-7 reopened:2999-01-01T00:00:00Z"}]}"#;
        let n = Fake::new(&[("board --json", 0, reopened)]);
        assert!(
            close_plan_rows(&n, "s", &h, "/nohome", &none).is_empty(),
            "a row reopened since the plan's last tick is new work"
        );
    }

    #[test]
    fn close_plan_rows_skips_an_open_plan_and_warns_when_unread() {
        let s = Scratch::new("closerows-open");
        let p = plan(&s, " ");
        let n = Fake::new(&[]);
        assert!(close_plan_rows(&n, "s", &head(&[("plan", &p)]), "/nohome", &none).is_empty());
        assert!(n.calls.borrow().is_empty());
        let p = plan(&s, "x");
        let said = close_plan_rows(&n, "s", &head(&[("plan", &p)]), "/nohome", &|| None);
        assert!(matches!(&said[..], [Err(e)] if e.ends_with("left open: ar-7 ar-8")));
        let n = Fake::new(&[
            (
                "board --json",
                0,
                r#"{"rows":[{"project":"ar","id":"ar-7"}]}"#,
            ),
            (" done ", 1, ""),
        ]);
        let said = close_plan_rows(&n, "s", &head(&[("plan", &p)]), "/nohome", &none);
        assert!(
            matches!(&said[..], [Err(e)] if e.ends_with("did not close: notes ptask ar  done ar-7 --proof item:s"))
        );
    }
}
