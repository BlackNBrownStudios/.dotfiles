//! `agent-core checkout <verb>`: a checkout's unlanded work, for the bash that reads it where the
//! checkout is (a fleet worker's panel, `wp_git` in `.local/lib/fleet-worker-panel.sh`). The rule is
//! [`crate::checkout_work`]. `<super base>` is the default branch of the superproject when `<dir>` is
//! a submodule (empty for none): the caller reads it, as a worker and a pass read it differently.
//!
//! - `work <dir> <base> <super base> [<foreign>]`, the edited files on stdin one per line:
//!   `{"ahead": N, "ahead_paths": [...], "dirty": [...]}`, the paths only for an ahead of 1 to 100
//! - `ahead-paths <dir> <base>`: the paths ahead of the base, one a line
//! - `unlanded <dir> <base> [<super base>]`: the count off both the base and the superproject's pin
//! - `pin <dir> [<super base>]`: the commit the superproject's base pins for the submodule `<dir>`
//! - `dirty <dir> <edited files> [<foreign>] [<base>]`: the session's dirty paths, one a line, less
//!   the untracked ones `<base>` ignores

use super::{print_lines, usage};
use crate::checkout_work::{self as work, Work};
use fleet_base::json::Value;

/// The most ahead paths a panel row carries: superseded_here needs them for a draft branch, and a stale
/// clone far behind its base would ship thousands a row. Past it the list is empty, which holds the branch.
const AHEAD_PATHS_MAX: usize = 100; // limit(size): bounds one row's size, no work waits on it

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let arg = |i: usize| a.get(i).copied().unwrap_or_default().to_string();
    let base_of = |i: usize| move |_: &str| arg(i);
    match a.as_slice() {
        ["work", _, _, _] | ["work", _, _, _, _] => {
            let w = work::work(
                &arg(1),
                &arg(2),
                base_of(3),
                &fleet_base::stdin(),
                !arg(4).is_empty(),
                AHEAD_PATHS_MAX,
            );
            println!("{}", work_json(&w).to_json());
            0
        }
        ["ahead-paths", d, base] => print_lines(work::ahead_paths(d, base)),
        ["unlanded", d, base] | ["unlanded", d, base, _] => {
            println!("{}", work::unlanded(d, base, base_of(3)));
            0
        }
        ["pin", d] | ["pin", d, _] => print_lines(work::submodule_pin(d, base_of(2))),
        ["dirty", d, edited] | ["dirty", d, edited, _] | ["dirty", d, edited, _, _] => print_lines(
            work::dirty_paths(&work::worktrees(), d, edited, !arg(3).is_empty(), &arg(4)),
        ),
        _ => usage("checkout: work, ahead-paths, unlanded, pin or dirty, with their arguments"),
    }
}

fn work_json(w: &Work) -> Value {
    let strs = |v: &[String]| Value::Arr(v.iter().map(|s| Value::Str(s.clone())).collect());
    Value::obj(vec![
        ("ahead", Value::Num(w.ahead as f64)),
        ("ahead_paths", strs(&w.ahead_paths)),
        ("dirty", strs(&w.dirty)),
    ])
}
