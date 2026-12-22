//! The `<store>/<project>/<month>.jsonl` stores as files: which there are, and their lines.
//! Every reader of one shares these; what a line means is the reader's.

use crate::json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::ops::ControlFlow;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

/// `<dir>/*/*.jsonl` as the C locale's glob lists it: no dot-names, sorted by the bytes of the
/// path under `dir`. A missing `dir` lists nothing.
pub fn files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let visible = |p: &Path| {
        p.file_name()
            .is_some_and(|n| !n.as_bytes().starts_with(b"."))
    };
    let list = |d: &Path| -> Result<Vec<PathBuf>, String> {
        match std::fs::read_dir(d) {
            Ok(rd) => Ok(rd.filter_map(|e| e.ok().map(|e| e.path())).collect()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(format!("{}: {e}", d.display())),
        }
    };
    let mut out = Vec::new();
    for sub in list(dir)? {
        if !visible(&sub) || !sub.is_dir() {
            continue;
        }
        out.extend(
            list(&sub)?.into_iter().filter(|f| {
                visible(f) && f.extension().is_some_and(|x| x == "jsonl") && f.is_file()
            }),
        );
    }
    out.sort_by(|a, b| a.as_os_str().as_bytes().cmp(b.as_os_str().as_bytes()));
    Ok(out)
}

/// Each line of `f` in turn, a bad byte as U+FFFD as jq reads it, until `each` breaks. One line is
/// held at a time, so a reader's memory follows what it keeps and not the file.
pub fn lines(f: &Path, mut each: impl FnMut(&str) -> ControlFlow<()>) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{}: {e}", f.display());
    let mut from = BufReader::new(File::open(f).map_err(failed)?);
    let mut buf = Vec::new();
    while from.read_until(b'\n', &mut buf).map_err(failed)? > 0 {
        let line = String::from_utf8_lossy(buf.strip_suffix(b"\n").unwrap_or(&buf));
        if each(&line).is_break() {
            break;
        }
        buf.clear();
    }
    Ok(())
}

/// The rows as JSON lines, with no newline after the last.
pub fn text(rows: &[Value]) -> String {
    let l: Vec<String> = rows.iter().map(Value::to_json).collect();
    l.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    #[test]
    fn files_are_the_c_glob_of_project_months() {
        let s = Scratch::new("jsonl-files");
        for f in [
            "a-b/2026-11.jsonl",
            "a/2026-12.jsonl",
            "a/2026-11.jsonl",
            "B/x.jsonl",
        ] {
            write(&s.0.join(f), "");
        }
        write(&s.0.join("a/notes.md"), "");
        write(&s.0.join("a/.hidden.jsonl"), "");
        write(&s.0.join(".cache/x.jsonl"), "");
        write(&s.0.join("top.jsonl"), "");
        std::fs::create_dir_all(s.0.join("a/dir.jsonl")).unwrap();
        let got: Vec<_> = files(&s.0)
            .unwrap()
            .iter()
            .map(|p| p.strip_prefix(&s.0).unwrap().display().to_string())
            .collect();
        assert_eq!(
            got,
            [
                "B/x.jsonl",
                "a-b/2026-11.jsonl",
                "a/2026-11.jsonl",
                "a/2026-12.jsonl"
            ],
            "byte order of the whole path: '-' sorts before '/'"
        );
        assert_eq!(files(&s.0.join("none")).unwrap(), Vec::<PathBuf>::new());
    }

    #[test]
    fn lines_come_one_at_a_time_with_or_without_a_last_newline_until_a_break() {
        let s = Scratch::new("jsonl-lines");
        let f = s.0.join("f");
        std::fs::write(&f, b"a\n\nb\xff\nc").unwrap();
        let mut got = Vec::new();
        lines(&f, |l| {
            got.push(l.to_string());
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!(got, ["a", "", "b\u{fffd}", "c"]);
        let mut n = 0;
        lines(&f, |_| {
            n += 1;
            ControlFlow::Break(())
        })
        .unwrap();
        assert_eq!(n, 1);
        let e = lines(&s.0.join("none"), |_| ControlFlow::Continue(())).unwrap_err();
        assert!(e.contains("none: "), "{e}");
    }
}
