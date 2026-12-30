//! The one reader of the registry files, `<sessions store>/<project>/sessions.jsonl`. The Stop hooks
//! of many sessions write them, so a line that is no row is skipped and never ends a file's read, and
//! a session can have a row under two projects, so the newest one answers for it.

use crate::json::{self, Value};
use crate::jsonl;
use crate::outcomes::{self, Seen};
use std::collections::BTreeMap;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};

const NAME: &str = "sessions.jsonl";

/// The registry file of `project`, there or not.
pub fn of(root: &Path, project: &str) -> PathBuf {
    root.join(project).join(NAME)
}

/// Every registry file under `root` in path order, or one project's when named.
pub fn files(root: &Path, project: &str) -> Result<Vec<PathBuf>, String> {
    if !project.is_empty() {
        let own = of(root, project);
        return Ok(own.is_file().then_some(own).into_iter().collect());
    }
    let mut out = outcomes::files(root)?;
    out.retain(|f| f.ends_with(NAME));
    Ok(out)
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

/// The rows of one file in file order, none for a file that does not read.
pub fn rows(f: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let _ = each(f, |_| true, |row| out.extend(row));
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
    let (mut skipped, mut unread) = (0, Vec::new());
    let files = files(root, "").unwrap_or_else(|e| {
        unread.push(e);
        Vec::new()
    });
    for f in files {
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
    use crate::test_util::{write, Scratch};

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
        let ids: Vec<String> = rows(&f).iter().map(|r| r.at("session_id").text()).collect();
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
        assert_eq!(files(&s.0, "b").unwrap(), [s.0.join("b/sessions.jsonl")]);
        assert!(files(&s.0, "none").unwrap().is_empty());
    }
}
