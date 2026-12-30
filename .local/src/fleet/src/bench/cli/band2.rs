//! Plan P148's ops: the jq and awk of one depth-2 or depth-3 fleet-bench function each (core,
//! findings, reds, review, scorecard), whose callers do the reads. The logic lives in its domain
//! module; an arm reads the flags and stdin and prints. A jq that ran once per input value runs
//! once per value on stdin here, so empty stdin prints nothing, as jq did.

use super::{flags_only, print_lines, stdin_values, values_of, Call, Fail};
use crate::bench::outcomes;
use crate::bench::scorecard::stats;

/// The ops; false for an op that is not one.
pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "outcomes-latest" => {
            flags_only(c, &[])?;
            let rows = stdin_values()?
                .iter()
                .map(outcomes::latest)
                .collect::<Result<Vec<_>, _>>();
            print_lines(&rows.map_err(Fail::Read)?)?;
        }
        "bench-stats" => {
            flags_only(c, &["--stats", "--ci"])?;
            let (w, ci) = (values_of(c, "--stats")?, values_of(c, "--ci")?);
            print_lines(&stats::bench_stats(&w, ci).map_err(Fail::Read)?)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
