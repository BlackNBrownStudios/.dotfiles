//! The store ops of an add's reads other verbs share (addsteps.rs): the project a name is filed under
//! (project_resolve) and an item's weight (weight_of). The add's own steps are one op, add-run
//! (addrun.rs).
//!
//! Exit: 0 done (one word on stdout); 1 the op's own no (a project nothing resolves); 64 a call.

use super::addops::{map, map_file};
use super::addsteps;
use super::admitops::v;
use super::cli::EX_NO;
use crate::call::Call;
use project_map::Registry;

/// The ops, each with whether it reads the hold world, and its own flags.
const OPS: [(&str, bool, &[&str]); 2] = [
    ("project-resolve", false, &["--map"]),
    (
        "add-weight",
        false,
        &["--map", "--project", "--mode", "--phases"],
    ),
];

/// `project-resolve <name>`: the project an item under that name is filed under, exit 1 for none.
fn op_project_resolve(c: &Call) -> Result<i32, String> {
    let reg: Option<Registry> = map(c);
    Ok(
        match addsteps::project_resolve(&map_file(c), reg.as_ref(), c.word(0, "a project")?) {
            Some(p) => {
                println!("{p}");
                0
            }
            None => EX_NO,
        },
    )
}

/// The op `c` names, none when it is not one of these.
pub fn op(c: &Call) -> Option<Result<i32, String>> {
    if let Err(e) = c.owned_world(&OPS)? {
        return Some(Err(e));
    }
    Some(match c.op.as_str() {
        "project-resolve" => op_project_resolve(c),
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
