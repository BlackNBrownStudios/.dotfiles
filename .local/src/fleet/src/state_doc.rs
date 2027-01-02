//! The fleet's state document (agent_core::fleet_state) as this machine reads it: its stale age from
//! the conf and its writer. The verbs: `core_cli::state`.

use std::path::Path;
use std::process::Command;

use agent_core::fleet_state::{self, STALE_KEY};

/// The stale age, seconds; the complaint on `Err`.
pub fn stale_secs() -> Result<i64, String> {
    let local =
        fleet_base::checkout::local().map_err(|e| format!("{STALE_KEY} cannot be read: {e}"))?;
    fleet_state::stale_secs(&fleet_state::conf_path(&local))
}

/// One start of the state writer: FLEET_STATE_REFRESH when set, else the systemd unit.
pub fn start_writer() -> Result<(), String> {
    let (mut cmd, what) = match std::env::var("FLEET_STATE_REFRESH") {
        Ok(p) if !p.is_empty() => (Command::new(&p), p),
        _ => {
            let mut c = Command::new("systemctl");
            c.args(["--user", "start", fleet_state::SERVICE]);
            (
                c,
                format!("systemctl --user start {}", fleet_state::SERVICE),
            )
        }
    };
    if fleet_base::succeeds(&mut cmd) {
        Ok(())
    } else {
        Err(what)
    }
}

/// [`fleet_state::refresh`] with the writer, the clock and the conf's stale age, complaints on
/// stderr: whether the document at `file` is fresh and written at or after `since`.
pub fn refresh(file: &Path, since: i64) -> bool {
    fleet_state::refresh(
        file,
        since,
        fleet_state::stale_or_all(stale_secs()),
        &mut start_writer,
        &agent_core::now,
        &mut |m| eprintln!("{m}"),
    )
}
