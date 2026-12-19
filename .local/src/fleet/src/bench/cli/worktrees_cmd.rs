//! `worktrees --log FILE --hosts JSON --now EPOCH --stale-h N [--check]`: worktrees_held's ledger
//! lines over the worktree-gc log in FILE, the roster being fleet_hosts' names as a JSON array
//! (bench/worktrees.rs); `--check` prints its `unreadable:` line and exits 2 when a roster host is
//! dark or there is no roster, and prints nothing otherwise.

use super::{flags_only, json_flag, need, print, whole, Fail};
use crate::bench::worktrees;
use crate::call::Call;
use std::path::Path;

pub(super) fn op(c: &Call) -> Result<i32, Fail> {
    flags_only(c, &["--log", "--hosts", "--now", "--stale-h", "--check"])?;
    let hosts: Vec<String> = json_flag(c, "--hosts")?
        .items()
        .iter()
        .filter_map(|h| h.as_str().map(String::from))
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
