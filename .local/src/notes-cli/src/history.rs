//! `notes log --history <id>`: one row's stage changes read from git alone, every machine's and
//! all of them, where the chain event log (`notes log --id`) keeps this machine's week. Two
//! autocommit logs hold the facts: the vault's (store-sync commits every sheet edit) has the row's
//! own line, and the agent store's (`~/.agent`) has the queue item files that worked it, each
//! move between `queue/<state>/` dirs one commit. A change is stamped with the commit that saw
//! it, so it reads up to one sync late.

use crate::config::Profile;
use crate::md;
use anyhow::Result;
use std::path::{Path, PathBuf};

/// One stage change: when the autocommit saw it, which log (`board`, the row's line; `queue`,
/// an item's file), the row id or item slug, the stage after it, and the commit's host and sha.
#[derive(Debug, PartialEq, serde::Serialize)]
pub struct Change {
    pub at: String,
    pub source: &'static str,
    pub name: String,
    pub stage: String,
    pub host: String,
    pub commit: String,
}

/// `notes log --history`: the row's line on its sheet (when `id` is a row id) and every queue
/// item that worked it, or the item `id` names, oldest first. Exit 1 when git holds none.
pub fn run(p: &Profile, id: &str, json: bool) -> Result<i32> {
    let id = id.trim();
    let mut changes = Vec::new();
    if md::is_row_id(id) {
        let scope = p
            .projects
            .as_deref()
            .and_then(Path::parent)
            .unwrap_or(&p.vault);
        changes.extend(board_changes(&p.vault, scope, id));
    }
    changes.extend(queue_changes(&agent_core::store::root(), id));
    sort(&mut changes);
    if changes.is_empty() {
        eprintln!("no autocommit in the vault or the agent store shows '{id}'");
        return Ok(1);
    }
    for c in &changes {
        if json {
            println!("{}", serde_json::to_string(c)?);
        } else {
            println!(
                "{}\t{}\t{}\t{}\t{}\t{}",
                c.at, c.source, c.name, c.stage, c.host, c.commit
            );
        }
    }
    Ok(0)
}

/// A row line's stage, in the flow registry's words: `[ ]` backlog, `[/]` queued (promoted, no
/// session yet) or running (its `run:` stamp), `[x]` done, or dropped when closed undelivered.
fn row_stage(line: &str) -> &'static str {
    if md::is_dropped(line) {
        "dropped"
    } else if md::is_checked(line) {
        "done"
    } else if md::is_in_progress(line) {
        if md::marker_token(line, "run:").is_some() {
            "running"
        } else {
            "queued"
        }
    } else {
        "backlog"
    }
}

/// The row's stage changes from the vault's history. The search is held to the project dir the
/// row sits in now (under `scope`, `<lane>/<project>`) and to the day before it was filed, since
/// a pickaxe over every sheet of every year is slow; a row moved from another project shows from
/// its move on. A commit whose diff drops the line and adds none took it off the sheets: `gone`.
pub(crate) fn board_changes(vault: &Path, scope: &Path, id: &str) -> Vec<Change> {
    let marker = format!(" id:{id}( |-->)");
    let scope_rel = scope.strip_prefix(vault).unwrap_or(scope);
    let found = git(
        vault,
        &["grep", "-l", "--untracked", "-E", &marker, "--"],
        &[scope_rel.to_path_buf()],
    );
    let hit = found.as_deref().and_then(|o| o.lines().next());
    let project = hit
        .and_then(|h| {
            let rel = Path::new(h).strip_prefix(scope_rel).ok()?;
            let mut c = rel.components();
            let dir = PathBuf::from(c.next()?.as_os_str()).join(c.next()?.as_os_str());
            c.next().map(|_| scope_rel.join(dir))
        })
        .unwrap_or_else(|| scope_rel.to_path_buf());
    let filed = hit
        .and_then(|h| std::fs::read_to_string(vault.join(h)).ok())
        .and_then(|s| {
            s.lines()
                .find(|l| md::row_id(l).as_deref() == Some(id))
                .and_then(|l| md::marker_token(l, "filed:").map(str::to_string))
        })
        .and_then(|d| chrono::NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
        .and_then(|d| d.pred_opt());
    let pickaxe = format!("-G{marker}");
    let since = filed.map(|d| format!("--since={d}"));
    let mut args = vec![
        "log",
        "--no-merges",
        "-p",
        "--unified=0",
        "--format=%x1e%h%x1f%aI%x1f%s",
        &pickaxe,
    ];
    args.extend(since.as_deref());
    args.push("--");
    let Some(out) = git(vault, &args, &[project]) else {
        return vec![];
    };
    let mut changes = Vec::new();
    for commit in out.split('\x1e').filter(|c| !c.trim().is_empty()) {
        let (head, diff) = commit.split_once('\n').unwrap_or((commit, ""));
        let Some((sha, at, host)) = head_fields(head) else {
            continue;
        };
        let ours = |l: &&str| md::row_id(l).as_deref() == Some(id);
        let added = diff
            .lines()
            .filter(|l| !l.starts_with("+++"))
            .filter_map(|l| l.strip_prefix('+'))
            .rfind(ours);
        let removed = diff
            .lines()
            .filter(|l| !l.starts_with("---"))
            .filter_map(|l| l.strip_prefix('-'))
            .any(|l| ours(&l));
        let stage = match added {
            Some(line) => row_stage(line),
            None if removed => "gone",
            None => continue,
        };
        changes.push(change(at, "board", id, stage, host, sha));
    }
    changes
}

/// The queue item files' stage changes from the agent store's history: the item `id` names (its
/// slug) and every item that works or takes row `id` (`row:`, `from: board:`, `takes:`, as its
/// file stands now).
/// A file added under `queue/<state>/` is that state; one under `queue/done/<day>/` is done with
/// the `status:` it closed with (`done:ok`); a file deleted with no twin added is `gone`.
pub(crate) fn queue_changes(store: &Path, id: &str) -> Vec<Change> {
    let id_re = regex_escape(id);
    let from = format!("^from: board:[^:]+:{id_re}$");
    let row = format!("^row: [^:]+:{id_re}$");
    let takes = format!("^takes: (.*[ ,])?{id_re}([ ,].*)?$");
    let mut slugs = vec![id.to_string()];
    if let Some(out) = git(
        store,
        &[
            "grep",
            "-l",
            "--untracked",
            "-E",
            "-e",
            &from,
            "-e",
            &row,
            "-e",
            &takes,
            "--",
        ],
        &[PathBuf::from("queue")],
    ) {
        slugs.extend(
            out.lines()
                .filter_map(|l| item_of(l).map(|(_, s)| s.to_string())),
        );
    }
    slugs.sort();
    slugs.dedup();
    let specs: Vec<PathBuf> = slugs
        .iter()
        .map(|s| PathBuf::from(format!(":(glob)queue/**/*-{s}.md")))
        .collect();
    let args = [
        "log",
        "--no-merges",
        "--no-renames",
        "--name-status",
        "--format=%x1e%h%x1f%aI%x1f%s",
        "--",
    ];
    let Some(out) = git(store, &args, &specs) else {
        return vec![];
    };
    let mut changes = Vec::new();
    for commit in out.split('\x1e').filter(|c| !c.trim().is_empty()) {
        let (head, files) = commit.split_once('\n').unwrap_or((commit, ""));
        let Some((sha, at, host)) = head_fields(head) else {
            continue;
        };
        let entries: Vec<(&str, &str, &str, &str)> = files
            .lines()
            .filter_map(|l| {
                let (status, path) = l.split_once('\t')?;
                let (stem, slug) = item_of(path)?;
                slugs
                    .iter()
                    .any(|s| s == slug)
                    .then_some((status, path, stem, slug))
            })
            .collect();
        for &(status, path, stem, slug) in &entries {
            let stage = match status {
                "A" => match queue_state(path) {
                    Some("done") => {
                        let status = git(store, &["show", &format!("{sha}:{path}")], &[])
                            .and_then(|f| {
                                f.lines()
                                    .find_map(|l| l.strip_prefix("status:"))
                                    .map(|s| s.trim().to_string())
                            })
                            .filter(|s| !s.is_empty());
                        match status {
                            Some(s) => format!("done:{s}"),
                            None => "done".to_string(),
                        }
                    }
                    Some(s) => s.to_string(),
                    None => continue,
                },
                "D" if !entries
                    .iter()
                    .any(|&(st, _, sm, _)| st == "A" && sm == stem) =>
                {
                    "gone".to_string()
                }
                _ => continue,
            };
            changes.push(change(at, "queue", slug, &stage, host, sha));
        }
    }
    changes
}

/// `<stamp>-<slug>` and `<slug>` of an item file path, `queue/<state>/[<day>/]YYYYMMDD-HHMMSS-<slug>.md`.
fn item_of(path: &str) -> Option<(&str, &str)> {
    let stem = Path::new(path).file_name()?.to_str()?.strip_suffix(".md")?;
    let b = stem.as_bytes();
    let stamped = b.len() > 16
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'-';
    stamped.then(|| (stem, &stem[16..]))
}

/// The state dir an item path sits in: `queue/<state>/...`, and `done` for `queue/done/<day>/`.
fn queue_state(path: &str) -> Option<&str> {
    path.strip_prefix("queue/")?.split('/').next()
}

/// sha, author time and host from a `%h%x1f%aI%x1f%s` line; the host is a store-sync subject's
/// first word (`<host> store-sync ...`), else `-`.
fn head_fields(head: &str) -> Option<(&str, &str, &str)> {
    let mut f = head.trim().splitn(3, '\x1f');
    let (sha, at, subject) = (f.next()?, f.next()?, f.next().unwrap_or(""));
    let host = match subject.split_once(' ') {
        Some((h, rest)) if rest.starts_with("store-sync") => h,
        _ => "-",
    };
    Some((sha, at, host))
}

fn change(
    at: &str,
    source: &'static str,
    name: &str,
    stage: &str,
    host: &str,
    sha: &str,
) -> Change {
    Change {
        at: at.to_string(),
        source,
        name: name.to_string(),
        stage: stage.to_string(),
        host: host.to_string(),
        commit: sha.to_string(),
    }
}

/// Oldest first (one commit's by source and name), and of each name's run of one stage only its first sighting: two hosts can
/// commit the same move, and a sheet edit that keeps the checkbox is no stage change.
fn sort(changes: &mut Vec<Change>) {
    changes.sort_by(|a, b| {
        let at = |c: &Change| chrono::DateTime::parse_from_rfc3339(&c.at).ok();
        (at(a), a.source, &a.name).cmp(&(at(b), b.source, &b.name))
    });
    let mut last: std::collections::HashMap<(&'static str, String), String> = Default::default();
    changes.retain(|c| {
        let key = (c.source, c.name.clone());
        let same = last.get(&key) == Some(&c.stage);
        last.insert(key, c.stage.clone());
        !same
    });
}

/// `id` with ERE metacharacters escaped, for a slug in a `git grep -E` pattern.
fn regex_escape(id: &str) -> String {
    id.chars()
        .flat_map(|c| {
            let meta = ".[]{}()\\*+?^$|".contains(c);
            meta.then_some('\\').into_iter().chain([c])
        })
        .collect()
}

/// `git -C <repo> <args> <paths>`, its stdout when it exits 0.
fn git(repo: &Path, args: &[&str], paths: &[PathBuf]) -> Option<String> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .args(paths)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests;
