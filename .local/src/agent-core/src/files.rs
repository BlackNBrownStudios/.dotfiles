//! File writes the stores share, and the flock with a deadline they take.

use std::fs::{self, File, TryLockError};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

/// A new empty directory under the temp dir, mode 0700, named `<prefix>.<pid>.<n>`.
pub fn private_temp_dir(prefix: &str) -> std::io::Result<PathBuf> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let mut d = fs::DirBuilder::new();
    d.mode(0o700);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("{prefix}.{}.{n}", std::process::id()));
        match d.create(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            r => return r.map(|()| dir),
        }
    }
}

/// Seconds since `p` was written; `None` when it is not there.
pub fn written_ago(p: &Path) -> Option<i64> {
    let m = fs::metadata(p).ok()?.modified().ok()?;
    let at = m
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    Some(crate::now() - at)
}

/// `text` added to the end of `path`, which is created when it is not there.
pub fn append(path: &Path, text: impl AsRef<[u8]>) -> std::io::Result<()> {
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(text.as_ref())
}

/// The last `max` bytes of `p`, from the start of a line, and whether that cut anything.
pub fn tail(p: &Path, max: u64) -> std::io::Result<(Vec<u8>, bool)> {
    let mut f = File::open(p)?;
    let from = f.metadata()?.len().saturating_sub(max);
    let mut out = Vec::new();
    if from == 0 {
        f.read_to_end(&mut out)?;
        return Ok((out, false));
    }
    // From the byte before, so a cut that falls on a line's start keeps that line.
    f.seek(SeekFrom::Start(from - 1))?;
    f.read_to_end(&mut out)?;
    let line = out.iter().position(|b| *b == b'\n');
    Ok((out.split_off(line.map_or(out.len(), |i| i + 1)), true))
}

/// Whether the write to `path` went through; a failed one is said on stderr, the program's name,
/// the file and the error, so a caller that carries on past it never loses the write unseen.
/// A write whose loss is harmless skips this and says why on a `// lossy:` comment on or above it;
/// `tests/lint-lost-io.py` fails one that does neither.
pub fn report_write(path: &Path, r: std::io::Result<()>) -> bool {
    let Err(e) = r else { return true };
    let prog = std::env::args().next().unwrap_or_default();
    let prog = Path::new(&prog)
        .file_name()
        .map_or_else(|| "fleet".into(), |n| n.to_string_lossy());
    eprintln!("{prog}: cannot write {}: {e}", path.display());
    false
}

/// The file's text, empty when there is no file. Any other failure, one byte that is not UTF-8
/// included, is the error: a caller that took an unreadable file for an empty one would write
/// over it or add its lines a second time.
pub fn read_or_empty(p: &Path) -> std::io::Result<String> {
    match fs::read_to_string(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        r => r,
    }
}

/// `touch`: the file exists after it, created empty when missing, and its mtime is now.
pub fn touch(p: &Path) -> bool {
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(p)
        .and_then(|f| f.set_modified(std::time::SystemTime::now()))
        .is_ok()
}

/// `p` with `s` appended to its last component (`a/b` and `.lock` -> `a/b.lock`).
pub fn with_suffix(p: &Path, s: &str) -> PathBuf {
    let mut o = p.as_os_str().to_owned();
    o.push(s);
    PathBuf::from(o)
}

/// A name for a temp file beside `file`, to fill and rename over it: `.<name>.<pid>.<n>`, a new `n`
/// each call, so two threads replacing one file at once never share it.
pub fn temp_beside(file: &Path) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let mut name = std::ffi::OsString::from(".");
    name.push(file.file_name().unwrap_or_default());
    let n = N.fetch_add(1, Ordering::Relaxed);
    name.push(format!(".{}.{n}", std::process::id()));
    file.with_file_name(name)
}

/// `bytes` written whole to a temp file beside `file` with `mode`, then renamed over it, so a
/// reader never sees half of it. The temp is made with `mode`, so it is never wider while it
/// fills; the chmod after restores any bit the umask took. The temp is removed on any failure.
pub fn replace_mode(file: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    fill_and_rename(file, bytes, Some(mode), None, false)
}

/// [`replace_mode`] with the temp's data fsynced before the rename, for a hand-kept file that is
/// the only copy: a plain rename after an unclean shutdown can land a 0-byte file (razer, 2026-11-30,
/// an anchor). The rename itself is not fsynced; a lost rename leaves the old content.
pub fn replace_durable(file: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    fill_and_rename(file, bytes, Some(mode), None, true)
}

/// [`replace`] with the new content's mtime set to `at` before it lands, for a store whose readers
/// take its mtime as a date (a trimmed feed keeps its old one, a cache its source's).
pub fn replace_stamped(file: &Path, bytes: &[u8], at: SystemTime) -> std::io::Result<()> {
    fill_and_rename(file, bytes, None, Some(at), false)
}

/// The one temp-and-rename: a new temp beside `file` (made with `mode` and chmodded to it when
/// one is given, else the umask's default as `fs::write` makes it), filled, stamped with `at` when
/// one is given, fsynced when `sync`, renamed over `file`.
#[allow(
    clippy::disallowed_methods,
    reason = "the one temp-and-rename every replace goes through"
)]
fn fill_and_rename(
    file: &Path,
    bytes: &[u8],
    mode: Option<u32>,
    at: Option<SystemTime>,
    sync: bool,
) -> std::io::Result<()> {
    let tmp = &temp_beside(file);
    let mut open = fs::OpenOptions::new();
    open.write(true).create_new(true);
    if let Some(m) = mode {
        open.mode(m);
    }
    let r = open
        .open(tmp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            at.map_or(Ok(()), |t| f.set_modified(t))?;
            if sync {
                f.sync_all()?;
            }
            Ok(())
        })
        .and_then(|()| {
            mode.map_or(Ok(()), |m| {
                fs::set_permissions(tmp, fs::Permissions::from_mode(m))
            })
        })
        .and_then(|()| fs::rename(tmp, file));
    if r.is_err() {
        let _ = fs::remove_file(tmp);
    }
    r
}

/// [`replace_mode`] for a file only its owner reads.
pub fn replace_private(file: &Path, bytes: &[u8]) -> std::io::Result<()> {
    replace_mode(file, bytes, 0o600)
}

/// The entry names directly in `dir`, unsorted; empty when it cannot be read.
pub fn names(dir: &Path) -> Vec<String> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

/// `test -s`: something is there and it is not empty.
pub fn nonempty(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.len() > 0)
}

/// Replace the file's content whole through a temp of its own beside it ([`temp_beside`]), so a
/// reader never sees half of it and two writers at once never share a temp. A new file gets the
/// umask's default mode; an existing one's mode is not kept (use [`replace_mode`] for that).
pub fn replace(p: &Path, body: impl AsRef<[u8]>) -> std::io::Result<()> {
    fill_and_rename(p, body.as_ref(), None, None, false)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Shared,
    Exclusive,
}

/// An exclusive flock on `path`, made when missing and never truncated, waiting for any holder;
/// the lock ends when the returned file drops. The caller makes the directory: a lock never makes
/// a store appear. A wait with a deadline is [`flock_within`].
pub fn flock(path: &Path) -> std::io::Result<File> {
    let f = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    f.lock()?;
    Ok(f)
}

/// Flock `f` within `secs`. The flock blocks in a thread and this waits on its answer, so the
/// timeout is the channel's, with no polling. A wait that runs out leaves that thread blocked
/// until the process exits; the caller exits on Busy, or waits with [`flock_polled`] to go on (callers that go on after a timeout today: merge_proof, figure, hosts, park/sys).
pub fn flock_within(f: File, mode: Mode, secs: u64) -> std::io::Result<Option<File>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let r = match mode {
            Mode::Shared => f.lock_shared(),
            Mode::Exclusive => f.lock(),
        };
        let _ = tx.send(r.map(|()| f));
    });
    match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(r) => r.map(Some),
        Err(_) => Ok(None),
    }
}

/// How often [`flock_polled`] retries a held lock.
const FLOCK_POLL: Duration = Duration::from_millis(50);

/// Flock `f` within `secs` and leave no thread behind: for a caller that goes on after a timeout
/// (a [`flock_within`] thread stays blocked and takes the lock later, briefly stalling the next locker). flock(2) has no
/// timed form and nothing signals a release, so this retries a non-blocking lock every
/// [`FLOCK_POLL`] until the deadline; the one loop, bounded by `secs`.
pub fn flock_polled(f: File, mode: Mode, secs: u64) -> std::io::Result<Option<File>> {
    let deadline = Instant::now().checked_add(Duration::from_secs(secs));
    loop {
        let r = match mode {
            Mode::Shared => f.try_lock_shared(),
            Mode::Exclusive => f.try_lock(),
        };
        match r {
            Ok(()) => return Ok(Some(f)),
            Err(TryLockError::Error(e)) => return Err(e),
            Err(TryLockError::WouldBlock) if deadline.is_some_and(|d| Instant::now() >= d) => {
                return Ok(None)
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(FLOCK_POLL),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flock_polled_times_out_on_a_held_lock_and_takes_a_free_one() {
        let dir = std::env::temp_dir().join(format!("flock-polled-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("l");
        let held = flock(&path).unwrap();
        let other = fs::OpenOptions::new().write(true).open(&path).unwrap();
        assert!(flock_polled(other, Mode::Exclusive, 0).unwrap().is_none());
        drop(held);
        let again = fs::OpenOptions::new().write(true).open(&path).unwrap();
        assert!(flock_polled(again, Mode::Exclusive, 0).unwrap().is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn read_or_empty_is_empty_only_for_a_missing_file() {
        let dir = std::env::temp_dir().join(format!("read-or-empty-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(read_or_empty(&dir.join("none")).unwrap(), "");
        let f = dir.join("f");
        fs::write(&f, "a\n").unwrap();
        assert_eq!(read_or_empty(&f).unwrap(), "a\n");
        fs::write(&f, b"a\n\xff\n").unwrap();
        let bad = read_or_empty(&f).unwrap_err();
        assert_eq!(bad.kind(), std::io::ErrorKind::InvalidData);
        assert!(read_or_empty(&dir).is_err(), "a directory is no empty file");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn report_write_answers_whether_the_write_went_through() {
        let dir = std::env::temp_dir().join(format!("report-write-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("f");
        assert!(report_write(&f, fs::write(&f, "a\n")));
        let under_a_file = f.join("g");
        assert!(!report_write(
            &under_a_file,
            fs::write(&under_a_file, "b\n")
        ));
        assert_eq!(fs::read_to_string(&f).unwrap(), "a\n");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn two_temps_beside_one_file_are_two_files() {
        let f = Path::new("/a/b/_rbw_listing");
        let (one, two) = (temp_beside(f), temp_beside(f));
        assert_ne!(one, two);
        for t in [one, two] {
            assert_eq!(t.parent(), f.parent());
            let name = t.file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.starts_with("._rbw_listing."), "{name}");
        }
    }

    #[test]
    fn replace_mode_writes_whole_with_its_mode_and_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("replace-mode-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("claude_acct.prom");
        fs::write(&f, "old\n").unwrap();
        replace_mode(&f, b"new\n", 0o644).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "new\n");
        let mode = fs::metadata(&f).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644);
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            1,
            "only the file itself"
        );
        assert!(replace_mode(&dir.join("no/such/dir/f"), b"x", 0o644).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn replace_writes_whole_through_its_own_temp_and_leaves_none() {
        let dir = std::env::temp_dir().join(format!("replace-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("order");
        fs::write(&f, "old\n").unwrap();
        fs::write(dir.join("order.tmp"), "another writer's temp").unwrap();
        replace(&f, "new\n").unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "new\n");
        assert_eq!(
            fs::read_to_string(dir.join("order.tmp")).unwrap(),
            "another writer's temp",
            "a fixed `<file>.tmp` is never the temp"
        );
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            2,
            "no temp of its own left"
        );
        assert!(replace(&dir.join("no/such/dir/f"), "x").is_err());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn replace_stamped_lands_with_the_given_mtime() {
        let dir = std::env::temp_dir().join(format!("replace-stamped-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("feed");
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        replace_stamped(&f, b"kept\n", at).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "kept\n");
        assert_eq!(fs::metadata(&f).unwrap().modified().unwrap(), at);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1, "no temp left");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Two writers of one file at once: each takes the lock, reads, and writes back one more line,
    /// so a lost update shows as a short count. The old fixed `<file>.tmp` writers shared a temp.
    #[test]
    fn two_writers_under_flock_lose_no_update() {
        let dir = std::env::temp_dir().join(format!("flock-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (f, lock) = (dir.join("ledger"), dir.join("ledger.lock"));
        fs::write(&lock, "held by someone\n").unwrap();
        let writers: Vec<_> = (0..2)
            .map(|_| {
                let (f, lock) = (f.clone(), lock.clone());
                std::thread::spawn(move || {
                    for _ in 0..50 {
                        let _held = flock(&lock).unwrap();
                        let old = fs::read_to_string(&f).unwrap_or_default();
                        replace(&f, old + "x\n").unwrap();
                    }
                })
            })
            .collect();
        for w in writers {
            w.join().unwrap();
        }
        assert_eq!(fs::read_to_string(&f).unwrap().lines().count(), 100);
        assert_eq!(
            fs::read_to_string(&lock).unwrap(),
            "held by someone\n",
            "a lock file is never truncated"
        );
        assert!(
            flock(&dir.join("no/such/dir/lock")).is_err(),
            "a lock makes no directory"
        );
        fs::remove_dir_all(&dir).unwrap();
    }
}
