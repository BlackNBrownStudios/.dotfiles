//! The overlay gate's GitHub calls, each under one guard, and why a failed one failed (ar-13238).

use std::ffi::OsStr;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::gh_wrap::SHARE_ENV;
use crate::land::gate::ctx::{exit_why, run};
use crate::land::plumb::lastline;
use fleet_base::clock;

/// A guard on one GitHub call for a CI build of agent-core: past it that build does not fit, and the refusal names it.
/// measured: the whole `fleet-bin` of run 53059022648 took about 144s (workstation, 2026-12-31, ar-6520) and is 227M
/// zipped in run 53076552208; agent-core alone is 3.7M gzipped.
const CI_TIMEOUT: &str = "120"; // mechanism: a guard on a hung call

/// `gh ARGS` under the guard, its stdout or why it failed.
pub(super) fn gh(args: &[&str]) -> Result<String, String> {
    gh_with(None, args)
}

/// [`gh`] for a read every landing makes: an answer another process got up to SECS seconds ago will do.
pub(super) fn gh_aged(secs: u64, args: &[&str]) -> Result<String, String> {
    gh_with(Some((SHARE_ENV, secs.to_string().as_ref())), args)
}

/// [`gh`] with its temp files in TMP, a dir the caller removes.
pub(super) fn gh_in(tmp: &Path, args: &[&str]) -> Result<String, String> {
    gh_with(Some(("TMPDIR", tmp.as_os_str())), args)
}

/// [`gh`] with ENV set for it when given.
fn gh_with(env: Option<(&str, &OsStr)>, args: &[&str]) -> Result<String, String> {
    #[cfg(test)]
    let (rc, out, err) =
        match fleet_base::test_util::calls::answer("gh", &fleet_base::call::strs(args)) {
            Some(r) => (r.rc, r.out, r.err),
            None => run(gh_cmd(env, args).stdin(Stdio::null())),
        };
    #[cfg(not(test))]
    let (rc, out, err) = run(gh_cmd(env, args).stdin(Stdio::null()));
    if rc == 0 {
        return Ok(out);
    }
    Err(gh_why(rc, &out, &err, crate::gh_wrap::limited_until))
}

/// Why a guarded gh call that exited RC failed: a cut one names the guard, then the last line gh said, since the guard
/// and not that line ended it (ar-13238). One cut with no word, while the wrapper marks a GitHub rate limit (LIMITED, read
/// only then), is held until that reset (ar-13251).
fn gh_why(rc: i32, out: &str, err: &str, limited: impl FnOnce() -> Option<i64>) -> String {
    if rc != 124 {
        return exit_why(rc, out, err);
    }
    let cut = format!("still running at its {CI_TIMEOUT}s guard, which ended it (exit 124)");
    let said = lastline(err).trim();
    if !said.is_empty() {
        return format!("{cut}; gh last said: {said}");
    }
    match out.trim().is_empty().then(limited).flatten() {
        Some(reset) => format!(
            "{cut}, while GitHub is marked rate limited until {} (in {} min), which its wait likely ran into; re-run agent-land after it, or at once if that passes",
            clock::local_clock(reset),
            (reset - clock::now() + 59) / 60
        ),
        None => cut,
    }
}

/// The guarded `gh ARGS` command, with ENV set for it when given.
fn gh_cmd(env: Option<(&str, &OsStr)>, args: &[&str]) -> Command {
    let mut cmd = Command::new("timeout");
    cmd.arg(CI_TIMEOUT).arg("gh").args(args);
    cmd.envs(env);
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_download_command_sets_gh_s_tmpdir_to_the_dir_given() {
        let cmd = gh_cmd(
            Some(("TMPDIR", "/c/agent-land/overlay.9/tmp.11".as_ref())),
            &["run", "download", "11"],
        );
        let env: Vec<_> = cmd.get_envs().collect();
        assert_eq!(
            env,
            [(
                OsStr::new("TMPDIR"),
                Some(OsStr::new("/c/agent-land/overlay.9/tmp.11"))
            )]
        );
        assert_eq!(gh_cmd(None, &["api", "x"]).get_envs().count(), 0);
    }

    #[test]
    fn a_gh_call_the_guard_cut_names_the_guard_and_gh_s_last_line_and_any_other_failure_its_own() {
        // ar-13238: three downloads the guard cut read as a gh that hung with no reason.
        let cut = "still running at its 120s guard, which ended it (exit 124)";
        assert_eq!(gh_why(124, "", "", || None), cut);
        let reset = clock::now() + 1800;
        let held = gh_why(124, "", "", || Some(reset));
        assert!(held.starts_with(&format!(
            "{cut}, while GitHub is marked rate limited until "
        )));
        assert_eq!(
            gh_why(124, "", "gh: this read waits 9s\n", || Some(reset)),
            format!("{cut}; gh last said: gh: this read waits 9s")
        );
        assert_eq!(gh_why(1, "", "HTTP 502\n", || Some(reset)), "HTTP 502");
    }
}
