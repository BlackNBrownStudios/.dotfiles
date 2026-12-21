//! The pass's scratch dir and its `store collect` child. collect runs in its own process group with
//! no stdin, so ending the group ends every process of the pass, its git and gh children too, before
//! the dir goes (nc-42: removing it under them left subshells running on into a removed dir). Under
//! fleet-state.service TMPDIR is the unit's RuntimeDirectory, which systemd removes on stop.

use std::fs::{DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};

const SIGHUP: i32 = 1; // mechanism: the signal numbers Linux fixes
const SIGINT: i32 = 2; // mechanism: the signal numbers Linux fixes
const SIGTERM: i32 = 15; // mechanism: the signal numbers Linux fixes

/// The signal that asked this pass to stop, or 0.
static SIGNALLED: AtomicI32 = AtomicI32::new(0);
/// The collect group to end when one arrives, or 0.
static GROUP: AtomicI32 = AtomicI32::new(0);

extern "C" {
    fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
    fn kill(pid: i32, sig: i32) -> i32;
}

/// End the group with TERM, not KILL, so a git in the pass removes its lock files.
fn end_group() {
    let group = GROUP.load(Ordering::SeqCst);
    if group > 0 {
        // SAFETY: kill(2) takes two integers and is async-signal-safe.
        unsafe { kill(-group, SIGTERM) };
    }
}

extern "C" fn on_signal(sig: i32) {
    SIGNALLED.store(sig, Ordering::SeqCst);
    end_group();
}

/// Take HUP, INT and TERM: the pass notes the signal, ends its collect group and cleans up.
pub(super) fn trap() {
    for sig in [SIGHUP, SIGINT, SIGTERM] {
        // SAFETY: the handler only stores an atomic and calls kill(2).
        unsafe { signal(sig, on_signal) };
    }
}

pub(super) fn signalled() -> Option<i32> {
    Some(SIGNALLED.load(Ordering::SeqCst)).filter(|s| *s != 0)
}

/// A directory of this pass's own (mode 0700, under TMPDIR), removed with all it holds on drop.
pub(super) struct Scratch(pub PathBuf);

impl Scratch {
    pub(super) fn new() -> Result<Scratch, String> {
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

/// `store collect` with `flags`, its `--cache` the scratch dir: the rows, one a line, with no
/// newline at the end. `fetch` (a tick) makes it fetch before it reads git. Err names a pass that
/// built no rows.
pub(super) fn collect(
    flags: &[(String, String)],
    scratch: &Path,
    fetch: bool,
) -> Result<String, String> {
    let said = |e: std::io::Error| format!("collect: {e}");
    let rows = scratch.join("rows");
    let mut cmd = Command::new(std::env::current_exe().map_err(said)?);
    cmd.args(["store", "collect"]);
    for (flag, value) in flags {
        let value = match flag.as_str() {
            "--cache" => scratch.as_os_str(),
            _ => value.as_ref(),
        };
        cmd.arg(flag).arg(value);
    }
    if fetch {
        cmd.env("FLEET_FETCH", "1");
    }
    cmd.stdin(Stdio::null())
        .stdout(File::create(&rows).map_err(said)?)
        .process_group(0);
    let mut child = crate::spawn(&mut cmd).map_err(said)?;
    GROUP.store(child.id() as i32, Ordering::SeqCst);
    // A signal that landed before the group was known ends it here.
    if signalled().is_some() {
        end_group();
    }
    let status = child.wait().map_err(said)?;
    if signalled().is_some() {
        reap_group();
    }
    GROUP.store(0, Ordering::SeqCst);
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
fn reap_group() {
    let group = GROUP.load(Ordering::SeqCst).to_string();
    let _ = crate::ask::sys::run(
        &["timeout", "10", "pidwait", "-g", &group],
        &crate::ask::sys::Opt::silent(),
    );
}
