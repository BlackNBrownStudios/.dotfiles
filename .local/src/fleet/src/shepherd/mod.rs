//! fleet-shepherd's core in Rust: the lease, the log, the say verb and the acting samples a check
//! runs (budget, PR park, takeover, close, shared reds, settle), and the read verbs (stats, stuck,
//! passes, budget) the front runs and hub-core calls in process (stats), the due lines a check
//! raises (due, checks, infra, ghost), and the check itself with its receipts, skips and routing
//! table (check, receipts, routes), and the run that scores the last pass and starts the next in
//! its tmux pane (pass, launch, score), the ledger of nudges, closes and labels (marks) and the
//! human's requests a rundown opens with (requests). cli is the verb switch; conf reads the context every verb
//! but help and the read verbs runs on.

mod budget;
pub(crate) mod capacity;
mod check;
mod checks;
pub mod cli;
pub use budget::size_of;
mod close;
mod conf;
pub(crate) use rows::kept;
mod due;
mod ghost;
pub(crate) mod infra;
mod launch;
mod ledger;
pub mod marks;
mod pass;
mod receipts;
mod requests;
mod routes;
pub(crate) mod rows;
mod say;
mod score;
mod screen;
mod shared;
pub mod stats;
pub(crate) mod sys;
mod takeover;

use std::path::PathBuf;

/// The settings, the stores and the pass's tmux place a verb runs on (conf.rs `Ctx::load`).
pub struct Ctx {
    /// The runner's name (AGENTCTL_NAME, else shepherd): its outcome, cost lines and messages.
    pub name: String,
    pub ledger: PathBuf,
    pub state: PathBuf,
    /// `.local/bin` of the checkout: its `../lib` holds the bash libs, `../src/tmux` wind-down.sh.
    pub bin: PathBuf,
    pub lease_min: i64,
    pub idle_close_min: i64,
    pub takeover_min: i64,
    pub takeover_tries: i64,
    pub budget_extend: i64,
    pub quarantine: PathBuf,
    pub shared_project: String,
    pub server: String,
    pub session: String,
    pub window: String,
    /// The due lines' thresholds (minutes, the ghost age in hours) and claude-acct park's files.
    pub needs_nudge_min: i64,
    pub limit_idle: i64,
    pub landing_wait_min: i64,
    pub critical_min: i64,
    pub ghost_age_h: i64,
    pub parked_dir: PathBuf,
    /// The receipts' minutes: DEBOUNCE between passes (and past an owed line's grace for one that
    /// is not urgent), the tick slack the debounce allows, and how
    /// long a skip lasts. The routing table the check routes its lines by.
    pub debounce_min: i64,
    pub tick_slack_min: i64,
    pub skip_max_min: i64,
    pub functions: PathBuf,
    /// A pass still working this long with no human on it is STALLED; seconds a check waits on the
    /// run lock and pass_cost on agent-usage; the directory the pass pane starts in.
    pub pass_max_min: i64,
    pub check_wait: i64,
    pub usage_wait: i64,
    pub pass_cwd: PathBuf,
}

impl Ctx {
    pub fn libs(&self) -> PathBuf {
        self.bin.join("../lib")
    }

    pub fn lib(&self, name: &str) -> PathBuf {
        self.libs().join(name)
    }

    /// Run `f` on this ledger's claims (marks.rs).
    fn marks<T>(&self, f: impl FnOnce(&marks::Ledger) -> T) -> T {
        f(&marks::Ledger {
            dir: &self.ledger,
            closed: &self.ledger.join(".closed"),
            nudges: &self.ledger.join("nudges.jsonl"),
            labels: &self.ledger.join("labels"),
            state: &self.state,
        })
    }
}
