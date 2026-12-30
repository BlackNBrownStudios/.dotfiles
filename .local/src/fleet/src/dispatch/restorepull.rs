//! The P235 part of the fleet-dispatch switch-over (P295, branch `port/dispatch-switch`): lib/restore.sh and lib/fill.sh.
//!
//! Signatures only. Each `pub fn` is the bash function of the same name, its arguments the bash's
//! positional ones, its answer the bash's stdout (`Result<String, _>`) or its exit code (`Result<i32, _>`).
//! Only the functions another part calls are here; the part adds its own as it ports them. The doc line
//! of each names the bash it replaces and the parts that call it, so the part deletes that bash in the
//! same commit and a caller on the branch calls this, never the bash. A thin store-op wrapper another
//! part calls is not here: its Rust twin is the op's own function (the call map in the plan lists them).

use super::switch::{stub, Pass};

stub! {
/// lib/fill.sh:55 `cmd_fill`; called by P239 (main).
"P235" cmd_fill(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/fill.sh:66 `cmd_pull_after`; called by P239 (main).
"P235" cmd_pull_after(_pass: &mut Pass, _rest: &[&str]) -> Result<i32, String> }

stub! {
/// lib/restore.sh:126 `cmd_restore`; called by P239 (main).
"P235" cmd_restore(_pass: &mut Pass, _arg1: &str, _arg2: &str) -> Result<i32, String> }

stub! {
/// lib/fill.sh:51 `fill_day`; called by P237 (early_promote).
"P235" fill_day(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/fill.sh:53 `judge_once`; called by P239 (main).
"P235" judge_once(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/fill.sh:16 `promote`; called by P238, P239 (cmd_run, main, promote_feed, provider_hold_scan, starved_run).
"P235" promote(_pass: &mut Pass, _arg1: &str, _arg2: &str, _arg3: &str, _arg4: &str, _arg5: &str) -> Result<String, String> }

stub! {
/// lib/fill.sh:52 `promote_ready`; called by P239 (main).
"P235" promote_ready(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/fill.sh:112 `pull_closed_after`; called by P238 (cmd_run).
"P235" pull_closed_after(_pass: &mut Pass) -> Result<i32, String> }

stub! {
/// lib/fill.sh:128 `take_approved_rows`; called by P238 (cmd_run).
"P235" take_approved_rows(_pass: &mut Pass) -> Result<i32, String> }
