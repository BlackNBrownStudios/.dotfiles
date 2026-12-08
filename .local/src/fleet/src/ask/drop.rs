//! `agent-ask store drop`: remove some keys' lines from an ask file in one locked rewrite, so a
//! stale value cannot outlive its verdict. Also the lock and the rewrite every native writer of an
//! ask uses (set.rs, state.rs): the temp file sits beside the ask (the readers take `*.md` only), so
//! the rename is on one filesystem and a killed process leaves no cut-short ask.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::path::Path;

extern "C" {
    fn flock(fd: i32, op: i32) -> i32;
}

const LOCK_EX: i32 = 2; // mechanism: flock(2)

/// The exclusive lock on `<dir>/.lock` that `fm_set` (frontmatter.sh) takes too, held until the
/// returned file drops. Blocks until it is free, as `flock 9` did.
fn lock_dir(dir: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(".lock"))?;
    // SAFETY: the descriptor is the open file's own.
    if unsafe { flock(f.as_raw_fd(), LOCK_EX) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(f)
}

/// Run `f` holding the lock of `file`'s project (`.lock` beside it), so a check and the write it
/// decides are one step. `held`: the caller already holds it (a second flock would wait on itself).
pub fn locked<T>(file: &Path, held: bool, f: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
    let dir = file
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let _lock = if held { None } else { Some(lock_dir(dir)?) };
    f()
}

/// Replace `file` with `edit` of its bytes: a temp file beside it, its mode kept, renamed over it.
/// The caller holds the lock. A missing file is an error and leaves nothing behind.
pub fn rewrite(file: &Path, edit: impl FnOnce(&[u8]) -> Vec<u8>) -> io::Result<()> {
    let text = fs::read(file)?;
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = Path::new(&tmp);
    let written = (|| {
        let mut f = File::create(tmp)?;
        f.write_all(&edit(&text))?;
        f.set_permissions(fs::metadata(file)?.permissions())?;
        fs::rename(tmp, file)
    })();
    if written.is_err() {
        let _ = fs::remove_file(tmp);
    }
    written
}

/// `text` without the lines `key: ...` for each of `keys` (the key is what precedes the first
/// `": "`); every other line is kept, a body line and a key written without its space too, and the
/// last line ends in a newline.
pub fn without_keys(text: &str, keys: &[String]) -> String {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last() == Some(&"") {
        lines.pop();
    }
    let mut out = String::with_capacity(text.len());
    for line in lines {
        let dropped = line
            .split_once(": ")
            .is_some_and(|(k, _)| keys.iter().any(|d| d == k));
        if !dropped {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Rewrite `file` without `keys`' lines. `held`: the caller already holds the directory's lock.
pub fn drop_keys(file: &Path, keys: &[String], held: bool) -> io::Result<()> {
    locked(file, held, || {
        rewrite(file, |text| {
            without_keys(&String::from_utf8_lossy(text), keys).into_bytes()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::Scratch;

    fn keys(k: &[&str]) -> Vec<String> {
        k.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn drops_those_keys_lines_and_keeps_every_other() {
        let text = "id: A1\nstatus: pending\nassume_at: 2026-12-05T10:00:00Z\nverdict: hold\nnote: keeps assume_at: inside a value\nassume_at:no-space\n";
        assert_eq!(
            without_keys(text, &keys(&["verdict"])),
            "id: A1\nstatus: pending\nassume_at: 2026-12-05T10:00:00Z\nnote: keeps assume_at: inside a value\nassume_at:no-space\n"
        );
        assert_eq!(
            without_keys(text, &keys(&["assume_at", "status", "verdict"])),
            "id: A1\nnote: keeps assume_at: inside a value\nassume_at:no-space\n"
        );
        assert_eq!(without_keys("a: 1\nb: 2", &keys(&["x"])), "a: 1\nb: 2\n");
        assert_eq!(without_keys("a: 1\n", &keys(&["a"])), "");
    }

    #[test]
    fn the_rewrite_is_in_place_with_no_temp_file_and_the_same_mode() {
        let s = Scratch::new("ask-drop");
        let f = s.0.join("A1.md");
        fs::write(&f, "id: A1\nverdict: hold\n").unwrap();
        fs::set_permissions(&f, std::os::unix::fs::PermissionsExt::from_mode(0o640)).unwrap();
        drop_keys(&f, &keys(&["verdict"]), false).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "id: A1\n");
        let mut names: Vec<_> = fs::read_dir(&s.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, [".lock", "A1.md"]);
        let mode =
            std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&f).unwrap().permissions());
        assert_eq!(mode & 0o777, 0o640);
        drop_keys(&f, &keys(&["id"]), true).unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "");
    }

    #[test]
    fn a_missing_ask_is_an_error_and_leaves_nothing_behind() {
        let s = Scratch::new("ask-drop-missing");
        assert!(drop_keys(&s.0.join("nope.md"), &keys(&["a"]), false).is_err());
        assert_eq!(fs::read_dir(&s.0).unwrap().count(), 1, "only the lock");
    }
}
