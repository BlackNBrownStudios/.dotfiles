//! The chain event log's reopens (`row-last`) and board_orphan_started's first sightings
//! (`orphan-held`), the readers chain.sh's row_last, orphan_firsts, orphan_sight, orphans_held and
//! orphan_started_rows were. The jq that found the orphaned rows (row_owned) stays in chain.sh until
//! its one home is out of fleet-dispatch's bash (P73); these take its rows as a JSON array (`--rows`) or the chain-links lines on stdin. The
//! sightings code also keeps ready_unstarted_h's first sightings (ready.rs), under its own name.

use crate::clock::epoch;
use crate::json::{self, Value};
use crate::queue::lock::{flock_within, Mode};
use std::fs::{self, OpenOptions};
use std::path::Path;

/// `{"<from>:<id>": <epoch of its newest event>}` over the ingest record's lines that name one of
/// `actions` (literal words, as the grep -E alternation held), compact JSON. `{}` when the record
/// cannot be read: the KPI reading it then over-counts, never hides a lost close.
pub fn row_last(ingest: &Path, actions: &[&str]) -> String {
    let Ok(bytes) = fs::read(ingest) else {
        return "{}".into();
    };
    let text = String::from_utf8_lossy(&bytes);
    let marks: Vec<String> = actions
        .iter()
        .map(|a| format!("\"action\":\"{a}\""))
        .collect();
    let mut last: Vec<(String, i64)> = Vec::new();
    for line in text
        .split('\n')
        .filter(|l| marks.iter().any(|m| l.contains(m)))
    {
        let Some(e) = json::parse(line).filter(|v| matches!(v, Value::Obj(_))) else {
            continue;
        };
        let (id, from) = (e.or("id", &Value::Null), e.or("from", &Value::Null));
        let named = |v: &Value| v.as_str() != Some("") && !matches!(v, Value::Null);
        if !named(id) || !named(from) || !matches!(e.at("ts"), Value::Str(_)) {
            continue;
        }
        let Some(t) = e.at("ts").as_str().and_then(epoch) else {
            continue;
        };
        let k = format!("{}:{}", from.text(), id.text());
        match last.iter_mut().find(|(x, _)| *x == k) {
            Some(slot) => slot.1 = slot.1.max(t),
            None => last.push((k, t.max(0))),
        }
    }
    Value::Obj(
        last.into_iter()
            .map(|(k, t)| (k, Value::Num(t as f64)))
            .collect(),
    )
    .to_json()
}

/// What the sightings file holds and how a count reads it.
pub struct Sight<'a> {
    pub dir: &'a Path,
    /// the file's name: `DIR/chain.<name>.tsv`, locked by `chain.<name>.lock`
    pub name: &'a str,
    pub now: i64,
    /// a file written this long before `now` holds no sighting (CHAIN_ORPHAN_GAP_S)
    pub gap: i64,
    /// the reap's grace: a row counts once first seen this long before `now`
    pub grace: i64,
}

impl Sight<'_> {
    fn path(&self, ext: &str) -> std::path::PathBuf {
        self.dir.join(format!("chain.{}.{ext}", self.name))
    }
}

/// `{row: first sighting}` for each of `rows`: the sighting `text` (the file: the epoch of the
/// count that wrote it, then one `row<TAB>epoch` a line) holds for it, else `now`.
fn firsts(text: &str, s: &Sight, rows: &[String]) -> Vec<(String, f64)> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let at = lines
        .first()
        .and_then(|l| l.parse::<f64>().ok())
        .filter(|x| x.is_finite())
        .unwrap_or(0.0);
    let now = s.now as f64;
    let mut seen: Vec<(&str, f64)> = Vec::new();
    if now - at < s.gap as f64 {
        for l in lines.iter().skip(1) {
            let mut f = l.split('\t');
            if let (Some(r), Some(e), None) = (f.next(), f.next(), f.next()) {
                if !e.is_empty() && e.bytes().all(|b| b.is_ascii_digit()) {
                    seen.push((r, e.parse().unwrap_or(0.0)));
                }
            }
        }
    }
    let mut out: Vec<(String, f64)> = Vec::new();
    for r in rows {
        let first = seen
            .iter()
            .rev()
            .find(|(k, _)| k == r)
            .map_or(now, |(_, e)| e.min(now));
        match out.iter_mut().find(|(k, _)| k == r) {
            Some(slot) => slot.1 = first,
            None => out.push((r.clone(), first)),
        }
    }
    out
}

/// The rows first seen orphaned `grace` or more before now. With `keep` (the count's own pass,
/// holding `wait` seconds for the lock) the file is rewritten to hold just these rows, so two counts
/// at once lose no sighting; without it the file is only read.
pub fn held(s: &Sight, rows: &[String], keep: Option<u64>) -> Result<Vec<String>, String> {
    let cut = (s.now - s.grace) as f64;
    Ok(seen(s, rows, keep)?
        .into_iter()
        .filter(|(_, f)| *f <= cut)
        .map(|(k, _)| k)
        .collect())
}

/// Each of `rows` with its first sighting, as held reads them (`keep` the same).
pub fn seen(s: &Sight, rows: &[String], keep: Option<u64>) -> Result<Vec<(String, f64)>, String> {
    match keep {
        None => Ok(firsts(&read(&s.path("tsv")), s, rows)),
        Some(wait) => sight(s, rows, wait),
    }
}

fn read(p: &Path) -> String {
    fs::read(p).map_or_else(
        |_| String::new(),
        |b| String::from_utf8_lossy(&b).into_owned(),
    )
}

/// firsts, with the file rewritten under its own lock (chain_snapshot holds chain.lock across its
/// count, a different file).
fn sight(s: &Sight, rows: &[String], wait: u64) -> Result<Vec<(String, f64)>, String> {
    let (file, lock) = (s.path("tsv"), s.path("lock"));
    let bad = |what: &Path, e: std::io::Error| format!("{}: {e}", what.display());
    fs::create_dir_all(s.dir).map_err(|e| bad(s.dir, e))?;
    let held = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock)
        .map_err(|e| bad(&lock, e))?;
    let _held = flock_within(held, Mode::Exclusive, wait)
        .map_err(|e| bad(&lock, e))?
        .ok_or_else(|| format!("{}: not free in {wait}s", lock.display()))?;
    let all = firsts(&read(&file), s, rows);
    let mut text = format!("{}\n", s.now);
    for (k, f) in &all {
        text.push_str(&format!("{k}\t{}\n", json::num(*f)));
    }
    let tmp = s.path(&format!("{}.tmp", std::process::id()));
    fs::write(&tmp, text)
        .and_then(|()| fs::rename(&tmp, &file))
        .map_err(|e| {
            let _ = fs::remove_file(&tmp);
            bad(&file, e)
        })?;
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    fn rows(r: &[&str]) -> Vec<String> {
        r.iter().map(|s| s.to_string()).collect()
    }

    fn sight_at<'a>(dir: &'a Path, now: i64) -> Sight<'a> {
        Sight {
            dir,
            name: "orphans",
            now,
            gap: 100,
            grace: 30,
        }
    }

    #[test]
    fn row_last_keeps_each_rows_newest_matching_event() {
        let s = Scratch::new("row-last");
        let f = s.0.join("ingest.jsonl");
        write(
            &f,
            concat!(
                "{\"action\":\"reopened\",\"from\":\"p\",\"id\":\"a-1\",\"ts\":\"1970-01-01T00:00:10Z\"}\n",
                "{\"action\":\"reopened\",\"from\":\"p\",\"id\":\"a-1\",\"ts\":\"1970-01-01T00:00:50Z\"}\n",
                "{\"action\":\"reopened\",\"from\":\"p\",\"id\":\"a-1\",\"ts\":\"1970-01-01T00:00:20Z\"}\n",
                "{\"action\":\"added\",\"from\":\"p\",\"id\":\"a-2\",\"ts\":\"1970-01-01T00:01:00Z\"}\n",
                "{\"action\":\"reopened\",\"from\":\"\",\"id\":\"a-3\",\"ts\":\"1970-01-01T00:01:00Z\"}\n",
                "{\"action\":\"reopened\",\"from\":\"q\",\"id\":7,\"ts\":\"1970-01-01T00:02:00+00:00\"}\n",
                "{\"action\":\"reopened\",\"from\":\"q\",\"id\":\"a-4\",\"ts\":5}\n",
                "not json \"action\":\"reopened\"\n",
            ),
        );
        assert_eq!(row_last(&f, &["reopened"]), r#"{"p:a-1":50,"q:7":120}"#);
        assert_eq!(
            row_last(&f, &["added", "reopened"]),
            r#"{"p:a-1":50,"p:a-2":60,"q:7":120}"#,
        );
    }

    #[test]
    fn row_last_floors_an_epoch_before_1970_at_zero() {
        let s = Scratch::new("row-last-floor");
        let f = s.0.join("ingest.jsonl");
        write(
            &f,
            "{\"action\":\"reopened\",\"from\":\"p\",\"id\":\"old\",\"ts\":\"1969-12-31T23:59:00Z\"}\n",
        );
        assert_eq!(row_last(&f, &["reopened"]), r#"{"p:old":0}"#);
    }

    #[test]
    fn row_last_reads_an_unreadable_record_as_none() {
        assert_eq!(row_last(Path::new("/no/such/ingest"), &["reopened"]), "{}");
    }

    #[test]
    fn firsts_take_the_file_while_the_gap_holds_and_never_exceed_now() {
        let s = sight_at(Path::new("."), 1000);
        let file = "950\np:1\t900\np:2\t2000\nbad line\np:3\tx\np:4\t10\t20\n";
        let f = firsts(file, &s, &rows(&["p:1", "p:2", "p:3", "p:9", "p:1"]));
        let want: Vec<(String, f64)> = [
            ("p:1", 900.0),
            ("p:2", 1000.0),
            ("p:3", 1000.0),
            ("p:9", 1000.0),
        ]
        .iter()
        .map(|(k, v)| (k.to_string(), *v))
        .collect();
        assert_eq!(f, want);
        // a file written a gap or more before now holds none
        let old = firsts("900\np:1\t800\n", &s, &rows(&["p:1"]));
        assert_eq!(old[0].1, 1000.0);
        let none = firsts("", &s, &rows(&["p:1"]));
        assert_eq!(none[0].1, 1000.0);
    }

    #[test]
    fn a_row_counts_once_it_has_been_seen_for_the_grace() {
        let s = Scratch::new("orphan-held");
        let first = held(&sight_at(&s.0, 1000), &rows(&["p:1", "p:2"]), Some(5)).unwrap();
        assert!(first.is_empty(), "first sighting is now: inside the grace");
        let text = read(&s.0.join("chain.orphans.tsv"));
        assert_eq!(text, "1000\np:1\t1000\np:2\t1000\n");
        // 40s later p:1 is still orphaned, p:2 is not
        let next = held(&sight_at(&s.0, 1040), &rows(&["p:1"]), Some(5)).unwrap();
        assert_eq!(next, rows(&["p:1"]));
        assert_eq!(read(&s.0.join("chain.orphans.tsv")), "1040\np:1\t1000\n");
        // a read-only look leaves the file alone and sees the same rows
        let seen = held(&sight_at(&s.0, 1045), &rows(&["p:1", "p:3"]), None).unwrap();
        assert_eq!(seen, rows(&["p:1"]));
        assert_eq!(read(&s.0.join("chain.orphans.tsv")), "1040\np:1\t1000\n");
        // p:2 dropped out of the file, so it starts over
        let back = held(&sight_at(&s.0, 1050), &rows(&["p:2"]), Some(5)).unwrap();
        assert!(back.is_empty());
    }

    #[test]
    fn an_unwritable_dir_is_a_failure() {
        let s = Scratch::new("orphan-held-bad");
        let blocker = s.0.join("file");
        write(&blocker, "x");
        assert!(held(
            &sight_at(&blocker.join("sub"), 10),
            &rows(&["p:1"]),
            Some(1)
        )
        .is_err());
    }
}
