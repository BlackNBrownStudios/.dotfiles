//! An append-only log of the `~/.agent` store kept as segments, so a sync commits one small file and
//! not the whole log again. The log callers name by its one-file path, `<dir>/<name>.<ext>`, lives in
//! `<dir>/<name>.d/`: each machine appends to its own `live-<host>.<ext>`, and the append that finds
//! the live file at the cap ([`cap_bytes`]) first renames it to `<epoch secs>-<host>.<ext>`, a sealed
//! segment that never changes again. No file has two machines writing it, so none needs a union merge.
//!
//! [`Log::read`] is the one read path: the one-file path first when it is still there (a peer on
//! older code writes it, and a log not yet moved has nothing else), then the sealed segments by the
//! time they were sealed, then the live files. Lines are in order within a machine, not across
//! machines: a reader that needs one order sorts by the line's own stamp.
//!
//! Shell and Python reach it as `agent-core seglog` (fleet's `core_cli/seglog.rs`).

use std::fs::{self, File};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

use crate::files::Mode;

const LIVE: &str = "live-";

/// The sealed segment [`Log::adopt`] makes: the same name on every machine, so two that adopt their
/// synced copies of one log before either pulls make one file, not its lines twice (the store's union
/// merge joins copies that differ). It sorts first.
const ADOPTED: &str = "0000000000-adopted";

/// The size at which a live segment is sealed: `seglog.cap_bytes` of the store registry
/// (`.config/agent-stores/stores.json`), which is built in.
pub fn cap_bytes() -> u64 {
    crate::store::registry()["seglog"]["cap_bytes"]
        .as_u64()
        .expect("stores.json has seglog.cap_bytes (the_registry_has_a_cap)")
}

/// One log, named by its one-file path.
pub struct Log {
    single: PathBuf,
    dir: PathBuf,
    ext: String,
}

impl Log {
    /// The log `<dir>/<name>.<ext>`; an error for a path with no name or no extension.
    pub fn at(single: &Path) -> Result<Log> {
        let ext = single.extension().and_then(|e| e.to_str());
        let Some(ext) = ext.filter(|e| !e.is_empty()) else {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("{} is no <name>.<ext> log path", single.display()),
            ));
        };
        Ok(Log {
            single: single.to_path_buf(),
            dir: single.with_extension("d"),
            ext: ext.to_string(),
        })
    }

    /// Whether the log is there, as its one-file path or as segments.
    pub fn exists(&self) -> Result<bool> {
        let is = |p: &Path, kind: fn(&fs::Metadata) -> bool| match fs::metadata(p) {
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
                Ok(false)
            }
            found => found.map(|m| kind(&m)),
        };
        Ok(is(&self.single, fs::Metadata::is_file)? || is(&self.dir, fs::Metadata::is_dir)?)
    }

    /// `text` added to `host`'s live segment as whole lines (a missing last newline is added),
    /// sealing the segment first when it holds `cap` bytes or more. The log's directory is made when
    /// missing; the store directory it sits in is the caller's to make.
    pub fn append(&self, host: &str, text: impl AsRef<[u8]>, cap: u64) -> Result<()> {
        let text = text.as_ref();
        if text.is_empty() {
            return Ok(());
        }
        let live = self.live(host)?;
        let _lock = self.lock_to_write()?;
        if fs::metadata(&live).is_ok_and(|m| m.len() >= cap) {
            seal(&live, &self.next_sealed(host)?)?;
        }
        let nl: &[u8] = if text.ends_with(b"\n") { b"" } else { b"\n" };
        crate::files::append(&live, [text, nl].concat())
    }

    /// Every line of the log, on every machine, in the order the module doc gives. `NotFound` when
    /// neither the one-file path nor the segments are there. A byte that is not UTF-8 reads as U+FFFD,
    /// so one torn line never hides the rest of the log.
    pub fn read(&self) -> Result<String> {
        // Shared, so no seal renames a file between the listing and its read.
        let _lock = match self.lock(Mode::Shared) {
            Err(e) if e.kind() == ErrorKind::NotFound => match fs::read(&self.single) {
                // Both gone: adopted between the two looks, or no log at all, which this lock says.
                Err(e) if e.kind() == ErrorKind::NotFound => self.lock(Mode::Shared)?,
                whole => return whole.map(text_of),
            },
            lock => lock?,
        };
        let mut out = match fs::read(&self.single) {
            Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
            whole => whole?,
        };
        for name in self.segments()? {
            if !out.is_empty() && !out.ends_with(b"\n") {
                out.push(b'\n');
            }
            out.extend(fs::read(self.dir.join(name))?);
        }
        Ok(text_of(out))
    }

    /// The end of the log: at most the last `max` bytes from a whole line, in [`Log::read`]'s order,
    /// and whether that left lines out. A log that is not there is empty, as a fresh install has none.
    /// Only the newest files are read, so a reader that wants the recent lines never reads the history.
    pub fn tail(&self, max: u64) -> Result<(String, bool)> {
        let _lock = match self.lock(Mode::Shared) {
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return match fs::read(&self.single) {
                    Err(e) if e.kind() == ErrorKind::NotFound => Ok((String::new(), false)),
                    whole => Ok(cut_tail(whole?, max, false)),
                };
            }
            lock => lock?,
        };
        let mut parts = vec![self.single.clone()];
        parts.extend(self.segments()?.iter().map(|n| self.dir.join(n)));
        let (mut newest_first, mut size, mut left) = (Vec::new(), 0u64, parts.len());
        for part in parts.iter().rev() {
            left -= 1;
            let bytes = match fs::read(part) {
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                whole => whole?,
            };
            size += bytes.len() as u64;
            newest_first.push(bytes);
            if size >= max {
                break;
            }
        }
        let mut out = Vec::new();
        for bytes in newest_first.into_iter().rev() {
            if !out.is_empty() && !out.ends_with(b"\n") {
                out.push(b'\n');
            }
            out.extend(bytes);
        }
        Ok(cut_tail(out, max, left > 0))
    }

    /// When the newest file of the log was last written, none for a log that is not there.
    pub fn modified(&self) -> Option<std::time::SystemTime> {
        let segments = self.segments().unwrap_or_default();
        let files = segments.iter().map(|n| self.dir.join(n));
        files
            .chain([self.single.clone()])
            .filter_map(|f| fs::metadata(f).and_then(|m| m.modified()).ok())
            .max()
    }

    /// `host`'s live segment made, or its write time set to now, so [`Log::modified`] reads now with
    /// no line added.
    pub fn touch(&self, host: &str) -> Result<()> {
        let live = self.live(host)?;
        let _lock = self.lock_to_write()?;
        match crate::files::touch(&live) {
            true => Ok(()),
            false => Err(Error::other(format!("could not touch {}", live.display()))),
        }
    }

    /// Move the one-file log into the [`ADOPTED`] segment, whatever its size; false when there is no
    /// such file. Git stores the same blob under the new name, so the move costs the store nothing. A
    /// file a peer on older code wrote after that is sealed as `host`'s next segment.
    pub fn adopt(&self, host: &str) -> Result<bool> {
        self.live(host)?;
        if !self.single.is_file() {
            return Ok(false);
        }
        let _lock = self.lock_to_write()?;
        let adopted = self.dir.join(format!("{ADOPTED}.{}", self.ext));
        let to = match adopted.exists() {
            true => self.next_sealed(host)?,
            false => adopted,
        };
        match seal(&self.single, &to) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
            r => r.map(|()| true),
        }
    }

    /// `host`'s live segment; an error for a host that cannot be part of a file name.
    fn live(&self, host: &str) -> Result<PathBuf> {
        if host.is_empty() || host.contains('/') {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                format!("'{host}' is no host name to keep a log segment under"),
            ));
        }
        Ok(self.dir.join(format!("{LIVE}{host}.{}", self.ext)))
    }

    /// The name of the next sealed segment of `host`: now, or past its newest one when the clock has
    /// not moved on from that, so a seal never lands on a segment and a machine's stay in order.
    fn next_sealed(&self, host: &str) -> Result<PathBuf> {
        let tail = format!("-{host}.{}", self.ext);
        let newest = self
            .segments()?
            .iter()
            .filter_map(|n| n.strip_suffix(&tail)?.parse::<u64>().ok())
            .max();
        let now = crate::now_secs();
        let at = newest.map_or(now, |n| now.max(n + 1));
        Ok(self.dir.join(format!("{at:010}{tail}")))
    }

    /// The segments' file names, sealed ones by stamp, then the live ones.
    fn segments(&self) -> Result<Vec<String>> {
        let dot_ext = format!(".{}", self.ext);
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if name.ends_with(&dot_ext) && !name.starts_with('.') {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    fn lock_to_write(&self) -> Result<File> {
        match fs::create_dir(&self.dir) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => Err(e),
            _ => self.lock(Mode::Exclusive),
        }
    }

    /// The flock on the log's directory itself, so the store gets no lock file to commit. Held until
    /// the returned file drops.
    fn lock(&self, mode: Mode) -> Result<File> {
        let dir = File::open(&self.dir)?;
        match mode {
            Mode::Shared => dir.lock_shared()?,
            Mode::Exclusive => dir.lock()?,
        }
        Ok(dir)
    }
}

/// `file` moved to its sealed name `to`, which is not taken. The caller holds the write lock.
#[allow(
    clippy::disallowed_methods,
    reason = "moves a whole log file to its sealed name"
)]
fn seal(file: &Path, to: &Path) -> Result<()> {
    fs::rename(file, to)
}

/// The last `max` bytes of `bytes` from a whole line; `more` says older files were left unread.
fn cut_tail(bytes: Vec<u8>, max: u64, more: bool) -> (String, bool) {
    let over = (bytes.len() as u64).saturating_sub(max) as usize;
    let text = text_of(bytes[over..].to_vec());
    if over == 0 {
        return (text, more);
    }
    if bytes[over - 1] == b'\n' {
        return (text, true);
    }
    let rest = text.split_once('\n').map(|(_, r)| r.to_string());
    (rest.unwrap_or_default(), true)
}

fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    fn log(d: &Scratch) -> Log {
        Log::at(&d.join("watch.log")).unwrap()
    }

    #[test]
    fn the_registry_has_a_cap() {
        assert!(cap_bytes() > 0);
    }

    #[test]
    fn a_live_segment_at_the_cap_is_sealed_and_never_written_again() {
        let d = Scratch::new("seglog-seal");
        let l = log(&d);
        assert!(!l.exists().unwrap());
        l.append("razer", "one\n", 4).unwrap();
        assert_eq!(l.segments().unwrap(), ["live-razer.log"]);
        assert!(l.exists().unwrap());
        l.append("razer", "two", 4).unwrap();
        let names = l.segments().unwrap();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names[0].ends_with("-razer.log") && names[1] == "live-razer.log");
        let sealed = d.join("watch.d").join(&names[0]);
        assert_eq!(fs::read_to_string(&sealed).unwrap(), "one\n");
        l.append("razer", "three\n", 99).unwrap();
        assert_eq!(fs::read_to_string(&sealed).unwrap(), "one\n");
        assert_eq!(l.read().unwrap(), "one\ntwo\nthree\n");
    }

    #[test]
    fn seals_within_one_clock_tick_keep_every_line_in_order() {
        let d = Scratch::new("seglog-tick");
        let l = log(&d);
        let want: String = (0..50).map(|i| format!("{i}\n")).collect();
        for line in want.lines() {
            l.append("razer", line, 1).unwrap();
        }
        assert_eq!(l.segments().unwrap().len(), 50);
        assert_eq!(l.read().unwrap(), want);
    }

    #[test]
    fn a_read_spans_the_old_file_and_every_machines_segments() {
        let d = Scratch::new("seglog-span");
        let l = log(&d);
        // The old file's last line was cut short: the next segment still starts a line of its own.
        fs::write(d.join("watch.log"), "old\ntorn").unwrap();
        l.append("razer", "r1", 1).unwrap();
        l.append("razer", "r2", 1).unwrap();
        l.append("ctl", "c1", 1).unwrap();
        fs::write(d.join("watch.d/.live-x.log"), "not a segment\n").unwrap();
        assert_eq!(l.read().unwrap(), "old\ntorn\nr1\nc1\nr2\n");
    }

    #[test]
    fn an_unmoved_log_reads_whole_and_a_missing_one_is_not_found() {
        let d = Scratch::new("seglog-unmoved");
        let l = log(&d);
        assert_eq!(l.read().unwrap_err().kind(), ErrorKind::NotFound);
        fs::write(d.join("watch.log"), "old\n").unwrap();
        assert_eq!(l.read().unwrap(), "old\n");
        assert!(!d.join("watch.d").exists(), "a read makes nothing");
    }

    #[test]
    fn a_tail_is_the_newest_lines_from_a_whole_line_and_says_when_it_cut() {
        let d = Scratch::new("seglog-tail");
        let l = log(&d);
        assert_eq!(l.tail(10).unwrap(), (String::new(), false));
        assert!(l.modified().is_none());
        fs::write(d.join("watch.log"), "old\n").unwrap();
        assert_eq!(l.tail(100).unwrap(), ("old\n".to_string(), false));
        for line in ["r1", "r2", "r3"] {
            l.append("razer", line, 1).unwrap();
        }
        assert_eq!(
            l.tail(100).unwrap(),
            ("old\nr1\nr2\nr3\n".to_string(), false)
        );
        assert_eq!(l.tail(9).unwrap(), ("r1\nr2\nr3\n".to_string(), true));
        assert_eq!(l.tail(7).unwrap(), ("r2\nr3\n".to_string(), true));
        assert_eq!(l.tail(6).unwrap(), ("r2\nr3\n".to_string(), true));
        assert_eq!(l.tail(3).unwrap(), ("r3\n".to_string(), true));
        assert!(l.modified().is_some());
    }

    #[test]
    fn a_touch_makes_the_live_segment_without_a_line() {
        let d = Scratch::new("seglog-touch");
        let l = log(&d);
        l.touch("razer").unwrap();
        assert_eq!(l.read().unwrap(), "");
        assert!(l.modified().is_some());
        assert!(l.touch("a/b").is_err());
    }

    #[test]
    fn adopt_moves_the_old_file_into_a_sealed_segment_once() {
        let d = Scratch::new("seglog-adopt");
        let l = log(&d);
        assert!(!l.adopt("razer").unwrap());
        assert!(
            !d.join("watch.d").exists(),
            "nothing to adopt, nothing made"
        );
        fs::write(d.join("watch.log"), "old\n").unwrap();
        assert!(l.adopt("razer").unwrap());
        assert!(!l.adopt("razer").unwrap());
        assert!(!d.join("watch.log").exists());
        l.append("razer", "new", 1).unwrap();
        assert_eq!(l.read().unwrap(), "old\nnew\n");
    }

    #[test]
    fn two_machines_that_adopt_one_log_make_the_same_segment() {
        let (a, b) = (Scratch::new("seglog-a"), Scratch::new("seglog-b"));
        for (d, host) in [(&a, "razer"), (&b, "ctl")] {
            fs::write(d.join("watch.log"), "old\n").unwrap();
            log(d).append(host, "new", 1).unwrap();
            assert!(log(d).adopt(host).unwrap());
            assert_eq!(log(d).read().unwrap(), "old\nnew\n");
        }
        assert_eq!(
            log(&a).segments().unwrap()[0],
            log(&b).segments().unwrap()[0]
        );
        // A peer on older code writes the one-file path again: the adopted lines stay.
        fs::write(a.join("watch.log"), "late\n").unwrap();
        assert!(log(&a).adopt("razer").unwrap());
        assert_eq!(log(&a).read().unwrap(), "old\nlate\nnew\n");
    }

    #[test]
    fn a_byte_that_is_not_utf8_hides_no_other_line() {
        let d = Scratch::new("seglog-bytes");
        let l = log(&d);
        fs::write(d.join("watch.log"), b"a\xff\n").unwrap();
        assert_eq!(l.read().unwrap(), "a\u{fffd}\n");
        l.append("razer", b"b\xff", 9).unwrap();
        l.append("razer", "c", 9).unwrap();
        assert_eq!(l.read().unwrap(), "a\u{fffd}\nb\u{fffd}\nc\n");
    }

    #[test]
    fn appends_from_many_threads_lose_no_line_across_seals() {
        let d = Scratch::new("seglog-threads");
        std::thread::scope(|s| {
            for t in 0..8 {
                let l = log(&d);
                s.spawn(move || {
                    for i in 0..25 {
                        l.append("razer", format!("{t}-{i}"), 20).unwrap();
                        l.read().unwrap();
                    }
                });
            }
        });
        let all = log(&d).read().unwrap();
        let lines: std::collections::BTreeSet<&str> = all.lines().collect();
        assert_eq!((all.lines().count(), lines.len()), (200, 200));
    }

    #[test]
    fn a_path_or_host_that_names_no_segment_is_refused() {
        let d = Scratch::new("seglog-refuse");
        assert!(Log::at(&d.join("watch")).is_err());
        for host in ["", "a/b"] {
            let e = log(&d).append(host, "x", 1).unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidInput);
        }
        let gone = Log::at(&d.join("no-store/watch.log")).unwrap();
        assert!(gone.append("razer", "x", 1).is_err(), "no store is made");
    }
}
