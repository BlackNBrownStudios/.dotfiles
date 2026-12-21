//! fleet-bench's native verbs, run by the front (`front::main_with`) instead of the bash entry. The
//! bash entry stays the home of every verb not listed in `VERBS`.

mod board_links;
mod chain_run;
pub mod conf;
mod epics_run;
mod io;
mod ops;
mod prs;
mod reads;
mod reds;
mod review;
mod throughput_run;
mod verbs;

pub use ops::answer;
pub use reads::lease;
pub use verbs::VERBS;
