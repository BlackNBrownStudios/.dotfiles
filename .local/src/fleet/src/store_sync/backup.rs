//! backup, GitHub, a write-only off-site copy: each sync pushes it a snapshot commit of HEAD's tree, less any file
//! over its size limit, on its own `snapshot` branch, paced while it refuses HEAD.

use std::io::Write;
use std::process::Stdio;

use super::engine::{last_line, Run};

/// After backup refused HEAD while origin took it, a sync retries backup once in this long, so a dead backup is
/// not hit by every write hook.
const BACKUP_RETRY_S: i64 = 1800; // mechanism: the bash's retry pace, how often a dead backup is tried
/// GitHub's per-file push limit.
const GITHUB_MAX_FILE_BYTES: u64 = 104_857_600; // limit(fact): GitHub's per-file push limit
const MB: u64 = 1_048_576; // mechanism: a unit, bytes in a MiB
const SNAPSHOT: &str = "refs/remotes/backup/snapshot";

/// The blobs over `max` in `ls-tree -r -l -z` output, as (size, path).
fn over(listing: &str, max: u64) -> Vec<(u64, String)> {
    listing
        .split('\0')
        .filter_map(|e| {
            let (meta, path) = e.split_once('\t')?;
            let m: Vec<&str> = meta.split_whitespace().collect();
            let size = m.get(3)?.parse::<u64>().ok()?;
            (m.get(1) == Some(&"blob") && size > max).then(|| (size, path.to_string()))
        })
        .collect()
}

/// The left-out lines: `<path> (<n> MB)`.
fn left_out(big: &[(u64, String)]) -> String {
    big.iter()
        .map(|(s, p)| format!("{p} ({} MB)\n", s / MB))
        .collect()
}

/// The sha of `name` in ls-remote output.
fn sha_of(out: &str, name: &str) -> String {
    out.lines()
        .find_map(|l| {
            l.split_once('\t')
                .filter(|(_, n)| *n == name)
                .map(|(s, _)| s.to_string())
        })
        .unwrap_or_default()
}

impl Run {
    /// Backup is due this sync: always but while it refuses HEAD, then once per BACKUP_RETRY_S, and never in a
    /// write hook's sync (the bulk pass retries it).
    fn backup_due(&mut self) -> bool {
        if let Some(d) = self.due {
            return d;
        }
        let tried = self.sync_file("backup-tried");
        let due = !self.sync_file("backup-failures").is_file()
            || !(self.mode == "now"
                || agent_core::files::written_ago(&tried).is_some_and(|a| a < BACKUP_RETRY_S));
        if due && self.sync_file("backup-failures").is_file() {
            agent_core::files::touch(&tried);
        }
        self.due = Some(due);
        due
    }

    fn file_limit(&self) -> Option<u64> {
        if let Some(v) = fleet_base::env_set("STORE_BACKUP_MAX_FILE_BYTES") {
            return v.parse().ok();
        }
        let url = self
            .out(&["remote", "get-url", "backup"])
            .unwrap_or_default();
        (url.contains("github.com:") || url.contains("github.com/"))
            .then_some(GITHUB_MAX_FILE_BYTES)
    }

    /// HEAD's tree less each file over the limit, cached per HEAD tree in `snap` (of, tree, left out).
    pub fn snapshot_tree(&mut self) -> Option<String> {
        let head = self.rev("HEAD^{tree}");
        if head.is_empty() {
            return None;
        }
        if let Some((of, tree, _)) = &self.snap {
            if *of == head {
                return Some(tree.clone());
            }
        }
        let (mut tree, mut out) = (head.clone(), String::new());
        if let Some(max) = self.file_limit() {
            let big = over(&self.out(&["ls-tree", "-r", "-l", "-z", "HEAD"])?, max);
            if !big.is_empty() {
                tree = self.tree_without(&big)?;
                out = left_out(&big);
            }
        }
        self.snap = Some((head, tree.clone(), out));
        Some(tree)
    }

    /// HEAD's tree less `big`, built in a scratch index.
    fn tree_without(&self, big: &[(u64, String)]) -> Option<String> {
        let idx = self.ctx.store.join(".git/store-sync-snapshot.index");
        let _ = std::fs::remove_file(&idx);
        let mut c = self.g();
        c.env("GIT_INDEX_FILE", &idx);
        let ok = c
            .args(["read-tree", "HEAD"])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut tree = fleet_base::status(ok)
            .is_ok_and(|s| s.success())
            .then_some(());
        if tree.is_some() {
            let mut c = self.g();
            c.env("GIT_INDEX_FILE", &idx)
                .args(["update-index", "-z", "--force-remove", "--stdin"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            let names: Vec<u8> = big
                .iter()
                .flat_map(|(_, p)| [p.as_bytes(), b"\0"].concat())
                .collect();
            tree = fleet_base::spawn(&mut c).ok().and_then(|mut ch| {
                let fed = ch.stdin.take().map(|mut i| i.write_all(&names));
                (fed.is_some_and(|r| r.is_ok()) & ch.wait().is_ok_and(|s| s.success()))
                    .then_some(())
            });
        }
        let out = tree.and_then(|_| {
            let mut c = self.g();
            c.env("GIT_INDEX_FILE", &idx).arg("write-tree");
            fleet_base::stdout_of(&mut c)
        });
        let _ = std::fs::remove_file(&idx);
        out
    }

    /// Push backup a snapshot of HEAD: 0 when it holds one, 1 unreachable (fetch_err), 3 refused (push_err).
    pub fn backup_snapshot(&mut self) -> i32 {
        let (tip, parent) = match self.backup_tips() {
            Ok(t) => t,
            Err(rc) => return rc,
        };
        let Some(tree) = self.snapshot_tree() else {
            self.push_err = "git could not build the snapshot's tree".into();
            return 3;
        };
        self.log_left_out();
        if !tip.is_empty() && self.rev(&format!("{tip}^{{tree}}")) == tree {
            return 0;
        }
        let src = match tip.is_empty() {
            true => String::new(),
            false => {
                let f = self.out(&[
                    "log",
                    "-1",
                    "--format=%(trailers:key=Snapshot-Of,valueonly)",
                    &tip,
                ]);
                f.unwrap_or_default().trim().to_string()
            }
        };
        if !src.is_empty() && !self.ancestor(&src, "HEAD") {
            let s: String = src.chars().take(10).collect();
            self.push_err =
                format!("backup's snapshot is of {s}, which this clone has not merged yet");
            return 3;
        }
        self.push_snapshot(&tree, &parent)
    }

    /// Backup's snapshot tip (empty before the first) and the parent a new snapshot takes: that tip, else
    /// backup's frozen master. Either is fetched when this clone lacks it, and refs/store-sync/snapshot
    /// set to the tip. Err is the run's exit, the cause in fetch_err.
    fn backup_tips(&mut self) -> Result<(String, String), i32> {
        let (ok, out) = self.net(
            "backup",
            &[
                "ls-remote",
                "backup",
                "refs/heads/snapshot",
                "refs/heads/master",
            ],
        );
        if !ok {
            self.fetch_err = last_line(&out);
            return Err(1);
        }
        let tip = sha_of(&out, "refs/heads/snapshot");
        let (from, parent) = match tip.is_empty() {
            false => ("snapshot", tip.clone()),
            true => ("master", sha_of(&out, "refs/heads/master")),
        };
        if !parent.is_empty() && !self.ok(&["cat-file", "-e", &format!("{parent}^{{commit}}")]) {
            let (ok, out) = self.net(
                "backup",
                &["fetch", "-q", "backup", &format!("refs/heads/{from}")],
            );
            if !ok {
                self.fetch_err = last_line(&out);
                return Err(1);
            }
        }
        match tip.is_empty() {
            false => self.ok(&["update-ref", SNAPSHOT, &tip]),
            true => self.ok(&["update-ref", "-d", SNAPSHOT]),
        };
        Ok((tip, parent))
    }

    /// Commit `tree` as the snapshot of HEAD on `parent` and push it to backup's snapshot branch.
    fn push_snapshot(&mut self, tree: &str, parent: &str) -> i32 {
        let subject = format!(
            "{} store-sync: snapshot of {}",
            self.ctx.host,
            self.short_head()
        );
        let trailer = format!("Snapshot-Of: {}", self.rev("HEAD"));
        let mut a = vec!["commit-tree", tree];
        if !parent.is_empty() {
            a.extend(["-p", parent]);
        }
        a.extend(["-m", &subject, "-m", &trailer]);
        let Some(c) = self.out(&a) else {
            self.push_err = "git could not commit the snapshot".into();
            return 3;
        };
        let (ok, out) = self.net(
            "backup",
            &["push", "-q", "backup", &format!("{c}:refs/heads/snapshot")],
        );
        if ok {
            self.ok(&["update-ref", SNAPSHOT, &c]);
            return 0;
        }
        self.push_err = last_line(&out);
        3
    }

    /// Warn once per change in the files the snapshot leaves out.
    fn log_left_out(&self) {
        let seen = self.sync_file("backup-left-out");
        let out = self.snap.as_ref().map(|s| s.2.clone()).unwrap_or_default();
        let was = std::fs::read_to_string(&seen).unwrap_or_default();
        if out.trim_end_matches('\n') == was.trim_end_matches('\n') {
            return;
        }
        if out.is_empty() {
            let _ = std::fs::remove_file(&seen);
            return;
        }
        let lines: Vec<&str> = out.lines().collect();
        let mb = self.file_limit().unwrap_or(0) / MB;
        self.log(&format!(
            "WARN: backup's snapshot leaves out {} file(s) over its {mb} MB file limit: {}",
            lines.len(),
            lines.join(", ")
        ));
        agent_core::files::report_write(&seen, std::fs::write(&seen, out));
    }

    /// One remote's turn: backup paced while it refuses HEAD, else its snapshot; origin by sync_one.
    pub fn sync_paced(&mut self, r: &str) -> i32 {
        if r != "backup" {
            return self.sync_one(r);
        }
        if !self.down.contains("origin") && !self.backup_due() {
            let fails =
                std::fs::read_to_string(self.sync_file("backup-failures")).unwrap_or_default();
            let first: i64 = fails
                .split_whitespace()
                .next()
                .and_then(|f| f.parse().ok())
                .unwrap_or(0);
            let by = if self.mode == "now" {
                " by the bulk pass"
            } else {
                ""
            };
            let min = (fleet_base::clock::now() - first) / 60;
            self.fetch_err = format!(
                "refusing HEAD for {min} min, retried every {} min{by}",
                BACKUP_RETRY_S / 60
            );
            return 1;
        }
        self.backup_snapshot()
    }

    pub fn uses_backup(&self) -> bool {
        !self.no_backup && self.has_remote("backup")
    }

    /// The backup half of the run's verdict line, tracking backup's failures as it reads them.
    pub fn backup_verdict(&mut self, head: &str) -> String {
        if self.uses_backup() {
            if self.at_head("backup") {
                self.track_backup(true);
                return format!("backup at {head}");
            }
            if !self.down.contains("origin")
                && (!self.has_remote("origin") || self.at_head("origin"))
            {
                self.track_backup(false);
            }
            let why = self
                .why
                .get("backup")
                .filter(|w| !w.is_empty())
                .map_or("behind", String::as_str);
            return format!("backup failed: {why}");
        }
        if self.no_backup && self.has_remote("backup") {
            return "backup left to the timer".into();
        }
        "backup none".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_blobs_over_the_limit_are_left_out_with_their_size_in_mb() {
        let ls = [
            "100644 blob aa 209715200\tbig/file.bin",
            "100644 blob bb       10\tsmall",
            "040000 tree cc       -\tdir",
            "",
        ]
        .join("\0");
        let big = over(&ls, GITHUB_MAX_FILE_BYTES);
        assert_eq!(big, [(209_715_200, "big/file.bin".to_string())]);
        assert_eq!(left_out(&big), "big/file.bin (200 MB)\n");
    }

    #[test]
    fn a_remote_sha_is_found_by_its_ref_name() {
        let out = "aa\trefs/heads/snapshot\nbb\trefs/heads/master\n";
        assert_eq!(sha_of(out, "refs/heads/master"), "bb");
        assert_eq!(sha_of(out, "refs/heads/x"), "");
    }
}
