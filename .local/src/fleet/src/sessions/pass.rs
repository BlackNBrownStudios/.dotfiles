//! What a store op takes from the pass (the entry's `pass_store` passes it all, whichever the op
//! reads): its caches, the row shard's mark, the PR store's and run ledger's reader, the landing
//! and gate settings, and the shared bash libs a rule still lives in. `unreadable` and
//! `blind_row<shard>` are core.sh's marks, so a pass a bash step started reads them.

use super::git::Base;
use super::prs_store::Labels;
use std::io::Write;
use std::path::Path;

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
    pub urgent_label: &'a str,
    /// pr-ci.sh, the one home of the CI verdict (CI_JQ) and the unstarted-job rule.
    pub ci_lib: &'a str,
    /// session-outcomes.sh, the one home of a checkout's PR-store key (so_checkout_store_key).
    pub so_lib: &'a str,
    /// The project map so_checkout_store_key reads (SO_PROJECT_MAP).
    pub map: &'a str,
    /// agent-merge-proof.sh, the reader of a default branch the forge does not name.
    pub merge_lib: &'a str,
    /// fleet-worker-panel.sh, the one home of a branch's ahead paths (ahead_paths).
    pub panel_lib: &'a str,
    /// Seconds a gh answer is reused across passes (FLEET_MAIN_TTL).
    pub ttl: u64,
    /// Seconds a default branch is reused across passes (FLEET_BASE_TTL).
    pub base_ttl: u64,
    /// Minutes a green PR may sit untouched and still be carried (FLEET_GREEN_IDLE_MIN).
    pub idle_min: i64,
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

    /// The row being built read a failed source, so tick keeps its last cells (core.sh blind_row).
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
            urgent: self.urgent_label,
            slot: self.slot_label,
        }
    }

    pub fn base(&self) -> Base<'_> {
        Base {
            cache: self.cache,
            main_cache: self.main_cache,
            ttl: self.base_ttl,
            merge_proof_lib: self.merge_lib,
        }
    }

    /// A pass cache file.
    pub fn file(&self, name: &str) -> std::path::PathBuf {
        Path::new(self.cache).join(name)
    }
}
