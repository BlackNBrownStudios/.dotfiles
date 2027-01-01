//! The one reader and writer of the session registry: a log a project, `<sessions store>/<project>/`,
//! kept as per-host segments in `sessions.d/` ([`agent_core::seglog`]) and named by its one-file path,
//! `sessions.jsonl`. Each Stop appends a row, so a session has many, on more than one machine and under
//! more than one project: the newest by [`Seen`] answers for it, never the last in the log, whose
//! order across machines is not time. A segment is folded to each session's newest row as it is sealed,
//! so replaced rows do not pile up. A line that is no row is skipped and never ends a log's read.

use crate::outcomes::Seen;
use agent_core::seglog::{cap_bytes, Log};
use fleet_base::json::{self, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const NAME: &str = "sessions.jsonl";

/// The one-file path that names the registry of `project`, there or not.
pub fn of(root: &Path, project: &str) -> PathBuf {
    root.join(project).join(NAME)
}

/// The registries found, each by its one-file path, and why each that could not be looked at failed.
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

/// Every registry under `root` in path order, or one project's when named. A project that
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
        match Log::at(&f).and_then(|log| log.exists()) {
            Ok(true) => out.found.push(f),
            Ok(false) => {}
            Err(e) => out.unread.push(format!("{}: {e}", f.display())),
        }
    }
    out.found.sort();
    out
}

/// Every line of the registry `f` names, each machine's.
pub fn text(f: &Path) -> Result<String, String> {
    let read = Log::at(f).and_then(|log| log.read());
    read.map_err(|e| format!("{}: {e}", f.display()))
}

/// `row` added to `host`'s segment of the registry `f` names. A one-file registry still there (one not
/// moved yet, or written since by a peer on older code) becomes a sealed segment first.
pub fn append(f: &Path, host: &str, row: &Value) -> Result<(), String> {
    let add = || -> std::io::Result<()> {
        std::fs::create_dir_all(f.parent().unwrap_or(Path::new(".")))?;
        let log = Log::at(f)?;
        log.adopt(host)?;
        log.append_folded(host, row.to_json(), cap_bytes(), fold)
    };
    add().map_err(|e| format!("{}: {e}", f.display()))
}

/// A live segment's text as it is sealed: each session's newest row by [`Seen`], and its newest row
/// with a title (`ask/session.rs` reads that one), a later line winning a tie, in the order the kept
/// rows had. A line that is no JSON, or has no session id, is kept. What a reader takes of a session
/// across segments is unchanged, since only a row a newer one in this segment replaces goes.
fn fold(whole: &str) -> String {
    let parsed: Vec<(&str, Option<Value>)> = whole
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| (l, json::parse(l)))
        .collect();
    let mut newest: HashMap<String, (Seen, usize)> = HashMap::new();
    let mut titled: HashMap<String, (Seen, usize)> = HashMap::new();
    for (i, (_, row)) in parsed.iter().enumerate() {
        let Some(row) = row else { continue };
        let Some(id) = row.at("session_id").as_str() else {
            continue;
        };
        let has_title = row.at("title").as_str().is_some_and(|t| !t.is_empty());
        for (held, take) in [(&mut newest, true), (&mut titled, has_title)] {
            let seen = Seen::of(row);
            if take && held.get(id).is_none_or(|(h, _)| !seen.before(h)) {
                held.insert(id.to_string(), (seen, i));
            }
        }
    }
    let mut out = String::with_capacity(whole.len());
    for (i, (line, row)) in parsed.iter().enumerate() {
        let replaced = row
            .as_ref()
            .and_then(|r| r.at("session_id").as_str())
            .is_some_and(|id| newest[id].1 != i && titled.get(id).is_none_or(|t| t.1 != i));
        if !replaced {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Each line of `f` that `want` takes, parsed: None for one that is no JSON.
fn each(
    f: &Path,
    want: impl Fn(&str) -> bool,
    mut take: impl FnMut(Option<Value>),
) -> Result<(), String> {
    for line in text(f)?.split('\n') {
        if !line.trim().is_empty() && want(line) {
            take(json::parse(line));
        }
    }
    Ok(())
}

/// The newest row of each session in the registry `f` names, a later line winning a tie, in the order
/// those rows have in the log. A row with no session id is kept as it is.
pub fn rows(f: &Path) -> Result<Vec<Value>, String> {
    let mut rows: Vec<Option<Value>> = Vec::new();
    let mut at: HashMap<String, (Seen, usize)> = HashMap::new();
    each(
        f,
        |_| true,
        |row| {
            let Some(row) = row else { return };
            if let Some(id) = row.at("session_id").as_str() {
                let seen = Seen::of(&row);
                if let Some((held, i)) = at.get(id) {
                    if seen.before(held) {
                        return;
                    }
                    rows[*i] = None;
                }
                at.insert(id.to_string(), (seen, rows.len()));
            }
            rows.push(Some(row));
        },
    )?;
    Ok(rows.into_iter().flatten().collect())
}

/// Each registry with its [`rows`], one project's when named. One that does not read is said on
/// stderr as `who`, and the others still answer.
pub fn read(root: &Path, project: &str, who: &str) -> Vec<(PathBuf, Vec<Value>)> {
    let Files { found, mut unread } = files(root, project);
    let mut out = Vec::new();
    for f in found {
        match rows(&f) {
            Ok(rows) => out.push((f, rows)),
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

    /// Two sealed segments and a live one on two machines; the newest row of `x` is in the middle.
    fn segmented(s: &Scratch) -> PathBuf {
        let d = s.0.join("p/sessions.d");
        for (name, rows) in [
            (
                "0000000000-adopted.jsonl",
                "{\"session_id\":\"x\",\"updated\":1,\"n\":1}\n{\"session_id\":\"y\",\"updated\":1,\"n\":2}\n",
            ),
            (
                "0000000100-b.jsonl",
                "{\"session_id\":\"x\",\"updated\":9,\"n\":3}\n{\"session_id\":\"torn",
            ),
            (
                "live-a.jsonl",
                "{\"session_id\":\"x\",\"updated\":5,\"n\":4}\n{\"session_id\":\"z\",\"updated\":5,\"n\":5}\n",
            ),
        ] {
            write(&d.join(name), rows);
        }
        of(&s.0, "p")
    }

    #[test]
    fn a_registry_reads_across_its_segments_and_the_newest_row_wins_not_the_last() {
        let s = Scratch::new("registry-segments");
        let f = segmented(&s);
        assert_eq!(files(&s.0, "").all().unwrap(), std::slice::from_ref(&f));
        let n: Vec<f64> = rows(&f).unwrap().iter().map(|r| r.at("n").f()).collect();
        assert_eq!(n, [2.0, 3.0, 5.0]);
        let all = newest(&s.0, |_| true, |r| r.at("n").as_f64());
        let want = [("x", 3.0), ("y", 2.0), ("z", 5.0)].map(|(k, v)| (k.to_string(), v));
        assert_eq!((all.rows, all.skipped), (BTreeMap::from(want), 1));
        // What a peer on older code still writes is read beside the segments.
        write(&f, "{\"session_id\":\"old\",\"updated\":1,\"n\":6}\n");
        assert_eq!(rows(&f).unwrap().len(), 4);
    }

    #[test]
    fn an_append_takes_in_the_one_file_log_and_leaves_no_row_out() {
        let s = Scratch::new("registry-append");
        let f = of(&s.0, "p");
        let row = |id: &str| json::parse(&format!("{{\"session_id\":\"{id}\"}}")).unwrap();
        for (old, new) in [("a", "b"), ("late", "c")] {
            write(&f, &format!("{}\n", row(old).to_json()));
            append(&f, "here", &row(new)).unwrap();
            assert!(!f.exists());
        }
        let mut ids: Vec<String> = rows(&f)
            .unwrap()
            .iter()
            .map(|r| r.str_at("session_id").to_string())
            .collect();
        ids.sort();
        assert_eq!(ids, ["a", "b", "c", "late"]);
        assert!(append(&f, "", &row("d")).is_err());
    }

    #[test]
    fn a_sealed_segment_keeps_the_newest_titled_row_too() {
        let rows = "{\"session_id\":\"x\",\"updated\":1,\"title\":\"T\"}\n{\"session_id\":\"x\",\"updated\":2}\n{\"session_id\":\"x\",\"updated\":3,\"title\":\"\"}\n";
        assert_eq!(fold(rows).lines().count(), 2);
    }

    #[test]
    fn a_sealed_segment_keeps_the_newest_row_of_each_session() {
        let rows = [
            "{\"session_id\":\"x\",\"updated\":5,\"n\":1}",
            "not json",
            "{\"session_id\":\"y\",\"updated\":1,\"n\":2}",
            "{\"session_id\":\"x\",\"updated\":9,\"n\":3}",
            "{\"session_id\":\"x\",\"updated\":2,\"n\":4}",
            "{\"updated\":1,\"n\":5}",
        ]
        .join("\n");
        let kept: Vec<String> = fold(&rows).lines().map(str::to_string).collect();
        assert_eq!(
            kept,
            [
                rows.lines().nth(1).unwrap(),
                rows.lines().nth(2).unwrap(),
                rows.lines().nth(3).unwrap(),
                rows.lines().nth(5).unwrap()
            ]
        );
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
