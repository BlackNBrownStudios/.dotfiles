//! The `fleet-dispatch store` ops over the live-session rule (crate::live_sessions); `--since` drops a
//! document generated before that epoch second:
//! live-counts --file F [--since T]   `{live, needs, working, dispatch, stalled}`; nothing for a missing, unreadable or stale document (pace.sh)
//! freed-items --file F [--since T]   one slug a line: the items whose session holds no slot and no run unit (pace.sh)

use super::op::{int, lines, Ops};
use crate::live_sessions::{counts, document, freed_items};
use fleet_base::call::{need, Call};
use fleet_base::json::Value;
use std::path::Path;

pub(super) const OPS: &Ops = &[
    ("live-counts", &["--file", "--since"], 0, |c| {
        lines(
            read(c)?
                .and_then(|d| counts(&d))
                .map(|v| v.to_json())
                .into_iter()
                .collect(),
        )
    }),
    ("freed-items", &["--file", "--since"], 0, |c| {
        lines(read(c)?.map(|d| freed_items(&d)).unwrap_or_default())
    }),
];

/// The document a call names, unless it is older than the call's `--since`.
fn read(c: &Call) -> Result<Option<Value>, String> {
    let since = c.flag("--since").map(|_| int(c, "--since")).transpose()?;
    Ok(document(Path::new(need(c, "--file")?), since))
}
