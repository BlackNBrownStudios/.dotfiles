//! The trainee ops the models report's bash still calls:
//!
//! - `trainee-pool`: the pool and floor lines of `fleet-dispatch trainee-pool`, read on stdin; exits 1
//!   with nothing printed when it has no floor.
//! - `nearest-promotion --kinds FILE`: the scorecard's nearest-promotion line, from `model-lane score
//!   --dry`'s output on stdin; a class whose kind FILE (kinds.json) bars to trainees is skipped.
//! - `trainee-pairs`: the rows of trainee_section's table, from models `--by lane` on stdin; exits 1
//!   with nothing printed when no pair ran in lane trainee.
//!
//! The report itself is gathered and counted in process (`native::models_in`).

use super::{flags_only, need, print, stdin_value, text_of, Fail};
use crate::bench::models;
use crate::call::Call;

/// The ops this file answers.
const OPS: [&str; 3] = ["trainee-pool", "nearest-promotion", "trainee-pairs"];

/// The models op's exit code (the trainee ops exit 1 with nothing to print), or None for an op
/// that is not one of these.
pub(super) fn op(c: &Call) -> Option<Result<i32, Fail>> {
    OPS.contains(&c.op.as_str()).then(|| run(c))
}

fn run(c: &Call) -> Result<i32, Fail> {
    match c.op.as_str() {
        "trainee-pool" => {
            flags_only(c, &[])?;
            return text_exit(models::trainee_pool(&stdin_value()?));
        }
        "nearest-promotion" => {
            flags_only(c, &["--kinds"])?;
            let kinds = crate::kinds::read_kinds(need(c, "--kinds")?);
            print(&crate::bench::promotion::nearest_promotion(
                &text_of(None)?,
                kinds.as_deref(),
            ))?;
        }
        "trainee-pairs" => {
            flags_only(c, &[])?;
            return text_exit(models::trainee_pairs(&stdin_value()?).map_err(Fail::Read)?);
        }
        op => return Err(Fail::Usage(format!("no op {op}"))),
    }
    Ok(0)
}

/// A trainee op's text, or exit 1 and nothing when it has none.
fn text_exit(t: Option<String>) -> Result<i32, Fail> {
    match t {
        Some(t) => print(&t).map(|()| 0),
        None => Ok(1),
    }
}
