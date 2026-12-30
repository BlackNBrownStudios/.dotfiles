//! The one reader of the registry files, `<sessions store>/<project>/sessions.jsonl`. The Stop hooks
//! of many sessions write them, so a line that is no row is skipped and never ends a file's read, and
//! a session can have a row under two projects, so the newest one answers for it.

use fleet_base::json::{self, Value};
use fleet_base::jsonl;
use crate::outcomes::Seen;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

const NAME: &str = "sessions.jsonl";

/// The registry file of `project`, there or not.
pub fn of(root: &Path, project: &str) -> PathBuf {
    root.join(project).join(NAME)
}

/// The registry files found, and why each one that could not be looked at failed.
pub struct Files {
    pub found: Vec<PathBuf>,
    pub unread: Vec<String>,
}

impl Files {
    /// The files when every one could be looked at, else the first failure: for a reader whose
    /// answer is wrong with a project missing.
    pub fn all(self) -> Result<Vec<PathBuf>, String> {
        match self.unread.into_iter().next() {
            Some(why) => Err(why),
            None => Ok(self.found),
        }
    }
}

/// Every registry file under `root` in path order, or one project's when named. A project that
/// does not read costs only itself. One with no registry, and a store not made yet, are no failure.
pub fn files(root: &Path, project: &str) -> Files {
    let mut out = Files {
        found: Vec::new(),
        unread: Vec::new(),
    };
    let candidates = match project {
        "" => match std::fs::read_dir(root) {
            Ok(dirs) => dirs
                .flatten()
                .filter(|d| !d.file_name().as_encoded_bytes().starts_with(b"."))
                .map(|d| d.path().join(NAME))
                .collect(),
            Err(e) => {
                if e.kind() != ErrorKind::NotFound {
                    out.unread.push(format!("{}: {e}", root.display()));
                }
                Vec::new()
            }
        },
        one => vec![of(root, one)],
    };
    for f in candidates {
        match std::fs::metadata(&f) {
            Ok(m) if m.is_file() => out.found.push(f),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(e) => out.unread.push(format!("{}: {e}", f.display())),
        }
    }
    out.found.sort();
    out
}

/// Each line of `f` that `want` takes, parsed: None for one that is no JSON.
fn each(
    f: &Path,
    want: impl Fn(&str) -> bool,
    mut take: impl FnMut(Option<Value>),
) -> Result<(), String> {
    jsonl::lines(f, |line| {
        if !line.trim().is_empty() && want(line) {
            take(json::parse(line));
        }
        ControlFlow::Continue(())
    })
}

/// Each registry file with its rows in file order, one project's when named. A file that does not
/// read is said on stderr as `who`, and the others still answer.
pub fn read(root: &Path, project: &str, who: &str) -> Vec<(PathBuf, Vec<Value>)> {
    let Files { found, mut unread } = files(root, project);
    let mut out = Vec::new();
    for f in found {
        let mut rows = Vec::new();
        match each(&f, |_| true, |row| rows.extend(row)) {
            Ok(()) => out.push((f, rows)),
            Err(why) => unread.push(why),
        }
    }
    for why in unread {
        eprintln!("{who}: session registry: {why}");
    }
    out
}

/// What [`newest`] read.
pub struct Newest<T> {
    pub rows: BTreeMap<String, T>,
    /// Lines that are no JSON.
    pub skipped: usize,
    /// Why each file or directory that did not read failed.
    pub unread: Vec<String>,
}

/// What `pick` takes of each session's newest row it takes anything of, a later line winning a tie.
/// `want` is a cheap test of the raw line, so a scan for a few sessions parses only their rows; one
/// row is held at a time besides what `pick` keeps.
pub fn newest<T>(
    root: &Path,
    want: impl Fn(&str) -> bool,
    pick: impl Fn(Value) -> Option<T>,
) -> Newest<T> {
    let mut kept: BTreeMap<String, (Seen, T)> = BTreeMap::new();
    let mut skipped = 0;
    let Files { found, mut unread } = files(root, "");
    for f in found {
        let read = each(&f, &want, |row| {
            let Some(row) = row else {
                skipped += 1;
                return;
            };
            let Some(id) = row.at("session_id").as_str().map(str::to_string) else {
                return;
            };
            let seen = Seen::of(&row);
            if kept.get(&id).is_some_and(|(k, _)| seen.before(k)) {
                return;
            }
            if let Some(t) = pick(row) {
                kept.insert(id, (seen, t));
            }
        });
        unread.extend(read.err());
    }
    Newest {
        rows: kept.into_iter().map(|(id, (_, t))| (id, t)).collect(),
        skipped,
        unread,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fleet_base::test_util::{write, Scratch};

    #[test]
    fn a_bad_byte_costs_its_own_line_and_the_rest_still_read() {
        let s = Scratch::new("registry-bad-byte");
        let f = s.0.join("p/sessions.jsonl");
        write(&f, "");
        std::fs::write(
            &f,
            b"{\"session_id\":\"a\"}\n\xff\n\n{\"session_id\":\"b\",\"title\":\"x\xff\"}\n",
        )
        .unwrap();
        let ids: Vec<String> = read(&s.0, "p", "test")
            .iter()
            .flat_map(|(_, rows)| rows)
            .map(|r| r.at("session_id").text())
            .collect();
        assert_eq!(ids, ["a", "b"]);
        let n = newest(&s.0, |_| true, Some);
        assert_eq!((n.rows.len(), n.skipped, n.unread.len()), (2, 1, 0));
    }

    #[test]
    fn a_sessions_newest_row_answers_whichever_project_or_line_holds_it() {
        let s = Scratch::new("registry-newest");
        write(
            &s.0.join("a/sessions.jsonl"),
            "{\"session_id\":\"x\",\"updated\":9,\"n\":1}\n{\"session_id\":\"y\",\"n\":2}\n{\"session_id\":\"y\",\"n\":3}",
        );
        write(
            &s.0.join("b/sessions.jsonl"),
            "{\"session_id\":\"x\",\"updated\":5,\"n\":4}",
        );
        write(&s.0.join("b/other.jsonl"), "{\"session_id\":\"z\",\"n\":5}");
        let n = newest(&s.0, |_| true, |r| r.at("n").as_f64()).rows;
        assert_eq!(n, BTreeMap::from([("x".into(), 1.0), ("y".into(), 3.0)]));
        let only = newest(&s.0, |l| l.contains("\"x\""), |r| r.at("n").as_f64()).rows;
        assert_eq!(only.into_keys().collect::<Vec<_>>(), ["x"]);
        assert_eq!(
            files(&s.0, "b").all().unwrap(),
            [s.0.join("b/sessions.jsonl")]
        );
        assert!(files(&s.0, "none").all().unwrap().is_empty());
        assert!(files(&s.0.join("none"), "").all().unwrap().is_empty());
    }

    // A link to itself fails to open for root too, which a mode of 000 does not.
    #[test]
    fn a_project_that_does_not_read_costs_only_itself_and_is_named() {
        let s = Scratch::new("registry-unread");
        write(&s.0.join("a/sessions.jsonl"), "{\"session_id\":\"x\"}");
        let bad = s.0.join("b/sessions.jsonl");
        std::fs::create_dir_all(s.0.join("b")).unwrap();
        std::os::unix::fs::symlink(&bad, &bad).unwrap();
        let got = files(&s.0, "");
        assert_eq!(got.found, [s.0.join("a/sessions.jsonl")]);
        assert!(got.unread[0].contains("b/sessions.jsonl"));
        assert!(got.all().is_err());
        assert_eq!(read(&s.0, "", "test").len(), 1);
        let n = newest(&s.0, |_| true, Some);
        assert_eq!((n.rows.len(), n.unread.len()), (1, 1));
    }
}
