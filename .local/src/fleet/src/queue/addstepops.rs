//! The store op of an add's read other verbs share (addsteps.rs): an item's weight (weight_of). The add's own steps are one op, add-run
//! (addrun.rs).
//!
//! Exit: 0 done (one word on stdout); 64 a call.

use super::addops::map;
use super::addsteps;
use super::admitops::v;
use super::cli::QueueCall;
use fleet_base::call::Call;

/// The ops, each with whether it reads the hold world, and its own flags.
const OPS: [(&str, bool, &[&str]); 1] = [(
    "add-weight",
    false,
    &["--map", "--project", "--mode", "--phases"],
)];

/// The op `c` names, none when it is not one of these.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    if let Err(e) = c.owned_world(&OPS)? {
        return Some(Err(e));
    }
    Some(match c.op.as_str() {
        "add-weight" => {
            let reg = map(c);
            println!(
                "{}",
                addsteps::weight_of(
                    reg.as_ref(),
                    v(c, "--project"),
                    v(c, "--mode"),
                    v(c, "--phases")
                )
            );
            Ok(0)
        }
        _ => unreachable!("OPS lists every op"),
    })
}
