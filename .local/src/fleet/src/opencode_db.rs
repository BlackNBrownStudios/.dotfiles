//! The one read of an opencode DB (`opencode.db`, the sessions opencode writes), for the outcome rows
//! (session_outcomes' headless lines) and a run's end (fleet-dispatch's runend).

use crate::ask::sys::{run, Opt};

/// How long sqlite waits out a writer's lock. measured: 52 of 1841 reads of a running lane's DB hit
/// one, the longest spell 45 ms (2026-12-22); with this wait none of 1841 did.
const BUSY: &str = ".timeout 5000";

/// `query`'s rows in `db` as sqlite3's JSON text, empty for no row. The one read of an opencode DB:
/// it waits out a writer's lock, and one it cannot read is an error, never no rows.
pub fn read(db: &str, query: &str) -> Result<String, String> {
    let got = run(
        &["sqlite3", "-readonly", "-cmd", BUSY, "-json", db, query],
        &Opt {
            capture_err: true,
            ..Opt::default()
        },
    );
    if !got.ok() {
        return Err(match got.err.trim() {
            "" => format!("sqlite3 exited {}", got.code),
            e => e.to_string(),
        });
    }
    Ok(got.out)
}
