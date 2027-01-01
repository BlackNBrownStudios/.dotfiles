//! A log logrotate rotates (`copytruncate`, private `logrotate.conf`), read across its rotations: `<log>`,
//! then `<log>.1`, `<log>.2.gz` and on, newest to oldest. The run ledger (`runs.jsonl`) and the call log
//! (`calls.jsonl`) are read only here: a reader of the live file alone loses every row the moment it rotates.
//! 2027-01-01: a deploy step's WORKED row was rotated out 6 minutes before the reap looked, and its item
//! was closed as a run with no record (after-deploy-2962).

use fleet_base::json::{self, Value};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A log's text, and why it is not all of it when a file of it did not read.
pub type Text = (String, Option<String>);

/// Every line of `log` and its rotations, oldest first; empty when there is no log.
pub fn text(log: &Path) -> Text {
    back_to(log, |_| false)
}

/// The run ledger's lines back to `since`: every run that finished at or after it, oldest first.
pub fn runs(ledger: &Path, since: f64) -> Text {
    back_to(ledger, |r| {
        r.at("finished").as_f64().is_some_and(|f| f < since)
    })
}

/// The lines of `log` back to the newest file whose first row is `before` the time wanted, oldest first. Rows
/// are in time order, so no older file holds one the caller wants.
pub fn back_to(log: &Path, before: impl Fn(&Value) -> bool) -> Text {
    let reaches = |t: &str| t.lines().find_map(json::parse).is_some_and(|r| before(&r));
    // The live file is read before the rotations are listed: a rotation in between leaves its rows in both, never in neither.
    let (live, mut why) = lossy(read(log));
    if reaches(&live) {
        return (live, why);
    }
    let older = rotations(log).unwrap_or_else(|e| {
        why.get_or_insert(e);
        Vec::new()
    });
    let mut parts = vec![live];
    for f in older {
        let (t, bad) = lossy(read(&f));
        why = why.or(bad);
        let done = reaches(&t);
        // A copy made since the live file was read holds all of it.
        if parts
            .last()
            .is_some_and(|newer| t.starts_with(newer.as_str()))
        {
            parts.pop();
        }
        parts.push(t);
        if done {
            break;
        }
    }
    parts.reverse();
    (parts.concat(), why)
}

/// The newest of `log` and its rotations that is at least `len` bytes long: where a range ending at `len`
/// still is once the live file was truncated. None when no file reaches it.
pub fn holding(log: &Path, len: u64) -> Option<Vec<u8>> {
    let long = |b: &Vec<u8>| b.len() as u64 >= len;
    Some(read(log).0).filter(long).or_else(|| {
        let older = rotations(log).ok()?;
        older.iter().map(|f| read(f).0).find(long)
    })
}

fn lossy((bytes, why): (Vec<u8>, Option<String>)) -> Text {
    (String::from_utf8_lossy(&bytes).into_owned(), why)
}

/// A file's bytes, a gzipped one's through `zcat`; a missing one is empty.
fn read(f: &Path) -> (Vec<u8>, Option<String>) {
    if f.extension().is_some_and(|e| e == "gz") {
        return unzip(f);
    }
    match std::fs::read(f) {
        Ok(b) => (b, None),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // logrotate unlinks `.1` once `.1.gz` is whole.
            let gz = PathBuf::from(format!("{}.gz", f.display()));
            if gz.exists() {
                unzip(&gz)
            } else {
                Default::default()
            }
        }
        Err(e) => (Vec::new(), Some(format!("{}: {e}", f.display()))),
    }
}

fn unzip(f: &Path) -> (Vec<u8>, Option<String>) {
    let mut cmd = Command::new("zcat");
    cmd.arg("--").arg(f).stdin(Stdio::null());
    match fleet_base::output(&mut cmd) {
        Ok(o) => {
            let said = String::from_utf8_lossy(&o.stderr);
            let line = said.lines().find(|l| !l.trim().is_empty());
            let why = (!o.status.success())
                .then(|| line.map_or_else(|| format!("zcat: {}", o.status), |l| l.trim().into()));
            (o.stdout, why)
        }
        Err(e) => (Vec::new(), Some(format!("zcat: {e}"))),
    }
}

/// The rotations of `log`, newest first; none when its directory does not exist. While logrotate compresses
/// one, both `.N` and a part-written `.N.gz` are there: the plain one is taken.
fn rotations(log: &Path) -> Result<Vec<PathBuf>, String> {
    let (Some(dir), Some(base)) = (log.parent(), log.file_name().and_then(|b| b.to_str())) else {
        return Ok(Vec::new());
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let entries = match std::fs::read_dir(dir) {
        Ok(d) => d,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    };
    let mut found: Vec<(u32, bool, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let (n, gz) = number(e.file_name().to_str()?, base)?;
            Some((n, gz, e.path()))
        })
        .collect();
    found.sort();
    found.dedup_by_key(|f| f.0);
    Ok(found.into_iter().map(|f| f.2).collect())
}

/// The N of a rotation logrotate made of `base` (`.N`, `.N.gz`) and whether it is gzipped: a copy left
/// beside it is not one.
fn number(name: &str, base: &str) -> Option<(u32, bool)> {
    let rest = name.strip_prefix(base)?.strip_prefix('.')?;
    let n = rest.strip_suffix(".gz").unwrap_or(rest);
    let digits = n.bytes().all(|b| b.is_ascii_digit());
    Some((n.parse().ok().filter(|_| digits)?, n != rest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    fn gz(path: &Path, text: &str) {
        write(path, text);
        let ok = Command::new("gzip").arg("-f").arg(path).status().unwrap();
        assert!(ok.success());
    }

    fn row(t: u32) -> String {
        format!("{{\"finished\":{t}}}\n")
    }

    #[test]
    fn a_rotation_is_numbered_and_a_copy_is_not_one() {
        let of = |n: &str| number(n, "calls.jsonl");
        assert_eq!(of("calls.jsonl.1"), Some((1, false)));
        assert_eq!(of("calls.jsonl.12.gz"), Some((12, true)));
        for n in [
            "calls.jsonl",
            "calls.jsonl.bak",
            "calls.jsonl~",
            "calls.jsonl.gz",
            "calls.jsonl.+1",
        ] {
            assert_eq!(of(n), None, "{n}");
        }
    }

    #[test]
    fn rows_come_oldest_first_across_rotations_and_only_as_far_back_as_asked() {
        let t = Scratch::new("rotated-order");
        let log = t.0.join("runs.jsonl");
        write(&log, &row(50));
        write(&t.0.join("runs.jsonl.1"), &(row(30) + &row(40)));
        gz(&t.0.join("runs.jsonl.2"), &row(20));
        gz(&t.0.join("runs.jsonl.10"), &row(10));
        let all: String = [10, 20, 30, 40, 50].map(row).concat();
        assert_eq!(text(&log), (all, None));
        assert_eq!(runs(&log, 35.0).0, [30, 40, 50].map(row).concat());
        // NEGATIVE CONTROL: a live file that reaches back far enough is all that is read
        assert_eq!(runs(&log, 51.0).0, row(50));
        // just rotated: the live file is empty, or gone
        write(&log, "");
        assert_eq!(runs(&log, 35.0).0, [30, 40].map(row).concat());
        std::fs::remove_file(&log).unwrap();
        assert_eq!(runs(&log, 35.0).0, [30, 40].map(row).concat());
    }

    #[test]
    fn a_rotation_under_way_gives_each_row_once() {
        let t = Scratch::new("rotated-race");
        let log = t.0.join("runs.jsonl");
        // copied, not yet truncated, and the gzip of the copy part written
        write(&log, &row(5));
        write(&t.0.join("runs.jsonl.1"), &(row(5) + &row(6)));
        std::fs::write(t.0.join("runs.jsonl.1.gz"), [0x1f, 0x8b, 8]).unwrap();
        assert_eq!(text(&log), (row(5) + &row(6), None));
    }

    #[test]
    fn a_log_that_does_not_read_whole_says_why_with_what_it_has() {
        let t = Scratch::new("rotated-broken");
        let log = t.0.join("calls.jsonl");
        // negative control: no log, no directory and a plain log are each whole
        assert_eq!(text(&log), (String::new(), None));
        assert_eq!(text(&t.0.join("gone/calls.jsonl")), (String::new(), None));
        write(&log, &row(1));
        assert_eq!(text(&log), (row(1), None));
        // a rotation cut off inside its gzip header
        std::fs::write(t.0.join("calls.jsonl.2.gz"), [0x1f, 0x8b, 8, 0, 0]).unwrap();
        let (got, why) = text(&log);
        assert_eq!(got, row(1));
        assert!(why.is_some_and(|w| w.contains("calls.jsonl.2.gz")));
    }

    #[test]
    fn a_range_past_a_truncated_log_is_in_its_rotation() {
        let t = Scratch::new("rotated-holding");
        let log = t.0.join("a.stdout.log");
        write(&log, "new\n");
        gz(&t.0.join("a.stdout.log.1"), "one\ntwo\n");
        assert_eq!(holding(&log, 8).unwrap(), b"one\ntwo\n");
        assert_eq!(holding(&log, 4).unwrap(), b"new\n");
        assert!(holding(&log, 9).is_none());
    }
}
