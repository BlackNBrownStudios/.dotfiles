//! Whether a pass may start anything (lib/pace.sh's gate).
//!
//! Its `fleet-dispatch store` ops:
//! hold-why                       why the dispatch stage's hold or a running restore walk stops every start, or nothing
//! gate-why <flags> < rows        every closed gate of the Claude accounts (--room, acct_room's rc) and this machine (--machine), `; `-joined, or nothing

use super::ladder::harness_map;
use super::op::{text_out, Ops};
use super::pace::other_room;
use super::verbs::{hold_bin, stage_line};
use crate::ask::sys::{run, Opt};
use crate::call::{need, Call};
use crate::json;

/// The `by <who>: <reason>` of a hold line `held: <resource> since <time> <who>`, empty for a line of
/// another shape.
fn hold_who(out: &str) -> &str {
    let line = out.lines().next().unwrap_or_default();
    line.strip_prefix("held: ")
        .and_then(|r| r.split_once(' '))
        .and_then(|(_, r)| r.strip_prefix("since "))
        .and_then(|r| r.split_once(' '))
        .map_or("", |(_, who)| who)
}

/// One property of a user unit, empty when systemd does not answer.
pub(super) fn unit_property(unit: &str, name: &str) -> String {
    let words = ["systemctl", "--user", "show", unit, "-p", name, "--value"];
    let r = run(&words, &Opt::quiet());
    r.out.trim_end_matches('\n').to_string()
}

/// Why no start may happen now, or nothing: the one dispatch hold a pass and an add both read
/// (agent-queue's dispatch_held), so an add never starts what a pass would refuse (ar-12399). The
/// dispatch stage's hold, asked of the agent-hold at `bin` as no session (the session an add would
/// start does not exist yet), names who set it and why, which the Stopped line shows. A restore walk
/// (fleet-restore.service, a oneshot: activating until it exits, or a start of it queued) is reopening
/// sessions: like a hold, nothing else matters until it ends. It is read from systemd, so a walk that
/// dies holds nothing. session-snapshot up releases its dispatch hold once it hands the walk over, so
/// the two keep this order.
pub fn dispatch_hold(bin: &str) -> String {
    if let Some(held) = stage_line(bin, "dispatch", &["--no-caller"]) {
        let who = hold_who(&held);
        let sp = if who.is_empty() { "" } else { " " };
        return format!("held (agent-hold dispatch){sp}{who}");
    }
    let restore = |name| unit_property("fleet-restore.service", name);
    if restore("ActiveState") == "activating" || !restore("Job").is_empty() {
        return "a restore walk is reopening sessions (fleet-restore.service; systemctl --user stop fleet-restore.service ends it)".to_string();
    }
    String::new()
}

/// [`dispatch_hold`] read by the dispatcher's own hold tool.
pub(super) fn hold_why() -> String {
    dispatch_hold(&hold_bin())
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
fn another_has_room(map: &str, rows: &str) -> bool {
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
    ("hold-why", &[], 0, |_| Ok(text_out(&hold_why()))),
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
    fn a_hold_line_gives_who_and_why() {
        assert_eq!(
            hold_who("held: dispatch since 2026-12-22T01:00:00-0800 by hub: load\nmore"),
            "by hub: load"
        );
        assert_eq!(hold_who("something else"), "");
    }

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
