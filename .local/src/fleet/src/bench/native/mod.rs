//! fleet-bench's native verbs, run by the front (`front::main_with`) instead of the bash entry. The
//! bash entry stays the home of every verb not listed in `VERBS`.

mod board_links;
mod chain_run;
mod chain_verbs;
pub mod conf;
mod epics_run;
mod io;
mod ops;
mod plan_links;
mod prs;
mod reads;
mod reds;
mod release;
mod review;
mod throughput_run;
mod verbs;

pub(super) use io::time_arg;
pub use ops::answer;
pub use plan_links::plan_notes;
pub use release::release_notes;
pub use verbs::VERBS;
