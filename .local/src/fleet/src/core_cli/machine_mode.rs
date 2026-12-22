//! `agent-core machine-mode <verb>`: the machine mode in force and what its level scales
//! ([`agent_core::machine_mode`]), for `.local/lib/machine-mode.sh`'s level_scale (fleet-dispatch's
//! start limit); `mode` and `level` pin the lib's own bash read in `tests/unit/machine_level.bats`. MACHINE_MODE_MODES, MACHINE_MODE_LEVELS and
//! MACHINE_MODE_STATE name the files, as the lib passes them.
//!
//! - `mode`: the mode in force (the state file's, else the modes file's last row)
//! - `level`: that mode's level, mid when its row names none
//! - `scale KEY VALUE [KEY VALUE ...]`: each VALUE scaled by the level's factor for its KEY, on one
//!   line, space-separated; a level the levels file does not list scales nothing and says so on stderr
//!
//! Every verb exits 0; a bad call is the usage error.

use super::{print_lines, usage};
use agent_core::machine_mode;

pub fn run(args: &[String]) -> i32 {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let line = match a.as_slice() {
        ["mode"] => machine_mode::mode(),
        ["level"] => machine_mode::level(),
        ["scale", kv @ ..] if !kv.is_empty() && kv.len() % 2 == 0 => {
            let pairs: Vec<(&str, &str)> = kv.chunks(2).map(|p| (p[0], p[1])).collect();
            machine_mode::level_scale(&pairs).join(" ")
        }
        _ => return usage("machine-mode: mode, level, or scale KEY VALUE [KEY VALUE ...]"),
    };
    print_lines([line])
}

#[cfg(test)]
mod tests {
    fn code(a: &[&str]) -> i32 {
        super::run(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn a_bad_call_is_the_usage_error_before_any_read() {
        assert_eq!(code(&[]), crate::proc::EX_USAGE);
        assert_eq!(code(&["bogus"]), crate::proc::EX_USAGE);
        assert_eq!(code(&["mode", "x"]), crate::proc::EX_USAGE);
        assert_eq!(code(&["level", "x"]), crate::proc::EX_USAGE);
        assert_eq!(code(&["scale"]), crate::proc::EX_USAGE);
        assert_eq!(code(&["scale", "DISPATCH_MAX_LOAD"]), crate::proc::EX_USAGE);
        assert_eq!(code(&["scale", "A", "1", "B"]), crate::proc::EX_USAGE);
    }
}
