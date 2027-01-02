//! The one way a test writes a fake program: [`write_exec`]. A crate's tests reach it through
//! agent-core's `fixtures` feature; fleet's through fleet-base's `fixtures`, which takes `exec_stub`
//! alone. tests/lint.sh rule 24 fails Rust test code that sets an exec mode itself.
#![allow(
    clippy::unwrap_used,
    reason = "test code behind a feature, which clippy's test exemption does not reach"
)]

use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

/// Set for the probe run alone: the guard [`script`] puts after the shebang exits 0 on it, so the
/// probe runs none of the stub's body.
const PROBE: &str = "EXEC_STUB_PROBE";

/// The file [`write_exec`] writes for the shell script `body`: `body` with the probe guard after its
/// `#!` line. Without [`PROBE`] set the guard does nothing, so the stub runs as `body` reads.
pub fn script(body: &str) -> String {
    let (shebang, rest) = body
        .split_once('\n')
        .filter(|(s, _)| s.starts_with("#!"))
        .unwrap_or_else(|| panic!("a stub body starts with a #! line: {body:?}"));
    format!("{shebang}\n[ -z \"${PROBE}\" ] || exit 0\n{rest}")
}

/// Write the shell script `body` to `path` as [`script`] (its directory made if missing), make it executable, and run it once with
/// [`PROBE`] set until its exec stops failing with ETXTBSY: another test's fork holds the write fd
/// until that child execs, an event no API reports, so the runs a test asserts on start after the
/// last writer is gone.
pub fn write_exec(path: &Path, body: &str) {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(path, script(body)).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    loop {
        match Command::new(path)
            .env(PROBE, "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Err(e) if e.kind() == ErrorKind::ExecutableFileBusy => std::thread::yield_now(),
            r => {
                let status = r.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                assert!(status.success(), "{}'s probe run: {status}", path.display());
                return;
            }
        }
    }
}
