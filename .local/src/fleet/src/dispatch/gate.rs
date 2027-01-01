//! Whether a pass may start anything (lib/pace.sh's gate).
//!
//! Its `fleet-dispatch store` ops:
//! hold-why                       why the dispatch stage's hold or a running restore walk stops every start, or nothing
//! gate-why <flags> < rows        every closed gate of the Claude accounts (--room, acct_room's rc) and this machine (--machine), `; `-joined, or nothing

use super::ladder::harness_map;
use super::op::{text_out, Ops};
use super::pace::other_room;
use fleet_base::call::{need, Call};
use fleet_base::json;

/// [`dispatch_hold`](fleet_store::stage_hold::dispatch_hold) read by the dispatcher's own hold tool, for a
/// `review` or for any other item.
pub(super) fn hold_why(review: bool) -> String {
    fleet_store::stage_hold::dispatch_hold(fleet_store::stage_hold::HOLD_BIN, &[], review)
}

/// Every closed gate, each named: naming the first only hid a load hold behind an account hold for a
/// whole day. No account room (`room` 1) is no stop while another source a harness spends has room
/// (`other`; start_item routes there); unreadable usage (2) always is. The cluster is no gate here: a
/// red one holds only cluster work and starts that spend the gateway. What cannot be read refuses.
pub(super) fn gate_why(room: &str, acct: &str, other: impl Fn() -> bool, machine: &str) -> String {
    let mut why = Vec::new();
    match room {
        "0" => {}
        "1" if other() => {}
        "1" => why.push(format!("{acct}, and no other source has room")),
        _ => why.push(format!("account usage unreadable ({acct})")),
    }
    if !machine.is_empty() {
        why.push(machine.to_string());
    }
    why.join("; ")
}

/// Whether a source a harness of the map at `map` spends has room in `rows`; a map that cannot be
/// read, or an empty answer, is no room.
pub(super) fn another_has_room(map: &str, rows: &str) -> bool {
    let map = harness_map(map);
    json::parse(rows.trim()).is_some_and(|rows| other_room(&rows, &map))
}

fn gate_why_op(c: &Call) -> Result<i32, String> {
    let (room, acct, map) = (
        need(c, "--room")?,
        need(c, "--acct-why")?,
        need(c, "--harnesses")?,
    );
    let machine = need(c, "--machine")?;
    let rows = c.stdin_text()?;
    let other = || another_has_room(map, &rows);
    Ok(text_out(&gate_why(room, acct, other, machine)))
}

pub(crate) const OPS: &Ops = &[
    ("hold-why", &[], 0, |_| Ok(text_out(&hold_why(false)))),
    (
        "gate-why",
        &["--room", "--acct-why", "--harnesses", "--machine"],
        0,
        gate_why_op,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_closed_gate_is_named() {
        let no = || false;
        assert_eq!(
            gate_why("1", "all spent", no, "load 9"),
            "all spent, and no other source has room; load 9"
        );
        assert_eq!(
            gate_why("2", "no answer", || true, ""),
            "account usage unreadable (no answer)"
        );
        // NEGATIVE CONTROL: an account with room, or another source with room, holds nothing
        assert_eq!(gate_why("0", "", no, ""), "");
        assert_eq!(gate_why("1", "all spent", || true, ""), "");
    }
}
