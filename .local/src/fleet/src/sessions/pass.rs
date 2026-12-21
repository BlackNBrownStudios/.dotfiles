//! What a store op takes from the pass (the entry's `pass_store` passes it all, whichever the op
//! reads): its caches, the row shard's mark, the PR store's and run ledger's reader, the landing
//! and gate settings, and the shared bash libs a rule still lives in. `unreadable` and
//! `blind_row<shard>` are the pass's marks (collect/), which core.sh's unreadable and tick read.

use super::git::Base;
use super::prs_store::Labels;
use std::io::Write;
use std::path::Path;

/// The label of a waiter seated ahead of claim order (gate-line.py URGENT), read for a held PR's
/// place in the queue (prs_store queue_place).
const URGENT_LABEL: &str = "landing-urgent"; // mechanism: gate-line.py's label name
/// Seconds a repo's default branch is reused across passes. It was one `gh repo view` per repo per
/// pass (287 of the 4,651 calls in the hour the budget ran out, 2026-11-13 05:35Z) for a name that
/// changes about never; the canonical remote's HEAD symref is the offline fallback either way.
const BASE_TTL_SECS: u64 = 3600; // mechanism: a cache age, not a policy

#[derive(Clone, Copy)]
pub struct Pass<'a> {
    pub cache: &'a str,
    pub main_cache: &'a str,
    pub shard: &'a str,
    /// schedules-sync, the PR store's and run ledger's reader.
    pub sync: &'a str,
    /// A close --self pass (CLOSE_SELF set): the store catches up before each repo's read.
    pub close_self: bool,
    pub gate_workflows: &'a str,
    pub gate_steps: &'a str,
    pub train_branch: &'a str,
    pub slot_label: &'a str,
    pub queue_label: &'a str,
    /// pr-ci.sh, the one home of the CI verdict (CI_JQ) and the unstarted-job rule.
    pub ci_lib: &'a str,
    /// The project map remote::checkout_store_key reads for the store's Forgejo host (SO_PROJECT_MAP).
    pub map: &'a str,
    /// fleet-worker-panel.sh, the one home of a branch's ahead paths (ahead_paths).
    pub panel_lib: &'a str,
    /// Seconds a gh answer is reused across passes (FLEET_MAIN_TTL).
    pub ttl: u64,
    /// The tag ERE of a board row that waits on a gate (plan-phases.sh BOARD_GATED_RE).
    pub gated_re: &'a str,
}

impl Pass<'_> {
    /// This pass could not read `what`, so the state document names it (core.sh unreadable).
    pub fn unreadable(&self, what: &str) {
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(Path::new(self.cache).join("unreadable"))
            .and_then(|mut f| writeln!(f, "{what}"));
    }

    /// The row being built read a failed source, so tick keeps its last cells (collect/row.rs build reads it).
    pub fn blind_row(&self) {
        let _ = std::fs::write(
            Path::new(self.cache).join(format!("blind_row{}", self.shard)),
            "",
        );
    }

    pub fn labels(&self) -> Labels<'_> {
        Labels {
            train: self.train_branch,
            queue: self.queue_label,
            urgent: URGENT_LABEL,
            slot: self.slot_label,
        }
    }

    pub fn base(&self) -> Base<'_> {
        Base {
            cache: self.cache,
            main_cache: self.main_cache,
            ttl: BASE_TTL_SECS,
        }
    }

    /// A pass cache file.
    pub fn file(&self, name: &str) -> std::path::PathBuf {
        Path::new(self.cache).join(name)
    }
}
