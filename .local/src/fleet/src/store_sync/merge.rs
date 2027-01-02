//! A sync's merge of a remote's master: the local edits it commits first, the merge-tree run, the settles of
//! its conflicts (settle.rs, twins.rs) and the fast-forward to the result.

use std::collections::HashSet;
use std::path::Path;

use fleet_base::signals;

use super::engine::{both, stamp, Run};
use super::{drivers, settle, twins};

/// merge_err for a merge a signal cut short: the next sync tries it again.
const STOPPED: &str = "git was stopped before the merge ended";

/// The refused run in a row that pages.
const REFUSED_PAGE_AT: u32 = 2; // mechanism: one refused run is a race with a local write, two are not (ar-13549)

/// What merge_ref ended in.
#[derive(Debug, PartialEq)]
pub(super) enum Merged {
    Done,
    /// A conflict no rule settles: conflict_files names it.
    Conflict,
    /// Refused or failed: merge_err says why.
    Refused,
}

/// A file's name less a queue stamp prefix (`20261231-204408-`): one item's name in every state dir.
fn item_name(p: &str) -> &str {
    let n = p.rsplit('/').next().unwrap_or(p);
    let b = n.as_bytes();
    let stamped = b.len() > 16
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'-';
    if stamped {
        &n[16..]
    } else {
        n
    }
}

/// The one-file path of the log whose segment `p` is (`a/log.d/<segment>.ext` gives `a/log.ext`), none for any other path.
fn one_file(p: &str) -> Option<String> {
    let (dir, name) = p.rsplit_once('/')?;
    let (log, ext) = (dir.strip_suffix(".d")?, name.rsplit_once('.')?.1);
    Some(format!("{log}.{ext}"))
}

/// The dirty paths to commit before a merge of `changed` (the paths it changes): each one it changes, and an
/// untracked queue file of an item it changes, since a move of that item across state dirs would else lose it. A log
/// moved into its segments (agent-core seglog adopt) is such a move too: its new segments go in with the delete of the
/// one-file path, or an older peer's append to that path conflicts with a bare delete (ar-13264).
fn to_commit(changed: &[String], tracked: &HashSet<String>, dirty: &[String]) -> Vec<String> {
    let changed_set: HashSet<&str> = changed.iter().map(String::as_str).collect();
    let want: HashSet<&str> = changed
        .iter()
        .filter(|p| p.starts_with("queue/"))
        .map(|p| item_name(p))
        .collect();
    dirty
        .iter()
        .filter(|p| {
            changed_set.contains(p.as_str())
                || (p.starts_with("queue/") && want.contains(item_name(p)) && !tracked.contains(*p))
                || (one_file(p).is_some_and(|o| changed_set.contains(o.as_str()))
                    && !tracked.contains(*p))
        })
        .cloned()
        .collect()
}

fn nul_list(s: &str) -> Vec<String> {
    s.split('\0')
        .filter(|p| !p.is_empty())
        .map(String::from)
        .collect()
}

/// Paths as an error names them: the first five, then how many more.
fn named<S: AsRef<str>>(paths: &[S]) -> String {
    const SHOWN: usize = 5; // mechanism: what fits a page and a log line
    let first: Vec<&str> = paths.iter().take(SHOWN).map(AsRef::as_ref).collect();
    match paths.len().saturating_sub(SHOWN) {
        0 => first.join(" "),
        n => format!("{} and {n} more", first.join(" ")),
    }
}

/// The first line of git's error, cut to 200 characters, and the files it lists under it, a tab before each: the
/// line alone ends in "would be overwritten by merge:" and names none (razer-laptop, 2026-12-31 21:07).
fn git_error(out: &str) -> String {
    let mut lines = out
        .lines()
        .skip_while(|l| !(l.starts_with("error") || l.starts_with("fatal")));
    let first: String = lines.next().unwrap_or("").chars().take(200).collect();
    let files: Vec<&str> = lines.map_while(|l| l.strip_prefix('\t')).collect();
    if files.is_empty() {
        first
    } else {
        format!("{first} {}", named(&files))
    }
}

/// Write the conflict marker `pair`, keeping the time of the one it replaces (the conflict's start).
pub(super) fn record_conflict(file: &Path, pair: &str) {
    let body = format!("{pair}\n");
    let at = std::fs::metadata(file).and_then(|m| m.modified());
    let _ = match at {
        Ok(t) => agent_core::files::replace_stamped(file, body.as_bytes(), t),
        Err(_) => agent_core::files::replace(file, body.as_bytes()),
    };
}

impl Run {
    fn paths_to_commit(&self, rf: &str) -> Vec<String> {
        let read = |a: &[&str]| nul_list(&self.out(a).unwrap_or_default());
        let changed = read(&[
            "diff",
            "-z",
            "--no-renames",
            "--name-only",
            &format!("HEAD...{rf}"),
        ]);
        let tracked = read(&["ls-tree", "-r", "-z", "--name-only", "HEAD"])
            .into_iter()
            .collect();
        let mut dirty: Vec<String> =
            read(&["status", "-z", "--porcelain=v1", "-uall", "--no-renames"])
                .iter()
                .filter_map(|e| e.get(3..).map(String::from))
                .collect();
        dirty.sort();
        dirty.dedup();
        to_commit(&changed, &tracked, &dirty)
    }

    /// Merge `rf` into HEAD by merge-tree, settling what the lease, close and twin rules settle, and fast-forward
    /// to the result.
    pub fn merge_ref(&mut self, rf: &str, msg: &str) -> Merged {
        self.merge_err.clear();
        self.conflict_files.clear();
        let mut c = self.g();
        c.args([
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            "HEAD",
            rf,
        ])
        .stderr(std::process::Stdio::null());
        let done = fleet_base::output(&mut c).ok();
        // A git a signal ended has no exit code: read as 1 it was a conflict, and the pair was never tried again.
        let Some((trc, tree)) = done.and_then(|o| {
            let out = String::from_utf8_lossy(&o.stdout).into_owned();
            o.status.code().map(|n| (n, out))
        }) else {
            self.merge_err = STOPPED.into();
            return Merged::Refused;
        };
        let (merged, dropped) = self.merge_settle(rf, trc, &tree, msg);
        if !self.merge_err.is_empty() {
            return Merged::Refused;
        }
        if merged.is_empty() && signals::caught().is_some() {
            self.merge_err = STOPPED.into(); // a settle's git died with the signal, so nothing says it conflicts
            return Merged::Refused;
        }
        if merged.is_empty() {
            let files: Vec<&str> = tree
                .lines()
                .skip(1)
                .take(5)
                .filter(|l| !l.trim().is_empty())
                .collect();
            self.conflict_files = files.iter().map(|f| format!("{f} ")).collect();
            if trc != 1 {
                self.conflict_files = format!("(git merge-tree exit {trc}) ");
            }
            return Merged::Conflict;
        }
        let mut c = self.g();
        c.args([
            "-c",
            "core.hooksPath=/dev/null",
            "merge",
            "-q",
            "--ff-only",
            &merged,
        ]);
        let (ok, out) = both(&mut c);
        if !ok {
            self.merge_err = git_error(&out);
            return Merged::Refused;
        }
        settle::record_kept_closes(&self.ctx, rf, &dropped.join("\n"));
        Merged::Done
    }

    /// The merge commit to fast-forward to (empty for none) and the open copies it dropped: a conflict the lease and
    /// close rules settle, or a clean merge; in the agent store, twins::settle then keeps a later requeue over the
    /// run it ended. merge_err names the cause when a clean merge's commit or a requeue failed.
    fn merge_settle(&mut self, rf: &str, trc: i32, tree: &str, msg: &str) -> (String, Vec<String>) {
        let (mut tree, mut msg) = (tree.to_string(), msg.to_string());
        let mut lease = false;
        if trc == 1 {
            if let Some(lt) = settle::settle_lease(&self.ctx, rf, &tree, drivers::lease_theirs()) {
                lease = lt.len() == 1;
                tree = lt.join("\n");
            }
        }
        let subject = |m: &str| {
            self.out(&["show", "-s", "--format=%s", m])
                .unwrap_or_default()
        };
        let commit =
            |t: &str, m: &str| self.out(&["commit-tree", t, "-p", "HEAD", "-p", rf, "-m", m]);
        let first = tree.lines().next().unwrap_or("").to_string();
        let mut dropped: Vec<String> = Vec::new();
        let (merged, base) = if let Some(m) = (trc == 1 && !lease)
            .then(|| settle::settle_closes(&self.ctx, rf, &tree, &msg))
            .flatten()
        {
            dropped = tree.lines().skip(1).map(String::from).collect();
            msg = subject(&m);
            let base = self
                .out(&["rev-parse", &format!("{m}^{{tree}}")])
                .unwrap_or_default();
            (m, base)
        } else if let Some(m) = lease
            .then(|| commit(&tree, &format!("{msg}, settled by the lease rule")))
            .flatten()
        {
            msg = subject(&m);
            (m, tree.clone())
        } else if let Some(m) = (trc == 0).then(|| commit(&first, &msg)).flatten() {
            (m, first)
        } else {
            if trc == 0 {
                self.merge_err = "git commit-tree of the merged tree failed".into();
            }
            return (String::new(), dropped);
        };
        if base.is_empty() || self.ctx.name != "agent" {
            return (merged, dropped);
        }
        match twins::settle(&self.ctx, rf, &base, &merged, &msg) {
            Ok((m, more)) => {
                dropped.extend(more);
                dropped.retain(|d| !d.is_empty());
                (m, dropped)
            }
            Err(items) => {
                self.merge_err = format!(
                    "a merge could not keep a requeue over the run it ended: {}",
                    named(&items)
                );
                (String::new(), dropped)
            }
        }
    }

    /// Commit the local edits the merge touches, then merge `rf`: None for the conflict already recorded at this
    /// pair (nothing to retry). A refused merge leaves its cause in push_err.
    pub fn commit_and_merge(&mut self, r: &str, rf: &str) -> Option<Merged> {
        let m = self.try_merge(r, rf);
        // sync_one records a clean one, also when there was nothing to merge.
        self.merges.remove(r);
        match m {
            Some(Merged::Refused) => {
                self.push_err = format!("merging {r}: {}", self.merge_err);
                if self.merge_err != STOPPED {
                    self.merges
                        .insert(r.to_string(), Some(self.merge_err.clone()));
                }
            }
            None => self.conflict_files.clear(),
            Some(_) => {}
        }
        m
    }

    fn try_merge(&mut self, r: &str, rf: &str) -> Option<Merged> {
        let files = self.paths_to_commit(rf);
        let host = self.ctx.host.clone();
        let msg = format!(
            "{host} store-sync: local edits before merging {r} {}",
            stamp()
        );
        if !files.is_empty() && !self.commit_paths(&msg, &files) {
            self.merge_err = format!(
                "could not commit the local edits it touches: {}",
                named(&files)
            );
            return Some(Merged::Refused);
        }
        if self.ancestor("HEAD", rf) {
            let mut c = self.g();
            c.args(["merge", "-q", "--ff-only", rf]);
            let (ok, out) = both(&mut c);
            if !ok {
                self.merge_err = git_error(&out);
                return Some(Merged::Refused);
            }
            return Some(Merged::Done);
        }
        let seen = std::fs::read_to_string(self.sync_file("conflict")).unwrap_or_default();
        if seen.trim_end_matches('\n') == format!("{} {rf}", self.rev("HEAD")) {
            return None;
        }
        Some(self.merge_ref(rf, &format!("{host} store-sync: merge {r} {}", stamp())))
    }

    /// Count the runs in a row a remote's merge was refused, in `merge-refused-<remote>`, and page once at the second:
    /// one run can lose to a write under it and the next merges, two in a row mean it waits on someone. A run a signal
    /// cut short counts for nothing. A conflict pages by itself, on the first (sync_one).
    pub(super) fn track_refused(&self) {
        for (r, err) in &self.merges {
            let mark = self.sync_file(&format!("merge-refused-{r}"));
            let Some(err) = err else {
                // lossy: there is no mark after a clean run.
                let _ = std::fs::remove_file(&mark);
                continue;
            };
            if signals::caught().is_some() {
                continue;
            }
            // lossy: an unread mark counts from one again, which pages a run later.
            let n = std::fs::read_to_string(&mark)
                .ok()
                .and_then(|t| t.trim().parse::<u32>().ok())
                .unwrap_or(0)
                .saturating_add(1);
            if let Err(e) = agent_core::files::replace(&mark, format!("{n}\n").as_bytes()) {
                self.log(&format!("WARN: could not count a refused merge ({e})"));
            }
            if n == REFUSED_PAGE_AT {
                let (name, h, s) = (&self.ctx.name, &self.ctx.host, self.store());
                let log = self.sync_file("sync.log");
                self.notify("high", &format!("The {name} store on {h} could not merge {r} in {n} syncs in a row and stopped syncing with {r}: {err}. Local commits are kept. Fix it in {s}; see {}", log.display()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_item_name_drops_its_stamp_and_dir() {
        assert_eq!(
            item_name("queue/done/2026-12-31/20261231-204408-ar-1.md"),
            "ar-1.md"
        );
        assert_eq!(item_name("queue/queued/ar-1.md"), "ar-1.md");
        assert_eq!(item_name("20261231-2044-x.md"), "20261231-2044-x.md");
    }

    #[test]
    fn a_dirty_path_commits_when_the_merge_changes_it_or_its_untracked_item() {
        let changed = vec!["queue/done/d/ar-1.md".to_string(), "asks/a.md".to_string()];
        let tracked: HashSet<String> = ["queue/running/ar-2.md".to_string()].into();
        let dirty: Vec<String> = [
            "asks/a.md",
            "queue/running/20261231-000000-ar-1.md",
            "queue/running/ar-2.md",
            "notes.md",
        ]
        .map(String::from)
        .into();
        assert_eq!(
            to_commit(&changed, &tracked, &dirty),
            ["asks/a.md", "queue/running/20261231-000000-ar-1.md"]
        );
    }

    #[test]
    fn a_new_segment_commits_when_the_merge_changes_the_log_it_came_from() {
        let changed = vec!["sessions/log.jsonl".to_string()];
        let tracked: HashSet<String> = ["sessions/log.d/h-1.jsonl".to_string()].into();
        let dirty: Vec<String> = [
            "sessions/log.d/h-1.jsonl",
            "sessions/log.d/h-2.jsonl",
            "sessions/log.d/h-2.txt",
            "sessions/log.jsonl",
            "sessions/other.d/h-2.jsonl",
        ]
        .map(String::from)
        .into();
        assert_eq!(
            to_commit(&changed, &tracked, &dirty),
            ["sessions/log.d/h-2.jsonl", "sessions/log.jsonl"]
        );
    }

    #[test]
    fn a_git_error_is_its_first_error_or_fatal_line() {
        assert_eq!(git_error("hint: x\nerror: y\nfatal: z"), "error: y");
        assert_eq!(git_error("nothing"), "");
    }

    #[test]
    fn a_git_error_names_the_files_it_lists() {
        let e = "error: Your local changes to the following files would be overwritten by merge:";
        assert_eq!(
            git_error(&format!(
                "{e}\n\tqueue/a.md\n\tasks/b.md\nPlease commit them.\nAborting"
            )),
            format!("{e} queue/a.md asks/b.md")
        );
        assert_eq!(
            named(&["1", "2", "3", "4", "5", "6", "7"]),
            "1 2 3 4 5 and 2 more"
        );
    }
}
