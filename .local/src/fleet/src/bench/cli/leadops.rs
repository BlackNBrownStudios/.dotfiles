//! The oldest open request on the board.
//!
//! - `oldest-requested --now EPOCH`: the board feed on stdin, its oldest open `#requested` agent
//!   row as compact `{project, id, since, h}`; nothing when there is none.

use super::{flags_only, print, stdin_values, whole, Fail};
use crate::bench::oldest_request;
use fleet_base::call::Call;

/// Runs oldest-requested; false for any other op.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "oldest-requested" => oldest_cmd(c)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// oldest-requested: the oldest open request of each board feed on stdin.
fn oldest_cmd(c: &Call) -> Result<(), Fail> {
    flags_only(c, &["--now"])?;
    let t = whole::<i64>(c, "--now")?;
    let rows = oldest_request::oldest(&stdin_values()?, t).map_err(Fail::Read)?;
    print(&rows.iter().map(|r| r.to_json() + "\n").collect::<String>())
}
