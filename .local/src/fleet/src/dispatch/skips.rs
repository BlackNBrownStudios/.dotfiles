//! ITEM_SKIPS, the gate each held queue item last had a skipped event for (`slug TAB gate TAB
//! epoch`, core.sh item_skip): its one writer. A stamp 30 days old goes: its item ended, or it
//! still waits on that gate and writes the event again. The read and rewrite hold
//! `$ITEM_SKIPS.lock`: a round's launches clear their stamps at once, and a kick writes beside a pass.

use super::op::Ops;
use super::sys::TOOL;
use agent_core::files::{flock_within, Mode};
use fleet_base::call::{say, Call};
use std::fs::{self, File, OpenOptions};
use std::path::Path;

pub(crate) const OPS: &Ops = &[("item-skips-put", &[], 2, put_op)];

const KEEP_S: i64 = 30 * 86400; // mechanism: a stamp a month old is an ended item's
const LOCK_S: u64 = 30; // mechanism: the bash flock -w 30 this keeps

/// `item-skips-put SLUG [GATE]`: the slug's stamp set to GATE, or dropped with none. A stamp it could
/// not write is said and fails nothing: the next skip writes it again.
fn put_op(c: &Call) -> Result<i32, String> {
    let slug = c.word(0, "SLUG")?;
    let gate = c.words.get(1).map(String::as_str).filter(|g| !g.is_empty());
    put(
        Path::new(&super::sys::item_skips()),
        slug,
        gate,
        agent_core::now(),
    );
    Ok(0)
}

/// The slug's stamp set to <gate>: the skipped event for it went out (kickprep.rs item_skip).
pub(super) fn stamp(slug: &str, gate: &str) {
    let path = super::sys::item_skips();
    put(Path::new(&path), slug, Some(gate), agent_core::now());
}

/// The item started: a later hold is a new gate. A slug with no stamp writes nothing.
pub(super) fn clear(slug: &str) {
    let path = super::sys::item_skips();
    let stamped = fs::read_to_string(&path)
        .is_ok_and(|t| t.lines().any(|l| l.starts_with(&format!("{slug}\t"))));
    if stamped {
        put(Path::new(&path), slug, None, agent_core::now());
    }
}

/// The lines of `text` kept past one put: not the slug's, and stamped within the month.
fn kept(text: &str, slug: &str, gate: Option<&str>, now: i64) -> String {
    let mut out: String = text
        .lines()
        .filter(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            f[0] != slug
                && f.get(2).and_then(|t| t.parse::<i64>().ok()).unwrap_or(0) >= now - KEEP_S
        })
        .map(|l| format!("{l}\n"))
        .collect();
    if let Some(g) = gate {
        out.push_str(&format!("{slug}\t{g}\t{now}\n"));
    }
    out
}

fn put(path: &Path, slug: &str, gate: Option<&str>, now: i64) {
    if let Some(dir) = path.parent() {
        if fs::create_dir_all(dir).is_err() {
            return;
        }
    }
    let lock = format!("{}.lock", path.display());
    let held = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&lock)
        .and_then(|f: File| flock_within(f, Mode::Exclusive, LOCK_S));
    let Ok(Some(_held)) = held else {
        say(
            TOOL,
            &format!("item skips: {lock} held {LOCK_S} s, the stamp of {slug} is not written"),
        );
        return;
    };
    let Some(text) = fleet_store::store::read_or_set_aside(path) else {
        return;
    };
    agent_core::files::report_write(
        path,
        agent_core::files::replace(path, kept(&text, slug, gate, now)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;

    #[test]
    fn a_put_drops_the_slugs_old_stamp_and_any_a_month_old() {
        let now = 100 * 86400;
        let text = format!(
            "a\tg1\t{now}\nb\tg2\t{}\nc\tg3\t{}\n",
            now - KEEP_S - 1,
            now - KEEP_S
        );
        assert_eq!(
            kept(&text, "a", None, now),
            format!("c\tg3\t{}\n", now - KEEP_S)
        );
        assert_eq!(
            kept(&text, "a", Some("g9"), now),
            format!("c\tg3\t{}\na\tg9\t{now}\n", now - KEEP_S)
        );
        assert_eq!(kept("", "x", Some("g"), 5), "x\tg\t5\n");
    }

    #[test]
    fn put_writes_the_file_and_its_parent() {
        let s = Scratch::new("skips");
        let path = s.0.join("state/item-skips.tsv");
        put(&path, "a", Some("g"), 7);
        put(&path, "b", Some("h"), 7);
        put(&path, "a", None, 7);
        assert_eq!(fs::read_to_string(&path).unwrap(), "b\th\t7\n");
    }

    #[test]
    fn put_sets_a_file_it_cannot_read_aside_whole_before_it_writes() {
        let s = Scratch::new("skips-bad");
        let path = s.0.join("item-skips.tsv");
        let bad = b"a\tg\t7\n\xff\n";
        fs::write(&path, bad).unwrap();
        put(&path, "b", Some("h"), 7);
        assert_eq!(fs::read_to_string(&path).unwrap(), "b\th\t7\n");
        let aside: Vec<_> = fs::read_dir(&s.0)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".item-skips.tsv.unreadable-")
            })
            .collect();
        assert_eq!(aside.len(), 1, "the unread stamps are kept beside it");
        assert_eq!(fs::read(aside[0].path()).unwrap(), bad);
    }
}
