//! `worktrees --log FILE --now EPOCH --stale-h N [--check]`: worktrees_held's ledger lines over the
//! worktree-gc log in FILE, the roster being the fleet workers' names read in process (hosts::list,
//! as `agent-core hosts list` reads it; bench/worktrees.rs); `--check` prints its `unreadable:` line
//! and exits 2 when a roster host is dark or there is no roster, and prints nothing otherwise.

use super::{flags_only, need, print, whole, Fail};
use crate::bench::worktrees;
use crate::hosts::{self, Cfg};
use fleet_base::call::Call;
use std::path::Path;

pub(super) fn op(c: &Call) -> Result<i32, Fail> {
    flags_only(c, &["--log", "--now", "--stale-h", "--check"])?;
    let cfg = Cfg::from_env();
    let hosts: Vec<String> = hosts::list(&cfg, &cfg.group)
        .iter()
        .map(|h| h.at("name").text())
        .collect();
    let (t, h) = (whole(c, "--now")?, whole(c, "--stale-h")?);
    let rows = worktrees::rows(Path::new(need(c, "--log")?));
    if c.flag("--check").is_none() {
        print(&worktrees::ledger(&rows, &hosts, t, h))?;
        return Ok(0);
    }
    Ok(match worktrees::unreadable(&rows, &hosts, t, h) {
        Some(line) => print(&line).map(|()| 2)?,
        None => 0,
    })
}
