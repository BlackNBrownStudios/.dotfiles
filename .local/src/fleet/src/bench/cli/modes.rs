//! Batch mode evaluation for the bounded models stream.
use super::{flags_only, need, Fail};
use crate::{call::Call, runtypes::RunTypes};

pub(super) fn op(c: &Call) -> Result<bool, Fail> {
    match c.op.as_str() {
        "mode-annotate" => {
            flags_only(c, &["--run-types", "--mode"])?;
            let rt = RunTypes::load(need(c, "--run-types")?).map_err(Fail::Read)?;
            let code = rt.annotate(need(c, "--mode")?).map_err(Fail::Read)?;
            if code != 0 {
                return Err(Fail::Read(format!("mode-annotate: jq exited {code}")));
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}
