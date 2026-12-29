//! Which runs one ledger pass asks for: its cap, its time and each owner's GitHub budget.

use super::Opts;
use crate::junit::PickRun;

/// Whether a pass asks for its next run.
#[derive(PartialEq)]
pub enum Turn {
    Ask,
    /// Its owner's budget is spent.
    Skip,
    Capped,
    OutOfTime,
}

/// What a pass has spent so far, against its limits.
pub struct Turns {
    cap: usize,
    until: Option<std::time::Instant>,
    asked: usize,
    spent: Vec<String>,
}

impl Turns {
    pub fn new(opts: &Opts) -> Turns {
        Turns {
            cap: opts.cap,
            until: opts.until,
            asked: 0,
            spent: vec![],
        }
    }

    fn owner(run: &PickRun) -> &str {
        run.repo.split('/').next().unwrap_or_default()
    }

    pub fn next(&mut self, run: &PickRun) -> Turn {
        if run.store.is_none() && self.spent.iter().any(|o| o == Self::owner(run)) {
            return Turn::Skip;
        }
        if self.asked == self.cap {
            return Turn::Capped;
        }
        if self.until.is_some_and(|t| std::time::Instant::now() >= t) {
            return Turn::OutOfTime;
        }
        self.asked += 1;
        Turn::Ask
    }

    pub fn deferred(&mut self, run: &PickRun) {
        self.spent.push(Self::owner(run).to_string());
    }
}
