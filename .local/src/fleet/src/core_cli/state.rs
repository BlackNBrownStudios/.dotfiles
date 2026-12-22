//! `agent-core state <verb>`: the state document fleet-state-doc.sh read (agent_core::fleet_state).
//!
//! - `file`: the state document's path. `stale-secs`: its stale age from state.conf, -1 with the
//!   complaint on stderr when the conf has no number. `rows FILE NOW`: the session rows, one
//!   compact JSON object a line, exit 1 when the document is missing, corrupt or stale (stderr says which).
//! - `refresh FILE [SINCE]`: start fleet-state.service (FLEET_STATE_REFRESH, one executable,
//!   overrides it) until the document is fresh and written at or after SINCE, two starts at most.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use agent_core::fleet_state::{self, STALE_KEY};
use agent_core::{paths, vocab};

use super::{print_lines, usage};

/// `state.conf`: FLEET_STATE_CONF, else `.config/fleet-sessions/state.conf` of the checkout whose
/// `.local/lib` this binary sits beside, resolved through any link as the shared lib resolved itself.
pub fn state_conf() -> Result<PathBuf, String> {
    if let Some(p) = paths::env_path("FLEET_STATE_CONF") {
        return Ok(p);
    }
    let lib = fleet_base::checkout::local()?
        .join("lib")
        .canonicalize()
        .map_err(|e| format!("cannot resolve the shared lib dir: {e}"))?;
    let root = lib
        .ancestors()
        .nth(2)
        .ok_or("the shared lib dir has no checkout above it")?;
    Ok(root.join(".config/fleet-sessions/state.conf"))
}

/// The stale age, seconds; the complaint on `Err`.
pub fn stale_secs() -> Result<i64, String> {
    let conf = state_conf().map_err(|e| format!("{STALE_KEY} cannot be read: {e}"))?;
    fleet_state::stale_secs(&conf)
}

/// [`stale_secs`], or -1 (every document stale) with the complaint on stderr.
fn stale_or_unset() -> i64 {
    stale_secs().unwrap_or_else(|e| {
        eprintln!("{e}");
        -1
    })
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
    match fleet_base::status(&mut cmd) {
        Ok(s) if s.success() => Ok(()),
        _ => Err(what),
    }
}

/// [`fleet_state::refresh`] with the writer, the clock and the conf's stale age, complaints on
/// stderr: whether the document at `file` is fresh and written at or after `since`.
pub fn refresh(file: &Path, since: i64) -> bool {
    fleet_state::refresh(
        file,
        since,
        stale_or_unset(),
        &mut start_writer,
        &agent_core::now,
        &mut |m| eprintln!("{m}"),
    )
}

pub(super) fn run(args: &[String]) -> i32 {
    let Some((verb, rest)) = args.split_first() else {
        return usage("state: no verb");
    };
    match (verb.as_str(), rest) {
        ("file", []) => print_lines([vocab::fleet_state_file().display().to_string()]),
        ("stale-secs", []) => {
            print!("{}", stale_or_unset());
            let _ = std::io::stdout().flush();
            0
        }
        ("rows", [file, now]) => {
            let Ok(now) = now.parse::<i64>() else {
                return usage("state rows FILE NOW: NOW is epoch seconds");
            };
            match fleet_state::fresh(Path::new(file), now, stale_or_unset(), fleet_state::TIMER) {
                Err(why) => {
                    eprintln!("{why}");
                    1
                }
                Ok(doc) => print_lines(
                    doc.sessions()
                        .unwrap_or_default()
                        .iter()
                        .map(|r| r.to_string()),
                ),
            }
        }
        ("refresh", [file, since @ ..]) if since.len() <= 1 => {
            let since = match since.first().map(|s| s.parse::<i64>()) {
                None => 0,
                Some(Ok(n)) => n,
                Some(Err(_)) => return usage("state refresh FILE [SINCE]: SINCE is epoch seconds"),
            };
            i32::from(!refresh(Path::new(file), since))
        }
        _ => usage(&format!("state {verb}: unknown verb or wrong arguments")),
    }
}
