//! The pass's scratch dir and its `store collect` child. collect runs in its own process group with
//! no stdin, so ending the group ends every process of the pass, its git and gh children too, before
//! the dir goes (nc-42: removing it under them left subshells running on into a removed dir). Under
//! fleet-state.service TMPDIR is the unit's RuntimeDirectory, which systemd removes on stop.

use std::fs::{DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use fleet_base::signals;

/// A directory of this pass's own (mode 0700, under TMPDIR), removed with all it holds on drop.
pub(in crate::sessions) struct Scratch(pub PathBuf);

impl Scratch {
    pub(in crate::sessions) fn new() -> Result<Scratch, String> {
        let ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("fleet-pass.{}.{ns}", std::process::id()));
        DirBuilder::new()
            .mode(0o700)
            .create(&dir)
            .map_err(|e| format!("pass: {}: {e}", dir.display()))?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `store collect` over the scratch dir, for `close_self` alone when it names a session: the rows, one
/// a line, with no newline at the end. `roster` is the pass's one read of the fleet roster. `fetch` (a tick)
/// makes it fetch before it reads git. Err names a pass that built no rows.
pub(super) fn collect(
    close_self: &str,
    scratch: &Path,
    roster: &str,
    fetch: bool,
) -> Result<String, String> {
    let said = |e: std::io::Error| format!("collect: {e}");
    let rows = scratch.join("rows");
    let mut cmd = Command::new(fleet_base::checkout::own_exe().map_err(said)?);
    cmd.args(["store", "collect", "--close-self", close_self, "--cache"])
        .arg(scratch)
        .env("FLEET_HOSTS_JSON", roster);
    if fetch {
        cmd.env("FLEET_FETCH", "1");
    }
    cmd.stdin(Stdio::null())
        .stdout(File::create(&rows).map_err(said)?)
        .process_group(0);
    let mut child = fleet_base::spawn(&mut cmd).map_err(said)?;
    let group = child.id();
    signals::end_on_signal(group as i32);
    let status = child.wait().map_err(said)?;
    if signals::caught().is_some() {
        reap_group(group);
    }
    signals::release_group();
    if !status.success() {
        return Err(format!("collect: {status}"));
    }
    let text = std::fs::read(&rows).map_err(said)?;
    Ok(String::from_utf8_lossy(&text)
        .trim_end_matches('\n')
        .to_string())
}

/// Wait for every process of the ended group to exit, so none still writes into the scratch dir when
/// it goes; bounded in case one ignores TERM (run-bats.sh reaps the same way).
fn reap_group(group: u32) {
    let group = group.to_string();
    let _ = crate::ask::sys::run(
        &["timeout", "10", "pidwait", "-g", &group],
        &crate::ask::sys::Opt::silent(),
    );
}
