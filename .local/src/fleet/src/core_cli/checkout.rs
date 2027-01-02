//! `agent-core checkout <verb>`: a checkout's unlanded work, one count or list at a time, by hand or
//! from a test. The rule is [`crate::checkout_work`]. `<super base>` is the default branch of the
//! superproject when `<dir>` is a submodule (empty for none).
//!
//! - `ahead-paths <dir> <base>`: the paths ahead of the base, one a line
//! - `unlanded <dir> <base> [<super base>]`: the count off both the base and the superproject's pin
//! - `pin <dir> [<super base>]`: the commit the superproject's base pins for the submodule `<dir>`
//! - `dirty <dir> <edited files> [<foreign>] [<base>]`: the session's dirty paths, one a line, less
//!   the untracked ones `<base>` ignores

use super::usage;
use crate::checkout_work as work;
use crate::print_lines;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let arg = |i: usize| a.get(i).copied().unwrap_or_default().to_string();
    let base_of = |i: usize| move |_: &str| arg(i);
    match a.as_slice() {
        ["ahead-paths", d, base] => print_lines(work::ahead_paths(d, base)),
        ["unlanded", d, base] | ["unlanded", d, base, _] => {
            println!("{}", work::unlanded(d, base, base_of(3)));
            0
        }
        ["pin", d] | ["pin", d, _] => print_lines(work::submodule_pin(d, base_of(2))),
        ["dirty", d, edited] | ["dirty", d, edited, _] | ["dirty", d, edited, _, _] => print_lines(
            work::dirty_paths(&work::worktrees(), d, edited, !arg(3).is_empty(), &arg(4)),
        ),
        _ => usage("checkout: ahead-paths, unlanded, pin or dirty, with their arguments"),
    }
}
