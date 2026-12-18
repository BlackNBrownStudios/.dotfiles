//! fleet-shepherd's core in Rust: the lease, the log, the say verb and the acting samples a check
//! runs (budget, PR park, takeover, close, shared reds, settle), and the read verbs (stats, stuck,
//! passes, budget) the front runs and hub-core calls in process (stats). The bash entry and its
//! unported libs (check.sh, pass.sh) reach the core through `fleet-shepherd store <op>` (cli),
//! one-line wrappers in the entry, until the check and the pass are ported.

mod budget;
pub mod cli;
mod close;
mod ledger;
mod rows;
mod say;
mod screen;
mod shared;
pub mod stats;
mod sys;
mod takeover;

use std::path::PathBuf;

/// What the entry holds in shell variables (the settings, the ledger, the pass's tmux place), as
/// `store` flags, since none of them is exported.
pub struct Ctx {
    pub ledger: PathBuf,
    pub state: PathBuf,
    /// `.local/bin` of the checkout: its `../lib` holds the bash libs, `../src/tmux` wind-down.sh.
    pub bin: PathBuf,
    pub lease_min: i64,
    pub idle_close_min: i64,
    pub takeover_min: i64,
    pub takeover_tries: i64,
    /// The four budgets as the settings write them, so a log line prints `$5`, not `$5.0`.
    pub budget_s: String,
    pub budget_m: String,
    pub budget_l: String,
    pub budget_usd: String,
    pub budget_extend: i64,
    pub quarantine: PathBuf,
    pub shared_project: String,
    pub server: String,
    pub session: String,
    pub window: String,
    /// Whether fleet-hosts.sh loads and reads its roster, read once per call (pane_lib).
    hosts: std::cell::OnceCell<bool>,
}

impl Ctx {
    pub fn lib(&self, name: &str) -> PathBuf {
        self.bin.join("../lib").join(name)
    }
}
