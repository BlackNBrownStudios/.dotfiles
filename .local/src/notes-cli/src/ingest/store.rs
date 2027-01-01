//! Writing the record: one append under its lock, a worker's record imported, and the prune that
//! keeps it to its last days.

use super::*;
use std::fs;
use std::io::Write;

/// The days the record keeps: a week, so judge-eval's 48h settle window leaves five days of
/// scored verdicts. It kept 30 under a fixed 32 MB cap, which at the fleet's volume held under two
/// days, so every settle-window verdict stayed pending (ar-5881).
pub(super) const KEEP_DAYS: i64 = 7;
/// One day of the record at the fleet's volume, with headroom: 10.5 to 12 MB a day, measured
/// 2026-11-24..25. Thirty such days would be over 300 MB, read whole by every full reader (`notes
/// today` on each shell start, the hub page, judge-eval), so the days come down, not the cap up.
const DAY_BYTES: usize = 14 * 1024 * 1024;
/// A prune cuts the record to its last [`KEEP_DAYS`], and then to its newest [`PRUNE_TO_BYTES`]
/// when those days still run over, so the page's read stays bounded. The byte cut follows the days
/// (KEEP_DAYS of DAY_BYTES), so it never takes a day the days cut kept at normal volume.
pub(super) const PRUNE_TO_BYTES: usize = KEEP_DAYS as usize * DAY_BYTES;
/// Past this size the record is pruned. It is a quarter over the cut, so a prune runs once per that
/// many bytes of appends, never on each: a rewrite replaces the file, and a `tail -F` reader
/// (coord-watch) re-reads it whole.
pub(super) const MAX_BYTES: u64 = (PRUNE_TO_BYTES + PRUNE_TO_BYTES / 4) as u64;

/// Append `ev`. Best effort, like the inbox flag: a record that cannot be written must not
/// fail the move it describes, so the error goes to stderr and the write stands.
/// One `split` event for each list `from` had split, its size in `why`, and a line on stdout.
pub fn record_splits(p: &Profile, from: &str, lists: &[(String, usize)]) {
    for (text, n) in lists {
        let why = Some(format!("{n} lines"));
        record(
            p,
            &Event {
                why,
                ..Event::new("split", from, "", text)
            },
        );
        println!("{from}: split into {n} lines: {text}");
    }
}

/// Append `ev` to the JSONL file `path` as one line, making its directory, and return the file's size
/// after. One write, so two sessions appending at once cannot interleave within a line. An intake or
/// row-write event with no [`Event::key`] has it stamped here, so every writer's events carry it.
pub(crate) fn append(path: &std::path::Path, ev: &Event) -> std::io::Result<u64> {
    let line = encode(ev)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    f.write_all(format!("{line}\n").as_bytes())?;
    Ok(f.metadata()?.len())
}

/// `ev` as its JSONL line with no newline, its [`Event::key`] stamped as [`append`] says.
pub(crate) fn encode(ev: &Event) -> std::io::Result<String> {
    let keyed;
    let ev = if ev.key.is_none() && ev.is_intake() {
        keyed = Event {
            key: Some(agent_core::lines::fold_line(&ev.text)),
            ..ev.clone()
        };
        &keyed
    } else {
        ev
    };
    serde_json::to_string(ev).map_err(std::io::Error::other)
}

pub fn record(p: &Profile, ev: &Event) {
    let path = path(p);
    let res = (|| -> std::io::Result<()> {
        let _one_writer = lock(&path)?;
        if append(&path, ev)? > MAX_BYTES || outlived(&path) {
            prune(&path, PRUNE_TO_BYTES)?;
        }
        Ok(())
    })();
    // `notes log` on another host reads this host's agent rows from its ledger, not this record; the
    // keyed dedupe reads its triage verdicts there too.
    crate::intake_ledger::note(p, ev);
    if let Err(e) = res {
        eprintln!("ingest record not written ({}): {e}", path.display());
    }
}

/// The lines of a fleet worker's record (`input`) this record should take: every event `have`
/// does not hold word for word, and the instant the next read starts from (two hours before the
/// newest any line of `input` carries). A line that does not read as an event is skipped.
/// A row write with no item counts too: notes sync carries the worker's sheets, never its
/// record, so fleet-bench dated a row reopened on a worker by its first add (tr-550, ar-6525).
pub(super) fn lines_to_import<'a>(
    have: &std::collections::HashSet<&str>,
    input: &'a str,
) -> (Vec<&'a str>, Option<String>) {
    let mut newest: Option<(chrono::DateTime<chrono::FixedOffset>, String)> = None;
    let mut take: Vec<&str> = vec![];
    // A worker's first read, with no cursor, is its whole record: tens of thousands of lines.
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for l in input.lines() {
        let Ok(e) = serde_json::from_str::<Event>(l) else {
            continue;
        };
        if let Ok(at) = chrono::DateTime::parse_from_rfc3339(&e.ts) {
            if newest.as_ref().is_none_or(|(n, _)| at > *n) {
                newest = Some((at, e.ts.clone()));
            }
        }
        if !have.contains(l) && seen.insert(l) {
            take.push(l);
        }
    }
    // An overlap behind the newest line read: the reader compares instants as text, which misorders
    // lines across a DST change (one hour) and a line stamped just before the cursor but written
    // after it. The overlap is re-read and dropped as already held.
    let cursor = newest.map(|(at, _)| {
        (at - chrono::Duration::seconds(IMPORT_OVERLAP_SECS))
            .to_rfc3339_opts(chrono::SecondsFormat::Nanos, false)
    });
    (take, cursor)
}

/// Append the events of a fleet worker's record that this one lacks: a worker keeps its own
/// `ingest.jsonl`, so what its sessions did to an item (moved it to done, merged it) or to a
/// row (added, reopened, moved it) never reached the record the pipeline and fleet-bench read. Returns how many lines it took and the instant the
/// next read starts from, which the caller hands back to the worker's reader.
pub fn import(p: &Profile, input: &str) -> std::io::Result<(usize, Option<String>)> {
    let path = path(p);
    let _one_writer = lock(&path)?;
    // Only a missing record is empty: an unreadable one read as empty takes every line again.
    let have_text = agent_core::files::read_or_empty(&path)?;
    let have: std::collections::HashSet<&str> = have_text.lines().collect();
    let (take, newest) = lines_to_import(&have, input);
    if take.is_empty() {
        return Ok((0, newest));
    }
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    if let Some(at) = catch_up_at(&have_text, &take) {
        // Older than the overlap, appended they would end hub-core record_day's backward read early:
        // they go in at their stamps' place, and only the bytes from there on are rewritten.
        let mut last = None;
        let mut tail: Vec<(Option<chrono::DateTime<chrono::FixedOffset>>, &str)> = have_text[at..]
            .lines()
            .chain(take.iter().copied())
            .map(|l| {
                last = stamp(l).or(last);
                (last, l)
            })
            .collect();
        // Stable, so lines of one stamp keep their order.
        tail.sort_by_key(|(t, _)| *t);
        let mut text = have_text[..at].to_string();
        tail.iter().for_each(|(_, l)| text.extend([*l, "\n"]));
        // Marked first: a mark with no rewrite after it costs a re-read, a rewrite with no mark loses the lines.
        rewound(&path, at)?;
        crate::md::write_atomic(&path, &text).map_err(std::io::Error::other)?;
        return Ok((take.len(), newest));
    }
    let block: String = take.iter().map(|l| format!("{l}\n")).collect();
    // One write, as `record` does, so a session appending at once cannot interleave within a line.
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?
        .write_all(block.as_bytes())?;
    Ok((take.len(), newest))
}

/// How far behind the newest line read the next import of a worker starts ([`lines_to_import`]), so
/// how far behind the record's newest stamp an import may append a line and leave it in the order
/// hub-core `record_day` reads back through (its `IMPORT_LATE`, which is this number).
const IMPORT_OVERLAP_SECS: i64 = 2 * 3600; // mechanism: covers a DST hour and a line written after the cursor

/// The byte of `have` where the lines of `take` go in, when one of them is stamped more than
/// [`IMPORT_OVERLAP_SECS`] before the record's newest line (a worker out of reach for longer, or its
/// first read): the start of the run of lines back from the end stamped after the oldest of `take`.
/// None when an append keeps the record readable back from its end, as it does for every import
/// within the overlap, so a reader following the file (coord-watch's `tail -F`) sees no rewrite then.
fn catch_up_at(have: &str, take: &[&str]) -> Option<usize> {
    let overlap = chrono::Duration::seconds(IMPORT_OVERLAP_SECS);
    let oldest = take.iter().filter_map(|l| stamp(l)).min()?;
    // Read back only to a line more than the overlap older than the newest so far: no line is
    // stamped more than the overlap before any line ahead of it, so none before is newer.
    let mut newest = None;
    for t in have.lines().rev().filter_map(stamp) {
        if newest.is_some_and(|n| t < n - overlap) {
            break;
        }
        newest = newest.max(Some(t));
    }
    if oldest >= newest? - overlap {
        return None;
    }
    let mut at = have.len();
    while at > 0 {
        let end = have[..at].strip_suffix('\n').map_or(at, str::len);
        let start = have[..end].rfind('\n').map_or(0, |i| i + 1);
        if stamp(&have[start..end]).is_some_and(|t| t <= oldest) {
            break;
        }
        at = start;
    }
    Some(at)
}

/// Lower the record's rewind mark to `at`: the lowest byte of the record rewritten since its reader
/// took the mark. The bytes before it are as they were, so fleet-dispatch `pull_live`, which reads
/// the record from a byte offset, steps that offset back to the mark (taking it by a rename), and an
/// imported line older than its offset is still read. Written under the record's lock.
pub(super) fn rewound(path: &std::path::Path, at: usize) -> std::io::Result<()> {
    let mark = path.with_extension("rewound");
    // A mark that does not read or parse is 0, the whole record re-read: kept as `at` it could raise a
    // lower mark it hid and lose lines, and an error would leave it unhealed and stop every import.
    let at = match agent_core::files::read_or_empty(&mark) {
        Ok(s) if s.is_empty() => at,
        Ok(s) => s.trim().parse::<usize>().map_or(0, |w| w.min(at)),
        Err(_) => 0,
    };
    crate::md::write_atomic(&mark, &format!("{at}\n")).map_err(std::io::Error::other)
}

/// Keep the events of the last [`KEEP_DAYS`], then only the newest lines that fit in `keep_bytes`,
/// newest by stamp, not by place: `import` appends a worker's older lines at the end, and a cut by
/// place dropped this machine's later lines and kept them (ar-4902: 28 closes lost, chain drift).
/// The kept lines are written in stamp order. A line with no stamp is dated by the line before it.
pub(super) fn prune(path: &std::path::Path, keep_bytes: usize) -> std::io::Result<()> {
    let cut = chrono::Local::now().fixed_offset() - chrono::Duration::days(KEEP_DAYS);
    let text = fs::read_to_string(path)?;
    let mut last = None;
    let mut recent: Vec<(chrono::DateTime<chrono::FixedOffset>, &str)> = text
        .lines()
        .filter_map(|l| {
            last = stamp(l).or(last);
            last.map(|t| (t, l))
        })
        .filter(|(t, _)| *t >= cut)
        .collect();
    // Stable, so lines of one stamp keep their order.
    recent.sort_by_key(|(t, _)| *t);
    let mut size = 0;
    let from = recent
        .iter()
        .rposition(|(_, l)| {
            size += l.len() + 1;
            size > keep_bytes
        })
        .map_or(0, |i| i + 1);
    let kept: String = recent[from..]
        .iter()
        .map(|(_, l)| format!("{l}\n"))
        .collect();
    crate::md::write_atomic(path, &kept).map_err(std::io::Error::other)
}

/// The lock every writer of the record holds: `record` and `import` around each append, and a prune
/// around its read and rename, so a line appended between the two is never lost. The age prune
/// ([`outlived`]) runs that rewrite daily on every machine, where the size one ran rarely (ar-7910).
fn lock(path: &std::path::Path) -> std::io::Result<crate::md::FileLock> {
    crate::md::lock_file(&path.with_extension("lock")).map_err(std::io::Error::other)
}

/// Whether the record's first line is more than a day past [`KEEP_DAYS`], so a prune runs about once
/// a day on age as well as on size. A worker's own appends never reach [`MAX_BYTES`], so its record
/// kept every day it ever wrote; once it took the fleet lease, the closes of its worker-era items,
/// written on the old holder and pruned there, were never in it, and fleet-bench read each as chain
/// drift for good: 27 on razer-laptop, from 11-18 on 2026-12-07 (ar-7910). After a prune the first
/// line is the oldest, so it is the one to read.
pub(super) fn outlived(path: &std::path::Path) -> bool {
    use std::io::BufRead;
    let mut first = String::new();
    fs::File::open(path)
        .and_then(|f| std::io::BufReader::new(f).read_line(&mut first))
        .is_ok_and(|_| {
            stamp(&first).is_some_and(|t| {
                t < chrono::Local::now().fixed_offset() - chrono::Duration::days(KEEP_DAYS + 1)
            })
        })
}

/// The `ts` a record line opens with (`{"ts":"<RFC 3339>",...`), any zone.
pub(super) fn stamp(l: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    let rest = l.strip_prefix("{\"ts\":\"")?;
    chrono::DateTime::parse_from_rfc3339(&rest[..rest.find('"')?]).ok()
}
