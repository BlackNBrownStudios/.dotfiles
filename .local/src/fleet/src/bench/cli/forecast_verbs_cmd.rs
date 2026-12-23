//! `new-forecast-scores --dir DIR --now EPOCH --horizon HOURS`: one score line for each forecast frozen
//! in DIR's forecasts.jsonl that resolved and has none in forecast-scores.jsonl (bench/forecast_verbs.rs).

use super::{flags_only, need, number, print, whole, Fail};
use crate::bench::forecast_verbs;
use fleet_base::call::Call;
use std::path::Path;

pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    if c.op != "new-forecast-scores" {
        return Ok(false);
    }
    flags_only(c, &["--dir", "--now", "--horizon"])?;
    let text = forecast_verbs::new_forecast_scores(
        Path::new(need(c, "--dir")?),
        whole(c, "--now")?,
        number(c, "--horizon")?,
    )
    .map_err(Fail::Read)?;
    print(&text)?;
    Ok(true)
}
