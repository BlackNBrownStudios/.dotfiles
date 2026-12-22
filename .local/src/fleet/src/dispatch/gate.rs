//! Whether a pass may start anything, and how many sessions it fills to (lib/pace.sh's gate and
//! pace_target).
//!
//! Its `fleet-dispatch store` ops:
//! hold-why                       why the dispatch stage's hold or a running restore walk stops every start, or nothing
//! gate-why <flags> < rows        every closed gate of the Claude accounts (--room, acct_room's rc), this machine (--machine) and the github budget (--github), `; `-joined, or nothing
//! pace-target <flags> < rows     `TARGET TOTAL NEEDS WORKING BY NOTE`, \x1f-joined (--live, the live-counts answer; --profiles ok when the run types read)

use super::ladder::harness_map;
use super::op::{text_out, Ops};
use super::pace::other_room;
use super::verbs::held_line;
use crate::ask::sys::{run, Opt};
use crate::call::{emit, need, Call};
use crate::json::{self, Value};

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

fn restore_property(name: &str) -> String {
    let unit = "fleet-restore.service";
    let words = ["systemctl", "--user", "show", unit, "-p", name, "--value"];
    let r = run(&words, &Opt::quiet());
    r.out.trim_end_matches('\n').to_string()
}

/// The dispatch stage's hold names who set it and why, which the Stopped line shows. A restore walk
/// (fleet-restore.service, a oneshot: activating until it exits, or a start of it queued) is reopening
/// sessions: like a hold, nothing else matters until it ends. It is read from systemd, so a walk that
/// dies holds nothing. session-snapshot up releases its dispatch hold once it hands the walk over, so
/// the two keep this order.
fn hold_why() -> String {
    if let Some(held) = held_line("dispatch") {
        let who = hold_who(&held);
        let sp = if who.is_empty() { "" } else { " " };
        return format!("held (agent-hold dispatch){sp}{who}");
    }
    if restore_property("ActiveState") == "activating" || !restore_property("Job").is_empty() {
        return "a restore walk is reopening sessions (fleet-restore.service; systemctl --user stop fleet-restore.service ends it)".to_string();
    }
    String::new()
}

/// Every closed gate, each named: naming the first only hid a load hold behind an account hold for a
/// whole day. No account room (`room` 1) is no stop while another source a harness spends has room
/// (`other`; start_item routes there); unreadable usage (2) always is. The cluster is no gate here: a
/// red one holds only cluster work and starts that spend the gateway. What cannot be read refuses.
fn gate_why(
    room: &str,
    acct: &str,
    other: impl Fn() -> bool,
    machine: &str,
    github: &str,
) -> String {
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
    if github.is_empty() || github.contains("unreadable") {
        why.push("github budget unreadable".to_string());
    } else if github.contains("LOW") {
        why.push(github.to_string());
    }
    why.join("; ")
}

/// Whether a source a harness of the map at `map` spends has room in `rows`; a map that cannot be
/// read, or an empty answer, is no room.
fn another_has_room(map: &str, rows: &str) -> bool {
    let map = harness_map(map);
    json::parse(rows.trim()).is_some_and(|rows| other_room(&rows, &map))
}

/// What `pace_target` sets: the target, the live, waiting and working counts it read, what set the
/// target (`spare` or `unread`) and the note a full fleet's line adds.
#[derive(Debug, PartialEq)]
struct Target {
    target: i64,
    total: String,
    needs: String,
    working: String,
    by: &'static str,
    note: String,
}

/// TARGET is the live Claude sessions the fleet fills to now: the live count plus what the Claude
/// accounts' spend has spare at their weekly pace (claude-acct's fleet.spare: the working Opus
/// sessions more that keeps holds on top of the measured burn). There is no fixed cap and no floor:
/// load and cost are the only limits on how many start (the human, 2026-12-18). It reads spend, not a
/// session count: the session carry held against every live session, idle ones too, read full while
/// the accounts spent 0.7/h of 1.6/h (2026-11-18, ar-3230). Each start counts as one more Opus
/// session, so the cheap guess never overspends. An unread spare holds the live count, and an unread
/// count (`total` empty: no state document, or run types that fail their check) holds every start. A
/// session waiting on the human is not counted, so sessions that cannot move never fill the target.
fn pace_target(rows: &Value, live: &Value, profiles_ok: bool) -> Target {
    let read = |v: &Value, key: &str| {
        let x = v.at(key);
        if x.truthy() {
            x.text()
        } else {
            String::new()
        }
    };
    let spare = read(rows.at("fleet"), "spare").parse::<i64>().ok();
    let total = if profiles_ok {
        read(live, "live")
    } else {
        String::new()
    };
    let needs = read(live, "needs");
    let mut note = String::new();
    if needs.parse::<i64>().is_ok_and(|n| n > 0) {
        note = format!(", not counting {needs} waiting on the human");
    }
    let count = total.parse::<u32>().ok().map(i64::from);
    let (target, by) = match (spare, count) {
        (Some(s), Some(t)) => (t.saturating_add(s).max(0), "spare"),
        _ => {
            if !total.is_empty() {
                note += ", held: account usage unreadable, so no spare";
            }
            (count.unwrap_or(0), "unread")
        }
    };
    Target {
        target,
        total,
        needs,
        working: read(live, "working"),
        by,
        note,
    }
}

fn gate_why_op(c: &Call) -> Result<i32, String> {
    let (room, acct, map) = (
        need(c, "--room")?,
        need(c, "--acct-why")?,
        need(c, "--harnesses")?,
    );
    let (machine, github) = (need(c, "--machine")?, need(c, "--github")?);
    let rows = c.stdin_text()?;
    let other = || another_has_room(map, &rows);
    Ok(text_out(&gate_why(room, acct, other, machine, github)))
}

fn pace_target_op(c: &Call) -> Result<i32, String> {
    let (live, profiles) = (need(c, "--live")?, need(c, "--profiles")?);
    let parse = |s: &str| json::parse(s.trim()).unwrap_or(Value::Null);
    let t = pace_target(&parse(&c.stdin_text()?), &parse(live), profiles == "ok");
    let fields = [
        t.target.to_string(),
        t.total,
        t.needs,
        t.working,
        t.by.to_string(),
        t.note,
    ];
    emit(fields.join("\x1f"));
    Ok(0)
}

pub(crate) const OPS: &Ops = &[
    ("hold-why", &[], 0, |_| Ok(text_out(&hold_why()))),
    (
        "gate-why",
        &[
            "--room",
            "--acct-why",
            "--harnesses",
            "--machine",
            "--github",
        ],
        0,
        gate_why_op,
    ),
    ("pace-target", &["--live", "--profiles"], 0, pace_target_op),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn v(s: &str) -> Value {
        json::parse(s).unwrap()
    }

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
            gate_why("1", "all spent", no, "load 9", "github LOW 1"),
            "all spent, and no other source has room; load 9; github LOW 1"
        );
        assert_eq!(
            gate_why("2", "no answer", || true, "", ""),
            "account usage unreadable (no answer); github budget unreadable"
        );
        assert_eq!(
            gate_why("0", "", no, "", "github unreadable: x"),
            "github budget unreadable"
        );
        // NEGATIVE CONTROL: another source with room and a budget that reads hold nothing
        assert_eq!(gate_why("1", "all spent", || true, "", "github ok"), "");
    }

    #[test]
    fn the_target_is_the_live_count_plus_the_spare() {
        let rows = v(r#"{"fleet":{"spare":3}}"#);
        let live = v(r#"{"live":5,"needs":2,"working":4}"#);
        let t = pace_target(&rows, &live, true);
        assert_eq!((t.target, t.by), (8, "spare"));
        assert_eq!(t.note, ", not counting 2 waiting on the human");
        assert_eq!(
            pace_target(&v(r#"{"fleet":{"spare":-9}}"#), &live, true).target,
            0
        );
    }

    #[test]
    fn an_unread_spare_holds_the_live_count_and_an_unread_count_holds_every_start() {
        let live = v(r#"{"live":5,"needs":0}"#);
        let t = pace_target(&Value::Null, &live, true);
        assert_eq!((t.target, t.by), (5, "unread"));
        assert_eq!(t.note, ", held: account usage unreadable, so no spare");
        let t = pace_target(&v(r#"{"fleet":{"spare":3}}"#), &live, false);
        assert_eq!((t.target, t.total.as_str(), t.note.as_str()), (0, "", ""));
    }
}
