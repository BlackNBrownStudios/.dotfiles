//! The outcomes store's newest line per session (`<dir>/<project>/<YYYY-MM>.jsonl`), the fold
//! core.sh's outcomes_newest and outcomes_by_session ran as a jq reduce over every line.

use crate::json::{self, Value};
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

/// Each JSON value in `text` (a file's), with what it names as a string session id.
fn values<'a>(
    name: &'a Path,
    text: &'a str,
) -> impl Iterator<Item = Result<(Option<String>, std::ops::Range<usize>), String>> + 'a {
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
            .map_err(|()| format!("{}: a value that is not an object", at(span.start)))?;
        Ok((id.and_then(Value::as_str).map(str::to_owned), span))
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
        .filter_map(|r| r.map(|(id, _)| id).transpose())
        .collect()
}

/// The newest value's text for each string session id, by session id: the last value that names
/// it, files in the order given and values in file order. With `only`, just those sessions. A
/// value with a null or no session id is skipped; one that is not JSON or not an object fails it.
pub fn newest(
    files: &[PathBuf],
    only: Option<&BTreeSet<String>>,
) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for f in files {
        let text = read(f)?;
        for r in values(f, &text) {
            let (id, span) = r?;
            if let Some(id) = id.filter(|id| only.is_none_or(|o| o.contains(id))) {
                out.insert(id, text[span].to_owned());
            }
        }
    }
    Ok(out)
}

/// outcomes_latest's cut of one newest row (plan P148): the session, its cost and models, and each
/// PR with whether the row is final and whether the PR was reverted or its rework verified.
pub fn latest(row: &Value) -> Result<Value, String> {
    use super::reds::key;
    let mut out = Vec::new();
    for k in [
        "session_id",
        "harness",
        "cost_usd",
        "cost_by_model",
        "models",
        "class",
        "system",
    ] {
        out.push((k, key(row, k)?.clone()));
    }
    let fin = Value::Bool(*key(row, "final")? == Value::Bool(true));
    let prs = match key(row, "prs")? {
        v if v.truthy() => v,
        _ => &Value::Arr(Vec::new()),
    };
    let mut cut = Vec::new();
    for pr in super::vals::each(prs)? {
        let is_true = |v: &Value| Value::Bool(*v == Value::Bool(true));
        cut.push(Value::obj(vec![
            ("repo", key(pr, "repo")?.clone()),
            ("number", key(pr, "number")?.clone()),
            ("state", key(pr, "state")?.clone()),
            ("final", fin.clone()),
            ("reverted", is_true(key(pr, "reverted")?)),
            ("fixed", is_true(key(key(pr, "rework")?, "verified")?)),
        ]));
    }
    out.push(("prs", Value::Arr(cut)));
    Ok(Value::obj(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::{write, Scratch};

    #[test]
    fn latest_cuts_a_row_to_its_session_cost_and_prs() {
        let row = json::parse(r#"{"session_id":"s","cost_usd":1.50,"final":true,"x":1,"prs":[{"repo":"o/r","number":2,"state":"MERGED","reverted":true,"rework":{"verified":true},"y":3},{"repo":"o/r","number":3}]}"#).unwrap();
        assert_eq!(
            latest(&row).unwrap().to_json(),
            r#"{"session_id":"s","harness":null,"cost_usd":1.50,"cost_by_model":null,"models":null,"class":null,"system":null,"prs":[{"repo":"o/r","number":2,"state":"MERGED","final":true,"reverted":true,"fixed":true},{"repo":"o/r","number":3,"state":null,"final":true,"reverted":false,"fixed":false}]}"#
        );
        let bare = json::parse(r#"{"session_id":"t","prs":null}"#).unwrap();
        assert!(latest(&bare).unwrap().to_json().ends_with(r#""prs":[]}"#));
    }

    #[test]
    fn files_are_the_c_glob_of_project_months() {
        let s = Scratch::new("bench-files");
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
    fn the_last_line_naming_a_string_session_wins_in_session_order() {
        let s = Scratch::new("bench-newest");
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
    fn a_line_jq_could_not_read_fails_the_read_and_names_its_line() {
        let s = Scratch::new("bench-bad");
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
        let s = Scratch::new("bench-ids");
        let f = s.0.join("rows");
        write(
            &f,
            "{\"session_id\":\"a\"} {\"session_id\":3}\nnull {\"x\":1}\n{\"session_id\":\"b\"}",
        );
        assert_eq!(ids(&f).unwrap(), ["a".to_string(), "b".to_string()].into());
    }
}
