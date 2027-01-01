//! A log logrotate rotates (`copytruncate`, private `logrotate.conf`), read across its rotations: `<log>`,
//! then `<log>.1`, `<log>.2.gz` and on, newest to oldest. The run ledger (`runs.jsonl`) and the call log
//! (`calls.jsonl`) are read only here, by this crate and by hub-core: a reader of the live file alone loses
//! every row the moment it rotates.
//! 2027-01-01: a deploy step's WORKED row was rotated out 6 minutes before the reap looked, and its item
//! was closed as a run with no record (after-deploy-2962).

use fleet_base::json::{self, Value};
use std::io::{ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::UNIX_EPOCH;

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

/// How much earlier than its line's append a call can have started: a session's line names its start, so the
/// call log is only nearly in time order.
const CALL_SPAN_S: i64 = 86_400; // mechanism: a day is far past the longest call; too long reads one more file

/// The call log's lines back to `since`, epoch seconds: every call that started at or after it.
pub fn calls(ledger: &Path, since: i64) -> Text {
    back_to(ledger, |c| {
        let at = c.at("at").as_str().and_then(fleet_base::clock::epoch_of);
        at.is_some_and(|t| t < since - CALL_SPAN_S)
    })
}

/// The last `max` bytes of `log` and its rotations, from the start of a line, whether that left any out, and
/// why it is not all of them when a file did not read.
pub fn tail(log: &Path, max: u64) -> (String, bool, Option<String>) {
    let (live, cut, why) = match agent_core::files::tail(log, max) {
        Ok((t, cut)) => (t, cut, None),
        Err(e) if e.kind() == ErrorKind::NotFound => (Vec::new(), false, None),
        Err(e) => (Vec::new(), false, Some(format!("{}: {e}", log.display()))),
    };
    let (live, why) = lossy((live, why));
    if cut {
        return (live, true, why);
    }
    let (mut held, mut full) = (live.len() as u64, false);
    let (mut text, why) = with_older(log, live, why, |t| {
        held += t.len() as u64;
        full = held > max;
        full
    });
    let over = text.len().saturating_sub(max as usize);
    if over > 0 {
        let rest = &text.as_bytes()[over - 1..];
        let start = rest.iter().position(|b| *b == b'\n');
        text.drain(..start.map_or(text.len(), |i| over + i));
    }
    (text, full, why)
}

/// The lines of `log` back to the newest file whose first row is `before` the time wanted, oldest first. Rows
/// are in time order, so no older file holds one the caller wants.
pub fn back_to(log: &Path, before: impl Fn(&Value) -> bool) -> Text {
    let reaches = |t: &str| t.lines().find_map(json::parse).is_some_and(|r| before(&r));
    // The live file is read before the rotations are listed: a rotation in between leaves its rows in both, never in neither.
    let (live, why) = lossy(read(log));
    if reaches(&live) {
        return (live, why);
    }
    with_older(log, live, why, reaches)
}

/// `live`, read from `log`, with its rotations before it, newest first until one is the `last` wanted.
fn with_older(
    log: &Path,
    live: String,
    mut why: Option<String>,
    mut last: impl FnMut(&str) -> bool,
) -> Text {
    let older = rotations(log).unwrap_or_else(|e| {
        why.get_or_insert(e);
        Vec::new()
    });
    let mut parts = vec![live];
    for f in older {
        let (t, bad) = lossy(read(&f));
        why = why.or(bad);
        let done = last(&t);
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
    // A file cut off mid-row does not run into the next one's first row.
    for p in parts.iter_mut().skip(1) {
        if !p.is_empty() && !p.ends_with('\n') {
            p.push('\n');
        }
    }
    parts.reverse();
    (parts.concat(), why)
}

/// A runner's output log and its rotations, listed once: where the byte range a ledger row names is read.
pub struct Output(Vec<File>);

struct File {
    path: PathBuf,
    /// Its last write, epoch seconds; logrotate keeps it on the copy it makes.
    wrote: i64,
    len: u64,
    /// A gzipped file's text once a range of it was read.
    text: Option<Vec<u8>>,
}

impl Output {
    pub fn of(log: &Path) -> Output {
        // The live file is measured first, as in back_to.
        let live = measured(log.to_path_buf());
        let older = rotations(log).unwrap_or_default();
        let mut files: Vec<File> = older.into_iter().rev().filter_map(measured).collect();
        files.extend(live);
        Output(files)
    }

    /// The bytes `from..to` the run of `started..finished` wrote; None when no file holds them. The range is the
    /// oldest file's that was written at or after the finish, or that ends where the run did and was written
    /// since its start: a live log truncated since and grown past `to` holds another run's bytes there, and so
    /// does an older rotation that happens to end at `to`.
    pub fn range(
        &mut self,
        (from, to): (u64, u64),
        (started, finished): (i64, i64),
    ) -> Option<Vec<u8>> {
        if from == to {
            return Some(Vec::new());
        }
        let f = self
            .0
            .iter_mut()
            .find(|f| (f.len == to && f.wrote >= started) || (f.len > to && f.wrote >= finished))?;
        if gzipped(&f.path) {
            let text = f.text.get_or_insert_with(|| unzip(&f.path).0);
            return text.get(from as usize..to as usize).map(<[u8]>::to_vec);
        }
        let mut file = std::fs::File::open(&f.path).ok()?;
        file.seek(SeekFrom::Start(from)).ok()?;
        let mut bytes = Vec::new();
        file.take(to.checked_sub(from)?)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    }
}

fn measured(path: PathBuf) -> Option<File> {
    let m = std::fs::metadata(&path).ok()?;
    let wrote = m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    let len = if gzipped(&path) {
        unzipped_len(&path)?
    } else {
        m.len()
    };
    Some(File {
        wrote: wrote.as_secs() as i64,
        len,
        text: None,
        path,
    })
}

/// The length a gzip file's last four bytes give its text (RFC 1952 ISIZE; these logs are far under 4 GB).
fn unzipped_len(f: &Path) -> Option<u64> {
    let mut file = std::fs::File::open(f).ok()?;
    file.seek(SeekFrom::End(-4)).ok()?;
    let mut size = [0u8; 4];
    file.read_exact(&mut size).ok()?;
    Some(u32::from_le_bytes(size).into())
}

fn gzipped(f: &Path) -> bool {
    f.extension().is_some_and(|e| e == "gz")
}

fn lossy((bytes, why): (Vec<u8>, Option<String>)) -> Text {
    (String::from_utf8_lossy(&bytes).into_owned(), why)
}

/// A file's bytes, a gzipped one's through `zcat`; a missing one is empty.
fn read(f: &Path) -> (Vec<u8>, Option<String>) {
    if gzipped(f) {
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
        gz_kept(path);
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
    fn a_torn_last_row_does_not_join_the_next_file_s_first() {
        let t = Scratch::new("rotated-torn");
        let log = t.0.join("runs.jsonl");
        write(&log, &row(9));
        write(&t.0.join("runs.jsonl.1"), "{\"fini");
        assert_eq!(text(&log).0, format!("{{\"fini\n{}", row(9)));
    }

    #[test]
    fn a_run_s_range_is_read_from_the_file_it_was_written_to() {
        let t = Scratch::new("rotated-output");
        let log = t.0.join("a.stdout.log");
        let (old, now) = (t.0.join("a.stdout.log.1"), fleet_base::clock::now());
        let wrote = |p: &Path, at: i64| {
            let f = std::fs::File::options().append(true).open(p).unwrap();
            f.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(at as u64))
                .unwrap();
        };
        write(&old, "one\ntwo\nthree\n");
        wrote(&old, now - 100);
        gz_kept(&old);
        write(&log, "another run wrote this\n");
        let mut out = Output::of(&log);
        // finished before the rotated file's last write: its bytes, though the live log is longer
        assert_eq!(out.range((4, 8), (now - 210, now - 200)).unwrap(), b"two\n");
        // the rotated file's last run, quiet before its finish
        assert_eq!(
            out.range((8, 14), (now - 110, now - 90)).unwrap(),
            b"three\n"
        );
        // NEGATIVE CONTROL: a run since the rotation reads the live log
        assert_eq!(out.range((0, 7), (now - 60, now - 50)).unwrap(), b"another");
        assert!(out.range((0, 99), (now - 210, now - 200)).is_none());
        // a later run that ends at the rotated file's length reads the live log
        assert_eq!(out.range((8, 14), (now - 60, now - 50)).unwrap(), b"run wr");
        // a run that wrote nothing has an empty range, whatever the files hold
        assert_eq!(out.range((99, 99), (now - 60, now - 50)).unwrap(), b"");
    }

    #[test]
    fn a_tail_runs_on_into_the_rotations_and_says_when_it_left_some_out() {
        let t = Scratch::new("rotated-tail");
        let log = t.0.join("calls.jsonl");
        write(&log, "");
        write(&t.0.join("calls.jsonl.1"), "dd\nee\n");
        gz(&t.0.join("calls.jsonl.2"), "aa\nbb\n");
        // just rotated: the live file alone is empty
        assert_eq!(tail(&log, 6), ("dd\nee\n".into(), true, None));
        assert_eq!(tail(&log, 99), ("aa\nbb\ndd\nee\n".into(), false, None));
        // cut from the start of a line
        assert_eq!(tail(&log, 7), ("dd\nee\n".into(), true, None));
        assert_eq!(tail(&log, 9), ("bb\ndd\nee\n".into(), true, None));
        // NEGATIVE CONTROL: a live file that fills the tail is all that is read
        write(&log, "ff\ngg\n");
        assert_eq!(tail(&log, 3), ("gg\n".into(), true, None));
        assert_eq!(tail(&t.0.join("none"), 9), (String::new(), false, None));
    }

    #[test]
    fn a_call_that_started_long_before_its_line_does_not_end_the_read() {
        let t = Scratch::new("rotated-calls");
        let log = t.0.join("calls.jsonl");
        let call = |at: &str| format!("{{\"at\":\"{at}\"}}\n");
        let (early, late) = (call("2026-12-10T01:00:00Z"), call("2026-12-10T05:00:00Z"));
        write(&log, &early);
        write(&t.0.join("calls.jsonl.1"), &late);
        let since = |s: &str| fleet_base::clock::epoch_of(s).unwrap();
        let (got, _) = calls(&log, since("2026-12-10T04:00:00Z"));
        assert_eq!(got, late + &early);
        // NEGATIVE CONTROL: a live file that starts days before is all that is read
        assert_eq!(calls(&log, since("2026-12-20T00:00:00Z")).0, early);
    }

    fn gz_kept(path: &Path) {
        let ok = fleet_base::status(Command::new("gzip").arg(path)).unwrap();
        assert!(ok.success(), "gzip keeps the file's time");
    }
}
