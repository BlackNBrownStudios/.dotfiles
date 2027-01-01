//! Whose turn it is: one sync at a time per clone (the sync lock, with a --now sync that finds another waiting
//! leaving its write to that one, ar-3191), a bulk pass's turn (bulk-want: flock keeps no turn order, and on
//! 2026-12-08 every 15-minute pass lost the lock to 80 s --now syncs, ar-8782), and the notes writers' locks a
//! merge holds (ar-10532).

use std::fs::{File, OpenOptions};
use std::time::Instant;

use agent_core::files::{flock_polled, Mode};

use super::engine::{Exit, Run, R};

/// A lock file opened for flock, made when missing.
fn open(p: &std::path::Path) -> std::io::Result<File> {
    OpenOptions::new().create(true).append(true).open(p)
}

/// Take the lock `f` now: false when another holder has it.
fn free(f: &File) -> std::io::Result<bool> {
    match f.try_lock() {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

impl Run {
    /// Take the sync lock, or end the run with 0: a --now sync that finds another --now sync waiting leaves
    /// its write to that one, which commits only once it holds the lock; a sync that waits past lock_wait leaves
    /// its write for the next one. A background --now sync first waits out the host's pace (`pace`), or leaves its
    /// write to the one waiting there. That comes before now-wait, so the waiter has not committed yet when a write
    /// leaves itself to it.
    pub fn sync_lock(&mut self) -> R {
        let io = |e: std::io::Error| {
            super::engine::die(&format!("cannot lock {}: {e}", self.ctx.sync_dir.display()))
        };
        let wait = if self.mode == "now" {
            if self.paced && !super::pace::wait_turn(&self.ctx) {
                return Err(Exit(0));
            }
            let f = open(&self.sync_file("now-wait")).map_err(io)?;
            if !free(&f).map_err(io)? {
                return Err(Exit(0));
            }
            Some(f)
        } else {
            None
        };
        let f = open(&self.sync_file("lock")).map_err(io)?;
        let f = match free(&f).map_err(io)? {
            true => f,
            false => {
                let mut next = "the next sync pushes this write";
                if self.mode == "bulk" {
                    let want = self.sync_file("bulk-want");
                    if agent_core::files::report_write(&want, std::fs::write(&want, "")) {
                        next = "the first sync through it carries this pass's paths";
                    }
                }
                let Some(f) = flock_polled(f, Mode::Exclusive, self.lock_wait).map_err(io)? else {
                    self.log(&format!(
                        "SKIP: another sync held the lock past {}s; {next}",
                        self.lock_wait
                    ));
                    return Err(Exit(0));
                };
                f
            }
        };
        self.sync_lock = Some(f);
        drop(wait);
        if self.mode == "now" && self.sync_file("bulk-want").exists() {
            self.log("BULK: a bulk pass asked for a turn (.sync/bulk-want); this --now sync commits every path");
            self.mode = "bulk";
            self.paths = vec![".".into()];
        }
        Ok(())
    }

    /// A bulk pass got its turn: no later --now sync needs to carry its paths.
    pub fn bulk_done(&self) {
        if self.mode == "bulk" {
            let _ = std::fs::remove_file(self.sync_file("bulk-want"));
        }
    }

    /// Hold every notes-cli write lock over vault files for a merge, waiting up to lock_wait in all; false when
    /// one stays busy past it. All at once or none: a lock found busy drops the rest while it is waited for, so a
    /// writer that holds one and wants another is never deadlocked.
    pub fn write_lock(&mut self) -> bool {
        let end = Instant::now() + std::time::Duration::from_secs(self.lock_wait);
        let mut files = Vec::new();
        for p in &self.write_locks {
            let made = p
                .parent()
                .is_none_or(|d| std::fs::create_dir_all(d).is_ok());
            match open(p) {
                Ok(f) if made => files.push(f),
                _ => return false,
            }
        }
        loop {
            let busy = files.iter().position(|f| f.try_lock().is_err());
            let Some(i) = busy else {
                self.held = files;
                return true;
            };
            for f in &files {
                let _ = f.unlock();
            }
            let left = end.saturating_duration_since(Instant::now()).as_secs();
            let Ok(dup) = files[i].try_clone() else {
                return false;
            };
            if left == 0 || !matches!(flock_polled(dup, Mode::Exclusive, left), Ok(Some(_))) {
                return false;
            }
        }
    }

    /// Drop the write locks.
    pub fn write_unlock(&mut self) {
        self.held.clear();
    }
}
