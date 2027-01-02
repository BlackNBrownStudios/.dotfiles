//! A sync: commit, then for each remote fetch, merge and push in rounds until every reachable one holds HEAD,
//! and the verdict line store-sync-age reads (COMPLETE means origin holds HEAD).

use std::process::Command;
use std::time::Instant;

use fleet_base::signals::{self, SIGHUP, SIGINT, SIGTERM};

use crate::dispatch::sys::USER_SCOPE;
use crate::shepherd::sys::quiet;

use super::engine::{die, last_line, stamp, Exit, Run, EXIT_NO_COMMIT, R};
use super::merge::{record_conflict, Merged, STOPPED};

/// Rounds a sync makes while a remote refuses or fails it.
const TRIES: u32 = 3; // mechanism: the bash's round count, a retry of a refused remote
/// A push refused because origin moved during the round lost a race to another peer, not a fault, so it costs
/// none of TRIES; this bounds those rounds. measured: a round is about 5 s (hp-victus 2026-12-28: fetch 2.9 s,
/// merge 1.3 s, push) and origin took a push every 6 s at peak (101 in 10 min), so a round wins about 43% of the
/// time and 13 rounds (65 s) win 99.9%. Three fixed rounds lost every time about one sync in six, and two in a row
/// on a worker that only syncs on its timer passed store-sync-fresh's 30 min (ar-10911).
const PUSH_RACE_S: u64 = 90; // mechanism: a bound measured from the round time and push rate above, no operator choice

/// The next round's count of failed rounds: a lost push race costs none until the race bound passes, then the
/// sync gets one last round.
fn next_stuck(stuck: u32, raced: bool, past_deadline: bool) -> u32 {
    if past_deadline {
        if stuck < TRIES - 1 {
            TRIES - 1
        } else {
            TRIES
        }
    } else if raced {
        stuck
    } else {
        stuck + 1
    }
}

/// A refused push that lost a race to another peer's push, from git's output.
fn lost_race(out: &str) -> bool {
    out.lines().any(|l| {
        let rejected = l.contains("[rejected]")
            && (l.contains("(non-fast-forward)") || l.contains("(fetch first)"));
        let remote = l.contains("[remote rejected]") && l.contains("(incorrect old value");
        let lock = l.split_once("cannot lock ref ").is_some_and(|(_, r)| {
            r.split_once("is at ").is_some_and(|(_, a)| {
                let hex = a.bytes().take_while(u8::is_ascii_hexdigit).count();
                hex > 0 && a[hex..].starts_with(" but expected")
            })
        });
        rejected || remote || lock
    })
}

/// The first `0::` line of a cgroup file, less its prefix: the unit this process runs in.
fn cgroup(text: &str) -> Option<&str> {
    text.lines().find_map(|l| l.strip_prefix("0::"))
}

impl Run {
    /// The remote holds HEAD: backup its snapshot of HEAD's tree, origin HEAD itself.
    pub fn at_head(&mut self, r: &str) -> bool {
        if r == "backup" {
            let t = self.rev("refs/remotes/backup/snapshot^{tree}");
            return !t.is_empty() && self.snapshot_tree().is_some_and(|s| s == t);
        }
        self.ref_of(r) == self.rev("HEAD")
    }

    /// Hand the sync to a detached process and return: a write hook's caller does not wait on the network. Under a
    /// systemd service it runs in its own scope, so the service's stop does not kill it.
    fn fork(&self, fwd: &[&str]) -> R<i32> {
        let exe = fleet_base::checkout::own_exe()
            .map_err(|e| die(&format!("cannot find its own binary: {e}")))?;
        let cgf = crate::env_set("STORE_SYNC_CGROUP").unwrap_or_else(|| "/proc/self/cgroup".into());
        let cg = std::fs::read_to_string(&cgf).unwrap_or_default();
        let cg = cgroup(&cg).unwrap_or("").to_string();
        let mut argv: Vec<String> = vec![
            "setsid".into(),
            "-f".into(),
            exe.to_string_lossy().into_owned(),
        ];
        argv.extend(["--store".into(), self.ctx.name.clone()]);
        argv.extend(fwd.iter().map(|a| a.to_string()));
        argv.push("--paced".into());
        if cg.ends_with(".service") {
            let mut c = Command::new("systemd-run");
            c.args(USER_SCOPE).args(&argv);
            if quiet(c) == 0 {
                return Ok(0);
            }
            self.log(&format!("WARN: systemd-run gave the background sync no scope; it runs in {cg}, whose stop may kill it"));
        }
        let mut c = Command::new(&argv[0]);
        c.args(&argv[1..]);
        quiet(c);
        Ok(0)
    }

    /// `store-sync [--now|--fresh|--bulk] [--bg|--paced] [--no-backup]`: the sync.
    pub fn cmd_sync(&mut self, args: &[String]) -> R<i32> {
        let (mut bg, mut fwd) = (false, Vec::new());
        for a in args {
            match a.as_str() {
                "--now" => {
                    self.mode = "now";
                    self.paths = self.now_paths.clone();
                    fwd.push("--now");
                }
                "--fresh" => {
                    self.mode = "fresh";
                    self.paths = self.now_paths.clone();
                    fwd.push("--fresh");
                }
                "--bulk" => {
                    self.mode = "bulk";
                    self.paths = vec![".".into()];
                    fwd.push("--bulk");
                }
                "--bg" => {
                    bg = true;
                    self.paced = true;
                    super::set_quiet(true);
                }
                "--paced" => self.paced = true,
                "--no-backup" => {
                    self.no_backup = true;
                    fwd.push("--no-backup");
                }
                _ => return Err(die(&format!("unknown flag {a} (try --help)"))),
            }
        }
        let store = self.store();
        let cloned = self.ctx.store.join(".git").is_dir();
        if !cloned || (self.needs_join && !self.peer_file().is_file()) {
            if bg {
                return Ok(0);
            }
            if cloned {
                self.log(&format!(
                    "ERROR: {store} is not a peer clone yet; run store-sync join (nothing pushed)"
                ));
                return Ok(1);
            }
            if !self.needs_join {
                self.log(&format!(
                    "ERROR: {store} is not a git clone (notes-bootstrap sets it up)"
                ));
                return Ok(1);
            }
            return Err(die(&format!(
                "{store} is not a git clone (store-sync join)"
            )));
        }
        if bg {
            if self.clean() {
                return Ok(0);
            }
            if crate::env_set("STORE_SYNC_FG").as_deref() != Some("1") {
                return self.fork(&fwd);
            }
        }
        let branch = self
            .out(&["symbolic-ref", "-q", "--short", "HEAD"])
            .unwrap_or_default();
        if branch != "master" {
            let on = if branch.is_empty() {
                "a detached HEAD"
            } else {
                &branch
            };
            self.log(&format!(
                "ERROR: {store} is on {on}, not master; nothing synced"
            ));
            return Ok(1);
        }
        // A kill by `timeout` (the stop hook's, a dispatch pull's) is caught, so the run stops at its next round
        // and still feeds what it pulled, as the bash's EXIT trap did (ar-10335): a pull never fed is lost to the
        // next run, whose base is the merged HEAD.
        // Only once it holds the lock: a run still waiting for it has nothing to finish, so a kill ends it there.
        let _ = std::fs::create_dir_all(&self.ctx.sync_dir);
        self.sync_lock()?;
        signals::catch(&[SIGHUP, SIGINT, SIGTERM]);
        let unmerged = self.out(&["ls-files", "-u"]).is_some_and(|s| !s.is_empty());
        if !self.rev("MERGE_HEAD").is_empty() || unmerged {
            self.log(&format!("ERROR: a merge is in progress in {store}; commit it or git merge --abort, then store-sync (nothing synced)"));
            return Ok(1);
        }
        if self.mode == "now" && self.clean() && self.at_head("origin") {
            return Ok(0);
        }
        self.prepare()?;
        let base = self.rev("HEAD");
        let rc = self.rounds();
        let sig = signals::caught();
        signals::ending();
        self.finish(&base);
        sig.map_or(rc, |n| Ok(128 + n))
    }

    /// No change under the run's paths.
    fn clean(&self) -> bool {
        let mut a = vec!["status", "--porcelain", "--"];
        a.extend(self.paths.iter().map(String::as_str));
        self.out(&a).unwrap_or_default().is_empty()
    }

    /// Set the clone up and commit the run's paths.
    fn prepare(&mut self) -> R {
        self.load_conf();
        self.apply_remotes();
        self.apply_merge_drivers()?;
        self.apply_local_excludes();
        self.tidy_git_dir();
        self.clear_stale_lock();
        self.heal_head()?;
        let msg = format!("{} store-sync {} {}", self.ctx.host, self.mode, stamp());
        if !self.commit_paths(&msg, &self.paths.clone()) {
            self.log(&format!("ERROR: could not commit {}", self.paths.join(" ")));
            return Err(Exit(EXIT_NO_COMMIT));
        }
        self.bulk_done();
        Ok(())
    }

    /// What a pull brought in, read after every sync that got this far, however it ended.
    fn finish(&mut self, base: &str) {
        self.write_unlock();
        self.track_refused();
        self.wake_on_pull(base);
        super::feed::pulled(&self.ctx, base);
        super::renumber::follow_since(&self.ctx);
        self.reload_on_pull(base);
    }

    /// The rounds over the remotes, then the verdict.
    fn rounds(&mut self) -> R<i32> {
        let rs = self.remotes();
        if rs.is_empty() {
            let conf = self
                .conf
                .as_deref()
                .map_or("notes-sync-bootstrap.sh sets them".into(), |c| {
                    c.display().to_string()
                });
            self.log(&format!(
                "ERROR: {} has no origin or backup remote ({conf})",
                self.store()
            ));
            return Ok(1);
        }
        let (mut round, mut stuck, start) = (0, 0, Instant::now());
        while stuck < TRIES && signals::caught().is_none() {
            round += 1;
            let Some((mut again, raced)) = self.round(&rs, stuck) else {
                return Ok(1);
            };
            if !again {
                again = rs
                    .iter()
                    .any(|r| !self.down.contains(*r) && !self.at_head(r));
            }
            if !again {
                break;
            }
            stuck = next_stuck(stuck, raced, start.elapsed().as_secs() >= PUSH_RACE_S);
        }
        Ok(self.verdict(round))
    }

    /// One round over the remotes: whether another is due, and whether origin's push lost a race. None
    /// when a merge conflicts, which ends the run.
    fn round(&mut self, rs: &[&'static str], stuck: u32) -> Option<(bool, bool)> {
        let (mut again, mut raced) = (false, false);
        for r in rs {
            if signals::caught().is_some() {
                break;
            }
            if self.down.contains(*r) {
                continue;
            }
            if *r == "backup"
                && self.has_remote("origin")
                && !self.down.contains("origin")
                && !self.at_head("origin")
                && stuck < TRIES - 1
            {
                again = true;
                continue;
            }
            match self.sync_paced(r) {
                1 => {
                    self.down.insert(r.to_string());
                    self.why.insert(r.to_string(), self.fetch_err.clone());
                }
                2 => {
                    let f = if self.conflict_files.is_empty() {
                        "the same files as last time"
                    } else {
                        &self.conflict_files
                    };
                    self.log(&format!("ERROR: merging {r} conflicts in {f}; resolve by hand in {} (local commits kept, nothing pushed)", self.store()));
                    return None;
                }
                3 => {
                    again = true;
                    let why = if self.push_err.is_empty() {
                        "could not merge".into()
                    } else {
                        self.push_err.clone()
                    };
                    self.why.insert(r.to_string(), why);
                    raced |= *r == "origin" && self.push_race;
                }
                _ => {}
            }
        }
        Some((again, raced))
    }

    fn verdict(&mut self, round: u32) -> i32 {
        let head = self.short_head();
        let bk = self.backup_verdict(&head);
        let why = self.why.get("origin").cloned().unwrap_or_default();
        let down = self.down.contains("origin");
        if self.has_remote("origin") && self.at_head("origin") {
            self.log(&format!("COMPLETE: origin at {head}, {bk}"));
        } else if down && bk == format!("backup at {head}") {
            self.log(&format!(
                "BACKUP: origin unreachable ({why}); the write is on backup's snapshot of {head}"
            ));
        } else if down && (!self.uses_backup() || self.down.contains("backup")) {
            let n = self
                .out(&["rev-list", "--count", "refs/remotes/origin/master..HEAD"])
                .unwrap_or_else(|| "some".into());
            self.log(&format!(
                "SKIP: no remote reachable ({why}); {n} commit(s) kept for the next sync"
            ));
        } else {
            let why = if why.is_empty() { "unknown" } else { &why };
            self.log(&format!(
                "ERROR: origin did not take {head} after {round} rounds: {why}; {bk}"
            ));
            return 1;
        }
        0
    }

    /// One remote's fetch, merge and push: 0 it holds HEAD, 1 unreachable, 2 a conflict, 3 refused or racing.
    pub fn sync_one(&mut self, r: &str) -> i32 {
        self.push_err.clear();
        self.push_race = false;
        let spec = format!("+refs/heads/master:refs/remotes/{r}/master");
        let (ok, out) = self.net(r, &["fetch", "-q", r, &spec]);
        if !ok {
            self.fetch_err = last_line(&out);
            return 1;
        }
        let rf = self.ref_of(r);
        // merge_plan's id clash check reads the merge's other tip.
        fleet_base::exported::set("STORE_SYNC_MERGE_REF", &rf);
        let conflict = self.sync_file("conflict");
        if !rf.is_empty() && !self.ancestor(&rf, "HEAD") {
            if !self.write_lock() {
                self.push_err = format!(
                    "merging {r}: a notes writer held its write lock past {}s",
                    self.lock_wait
                );
                return 3;
            }
            let m = self.commit_and_merge(r, &rf);
            self.write_unlock();
            match m {
                Some(Merged::Refused) => {
                    if self.merge_err != STOPPED {
                        self.merges
                            .insert(r.to_string(), Some(self.merge_err.clone()));
                    }
                    return 3;
                }
                None => {
                    self.conflict_files.clear();
                    return 2;
                }
                Some(Merged::Conflict) => {
                    self.merges.remove(r);
                    // Page on entering the stuck state only: a notes conflict once sat unseen for two days.
                    if !conflict.is_file() {
                        let f = if self.conflict_files.is_empty() {
                            "some files"
                        } else {
                            &self.conflict_files
                        };
                        let log = self.sync_file("sync.log");
                        let (n, h, s) = (&self.ctx.name, &self.ctx.host, self.store());
                        self.notify("high", &format!("The {n} store on {h} hit a merge conflict with {r} in {f} and stopped syncing with {r}; local commits are kept. Resolve it in {s}; see {}", log.display()));
                    }
                    record_conflict(&conflict, &format!("{} {rf}", self.rev("HEAD")));
                    return 2;
                }
                Some(Merged::Done) => {}
            }
        }
        let _ = std::fs::remove_file(&conflict);
        self.merges.insert(r.to_string(), None);
        if self.ref_of(r) == self.rev("HEAD") {
            return 0;
        }
        self.push_head(r)
    }

    fn push_head(&mut self, r: &str) -> i32 {
        let (ok, out) = self.net(r, &["push", "-q", r, "HEAD:refs/heads/master"]);
        if ok {
            self.ok(&["update-ref", &format!("refs/remotes/{r}/master"), "HEAD"]);
            return 0;
        }
        self.push_race = lost_race(&out);
        self.push_err = last_line(&out);
        3
    }

    /// A pull that lifted a hold or moved the queue wakes dispatch here, when this machine holds the fleet lease.
    fn wake_on_pull(&self, base: &str) {
        if self.ctx.name != "agent" || base.is_empty() {
            return;
        }
        let diff = |filter: &str, paths: &[&str]| {
            let mut a = vec![
                "diff",
                "--no-renames",
                filter,
                "--name-only",
                base,
                "HEAD",
                "--",
            ];
            a.extend(paths);
            self.out(&a).unwrap_or_default()
        };
        let lifted = diff("--diff-filter=D", &["holds"]);
        if lifted.is_empty()
            && diff(
                "--diff-filter=AM",
                &["queue/queued", "queue/done", "queue/events"],
            )
            .is_empty()
        {
            return;
        }
        let held = crate::which("fleet-lease").is_some_and(|l| {
            let mut c = Command::new(l);
            c.arg("held");
            quiet(c) == 0
        });
        if !held {
            return;
        }
        if lifted.is_empty() {
            crate::wake_signal::wake("store-sync pulled a change in queue/");
        } else {
            crate::ask::sys::dispatch_release_wake(&format!(
                "store-sync pulled a hold release: {}",
                lifted.replace('\n', " ")
            ));
        }
    }

    /// A pull that changed settings/overrides reloads the units it tunes.
    fn reload_on_pull(&self, base: &str) {
        if self.ctx.name != "agent"
            || base.is_empty()
            || self.ok(&["diff", "--quiet", base, "HEAD", "--", "settings/overrides"])
        {
            return;
        }
        let Some(a) = crate::which("agentctl") else {
            return;
        };
        let mut c = Command::new(a);
        c.args(["reload", "--if-stale"]);
        if quiet(c) != 0 {
            self.log("WARN: settings/overrides changed and agentctl reload --if-stale failed; run it by hand");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_race_costs_no_round_until_the_bound_passes() {
        assert_eq!(next_stuck(0, true, false), 0);
        assert_eq!(next_stuck(0, false, false), 1);
        assert_eq!(next_stuck(0, true, true), TRIES - 1);
        assert_eq!(next_stuck(TRIES - 1, false, true), TRIES);
    }

    #[test]
    fn a_race_is_a_push_refused_because_the_remote_moved() {
        assert!(lost_race(
            " ! [rejected]        HEAD -> master (fetch first)"
        ));
        assert!(lost_race(
            " ! [remote rejected] HEAD -> master (incorrect old value provided)"
        ));
        assert!(lost_race(
            "error: cannot lock ref 'refs/heads/master': is at 0a1b but expected 2c3d"
        ));
        assert!(!lost_race(
            " ! [remote rejected] HEAD -> master (pre-receive hook declined)"
        ));
    }

    #[test]
    fn the_cgroup_is_the_unified_line() {
        assert_eq!(
            cgroup("1:x:/a\n0::/system.slice/some.service\n"),
            Some("/system.slice/some.service")
        );
        assert_eq!(cgroup(""), None);
    }
}
