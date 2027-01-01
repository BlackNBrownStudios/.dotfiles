//! The overlay gate's GitHub calls, each under one guard, and why a failed one failed (ar-13238).

use std::path::Path;
use std::process::{Command, Stdio};

use crate::land::gate::ctx::{exit_why, run};
use crate::land::plumb::lastline;

/// A guard on one GitHub call for a CI build of agent-core: past it that build does not fit, and the refusal names it.
/// measured: the whole `fleet-bin` of run 53059022648 took about 144s (workstation, 2026-12-31, ar-6520) and is 227M
/// zipped in run 53076552208; agent-core alone is 3.7M gzipped.
const CI_TIMEOUT: &str = "120"; // mechanism: a guard on a hung call

/// `gh ARGS` under the guard, its stdout or why it failed.
pub(super) fn gh(args: &[&str]) -> Result<String, String> {
    gh_in(None, args)
}

/// [`gh`] with its temp files in TMP when given, a dir the caller removes.
pub(super) fn gh_in(tmp: Option<&Path>, args: &[&str]) -> Result<String, String> {
    #[cfg(test)]
    if let Some(r) = fleet_base::test_util::calls::answer("gh", &fleet_base::call::strs(args)) {
        return if r.rc == 0 {
            Ok(r.out)
        } else {
            Err(lastline(&format!("{}{}", r.out, r.err)).to_string())
        };
    }
    match run(gh_cmd(tmp, args).stdin(Stdio::null())) {
        (0, out, _) => Ok(out),
        (rc, out, err) => Err(gh_why(rc, &out, &err)),
    }
}

/// Why a guarded gh call that exited RC failed: a cut one names the guard, then the last line gh said, since the guard
/// and not that line ended it (ar-13238).
fn gh_why(rc: i32, out: &str, err: &str) -> String {
    if rc != 124 {
        return exit_why(rc, out, err);
    }
    let cut = format!("still running at its {CI_TIMEOUT}s guard, which ended it (exit 124)");
    match lastline(err).trim() {
        "" => cut,
        said => format!("{cut}; gh last said: {said}"),
    }
}

/// The guarded `gh ARGS` command, its TMPDIR set to TMP when given.
fn gh_cmd(tmp: Option<&Path>, args: &[&str]) -> Command {
    let mut cmd = Command::new("timeout");
    cmd.arg(CI_TIMEOUT).arg("gh").args(args);
    if let Some(tmp) = tmp {
        cmd.env("TMPDIR", tmp);
    }
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_download_command_sets_gh_s_tmpdir_to_the_dir_given() {
        let cmd = gh_cmd(
            Some(Path::new("/c/agent-land/overlay.9/tmp.11")),
            &["run", "download", "11"],
        );
        let env: Vec<_> = cmd.get_envs().collect();
        assert_eq!(
            env,
            [(
                std::ffi::OsStr::new("TMPDIR"),
                Some(std::ffi::OsStr::new("/c/agent-land/overlay.9/tmp.11"))
            )]
        );
        assert_eq!(gh_cmd(None, &["api", "x"]).get_envs().count(), 0);
    }

    #[test]
    fn a_gh_call_the_guard_cut_names_the_guard_and_gh_s_last_line_and_any_other_failure_its_own() {
        // ar-13238: three downloads the guard cut read as a gh that hung with no reason.
        let cut = "still running at its 120s guard, which ended it (exit 124)";
        assert_eq!(gh_why(124, "", ""), cut);
        assert_eq!(
            gh_why(124, "", "gh: this read waits 9s\n"),
            format!("{cut}; gh last said: gh: this read waits 9s")
        );
        assert_eq!(gh_why(1, "", "HTTP 502\n"), "HTTP 502");
    }
}
