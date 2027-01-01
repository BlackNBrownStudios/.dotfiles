//! The one writer of a `key: value` header, in one locked rewrite. A key's first line is
//! replaced in place and its later repeats dropped, a key the file lacks is added, every other line is
//! kept, and the file is replaced by a temp file renamed over it, so a reader sees the old file or the
//! new one. An ask is flat: a `---` line ends nothing and a new key goes at the end. A
//! queue item has a header ([`write_header`]): its first `---` ends it, a new key goes just above that
//! line, and `header_del`'s drop (core.sh) runs in the same rewrite. This file is the asks store's one
//! native writer (stores.json): ask/state.rs and drop.rs write through its lock, its rewrite and its marker
//! touch; the queue's phases-resolve (queue/phaseresolve.rs) writes an item through it. The temp file
//! sits beside the file (the readers take `*.md` only), so the rename is on one filesystem and a killed
//! process leaves no cut-short file.

use std::fs::{self, File};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// The exclusive lock on `<dir>/.lock` held until the returned file drops. Blocks until it is free.
fn lock_dir(dir: &Path) -> io::Result<File> {
    agent_core::files::flock(&dir.join(".lock"))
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
    let mode = fs::metadata(file)?.permissions().mode() & 0o7777;
    agent_core::files::replace_mode(file, &edit(&text), mode)
}

/// Touch the store's marker `name` (`.changed`, `.deliver`) under `root`, which a path unit
/// watches. A store it cannot touch is no error: the next pass reads the change.
pub fn touch(root: &Path, name: &str) {
    let _ = File::create(root.join(name));
}

/// A key and the value to write for it.
pub type Pair = (String, String);

/// The pair that writes `v` to key `k`.
pub fn pair(k: &str, v: &str) -> Pair {
    (k.to_string(), v.to_string())
}

/// Why `pairs` cannot be written, as fm_set refused: a key that is not one word (empty, or holding a
/// space or a colon), or a value that spans lines.
fn refused(pairs: &[Pair]) -> Option<String> {
    pairs.iter().find_map(|(k, v)| {
        if k.is_empty() || k.chars().any(|c| c.is_whitespace() || c == ':') {
            Some(format!("not a header key: {k}"))
        } else if v.contains('\n') {
            Some(format!("a value cannot span lines: {k}"))
        } else {
            None
        }
    })
}

/// `text` with `pairs` written by fm_set's rules and `drop`'s lines removed. A key given twice writes
/// its last value, where its first would go. A line is a key's when it starts with `<key>:` (a space
/// after it or not). `flat`: a `---` line ends nothing; else the first one ends the header, the keys
/// not yet written go just above it, and the lines below it are kept as they are.
fn with_fields<'a>(text: &[u8], pairs: &'a [Pair], drop: &[&str], flat: bool) -> Vec<u8> {
    let value = |k: &str| {
        pairs
            .iter()
            .rev()
            .find(|(p, _)| p == k)
            .map_or("", |(_, v)| v.as_str())
    };
    let keyed =
        |line: &[u8], k: &str| line.starts_with(k.as_bytes()) && line.get(k.len()) == Some(&b':');
    let mut done: Vec<&'a str> = Vec::new();
    let mut out = Vec::with_capacity(text.len() + 64);
    let put = |out: &mut Vec<u8>, k: &str| {
        out.extend_from_slice(format!("{k}: {}\n", value(k)).as_bytes());
    };
    let flush = |out: &mut Vec<u8>, done: &mut Vec<&'a str>| {
        for (k, _) in pairs {
            if !done.contains(&k.as_str()) {
                put(out, k);
                done.push(k);
            }
        }
    };
    let mut lines: Vec<&[u8]> = text.split(|&b| b == b'\n').collect();
    if lines.last() == Some(&&b""[..]) {
        lines.pop();
    }
    let mut body = false;
    for line in lines {
        if !flat && !body && line == b"---" {
            flush(&mut out, &mut done);
            body = true;
        }
        if !body {
            if drop.iter().any(|k| keyed(line, k)) {
                continue;
            }
            if let Some(k) = pairs
                .iter()
                .map(|(k, _)| k.as_str())
                .find(|k| keyed(line, k))
            {
                if !done.contains(&k) {
                    put(&mut out, k);
                    done.push(k);
                }
                continue;
            }
        }
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    if !body {
        flush(&mut out, &mut done);
    }
    out
}

/// Write `pairs` into `file` with the lock already held. A refused pair writes nothing
/// (`InvalidInput`); so does a file that is gone (`NotFound`: a closed ask is never brought back).
pub fn write(file: &Path, pairs: &[Pair]) -> io::Result<()> {
    if let Some(why) = refused(pairs) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    }
    rewrite(file, |text| with_fields(text, pairs, &[], true))
}

/// Write `pairs` and remove `drop`'s lines in one rename, with the lock already held: no reader
/// sees the fields without the drop (`return`'s pending ask that still has its answer).
pub fn write_dropping(file: &Path, pairs: &[Pair], drop: &[String]) -> io::Result<()> {
    if let Some(why) = refused(pairs) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    }
    rewrite(file, |text| {
        let kept = super::drop::without_keys(&String::from_utf8_lossy(text), drop);
        with_fields(kept.as_bytes(), pairs, &[], true)
    })
}

/// Write `pairs` into a file with a header (a queue item) and drop `drop`'s header lines, in one
/// rename, with the lock already held: fm_set's rules and header_del's (core.sh) as the bash wrote
/// them. A refused pair writes nothing (`InvalidInput`), and so does a file that is gone (`NotFound`).
pub fn write_header(file: &Path, pairs: &[Pair], drop: &[&str]) -> io::Result<()> {
    if let Some(why) = refused(pairs) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, why));
    }
    rewrite(file, |text| with_fields(text, pairs, drop, false))
}

/// [`write`] under the project's lock; `held`: the caller holds it already.
pub fn set_fields(file: &Path, pairs: &[Pair], held: bool) -> io::Result<()> {
    locked(file, held, || write(file, pairs))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::Scratch;
    use std::fs;

    fn p(kv: &[(&str, &str)]) -> Vec<Pair> {
        kv.iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn set(text: &str, kv: &[(&str, &str)]) -> String {
        String::from_utf8(with_fields(text.as_bytes(), &p(kv), &[], true)).unwrap()
    }

    #[test]
    fn the_first_line_is_replaced_repeats_dropped_and_a_new_key_appended() {
        let text = "id: A1\nstatus: pending\nnote: a\nstatus: stale\nstatus:no-space\nbody line\n";
        assert_eq!(
            set(text, &[("status", "answered"), ("answer", "go")]),
            "id: A1\nstatus: answered\nnote: a\nbody line\nanswer: go\n"
        );
    }

    #[test]
    fn a_key_matches_only_itself_and_flat_means_a_rule_line_is_kept() {
        let text = "delivery_at: x\n---\ndelivery: queued\n";
        assert_eq!(
            set(text, &[("delivery", "done")]),
            "delivery_at: x\n---\ndelivery: done\n",
            "delivery does not take delivery_at's line, and --- ends nothing"
        );
    }

    #[test]
    fn edge_texts_and_a_key_given_twice() {
        assert_eq!(set("", &[("a", "1")]), "a: 1\n");
        assert_eq!(set("a: 0", &[("a", "1")]), "a: 1\n", "no last newline");
        assert_eq!(
            set("x: 1\n", &[("a", "1"), ("b", ""), ("a", "2")]),
            "x: 1\na: 2\nb: \n"
        );
        assert_eq!(
            set("v: 1\n", &[("v", "a\\b c")]),
            "v: a\\b c\n",
            "a backslash is kept"
        );
        let raw = b"k: \xff\xfe\nb: 1\n";
        assert_eq!(
            with_fields(raw, &p(&[("b", "2")]), &[], true),
            b"k: \xff\xfe\nb: 2\n".to_vec(),
            "bytes that are not UTF-8 pass through"
        );
    }

    #[test]
    fn a_header_ends_at_its_first_rule_where_a_new_key_goes_and_a_drop_stops() {
        let head = |text: &str, kv: &[(&str, &str)], drop: &[&str]| {
            String::from_utf8(with_fields(text.as_bytes(), &p(kv), drop, false)).unwrap()
        };
        let item = "slug: a-p4\nafter: a-p3\nphases: 4\n---\nphases: 9 in the body\nafter: body\n";
        assert_eq!(
            head(item, &[("phases", "5"), ("takes", "[]")], &["after"]),
            "slug: a-p4\nphases: 5\ntakes: []\n---\nphases: 9 in the body\nafter: body\n",
            "fm_set and header_del touch the header alone"
        );
        assert_eq!(
            head("slug: x\n", &[("after", "y")], &[]),
            "slug: x\nafter: y\n",
            "with no rule line a new key goes at the end"
        );
        assert_eq!(
            head("a: 1\nafter_by_hand: 1\n---\n", &[], &["after"]),
            "a: 1\nafter_by_hand: 1\n---\n"
        );
    }

    #[test]
    fn refused_names_a_bad_key_or_a_value_of_several_lines() {
        assert_eq!(refused(&p(&[("a", "1")])), None);
        assert!(refused(&p(&[("", "1")])).is_some());
        assert!(refused(&p(&[("a b", "1")])).is_some());
        assert!(refused(&p(&[("a:", "1")])).is_some());
        assert!(refused(&p(&[("a", "1\n2")]))
            .unwrap()
            .contains("span lines"));
    }

    #[test]
    fn writers_of_different_keys_all_land_under_the_lock() {
        let s = Scratch::new("ask-set-many");
        let f = s.0.join("A1.md");
        fs::write(&f, "id: A1\n").unwrap();
        std::thread::scope(|t| {
            for i in 0..16 {
                let f = &f;
                t.spawn(move || set_fields(f, &p(&[(&format!("k{i}"), "v")]), false).unwrap());
            }
        });
        let text = fs::read_to_string(&f).unwrap();
        for i in 0..16 {
            assert!(text.contains(&format!("k{i}: v\n")), "k{i} lost: {text}");
        }
    }

    #[test]
    fn set_fields_rewrites_in_place_and_writes_nothing_when_refused_or_gone() {
        let s = Scratch::new("ask-set");
        let f = s.0.join("A1.md");
        fs::write(&f, "id: A1\nstatus: pending\n").unwrap();
        set_fields(&f, &p(&[("status", "answered")]), false).unwrap();
        assert_eq!(
            fs::read_to_string(&f).unwrap(),
            "id: A1\nstatus: answered\n"
        );
        let e = set_fields(&f, &p(&[("status", "a\nb")]), false).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(
            fs::read_to_string(&f).unwrap(),
            "id: A1\nstatus: answered\n"
        );
        let gone = s.0.join("gone.md");
        let e = set_fields(&gone, &p(&[("a", "1")]), true).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        let mut names: Vec<_> = fs::read_dir(&s.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            [".lock", "A1.md"],
            "no temp file, no ask brought back"
        );
    }
}
