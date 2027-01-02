//! The set verbs that move an item in the order or re-point its row, native: `place`, `edit` and
//! `rehome`. Each refusal says what the bash verb said (`agent-queue: <why>` on stderr, exit 1); a lock
//! that stays busy exits 75. A write takes the exclusive queue lock and lets it go before notes writes a
//! row (ar-3025), then the store is synced as the entry's store_hook did. place reads the queue order
//! as `next` does (lists::snap, item-list --order with the entry's env and the class mix config).

use super::add::Setting;
use super::addops::die;
use super::addsteps::project_resolve;
use super::setlink::target_item;
use super::setverbs::{exclusive, find, help_asked, item_set, set_header, synced};
use super::story::{self, Notes};
use super::{gate, hold, lists, owners, setops, setrows, store};
use crate::stdin;
use crate::store::set::{rewrite, write_header};
use project_map::Registry;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

/// The queued items in queue order (item-list --order), as place's rows.
fn queued_rows(s: &Setting) -> Result<Vec<setops::Row>, i32> {
    let env = lists::env()?;
    let sel = lists::Sel {
        states: vec!["queued".into()],
        date: None,
        since: None,
    };
    let how = lists::How::Order {
        brief: false,
        feed: None,
    };
    Ok(setops::rows(&lists::snap(s, &env, &sel, &how)?))
}

/// The slug's item when it is queued, else none; a slug in two active files reads as none, as the bash's
/// `find_item ... || f=""` read it.
fn queued_file(s: &Setting, slug: &str) -> Option<PathBuf> {
    gate::find_item(&s.dir, slug)
        .ok()
        .flatten()
        .filter(|f| store::state_of(&s.dir, &f.to_string_lossy()) == "queued")
}

/// `agent-queue place <slug> (--after <slug> | --first | --up | --down | --clear)`: the human's place in the
/// queue, a `pos:` number on a queued item. The queue order sorts every placed item first, after the reds only, by pos,
/// so a place beats urgent and the computed order of the rest follows. A placed item sorts before every
/// unplaced one, so a drop after an unplaced row pins each queued item up to that row too (a red keeps its own
/// first place and is never pinned). pos is renumbered 1..n over the placed items (setops place_plan), only the
/// ones whose number changes written. --first puts the item ahead of every placed one; --clear drops its place.
/// --up and --down move it one step over the items a red does not head (setops step_target; ar-8544). The
/// order is read before the lock, the writes take it, and an item that left queued in between is skipped. A
/// start and a return to queued delete the pos (moveverbs.rs).
pub fn place(args: &[String]) -> i32 {
    const USAGE: &str =
        "usage: agent-queue place <slug> (--after <slug> | --first | --up | --down | --clear)";
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let (slug, mut mode, mut target) = (arg(0), arg(1), arg(2).to_string());
    if slug.is_empty() {
        return die(USAGE);
    }
    synced(|s| {
        let mut snap = None;
        if matches!(mode, "--up" | "--down") {
            if !target.is_empty() {
                return die(format!("{mode} takes no slug: {USAGE}"));
            }
            let rows = match queued_rows(s) {
                Ok(r) => r,
                Err(rc) => return rc,
            };
            match setops::step_target(&rows, slug, mode).as_deref() {
                Err(e) => return die(e),
                Ok("@red") => return die(format!("{slug} is red: a red item keeps its own place")),
                Ok("@stay") => {
                    let end = if mode == "--up" { "head" } else { "tail" };
                    println!("{slug} -> already at the {end} of the order");
                    return 0;
                }
                Ok("@first") => (mode, target) = ("--first", String::new()),
                Ok(t) => (mode, target) = ("--after", t.to_string()),
            }
            snap = Some(rows);
        }
        match mode {
            "--after" if !target.is_empty() && target != slug => {}
            "--after" => return die(format!("--after needs another queued item's slug: {USAGE}")),
            "--first" | "--clear" if target.is_empty() => {}
            "--first" | "--clear" => return die(format!("{mode} takes no slug: {USAGE}")),
            _ => return die(USAGE),
        }
        if mode == "--clear" {
            return place_clear(s, slug);
        }
        let rows = match snap.map_or_else(|| queued_rows(s), Ok) {
            Ok(r) => r,
            Err(rc) => return rc,
        };
        let plan = match setops::place_plan(&rows, slug, &target) {
            Ok(p) => p,
            Err(e) => return die(e),
        };
        match place_write(s, slug, &plan) {
            Ok(pos) => {
                println!("{slug} -> place {pos}");
                0
            }
            Err(rc) => rc,
        }
    })
}

/// place --clear under the lock: the queued item's pos dropped, with its event when it had one.
fn place_clear(s: &Setting, slug: &str) -> i32 {
    let _lock = match exclusive(s) {
        Ok(l) => l,
        Err(rc) => return rc,
    };
    let Some(f) = queued_file(s, slug) else {
        return die(format!("nothing queued with slug {slug}"));
    };
    if !hold::head(&f.to_string_lossy(), "pos").is_empty() {
        if let Err(e) = write_header(&f, &[], &["pos"]) {
            return die(format!("{}: {e}", f.display()));
        }
        item_set(&f, "pos cleared");
    }
    println!("{slug} -> no place");
    0
}

/// Under the lock: each planned pos written to its item that is still queued. The slug's pos.
fn place_write(s: &Setting, slug: &str, plan: &[(String, usize)]) -> Result<String, i32> {
    let _lock = exclusive(s)?;
    for (item, pos) in plan {
        let Some(f) = queued_file(s, item) else {
            if item == slug {
                return Err(die(format!("{slug} left the queued state")));
            }
            continue;
        };
        set_header(&f, &[("pos", &pos.to_string())])?;
        item_set(&f, &format!("pos={pos}"));
    }
    let f = find(s, slug, false)?.unwrap_or_default();
    Ok(hold::head(&f.to_string_lossy(), "pos"))
}

/// The item file with `task` for its task: the header through its first `---` line as it stands, the task,
/// and the comment block the old body had (the human's word to the item, not its task).
fn with_task(text: &str, task: &str) -> String {
    let mut out = String::new();
    let mut lines = text.split_inclusive('\n');
    for l in lines.by_ref() {
        out.push_str(l);
        if l.trim_end_matches('\n') == "---" {
            break;
        }
    }
    if !out.ends_with('\n') {
        out.push('\n');
    }
    let body: String = lines.collect();
    let cm = hold::split_comments(body.trim_end_matches('\n')).1;
    out.push_str(task);
    out.push('\n');
    if !cm.is_empty() {
        out.push_str(&format!("\n## Comments\n{}\n", cm.join("\n")));
    }
    out
}

/// The queued item to edit, found under the held lock: refused when it is not active or not queued.
fn edit_find(s: &Setting, slug: &str) -> Result<PathBuf, i32> {
    let f = find(s, slug, false)?.ok_or_else(|| die(format!("nothing active with slug {slug}")))?;
    match store::state_of(&s.dir, &f.to_string_lossy()).as_str() {
        "queued" => Ok(f),
        st => Err(die(format!(
            "{slug} is {st}: its session already has the brief; tell the session"
        ))),
    }
}

/// The board row's brief rewritten for `task` through notes (row_brief over the row's words), with no queue
/// lock held: notes writes the row and may call agent-queue (ar-3025).
fn edit_row(
    n: &dyn Notes,
    slug: &str,
    row: &str,
    prof: &str,
    owner: &str,
    task: &str,
) -> Result<(), i32> {
    let (board, id) = row.split_once(':').unwrap_or((row, row));
    if !n.present() {
        return Err(die(format!(
            "{slug}: no notes on PATH to rewrite its board row {id}"
        )));
    }
    let words = story::board_all(n)
        .and_then(|feed| {
            feed.at("rows")
                .items()
                .iter()
                .find(|r| {
                    r.at("project").as_str() == Some(board) && r.at("id").as_str() == Some(id)
                })
                .map(|r| r.at("text").text())
        })
        .unwrap_or_default();
    if words.is_empty() {
        return Err(die(format!(
            "{slug}: its board row {id} is not open on {board}, so nothing was rewritten"
        )));
    }
    let brief = format!("--brief={}", story::row_brief(&words, task));
    let mut a = vec!["ptask", board];
    if matches!(owner, "" | "agent") {
        a.extend(["--owner", "agent"]);
    }
    a.extend(["edit", id, "--allow-unbriefed", &brief]);
    let (rc, out) = story::merged(n, prof, &a);
    if rc != 0 {
        return Err(die(format!(
            "{slug}: its board row {id} on {board} was not rewritten, so neither was the item: {}",
            story::last_line(out.trim_end_matches('\n'))
        )));
    }
    Ok(())
}

/// `agent-queue edit <slug> [task...]`: replace a queued item's task, from its words or stdin like add: the
/// correction for a task that holds a wrong fact, since the task is what its session is briefed with. A
/// started item is refused: its session already has the brief, so tell the session instead. The header stays
/// as filed (`set title=`, `set type= area=` change those). The row is the task's record, so its brief is
/// rewritten first, and the item's body is then the snapshot of the new task; a row that cannot be rewritten
/// leaves both as they were.
pub fn edit(args: &[String]) -> i32 {
    const USAGE: &str = "usage: agent-queue edit <slug> [task...]";
    if help_asked(args, USAGE) {
        return 0;
    }
    let Some((slug, words)) = args.split_first().filter(|(s, _)| !s.is_empty()) else {
        return die(USAGE);
    };
    let task = if !words.is_empty() {
        words.join(" ")
    } else if std::io::stdin().is_terminal() {
        String::new()
    } else {
        stdin().trim_end_matches('\n').to_string()
    };
    if task.trim().is_empty() {
        return die("no task: pass it as arguments or on stdin");
    }
    synced(|s| match edit_write(s, &story::Real, slug, &task) {
        Ok(()) => {
            println!("{slug}: task rewritten");
            0
        }
        Err(rc) => rc,
    })
}

fn edit_write(s: &Setting, n: &dyn Notes, slug: &str, task: &str) -> Result<(), i32> {
    let mut lock = exclusive(s)?;
    let mut f = edit_find(s, slug)?;
    let file = f.to_string_lossy().into_owned();
    let row = hold::item_row(&file);
    if !row.is_empty() {
        let (prof, owner) = (hold::head(&file, "profile"), hold::head(&file, "owner"));
        drop(lock);
        edit_row(n, slug, &row, &prof, &owner, task)?;
        lock = exclusive(s)?;
        let (_, id) = row.split_once(':').unwrap_or((&row, &row));
        let started = || {
            die(format!(
                "{slug} started while its row was rewritten: row {id} has the new brief, its session the old; tell the session"
            ))
        };
        f = find(s, slug, false)?.ok_or_else(started)?;
        if store::state_of(&s.dir, &f.to_string_lossy()) != "queued" {
            return Err(started());
        }
    }
    let was = hold::body(&f).split('\n').next().unwrap_or("").to_string();
    rewrite(&f, |b| {
        with_task(&String::from_utf8_lossy(b), task).into_bytes()
    })
    .map_err(|_| die(format!("cannot write in {}", parent(&f))))?;
    item_set(&f, &format!("task rewritten, was: {was}"));
    drop(lock);
    Ok(())
}

fn parent(f: &Path) -> String {
    f.parent().unwrap_or(f).display().to_string()
}

/// A row id: a letter, then letters, digits, `_` or `-`, then `-<digits>` (`^[A-Za-z][A-Za-z0-9_-]*-[0-9]+$`).
pub(crate) fn row_id(id: &str) -> bool {
    let Some((head, n)) = id.rsplit_once('-') else {
        return false;
    };
    let mut c = head.chars();
    c.next().is_some_and(|x| x.is_ascii_alphabetic())
        && c.all(|x| x.is_ascii_alphanumeric() || x == '_' || x == '-')
        && !n.is_empty()
        && n.bytes().all(|b| b.is_ascii_digit())
}

/// rehome's call, refused as cmd_rehome refused it.
#[derive(Debug, Default, PartialEq)]
struct Rehome {
    id: String,
    from: String,
    board: String,
    prof: String,
    owner: String,
    to: String,
    only: String,
    file: String,
    left: String,
}

fn rehome_args(args: &[String]) -> Result<Rehome, String> {
    const USAGE: &str = "usage: agent-queue rehome <row-id> --from <project> --board <project> [--profile <p>] [--owner agent|human] [--to <new-id> --slug <slug> [--file <done item file>] [--left open]]";
    let mut r = Rehome::default();
    let (id, mut rest) = match args.split_first() {
        Some((id, rest)) if row_id(id) => (id.clone(), rest),
        _ => return Err(USAGE.into()),
    };
    r.id = id;
    while let Some(k) = rest.first() {
        let (slot, why) = match k.as_str() {
            "--from" => (&mut r.from, "--from needs a project"),
            "--board" => (&mut r.board, "--board needs a project"),
            "--profile" => (&mut r.prof, "--profile needs a name"),
            "--owner" => (&mut r.owner, "--owner needs agent or human"),
            "--to" => (&mut r.to, "--to needs a row id"),
            "--slug" => (&mut r.only, "--slug needs an item"),
            "--file" => (&mut r.file, "--file needs a done item file"),
            "--left" => (&mut r.left, "--left needs open"),
            other => return Err(format!("rehome: unknown argument: {other}")),
        };
        *slot = rest.get(1).filter(|v| !v.is_empty()).ok_or(why)?.clone();
        rest = &rest[2..];
    }
    if r.board.is_empty() || r.from.is_empty() {
        return Err("rehome needs --from <project> and --board <project>".into());
    }
    if !matches!(r.owner.as_str(), "" | "agent" | "human") {
        return Err(format!("rehome --owner is agent or human, not {}", r.owner));
    }
    // A new id is one item's: every item on the old id would take the other host's items with it.
    if !r.to.is_empty() && !(row_id(&r.to) && !r.only.is_empty() && r.to != r.id) {
        return Err("rehome --to needs a row id and --slug <slug>".into());
    }
    if !r.only.is_empty() && r.to.is_empty() {
        return Err(
            "rehome --slug goes with --to: a row that moved boards takes every item on it".into(),
        );
    }
    if !r.file.is_empty() && r.only.is_empty() {
        return Err("rehome --file goes with --to and --slug".into());
    }
    if !r.left.is_empty() && (r.left != "open" || r.only.is_empty() || !r.file.is_empty()) {
        return Err(
            "rehome --left is open, and goes with --to and --slug of an active item".into(),
        );
    }
    if r.to.is_empty() {
        r.to = r.id.clone();
    }
    Ok(r)
}

/// The items rehome moves, each with its old board: each of `items` whose row is `<board>:<id>` (the id in any
/// case) on the board it left, by name or by the project the map folds both into (`same`), `--slug` only.
fn rehome_hits<'a>(
    items: &'a [owners::Item],
    r: &Rehome,
    same: impl Fn(&str) -> bool,
) -> Vec<(&'a owners::Item, String)> {
    let tail = format!(":{}", r.id.to_lowercase());
    items
        .iter()
        .filter(|i| i.row.to_lowercase().ends_with(&tail))
        .filter(|i| r.only.is_empty() || i.slug == r.only)
        .map(|i| {
            let rb = i.row.rsplit_once(':').map_or("", |(b, _)| b);
            (i, rb.to_string())
        })
        .filter(|(_, rb)| rb.to_lowercase() == r.from.to_lowercase() || same(rb))
        .collect()
}

/// The finished item `--file` names, refused as `set --file` refuses it.
fn done_item(s: &Setting, r: &Rehome) -> Result<owners::Item, i32> {
    let f = target_item(s, &r.only, &r.file)?;
    let file = f.to_string_lossy().into_owned();
    let text = std::fs::read(&f).map_err(|e| die(format!("--file {file}: {e}")))?;
    let item = owners::Item::parse("done", &String::from_utf8_lossy(&text))
        .ok_or_else(|| die(format!("--file {file} holds no item")))?;
    Ok(owners::Item { file, ..item })
}

/// `agent-queue rehome <row-id> --from <project> --board <project> [--profile <p>] [--owner agent|human]
/// [--to <new-id> --slug <slug> [--file <done item file>] [--left open]]`: every active item working board row <row-id> on the board <from> left now
/// works it on <board> (row:, and profile:/owner: when given; a `from: board:` naming the old row follows
/// it). `notes ptask move --project` calls it after a move: the row keeps its id and its started mark, so the
/// item's row: named a board that no longer held it (ar-5938). Ids are minted per board prefix, so an item on
/// another board with the same id is left alone. Not `set row=`: that un-starts the row the item leaves, and
/// that row left with the move. The item's project: stays. `--to <new-id> --slug <slug>`: the row kept its
/// board and took a new id (store-sync's board driver on a clash, ar-6517), and only that item was its; `--file` names it once it is done,
/// so its record does not point at the other host's row (ar-13375). `--left open`: the merge brought the other
/// host's row in open on the old id, so a start mark on it is this item's, written after the merge and before
/// this call; it is taken back and the new row marked, as `set row=` does (repoint_row). Without that the row
/// stays started with no owner (ar-13156).
pub fn rehome(args: &[String]) -> i32 {
    let r = match rehome_args(args) {
        Ok(r) => r,
        Err(e) => return die(e),
    };
    synced(|s| {
        let lock = match exclusive(s) {
            Ok(l) => l,
            Err(rc) => return rc,
        };
        let reg = Registry::from_path(&s.map);
        let resolve = |p: &str| project_resolve(&s.map, reg.as_ref(), p).unwrap_or_default();
        let from = resolve(&r.from);
        let same = |rb: &str| {
            let to = resolve(rb);
            !to.is_empty() && to == from
        };
        let moved = if r.to == r.id {
            "the row moved boards".to_string()
        } else {
            format!("the row moved from {}", r.id)
        };
        let new_row = format!("{}:{}", r.board, r.to);
        let items = if r.file.is_empty() {
            owners::active_items(&s.dir)
        } else {
            match done_item(s, &r) {
                Ok(i) => vec![i],
                Err(rc) => return rc,
            }
        };
        let hits = rehome_hits(&items, &r, same);
        for (item, rb) in &hits {
            let (slug, f) = (&item.slug, PathBuf::from(&item.file));
            let mut kv = vec![("row", new_row.clone())];
            if hold::head(&f.to_string_lossy(), "from") == format!("board:{rb}:{}", r.id) {
                kv.push(("from", format!("board:{new_row}")));
            }
            if !r.prof.is_empty() {
                kv.push(("profile", r.prof.clone()));
            }
            if !r.owner.is_empty() {
                kv.push(("owner", r.owner.clone()));
            }
            let kv: Vec<(&str, &str)> = kv.iter().map(|(k, v)| (*k, v.as_str())).collect();
            if let Err(rc) = set_header(&f, &kv) {
                return rc;
            }
            item_set(&f, &format!("row={new_row} ({moved})"));
            println!("{slug}: row {new_row}");
        }
        drop(lock);
        if r.left == "open" {
            for (item, rb) in &hits {
                unmark_left(&story::Real, s, item, &format!("{rb}:{}", r.id));
            }
        }
        0
    })
}

/// The start mark `item` put on `row`, which it left: taken back unless another active item works the row, and
/// the row it works now marked. `items` is read again here, the queue lock gone.
fn unmark_left(n: &dyn Notes, s: &Setting, item: &owners::Item, row: &str) {
    let head = |k: &str| hold::head(&item.file, k);
    let live = owners::active_items(&s.dir);
    let who = (item.slug.as_str(), item.file.as_str());
    let (prof, owner) = (head("profile"), head("owner"));
    let said = setrows::repoint_row(n, Some(&live), &s.dir, who, row, &prof, &owner);
    said.out.iter().for_each(|l| println!("{l}"));
    said.err.iter().for_each(|l| eprintln!("{l}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::storytest::Fake;

    fn strs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_edit_keeps_the_header_and_the_comment_block() {
        let f = "slug: a\nrow: ar:ar-1\n---\nold task\nmore\n\n## Comments\n2026-12-19T09:00:00Z human: keep\n";
        assert_eq!(
            with_task(f, "new task"),
            "slug: a\nrow: ar:ar-1\n---\nnew task\n\n## Comments\n2026-12-19T09:00:00Z human: keep\n"
        );
        assert_eq!(
            with_task("slug: b\n---\nold\n", "line one\nline two"),
            "slug: b\n---\nline one\nline two\n"
        );
    }

    #[test]
    fn a_row_id_is_a_board_code_and_a_number() {
        assert!(row_id("ar-10639"));
        assert!(row_id("Game_x-y-2"));
        assert!(!row_id("10-2"));
        assert!(!row_id("ar-"));
        assert!(!row_id("ar"));
        assert!(!row_id("ar-1x"));
    }

    #[test]
    fn rehome_refuses_a_bad_call_as_the_bash_did() {
        let ok = rehome_args(&strs(&["ar-5", "--from", "old", "--board", "new"])).unwrap();
        assert_eq!((ok.to.as_str(), ok.only.as_str()), ("ar-5", ""));
        let err = |v: &[&str]| rehome_args(&strs(v)).unwrap_err();
        assert!(err(&["x"]).starts_with("usage: agent-queue rehome"));
        assert_eq!(err(&["ar-5", "--from"]), "--from needs a project");
        assert_eq!(
            err(&["ar-5", "--nope", "x"]),
            "rehome: unknown argument: --nope"
        );
        assert_eq!(
            err(&["ar-5", "--from", "a"]),
            "rehome needs --from <project> and --board <project>"
        );
        assert_eq!(
            err(&["ar-5", "--from", "a", "--board", "b", "--owner", "bot"]),
            "rehome --owner is agent or human, not bot"
        );
        assert_eq!(
            err(&["ar-5", "--from", "a", "--board", "b", "--to", "ar-5", "--slug", "s"]),
            "rehome --to needs a row id and --slug <slug>"
        );
        assert_eq!(
            err(&["ar-5", "--from", "a", "--board", "b", "--slug", "s"]),
            "rehome --slug goes with --to: a row that moved boards takes every item on it"
        );
        assert_eq!(
            err(&["ar-5", "--from", "a", "--board", "b", "--file", "f.md"]),
            "rehome --file goes with --to and --slug"
        );
        let to = [
            "ar-5", "--from", "a", "--board", "b", "--to", "ar-6", "--slug", "s",
        ];
        let left = |more: &[&str]| rehome_args(&strs(&[&to[..], more].concat()));
        assert_eq!(left(&["--left", "open"]).unwrap().left, "open");
        let why = "rehome --left is open, and goes with --to and --slug of an active item";
        assert_eq!(left(&["--left", "started"]).unwrap_err(), why);
        assert_eq!(left(&["--left", "open", "--file", "f"]).unwrap_err(), why);
        assert_eq!(
            err(&["ar-5", "--from", "a", "--board", "b", "--left", "open"]),
            why
        );
    }

    #[test]
    fn rehome_moves_the_items_on_the_id_of_the_board_it_left() {
        let item = |slug: &str, row: &str| owners::Item {
            slug: slug.into(),
            row: row.into(),
            ..owners::Item::default()
        };
        let items = [
            item("a", "Old:AR-5"),
            item("b", "other:ar-5"),
            item("c", "folded:ar-5"),
            item("d", "old:ar-50"),
        ];
        let r = rehome_args(&strs(&["ar-5", "--from", "old", "--board", "new"])).unwrap();
        let hits = rehome_hits(&items, &r, |rb| rb == "folded");
        let hits: Vec<_> = hits
            .iter()
            .map(|(i, rb)| (i.slug.as_str(), rb.as_str()))
            .collect();
        assert_eq!(hits, [("a", "Old"), ("c", "folded")]);
    }

    #[test]
    fn an_edit_rewrites_the_row_brief_or_says_why_not() {
        let feed = r#"{"rows":[{"project":"ar","id":"ar-1","text":"Old words"}]}"#;
        let n = Fake::new(&[("board --json", 0, feed)]);
        assert!(edit_row(&n, "a", "ar:ar-1", "lab", "", "Old words\nnew detail").is_ok());
        assert!(n.saw("lab|ptask ar --owner agent edit ar-1 --allow-unbriefed --brief=new detail"));
        let n = Fake::new(&[("board --json", 0, r#"{"rows":[]}"#)]);
        assert_eq!(edit_row(&n, "a", "ar:ar-1", "", "human", "x"), Err(1));
        let n = Fake::new(&[("board --json", 0, feed), ("edit", 1, "bad\nno such row\n")]);
        assert_eq!(edit_row(&n, "a", "ar:ar-1", "", "human", "x"), Err(1));
        assert!(n.saw("ptask ar edit ar-1"));
    }
}
