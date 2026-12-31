//! The one writer of the overrides file (`key|value|from|until|by` rows) and the row edits the
//! `settings` CLI makes with it: a standing override, a window, an end. A write takes the file's
//! lock, runs its edit on the rows, drops the windows that have ended (a malformed row is kept, so
//! it still stops its readers until an end drops it) and replaces the file whole, so a reader never
//! sees half a write. An edit that fails leaves the file as it was. Each set, end and refused
//! change also appends a line to the history beside it (`log`), so this file is the store's one writer.

use super::{live_rows, text_if_there, Paths};
use crate::files::{flock_within, replace_private, Mode};
use serde_json::Value;
use std::path::Path;

/// How long a write waits for another one's lock.
const LOCK_SECS: u64 = 10; // mechanism: a write holds the lock for one small file's rewrite

/// One row of the overrides file; `by` holds the rest of the line.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub k: String,
    pub v: String,
    pub f: String,
    pub u: String,
    pub by: String,
}

impl Row {
    pub fn parse(line: &str) -> Row {
        let mut p = line.splitn(5, '|');
        let mut at = || p.next().unwrap_or("").to_string();
        Row {
            k: at(),
            v: at(),
            f: at(),
            u: at(),
            by: at(),
        }
    }

    pub fn line(&self) -> String {
        format!("{}|{}|{}|{}|{}", self.k, self.v, self.f, self.u, self.by)
    }

    /// A standing override: no end.
    pub fn standing(&self) -> bool {
        self.u.is_empty()
    }

    fn num(s: &str) -> i64 {
        s.parse().unwrap_or(0)
    }
}

/// The rows an edit of one key starts from: every row but a malformed one of that key, which is
/// in `dropped` (a set or an end of a key is how its bad row is cleared; another key's stays).
pub struct Kept {
    pub rows: Vec<Row>,
    pub dropped: Vec<Row>,
}

/// The rows of `text` for an edit of `key`; `ok` says whether a row of it is well formed.
pub fn keep_rows(text: &str, key: &str, ok: impl Fn(&Row) -> bool) -> Kept {
    let mut kept = Kept {
        rows: Vec::new(),
        dropped: Vec::new(),
    };
    for l in text.lines() {
        let r = Row::parse(l);
        if r.line() == "||||" {
            continue;
        }
        if r.k == key && !ok(&r) {
            kept.dropped.push(r);
        } else {
            kept.rows.push(r);
        }
    }
    kept
}

fn text_of<'a>(rows: impl Iterator<Item = &'a Row>) -> String {
    rows.map(|r| r.line() + "\n").collect()
}

/// The rows with `key`'s standing override set to `v`, in place of its last one.
pub fn put_standing(kept: &Kept, key: &str, v: &str, now: i64, by: &str) -> String {
    let mut out = text_of(kept.rows.iter().filter(|r| !(r.k == key && r.standing())));
    out.push_str(&format!("{key}|{v}|{now}||{by}\n"));
    out
}

/// The rows with a window of `key` from `from` until `until`; Err is the live window of `key` it
/// overlaps.
pub fn put_window(
    kept: &Kept,
    key: &str,
    v: &str,
    (from, until): (i64, i64),
    now: i64,
    by: &str,
) -> Result<String, Row> {
    if let Some(r) = kept.rows.iter().find(|r| {
        let (f, u) = (Row::num(&r.f), Row::num(&r.u));
        r.k == key && !r.standing() && u > now && f < until && from < u
    }) {
        return Err(r.clone());
    }
    let mut out = text_of(kept.rows.iter());
    out.push_str(&format!("{key}|{v}|{from}|{until}|{by}\n"));
    Ok(out)
}

/// Why an end found nothing to end.
#[derive(Debug, PartialEq)]
pub enum NoRow {
    Standing,
    Window,
}

/// The rows with `key`'s standing override (no `from`) or its window that starts at `from` and has
/// not ended removed. A malformed row of `key` dropped is the standing end asked for: it is what
/// stopped the key's readers, and the standing override, if there is one, stays.
pub fn drop_row(kept: &Kept, key: &str, from: Option<i64>, now: i64) -> Result<String, NoRow> {
    let Some(from) = from else {
        if !kept.dropped.is_empty() {
            return Ok(text_of(kept.rows.iter()));
        }
        if !kept.rows.iter().any(|r| r.k == key && r.standing()) {
            return Err(NoRow::Standing);
        }
        return Ok(text_of(
            kept.rows.iter().filter(|r| !(r.k == key && r.standing())),
        ));
    };
    let f = from.to_string();
    let named = |r: &&Row| r.k == key && r.f == f;
    let live = kept
        .rows
        .iter()
        .filter(named)
        .any(|r| crate::digits(&r.u) && Row::num(&r.u) > now);
    if !live {
        return Err(NoRow::Window);
    }
    Ok(text_of(
        kept.rows.iter().filter(|r| !(named(r) && !r.standing())),
    ))
}

/// Run `edit` on the overrides file's text under its lock and write what it returns, less the
/// windows ended by now. Err is the lock held past its wait, an unwritable file, or the edit's own
/// error, after which the file is as it was.
pub fn write(
    paths: &Paths,
    edit: impl FnOnce(&str) -> Result<String, String>,
) -> Result<(), String> {
    let file = &paths.overrides;
    if let Some(d) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).map_err(|e| format!("cannot make {}: {e}", d.display()))?;
    }
    let lock = crate::files::with_suffix(file, ".lock");
    let held = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&lock)
        .and_then(|f| flock_within(f, Mode::Exclusive, LOCK_SECS))
        .map_err(|e| format!("cannot lock {}: {e}", lock.display()))?;
    let Some(_held) = held else {
        return Err(format!("{} is held by another write", lock.display()));
    };
    let text = text_if_there(file)?.unwrap_or_default();
    let out = live_rows(&edit(&text)?, paths.now as f64);
    replace_private(file, out.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", file.display()))
}

/// A string as a JSON string, for a record written in its own key order.
fn js(s: &str) -> String {
    Value::from(s).to_string()
}

/// `tonumber` of a non-empty field, else null.
fn jn(s: &str) -> Result<String, String> {
    if s.is_empty() {
        return Ok("null".into());
    }
    s.parse::<serde_json::Number>()
        .map(|n| n.to_string())
        .map_err(|_| format!("'{s}' is not a number for the settings history"))
}

fn append(file: &Path, line: &str) -> Result<(), String> {
    use std::io::Write;
    if let Some(d) = file.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).map_err(|e| format!("cannot make {}: {e}", d.display()))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)
        .and_then(|mut f| f.write_all(format!("{line}\n").as_bytes()))
        .map_err(|e| format!("cannot append to {}: {e}", file.display()))
}

/// One line appended to the history, the record `settings history` reads: OP is set, end or refused;
/// an empty VALUE, FROM or UNTIL is null.
pub fn log(
    paths: &Paths,
    op: &str,
    key: &str,
    value: &str,
    from: &str,
    until: &str,
    by: &str,
) -> Result<(), String> {
    let value = if value.is_empty() {
        "null".into()
    } else {
        js(value)
    };
    let line = format!(
        "{{\"at\":{},\"op\":{},\"key\":{},\"value\":{value},\"from\":{},\"until\":{},\"by\":{}}}",
        paths.now,
        js(op),
        js(key),
        jn(from)?,
        jn(until)?,
        js(by)
    );
    append(&paths.history(), &line)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(text: &str, key: &str) -> Kept {
        keep_rows(text, key, |r| !r.v.is_empty())
    }

    #[test]
    fn a_malformed_row_of_the_key_is_dropped_and_another_keys_stays() {
        let k = kept("a||1||x\nb||1||y\na|2|1||z\n\n", "a");
        assert_eq!(k.dropped, vec![Row::parse("a||1||x")]);
        assert_eq!(text_of(k.rows.iter()), "b||1||y\na|2|1||z\n");
    }

    #[test]
    fn a_standing_set_replaces_the_last_one_and_keeps_windows() {
        let k = kept("a|1|5||h\na|2|5|99|h\n", "a");
        assert_eq!(
            put_standing(&k, "a", "3", 10, "hand"),
            "a|2|5|99|h\na|3|10||hand\n"
        );
    }

    #[test]
    fn a_window_that_overlaps_a_live_one_is_refused_and_one_after_it_is_not() {
        let k = kept("a|1|10|20|h\n", "a");
        assert_eq!(
            put_window(&k, "a", "2", (15, 25), 5, "x"),
            Err(Row::parse("a|1|10|20|h"))
        );
        assert_eq!(
            put_window(&k, "a", "2", (20, 25), 5, "x").unwrap(),
            "a|1|10|20|h\na|2|20|25|x\n"
        );
    }

    #[test]
    fn an_end_takes_the_named_row_or_says_there_is_none() {
        let k = kept("a|1|5||h\na|2|10|20|h\n", "a");
        assert_eq!(drop_row(&k, "a", None, 5).unwrap(), "a|2|10|20|h\n");
        assert_eq!(drop_row(&k, "a", Some(10), 5).unwrap(), "a|1|5||h\n");
        assert_eq!(drop_row(&k, "a", Some(10), 30), Err(NoRow::Window));
        assert_eq!(drop_row(&kept("", "a"), "a", None, 5), Err(NoRow::Standing));
        // a malformed row dropped is the standing end, and the standing override stays
        let bad = kept("a||5||h\na|1|5||h\n", "a");
        assert_eq!(drop_row(&bad, "a", None, 5).unwrap(), "a|1|5||h\n");
    }

    #[test]
    fn an_unreadable_overrides_file_is_refused_not_rewritten_without_its_rows() {
        let d = std::env::temp_dir().join(format!("settings-write-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let file = d.join("overrides");
        let paths = Paths {
            registry: d.join("registry.json"),
            overrides: file.clone(),
            repo: d.clone(),
            now: 10,
        };
        // missing: an empty file, and the write makes it
        write(&paths, |t| Ok(format!("{t}a|1|5||h\n"))).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "a|1|5||h\n");
        // not UTF-8: the write is refused and the bytes stay
        let bad = b"a|1|5||h\nb|\xff|5||h\n";
        std::fs::write(&file, bad).unwrap();
        assert!(write(&paths, |t| Ok(format!("{t}c|1|5||h\n"))).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), bad);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
