//! agent-queue `restore <slug> [--why <text>]`: a dropped item back on the queue, the list store contract's
//! restore (~/.local/src/docs/stores.md). A dropped item is the newest done one with the slug that closed
//! cancelled and was not handed back to its row (`dropped` lists the same, lists.rs is_dropped). It goes to
//! queued, where every item starts: a drop of a running one closed its session, so its run cannot go on, and
//! the next pass starts it again. Its drop stamps (status, cancelled_by:, cancel_why:, cancel_as:,
//! cancel_cause:) and launch stamps go as a reopen --queue drops them; pos: stays, so a queued item keeps its
//! place. note: says what was restored and why. Its board row, which reap dropped with an as or the human's
//! words or un-started otherwise, is reopened when it is no longer open and started again, through notes once
//! the queue lock is let go, as reopen does (reopen.rs reopen_row). Refused while the slug is active, when the
//! newest close was not a drop (reopen takes a failed close, an ok one is new work), or when another live item
//! works its row or owns its cause.

use super::add::Setting;
use super::addops::die;
use super::board::{self, NOTES};
use super::moveverbs::{event, mark, owned, queued_stamps, write};
use super::owners::{self, Ask};
use super::reopen::{colon, owners_free, CLOSE_DROPS, RETURN_DROPS};
use super::setrows::{agent_lane, split};
use super::setverbs::{exclusive, find, transition};
use super::{hold, store, writers};
use crate::queue_item::Item;
use crate::requeue::REQUEUE_DROPS;
use crate::store::set::{pair, Pair};
use fleet_base::clock;
use std::path::{Path, PathBuf};

const RESTORE_USAGE: &str = "usage: agent-queue restore <slug> [--why <text>]";

/// `<slug> [--why <text>]`, the why one line.
fn restore_args(args: &[String]) -> Result<(String, String), String> {
    let Some(slug) = args
        .first()
        .filter(|s| !s.is_empty() && !s.starts_with("--"))
    else {
        return Err(RESTORE_USAGE.into());
    };
    let why = match &args[1..] {
        [] => String::new(),
        [flag, v] if flag == "--why" && !v.is_empty() => v.clone(),
        [flag, ..] if flag == "--why" => return Err("--why needs a reason".into()),
        _ => return Err(RESTORE_USAGE.into()),
    };
    if why.contains('\n') {
        return Err("--why is one line".into());
    }
    Ok((slug.clone(), why))
}

/// Why a done item is no drop to restore, none when it is one.
fn not_dropped(slug: &str, status: &str, end: &str) -> Option<String> {
    if status == "cancelled" && end == "returned" {
        return Some(format!("{slug} was returned to its board row, not dropped: its row runs again (agent-queue reopen takes one returned behind an ask)"));
    }
    if status != "cancelled" {
        let st = if status.is_empty() {
            "with no status"
        } else {
            status
        };
        return Some(format!("{slug} closed {st}, not dropped: a failed close goes back by agent-queue reopen, an ok one is new work (agent-queue add --repeat)"));
    }
    None
}

/// The note a restore leaves: the drop it undid (as and why) and the restore's why.
fn restore_note(as_: &str, why: &str, restore_why: &str) -> String {
    let as_ = if as_.is_empty() {
        String::new()
    } else {
        format!(" as {as_}")
    };
    format!(
        "restored from a drop{as_}{}{}",
        colon(why),
        colon(restore_why)
    )
}

/// The warning for a drop that closed on evidence (`done by <PR>: ...`, `duplicate of <twin>: ...`, which
/// drop --done-by and --dup-of write): the restore takes cancel_as: and cancel_why: off the header, so
/// the evidence is left in note: as text and the work may run again though a PR or a twin already did it.
/// A heuristic on the written form (drop_note in cancelverbs.rs): the reason opens `done by <owner/repo#N>:`
/// or `duplicate of <slug>:`; a word drop that happens to start so warns too, which costs a line of stderr.
fn evidence_loss(slug: &str, as_: &str, why: &str) -> Option<String> {
    let subject = |head: &str| {
        why.strip_prefix(head)
            .and_then(|r| r.split_once(": "))
            .is_some_and(|(who, _)| !who.is_empty() && !who.contains(' '))
    };
    let proof =
        (as_ == "done" && subject("done by ")) || (as_ == "duplicate" && subject("duplicate of "));
    proof.then(|| format!("{slug} was dropped on evidence ({why}): the restore takes that off its header, so it stays in note: as text only, and the work runs again though the evidence says it needs no run"))
}

/// What a restore writes on the done item's header: the queued stamps and its note, and the close, drop
/// and launch stamps off. pos: stays, the place a queued item had.
fn restore_fields(f: &Path, why: &str) -> (Vec<Pair>, Vec<&'static str>) {
    let mut pairs = queued_stamps(f, &clock::utc_z(clock::now()));
    pairs.push(pair(
        "note",
        &restore_note(
            &store::field(f, "cancel_as"),
            &store::field(f, "cancel_why"),
            why,
        ),
    ));
    let mut drops: Vec<&str> = CLOSE_DROPS.to_vec();
    drops.extend(RETURN_DROPS);
    drops.extend(REQUEUE_DROPS.iter().filter(|k| **k != "pos"));
    (pairs, drops)
}

/// Refused when another live item works the item's row: the work is under that item now.
fn row_free(items: &[Item], slug: &str, f: &Path) -> Result<(), i32> {
    let row = hold::item_row(&f.to_string_lossy());
    if row.is_empty() {
        return Ok(());
    }
    let ask = Ask {
        kind: "row",
        value: &row,
        me: slug,
        own_plan: "",
        ..Default::default()
    };
    let own = owners::owners(items, &ask).map_err(|_| {
        die(format!(
            "could not check the queue for an item on row {row}"
        ))
    })?;
    match own.first() {
        None => Ok(()),
        Some(o) => Err(die(format!(
            "{slug} was dropped from row {row}, and {} works that row now: nothing to restore",
            o.slug
        ))),
    }
}

/// A restore under the exclusive lock: the checks, one header write and the move. Ok is the item's new path.
fn restore_locked(s: &Setting, slug: &str, why: &str) -> Result<PathBuf, i32> {
    let _lock = exclusive(s)?;
    if find(s, slug, false)?.is_some() {
        return Err(die(format!("{slug} is still active: nothing to restore")));
    }
    let f =
        store::latest_done(&s.dir, slug).ok_or_else(|| die(format!("no finished item: {slug}")))?;
    if let Some(e) = not_dropped(
        slug,
        &store::field(&f, "status"),
        &store::field(&f, "end_reason"),
    ) {
        return Err(die(e));
    }
    let items = owners::active_items(&s.dir);
    row_free(&items, slug, &f)?;
    owners_free(&items, slug, &f)?;
    let lost = evidence_loss(
        slug,
        &store::field(&f, "cancel_as"),
        &store::field(&f, "cancel_why"),
    );
    let (pairs, drops) = restore_fields(&f, why);
    write(&f, &pairs, &drops)?;
    let dest = store::move_to(&s.dir, &f, "queued", "")
        .map_err(|_| die(format!("could not move {}", f.display())))?;
    event(
        "item-moved",
        &dest,
        "queued",
        &format!("restored: done (cancelled) -> queued{}", colon(why)),
    );
    println!("{slug}: done -> queued (restored)");
    if let Some(w) = lost {
        eprintln!("agent-queue: warning: {w}");
    }
    Ok(dest)
}

/// The restored item's board row, through notes with the lock let go: reopened when it is not open (reap
/// dropped it with the drop), then started as a queued item's row is. A row notes cannot read is reopened
/// too; a reopen that fails warns with the command, and a start that fails refuses with it.
fn restore_row(slug: &str, why: &str, dest: &Path) -> Result<(), i32> {
    let row = hold::item_row(&dest.to_string_lossy());
    if row.is_empty() {
        return Ok(());
    }
    let prof = store::field(dest, "profile");
    let agent = agent_lane(&store::field(dest, "owner"));
    let (b, id) = split(&row);
    let open = board::read(NOTES, &prof, &[id.to_string()]).is_some_and(|feed| {
        feed.rows
            .iter()
            .any(|r| r.project == b && r.id.as_deref() == Some(id) && r.open())
    });
    if !open {
        let rwhy = format!("queue item {slug} restored{}", colon(why));
        if !writers::ptask(&prof, b, agent, &owned(&["reopen", id, "--why", &rwhy])) {
            let hint =
                writers::ptask_hint(&prof, b, agent, &owned(&["reopen", id, "--why", "<why>"]));
            eprintln!("agent-queue: {slug}: board row {id} on {b} was not reopened; if it is closed: {hint}");
        }
    }
    let start = owned(&["start", id]);
    if !writers::ptask(&prof, b, agent, &start) {
        return Err(die(format!(
            "{slug} is queued, but its board row {id} on {b} could not be started again: {}",
            writers::ptask_hint(&prof, b, agent, &start)
        )));
    }
    mark(dest, "start");
    println!("{slug}: board row {id} started again");
    Ok(())
}

/// `agent-queue restore <slug> [--why <text>]`.
pub fn restore(args: &[String]) -> i32 {
    transition(args, |s| {
        let (slug, why) = match restore_args(args) {
            Ok(a) => a,
            Err(e) => return die(e),
        };
        match restore_locked(s, &slug, &why).and_then(|dest| restore_row(&slug, &why, &dest)) {
            Ok(()) => 0,
            Err(rc) => rc,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn restore_args_take_a_slug_and_one_line_why() {
        assert_eq!(
            restore_args(&args(&["x"])).unwrap(),
            ("x".into(), String::new())
        );
        assert_eq!(
            restore_args(&args(&["x", "--why", "still needed"])).unwrap(),
            ("x".into(), "still needed".into())
        );
        for (a, want) in [
            (vec![], RESTORE_USAGE),
            (vec!["--why", "a"], RESTORE_USAGE),
            (vec!["x", "--as", "moot"], RESTORE_USAGE),
            (vec!["x", "--why"], "--why needs a reason"),
            (vec!["x", "--why", ""], "--why needs a reason"),
            (vec!["x", "--why", "a\nb"], "--why is one line"),
        ] {
            assert_eq!(restore_args(&args(&a)).unwrap_err(), want, "{a:?}");
        }
    }

    #[test]
    fn a_drop_on_evidence_warns_and_a_drop_on_a_word_does_not() {
        let w = evidence_loss("x", "done", "done by Org/game#8: its P3 did it").unwrap();
        assert!(
            w.contains("dropped on evidence (done by Org/game#8: its P3 did it)"),
            "{w}"
        );
        assert!(evidence_loss("x", "duplicate", "duplicate of twin: same").is_some());
        assert_eq!(evidence_loss("x", "moot", "done by Org/game#8: x"), None);
        assert_eq!(evidence_loss("x", "done", "the loader went"), None);
        assert_eq!(evidence_loss("x", "", ""), None);
        assert_eq!(
            evidence_loss("x", "done", "done by hand last week: x"),
            None
        );
        assert_eq!(
            evidence_loss("x", "duplicate", "duplicate of the old row"),
            None
        );
    }

    #[test]
    fn only_a_drop_is_restored() {
        assert_eq!(not_dropped("x", "cancelled", ""), None);
        assert!(not_dropped("x", "cancelled", "returned")
            .unwrap()
            .contains("returned to its board row"));
        assert!(not_dropped("x", "failed", "")
            .unwrap()
            .contains("closed failed, not dropped"));
        assert!(not_dropped("x", "", "")
            .unwrap()
            .contains("closed with no status"));
    }

    #[test]
    fn the_note_keeps_the_drop_and_the_why() {
        assert_eq!(restore_note("", "", ""), "restored from a drop");
        assert_eq!(
            restore_note("moot", "the loader went", "it came back"),
            "restored from a drop as moot: the loader went: it came back"
        );
    }

    #[test]
    fn a_restored_item_loses_its_close_keeps_its_place_and_says_where_it_ran() {
        let s = fleet_base::test_util::Scratch::new("restore-fields");
        let f = s.0.join("x.md");
        fleet_base::test_util::write(
            &f,
            "slug: x\nhost: ws\norigin: run\nstarted: 2026-12-01T00:00:00Z\npos: 3\ncancel_as: moot\ncancel_why: gone\n---\nbrief\n",
        );
        let (pairs, drops) = restore_fields(&f, "still needed");
        for want in [
            pair("ran_on", "ws"),
            pair("last_origin", "run"),
            pair("first_started", "2026-12-01T00:00:00Z"),
            pair("note", "restored from a drop as moot: gone: still needed"),
        ] {
            assert!(pairs.contains(&want), "{want:?} in {pairs:?}");
        }
        assert!(drops.contains(&"status") && drops.contains(&"end_reason"));
        assert!(drops.contains(&"cancel_why") && !drops.contains(&"pos"));
    }
}
