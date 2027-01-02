//! An append-only log of the `~/.agent` store kept as segments, so a sync commits one small file and
//! not the whole log again. The log callers name by its one-file path, `<dir>/<name>.<ext>`, lives in
//! `<dir>/<name>.d/`: each machine appends to its own `live-<host>.<ext>`, and the append that finds
//! the live file at the cap ([`cap_bytes`]) first renames it to `<epoch secs>-<host>.<ext>`, a sealed
//! segment that never changes again. No file has two machines writing it, so none needs a union merge.
//!
//! [`Log::read`] is the one read path: the one-file path first when it is still there (a peer on
//! older code writes it, and a log not yet moved has nothing else), then the sealed segments by the
//! time they were sealed, then the live files; [`Log::tail`] is its end. Lines are in order within a
//! machine, not across machines: a reader that needs one order sorts by the line's own stamp
//! ([`by_stamp`]).
//!
//! Shell and Python reach it as `agent-core seglog` (fleet's `core_cli/seglog.rs`).

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

use crate::files::{tail, Mode};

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

/// The shepherd's stage-change log under its ledger directory: what `fleet-sessions tick` writes and the
/// boards, day-log and `fleet-sessions stages` read.
pub fn watch_log(shepherd: &Path) -> Log {
    Log::at(&shepherd.join("watch.log")).expect("watch.log is a <name>.<ext> path")
}

/// How wide the stamp a watch.log line starts with is, `YYYY-MM-DD HH:MM`.
pub const WATCH_STAMP: usize = 16; // mechanism: the format the tick stamps its lines in

/// `lines` in the order of the stamp each starts with, `width` bytes wide; lines of one stamp keep the
/// order they came in, which within a machine is the order they were written.
pub fn by_stamp<'a>(lines: impl Iterator<Item = &'a str>, width: usize) -> Vec<&'a str> {
    let mut lines: Vec<&str> = lines.collect();
    lines.sort_by_key(|l| l.get(..width).unwrap_or(l));
    lines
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

    /// The directory the segments are in, for a file watcher.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Whether `p` is a file this log is read from.
    pub fn is_part(&self, p: &Path) -> bool {
        p == self.single
            || p.parent() == Some(self.dir.as_path())
                && p.file_name()
                    .is_some_and(|n| self.is_segment(&n.to_string_lossy()))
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
        self.append_with(host, text, cap, None)
    }

    /// [`Log::append`], where the live segment is passed through `fold` as it is sealed, so the sealed
    /// segment holds what `fold` keeps of it. A log of rows that replace one another folds each
    /// segment to the row that answers; `fold` must drop only a line that a line kept in the same
    /// segment replaces, since no other segment is looked at. The folded text is written whole
    /// under the sealed name before the live file goes, so a crash in between repeats lines and
    /// loses none.
    pub fn append_folded(
        &self,
        host: &str,
        text: impl AsRef<[u8]>,
        cap: u64,
        fold: impl Fn(&str) -> String,
    ) -> Result<()> {
        self.append_with(host, text, cap, Some(&fold))
    }

    fn append_with(
        &self,
        host: &str,
        text: impl AsRef<[u8]>,
        cap: u64,
        fold: Option<&dyn Fn(&str) -> String>,
    ) -> Result<()> {
        let text = text.as_ref();
        if text.is_empty() {
            return Ok(());
        }
        let live = self.live(host)?;
        let _lock = self.lock_to_write()?;
        if fs::metadata(&live).is_ok_and(|m| m.len() >= cap) {
            let to = self.next_sealed(host)?;
            let Some(fold) = fold else {
                seal(&live, &to)?;
                return self.add(&live, text);
            };
            let whole = fs::read(&live)?;
            let text_in = text_of(whole.clone());
            let folded = fold(&text_in);
            if folded == text_in {
                seal(&live, &to)?;
            } else {
                crate::files::replace(&to, folded)?;
                fs::remove_file(&live)?;
            }
        }
        self.add(&live, text)
    }

    fn add(&self, live: &Path, text: &[u8]) -> Result<()> {
        let nl: &[u8] = if text.ends_with(b"\n") { b"" } else { b"\n" };
        crate::files::append(live, [text, nl].concat())
    }

    /// Every line of the log, on every machine, in the order the module doc gives. `NotFound` when
    /// neither the one-file path nor the segments are there. A byte that is not UTF-8 reads as U+FFFD,
    /// so one torn line never hides the rest of the log.
    pub fn read(&self) -> Result<String> {
        self.tail(u64::MAX)
    }

    /// As [`Log::read`], but only the last `max` bytes of each machine's lines (and of the one-file path,
    /// and of the adopted segment), from a line's start: no machine's newest lines are crowded out by
    /// another's, and a reader of the log's end opens no older segment.
    pub fn tail(&self, max: u64) -> Result<String> {
        self.tail_parts(max).map(|(text, _)| text)
    }

    /// One `(lines, cut)` per writer whose lines the log holds, each one's `cut` saying its walk left older lines out (each machine, the adopted segment and
    /// the one-file path apart), oldest first, so a reader can judge each one's window on its own. A log
    /// that is not there has none. Each machine's newest files are read a bounded part at a time.
    pub fn tail_writers(&self, max: u64) -> Result<Vec<(String, bool)>> {
        match self.walk(max) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
            Ok((parts, cuts)) => {
                let mut by: Vec<(String, Vec<u8>, bool)> = Vec::new();
                for (writer, part) in parts.iter().rev() {
                    let at = match by.iter().position(|(w, _, _)| w == writer) {
                        Some(i) => i,
                        None => {
                            by.push((
                                writer.clone(),
                                Vec::new(),
                                cuts.get(writer).copied().unwrap_or(false),
                            ));
                            by.len() - 1
                        }
                    };
                    join(&mut by[at].1, part);
                }
                Ok(by
                    .into_iter()
                    .map(|(_, text, cut)| (text_of(text), cut))
                    .collect())
            }
        }
    }

    fn tail_parts(&self, max: u64) -> Result<(String, bool)> {
        let (parts, cuts) = self.walk(max)?;
        let mut out = Vec::new();
        for (_, part) in parts.iter().rev() {
            join(&mut out, part);
        }
        Ok((text_of(out), cuts.values().any(|c| *c)))
    }

    /// Each file's tail, newest file first, tagged with its writer, and whether each writer's walk left
    /// lines out. The one-file path is writer `""`.
    fn walk(&self, max: u64) -> Result<Walk> {
        // Shared, so no seal renames a file between the listing and its read.
        let _lock = match self.lock(Mode::Shared) {
            Err(e) if e.kind() == ErrorKind::NotFound => match tail(&self.single, max) {
                // Both gone: adopted between the two looks, or no log at all, which this lock says.
                Err(e) if e.kind() == ErrorKind::NotFound => self.lock(Mode::Shared)?,
                whole => {
                    let (part, cut) = whole?;
                    return Ok((
                        vec![(String::new(), part)],
                        HashMap::from([(String::new(), cut)]),
                    ));
                }
            },
            lock => lock?,
        };
        let mut left: HashMap<String, u64> = HashMap::new();
        let mut cuts: HashMap<String, bool> = HashMap::new();
        let mut parts = Vec::new();
        for name in self.segments()?.iter().rev() {
            // `live-<host>.<ext>` and `<epoch secs>-<host>.<ext>`: one writer's.
            let writer = name.split_once('-').map_or(name.as_str(), |(_, w)| w);
            let left = left.entry(writer.to_string()).or_insert(max);
            if *left == 0 {
                cuts.insert(writer.to_string(), true);
            } else {
                let (part, cut) =
                    tail(&self.dir.join(name), *left).map_err(|e| match e.kind() {
                        // A store merge takes no lock: a listed segment it removed is a fault, not "no log".
                        ErrorKind::NotFound => {
                            Error::other(format!("segment {name} went mid-read"))
                        }
                        _ => e,
                    })?;
                // One that was cut ends this writer's walk, so no older line follows a gap.
                if cut {
                    cuts.insert(writer.to_string(), true);
                }
                *left = if cut {
                    0
                } else {
                    left.saturating_sub(part.len() as u64)
                };
                parts.push((writer.to_string(), part));
            }
        }
        match tail(&self.single, max) {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            part => {
                let (part, cut) = part?;
                cuts.insert(String::new(), cut);
                parts.push((String::new(), part));
            }
        }
        Ok((parts, cuts))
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
    pub fn live(&self, host: &str) -> Result<PathBuf> {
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
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.dir)? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if self.is_segment(&name) {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    fn is_segment(&self, name: &str) -> bool {
        let stem = name.strip_suffix(&self.ext);
        stem.is_some_and(|s| s.ends_with('.')) && !name.starts_with('.')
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

/// Each file's tail, newest first, tagged with its writer, and which writers' walks were cut.
type Walk = (Vec<(String, Vec<u8>)>, HashMap<String, bool>);

/// `part` after `out`, a line break between when `out` ends without one.
fn join(out: &mut Vec<u8>, part: &[u8]) {
    if !out.is_empty() && !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    out.extend_from_slice(part);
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
    fn a_sealed_segment_holds_what_the_fold_keeps_of_the_live_one() {
        let d = Scratch::new("seglog-fold");
        let l = log(&d);
        let last_two = |whole: &str| {
            let lines: Vec<&str> = whole.lines().collect();
            lines[lines.len().saturating_sub(2)..]
                .iter()
                .map(|x| format!("{x}\n"))
                .collect()
        };
        l.append_folded("razer", "a\nb\nc\n", 1, last_two).unwrap();
        assert_eq!(l.read().unwrap(), "a\nb\nc\n");
        l.append_folded("razer", "d", 1, last_two).unwrap();
        assert_eq!(l.read().unwrap(), "b\nc\nd\n");
        assert_eq!(l.segments().unwrap().len(), 2);
    }

    #[test]
    fn a_listed_segment_that_is_gone_is_a_fault_and_not_a_missing_log() {
        let d = Scratch::new("seglog-gone");
        let l = log(&d);
        assert_eq!(l.read().unwrap_err().kind(), ErrorKind::NotFound);
        l.append("razer", "one\n", 99).unwrap();
        // A link to nothing is listed and does not open, as a segment removed after the listing.
        std::os::unix::fs::symlink(d.join("none"), d.join("watch.d/live-asus.log")).unwrap();
        let e = l.read().unwrap_err();
        assert_ne!(e.kind(), ErrorKind::NotFound);
        assert!(e.to_string().contains("live-asus.log"), "{e}");
        assert!(l.tail_writers(99).is_err());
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
    fn a_tail_keeps_each_machines_last_whole_lines() {
        let d = Scratch::new("seglog-tail");
        let l = log(&d);
        fs::write(d.join("watch.log"), "old1\nold2\n").unwrap();
        assert_eq!(l.tail(5).unwrap(), "old2\n", "not moved yet");
        for line in ["r1", "r2", "r3"] {
            l.append("razer", line, 1).unwrap();
        }
        l.append("ctl", "c1", 1).unwrap();
        assert_eq!(l.tail(3).unwrap(), "c1\nr3\n");
        // Two whole lines fit, across the live segment and a sealed one.
        assert_eq!(l.tail(6).unwrap(), "old2\nr2\nc1\nr3\n");
        // The cut falls inside r2, which is left out whole.
        assert_eq!(l.tail(5).unwrap(), "old2\nc1\nr3\n");
        assert_eq!(l.tail(u64::MAX).unwrap(), l.read().unwrap());
    }

    #[test]
    fn the_files_a_log_is_read_from_are_its_parts_and_no_others() {
        let d = Scratch::new("seglog-part");
        let l = watch_log(&d.0);
        for p in ["watch.log", "watch.d/live-razer.log", "watch.d/1-razer.log"] {
            assert!(l.is_part(&d.join(p)), "{p}");
        }
        for p in [
            "log.md",
            "watch.d/.live-x.log",
            "watch.d/x.tmp",
            "live-a.log",
        ] {
            assert!(!l.is_part(&d.join(p)), "{p}");
        }
    }

    #[test]
    fn by_stamp_orders_machines_lines_and_keeps_one_stamps_order() {
        let all = "08:02 a2\n08:02 a1\n08:01 b1\n08:02 b2\n08";
        assert_eq!(
            by_stamp(all.lines(), 5),
            ["08", "08:01 b1", "08:02 a2", "08:02 a1", "08:02 b2"]
        );
    }

    /// The kept lines of every writer in one string, and whether any writer's walk was cut.
    fn cut_of(l: &Log, max: u64) -> Result<(String, bool)> {
        let writers = l.tail_writers(max)?;
        let mut out = Vec::new();
        for (text, _) in &writers {
            join(&mut out, text.as_bytes());
        }
        Ok((text_of(out), writers.iter().any(|(_, c)| *c)))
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
        assert_eq!(cut_of(&l, 10).unwrap(), (String::new(), false));
        assert!(l.modified().is_none());
        fs::write(d.join("watch.log"), "old\n").unwrap();
        assert_eq!(cut_of(&l, 100).unwrap(), ("old\n".to_string(), false));
        for line in ["r1", "r2", "r3"] {
            l.append("razer", line, 1).unwrap();
        }
        assert_eq!(
            cut_of(&l, 100).unwrap(),
            ("old\nr1\nr2\nr3\n".to_string(), false)
        );
        // Each machine is budgeted on its own: the one-file path's 4 bytes and razer's 9 both fit.
        assert_eq!(
            cut_of(&l, 9).unwrap(),
            ("old\nr1\nr2\nr3\n".to_string(), false)
        );
        assert_eq!(cut_of(&l, 7).unwrap(), ("old\nr2\nr3\n".to_string(), true));
        assert_eq!(cut_of(&l, 6).unwrap(), ("old\nr2\nr3\n".to_string(), true));
        assert_eq!(cut_of(&l, 3).unwrap(), ("r3\n".to_string(), true));
        assert!(l.modified().is_some());
    }

    #[test]
    fn a_tail_is_cut_by_what_a_machine_left_out_not_by_file_order() {
        let d = Scratch::new("seglog-tail-hosts");
        let l = log(&d);
        // A quiet host with one old line and a busy one with three: the quiet one's line is whole, so
        // only the busy host's walk is cut, and the quiet host's line is kept beside its newest.
        l.append("asus", "quiet", 1).unwrap();
        for line in ["b1", "b2", "b3"] {
            l.append("razer", line, 1).unwrap();
        }
        assert!(
            !cut_of(&l, 100).unwrap().1,
            "nothing was left out when every line fits"
        );
        let (text, cut) = cut_of(&l, 6).unwrap();
        assert!(cut, "razer's b1 was left out");
        assert!(
            text.contains("quiet\n"),
            "a quiet host's line is not crowded out: {text}"
        );
        for kept in ["b2\n", "b3\n"] {
            assert!(text.contains(kept), "{text}");
        }
        assert!(!text.contains("b1"), "{text}");
        let (text, cut) = cut_of(&l, 9).unwrap();
        assert!(!cut, "each host's lines all fit its own budget: {text}");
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
