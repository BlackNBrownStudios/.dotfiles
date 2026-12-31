//! `store-sync join`: make this agent-store clone a peer of the shared store, once per machine. A clone that only
//! trails origin fast-forwards in place; any other is replaced by a fresh clone, the old one kept aside, and the
//! old store's own writes merged in less what origin had deleted.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::engine::{die, last_line, Run, R};
use super::merge::Merged;

const CARRY_REF: &str = "refs/store-sync/carry";
/// A git add over a live store races its writers; this many tries.
const ADD_TRIES: u32 = 3; // mechanism: a retry bound on a racing writer, not an operator choice

#[allow(
    clippy::disallowed_methods,
    reason = "join moves whole store directories, which files::replace cannot"
)]
fn rename(from: &Path, to: &Path) -> bool {
    std::fs::rename(from, to).is_ok()
}

/// The rows each `.jsonl` file lost in a `log -p -U0` diff: path -> the removed lines.
fn removed_rows(diff: &str, files: &HashSet<&str>) -> HashMap<String, HashSet<String>> {
    let mut rm: HashMap<String, HashSet<String>> = HashMap::new();
    let (mut cur, mut f) = (String::new(), None::<String>);
    for l in diff.lines() {
        if let Some(p) = l.strip_prefix("--- a/") {
            cur = p.trim_end_matches('\t').to_string();
        } else if l.starts_with("--- /dev/null") {
            cur.clear();
        } else if let Some(rest) = l.strip_prefix("+++ ") {
            if let Some(p) = rest.strip_prefix("b/").filter(|_| cur.is_empty()) {
                cur = p.trim_end_matches('\t').to_string();
            }
            f = files.contains(cur.as_str()).then(|| cur.clone());
        } else if let (Some(row), Some(f)) = (l.strip_prefix('-'), &f) {
            rm.entry(f.clone()).or_default().insert(row.to_string());
        }
    }
    rm
}

/// `old` less each row in `rm` that `kept` (origin's copy) does not hold, and how many went.
fn without_rows(old: &str, kept: &str, rm: &HashSet<String>) -> (String, usize) {
    let keep: HashSet<&str> = kept.lines().filter(|l| rm.contains(*l)).collect();
    let mut n = 0;
    let mut out = String::new();
    for l in old.lines() {
        if !l.is_empty() && rm.contains(l) && !keep.contains(l) {
            n += 1;
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    (out, n)
}

/// `git diff-index -z --raw` output as (path, new mode, new blob), one per entry.
fn raw_entries(raw: &str) -> Vec<(&str, &str, &str)> {
    let f: Vec<&str> = raw.split('\0').collect();
    f.chunks(2)
        .filter_map(|c| {
            let m: Vec<&str> = c.first()?.split_whitespace().collect();
            Some((*c.get(1)?, *m.get(1)?, *m.get(3)?))
        })
        .filter(|(p, _, _)| !p.is_empty())
        .collect()
}

impl Run {
    pub fn cmd_join(&mut self, args: &[String]) -> R<i32> {
        if let Some(a) = args.first() {
            return Err(die(&format!("unknown argument {a} (try --help)")));
        }
        if !self.needs_join {
            let n = &self.ctx.name;
            return Err(die(&format!(
                "the {n} store has no join: its clone already syncs as a peer"
            )));
        }
        let url = self.join_url()?;
        let stamp = fleet_base::clock::local_stamp(fleet_base::clock::now()).replace('-', "");
        let store = self.store();
        if self.ctx.store.join(".git").is_dir() && self.join_in_place(&url)? {
            return Ok(0);
        }
        let new = PathBuf::from(format!("{store}.peer-new-{stamp}"));
        self.clone_into(&url, &new)?;
        let mut moved = None;
        if self.ctx.store.exists() {
            let aside = PathBuf::from(format!("{store}.pre-peer-{stamp}"));
            if !rename(&self.ctx.store, &aside) {
                return Err(die(&format!("could not move {store} aside")));
            }
            moved = Some(aside);
        }
        if !rename(&new, &self.ctx.store) {
            return Err(die(&format!("could not move the clone into {store}")));
        }
        self.apply_remotes();
        self.apply_merge_drivers()?;
        self.apply_local_excludes();
        self.mark_peer("by a fresh clone");
        if let Some(m) = &moved {
            self.carry_old(m);
        }
        let kept = moved
            .map(|m| format!("; the old store is kept at {}", m.display()))
            .unwrap_or_default();
        self.log(&format!(
            "JOIN: {store} is a fresh peer clone at {}{kept}",
            self.short_head()
        ));
        Ok(0)
    }

    /// Origin's URL: the conf's, else the clone's own remote.
    fn join_url(&mut self) -> R<String> {
        self.load_conf();
        let url = match self.primary.is_empty() {
            false => self.primary.clone(),
            true => self
                .out(&["remote", "get-url", "origin"])
                .unwrap_or_default(),
        };
        if url.is_empty() {
            let conf = self
                .conf
                .as_deref()
                .map(|c| c.display().to_string())
                .unwrap_or_default();
            return Err(die(&format!("no origin: set STORE_PRIMARY_URL in {conf}")));
        }
        Ok(url)
    }

    /// Clone origin's master into `new`, with the store's no-lease marker carried over.
    fn clone_into(&self, url: &str, new: &Path) -> R {
        let mut c = super::remote::net("origin", &self.key, true);
        c.args(["clone", "-q", "--single-branch", "-b", "master", url])
            .arg(new);
        let (_, out) = super::engine::both(&mut c);
        if !new.join(".git").is_dir() {
            let _ = std::fs::remove_dir_all(new);
            let why = last_line(&out);
            let why = if why.is_empty() {
                String::new()
            } else {
                format!(": {why}")
            };
            return Err(die(&format!("clone of {url} failed{why}")));
        }
        let no_lease = self.ctx.store.join(".sync/no-lease");
        if no_lease.is_file() {
            let carried = std::fs::create_dir_all(new.join(".sync"))
                .and_then(|_| std::fs::copy(&no_lease, new.join(".sync/no-lease")));
            if carried.is_err() {
                let _ = std::fs::remove_dir_all(new);
                let store = self.store();
                return Err(die(&format!("could not carry {store}/.sync/no-lease into the new clone; {store} is unchanged")));
            }
        }
        Ok(())
    }

    /// A clean clone origin's master contains fast-forwards to it and joins in place: true when it did.
    fn join_in_place(&mut self, url: &str) -> R<bool> {
        self.apply_remotes();
        let spec = "+refs/heads/master:refs/remotes/origin/master";
        if !self.net("origin", &["fetch", "-q", "origin", spec]).0 {
            return Err(die(&format!(
                "origin ({url}) is unreachable; join needs it"
            )));
        }
        let clean = self
            .out(&["status", "--porcelain"])
            .is_some_and(|s| s.is_empty());
        if !self.ancestor("HEAD", "refs/remotes/origin/master") || !clean {
            return Ok(false);
        }
        if !self.ok(&["merge", "-q", "--ff-only", "refs/remotes/origin/master"]) {
            return Err(die(&format!(
                "the fast-forward to origin failed in {}",
                self.store()
            )));
        }
        self.mark_peer("in place");
        self.log(&format!(
            "JOIN: {} is a peer clone in place at {}",
            self.store(),
            self.short_head()
        ));
        Ok(true)
    }

    fn mark_peer(&self, how: &str) {
        let _ = std::fs::create_dir_all(&self.ctx.sync_dir);
        let at = fleet_base::clock::local_is(fleet_base::clock::now());
        let _ = std::fs::write(self.peer_file(), format!("joined {at} {how}\n"));
    }

    /// Merge the replaced store's own writes, less the paths and rows origin deleted, which stay in `old`.
    fn carry_old(&mut self, old: &Path) {
        if !old.join(".git").is_dir() {
            return;
        }
        let o = old.display();
        let tip = self.rev("HEAD");
        let (c, paths, rows) = match self.carry_commit(old, &tip) {
            Ok(v) => v,
            Err(why) => return self.log(&format!("JOIN: {why}; its writes stay in {o}")),
        };
        if self.ancestor(&c, &tip) {
            return self.log("JOIN: the old store held no writes the new clone lacks");
        }
        let msg = format!(
            "{} store-sync join: the old store's writes from {o}",
            self.ctx.host
        );
        let line = match self.merge_ref(&c, &msg) {
            Merged::Done => format!("merged the old store's writes; left out {paths} path(s) and {rows} row(s) origin had deleted, which stay in {o}"),
            Merged::Conflict => {
                let f = if self.conflict_files.is_empty() { "some files" } else { &self.conflict_files };
                format!("the old store's writes conflict with the new clone in {f}; they stay in {o}")
            }
            Merged::Refused => {
                let e = if self.merge_err.is_empty() { "git" } else { &self.merge_err };
                format!("the merge of the old store's writes was refused ({e}); they stay in {o}")
            }
        };
        self.log(&format!("JOIN: {line}"));
    }

    /// A git in the store on the index `idx`.
    fn gi(&self, idx: &Path) -> Command {
        let mut c = self.g();
        c.env("GIT_INDEX_FILE", idx);
        c
    }

    fn gi_ok(&self, idx: &Path, args: &[&str]) -> bool {
        let mut c = self.gi(idx);
        c.args(args).stdout(Stdio::null()).stderr(Stdio::null());
        fleet_base::status(&mut c).is_ok_and(|s| s.success())
    }

    fn gi_out(&self, idx: &Path, args: &[&str]) -> Option<String> {
        let mut c = self.gi(idx);
        c.args(args);
        fleet_base::stdout_of(&mut c)
    }

    /// A git on `idx` fed `input` on stdin: its stdout when it exits 0.
    fn gi_feed(&self, idx: Option<&Path>, args: &[&str], input: &[u8]) -> Option<String> {
        let mut c = match idx {
            Some(i) => self.gi(i),
            None => self.g(),
        };
        c.args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut ch = fleet_base::spawn(&mut c).ok()?;
        let fed = ch.stdin.take().map(|mut i| i.write_all(input));
        let out = ch.wait_with_output().ok()?;
        (fed.is_some_and(|r| r.is_ok()) && out.status.success()).then(|| {
            String::from_utf8_lossy(&out.stdout)
                .trim_end_matches('\n')
                .to_string()
        })
    }

    /// The old store's commits plus its uncommitted files as one commit on its own history, less what origin
    /// deleted: (commit, paths left out, rows left out), or why it could not be built.
    fn carry_commit(&self, old: &Path, tip: &str) -> Result<(String, usize, usize), String> {
        if !self.ok(&[
            "fetch",
            "-q",
            &old.to_string_lossy(),
            &format!("+HEAD:{CARRY_REF}"),
        ]) {
            return Err("the old store's commits did not fetch".into());
        }
        let head = self.rev(CARRY_REF);
        self.ok(&["update-ref", "-d", CARRY_REF]);
        let Some(base) = self.out(&["merge-base", tip, &head]) else {
            return Err("the old store shares no history with the new clone".into());
        };
        let tmp = self.ctx.store.join(".git/carry");
        let _ = std::fs::remove_dir_all(&tmp);
        let _ = std::fs::create_dir_all(&tmp);
        let idx = tmp.join("index");
        let built = if self.gi_ok(&idx, &["read-tree", &head]) && self.carry_add(old, &idx) {
            let paths = self.drop_deleted_paths(&idx, tip);
            let rows = paths.and_then(|p| Some((p, self.drop_removed_rows(&idx, tip, &base)?)));
            let tree = rows.and_then(|(p, r)| Some((self.gi_out(&idx, &["write-tree"])?, p, r)));
            tree.ok_or("could not filter the old store's files")
        } else {
            Err("could not read the old store's files")
        };
        let _ = std::fs::remove_dir_all(&tmp);
        let (tree, paths, rows) = built?;
        if tree == self.rev(&format!("{head}^{{tree}}")) {
            return Ok((head, paths, rows));
        }
        let msg = format!(
            "{} store-sync join: the old store's uncommitted files",
            self.ctx.host
        );
        let c = self.out(&["commit-tree", &tree, "-p", &head, "-m", &msg]);
        c.map(|c| (c, paths, rows))
            .ok_or_else(|| "git could not commit the old store's files".into())
    }

    /// Stage the old store's work tree on `idx`, retried while a writer races the add.
    fn carry_add(&self, old: &Path, idx: &Path) -> bool {
        (0..ADD_TRIES).any(|_| {
            let mut c = Command::new("git");
            c.arg("-C")
                .arg(old)
                .arg(format!("--git-dir={}/.git", self.store()))
                .arg(format!("--work-tree={}", old.display()))
                .args(["add", "-A", "."])
                .env("GIT_INDEX_FILE", idx)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            fleet_base::status(&mut c).is_ok_and(|s| s.success())
        })
    }

    /// Unstage each path the old store adds that origin's history deleted: how many.
    fn drop_deleted_paths(&self, idx: &Path, tip: &str) -> Option<usize> {
        let list = |a: &[&str]| -> Vec<String> {
            let o = self.gi_out(idx, a).unwrap_or_default();
            o.split('\0')
                .filter(|p| !p.is_empty())
                .map(String::from)
                .collect()
        };
        let absent = list(&[
            "diff-index",
            "-z",
            "--cached",
            "--no-renames",
            "--name-only",
            "--diff-filter=A",
            tip,
        ]);
        if absent.is_empty() {
            return Some(0);
        }
        let del: HashSet<String> = list(&[
            "log",
            "-m",
            "--no-renames",
            "--diff-filter=D",
            "--name-only",
            "-z",
            "--format=",
            tip,
        ])
        .into_iter()
        .collect();
        let gone: Vec<&String> = absent.iter().filter(|p| del.contains(*p)).collect();
        if gone.is_empty() {
            return Some(0);
        }
        let input: Vec<u8> = gone
            .iter()
            .flat_map(|p| [p.as_bytes(), b"\0"].concat())
            .collect();
        self.gi_feed(
            Some(idx),
            &["update-index", "-z", "--force-remove", "--stdin"],
            &input,
        )?;
        Some(gone.len())
    }

    /// Drop from each `.jsonl` the old store changed the rows origin's history removed and origin does not hold
    /// again: how many.
    fn drop_removed_rows(&self, idx: &Path, tip: &str, base: &str) -> Option<usize> {
        let raw = self
            .gi_out(
                idx,
                &[
                    "diff-index",
                    "-z",
                    "--cached",
                    "--raw",
                    "--no-abbrev",
                    "--no-renames",
                    "--diff-filter=AM",
                    base,
                    "--",
                    "*.jsonl",
                ],
            )
            .unwrap_or_default();
        let files = raw_entries(&raw);
        if files.is_empty() {
            return Some(0);
        }
        let mut a = vec![
            "-c",
            "core.quotePath=false",
            "--literal-pathspecs",
            "log",
            "-m",
            "--no-renames",
            "-p",
            "-U0",
            "--format=",
            tip,
            "--",
        ];
        a.extend(files.iter().map(|f| f.0));
        let diff = self.out(&a).unwrap_or_default();
        let names: HashSet<&str> = files.iter().map(|f| f.0).collect();
        let rm = removed_rows(&diff, &names);
        self.drop_rows(idx, tip, &files, &rm)
    }

    /// Write each file of `files` less the rows `rm` names for it into the index; the rows dropped, None
    /// when a blob cannot be read.
    fn drop_rows(
        &self,
        idx: &Path,
        tip: &str,
        files: &[(&str, &str, &str)],
        rm: &HashMap<String, HashSet<String>>,
    ) -> Option<usize> {
        let mut rows = 0;
        for (p, mode, sha) in files {
            let Some(gone) = rm.get(*p) else { continue };
            let kept = self
                .out(&["cat-file", "-p", &format!("{tip}:{p}")])
                .unwrap_or_default();
            let (rc, old) = fleet_base::code_and_out(
                self.g().args(["cat-file", "-p", sha]).stderr(Stdio::null()),
            );
            if rc != 0 {
                return None;
            }
            let (new, n) = without_rows(&old, &kept, gone);
            if n == 0 {
                continue;
            }
            let Some(blob) = self.gi_feed(None, &["hash-object", "-w", "--stdin"], new.as_bytes())
            else {
                continue;
            };
            if self.gi_ok(
                idx,
                &["update-index", "--cacheinfo", &format!("{mode},{blob},{p}")],
            ) {
                rows += n;
            }
        }
        Some(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_gives_each_listed_file_its_removed_rows() {
        let diff = "diff --git a/x.jsonl b/x.jsonl\n--- a/x.jsonl\n+++ b/x.jsonl\n@@ -1 +0,0 @@\n-{\"a\":1}\n\
                    --- /dev/null\n+++ b/new.jsonl\n@@ -0,0 +1 @@\n+{\"b\":2}\n--- a/other.jsonl\n+++ b/other.jsonl\n-{\"c\":3}\n";
        let files: HashSet<&str> = ["x.jsonl", "new.jsonl"].into();
        let rm = removed_rows(diff, &files);
        assert_eq!(rm.len(), 1);
        assert!(rm["x.jsonl"].contains("{\"a\":1}"));
    }

    #[test]
    fn a_removed_row_goes_unless_origin_holds_it_again() {
        let rm: HashSet<String> = ["a".to_string(), "b".to_string()].into();
        assert_eq!(
            without_rows("a\nb\nc\n\n", "b\n", &rm),
            ("b\nc\n\n".to_string(), 1)
        );
    }
}
