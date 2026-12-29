//! The outcomes store's newest line per session (`<dir>/<project>/<YYYY-MM>.jsonl`), the one fold
//! fleet-bench and day-log read a day's sessions by.

use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};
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

/// A value's session id as jq's `.session_id` reads it: the last such key of an object, nothing
/// for null; any other value cannot be indexed, which fails the read as it fails jq.
fn session_id(v: &Value) -> Result<Option<&Value>, ()> {
    match v {
        Value::Null => Ok(None),
        Value::Obj(kv) => Ok(kv
            .iter()
            .rev()
            .find(|(k, _)| k == "session_id")
            .map(|(_, v)| v)),
        _ => Err(()),
    }
}

/// When a row was seen, `[.observed, .updated]`: the greater is the newer observation.
pub(crate) struct Seen(Value, Value);

impl Seen {
    pub(crate) fn of(row: &Value) -> Seen {
        Seen(row.at("observed").clone(), row.at("updated").clone())
    }

    pub(crate) fn before(&self, other: &Seen) -> bool {
        json::cmp(&self.0, &other.0)
            .then_with(|| json::cmp(&self.1, &other.1))
            .is_lt()
    }
}

/// One JSON value of a file: the string session id it names (an error for a value that is not an
/// object), when it was seen, and its text's place.
struct Row {
    id: Result<Option<String>, String>,
    seen: Seen,
    span: std::ops::Range<usize>,
}

/// Each JSON value in `text` (a file's).
fn values<'a>(name: &'a Path, text: &'a str) -> impl Iterator<Item = Result<Row, String>> + 'a {
    let at = move |i: usize| {
        format!(
            "{}: line {}",
            name.display(),
            text[..i].bytes().filter(|&b| b == b'\n').count() + 1
        )
    };
    json::stream(text).map(move |r| {
        let (v, span) = r.map_err(|i| format!("{}: not JSON", at(i)))?;
        let id = session_id(&v)
            .map(|id| id.and_then(Value::as_str).map(str::to_owned))
            .map_err(|()| format!("{}: a value that is not an object", at(span.start)));
        Ok(Row {
            id,
            seen: Seen::of(&v),
            span,
        })
    })
}

pub(crate) fn read(f: &Path) -> Result<String, String> {
    let bytes = std::fs::read(f).map_err(|e| format!("{}: {e}", f.display()))?;
    // jq reads a bad byte as U+FFFD; so does this.
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
}

/// The string session ids the values in `f` name (`$rows[].session_id | strings`).
pub fn ids(f: &Path) -> Result<BTreeSet<String>, String> {
    let text = read(f)?;
    values(f, &text)
        .filter_map(|r| r.and_then(|row| row.id).transpose())
        .collect()
}

/// The newest value's text for each string session id, by session id: the one seen last, and on a tie
/// the later one, files in the order given and values in file order (a session can
/// have rows under two projects, and the path that sorts last may hold the older). With `only`, just those sessions. A
/// value with a null or no session id is skipped; one that is not JSON or not an object fails it.
pub fn newest(
    files: &[PathBuf],
    only: Option<&BTreeSet<String>>,
) -> Result<BTreeMap<String, String>, String> {
    newest_with(files, only, Err::<(), String>)
}

/// [`newest`], with `not_object` given each value that is not an object: an `Err` from it fails the
/// read, an `Ok` skips that value. A file it cannot read, or text that is not JSON (which ends the
/// file's read, as it ends jq's), still fails it, since the rows after it would be lost unseen.
pub fn newest_with(
    files: &[PathBuf],
    only: Option<&BTreeSet<String>>,
    mut not_object: impl FnMut(String) -> Result<(), String>,
) -> Result<BTreeMap<String, String>, String> {
    let mut out: BTreeMap<String, (Seen, String)> = BTreeMap::new();
    for f in files {
        let text = read(f)?;
        for r in values(f, &text) {
            let Row { id, seen, span } = r?;
            let id = match id {
                Ok(id) => id,
                Err(why) => {
                    not_object(why)?;
                    continue;
                }
            };
            let Some(id) = id.filter(|id| only.is_none_or(|o| o.contains(id))) else {
                continue;
            };
            if out.get(&id).is_none_or(|(held, _)| !seen.before(held)) {
                out.insert(id, (seen, text[span].to_owned()));
            }
        }
    }
    Ok(out.into_iter().map(|(id, (_, row))| (id, row)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn files_are_the_c_glob_of_project_months() {
        let s = Scratch::new("outcomes-files");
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
    fn rows_with_no_time_tie_so_the_last_naming_a_session_wins_in_session_order() {
        let s = Scratch::new("outcomes-newest");
        let (a, b) = (s.0.join("a/1.jsonl"), s.0.join("b/1.jsonl"));
        write(
            &a,
            "{\"session_id\":\"s2\",\"n\":1}\n{\"n\":0}\nnull\n{\"session_id\":\"s1\", \"n\":1}\n",
        );
        write(
            &b,
            "{\"session_id\":\"s2\",\"n\":2} {\"session_id\":7}\n{\"session_id\":\"x\",\"session_id\":\"7\"}\n",
        );
        let all = newest(&[a.clone(), b.clone()], None).unwrap();
        let got: Vec<_> = all.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            got,
            [
                ("7", "{\"session_id\":\"x\",\"session_id\":\"7\"}"),
                ("s1", "{\"session_id\":\"s1\", \"n\":1}"),
                ("s2", "{\"session_id\":\"s2\",\"n\":2}"),
            ]
        );
        let only: BTreeSet<_> = ["s2".to_string(), "gone".to_string()].into();
        let got = newest(&[a, b], Some(&only)).unwrap();
        assert_eq!(got.keys().collect::<Vec<_>>(), ["s2"]);
    }

    #[test]
    fn a_row_seen_earlier_never_wins_by_its_path() {
        let s = Scratch::new("outcomes-seen");
        let row = |n: u32, observed: &str, updated: &str| {
            format!(r#"{{"session_id":"s","n":{n},"observed":"{observed}","updated":"{updated}"}}"#)
        };
        let (a, b) = (s.0.join("_runner/1.jsonl"), s.0.join("_unscoped/1.jsonl"));
        let win = |first: &str, last: &str| {
            write(&a, first);
            write(&b, last);
            newest(&[a.clone(), b.clone()], None).unwrap()["s"].clone()
        };
        let (old, new) = (row(1, "2026-11-23T01", "9"), row(2, "2026-11-23T02", "1"));
        assert_eq!(win(&new, &old), new);
        assert_eq!(win(&old, &new), new);
        let later = row(3, "2026-11-23T02", "2");
        assert_eq!(win(&later, &new), later, "updated breaks a tie on observed");
        let tie = row(4, "2026-11-23T02", "1");
        assert_eq!(win(&new, &tie), tie, "a full tie goes to the later row");
    }

    #[test]
    fn a_line_jq_could_not_read_fails_the_read_and_names_its_line() {
        let s = Scratch::new("outcomes-bad");
        let f = s.0.join("a/1.jsonl");
        write(&f, "{\"session_id\":\"s\"}\n{\"session_id\":\n");
        let e = newest(std::slice::from_ref(&f), None).unwrap_err();
        assert!(e.ends_with("1.jsonl: line 2: not JSON"), "{e}");
        write(&f, "{\"session_id\":\"s\"}\n[1]\n");
        let e = newest(std::slice::from_ref(&f), None).unwrap_err();
        assert!(e.ends_with("line 2: a value that is not an object"), "{e}");
    }

    #[test]
    fn ids_are_the_string_session_ids_a_rows_file_names() {
        let s = Scratch::new("outcomes-ids");
        let f = s.0.join("rows");
        write(
            &f,
            "{\"session_id\":\"a\"} {\"session_id\":3}\nnull {\"x\":1}\n{\"session_id\":\"b\"}",
        );
        assert_eq!(ids(&f).unwrap(), ["a".to_string(), "b".to_string()].into());
    }
}
