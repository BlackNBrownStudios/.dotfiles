//! The job archive (`schedules-sync`'s `jobs.jsonl`): one line per attempt of a run, with every
//! job and step of it, 90 days of them (2.2 GB on 2026-12-31). Held whole it is more memory than a
//! process gets, so this type is the only way to its file, and its one read streams the lines and
//! makes the caller say what it keeps of each record. `schedules-sync` has the same door in Python
//! (`read_jobs`, ledger.py).

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use crate::builds::RunKey;
use crate::run_detail::Record;

/// The archive at a path. The path is private: nothing outside this file opens it.
#[derive(Clone, Debug)]
pub struct JobArchive(PathBuf);

impl<P: Into<PathBuf>> From<P> for JobArchive {
    fn from(p: P) -> Self {
        JobArchive(p.into())
    }
}

impl fmt::Display for JobArchive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.display().fmt(f)
    }
}

impl JobArchive {
    /// Whether `p` is the archive's file.
    pub fn is(&self, p: &Path) -> bool {
        self.0 == p
    }

    /// What `reduce` keeps of each run's record, each key once as its last line wrote it, and how
    /// many lines do not parse. One record is held at a time, so a read costs what `reduce`
    /// returns: return the fields the caller draws, never the record of every run. None keeps
    /// nothing of the run. `want` is a cheap test on the raw line, so only a line that can be the
    /// caller's is parsed. A last line that does not parse is a write still in progress and is
    /// skipped; any other, and any line that is not UTF-8, is counted.
    pub fn read<T>(
        &self,
        want: impl Fn(&str) -> bool,
        reduce: impl Fn(Record) -> Option<T>,
    ) -> Result<(HashMap<RunKey, T>, usize), String> {
        let why = |e: std::io::Error| format!("{self}: {e}");
        let file = File::open(&self.0).map_err(why)?;
        let mut kept = HashMap::new();
        let mut bad = 0;
        // Whether the last line read does not parse: counted once another line follows it.
        let mut torn = false;
        for line in crate::jsonl::lines(BufReader::new(file)) {
            let line = line.map_err(why)?;
            if line.as_deref().is_some_and(|l| l.trim().is_empty()) {
                continue;
            }
            bad += usize::from(std::mem::take(&mut torn));
            let Some(line) = line else {
                torn = true;
                continue;
            };
            if !want(&line) {
                continue;
            }
            let Ok(record) = serde_json::from_str::<Record>(&line) else {
                torn = true;
                continue;
            };
            let key = record.key();
            match reduce(record) {
                Some(t) => kept.insert(key, t),
                None => kept.remove(&key),
            };
        }
        Ok((kept, bad))
    }
}

/// An archive of given lines for a test, its file removed when this drops.
#[cfg(test)]
pub(crate) struct Held {
    archive: JobArchive,
    _dir: agent_core::scratch::Scratch,
}

#[cfg(test)]
impl Held {
    pub(crate) fn new(text: impl AsRef<[u8]>) -> Held {
        let dir = agent_core::scratch::Scratch::new("job-archive");
        let file = dir.join("jobs.jsonl");
        std::fs::write(&file, text).unwrap();
        Held {
            archive: file.into(),
            _dir: dir,
        }
    }
}

#[cfg(test)]
impl std::ops::Deref for Held {
    type Target = JobArchive;
    fn deref(&self) -> &JobArchive {
        &self.archive
    }
}

#[cfg(test)]
mod tests {
    use super::{Held, JobArchive};

    fn line(id: u64, complete: bool) -> String {
        format!(
            r#"{{"forge":"github","repo":"o/a","run_id":{id},"attempt":1,"complete":{complete},"jobs":[]}}"#
        )
    }

    #[test]
    fn the_last_line_for_a_key_wins_and_a_torn_last_line_is_skipped() {
        let text = format!(
            "{}\nnot json\n{}\n{{\"forge\":\"gith\n\n",
            line(1, false),
            line(1, true)
        );
        let (got, bad) = Held::new(text)
            .read(|_| true, |r| Some(r.complete))
            .unwrap();
        assert_eq!(bad, 1, "only the line in the middle is counted");
        assert_eq!(got.into_values().collect::<Vec<_>>(), [true]);
    }

    #[test]
    fn a_line_that_is_not_utf8_is_one_bad_line_and_the_rest_still_read() {
        let text = [
            line(1, true).as_bytes(),
            &b"\xff"[..],
            line(2, true).as_bytes(),
        ]
        .join(&b'\n');
        let (got, bad) = Held::new(text).read(|_| true, |r| Some(r.run_id)).unwrap();
        assert_eq!((got.len(), bad), (2, 1));
    }

    #[test]
    fn a_run_its_last_line_keeps_nothing_of_is_not_kept_and_an_unwanted_line_is_not_parsed() {
        let text = [
            line(1, true),
            line(1, false),
            "not json".into(),
            line(2, true),
        ]
        .join("\n");
        let (got, bad) = Held::new(text)
            .read(|l| l.contains("run_id"), |r| r.complete.then_some(r.run_id))
            .unwrap();
        assert_eq!(got.into_values().collect::<Vec<_>>(), [2]);
        assert_eq!(bad, 0);
    }

    #[test]
    fn a_missing_archive_is_an_error_that_names_it() {
        let gone = JobArchive::from("/nonexistent/jobs.jsonl");
        let e = gone.read(|_| true, Some).unwrap_err();
        assert!(e.starts_with("/nonexistent/jobs.jsonl: "), "{e}");
    }
}
