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

/// The row's stage changes from the vault's history. A commit whose diff drops the line and adds
/// none took it off the sheets: `gone`.
pub(crate) fn board_changes(vault: &Path, scope: &Path, id: &str) -> Vec<Change> {
    let marker = format!(" id:{id}( |-->)");
    let (project, since) = row_home(vault, scope, id, &marker);
    let pickaxe = format!("-G{marker}");
    let since = since.map(|d| format!("--since={d}"));
    let mut args = vec!["-p", "--unified=0", &pickaxe];
    args.extend(since.as_deref());
    let mut changes = Vec::new();
    for (sha, at, host, diff) in commits(vault, &args, &[project]) {
        if let Some(stage) = diff_stage(&diff, id) {
            changes.push(change(&at, "board", id, stage, &host, &sha));
        }
    }
    changes
}

/// Where the pickaxe looks: the project dir the row sits in now (`<lane>/<project>` under
/// `scope`), and from the day before its `filed:` day, since a pickaxe over every sheet of every
/// year is slow. A row moved from another project shows from its move on; a row on no sheet now
/// is searched for under all of `scope`, all time.
fn row_home(
    vault: &Path,
    scope: &Path,
    id: &str,
    marker: &str,
) -> (PathBuf, Option<chrono::NaiveDate>) {
    let scope = scope.strip_prefix(vault).unwrap_or(scope);
    let grep = ["grep", "-l", "--untracked", "-E", marker, "--"];
    let found = git(vault, &grep, &[scope.to_path_buf()]);
    let Some(hit) = found.as_deref().and_then(|o| o.lines().next()) else {
        return (scope.to_path_buf(), None);
    };
    let project = Path::new(hit)
        .strip_prefix(scope)
        .ok()
        .and_then(|rel| {
            let mut c = rel.components();
            let dir = PathBuf::from(c.next()?.as_os_str()).join(c.next()?.as_os_str());
            c.next().map(|_| scope.join(dir))
        })
        .unwrap_or_else(|| scope.to_path_buf());
    let since = std::fs::read_to_string(vault.join(hit))
        .ok()
        .and_then(|s| {
            let line = s.lines().find(|l| md::row_id(l).as_deref() == Some(id))?;
            chrono::NaiveDate::parse_from_str(md::marker_token(line, "filed:")?, "%Y-%m-%d").ok()
        })
        .and_then(|d| d.pred_opt());
    (project, since)
}

/// The row's stage after one commit's diff: its last added line's, `gone` when the diff only
/// removes it, `None` when the diff does neither (another row's marker matched).
fn diff_stage(diff: &str, id: &str) -> Option<&'static str> {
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
    match added {
        Some(line) => Some(row_stage(line)),
        None => removed.then_some("gone"),
    }
}

/// The queue item files' stage changes from the agent store's history: each of [`item_slugs`].
/// A file added under `queue/<state>/` is that state; one under `queue/done/<day>/` is done with
/// the `status:` it closed with (`done:ok`); a file deleted with no twin added is `gone`.
pub(crate) fn queue_changes(store: &Path, id: &str) -> Vec<Change> {
    let slugs = item_slugs(store, id);
    let specs: Vec<PathBuf> = slugs
        .iter()
        .map(|s| PathBuf::from(format!(":(glob)queue/**/*-{s}.md")))
        .collect();
    let mut changes = Vec::new();
    for (sha, at, host, files) in commits(store, &["--no-renames", "--name-status"], &specs) {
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
            let moved = |&(st, _, sm, _): &(&str, &str, &str, &str)| st == "A" && sm == stem;
            let stage = match (status, queue_state(path)) {
                ("A", Some("done")) => done_stage(store, &sha, path),
                ("A", Some(state)) => state.to_string(),
                ("D", _) if !entries.iter().any(moved) => "gone".to_string(),
                _ => continue,
            };
            changes.push(change(&at, "queue", slug, &stage, &host, &sha));
        }
    }
    changes
}

/// The item `id` names (its slug) and every item that works or takes row `id` (`row:`,
/// `from: board:`, `takes:`), as its file stands now.
fn item_slugs(store: &Path, id: &str) -> Vec<String> {
    let id_re = regex_escape(id);
    let from = format!("^from: board:[^:]+:{id_re}$");
    let row = format!("^row: [^:]+:{id_re}$");
    let takes = format!("^takes: (.*[ ,])?{id_re}([ ,].*)?$");
    let grep = [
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
    ];
    let found = git(store, &grep, &[PathBuf::from("queue")]).unwrap_or_default();
    let mut slugs: Vec<String> = found
        .lines()
        .filter_map(|l| item_of(l).map(|(_, s)| s.to_string()))
        .chain([id.to_string()])
        .collect();
    slugs.sort();
    slugs.dedup();
    slugs
}

/// `done:<status>` from the item file as commit `sha` added it, `done` when it names none.
fn done_stage(store: &Path, sha: &str, path: &str) -> String {
    git(store, &["show", &format!("{sha}:{path}")], &[])
        .and_then(|f| {
            f.lines()
                .find_map(|l| l.strip_prefix("status:"))
                .map(|s| s.trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .map_or_else(|| "done".to_string(), |s| format!("done:{s}"))
}

/// `git log --no-merges <args> -- <paths>` in `repo`, one `(sha, author time, host, body)` per
/// commit, the body being what `args` asks for (a diff, a name-status list).
fn commits(repo: &Path, args: &[&str], paths: &[PathBuf]) -> Vec<(String, String, String, String)> {
    let mut all = vec!["log", "--no-merges", "--format=%x1e%h%x1f%aI%x1f%s"];
    all.extend(args);
    all.push("--");
    let out = git(repo, &all, paths).unwrap_or_default();
    out.split('\x1e')
        .filter_map(|c| {
            let (head, body) = c.split_once('\n').unwrap_or((c, ""));
            let (sha, at, host) = head_fields(head)?;
            Some((sha.into(), at.into(), host.into(), body.into()))
        })
        .collect()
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
pub(crate) fn git(repo: &Path, args: &[&str], paths: &[PathBuf]) -> Option<String> {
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
