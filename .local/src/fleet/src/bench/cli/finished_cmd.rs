//! `finished --now EPOCH --limits FILE --items FILE`: throughput --check's line over the done items
//! in FILE (bench/finished.rs), the limits being kpi_limits' object; exits 1 under
//! finished_items_day_min, 2 with no bar.

use super::{first_at, flags_only, objects_flag, print, whole, Fail};
use crate::bench::finished;
use crate::call::Call;

/// finished: its line; its code is the exit.
pub(super) fn op(c: &Call) -> Result<i32, Fail> {
    flags_only(c, &["--now", "--limits", "--items"])?;
    let (line, code) = finished::check(
        &objects_flag(c, "--items")?,
        &first_at(c, "--limits")?,
        whole(c, "--now")?,
    );
    print(&line)?;
    Ok(code)
}
