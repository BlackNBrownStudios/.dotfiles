//! Whether a red item's own watch still holds its close, by the state files the Sentinel loop writes: no probe runs.

use super::{json_errored, json_watch, quarantine, route_owned, Progs};
use fleet_base::json::Value;
use std::path::Path;

/// Progs where triage routes no watch and the loop quarantines none.
#[cfg(test)]
pub(crate) struct NoRoutes;

#[cfg(test)]
impl Progs for NoRoutes {
    fn on_path(&self, _: &str) -> bool {
        true
    }
    fn run(&self, _: &str, _: &[&str], _: bool) -> (i32, String) {
        (1, String::new())
    }
    fn failed_units(&self) -> Option<String> {
        None
    }
}

/// ITEM is a red watch item whose close its own watch still holds ([`watch_close_held`]): it waits on that reading, not
/// on a landing.
pub(crate) fn red_held(p: &dyn Progs, st: &Path, item: &Value) -> bool {
    json_watch(item)
        .filter(|w| !w.is_empty())
        .is_some_and(|w| watch_close_held(p, st, &w, json_errored(item), ""))
}

/// watch_close_held: true while watch `w` would refuse its red item's close: its state reads TRIP or ERROR (a probe
/// that errors refuses it too; only ERROR for an `errored` item, whose probe reading again clears it), from a run at or after `epoch` when one is given, and triage routes it to neither
/// `alert` nor `owned:` and no owner holds it in quarantine. A trip older than `epoch` is the one a fix already
/// answered.
pub(crate) fn watch_close_held(
    p: &dyn Progs,
    st: &Path,
    w: &str,
    errored: bool,
    epoch: &str,
) -> bool {
    let read =
        |ext: &str| std::fs::read_to_string(st.join(format!("{w}.{ext}"))).unwrap_or_default();
    let held: &[&str] = if errored {
        &["ERROR"]
    } else {
        &["TRIP", "ERROR"]
    };
    if !held.contains(&read("state").trim_end_matches('\n')) {
        return false;
    }
    if !epoch.is_empty() {
        let num = |s: &str| {
            (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
                .then(|| s.parse::<u128>().ok())
                .flatten()
        };
        match (num(read("lastrun").trim_end_matches('\n')), num(epoch)) {
            (Some(at), Some(e)) if at >= e => {}
            _ => return false,
        }
    }
    route_owned(p, w).is_none() && quarantine(p, w).is_none()
}
