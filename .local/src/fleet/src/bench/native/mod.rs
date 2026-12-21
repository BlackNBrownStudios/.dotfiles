//! fleet-bench's native verbs, run by the front (`front::main_with`) instead of the bash entry. The
//! bash entry stays the home of every verb not listed in `VERBS`.

pub mod conf;
mod io;
mod ops;
mod reads;
mod reds;
mod verbs;

pub use ops::answer;
pub use verbs::VERBS;
