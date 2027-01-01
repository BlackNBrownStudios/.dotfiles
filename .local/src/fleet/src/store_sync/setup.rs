//! The clone's own setup, written on every sync so each peer sets it itself: its remotes from the conf, its
//! merge rules and drivers, its machine-local excludes; and its repair under the sync lock: stale git locks,
//! interrupted packs, the reflog, and a HEAD an unclean shutdown broke.

use std::path::{Path, PathBuf};

use agent_core::forge::remote::git_cmd;

use super::engine::{both, last_line, Exit, Run, BRANCH, EXIT_NO_COMMIT, R};

/// The agent store's merge rules, a data file.
const AGENT_ATTRIBUTES: &str = include_str!("../../../store-sync/agent.attributes");

/// This machine's own state in the agent store's tree: written here, read here, never shared. A shared copy
/// is rewritten by every wake, so two peers' commits of it conflict and stop the sync (the panes file,
/// ar-3327). They go in this clone's info/exclude, as the merge attributes go in info/attributes.
/// settings/overrides.*, bench/chain.*.lock and .tmp, holds/.*.??????, unit-exits/.* and queue/events/.* are a
/// writer's lock or the temp file it renames (agent_core::settings::write, fleet bench/orphans.rs, agent-hold,
/// fm_set, agent-web-exit and fleet queue/events.rs).
const LOCAL_ONLY: [&str; 15] = [
    "dispatch/.wake",
    "dispatch/.wake-read",
    "dispatch/.green",
    "dispatch/.kick",
    "dispatch/.beside-open",
    "dispatch/.pass-wait",
    "dispatch/.beside",
    "dispatch/.reap",
    "dispatch/after-pending",
    "settings/overrides.*",
    "bench/chain.*.lock",
    "bench/chain.*.tmp",
    "holds/.*.??????",
    "unit-exits/.*",
    "queue/events/.*",
];

/// git add walks a live tree; a file that moves mid-walk fails one pass (commit_paths).
pub(super) const ADD_TRIES: u32 = 3; // mechanism: retries of a race with a live tree, no operator choice
/// A crash loses only the newest objects, so the branch's last this many reflog entries are enough.
const ROLLBACK_MAX: usize = 20; // limit(size): the reflog entries one heal reads
/// An interrupted fetch's pack older than this is no live transfer.
const TMP_PACK_MIN: u64 = 60; // mechanism: older than any live fetch's pack

/// The notes store's merge rules (ar-6829, ar-6890). Its board files merge=board and `.ids` merge=ids: two
/// hosts each took ar-6819 to ar-6823 inside one sync window, the text merge stopped razer's sync for 72 minutes,
/// and a clean one would have left two rows with one id. The rest is what two hosts write: razer-laptop's sync
/// stopped on these files for 1,143 runs in ten days. A profile's tree (`lab/bnb/projects/...`) holds sheets and
/// `.ids` as the personal one does; a version sheet holds closed rows, merged as `board` with no renumbering;
/// `summary.md` keeps its regenerated AUTO block; the board feeds, the status pages and a refs `_index.md` are
/// `generated: true` (kept whole by `derived`); the continuous log gets one `### <day>` block a day;
/// `improvements.md` takes bullets as a lesson file does. A job profile keeps its own root.
fn notes_rules() -> Vec<String> {
    let mut r: Vec<String> = [
        "lab/projects/*/*/README.md merge=board",
        "outbox.md merge=board",
        "lab/projects/*/*/.ids merge=ids",
    ]
    .map(String::from)
    .to_vec();
    for root in ["lab", "lab/*", "employment/jobs/*"] {
        let p = format!("{root}/projects");
        r.extend([
            format!("{p}/index.md merge=derived"),
            format!("{p}/*/*/summary.md merge=derived"),
            format!("{p}/*/*/versions/*.md merge=board"),
            format!("{p}/*/*/agent/versions/*.md merge=board"),
            format!("{p}/*/*/improvements.md merge=lesson"),
        ]);
        if root != "lab" {
            r.extend([
                format!("{p}/*/*/README.md merge=board"),
                format!("{p}/*/*/.ids merge=ids"),
            ]);
        }
    }
    r.extend(
        [
            "lab/projects/board.md merge=derived",
            "lab/projects/agent-board.md merge=derived",
            "status/*.md merge=derived",
            "journal/refs/*/_index.md merge=derived",
            "journal/summaries/continuous/*.md merge=note",
            "employment/jobs/*/refs/*/_index.md merge=derived",
            "employment/jobs/*/summaries/continuous/*.md merge=note",
        ]
        .map(String::from),
    );
    r
}

impl Run {
    /// STORE_PRIMARY_URL and STORE_BACKUP_URL from the conf; the notes clone has none.
    pub fn load_conf(&mut self) {
        (self.primary, self.backup) = self
            .conf
            .as_deref()
            .map(|c| crate::store_remote::urls(&c.to_string_lossy()))
            .unwrap_or_default();
    }

    /// Point origin and backup at the conf's URLs; a URL the conf leaves empty keeps the clone's own.
    pub fn apply_remotes(&self) {
        for (name, url) in [("origin", &self.primary), ("backup", &self.backup)] {
            if url.is_empty() {
                continue;
            }
            match self.out(&["remote", "get-url", name]) {
                Some(u) if u == *url => {}
                Some(_) => {
                    self.ok(&["remote", "set-url", name, url]);
                }
                None => {
                    self.ok(&["remote", "add", name, url]);
                }
            }
        }
    }

    /// The clone's merge rules and drivers. The rules go in its info/attributes, not the tracked
    /// .gitattributes: each peer sets them itself, so no peer waits on another's commit. The file is written
    /// whole, so a rule dropped or moved here is dropped or moved in every clone. A changed rule or driver
    /// drops the recorded conflict pair, so the stuck pair is retried. Regenerated files merged as text
    /// conflicted on every merge (~43 a day, ar-3364).
    pub fn apply_merge_drivers(&self) -> R {
        let conflict = self.sync_file("conflict");
        self.apply_attributes(&conflict);
        // A requeue of the only running item empties running/ into queued/, which git reads as a directory
        // rename, so a peer's new running item merged beside it was moved into queued/ with it (ar-3439,
        // ar-4898). Queue state is the directory a file sits in: no merge here may move one.
        if self
            .out(&["config", "--get", "merge.directoryRenames"])
            .as_deref()
            != Some("false")
        {
            self.ok(&["config", "merge.directoryRenames", "false"]);
        }
        let me = fleet_base::checkout::own_exe()
            .map_err(|e| super::engine::die(&format!("cannot find its own binary: {e}")))?;
        let me = agent_core::conf::shell_quote(&me.to_string_lossy());
        let mut drivers = vec![
            "item",
            "note",
            "lesson",
            "ask",
            "overrides",
            "lease",
            "derived",
        ];
        drivers.extend(if self.ctx.name == "agent" {
            ["plan", "hold", "mode"].as_slice()
        } else {
            ["board", "ids"].as_slice()
        });
        for d in drivers {
            // The store goes with every driver: a driver reads its clone, and logs to its sync dir, by it.
            let want = format!("{me} --store {} merge-{d} %O %A %B %P", self.ctx.name);
            let key = format!("merge.{d}.driver");
            if self.out(&["config", "--get", &key]).as_deref() != Some(&want)
                && self.ok(&["config", &key, &want])
            {
                let _ = std::fs::remove_file(&conflict);
            }
        }
        Ok(())
    }

    /// The store's merge rules in the clone's info/attributes; a change clears a recorded conflict, which
    /// the new rules may settle.
    fn apply_attributes(&self, conflict: &Path) {
        let attrs = self.out(&[
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/attributes",
        ]);
        let rules: Vec<String> = if self.ctx.name == "agent" {
            AGENT_ATTRIBUTES
                .lines()
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(String::from)
                .collect()
        } else {
            notes_rules()
        };
        if let Some(attrs) = attrs.map(PathBuf::from) {
            if let Some(d) = attrs.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let want = rules.join("\n");
            let have = std::fs::read_to_string(&attrs).unwrap_or_default();
            if have.trim_end_matches('\n') != want
                && agent_core::files::replace(&attrs, format!("{want}\n")).is_ok()
            {
                let _ = std::fs::remove_file(conflict);
            }
        }
    }

    /// The agent store's machine-local paths in this clone's info/exclude.
    pub fn apply_local_excludes(&self) {
        if self.ctx.name != "agent" {
            return;
        }
        let Some(ex) = self
            .out(&[
                "rev-parse",
                "--path-format=absolute",
                "--git-path",
                "info/exclude",
            ])
            .map(PathBuf::from)
        else {
            return;
        };
        if ex
            .parent()
            .is_some_and(|d| std::fs::create_dir_all(d).is_err())
        {
            return;
        }
        let have = match agent_core::files::read_or_empty(&ex) {
            Ok(t) => t,
            Err(e) => {
                self.log(&format!("WARN: cannot read {}: {e}", ex.display()));
                return;
            }
        };
        let missing: String = LOCAL_ONLY
            .iter()
            .filter(|a| !have.lines().any(|l| l == **a))
            .map(|a| format!("{a}\n"))
            .collect();
        if !missing.is_empty() {
            agent_core::files::report_write(&ex, agent_core::files::append(&ex, missing));
        }
    }

    /// The remotes a sync talks to: origin, and backup unless this sync leaves it to the timer.
    pub fn remotes(&self) -> Vec<&'static str> {
        ["origin", "backup"]
            .into_iter()
            .filter(|r| !(*r == "backup" && self.no_backup) && self.has_remote(r))
            .collect()
    }

    /// Stage and commit those paths (those that exist), nothing else; false when the add or commit failed.
    /// Queue items and spin-down markers move while the walk runs, and git add aborts on one that vanished
    /// between its readdir and its stat, which the next walk no longer sees: retried, and a failure that
    /// repeats is real (a lock, a full disk).
    pub fn commit_paths(&self, msg: &str, paths: &[String]) -> bool {
        let have: Vec<&str> = paths
            .iter()
            .map(String::as_str)
            // A pathspec with magic (a plain sync's bulk exclude) names no file: it only narrows the `.` beside it.
            .filter(|p| {
                p.starts_with(":(")
                    || self.ctx.store.join(p).exists()
                    || self.ok(&["ls-files", "--error-unmatch", "--", p])
            })
            .collect();
        if have.is_empty() {
            return true;
        }
        let mut add = vec!["add", "-A", "--"];
        add.extend(&have);
        if !(0..ADD_TRIES)
            .any(|_| fleet_base::status(self.g().args(&add)).is_ok_and(|s| s.success()))
        {
            return false;
        }
        if self.ok(&["diff", "--cached", "--quiet"]) {
            return true;
        }
        let mut c = self.g();
        c.args(["-c", "core.hooksPath=/dev/null", "commit", "-q", "-m", msg])
            .stdout(std::process::Stdio::null());
        fleet_base::status(&mut c).is_ok_and(|s| s.success())
    }

    /// Remove the index.lock or ref lock a killed git left: a crash mid-commit leaves HEAD.lock or the
    /// branch's, mid-fetch a remote branch's, and every commit or fetch after it fails on "cannot lock ref"
    /// (~/.notes, 2026-11-20, ar-2940). A killed gc leaves objects/maintenance.lock, and every auto gc after it
    /// exits 0 having done nothing: hp-victus's store grew from about 2G to 72G in a week (ar-10933). Run under
    /// the sync lock; which lock is dead is [`super::git_lock::clear`]'s rule.
    pub fn clear_stale_lock(&self) {
        let git = self.ctx.store.join(".git");
        let mut locks = vec![
            git.join("index.lock"),
            git.join("HEAD.lock"),
            git.join(format!("refs/heads/{BRANCH}.lock")),
            git.join("objects/maintenance.lock"),
        ];
        locks.extend(
            self.remotes()
                .iter()
                .map(|r| git.join(format!("refs/remotes/{r}/{BRANCH}.lock"))),
        );
        for lk in locks.iter().filter(|l| l.exists()) {
            let (gone, why) = super::git_lock::clear(lk);
            if gone {
                self.log(&format!("WARN: {why}"));
            }
        }
    }

    /// The housekeeping of the clone's .git that must not race a sync, under the sync lock. An interrupted
    /// fetch leaves objects/pack/tmp_pack_*, which only gc removes: on 2026-09-14 a flapping notes remote left
    /// 4 GB of them in 21 minutes; the age floor spares a live transfer. The timer's pass expires the reflog,
    /// kept out of git's detached maintenance (NO_DETACHED_EXPIRE): about 160 ms on the agent store's 78k-line
    /// reflog (2026-12-23).
    pub fn tidy_git_dir(&self) {
        let pack = self.ctx.store.join(".git/objects/pack");
        for e in std::fs::read_dir(&pack).into_iter().flatten().flatten() {
            let old = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|a| a.as_secs() > TMP_PACK_MIN * 60);
            if old && e.file_name().to_string_lossy().starts_with("tmp_pack_") {
                let _ =
                    std::fs::remove_file(e.path()).or_else(|_| std::fs::remove_dir_all(e.path()));
            }
        }
        if self.mode != "bulk" {
            return;
        }
        let mut c = git_cmd(&self.ctx.store, &["reflog", "expire", "--all"]);
        c.stdout(std::process::Stdio::null());
        let (ok, err) = both(&mut c);
        if !ok {
            let err = err.trim_end_matches('\n');
            let err = if err.is_empty() {
                "git gave no reason"
            } else {
                err
            };
            self.log(&format!(
                "WARN: the reflog expiry failed, and the next timer pass runs it again: {err}"
            ));
        }
    }

    /// An unclean shutdown can lose the newest loose objects while HEAD, already on disk, still names them, and
    /// every commit after it fails on "bad tree object HEAD" (the fleet home, 2026-11-20: six hours stuck, ar-3439).
    /// A remote that took HEAD before the crash holds them, so a full refetch puts them back. With none, or with
    /// HEAD's commit itself gone (every fetch stops on "bad object" then), rollback_head moves the branch back to
    /// the newest commit that reads and keeps the files; only when none reads does the sync stop for a hand repair.
    /// A refetch that reached a remote and still left HEAD broken is not repeated for that HEAD (refetched).
    pub fn heal_head(&self) -> R {
        self.drop_empty_objects();
        let refetched = self.sync_file("refetched");
        if self.rev("HEAD").is_empty() {
            return Ok(());
        }
        if self.ok(&["ls-tree", "-r", "HEAD"]) {
            let _ = std::fs::remove_file(&refetched);
            return Ok(());
        }
        let head = self.short_head();
        let store = self.store();
        let stop = |msg: String| {
            self.log(&msg);
            Err(Exit(EXIT_NO_COMMIT))
        };
        if !self.ok(&["cat-file", "-e", "HEAD^{commit}"]) {
            return if self.rollback_head(&head) {
                Ok(())
            } else {
                stop(format!("ERROR: HEAD {head} names a commit missing here and no commit in its reflog reads; repair {store} by hand (agent-queue docs/troubleshooting.md)"))
            };
        }
        if std::fs::read_to_string(&refetched)
            .unwrap_or_default()
            .trim_end_matches('\n')
            != head
        {
            let (mut reached, mut err) = (false, String::new());
            for r in self.remotes() {
                let spec = format!("+refs/heads/{BRANCH}:refs/remotes/{r}/{BRANCH}");
                let (ok, out) = self.net(r, &["fetch", "-q", "--refetch", r, &spec]);
                if !ok {
                    err = last_line(&out);
                    continue;
                }
                reached = true;
                if self.ok(&["ls-tree", "-r", "HEAD"]) {
                    self.log(&format!("WARN: HEAD {head} named trees missing here (an unclean shutdown?); refetched them from {r}"));
                    return Ok(());
                }
            }
            if !reached {
                let err = if err.is_empty() {
                    "no remote".into()
                } else {
                    err
                };
                return stop(format!("ERROR: HEAD {head} names trees missing here, and no remote answered to refetch them ({err}); the next sync tries again"));
            }
            agent_core::files::report_write(
                &refetched,
                std::fs::write(&refetched, format!("{head}\n")),
            );
        }
        if self.rollback_head(&head) {
            return Ok(());
        }
        stop(format!("ERROR: HEAD {head} names trees missing here, no remote has them and no commit in its reflog reads; repair {store} by hand (agent-queue docs/troubleshooting.md)"))
    }

    /// A zero-byte loose object is never a valid one (each is zlib data), yet git takes it as present: `git add`
    /// of the same content writes nothing over it and fsck stays red. A reboot on 2026-11-20 left four in
    /// ~/.notes, one of them the commit master named (ar-4193). Only full 38-hex names match: git writes an
    /// object as tmp_obj_* and renames it once whole, so a live write is never one.
    fn drop_empty_objects(&self) {
        let hex = |s: &str, n: usize| {
            s.len() == n
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        let mut n = 0;
        for d in std::fs::read_dir(self.ctx.store.join(".git/objects"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if !hex(&d.file_name().to_string_lossy(), 2) {
                continue;
            }
            for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
                let empty = f.metadata().is_ok_and(|m| m.is_file() && m.len() == 0);
                if empty
                    && hex(&f.file_name().to_string_lossy(), 38)
                    && std::fs::remove_file(f.path()).is_ok()
                {
                    n += 1;
                }
            }
        }
        if n > 0 {
            self.log(&format!(
                "WARN: removed {n} zero-byte loose object(s) an unclean shutdown left"
            ));
        }
    }

    /// HEAD's newest commits died in the crash before any remote took them, but their files are still in the
    /// working tree: move the branch back to the newest commit in its reflog whose tree and parent read, keeping
    /// the files, so the next commit records them again (the hand repair of 2026-11-20, ar-4193). The reflog is
    /// read as a file, since `git reflog` parses each commit and stops on the broken one.
    fn rollback_head(&self, head: &str) -> bool {
        let log = std::fs::read_to_string(self.ctx.store.join(".git/logs/refs/heads").join(BRANCH))
            .unwrap_or_default();
        let lines: Vec<&str> = log.lines().collect();
        let tail = &lines[lines.len().saturating_sub(ROLLBACK_MAX)..];
        for c in tail
            .iter()
            .rev()
            .filter_map(|l| l.split_whitespace().nth(1))
        {
            if !self.ok(&["ls-tree", "-r", c]) || !self.ok(&["rev-list", "-n", "2", c]) {
                continue;
            }
            if !self.ok(&["reset", "-q", c]) {
                return false;
            }
            // The reflog still names the lost commits, and fsck stays red on them until they go.
            self.ok(&[
                "reflog",
                "expire",
                "--stale-fix",
                "--expire=never",
                "HEAD",
                &format!("refs/heads/{BRANCH}"),
            ]);
            let _ = std::fs::remove_file(self.sync_file("refetched"));
            self.log(&format!("WARN: HEAD {head} named objects missing here that no refetch restored; moved {BRANCH} back to {}, the newest commit that reads, keeping the files for the next commit", self.short_head()));
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BULK_TAG: &str = " store-sync=bulk";

    #[test]
    fn the_rule_lists_name_a_driver_or_the_bulk_tag_on_every_line() {
        let agent: Vec<&str> = AGENT_ATTRIBUTES
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        assert!(!agent.is_empty());
        for r in agent
            .iter()
            .copied()
            .chain(notes_rules().iter().map(String::as_str))
        {
            assert!(r.contains(" merge=") || r.ends_with(BULK_TAG), "{r}");
        }
        // The lines the plain sync's exclude matches: with none tagged it would carry the growing logs again.
        assert!(agent.iter().any(|r| r.ends_with(BULK_TAG)));
        let n = notes_rules();
        assert!(n.contains(&"lab/*/projects/*/*/.ids merge=ids".to_string()));
        assert_eq!(
            n.iter()
                .filter(|r| r.as_str() == "lab/projects/*/*/README.md merge=board")
                .count(),
            1
        );
    }
}
