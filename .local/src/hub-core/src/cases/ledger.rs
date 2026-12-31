//! The ledger on disk: a repo's row files and marks, written whole, read back, and pruned.

use super::*;
use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::junit::PickRun;

/// Where a repo's rows are kept under the ledger `root`.
pub fn repo_dir(root: &Path, repo: &str) -> PathBuf {
    root.join(repo.replace('/', "_"))
}

pub(super) fn stem(run: &PickRun) -> String {
    format!("{}-{}", run.id, run.attempt)
}

const MARKS: [&str; 4] = ["tsv.gz", "infra", "refused", NONE_EXT];

/// Whether `run` has been read: it has rows or one of the three marks.
pub fn done(root: &Path, run: &PickRun) -> bool {
    let d = repo_dir(root, &run.repo);
    MARKS.iter().any(|m| {
        let p = d.join(format!("{}.{m}", stem(run)));
        if *m != NONE_EXT {
            return p.exists();
        }
        // a mark from before the globs were in it stands
        std::fs::read_to_string(&p).is_ok_and(|t| t.trim() == none_why(run) || !t.contains(NONE_OF))
    })
}

pub(super) const NONE_EXT: &str = "none";
const NONE_OF: &str = "no results artifact of ";

/// What a none mark says: the globs asked for, so a run is read again once its repo's
/// `testArtifacts` is corrected.
pub(super) fn none_why(run: &PickRun) -> String {
    format!("{NONE_OF}{}", run.globs().join(" or "))
}

/// The ledger's row files of a repo, oldest name first.
pub fn files(root: &Path, repo: &str) -> Vec<PathBuf> {
    with_ext(root, repo, &["gz"])
}

/// The marks of a repo's runs that left no rows, oldest name first.
pub fn lost(root: &Path, repo: &str) -> Vec<PathBuf> {
    with_ext(root, repo, &MARKS[1..])
}

fn with_ext(root: &Path, repo: &str, exts: &[&str]) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(repo_dir(root, repo))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| exts.contains(&e))
        })
        .collect();
    v.sort();
    v
}

/// The rows of one ledger file.
pub fn read_file(path: &Path) -> Result<Vec<Row>, String> {
    let out = fleet_base::output(Command::new("gzip").arg("-dc").arg(path))
        .map_err(|e| format!("gzip: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "{}: {}",
            path.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(Row::from_line)
        .collect())
}

/// Writes `text` gzipped to `path` whole or not at all, through [`agent_core::files::replace`].
/// The input is fed from its own thread, so gzip never blocks on a full stdout pipe while this writes.
fn gzip_to(path: &Path, text: &str) -> Result<(), String> {
    let mut child = fleet_base::spawn(
        Command::new("gzip")
            .arg("-c")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped()),
    )
    .map_err(|e| format!("gzip: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("gzip: no stdin")?;
    let (wrote, out) = std::thread::scope(|s| {
        let feed = s.spawn(move || stdin.write_all(text.as_bytes()));
        let out = child.wait_with_output();
        (feed.join(), out)
    });
    let out = out.map_err(|e| format!("gzip: {e}"))?;
    if !out.status.success() || !matches!(wrote, Ok(Ok(()))) {
        return Err(format!("gzip of {} failed", path.display()));
    }
    agent_core::files::replace(path, out.stdout).map_err(|e| format!("{}: {e}", path.display()))
}

pub(super) fn write_rows(root: &Path, run: &PickRun, rows: &[Row]) -> Result<(), String> {
    let d = repo_dir(root, &run.repo);
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let mut text = format!("#{}\n", COLUMNS.join("\t"));
    for r in rows {
        text.push_str(&r.to_line());
        text.push('\n');
    }
    gzip_to(&d.join(format!("{}.tsv.gz", stem(run))), &text)
}

/// A rerun's download holds the artifacts of the attempts before it that it did not replace, so
/// its rows would count those executions twice. A row the run's earlier attempts already hold
/// (the same case, shard, run folder and time, which a rerun never reproduces) is dropped.
pub(super) fn without_earlier_attempts(root: &Path, run: &PickRun, rows: Vec<Row>) -> Vec<Row> {
    let key = |r: &Row| {
        Row {
            attempt: 0,
            started: 0,
            ..r.clone()
        }
        .to_line()
    };
    let own = format!("{}-{}.tsv.gz", run.id, run.attempt);
    let prefix = format!("{}-", run.id);
    let seen: HashSet<String> = files(root, &run.repo)
        .iter()
        .filter(|f| {
            f.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n != own)
        })
        .filter_map(|f| read_file(f).ok())
        .flatten()
        .map(|r| key(&r))
        .collect();
    if seen.is_empty() {
        return rows;
    }
    rows.into_iter()
        .filter(|r| !seen.contains(&key(r)))
        .collect()
}

pub(super) fn write_mark(root: &Path, run: &PickRun, mark: &str, why: &str) -> Result<(), String> {
    let d = repo_dir(root, &run.repo);
    std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    let p = d.join(format!("{}.{mark}", stem(run)));
    agent_core::files::replace(&p, format!("{}\n", cell(why)))
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// Drops the ledger's files (rows and marks) written more than `KEEP_DAYS` ago.
pub fn prune(root: &Path, now: i64) -> usize {
    let cutoff = std::time::UNIX_EPOCH
        + std::time::Duration::from_secs((now - KEEP_DAYS * 86400).max(0) as u64);
    let mut n = 0;
    for repo in std::fs::read_dir(root).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(repo.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            let old = f
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|t| t < cutoff);
            if old && std::fs::remove_file(f.path()).is_ok() {
                n += 1;
            }
        }
    }
    n
}

/// The ledger's place: `$HUB_CASES_DIR`, else `<state>/ci/cases`.
pub fn root() -> PathBuf {
    agent_core::paths::env_path("HUB_CASES_DIR")
        .unwrap_or_else(|| agent_core::paths::state_home().join("ci/cases"))
}
